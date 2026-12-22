// SPDX-License-Identifier: LGPL-3.0-or-later

//! The running node: shared state ([`Hub`]), module actors, connections.
//!
//! Ordering rests on one rule: every message for a connection is put into that
//! connection's outgoing queue while holding the hub's connections lock, and module
//! actors publish a request's side effects before they hand the result to the
//! connection, which only then queues its reply. Updates therefore always precede the
//! reply they belong to.
//!
//! The hub has two locks: one for the connections and one (a read-write lock) for the
//! value cache. The cache is changed only while also holding the connections lock, so
//! queueing an update and storing its value are one step for `activate`, which reads
//! the cache under the connections lock too. Reading a cached value needs only the
//! cache lock, so reads do not wait for updates being queued. Whoever takes both takes
//! the connections lock first.
//!
//! `activate` queues its initial updates as one [`Snapshot`]: references to the cached
//! states of that moment, which the connection's writer turns into lines one by one. So
//! what is published later follows after them, but the locks are not held while they are
//! encoded, and their lines never exist all at once.
//!
//! A reply answered from the cache (a `read` of a cached parameter) is not ordered
//! against updates: the value is read, then the reply queued, in two steps, so an update
//! with a newer value may be queued in between and arrive before the reply carrying the
//! older one. Both carry their timestamps.

mod actor;
mod connection;
mod node;

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::Duration;

use must_monitor::protocol::ClientInfo;
use must_types::{ErrorClass, Qualifiers, SecopError, Value, data_report};
use tokio::sync::{Notify, broadcast, mpsc, watch};
use tokio_util::sync::CancellationToken;
use tracing::debug;

use crate::events::{ConnectionId, LogLevel, NodeEvent};
use crate::handler::{AppLogLevel, Reading};
use crate::model::{NodeModel, POLLINTERVAL};
use crate::protocol::{self, now};

pub(crate) use actor::ModuleShared;
pub use node::{RunningNode, StartError};

/// `tracing` target of the records a node logs about itself (also sent as
/// [`NodeEvent::Log`]), so that log collectors can tell them apart.
pub const NODE_LOG_TARGET: &str = "must_server::node";

/// A data report as JSON text. A value is serialized once, for the `update` line, the reply
/// and the log alike.
pub(crate) type Report = Arc<str>;

/// The last known state of a parameter.
#[derive(Debug, Clone)]
pub(crate) enum CacheEntry {
    /// Value and its data report as sent to clients.
    Value { value: Value, report: Report },
    /// The last attempt to obtain the value failed.
    Error { error: SecopError, t: f64 },
}

/// Which modules send updates to a connection.
#[derive(Debug, Default)]
struct Activation {
    all: bool,
    /// Modules activated one by one, when not `all`.
    modules: HashSet<String>,
    /// Modules deactivated one by one after a global activation.
    excluded: HashSet<String>,
}

impl Activation {
    /// Whether anything was activated and not deactivated as a whole since.
    fn is_active(&self) -> bool {
        self.all || !self.modules.is_empty()
    }

    fn includes(&self, module: &str) -> bool {
        if self.all {
            !self.excluded.contains(module)
        } else {
            self.modules.contains(module)
        }
    }

    /// The effective subscriptions as monitoring reports them: whether updates of all
    /// modules are activated, else the activated ones, in the model's order.
    fn effective(&self, model: &NodeModel) -> (bool, Vec<String>) {
        if self.all && self.excluded.is_empty() {
            return (true, Vec::new());
        }
        let modules = model.modules.keys().filter(|m| self.includes(m));
        (false, modules.cloned().collect())
    }
}

/// A level of SECoP's remote logging: what a connection asks for, and the level a log
/// record is sent as. Ordered from `Off` to `Debug`; a connection's level admits the
/// records at or below it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub(crate) enum RemoteLevel {
    #[default]
    Off,
    Error,
    Info,
    Debug,
}

impl RemoteLevel {
    /// The level of a `logging` request: `"debug"`, `"info"`, `"error"`, `"off"` or
    /// `false`.
    pub(crate) fn from_json(level: &serde_json::Value) -> Option<Self> {
        match level {
            serde_json::Value::Bool(false) => Some(Self::Off),
            serde_json::Value::String(s) => match s.as_str() {
                "off" => Some(Self::Off),
                "error" => Some(Self::Error),
                "info" => Some(Self::Info),
                "debug" => Some(Self::Debug),
                _ => None,
            },
            _ => None,
        }
    }

