// SPDX-License-Identifier: LGPL-3.0-or-later

//! The TUI's state and how messages change it. Rendering ([`crate::ui`]) only reads it.

use std::collections::{HashMap, VecDeque};

use indexmap::IndexMap;
use must_monitor::protocol::{
    ClientId, Direction, Event, LogRecord, NodeId, NodeInfo, NodeState, ParameterState,
    ProcessInfo, ServerMessage, Snapshot,
};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use serde_json::Value as Json;

use crate::checker;

/// Identifies a monitored process: pid and start time (pids can be reused).
pub type ProcessKey = (u32, u64);

/// Gone processes are removed after this many seconds, unless pinned.
pub const GONE_REMOVAL: f64 = 60.0;
/// Messages kept per node while its traffic view is open.
pub const TRAFFIC_CAPACITY: usize = 10_000;
/// Log records kept of all processes together.
pub const LOG_CAPACITY: usize = 10_000;

/// Something that changes the state.
// endpoint messages are large, but each is moved through the channel only once
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum Msg {
    /// A key was pressed.
    Key(KeyEvent),
    /// The terminal was resized; the next draw adapts.
    Resize,
    /// Time passes: `now` is UNIX time in seconds.
    Tick {
        /// The current time.
        now: f64,
    },
    /// News from the connection to a process's endpoint.
    Endpoint {
        /// The process.
        key: ProcessKey,
        /// What happened.
        msg: EndpointMsg,
    },
    /// A SECoP check of a node's structure report ended.
    Checked {
        /// The process.
        key: ProcessKey,
        /// The node.
        node: NodeId,
        /// The check, as in [`Effect::Check`].
        id: u64,
        /// What it found.
        outcome: checker::Outcome,
    },
}

/// News from a connection.
#[derive(Debug, Clone, PartialEq)]
pub enum EndpointMsg {
    /// A registration was found; connecting.
    Connecting {
        /// Executable name from the registration.
        name: String,
    },
    /// Connected; the snapshot follows the welcome.
    Connected {
        /// The process.
        process: ProcessInfo,
        /// Everything known at connection time.
        snapshot: Snapshot,
    },
    /// Connected anew after events were lost, without a break: the snapshot replaces what was
    /// known, and messages of the earlier connection no longer come.
    Refreshed(Snapshot),
    /// A message after the snapshot.
    Message(ServerMessage),
    /// Connecting failed; retried at the next rescan.
    Failed(String),
    /// The endpoint refused the connection, e.g. an unsupported protocol version; not
    /// retried.
    Refused(String),
    /// The connection ended or the process is gone.
    Closed,
}

/// Something the main loop does for the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Turn message events of a node on or off.
    Traffic {
        /// The process.
        key: ProcessKey,
        /// The node.
        node: NodeId,
        /// On or off.
        enabled: bool,
    },
    /// Check a node's structure report with the SECoP checker; answer with
    /// [`Msg::Checked`].
    Check {
        /// The process.
        key: ProcessKey,
        /// The node.
        node: NodeId,
        /// Identifies this check.
        id: u64,
        /// The structure report.
        structure: Json,
    },
}

/// State of the connection to a process.
#[derive(Debug, Clone, PartialEq)]
pub enum Link {
    /// Not connected yet.
    Connecting,
    /// Connected and receiving events.
    Connected,
    /// Connecting failed; the reason.
    Failed(String),
    /// Refused by the endpoint; the reason.
    Refused(String),
}

/// A monitored process.
#[derive(Debug, Clone, PartialEq)]
pub struct Process {
    /// Process id.
    pub pid: u32,
    /// Executable name.
    pub name: String,
    /// Version of its MUST library, once connected.
    pub library_version: String,
    /// The connection.
    pub link: Link,
    /// When the process was seen gone (UNIX time), if it is.
    pub gone_since: Option<f64>,
    /// Kept after it is gone.
    pub pinned: bool,
    /// Events the endpoint dropped for us, in total.
    pub lagged: u64,
    /// Its nodes, in creation order.
    pub nodes: IndexMap<NodeId, Node>,
}

