// SPDX-License-Identifier: LGPL-3.0-or-later

//! Turns a node's [`NodeEvent`]s into monitoring events, and sends message counters.
//!
//! The events about clients only say that something changed: they may be late, or lost when
//! this task falls behind. What monitors are told is the difference between the client's
//! state in the node's hub now and what they were told last, so an outdated event tells them
//! nothing. After a loss, and before a snapshot, all clients are compared ([`reconcile`]).

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use must_monitor::protocol::{
    ClientId, ClientInfo, Direction, Event, LogRecord, NodeId, NodeState, ParameterState,
    ServerMessage, truncate_text,
};
use serde_json::Value as Json;
use tokio::sync::broadcast::{self, error::RecvError};
use tokio_util::sync::CancellationToken;

use super::{Inner, Shared};
use crate::events::NodeEvent;
use crate::protocol::now;

/// Follows one node's events until its channel closes or the task is aborted.
pub(super) async fn follow(
    shared: Arc<Shared>,
    node: NodeId,
    mut events: broadcast::Receiver<NodeEvent>,
) {
    loop {
        match events.recv().await {
            Ok(event) => handle(&mut shared.lock(), node, event),
            Err(RecvError::Lagged(n)) => {
                // the monitor itself fell behind the node: tell every monitor
                let mut inner = shared.lock();
                inner.broadcast(&ServerMessage::Lagged { dropped: n });
                reconcile(&mut inner, node);
            }
            Err(RecvError::Closed) => break,
        }
    }
}

fn handle(inner: &mut Inner, node: NodeId, event: NodeEvent) {
    let Some(entry) = inner.nodes.get_mut(&node) else {
        return;
    };
    match event {
        NodeEvent::Started { addr } => entry.address = Some(addr.to_string()),
        NodeEvent::Stopped => {
            entry.state = NodeState::Stopped;
            entry.clients.clear();
            inner.event(Event::NodeStopped { node });
        }
        NodeEvent::ClientConnected {
            id,
            peer,
            connected_at,
        } => {
            let Some(hub) = entry.serving() else { return };
            if id <= entry.compared_to || entry.clients.contains_key(&id) {
                return;
            }
            // one that is gone already is announced too: its disconnection follows
            let client = hub.client(id).unwrap_or_else(|| ClientInfo {
                id,
                peer: peer.to_string(),
                connected_at,
                active_all: false,
                active_modules: Vec::new(),
            });
            connected(inner, node, &client);
        }
        NodeEvent::ClientDisconnected { id, reason } => disconnected(inner, node, id, reason),
        NodeEvent::ClientActivated { id, .. } | NodeEvent::ClientDeactivated { id, .. } => {
            // without a client in the hub, its disconnection follows
            if let Some(client) = entry.serving().and_then(|hub| hub.client(id)) {
                activation(inner, node, &client);
            }
        }
        NodeEvent::MessageReceived { id, line } => {
            entry.rx += 1;
            message(inner, node, id, Direction::Received, &line);
        }
        NodeEvent::MessageSent { id, line } => {
            entry.tx += 1;
            message(inner, node, id, Direction::Sent, &line);
        }
        NodeEvent::Updated {
            module,
            parameter,
            line,
        } => {
            if inner.peers.is_empty() {
                return;
            }
            let state = parse_update(&module, &parameter, &line);
            for peer in &inner.peers {
                peer.update(node, state.clone());
            }
        }
        NodeEvent::Log {
            level,
            module,
            message,
        } => inner.log(LogRecord {
            time: now(),
            level: level.as_str().to_owned(),
            node: Some(node),
            module,
            message,
        }),
        NodeEvent::LogFile { path } => inner.event(Event::LogFile {
            node,
            path: path.map(|p| p.display().to_string()),
        }),
    }
}

/// Compares all clients of a running node with its hub and tells the monitors the
/// differences.
pub(super) fn reconcile(inner: &mut Inner, node: NodeId) {
    let Some(entry) = inner.nodes.get_mut(&node) else {
        return;
    };
    let Some(hub) = entry.serving() else { return };
    let (clients, last) = hub.clients();
    entry.compared_to = last;
    let current: HashSet<ClientId> = clients.iter().map(|c| c.id).collect();
    let gone: Vec<ClientId> = entry
        .clients
        .keys()
        .filter(|id| !current.contains(id))
        .copied()
        .collect();
    for id in gone {
        // its own event, if not lost, comes later and is outdated then
        disconnected(inner, node, id, "unknown".to_owned());
    }
    for client in clients {
        if inner.nodes[&node].clients.contains_key(&client.id) {
            activation(inner, node, &client);
        } else {
            connected(inner, node, &client);
        }
    }
}