    /// The level as it appears in a `log` event.
    fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Error => "error",
            Self::Info => "info",
            Self::Debug => "debug",
        }
    }
}

impl From<LogLevel> for RemoteLevel {
    /// SECoP has no warning level; MUST's warnings (failed polls and reads) are what a
    /// client asking for errors wants to see.
    fn from(level: LogLevel) -> Self {
        match level {
            LogLevel::Error | LogLevel::Warn => Self::Error,
            LogLevel::Info => Self::Info,
        }
    }
}

/// The remote logging levels of a connection: one for the whole node, overridden per
/// module.
#[derive(Debug, Default)]
struct LogFilter {
    node: RemoteLevel,
    modules: HashMap<String, RemoteLevel>,
}

impl LogFilter {
    /// Whether a record of `module` at `level` is sent.
    fn admits(&self, module: &str, level: RemoteLevel) -> bool {
        let wanted = self.modules.get(module).copied().unwrap_or(self.node);
        level != RemoteLevel::Off && level <= wanted
    }

    /// Whether nothing is sent at all.
    fn is_off(&self) -> bool {
        self.node == RemoteLevel::Off && self.modules.values().all(|l| *l == RemoteLevel::Off)
    }

    /// Sets the level of one module or, with `None`, of all modules.
    fn set(&mut self, module: Option<&str>, level: RemoteLevel) {
        match module {
            None => {
                self.node = level;
                self.modules.clear();
            }
            Some(m) => {
                self.modules.insert(m.to_owned(), level);
            }
        }
    }
}

/// What is queued for a connection.
pub(crate) enum Queued {
    Line(Outgoing),
    /// Boxed, as it would make every queued update larger.
    Snapshot(Box<Snapshot>),
}
const _: () = assert!(size_of::<Queued>() == size_of::<Outgoing>());

/// The reports of an activation and the `active` reply, still to be encoded. The states are
/// shared with the cache, but one replaced there stays in memory until it is sent.
pub(crate) struct Snapshot {
    /// The activated module, or all with `None`.
    module: Option<String>,
    /// The state of each of [`reported_parameters`] when it was activated; `None` for one
    /// without a value.
    states: Vec<Option<Arc<CacheEntry>>>,
    /// When it was activated.
    t: f64,
}

impl Snapshot {
    /// The lines in the order they are sent; each is encoded, and its state released, when
    /// it is taken.
    pub(crate) fn into_lines(self, model: &NodeModel) -> impl Iterator<Item = String> {
        let Self { module, states, t } = self;
        let active = protocol::activation(true, module.as_deref());
        reported_parameters(model, module)
            .zip(states)
            .map(move |((module, parameter), state)| {
                // for this client only: nothing was read, so nothing is cached
                let error = || CacheEntry::Error {
                    error: no_value_yet(),
                    t,
                };
                state.map_or_else(
                    || update_line(module, parameter, &error()),
                    |entry| update_line(module, parameter, &entry),
                )
            })
            .chain(std::iter::once_with(move || active))
    }
}

/// The module and name of each parameter an activation of `module`, or of all with `None`,
/// reports: all but constants.
fn reported_parameters(
    model: &NodeModel,
    module: Option<String>,
) -> impl Iterator<Item = (&str, &str)> {
    model
        .modules
        .iter()
        .filter(move |(name, _)| module.as_ref().is_none_or(|only| only == *name))
        .flat_map(|(name, m)| {
            m.parameters()
                .filter(|(_, param)| param.constant.is_none())
                .map(move |(parameter, _)| (name.as_str(), parameter.as_str()))
        })
}

/// A line queued for a connection.
pub(crate) struct Outgoing {
    /// The line without its LF, which the writer adds; shared with the
    /// [`NodeEvent::MessageSent`] announcing it.
    pub line: Arc<str>,
    /// Counted in [`QueueStats::updates`]: an update or a `log` event.
    pub is_update: bool,
    /// A `log` event: like the copies of an update, not announced as
    /// [`NodeEvent::MessageSent`], as its record is logged once (and debug records not
    /// at all).
    pub is_log: bool,
}

impl Outgoing {
    /// Bytes on the wire, including the LF.
    pub fn size(&self) -> usize {
        wire_size(&self.line)
    }
}

/// Bytes a line takes on the wire, including its LF.
fn wire_size(line: &str) -> usize {
    line.len() + 1
}