/// A node of a process.
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    /// What the endpoint reported (its `parameters` are kept in [`Node::parameters`]).
    pub info: NodeInfo,
    /// Last value or error per `(module, parameter)`.
    pub parameters: IndexMap<(String, String), ParameterState>,
    /// Messages received per second.
    pub rx_per_second: f64,
    /// Messages sent per second.
    pub tx_per_second: f64,
    /// Messages while the traffic view of this node is open.
    pub traffic: VecDeque<TrafficLine>,
    /// Messages received into `traffic` in total (counts the ones pushed out, too).
    pub traffic_total: u64,
    /// The last SECoP check of its structure report, started when the detail view shows
    /// the node.
    pub check: Option<Check>,
}

/// A SECoP check of a node's structure report.
#[derive(Debug, Clone, PartialEq)]
pub struct Check {
    /// Identifies the check.
    pub id: u64,
    /// The structure report checked; a new one is checked again.
    pub structure: Json,
    /// Running while `None`, then what it found.
    pub outcome: Option<checker::Outcome>,
}

/// A message on the wire.
#[derive(Debug, Clone, PartialEq)]
pub struct TrafficLine {
    /// When, as UNIX time.
    pub time: f64,
    /// The client.
    pub client: ClientId,
    /// Direction.
    pub direction: Direction,
    /// The text.
    pub text: String,
    /// Whether the endpoint shortened it.
    pub truncated: bool,
}

/// A log record and the process it came from.
#[derive(Debug, Clone, PartialEq)]
pub struct LogLine {
    /// The process.
    pub key: ProcessKey,
    /// The record.
    pub record: LogRecord,
}

/// The views, switched with Tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    /// All nodes of all processes.
    Overview,
    /// The selected node.
    Detail,
    /// The selected node's messages.
    Traffic,
    /// The log records of all processes.
    Logs,
}

/// Minimum level of the log view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LevelFilter {
    /// Everything.
    #[default]
    All,
    /// INFO, WARN and ERROR.
    Info,
    /// WARN and ERROR.
    Warn,
    /// ERROR only.
    Error,
}

impl LevelFilter {
    /// Whether a record of `level` (`ERROR`, `WARN`, `INFO`, `DEBUG`, `TRACE`) passes.
    pub fn passes(self, level: &str) -> bool {
        let rank = match level {
            "ERROR" => 3,
            "WARN" => 2,
            "INFO" => 1,
            _ => 0,
        };
        rank >= self as u8
    }

    fn next(self) -> Self {
        match self {
            Self::All => Self::Info,
            Self::Info => Self::Warn,
            Self::Warn => Self::Error,
            Self::Error => Self::All,
        }
    }

    /// `all`, `≥INFO`, ...
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Info => "INFO+",
            Self::Warn => "WARN+",
            Self::Error => "ERROR",
        }
    }
}

/// Scrolling, filters and pause of the views.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct UiState {
    /// Lines scrolled: from the top in the detail view, back from the newest in the
    /// traffic and log views.
    pub scroll: usize,
    /// Text filter of the traffic and log views.
    pub filter: String,
    /// Whether keys go into the filter.
    pub editing_filter: bool,
    /// The traffic view is paused: how many messages the node had received then.
    pub paused_at: Option<u64>,
    /// Minimum level in the log view.
    pub log_level: LevelFilter,
    /// Only records of the selected node.
    pub log_node_only: bool,
    /// Only records of the selected node's process.
    pub log_process_only: bool,
}

impl View {
    fn next(self) -> Self {
        match self {
            Self::Overview => Self::Detail,
            Self::Detail => Self::Traffic,
            Self::Traffic => Self::Logs,
            Self::Logs => Self::Overview,
        }
    }