/// Announces a client that monitors do not know, then what it has activated.
fn connected(inner: &mut Inner, node: NodeId, client: &ClientInfo) {
    let Some(entry) = inner.nodes.get_mut(&node) else {
        return;
    };
    let fresh = ClientInfo {
        active_all: false,
        active_modules: Vec::new(),
        ..client.clone()
    };
    entry.clients.insert(client.id, fresh.clone());
    inner.event(Event::ClientConnected {
        node,
        client: fresh,
    });
    activation(inner, node, client);
}

/// Announces the end of a client that monitors know.
fn disconnected(inner: &mut Inner, node: NodeId, client: ClientId, reason: String) {
    let known = inner
        .nodes
        .get_mut(&node)
        .and_then(|entry| entry.clients.shift_remove(&client));
    if known.is_some() {
        inner.event(Event::ClientDisconnected {
            node,
            client,
            reason,
        });
    }
}

/// Announces what a known client activated and deactivated since monitors were told last.
fn activation(inner: &mut Inner, node: NodeId, current: &ClientInfo) {
    let id = current.id;
    let Some(known) = inner
        .nodes
        .get_mut(&node)
        .and_then(|entry| entry.clients.get_mut(&id))
    else {
        return;
    };
    let same = |a: &ClientInfo, b: &ClientInfo| {
        a.active_all == b.active_all && a.active_modules == b.active_modules
    };
    // most often, as events repeat or come late
    if same(known, current) {
        return;
    }
    let before = std::mem::replace(known, current.clone());
    let activated = |module| Event::ClientActivated {
        node,
        client: id,
        module,
    };
    let deactivated = |module| Event::ClientDeactivated {
        node,
        client: id,
        module,
    };
    if current.active_all {
        if !before.active_all {
            inner.event(activated(None));
        }
        return;
    }
    let mut before_modules = before.active_modules;
    let nothing_left = current.active_modules.is_empty() && !before_modules.is_empty();
    if before.active_all || nothing_left {
        // there is no event for "all but one": start over
        inner.event(deactivated(None));
        before_modules.clear();
    }
    let now: HashSet<&String> = current.active_modules.iter().collect();
    for module in before_modules.iter().filter(|m| !now.contains(m)) {
        inner.event(deactivated(Some(module.clone())));
    }
    let before: HashSet<&String> = before_modules.iter().collect();
    for module in current
        .active_modules
        .iter()
        .filter(|m| !before.contains(m))
    {
        inner.event(activated(Some(module.clone())));
    }
}

/// Sends a message event to the monitors that subscribed to the node's traffic; the text
/// is copied only if there is one.
fn message(inner: &Inner, node: NodeId, client: u64, direction: Direction, line: &str) {
    let mut event = None;
    for peer in &inner.peers {
        if peer.wants_traffic(node) {
            let event = event.get_or_insert_with(|| {
                let (text, truncated) = truncate_text(line);
                ServerMessage::Event(Event::Message {
                    node,
                    client,
                    direction,
                    time: now(),
                    text,
                    truncated,
                })
            });
            peer.push(event.clone());
        }
    }
}

/// The parameter state of an `update`/`error_update` line.
fn parse_update(module: &str, parameter: &str, line: &str) -> ParameterState {
    let error = line.starts_with("error_update");
    let report = line
        .splitn(3, ' ')
        .nth(2)
        .and_then(|data| serde_json::from_str(data).ok())
        .unwrap_or(Json::Null);
    ParameterState {
        module: module.to_owned(),
        parameter: parameter.to_owned(),
        report,
        error,
    }
}