/// Byte counters of a connection's outgoing queue, shared with its writer task.
#[derive(Default)]
pub(crate) struct QueueStats {
    /// All queued bytes, of a snapshot only the line being sent; above the limit, the
    /// connection's requests are not read.
    pub total: AtomicUsize,
    /// Whether a snapshot is queued or being sent: until then, the connection's requests
    /// are not read either, so there is at most one.
    pub snapshot: AtomicBool,
    /// Queued bytes of unsolicited updates and `log` events; an update that would exceed
    /// the limit closes the connection, a `log` event is dropped.
    pub updates: AtomicUsize,
    /// Signalled whenever the writer has sent a line or a whole snapshot.
    pub drained: Notify,
    /// Set by the hub when an update would exceed the limit and the connection is closed.
    pub overflowed: AtomicBool,
}

/// The hub's view of one connection.
struct ConnSink {
    peer: SocketAddr,
    /// When it connected, as UNIX time in seconds.
    connected_at: f64,
    tx: mpsc::UnboundedSender<Queued>,
    stats: Arc<QueueStats>,
    activation: Activation,
    logging: LogFilter,
    close: CancellationToken,
}

impl ConnSink {
    fn info(&self, id: ConnectionId, model: &NodeModel) -> ClientInfo {
        let (active_all, active_modules) = self.activation.effective(model);
        ClientInfo {
            id,
            peer: self.peer.to_string(),
            connected_at: self.connected_at,
            active_all,
            active_modules,
        }
    }

    fn push(&self, line: Arc<str>, is_update: bool) {
        self.send(Outgoing {
            line,
            is_update,
            is_log: false,
        });
    }

    fn push_log(&self, line: Arc<str>) {
        self.send(Outgoing {
            line,
            is_update: true,
            is_log: true,
        });
    }

    fn send(&self, out: Outgoing) {
        self.stats.total.fetch_add(out.size(), Ordering::AcqRel);
        if out.is_update {
            self.stats.updates.fetch_add(out.size(), Ordering::AcqRel);
        }
        // a send error means the writer is gone; the connection is being closed anyway
        let _ = self.tx.send(Queued::Line(out));
    }
}

/// Cached parameter states by module and parameter name. Nested so that lookups take
/// `&str`; entries are shared so that reading one does not copy its value.
type Cache = HashMap<String, HashMap<String, Arc<CacheEntry>>>;

/// The connections of a node, behind the hub's connections lock.
#[derive(Default)]
struct Connections {
    conns: HashMap<ConnectionId, ConnSink>,
    next_id: ConnectionId,
}

/// Shared state of a running node.
pub(crate) struct Hub {
    pub model: Arc<NodeModel>,
    pub report: Arc<str>,
    /// The connections lock; see the module documentation for how it relates to `cache`.
    state: Mutex<Connections>,
    /// The cache lock: changed only while holding the connections lock too.
    cache: RwLock<Cache>,
    pub events: broadcast::Sender<NodeEvent>,
    /// The log file the node writes now (see [`crate::logfiles`]).
    log_file: Mutex<Option<std::path::PathBuf>>,
    /// Fast poll interval of each module driven by a `pollinterval` parameter, `None`
    /// while stopped, fed by every published value of that parameter.
    poll_intervals: HashMap<String, watch::Sender<Option<Duration>>>,
    /// Connections that asked for log events of some module; changed under the
    /// connections lock, read without it so that a record nobody asked for costs one
    /// check.
    logging: AtomicUsize,
}

/// Longest interval a `pollinterval` value sets, as in SHALL.
const MAX_POLL_INTERVAL: f64 = 3600.0;

/// The poll interval a `pollinterval` value sets: `None` for 0 (stopped).
fn poll_interval_of(value: &Value) -> Option<Duration> {
    value
        .as_f64()
        .filter(|s| s.is_finite() && *s > 0.0)
        .map(|s| Duration::from_secs_f64(s.min(MAX_POLL_INTERVAL)))
}