    fn previous(self) -> Self {
        match self {
            Self::Overview => Self::Logs,
            Self::Detail => Self::Overview,
            Self::Traffic => Self::Detail,
            Self::Logs => Self::Traffic,
        }
    }

    /// The tab title.
    pub fn title(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Detail => "Detail",
            Self::Traffic => "Traffic",
            Self::Logs => "Logs",
        }
    }

    /// All views in tab order.
    pub const ALL: [View; 4] = [Self::Overview, Self::Detail, Self::Traffic, Self::Logs];
}

/// The whole state.
#[derive(Debug, Clone, PartialEq)]
pub struct App {
    /// The processes, in discovery order.
    pub processes: IndexMap<ProcessKey, Process>,
    /// Log records of all processes, oldest first.
    pub logs: VecDeque<LogLine>,
    /// The current view.
    pub view: View,
    /// Whether the help overlay is shown.
    pub help: bool,
    /// The selected node.
    pub selected: Option<(ProcessKey, NodeId)>,
    /// Select this process's first node once it appears (`--focus-pid`).
    pub focus_pid: Option<u32>,
    /// The current time (UNIX seconds), from the last tick.
    pub now: f64,
    /// Whether the user asked to quit.
    pub quit: bool,
    /// Scrolling, filters and pause of the views.
    pub ui: UiState,
    /// The node whose traffic is subscribed.
    traffic_node: Option<(ProcessKey, NodeId)>,
    /// The id of the last check started.
    last_check: u64,
}

impl App {
    /// An empty state at time `now`.
    pub fn new(now: f64, focus_pid: Option<u32>) -> Self {
        Self {
            processes: IndexMap::new(),
            logs: VecDeque::new(),
            view: View::Overview,
            help: false,
            selected: None,
            focus_pid,
            now,
            quit: false,
            ui: UiState::default(),
            traffic_node: None,
            last_check: 0,
        }
    }

    /// Applies a message; returns what the main loop must do.
    pub fn update(&mut self, msg: Msg) -> Vec<Effect> {
        match msg {
            Msg::Key(key) => self.key(key),
            Msg::Resize => {}
            Msg::Tick { now } => self.tick(now),
            Msg::Endpoint { key, msg } => self.endpoint(key, msg),
            Msg::Checked {
                key,
                node,
                id,
                outcome,
            } => {
                if let Some(check) = self
                    .processes
                    .get_mut(&key)
                    .and_then(|p| p.nodes.get_mut(&node))
                    .and_then(|n| n.check.as_mut())
                    .filter(|c| c.id == id)
                {
                    check.outcome = Some(outcome);
                }
            }
        }
        self.repair_selection();
        let mut effects = self.traffic_effects();
        effects.extend(self.check_effect());
        effects
    }

    /// All nodes in display order.
    pub fn node_keys(&self) -> Vec<(ProcessKey, NodeId)> {
        self.processes
            .iter()
            .flat_map(|(key, p)| p.nodes.keys().map(move |id| (*key, *id)))
            .collect()
    }

    /// The selected node.
    pub fn selected_node(&self) -> Option<&Node> {
        let (key, id) = self.selected?;
        self.processes.get(&key)?.nodes.get(&id)
    }

    fn tick(&mut self, now: f64) {
        self.now = now;
        self.processes
            .retain(|_, p| p.pinned || p.gone_since.is_none_or(|since| now - since < GONE_REMOVAL));
    }

