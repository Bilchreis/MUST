// SPDX-License-Identifier: LGPL-3.0-or-later

//! Finds the user's monitoring endpoints and keeps one connection to each.
//!
//! The registry directory is listed every [`RESCAN`]; a new live registration gets a
//! connection task, which reports to the app as [`Msg::Endpoint`]. A connection that
//! failed is tried again at the next rescan; one the endpoint refused (e.g. another
//! protocol major version) is not. When the endpoint reports lost events (`lagged`), the
//! task connects anew for a fresh snapshot, at growing intervals while losses go on.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::pin::pin;
use std::time::Duration;

use must_monitor::client::{self, ClientError, Connection, Options};
use must_monitor::protocol::{Event, LogRecord, NodeId, ServerMessage};
use must_monitor::registry::{EndpointStatus, Registration};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::Instant;

use crate::app::{Effect, EndpointMsg, Msg, ProcessKey, log_identity};

/// How often the registry directory is listed.
pub const RESCAN: Duration = Duration::from_secs(1);

/// How long an endpoint may take to answer.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// A request for one connection.
#[derive(Debug, Clone, Copy)]
struct Traffic {
    node: NodeId,
    enabled: bool,
}

/// How a connection task ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    /// Connecting failed; retry.
    Failed,
    /// Refused by the endpoint; do not retry.
    Refused,
    /// The connection ended; the process may connect again later.
    Closed,
}

struct Link {
    requests: mpsc::UnboundedSender<Traffic>,
    task: JoinHandle<Outcome>,
}

/// Discovers and follows endpoints in `dir` until `effects` closes, reporting to `tx`.
pub async fn run(
    dir: PathBuf,
    options: Options,
    tx: mpsc::UnboundedSender<Msg>,
    mut effects: mpsc::UnboundedReceiver<Effect>,
) {
    let mut links: HashMap<ProcessKey, Link> = HashMap::new();
    let mut refused: HashSet<ProcessKey> = HashSet::new();
    let mut rescan = tokio::time::interval(RESCAN);
    rescan.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = rescan.tick() => {
                scan(&dir, &options, &tx, &mut links, &mut refused).await;
            }
            effect = effects.recv() => match effect {
                Some(Effect::Traffic { key, node, enabled }) => {
                    if let Some(link) = links.get(&key) {
                        let _ = link.requests.send(Traffic { node, enabled });
                    }
                }
                // run by the main loop
                Some(Effect::Check { .. }) => {}
                None => break,
            },
        }
    }
    for link in links.into_values() {
        link.task.abort();
    }
}

async fn scan(
    dir: &std::path::Path,
    options: &Options,
    tx: &mpsc::UnboundedSender<Msg>,
    links: &mut HashMap<ProcessKey, Link>,
    refused: &mut HashSet<ProcessKey>,
) {
    // a missing or unreadable directory lists nothing
    let listed: Vec<Registration> = client::list_endpoints_in(dir)
        .unwrap_or_default()
        .into_iter()
        .filter(|l| l.status == EndpointStatus::Live)
        .map(|l| l.registration)
        .collect();
    let live: HashSet<ProcessKey> = listed.iter().map(|r| (r.pid, r.start)).collect();

    // finished connection tasks
    let finished: Vec<ProcessKey> = links
        .iter()
        .filter(|(_, link)| link.task.is_finished())
        .map(|(key, _)| *key)
        .collect();
    for key in finished {
        if let Some(link) = links.remove(&key)
            && let Ok(Outcome::Refused) = link.task.await
        {
            refused.insert(key);
        }
    }
    // processes whose registration disappeared while connected
    let vanished: Vec<ProcessKey> = links
        .keys()
        .filter(|key| !live.contains(key))
        .copied()
        .collect();
    for key in vanished {
        if let Some(link) = links.remove(&key) {
            close(link, key, tx).await;
        }
    }
    // new ones
    for registration in listed {
        let key = (registration.pid, registration.start);
        if links.contains_key(&key) || refused.contains(&key) {
            continue;
        }
        let _ = tx.send(Msg::Endpoint {
            key,
            msg: EndpointMsg::Connecting {
                name: registration.name.clone(),
            },
        });
        let (requests, request_rx) = mpsc::unbounded_channel();
        let options = options.clone();
        let connect = move || {
            let (registration, options) = (registration.clone(), options.clone());
            async move { client::connect(&registration, &options).await }
        };
        let task = tokio::spawn(follow(connect, key, tx.clone(), request_rx));
        links.insert(key, Link { requests, task });
    }
}