impl Hub {
    pub(crate) fn new(model: Arc<NodeModel>, report: Arc<str>) -> Self {
        let mut cache = Cache::new();
        for (mname, module) in &model.modules {
            let entries = cache.entry(mname.clone()).or_default();
            for (pname, param) in module.parameters() {
                if let Some(value) = &param.initial
                    && let Ok(json) = param.datainfo.encode(value)
                {
                    let report = report_text(&data_report(json, &Qualifiers::at(now())));
                    let entry = CacheEntry::Value {
                        value: value.clone(),
                        report,
                    };
                    entries.insert(pname.clone(), Arc::new(entry));
                }
            }
        }
        let poll_intervals = model
            .modules
            .iter()
            .filter(|(_, m)| m.poll.driven)
            .map(|(name, m)| {
                let start = match cache_get(&cache, name, POLLINTERVAL) {
                    Some(CacheEntry::Value { value, .. }) => poll_interval_of(value),
                    _ => m.poll.fast,
                };
                (name.clone(), watch::Sender::new(start))
            })
            .collect();
        let (events, _) = broadcast::channel(1024);
        Self {
            model,
            report,
            state: Mutex::new(Connections::default()),
            cache: RwLock::new(cache),
            events,
            log_file: Mutex::new(None),
            poll_intervals,
            logging: AtomicUsize::new(0),
        }
    }

    /// Watches the fast poll interval of a module driven by its `pollinterval`.
    pub(crate) fn watch_poll_interval(
        &self,
        module: &str,
    ) -> Option<watch::Receiver<Option<Duration>>> {
        self.poll_intervals
            .get(module)
            .map(watch::Sender::subscribe)
    }

    // a panic while holding a lock leaves consistent data (all updates are single map
    // operations), so poisoning is ignored

    /// Takes the connections lock.
    fn lock(&self) -> MutexGuard<'_, Connections> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes the cache lock for reading.
    fn read_cache(&self) -> RwLockReadGuard<'_, Cache> {
        self.cache.read().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes the cache lock for writing. The caller must hold the connections lock.
    fn write_cache(&self, _connections: &Connections) -> RwLockWriteGuard<'_, Cache> {
        self.cache.write().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn emit(&self, event: NodeEvent) {
        // no receivers is fine
        let _ = self.events.send(event);
    }

    /// Whether anyone listens to the node's events; lets callers skip building events.
    pub(crate) fn observed(&self) -> bool {
        self.events.receiver_count() > 0
    }