/// Sends every node's message counters to all monitors once per second.
pub(super) async fn counters(shared: Arc<Shared>, shutdown: CancellationToken) {
    let mut ticker = tokio::time::interval(Duration::from_secs(1));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            () = shutdown.cancelled() => break,
            _ = ticker.tick() => {}
        }
        let mut inner = shared.lock();
        let mut messages = Vec::new();
        for (id, entry) in &mut inner.nodes {
            if entry.state != NodeState::Running {
                continue;
            }
            #[allow(clippy::cast_precision_loss, reason = "counts per second")]
            messages.push(ServerMessage::Counters {
                node: *id,
                rx: entry.rx,
                tx: entry.tx,
                rx_per_second: (entry.rx - entry.last_rx) as f64,
                tx_per_second: (entry.tx - entry.last_tx) as f64,
            });
            entry.last_rx = entry.rx;
            entry.last_tx = entry.tx;
        }
        for message in &messages {
            inner.broadcast(message);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::net::SocketAddr;
    use std::sync::Mutex;

    use indexmap::IndexMap;
    use must_monitor::protocol::ProcessInfo;
    use tokio::sync::mpsc;

    use super::super::new_entry;
    use super::super::peer::Peer;
    use super::*;
    use crate::model::{Module, NodeBuilder};
    use crate::runtime::{Hub, RunningNode};

    const NODE: NodeId = 1;

    /// Activate or deactivate, the module, and what monitors are told.
    type Step = (bool, Option<&'static str>, &'static [&'static str]);

    /// A node with the modules a, b and c, and a monitor following it as far as told.
    struct Followed {
        node: RunningNode,
        shared: Arc<Shared>,
        events: broadcast::Receiver<NodeEvent>,
    }

    impl Followed {
        fn start() -> Self {
            let mut builder = NodeBuilder::new("x", "y")
                .monitored(false)
                .bind(SocketAddr::from(([127, 0, 0, 1], 0)));
            for name in ["a", "b", "c"] {
                builder = builder
                    .module(Module::new(name, "module").interface_classes([]))
                    .unwrap();
            }
            let node = builder
                .build()
                .unwrap()
                .spawn(&tokio::runtime::Handle::current())
                .unwrap();
            let events = node.subscribe();
            let mut entry = new_entry("x", None, NodeState::Running);
            entry.running = Some(node.clone());
            let shared = Arc::new(Shared {
                process: ProcessInfo::default(),
                inner: Mutex::new(Inner {
                    next_node: NODE,
                    nodes: IndexMap::from([(NODE, entry)]),
                    peers: Vec::new(),
                    logs: VecDeque::new(),
                }),
            });
            Self {
                node,
                shared,
                events,
            }
        }

        fn hub(&self) -> &Hub {
            self.node.hub()
        }

        /// Connects a client to the hub, without a socket.
        fn connect(&self) -> ClientId {
            let (tx, _) = mpsc::unbounded_channel();
            let peer = SocketAddr::from(([127, 0, 0, 1], 1));
            self.hub()
                .register(peer, tx, Arc::default(), CancellationToken::new())
        }

        fn disconnect(&self, id: ClientId) {
            self.hub().unregister(id);
            self.hub().emit(NodeEvent::ClientDisconnected {
                id,
                reason: "closed by client".into(),
            });
        }

        /// Handles the events that happened so far.
        fn catch_up(&mut self) {
            while let Ok(event) = self.events.try_recv() {
                handle(&mut self.shared.lock(), NODE, event);
            }
        }

        /// A monitor connected now, as far as its events are concerned.
        fn monitor(&self) -> Arc<Peer> {
            let peer = Arc::new(Peer::new());
            self.shared.lock().peers.push(Arc::clone(&peer));
            peer
        }

        fn known(&self) -> Vec<ClientInfo> {
            let inner = self.shared.lock();
            inner.nodes[&NODE].clients.values().cloned().collect()
        }
    }

    /// The queued client events, in short: `+1` and `-1` for connections, `1+a` and `1-*`
    /// for activations.
    fn told(peer: &Peer) -> Vec<String> {
        let name = |module: Option<String>| module.unwrap_or_else(|| "*".into());
        std::iter::from_fn(|| peer.next())
            .filter_map(|message| match message {
                ServerMessage::Event(Event::ClientConnected { client, .. }) => {
                    Some(format!("+{}", client.id))
                }
                ServerMessage::Event(Event::ClientDisconnected { client, reason, .. }) => {
                    Some(format!("-{client} {reason}"))
                }
                ServerMessage::Event(Event::ClientActivated { client, module, .. }) => {
                    Some(format!("{client}+{}", name(module)))
                }
                ServerMessage::Event(Event::ClientDeactivated { client, module, .. }) => {
                    Some(format!("{client}-{}", name(module)))
                }
                ServerMessage::Lagged { .. } => Some("lagged".into()),
                _ => None,
            })
            .collect()
    }

    #[tokio::test]
    async fn activations_as_differences() {
        let mut f = Followed::start();
        let peer = f.monitor();
        let id = f.connect();
        f.catch_up();
        assert_eq!(told(&peer), ["+1"]);
        let steps: [Step; 16] = [
            (true, Some("c"), &["1+c"]),
            (true, Some("a"), &["1+a"]),
            (true, None, &["1+*"]),
            (true, Some("a"), &[]),
            (false, Some("a"), &["1-*", "1+b", "1+c"]),
            (false, Some("c"), &["1-c"]),
            (true, Some("a"), &["1+a"]),
            // global again, with every module
            (true, Some("c"), &["1+*"]),
            (false, None, &["1-*"]),
            (false, Some("b"), &[]),
            // the last single module
            (true, Some("b"), &["1+b"]),
            (false, Some("b"), &["1-*"]),
            // one by one after all
            (true, None, &["1+*"]),
            (false, Some("a"), &["1-*", "1+b", "1+c"]),
            (false, Some("b"), &["1-b"]),
            (false, Some("c"), &["1-*"]),
        ];
        for (on, module, expected) in steps {
            if on {
                f.hub().activate(id, module);
            } else {
                f.hub().deactivate(id, module);
            }
            f.catch_up();
            assert_eq!(told(&peer), expected, "{on} {module:?}");
            assert_eq!(f.known(), f.hub().clients().0, "{on} {module:?}");
        }
        f.disconnect(id);
        f.catch_up();
        assert_eq!(told(&peer), ["-1 closed by client"]);
        f.node.stop().await;
    }

    #[tokio::test]
    async fn short_connections_are_announced() {
        let mut f = Followed::start();
        let peer = f.monitor();
        let id = f.connect();
        let connected_at = f.hub().client(id).unwrap().connected_at;
        f.disconnect(id);
        tokio::time::sleep(Duration::from_millis(20)).await;
        f.catch_up();
        let Some(ServerMessage::Event(Event::ClientConnected { client, .. })) = peer.next() else {
            panic!("not announced");
        };
        assert_eq!((client.id, client.connected_at), (id, connected_at));
        assert_eq!(told(&peer), ["-1 closed by client"]);
        f.node.stop().await;
    }

    /// A monitor connects while events are still to be handled: they are in its snapshot
    /// already.
    #[tokio::test]
    async fn events_older_than_a_snapshot_are_outdated() {
        let mut f = Followed::start();
        let first = f.monitor();
        let (gone, stays) = (f.connect(), f.connect());
        f.catch_up();
        told(&first);
        let since = f.known()[1].connected_at;

        f.hub().activate(stays, None);
        f.hub().deactivate(stays, Some("b"));
        f.disconnect(gone);
        let unseen = f.connect();
        f.disconnect(unseen);
        reconcile(&mut f.shared.lock(), NODE);
        assert_eq!(told(&first), ["-1 unknown", "2+a", "2+c"]);
        let known = f.known();
        assert_eq!(known.len(), 1);
        assert_eq!(known[0].active_modules, ["a", "c"]);
        assert_eq!(known[0].connected_at, since);

        let second = f.monitor();
        f.catch_up();
        for peer in [first, second] {
            assert_eq!(told(&peer), Vec::<String>::new());
        }
        assert_eq!(f.known(), known);
        f.node.stop().await;
    }

    /// More events than the channel holds: a connection, a disconnection and activations
    /// are lost, and what is left of the events is outdated.
    #[tokio::test]
    async fn lost_events_are_made_up_for() {
        let mut f = Followed::start();
        let peer = f.monitor();
        let (gone, stays) = (f.connect(), f.connect());
        f.hub().activate(gone, None);
        f.catch_up();
        told(&peer);

        f.disconnect(gone);
        let new = f.connect();
        f.hub().activate(new, Some("b"));
        for _ in 0..2000 {
            f.hub().activate(stays, None);
            f.hub().deactivate(stays, Some("a"));
        }
        let follower = tokio::spawn(follow(
            Arc::clone(&f.shared),
            NODE,
            std::mem::replace(&mut f.events, f.node.subscribe()),
        ));
        // the log record comes after everything above
        f.hub().emit(NodeEvent::Log {
            level: crate::LogLevel::Info,
            module: None,
            message: "end".into(),
        });
        tokio::time::timeout(Duration::from_secs(5), async {
            while f.shared.lock().logs.is_empty() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        follower.abort();
        assert_eq!(
            told(&peer),
            ["lagged", "-1 unknown", "2+b", "2+c", "+3", "3+b"]
        );
        assert_eq!(f.known(), f.hub().clients().0);
        f.node.stop().await;
    }

    #[test]
    fn update_lines() {
        let state = parse_update("t1", "value", r#"update t1:value [4.2,{"t":1.5}]"#);
        assert_eq!(state.report, serde_json::json!([4.2, {"t": 1.5}]));
        assert!(!state.error);
        let state = parse_update(
            "t1",
            "value",
            r#"error_update t1:value ["HardwareError","broken",{"t":1.5}]"#,
        );
        assert!(state.error);
        assert_eq!(state.report[0], "HardwareError");
    }
}