/// Ends the connection to a process that is gone, and only then tells the app: the task may
/// be sending a last message.
async fn close(link: Link, key: ProcessKey, tx: &mpsc::UnboundedSender<Msg>) {
    link.task.abort();
    let _ = link.task.await;
    let _ = tx.send(Msg::Endpoint {
        key,
        msg: EndpointMsg::Closed,
    });
}

/// When to connect anew after events were lost: soon, and ever later while losses go on.
struct Recovery {
    /// How long the next one waits.
    delay: Duration,
    /// When it is due, while one is.
    due: Option<Instant>,
    /// The last loss, recovery or failed one.
    unstable: Instant,
}

impl Recovery {
    const FIRST_DELAY: Duration = Duration::from_secs(1);
    const MAX_DELAY: Duration = Duration::from_secs(60);
    /// How long nothing must be lost until the next recovery comes soon again.
    const STABLE: Duration = Duration::from_secs(60);

    fn new() -> Self {
        Self {
            delay: Self::FIRST_DELAY,
            due: None,
            unstable: Instant::now(),
        }
    }

    /// Events were lost: plans a recovery, unless one is planned.
    fn lost(&mut self) {
        if self.due.is_none() {
            if self.unstable.elapsed() >= Self::STABLE {
                self.delay = Self::FIRST_DELAY;
            }
            self.plan();
        }
        self.unstable = Instant::now();
    }

    /// Plans the next recovery, also after a failed one.
    fn plan(&mut self) {
        self.due = Some(Instant::now() + self.delay);
        self.delay = (self.delay * 2).min(Self::MAX_DELAY);
    }

    fn recovered(&mut self) {
        self.unstable = Instant::now();
    }

    /// Waits until a recovery is due, forever without one planned.
    async fn due(&self) {
        match self.due {
            Some(due) => tokio::time::sleep_until(due).await,
            None => std::future::pending().await,
        }
    }
}

/// Connects within [`CONNECT_TIMEOUT`]; else tells how the task ends without a connection,
/// and why.
async fn connect_in_time(
    connecting: impl Future<Output = Result<Connection, ClientError>>,
) -> Result<Connection, (Outcome, String)> {
    match tokio::time::timeout(CONNECT_TIMEOUT, connecting).await {
        Ok(Ok(connection)) => Ok(connection),
        Ok(Err(ClientError::Refused(reason))) => Err((Outcome::Refused, reason)),
        Ok(Err(e)) => Err((Outcome::Failed, e.to_string())),
        Err(_) => Err((Outcome::Failed, "no answer within 5 s".into())),
    }
}

/// Removes one record like `record`; returns whether there was one.
fn take(records: &mut Vec<LogRecord>, record: &LogRecord) -> bool {
    let found = records
        .iter()
        .position(|r| log_identity(r) == log_identity(record));
    if let Some(i) = found {
        records.remove(i);
    }
    found.is_some()
}