    /// The log file the node writes now.
    pub(crate) fn log_file(&self) -> Option<std::path::PathBuf> {
        self.log_file
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Records the log file the node writes now and announces it as
    /// [`NodeEvent::LogFile`].
    pub(crate) fn set_log_file(&self, path: Option<std::path::PathBuf>) {
        self.log_file
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone_from(&path);
        self.emit(NodeEvent::LogFile { path });
    }

    /// Logs a record about this node: to `tracing` (target `must_server::node`, with the
    /// node and module as fields), as a [`NodeEvent::Log`] and, for a module's record, as
    /// a `log` event to the connections that asked for it.
    ///
    /// Must not be called while holding the connections lock.
    pub(crate) fn log(&self, level: LogLevel, module: Option<&str>, message: String) {
        let node = self.model.equipment_id.as_str();
        let m = module.unwrap_or_default();
        match level {
            LogLevel::Error => {
                tracing::error!(target: NODE_LOG_TARGET, node, module = m, "{message}");
            }
            LogLevel::Warn => {
                tracing::warn!(target: NODE_LOG_TARGET, node, module = m, "{message}");
            }
            LogLevel::Info => {
                tracing::info!(target: NODE_LOG_TARGET, node, module = m, "{message}");
            }
        }
        if let Some(m) = module {
            self.send_log(m, level.into(), &message);
        }
        if self.observed() {
            self.emit(NodeEvent::Log {
                level,
                module: module.map(str::to_owned),
                message,
            });
        }
    }

    /// Logs a debug record of a module: to `tracing` and as a `log` event, but not as a
    /// [`NodeEvent::Log`], so that debug output stays out of the status display and the
    /// log files.
    ///
    /// Must not be called while holding the connections lock.
    pub(crate) fn log_debug(&self, module: &str, message: &str) {
        let node = self.model.equipment_id.as_str();
        tracing::debug!(target: NODE_LOG_TARGET, node, module, "{message}");
        self.send_log(module, RemoteLevel::Debug, message);
    }

    /// Logs a record of the application for a module, see [`crate::Ctx::log`].
    pub(crate) fn app_log(&self, module: &str, level: AppLogLevel, message: String) {
        let level = match level {
            AppLogLevel::Error => LogLevel::Error,
            AppLogLevel::Warning => LogLevel::Warn,
            AppLogLevel::Info => LogLevel::Info,
            AppLogLevel::Debug => return self.log_debug(module, &message),
        };
        self.log(level, Some(module), message);
    }

    /// Sends a `log` event to every connection whose level for `module` admits `level`.
    /// Best effort: a connection whose unread updates and log events would exceed the
    /// slow-client limit does not get it, so log events never close a connection.
    fn send_log(&self, module: &str, level: RemoteLevel, message: &str) {
        if self.logging.load(Ordering::Acquire) == 0 {
            return;
        }
        let limit = self.model.options.max_outgoing_bytes;
        let mut line: Option<Arc<str>> = None;
        let state = self.lock();
        for conn in state.conns.values() {
            if !conn.logging.admits(module, level) {
                continue;
            }
            let line = line
                .get_or_insert_with(|| protocol::log_event(module, level.as_str(), message).into());
            if conn.stats.updates.load(Ordering::Acquire) + wire_size(line) <= limit {
                conn.push_log(line.clone());
            }
        }
    }

    /// `logging`: sets a connection's level for one module or, with `None`, for all, and
    /// queues the reply, which echoes the level as received.
    pub(crate) fn set_logging(
        &self,
        id: ConnectionId,
        module: Option<&str>,
        level: RemoteLevel,
        echo: &serde_json::Value,
    ) {
        let mut state = self.lock();
        let Some(conn) = state.conns.get_mut(&id) else {
            return;
        };
        let was_off = conn.logging.is_off();
        conn.logging.set(module, level);
        self.count_logging(was_off, conn.logging.is_off());
        conn.push(protocol::logging(module, echo).into(), false);
    }

    /// Keeps the number of logging connections, for a connection whose logging changed.
    /// Called under the connections lock.
    fn count_logging(&self, was_off: bool, is_off: bool) {
        match (was_off, is_off) {
            (true, false) => {
                self.logging.fetch_add(1, Ordering::AcqRel);
            }
            (false, true) => {
                self.logging.fetch_sub(1, Ordering::AcqRel);
            }
            _ => {}
        }
    }

    // --- connections

    /// Adds a connection and announces it as [`NodeEvent::ClientConnected`].
    pub(crate) fn register(
        &self,
        peer: SocketAddr,
        tx: mpsc::UnboundedSender<Queued>,
        stats: Arc<QueueStats>,
        close: CancellationToken,
    ) -> ConnectionId {
        let connected_at = now();
        let mut hub_state = self.lock();
        hub_state.next_id += 1;
        let id = hub_state.next_id;
        hub_state.conns.insert(
            id,
            ConnSink {
                peer,
                connected_at,
                tx,
                stats,
                activation: Activation::default(),
                logging: LogFilter::default(),
                close,
            },
        );
        drop(hub_state);
        self.emit(NodeEvent::ClientConnected {
            id,
            peer,
            connected_at,
        });
        id
    }

    pub(crate) fn unregister(&self, id: ConnectionId) {
        let mut state = self.lock();
        let removed = state.conns.remove(&id);
        self.forget_logging(removed.as_ref());
    }

    /// The connected clients as monitoring lists them, in the order they connected, and the
    /// id of the last one that ever connected.
    pub(crate) fn clients(&self) -> (Vec<ClientInfo>, ConnectionId) {
        let state = self.lock();
        let mut clients: Vec<ClientInfo> = state
            .conns
            .iter()
            .map(|(id, conn)| conn.info(*id, &self.model))
            .collect();
        let last = state.next_id;
        drop(state);
        clients.sort_unstable_by_key(|c| c.id);
        (clients, last)
    }

    /// One client as in [`clients`](Self::clients), if it is still connected.
    pub(crate) fn client(&self, id: ConnectionId) -> Option<ClientInfo> {
        let state = self.lock();
        state.conns.get(&id).map(|conn| conn.info(id, &self.model))
    }

    /// Updates the logging count for a connection that was removed.
    fn forget_logging(&self, removed: Option<&ConnSink>) {
        if let Some(conn) = removed {
            self.count_logging(conn.logging.is_off(), true);
        }
    }

    /// Queues a reply for a connection.
    pub(crate) fn reply(&self, id: ConnectionId, line: String) {
        if let Some(conn) = self.lock().conns.get(&id) {
            conn.push(line.into(), false);
        }
    }

    /// `*IDN?`: sets the connection to a fresh state, without updates and log events, and
    /// replies with the identification. Lines queued before stay queued.
    pub(crate) fn identify(&self, id: ConnectionId) {
        let mut state = self.lock();
        let Some(conn) = state.conns.get_mut(&id) else {
            return;
        };
        let activation = std::mem::take(&mut conn.activation);
        let logging = std::mem::take(&mut conn.logging);
        self.count_logging(logging.is_off(), true);
        conn.push(protocol::identification().into(), false);
        drop(state);
        if activation.is_active() {
            self.emit(NodeEvent::ClientDeactivated { id, module: None });
        }
    }

    /// Activates updates for one or all modules, queueing the initial updates from the
    /// cache and then the `active` reply, as a [`Snapshot`]. A parameter without a cached state gets an
    /// `error_update`: clients rely on a report of every parameter before `active`.
    pub(crate) fn activate(&self, id: ConnectionId, module: Option<&str>) {
        let mut state = self.lock();
        let Some(conn) = state.conns.get_mut(&id) else {
            return;
        };
        match module {
            None => {
                conn.activation.all = true;
                conn.activation.excluded.clear();
            }
            Some(m) => {
                conn.activation.modules.insert(m.to_owned());
                conn.activation.excluded.remove(m);
            }
        }
        let module = module.map(str::to_owned);
        // under the connections lock, so no update is queued between these and the
        // reply, and none is missed
        let cache = self.read_cache();
        let states = reported_parameters(&self.model, module.clone())
            .map(|(m, parameter)| cache.get(m)?.get(parameter).cloned())
            .collect();
        conn.stats.snapshot.store(true, Ordering::Release);
        let _ = conn.tx.send(Queued::Snapshot(Box::new(Snapshot {
            module: module.clone(),
            states,
            t: now(),
        })));
        drop(cache);
        drop(state);
        self.emit(NodeEvent::ClientActivated { id, module });
    }

    /// Deactivates updates for one or all modules and queues the `inactive` reply.
    pub(crate) fn deactivate(&self, id: ConnectionId, module: Option<&str>) {
        let mut state = self.lock();
        let Some(conn) = state.conns.get_mut(&id) else {
            return;
        };
        match module {
            None => conn.activation = Activation::default(),
            Some(m) => {
                conn.activation.modules.remove(m);
                if conn.activation.all {
                    conn.activation.excluded.insert(m.to_owned());
                }
            }
        }
        conn.push(protocol::activation(false, module).into(), false);
        drop(state);
        self.emit(NodeEvent::ClientDeactivated {
            id,
            module: module.map(str::to_owned),
        });
    }

    // --- values

    /// The cached state of a parameter, shared with the cache.
    pub(crate) fn cached(&self, module: &str, parameter: &str) -> Option<Arc<CacheEntry>> {
        self.read_cache().get(module)?.get(parameter).cloned()
    }

    /// Checks a requested value of a parameter against its dynamic limits: the constant or
    /// last known value of its `_min`, `_max` or `_limits` parameters. One without a value,
    /// or whose last read failed, limits nothing: a host may never publish it. A command,
    /// whose argument has no dynamic limits, always passes.
    pub(crate) fn check_dynamic_limits(
        &self,
        module: &str,
        accessible: &str,
        value: &Value,
    ) -> Result<(), SecopError> {
        let model = &self.model.modules[module];
        let Some(param) = model
            .parameter(accessible)
            .filter(|p| !p.limit_params.is_empty())
        else {
            return Ok(());
        };
        let limits = {
            // one guard for all of them, so that they belong together
            let cache = self.read_cache();
            param.dynamic_limits(|name| {
                let constant = model.parameter(name).and_then(|p| p.constant.clone());
                constant.or_else(|| match cache_get(&cache, module, name) {
                    Some(CacheEntry::Value { value, .. }) => Some(value.clone()),
                    _ => None,
                })
            })
        };
        Ok(limits.check(value)?)
    }

    /// Stores a new value and sends it to activated connections. Returns the data report,
    /// or an error if the value does not fit the parameter.
    pub(crate) fn publish_value(
        &self,
        module: &str,
        parameter: &str,
        reading: Reading,
    ) -> Result<Report, SecopError> {
        let Some(param) = self
            .model
            .modules
            .get(module)
            .and_then(|m| m.parameter(parameter))
        else {
            self.log(
                LogLevel::Error,
                Some(module),
                format!("update for unknown parameter `{parameter}` ignored"),
            );
            return Err(SecopError::new(
                ErrorClass::InternalError,
                format!("`{module}:{parameter}` is not a parameter"),
            ));
        };
        let json = match param.datainfo.encode(&reading.value) {
            Ok(json) => json,
            Err(e) => {
                self.log(
                    LogLevel::Error,
                    Some(module),
                    format!("value of `{parameter}` does not fit its datainfo: {e}"),
                );
                let error = SecopError::new(
                    ErrorClass::InternalError,
                    format!("the node produced an invalid value: {e}"),
                );
                self.publish_error(module, parameter, error.clone());
                return Err(error);
            }
        };
        let qualifiers = Qualifiers {
            t: Some(reading.t.unwrap_or_else(now)),
            e: reading.e,
        };
        let report = report_text(&data_report(json, &qualifiers));
        if parameter == POLLINTERVAL
            && let Some(interval) = self.poll_intervals.get(module)
        {
            interval.send_replace(poll_interval_of(&reading.value));
        }
        self.store(
            module,
            parameter,
            CacheEntry::Value {
                value: reading.value,
                report: report.clone(),
            },
        );
        Ok(report)
    }

    /// Stores a read error and sends it as `error_update` to activated connections.
    pub(crate) fn publish_error(&self, module: &str, parameter: &str, error: SecopError) {
        let known = self
            .model
            .modules
            .get(module)
            .and_then(|m| m.parameter(parameter))
            .is_some();
        if !known {
            self.log(
                LogLevel::Error,
                Some(module),
                format!("error update for unknown parameter `{parameter}` ignored"),
            );
            return;
        }
        self.store(module, parameter, CacheEntry::Error { error, t: now() });
    }

    fn store(&self, module: &str, parameter: &str, entry: CacheEntry) {
        let observed = self.observed();
        let mut line: Option<Arc<str>> =
            observed.then(|| update_line(module, parameter, &entry).into());
        let limit = self.model.options.max_outgoing_bytes;
        let mut closed = Vec::new();
        {
            let mut state = self.lock();
            let mut overflowing = Vec::new();
            for (id, conn) in &state.conns {
                if !conn.activation.includes(module) {
                    continue;
                }
                let line =
                    line.get_or_insert_with(|| update_line(module, parameter, &entry).into());
                if conn.stats.updates.load(Ordering::Acquire) + wire_size(line) > limit {
                    overflowing.push(*id);
                } else {
                    conn.push(line.clone(), true);
                }
            }
            {
                let mut cache = self.write_cache(&state);
                let entries = match cache.get_mut(module) {
                    Some(entries) => entries,
                    None => cache.entry(module.to_owned()).or_default(),
                };
                match entries.get_mut(parameter) {
                    Some(slot) => *slot = Arc::new(entry),
                    None => {
                        entries.insert(parameter.to_owned(), Arc::new(entry));
                    }
                }
            }
            for id in &overflowing {
                if let Some(conn) = state.conns.remove(id) {
                    self.forget_logging(Some(&conn));
                    conn.stats.overflowed.store(true, Ordering::Release);
                    conn.close.cancel();
                    closed.push(conn.peer);
                }
            }
        }
        for peer in closed {
            self.log(
                LogLevel::Warn,
                None,
                format!("closing connection of {peer}: more than {limit} bytes of unread updates"),
            );
        }
        debug!(module, parameter, "updated");
        if observed && let Some(line) = line {
            self.emit(NodeEvent::Updated {
                module: module.to_owned(),
                parameter: parameter.to_owned(),
                line,
            });
        }
    }
}

/// The cached state of `module:parameter`.
fn cache_get<'c>(cache: &'c Cache, module: &str, parameter: &str) -> Option<&'c CacheEntry> {
    cache.get(module)?.get(parameter).map(|e| &**e)
}