    fn key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.quit = true;
            return;
        }
        if self.ui.editing_filter {
            match key.code {
                KeyCode::Enter => self.ui.editing_filter = false,
                KeyCode::Esc => {
                    self.ui.editing_filter = false;
                    self.ui.filter.clear();
                }
                KeyCode::Backspace => {
                    self.ui.filter.pop();
                }
                KeyCode::Char(c) => self.ui.filter.push(c),
                _ => {}
            }
            self.ui.scroll = 0;
            return;
        }
        if self.help {
            // any key closes the help
            self.help = false;
            return;
        }
        match key.code {
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Char('?') => self.help = true,
            KeyCode::Tab => self.switch(self.view.next()),
            KeyCode::BackTab => self.switch(self.view.previous()),
            KeyCode::Char('1') | KeyCode::Esc => self.switch(View::Overview),
            KeyCode::Char('2') => self.switch(View::Detail),
            KeyCode::Char('3') => self.switch(View::Traffic),
            KeyCode::Char('4') => self.switch(View::Logs),
            KeyCode::Enter if self.view == View::Overview => self.switch(View::Detail),
            KeyCode::Up | KeyCode::Char('k') => self.vertical(-1),
            KeyCode::Down | KeyCode::Char('j') => self.vertical(1),
            KeyCode::PageUp => self.vertical(-10),
            KeyCode::PageDown => self.vertical(10),
            KeyCode::Home => self.ui.scroll = self.scroll_home(),
            KeyCode::End => self.ui.scroll = 0,
            KeyCode::Left => self.move_selection(-1),
            KeyCode::Right => self.move_selection(1),
            KeyCode::Char('/') if matches!(self.view, View::Traffic | View::Logs) => {
                self.ui.editing_filter = true;
            }
            KeyCode::Char('p') if self.view == View::Traffic => self.toggle_pause(),
            KeyCode::Char('c') if self.view == View::Detail => self.recheck(),
            KeyCode::Char('l') if self.view == View::Logs => {
                self.ui.log_level = self.ui.log_level.next();
                self.ui.scroll = 0;
            }
            KeyCode::Char('n') if self.view == View::Logs => {
                self.ui.log_node_only = !self.ui.log_node_only;
                self.ui.scroll = 0;
            }
            KeyCode::Char('o') if self.view == View::Logs => {
                self.ui.log_process_only = !self.ui.log_process_only;
                self.ui.scroll = 0;
            }
            KeyCode::Char('P') => {
                if let Some((key, _)) = self.selected
                    && let Some(p) = self.processes.get_mut(&key)
                {
                    p.pinned = !p.pinned;
                }
            }
            _ => {}
        }
    }

    fn switch(&mut self, view: View) {
        if view != self.view {
            self.view = view;
            self.ui.scroll = 0;
            self.ui.paused_at = None;
        }
    }

    /// Up and down: the selection in the overview, scrolling elsewhere.
    fn vertical(&mut self, step: isize) {
        match self.view {
            View::Overview => self.move_selection(step),
            // the detail view scrolls down from the top
            View::Detail => self.ui.scroll = self.ui.scroll.saturating_add_signed(step),
            // traffic and logs scroll back from the newest line
            View::Traffic | View::Logs => {
                self.ui.scroll = self
                    .ui
                    .scroll
                    .saturating_add_signed(-step)
                    .min(self.scroll_home());
            }
        }
    }

    /// The scroll position showing the oldest line.
    fn scroll_home(&self) -> usize {
        match self.view {
            View::Traffic => self.selected_node().map_or(0, |n| n.traffic.len()),
            View::Logs => self.logs.len(),
            View::Overview | View::Detail => 0,
        }
    }

    fn toggle_pause(&mut self) {
        self.ui.paused_at = match self.ui.paused_at {
            Some(_) => None,
            None => Some(self.selected_node().map_or(0, |n| n.traffic_total)),
        };
    }

    /// The selected node's process.
    pub fn selected_process(&self) -> Option<&Process> {
        self.processes.get(&self.selected?.0)
    }

    /// The selected node's messages that the traffic view shows: without those that
    /// arrived since a pause, matching the filter, oldest first.
    pub fn visible_traffic(&self) -> Vec<&TrafficLine> {
        let Some(node) = self.selected_node() else {
            return Vec::new();
        };
        let held_back = self
            .ui
            .paused_at
            .map_or(0, |at| node.traffic_total.saturating_sub(at));
        let shown = node
            .traffic
            .len()
            .saturating_sub(usize::try_from(held_back).unwrap_or(usize::MAX));
        node.traffic
            .iter()
            .take(shown)
            .filter(|line| self.ui.filter.is_empty() || line.text.contains(&self.ui.filter))
            .collect()
    }

    /// Messages that arrived since the traffic view was paused.
    pub fn held_back(&self) -> u64 {
        match (self.ui.paused_at, self.selected_node()) {
            (Some(at), Some(node)) => node.traffic_total.saturating_sub(at),
            _ => 0,
        }
    }

    /// The log records the log view shows, oldest first.
    pub fn visible_logs(&self) -> Vec<&LogLine> {
        let (selected_key, selected_node) = match self.selected {
            Some((key, node)) => (Some(key), Some(node)),
            None => (None, None),
        };
        self.logs
            .iter()
            .filter(|l| self.ui.log_level.passes(&l.record.level))
            .filter(|l| !self.ui.log_process_only || Some(l.key) == selected_key)
            .filter(|l| {
                !self.ui.log_node_only
                    || (Some(l.key) == selected_key && l.record.node == selected_node)
            })
            .filter(|l| {
                self.ui.filter.is_empty()
                    || l.record.message.contains(&self.ui.filter)
                    || l.record
                        .module
                        .as_deref()
                        .is_some_and(|m| m.contains(&self.ui.filter))
            })
            .collect()
    }

    /// The name of a node for display, also of a process that is gone.
    pub fn node_name(&self, key: ProcessKey, node: Option<NodeId>) -> String {
        let process = self.processes.get(&key);
        let node = node.and_then(|id| process?.nodes.get(&id));
        match (process, node) {
            (_, Some(n)) => n.info.equipment_id.clone(),
            (Some(p), None) => p.name.clone(),
            (None, None) => format!("pid {}", key.0),
        }
    }

    fn move_selection(&mut self, step: isize) {
        let keys = self.node_keys();
        if keys.is_empty() {
            return;
        }
        let current = self
            .selected
            .and_then(|s| keys.iter().position(|k| *k == s))
            .unwrap_or(0);
        let next = current.saturating_add_signed(step).min(keys.len() - 1);
        if self.selected != Some(keys[next]) {
            self.selected = Some(keys[next]);
            if self.view != View::Overview {
                self.ui.scroll = 0;
                self.ui.paused_at = None;
            }
        }
    }

    /// Keeps the selection on an existing node; applies `--focus-pid`.
    fn repair_selection(&mut self) {
        if let Some(pid) = self.focus_pid
            && let Some((key, process)) = self.processes.iter().find(|(_, p)| p.pid == pid)
            && let Some(id) = process.nodes.keys().next()
        {
            self.selected = Some((*key, *id));
            self.focus_pid = None;
            return;
        }
        let exists = self.selected.is_some_and(|(key, id)| {
            self.processes
                .get(&key)
                .is_some_and(|p| p.nodes.contains_key(&id))
        });
        if !exists {
            self.selected = self.node_keys().first().copied();
        }
    }

    /// Checks the selected node again: drops its check, so the next update starts one.
    fn recheck(&mut self) {
        if let Some((key, id)) = self.selected
            && let Some(node) = self
                .processes
                .get_mut(&key)
                .and_then(|p| p.nodes.get_mut(&id))
            && node.check.as_ref().is_none_or(|c| c.outcome.is_some())
        {
            node.check = None;
        }
    }

    /// Starts a check of the selected node's structure report while the detail view is
    /// open, unless that report was checked or is being checked.
    fn check_effect(&mut self) -> Option<Effect> {
        if self.view != View::Detail {
            return None;
        }
        let (key, id) = self.selected?;
        let node = self.processes.get_mut(&key)?.nodes.get_mut(&id)?;
        let structure = node.info.structure.as_ref()?;
        if node
            .check
            .as_ref()
            .is_some_and(|c| c.structure == *structure)
        {
            return None;
        }
        self.last_check += 1;
        node.check = Some(Check {
            id: self.last_check,
            structure: structure.clone(),
            outcome: None,
        });
        Some(Effect::Check {
            key,
            node: id,
            id: self.last_check,
            structure: structure.clone(),
        })
    }

    /// Subscribes the traffic of the selected node while the traffic view is open.
    fn traffic_effects(&mut self) -> Vec<Effect> {
        let wanted = match self.view {
            View::Traffic => self.selected.filter(|(key, _)| {
                self.processes
                    .get(key)
                    .is_some_and(|p| p.link == Link::Connected && p.gone_since.is_none())
            }),
            _ => None,
        };
        if wanted == self.traffic_node {
            return Vec::new();
        }
        let mut effects = Vec::new();
        if let Some((key, node)) = self.traffic_node.take() {
            if let Some(n) = self
                .processes
                .get_mut(&key)
                .and_then(|p| p.nodes.get_mut(&node))
            {
                n.traffic.clear();
            }
            effects.push(Effect::Traffic {
                key,
                node,
                enabled: false,
            });
        }
        if let Some((key, node)) = wanted {
            effects.push(Effect::Traffic {
                key,
                node,
                enabled: true,
            });
        }
        self.traffic_node = wanted;
        effects
    }

    fn endpoint(&mut self, key: ProcessKey, msg: EndpointMsg) {
        let now = self.now;
        match msg {
            EndpointMsg::Connecting { name } => {
                let process = self.processes.entry(key).or_insert_with(|| Process {
                    pid: key.0,
                    name: name.clone(),
                    library_version: String::new(),
                    link: Link::Connecting,
                    gone_since: None,
                    pinned: false,
                    lagged: 0,
                    nodes: IndexMap::new(),
                });
                if process.link != Link::Connected {
                    process.link = Link::Connecting;
                }
                process.gone_since = None;
            }
            EndpointMsg::Connected { process, snapshot } => {
                self.connected(key, process, snapshot, false);
            }
            EndpointMsg::Refreshed(snapshot) => {
                self.connected(key, snapshot.process.clone(), snapshot, true);
            }
            EndpointMsg::Message(message) => {
                if let Some(process) = self.processes.get_mut(&key) {
                    match message {
                        ServerMessage::Event(Event::Log(record)) => {
                            self.add_log(LogLine { key, record });
                        }
                        other => process.apply(other),
                    }
                }
            }
            EndpointMsg::Failed(reason) => {
                if let Some(p) = self.processes.get_mut(&key)
                    && p.link != Link::Connected
                {
                    p.link = Link::Failed(reason);
                }
            }
            EndpointMsg::Refused(reason) => {
                if let Some(p) = self.processes.get_mut(&key) {
                    p.link = Link::Refused(reason);
                }
            }
            EndpointMsg::Closed => {
                if let Some(p) = self.processes.get_mut(&key) {
                    if p.gone_since.is_none() {
                        p.gone_since = Some(now);
                    }
                    if self.traffic_node.is_some_and(|(k, _)| k == key) {
                        self.traffic_node = None;
                    }
                }
            }
        }
    }

    /// A connection's snapshot replaces what was known of the process. With `refreshed`, its
    /// nodes are the same as before.
    fn connected(
        &mut self,
        key: ProcessKey,
        process: ProcessInfo,
        snapshot: Snapshot,
        refreshed: bool,
    ) {
        let entry = self.processes.entry(key).or_insert_with(|| Process {
            pid: key.0,
            name: String::new(),
            library_version: String::new(),
            link: Link::Connecting,
            gone_since: None,
            pinned: false,
            lagged: 0,
            nodes: IndexMap::new(),
        });
        entry.name = process.name;
        entry.library_version = process.library_version;
        entry.link = Link::Connected;
        entry.gone_since = None;
        let mut old = std::mem::take(&mut entry.nodes);
        entry.nodes = snapshot
            .nodes
            .into_iter()
            .map(|info| {
                let mut node = Node::new(info);
                // a reconnect keeps the check; a changed report is checked again
                if let Some(old) = old.shift_remove(&node.info.id) {
                    node.check = old.check;
                    if refreshed {
                        node.traffic = old.traffic;
                        node.traffic_total = old.traffic_total;
                        node.rx_per_second = old.rx_per_second;
                        node.tx_per_second = old.tx_per_second;
                    }
                }
                (node.info.id, node)
            })
            .collect();
        self.merge_logs(key, snapshot.logs);
        // a reconnect loses any traffic subscription
        if self.traffic_node.is_some_and(|(k, _)| k == key) {
            self.traffic_node = None;
        }
    }

    /// Adds a log record by its time: one held back during a refresh comes late.
    fn add_log(&mut self, line: LogLine) {
        let later = self
            .logs
            .iter()
            .rev()
            .take_while(|l| l.record.time > line.record.time)
            .count();
        self.logs.insert(self.logs.len() - later, line);
        if self.logs.len() > LOG_CAPACITY {
            self.logs.pop_front();
        }
    }

    /// Merges a snapshot's log records with the others by time, instead of those already
    /// received.
    fn merge_logs(&mut self, key: ProcessKey, records: Vec<LogRecord>) {
        let mut repeated: HashMap<_, usize> = HashMap::new();
        for record in &records {
            *repeated.entry(log_identity(record)).or_default() += 1;
        }
        let keep: Vec<bool> = self
            .logs
            .iter()
            .map(|line| match repeated.get_mut(&log_identity(&line.record)) {
                Some(count) if line.key == key && *count > 0 => {
                    *count -= 1;
                    false
                }
                _ => true,
            })
            .collect();
        let mut merged: Vec<LogLine> = self
            .logs
            .drain(..)
            .zip(keep)
            .filter_map(|(line, keep)| keep.then_some(line))
            .collect();
        merged.extend(records.into_iter().map(|record| LogLine { key, record }));
        merged.sort_by(|a, b| a.record.time.total_cmp(&b.record.time));
        let skip = merged.len().saturating_sub(LOG_CAPACITY);
        self.logs = merged.into_iter().skip(skip).collect();
    }
}