/// Follows one endpoint: connects, forwards everything to the app, sends requests. After
/// lost events it connects anew for a fresh snapshot, and then drops the old connection, so
/// the app gets messages of one connection at a time.
async fn follow<F>(
    connect: impl Fn() -> F,
    key: ProcessKey,
    tx: mpsc::UnboundedSender<Msg>,
    mut requests: mpsc::UnboundedReceiver<Traffic>,
) -> Outcome
where
    F: Future<Output = Result<Connection, ClientError>>,
{
    // false once the app is gone
    let send = |msg| tx.send(Msg::Endpoint { key, msg }).is_ok();
    let connection = match connect_in_time(connect()).await {
        Ok(connection) => connection,
        Err((outcome, reason)) => {
            send(match outcome {
                Outcome::Refused => EndpointMsg::Refused(reason),
                _ => EndpointMsg::Failed(reason),
            });
            return outcome;
        }
    };
    let (process, snapshot, mut events, mut writer) = connection.into_parts();
    send(EndpointMsg::Connected { process, snapshot });

    let mut recovery = Recovery::new();
    // log records from the old connection while the new one opens
    let mut held: Vec<LogRecord> = Vec::new();
    // those of them that were not in the new connection's snapshot: it may send them again.
    // Records made at the same time with the same text are not told apart, so one of them
    // may be shown twice.
    let mut repeats: Vec<LogRecord> = Vec::new();
    let send_log = |record| {
        send(EndpointMsg::Message(ServerMessage::Event(Event::Log(
            record,
        ))))
    };
    // the new connection being opened
    let mut opening = pin!(None);
    // `Events::next` is cancellation safe, so the other branches may interrupt a read
    loop {
        tokio::select! {
            message = events.next() => {
                let Ok(Some(message)) = message else { break };
                let message = match message {
                    ServerMessage::Event(Event::Log(record)) if take(&mut repeats, &record) => {
                        continue;
                    }
                    ServerMessage::Event(Event::Log(record)) if opening.is_some() => {
                        held.push(record);
                        continue;
                    }
                    other => other,
                };
                // what is lost while the new connection opens is in its snapshot
                if matches!(message, ServerMessage::Lagged { .. }) && opening.is_none() {
                    recovery.lost();
                }
                if !send(EndpointMsg::Message(message)) {
                    break;
                }
            }
            request = requests.recv() => {
                let Some(Traffic { node, enabled }) = request else { break };
                let _ = writer.subscribe_traffic(node, enabled).await;
            }
            () = recovery.due() => {
                recovery.due = None;
                opening.set(Some(connect_in_time(connect())));
            }
            Some(opened) = async { Some(opening.as_mut().as_pin_mut()?.await) } => {
                opening.set(None);
                if let Ok(connection) = opened {
                    let snapshot;
                    (_, snapshot, events, writer) = connection.into_parts();
                    recovery.recovered();
                    repeats.clone_from(&held);
                    for record in &snapshot.logs {
                        take(&mut repeats, record);
                    }
                    // also the ones in the snapshot, which the app recognises: the endpoint
                    // may no longer have had the others
                    for record in held.drain(..) {
                        send_log(record);
                    }
                    // the app subscribes to traffic again
                    send(EndpointMsg::Refreshed(snapshot));
                } else {
                    // the old connection goes on
                    recovery.plan();
                    for record in held.drain(..) {
                        send_log(record);
                    }
                }
            }
        }
    }
    for record in held {
        send_log(record);
    }
    send(EndpointMsg::Closed);
    Outcome::Closed
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use must_monitor::protocol::{ClientMessage, ProcessInfo, Snapshot, to_line};
    use must_monitor::transport::Stream;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, duplex};

    use super::*;

    const KEY: ProcessKey = (1, 1);

    /// The endpoint's side of one connection, after the hello.
    struct Session {
        stream: BufReader<DuplexStream>,
        opened: Instant,
    }

    impl Session {
        async fn send(&mut self, message: &ServerMessage) {
            let line = to_line(message);
            // the monitor may have dropped the connection
            let _ = self.stream.write_all(line.as_bytes()).await;
        }

        async fn open(&mut self, name: &str) {
            self.open_with(name, Vec::new()).await;
        }

        async fn open_with(&mut self, name: &str, logs: Vec<LogRecord>) {
            let process = ProcessInfo {
                name: name.into(),
                ..ProcessInfo::default()
            };
            self.send(&ServerMessage::Welcome {
                version: must_monitor::protocol::protocol_version(),
                process: process.clone(),
            })
            .await;
            let snapshot = Snapshot {
                process,
                logs,
                ..Snapshot::default()
            };
            self.send(&ServerMessage::Snapshot(snapshot)).await;
        }

        async fn lag(&mut self) {
            self.send(&ServerMessage::Lagged { dropped: 1 }).await;
        }

        async fn log(&mut self, text: &str) {
            self.send(&log(text)).await;
        }

        async fn log_record(&mut self, record: LogRecord) {
            self.send(&ServerMessage::Event(Event::Log(record))).await;
        }

        async fn request(&mut self) -> Option<ClientMessage> {
            let mut line = String::new();
            let n = self.stream.read_line(&mut line).await.unwrap();
            (n > 0).then(|| serde_json::from_str(&line).unwrap())
        }
    }

    fn record(time: f64, text: &str) -> LogRecord {
        LogRecord {
            time,
            level: "INFO".into(),
            node: None,
            module: None,
            message: text.into(),
        }
    }

    fn log(text: &str) -> ServerMessage {
        ServerMessage::Event(Event::Log(record(1.0, text)))
    }

    struct Endpoint {
        sessions: mpsc::UnboundedReceiver<Session>,
        to_app: mpsc::UnboundedReceiver<Msg>,
        requests: mpsc::UnboundedSender<Traffic>,
        /// Whether new connections fail.
        down: Arc<Mutex<bool>>,
    }

    impl Endpoint {
        fn start() -> Self {
            let (session_tx, sessions) = mpsc::unbounded_channel();
            let (tx, to_app) = mpsc::unbounded_channel();
            let (requests, request_rx) = mpsc::unbounded_channel();
            let down = Arc::new(Mutex::new(false));
            let connect = {
                let down = Arc::clone(&down);
                move || {
                    let (session_tx, down) = (session_tx.clone(), *down.lock().unwrap());
                    async move {
                        let (ours, theirs) = duplex(1 << 16);
                        session_tx
                            .send(Session {
                                stream: BufReader::new(theirs),
                                opened: Instant::now(),
                            })
                            .unwrap();
                        if down {
                            return Err(ClientError::Protocol("down".into()));
                        }
                        client::connect_stream(Box::new(ours) as Stream, &Options::new("test"))
                            .await
                    }
                }
            };
            tokio::spawn(follow(connect, KEY, tx, request_rx));
            Self {
                sessions,
                to_app,
                requests,
                down,
            }
        }

        /// The next connection, with its hello read.
        async fn session(&mut self) -> Session {
            let mut session = self.sessions.recv().await.unwrap();
            let hello = session.request().await;
            assert!(matches!(hello, Some(ClientMessage::Hello { .. })));
            session
        }

        async fn told(&mut self) -> EndpointMsg {
            match self.to_app.recv().await.unwrap() {
                Msg::Endpoint { msg, .. } => msg,
                other => panic!("{other:?}"),
            }
        }

        async fn connected(&mut self, name: &str) {
            match self.told().await {
                EndpointMsg::Connected { process, .. } => assert_eq!(process.name, name),
                other => panic!("{other:?} instead of connected"),
            }
        }

        async fn refreshed(&mut self, name: &str) {
            match self.told().await {
                EndpointMsg::Refreshed(snapshot) => assert_eq!(snapshot.process.name, name),
                other => panic!("{other:?} instead of refreshed"),
            }
        }

        async fn logged(&mut self, text: &str) {
            assert_eq!(self.told().await, EndpointMsg::Message(log(text)));
        }

        async fn lagged(&mut self) {
            let told = self.told().await;
            let lagged = matches!(told, EndpointMsg::Message(ServerMessage::Lagged { .. }));
            assert!(lagged, "{told:?}");
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn closed_is_the_last_message() {
        let (tx, mut to_app) = mpsc::unbounded_channel();
        let (started, running) = tokio::sync::oneshot::channel();
        let sender = tx.clone();
        let task = tokio::spawn(async move {
            started.send(()).unwrap();
            // busy with a snapshot, where the task cannot be aborted
            std::thread::sleep(Duration::from_millis(100));
            let msg = EndpointMsg::Refreshed(Snapshot::default());
            sender.send(Msg::Endpoint { key: KEY, msg }).unwrap();
            Outcome::Closed
        });
        running.await.unwrap();
        let requests = mpsc::unbounded_channel().0;
        close(Link { requests, task }, KEY, &tx).await;
        drop(tx);
        let mut told = Vec::new();
        while let Some(Msg::Endpoint { msg, .. }) = to_app.recv().await {
            told.push(msg);
        }
        assert!(matches!(
            told[..],
            [EndpointMsg::Refreshed(_), EndpointMsg::Closed]
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn sustained_losses_back_off_and_a_stable_minute_resets() {
        let mut endpoint = Endpoint::start();
        let mut session = endpoint.session().await;
        session.open("0").await;
        endpoint.connected("0").await;
        for (i, seconds) in [1, 2, 4, 8, 16, 32, 60, 60].into_iter().enumerate() {
            let lost = Instant::now();
            // more losses do not hurry it
            for _ in 0..3 {
                session.lag().await;
                endpoint.lagged().await;
            }
            let mut new = endpoint.session().await;
            let waited = (new.opened - lost).as_secs_f64();
            assert!((waited - f64::from(seconds)).abs() < 0.1, "{i}: {waited}");
            new.open(&i.to_string()).await;
            endpoint.refreshed(&i.to_string()).await;
            session = new;
        }
        tokio::time::sleep(Duration::from_secs(61)).await;
        let lost = Instant::now();
        session.lag().await;
        let new = endpoint.session().await;
        assert!(new.opened - lost < Duration::from_millis(1100));
    }

    #[tokio::test(start_paused = true)]
    async fn the_old_connection_serves_until_the_new_one_is_open() {
        let mut endpoint = Endpoint::start();
        let mut old = endpoint.session().await;
        old.open("old").await;
        endpoint.connected("old").await;
        old.lag().await;
        endpoint.lagged().await;

        // a loss while the new connection opens starts no other
        let mut new = endpoint.session().await;
        old.lag().await;
        endpoint.lagged().await;
        let traffic = |enabled| Traffic { node: 1, enabled };
        endpoint.requests.send(traffic(true)).unwrap();
        let subscribed = |enabled| Some(ClientMessage::SubscribeTraffic { node: 1, enabled });
        assert_eq!(old.request().await, subscribed(true));

        new.open("new").await;
        endpoint.refreshed("new").await;
        // what the old one still sends is dropped with it
        old.lag().await;
        assert_eq!(old.request().await, None, "closed");
        endpoint.requests.send(traffic(false)).unwrap();
        assert_eq!(new.request().await, subscribed(false));
        tokio::time::sleep(Duration::from_secs(300)).await;
        assert!(endpoint.to_app.try_recv().is_err());
        assert!(endpoint.sessions.try_recv().is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_recovery_is_tried_again() {
        let mut endpoint = Endpoint::start();
        let mut old = endpoint.session().await;
        old.open("old").await;
        endpoint.connected("old").await;
        *endpoint.down.lock().unwrap() = true;
        let lost = Instant::now();
        old.lag().await;
        endpoint.lagged().await;
        let failed = endpoint.sessions.recv().await.unwrap();
        assert_eq!((failed.opened - lost).as_secs(), 1);
        *endpoint.down.lock().unwrap() = false;
        // the old one still serves
        old.lag().await;
        endpoint.lagged().await;
        // this one never answers
        let silent = endpoint.session().await;
        assert_eq!((silent.opened - failed.opened).as_secs(), 2);
        let mut new = endpoint.session().await;
        assert_eq!((new.opened - silent.opened).as_secs(), 5 + 4);
        new.open("new").await;
        endpoint.refreshed("new").await;
    }

    #[tokio::test(start_paused = true)]
    async fn failed_recoveries_keep_backing_off() {
        let mut endpoint = Endpoint::start();
        let mut old = endpoint.session().await;
        old.open("old").await;
        endpoint.connected("old").await;
        *endpoint.down.lock().unwrap() = true;
        old.lag().await;
        endpoint.lagged().await;
        let mut last = Instant::now();
        for seconds in [1, 2, 4, 8, 16, 32, 60, 60, 60] {
            let failed = endpoint.sessions.recv().await.unwrap();
            assert_eq!((failed.opened - last).as_secs(), seconds);
            last = failed.opened;
            // losses in between change nothing
            old.lag().await;
            endpoint.lagged().await;
        }
    }

    /// Records that come over both connections reach the app once, and none is lost.
    #[tokio::test(start_paused = true)]
    async fn log_records_during_a_recovery() {
        let mut endpoint = Endpoint::start();
        let mut old = endpoint.session().await;
        old.open("old").await;
        endpoint.connected("old").await;
        old.lag().await;
        endpoint.lagged().await;
        old.log("before").await;
        endpoint.logged("before").await;

        // the first attempt gets no answer: the record is passed on then
        let silent = endpoint.session().await;
        old.log("first").await;
        endpoint.logged("first").await;
        assert_eq!(silent.opened.elapsed().as_secs(), 5);

        let mut new = endpoint.session().await;
        old.log("second").await;
        old.lag().await;
        endpoint.lagged().await;
        new.open("new").await;
        endpoint.logged("second").await;
        endpoint.refreshed("new").await;
        // the same one from the new connection, then another one
        new.log("second").await;
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert!(endpoint.to_app.try_recv().is_err());
        new.log("second").await;
        endpoint.logged("second").await;

        // the endpoint's buffer had no room for the older ones any more
        new.lag().await;
        endpoint.lagged().await;
        let mut newest = endpoint.session().await;
        // at the same time as a kept one, and one that reached the endpoint late
        let held = [(2.0, "pushed out"), (2.0, "kept"), (1.0, "late")];
        for (time, text) in held {
            new.log_record(record(time, text)).await;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
        newest.open_with("newest", vec![record(2.0, "kept")]).await;
        for (time, text) in held {
            let event = ServerMessage::Event(Event::Log(record(time, text)));
            assert_eq!(endpoint.told().await, EndpointMsg::Message(event));
        }
        endpoint.refreshed("newest").await;
        newest.log_record(record(1.0, "late")).await;
        newest.log("new").await;
        endpoint.logged("new").await;
        let mut new = newest;

        // the connection ends during an attempt
        new.lag().await;
        endpoint.lagged().await;
        let _opening = endpoint.session().await;
        new.log("last").await;
        drop(new);
        endpoint.logged("last").await;
        assert_eq!(endpoint.told().await, EndpointMsg::Closed);
    }

    #[tokio::test(start_paused = true)]
    async fn the_end_of_the_connection_ends_a_recovery() {
        let mut endpoint = Endpoint::start();
        let mut old = endpoint.session().await;
        old.open("old").await;
        endpoint.connected("old").await;
        old.lag().await;
        endpoint.lagged().await;
        drop(old);
        assert_eq!(endpoint.told().await, EndpointMsg::Closed);
        assert!(endpoint.to_app.recv().await.is_none(), "the task ended");
    }
}