/// The error of a parameter whose value has neither been read nor pushed yet.
pub(crate) fn no_value_yet() -> SecopError {
    SecopError::new(ErrorClass::ReadFailed, "no value available yet")
}

/// The text of a data report; faster than through `Display`, and a JSON value cannot fail.
pub(crate) fn report_text(report: &serde_json::Value) -> Report {
    serde_json::to_string(report).unwrap_or_default().into()
}

/// `update` or `error_update` line for a cache entry.
fn update_line(module: &str, parameter: &str, entry: &CacheEntry) -> String {
    match entry {
        CacheEntry::Value { report, .. } => format!("update {module}:{parameter} {report}"),
        CacheEntry::Error { error, t } => {
            let report = must_types::error_report(error, Some(*t));
            format!("error_update {module}:{parameter} {report}")
        }
    }
}

#[cfg(test)]
mod tests {
    use must_types::DataInfo;
    use serde_json::json;

    use super::*;
    use crate::{Module, NodeBuilder, Parameter};

    #[test]
    fn activation_does_not_cache_a_missing_value() {
        let double = DataInfo::from_json(&json!({"type": "double"})).unwrap();
        let module = Module::new("m", "x")
            .interface_classes([])
            .parameter(Parameter::new("p", double, "without value").cached())
            .unwrap();
        let node = NodeBuilder::new("x", "y")
            .module(module)
            .unwrap()
            .build()
            .unwrap();
        let hub = Hub::new(Arc::clone(&node.model), "{}".into());
        let (tx, mut lines) = mpsc::unbounded_channel();
        let peer = SocketAddr::from(([127, 0, 0, 1], 1));
        let id = hub.register(peer, tx, Arc::default(), CancellationToken::new());

        hub.activate(id, None);
        let Ok(Queued::Snapshot(snapshot)) = lines.try_recv() else {
            panic!("no snapshot");
        };
        let lines: Vec<String> = snapshot.into_lines(&hub.model).collect();
        assert!(
            lines[0].starts_with("error_update m:p [\"ReadFailed\","),
            "{lines:?}"
        );
        assert_eq!(lines[1..], ["active"]);
        assert!(hub.cached("m", "p").is_none());
    }