impl Node {
    fn new(mut info: NodeInfo) -> Self {
        let parameters = std::mem::take(&mut info.parameters)
            .into_iter()
            .map(|p| ((p.module.clone(), p.parameter.clone()), p))
            .collect();
        Self {
            info,
            parameters,
            rx_per_second: 0.0,
            tx_per_second: 0.0,
            traffic: VecDeque::new(),
            traffic_total: 0,
            check: None,
        }
    }
}

impl Process {
    /// Applies an event or other message of this process's endpoint.
    fn apply(&mut self, message: ServerMessage) {
        match message {
            ServerMessage::Event(event) => self.event(event),
            ServerMessage::Counters {
                node,
                rx_per_second,
                tx_per_second,
                ..
            } => {
                if let Some(n) = self.nodes.get_mut(&node) {
                    n.rx_per_second = rx_per_second;
                    n.tx_per_second = tx_per_second;
                }
            }
            ServerMessage::Lagged { dropped } => self.lagged += dropped,
            ServerMessage::Welcome { .. }
            | ServerMessage::Snapshot(_)
            | ServerMessage::Error { .. }
            | ServerMessage::Unknown => {}
        }
    }

    fn event(&mut self, event: Event) {
        match event {
            Event::NodeCreated { node } => {
                self.nodes.insert(node.id, Node::new(node));
            }
            Event::NodeStarted {
                node,
                address,
                structure,
                messages,
            } => {
                if let Some(n) = self.nodes.get_mut(&node) {
                    n.info.state = NodeState::Running;
                    n.info.address = Some(address);
                    n.info.structure = Some(structure);
                    n.info.messages = messages;
                }
            }
            Event::NodeStopped { node } => {
                if let Some(n) = self.nodes.get_mut(&node) {
                    n.info.state = NodeState::Stopped;
                    n.info.clients.clear();
                    n.rx_per_second = 0.0;
                    n.tx_per_second = 0.0;
                }
            }
            Event::NodeFailed { node, messages } => {
                if let Some(n) = self.nodes.get_mut(&node) {
                    n.info.state = NodeState::Failed;
                    n.info.messages = messages;
                }
            }
            Event::NodeRemoved { node } => {
                self.nodes.shift_remove(&node);
            }
            Event::ClientConnected { node, client } => {
                if let Some(n) = self.nodes.get_mut(&node) {
                    n.info.clients.push(client);
                }
            }
            Event::ClientDisconnected { node, client, .. } => {
                if let Some(n) = self.nodes.get_mut(&node) {
                    n.info.clients.retain(|c| c.id != client);
                }
            }
            Event::ClientActivated {
                node,
                client,
                module,
            } => self.activation(node, client, module, true),
            Event::ClientDeactivated {
                node,
                client,
                module,
            } => self.activation(node, client, module, false),
            Event::Message {
                node,
                client,
                direction,
                time,
                text,
                truncated,
            } => {
                if let Some(n) = self.nodes.get_mut(&node) {
                    let line = TrafficLine {
                        time,
                        client,
                        direction,
                        text,
                        truncated,
                    };
                    push_bounded(&mut n.traffic, line, TRAFFIC_CAPACITY);
                    n.traffic_total += 1;
                }
            }
            Event::Update { node, state } => {
                if let Some(n) = self.nodes.get_mut(&node) {
                    n.parameters
                        .insert((state.module.clone(), state.parameter.clone()), state);
                }
            }
            Event::LogFile { node, path } => {
                if let Some(n) = self.nodes.get_mut(&node) {
                    n.info.log_file = path;
                }
            }
            // handled by the app
            Event::Log(_) | Event::Unknown => {}
        }
    }