    #[test]
    fn clients_with_their_effective_subscriptions() {
        let mut builder = NodeBuilder::new("x", "y");
        for name in ["c", "a", "b"] {
            let module = Module::new(name, "module").interface_classes([]);
            builder = builder.module(module).unwrap();
        }
        let node = builder.build().unwrap();
        let hub = Hub::new(Arc::clone(&node.model), "{}".into());
        let connect = || {
            let (tx, _) = mpsc::unbounded_channel();
            let peer = SocketAddr::from(([127, 0, 0, 1], 1));
            hub.register(peer, tx, Arc::default(), CancellationToken::new())
        };
        let ids: Vec<_> = (0..20).map(|_| connect()).collect();
        let id = ids[0];
        let subscriptions = || {
            let client = hub.client(id).unwrap();
            (client.active_all, client.active_modules.join(" "))
        };
        assert_eq!(subscriptions(), (false, String::new()));
        // one by one, listed in the model's order
        for module in ["a", "b", "c"] {
            hub.activate(id, Some(module));
        }
        assert_eq!(subscriptions(), (false, "c a b".into()));
        hub.activate(id, None);
        assert_eq!(subscriptions(), (true, String::new()));
        hub.deactivate(id, Some("a"));
        assert_eq!(subscriptions(), (false, "c b".into()));
        hub.activate(id, Some("a"));
        assert_eq!(subscriptions(), (true, String::new()));
        for module in ["a", "b", "c"] {
            hub.deactivate(id, Some(module));
        }
        assert_eq!(subscriptions(), (false, String::new()));

        let (first, last) = (ids[0], ids[19]);
        let before = hub.client(ids[1]).unwrap();
        hub.unregister(first);
        hub.unregister(last);
        let (clients, highest) = hub.clients();
        assert!(clients.iter().map(|c| c.id).eq(ids[1..19].iter().copied()));
        assert_eq!(clients[0], before);
        assert_eq!(highest, last, "also when it is gone");
        assert!(hub.client(last).is_none());
    }

    #[test]
    fn logging_connections_are_counted_once() {
        let node = NodeBuilder::new("x", "y").build().unwrap();
        let hub = Hub::new(Arc::clone(&node.model), "{}".into());
        let connect = || {
            let (tx, _) = mpsc::unbounded_channel();
            let peer = SocketAddr::from(([127, 0, 0, 1], 1));
            hub.register(peer, tx, Arc::default(), CancellationToken::new())
        };
        let count = || hub.logging.load(Ordering::Acquire);
        let log = |id, module, level| hub.set_logging(id, module, level, &json!(null));
        let (a, b) = (connect(), connect());
        log(b, None, RemoteLevel::Debug);
        for module in [None, Some("m")] {
            log(a, module, RemoteLevel::Info);
            log(a, module, RemoteLevel::Debug);
            assert_eq!(count(), 2, "{module:?}");
            hub.identify(a);
            assert_eq!(count(), 1, "{module:?}");
            hub.identify(a);
            assert_eq!(count(), 1, "{module:?}");
        }
        hub.unregister(a);
        assert_eq!(count(), 1);
        hub.unregister(b);
        assert_eq!(count(), 0);
    }
}