    /// A client activated (`on`) or deactivated a module, or all with `module` `None`.
    fn activation(&mut self, node: NodeId, client: ClientId, module: Option<String>, on: bool) {
        let Some(n) = self.nodes.get_mut(&node) else {
            return;
        };
        let structure = n.info.structure.as_ref();
        let Some(c) = n.info.clients.iter_mut().find(|c| c.id == client) else {
            return;
        };
        match (module, on) {
            (None, true) => {
                c.active_all = true;
                c.active_modules.clear();
            }
            (None, false) => {
                c.active_all = false;
                c.active_modules.clear();
            }
            (Some(m), true) => {
                if !c.active_modules.contains(&m) {
                    // in the node's order, as in a snapshot: after the active modules
                    // before it
                    let modules = structure.and_then(|s| s["modules"].as_object());
                    let mut at = 0;
                    for name in modules.into_iter().flat_map(|modules| modules.keys()) {
                        if *name == m {
                            break;
                        }
                        at += usize::from(c.active_modules.get(at) == Some(name));
                    }
                    c.active_modules.insert(at, m);
                }
            }
            (Some(m), false) => c.active_modules.retain(|x| *x != m),
        }
    }
}

/// All of a log record, for comparing.
pub(crate) fn log_identity(record: &LogRecord) -> (u64, &str, Option<NodeId>, Option<&str>, &str) {
    (
        record.time.to_bits(),
        &record.level,
        record.node,
        record.module.as_deref(),
        &record.message,
    )
}

fn push_bounded<T>(queue: &mut VecDeque<T>, item: T, capacity: usize) {
    if queue.len() == capacity {
        queue.pop_front();
    }
    queue.push_back(item);
}
