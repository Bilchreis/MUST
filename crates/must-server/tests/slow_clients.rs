// SPDX-License-Identifier: LGPL-3.0-or-later

//! The slow-client scenarios of specs/sec-node-runtime.
//!
//! A stuck client is simulated by a connection that is never read. Its socket receive
//! buffer is made small so that the kernel absorbs little and the node's own queue is
//! what fills up.

mod common;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{Client, Sim, node, parse};
use must_server::{Module, NodeBuilder, NodeEvent, Parameter, RunningNode};
use must_types::{DataInfo, Value};
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpSocket, TcpStream};
use tokio::runtime::Handle;

const MIB: usize = 1 << 20;

/// A module `s` with a cached string parameter for large updates.
fn strings() -> Module {
    let s = DataInfo::string().build().unwrap();
    Module::new("s", "large values")
        .interface_classes([])
        .parameter(
            Parameter::new("text", s, "text")
                .cached()
                .initial_value(Value::String(String::new())),
        )
        .unwrap()
}

/// The parameters of [`big`].
const BIG: usize = 40;
const BIG_LEN: usize = 256 * 1024;

/// A module `big` with cached strings `p0`, `p1`, ... of 10 MiB together, more than the
/// sockets of a stuck client take.
fn big() -> Module {
    let mut module = Module::new("big", "a large snapshot").interface_classes([]);
    for i in 0..BIG {
        let s = DataInfo::string().build().unwrap();
        let parameter = Parameter::new(&format!("p{i}"), s, "text")
            .cached()
            .initial_value(Value::String("x".repeat(BIG_LEN)));
        module = module.parameter(parameter).unwrap();
    }
    module
}

/// Whether `line` is the initial update number `i` of [`big`].
fn is_big(line: &str, i: usize) -> bool {
    line.starts_with(&format!("update big:p{i} [\"xxx")) && line.len() > BIG_LEN
}

/// Waits for an event and returns what `f` makes of it.
async fn event<T>(
    events: &mut tokio::sync::broadcast::Receiver<NodeEvent>,
    f: impl Fn(NodeEvent) -> Option<T>,
) -> T {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Some(found) = f(events.recv().await.unwrap()) {
                return found;
            }
        }
    })
    .await
    .expect("no such event")
}

fn start(builder: NodeBuilder) -> RunningNode {
    builder.build().unwrap().spawn(&Handle::current()).unwrap()
}

/// A connection that is never read, with a small receive buffer.
async fn stuck_client(addr: SocketAddr, activate: bool) -> TcpStream {
    let socket = TcpSocket::new_v4().unwrap();
    socket.set_recv_buffer_size(4096).unwrap();
    let mut stream = socket.connect(addr).await.unwrap();
    if activate {
        stream.write_all(b"activate\n").await.unwrap();
    }
    stream
}

/// Waits for a `ClientDisconnected` event with the given reason.
async fn disconnected(
    events: &mut tokio::sync::broadcast::Receiver<NodeEvent>,
    reason: &str,
) -> bool {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match events.recv().await {
                Ok(NodeEvent::ClientDisconnected { reason: r, .. }) if r == reason => return true,
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(_) => return false,
            }
        }
    })
    .await
    .unwrap_or(false)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stuck_client_does_not_delay_others() {
    let n = start(node(Arc::new(Sim::default())));
    let _stuck = stuck_client(n.local_addr(), true).await;
    let mut good = Client::connect(n.local_addr()).await;
    good.send("activate").await;
    while good.line().await != "active" {}

    for i in 0..100 {
        let pushed = Instant::now();
        n.update("t1", "value", Value::Double(f64::from(i)))
            .unwrap();
        let line = good.line().await;
        assert!(
            line.starts_with(&format!("update t1:value [{i}.0,")),
            "{line}"
        );
        assert!(
            pushed.elapsed() < Duration::from_millis(200),
            "update {i} delayed"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    good.send("change t1:target 5").await;
    loop {
        let line = good.line().await;
        if line.starts_with("changed t1:target [5.0,") {
            break;
        }
        assert!(line.starts_with("update "), "{line}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stuck_client_is_disconnected_and_can_reconnect() {
    let n = start(
        node(Arc::new(Sim::default()))
            .module(strings())
            .unwrap()
            .max_outgoing_bytes(MIB),
    );
    let mut events = n.subscribe();
    let stuck = stuck_client(n.local_addr(), true).await;

    // push 64 KiB updates until the node gives up on the stuck client
    let chunk = "x".repeat(64 * 1024);
    let pusher = n.clone();
    let push = tokio::spawn(async move {
        let mut bytes_sent = 0usize;
        loop {
            if pusher
                .update("s", "text", Value::String(chunk.clone()))
                .is_err()
            {
                break bytes_sent;
            }
            bytes_sent += chunk.len();
            tokio::time::sleep(Duration::from_millis(1)).await;
            if bytes_sent > 64 * MIB {
                break bytes_sent;
            }
        }
    });
    assert!(
        disconnected(&mut events, "too much unread data").await,
        "stuck client not disconnected"
    );
    push.abort();
    drop(stuck);

    // reconnecting and activating again gives the current values
    let mut c = Client::connect(n.local_addr()).await;
    c.send("activate").await;
    let mut initial = Vec::new();
    loop {
        let line = c.line().await;
        if line == "active" {
            break;
        }
        initial.push(parse(&line).1);
    }
    assert!(initial.contains(&"t1:value".to_owned()) && initial.contains(&"s:text".to_owned()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn configured_limit_is_used() {
    for (limit, max_pushed) in [(MIB, 8 * MIB), (16 * MIB, 32 * MIB)] {
        let n = start(
            node(Arc::new(Sim::default()))
                .module(strings())
                .unwrap()
                .max_outgoing_bytes(limit),
        );
        let mut events = n.subscribe();
        let _stuck = stuck_client(n.local_addr(), true).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        let chunk = "x".repeat(64 * 1024);
        let mut pushed = 0usize;
        let closed = loop {
            n.update("s", "text", Value::String(chunk.clone())).unwrap();
            pushed += chunk.len();
            tokio::task::yield_now().await;
            let mut closed = false;
            while let Ok(event) = events.try_recv() {
                closed |= matches!(event, NodeEvent::ClientDisconnected { ref reason, .. } if reason == "too much unread data");
            }
            if closed || pushed > max_pushed {
                break closed;
            }
        };
        assert!(
            closed,
            "limit {limit}: not disconnected after {pushed} bytes"
        );
        assert!(
            pushed >= limit,
            "limit {limit}: disconnected after only {pushed} bytes"
        );
        n.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn large_reply_while_updates_are_queued() {
    let sim = Arc::new(Sim {
        big_len: 50 * MIB,
        ..Sim::default()
    });
    let n = start(node(sim));
    let mut c = Client::connect(n.local_addr()).await;
    c.send("activate").await;
    while c.line().await != "active" {}

    // updates keep coming while the 50 MiB reply is queued and written
    let pusher = n.clone();
    let push = tokio::spawn(async move {
        for i in 0..200 {
            pusher
                .update("t1", "value", Value::Double(f64::from(i)))
                .unwrap();
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    });
    c.send("do t1:big").await;
    let done = loop {
        // reading the 50 MiB line can take more than the usual 5 s on slow runners
        // (debug build, 32-bit Windows)
        let line = c
            .try_line(Duration::from_secs(60))
            .await
            .expect("the reply within 60 s");
        if line.starts_with("done ") {
            break line;
        }
        assert!(
            line.starts_with("update t1:value"),
            "{}",
            &line[..line.len().min(80)]
        );
    };
    let (_, spec, data) = parse(&done);
    assert_eq!(spec, "t1:big");
    assert_eq!(data[0].as_str().unwrap().len(), 50 * MIB);
    push.await.unwrap();
    // still connected
    c.send("ping alive").await;
    loop {
        let line = c.line().await;
        if line.starts_with("pong alive ") {
            break;
        }
        assert!(line.starts_with("update "), "{line}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn requests_without_reading_replies() {
    const ROUNDS: usize = 6000;
    let sim = Arc::new(Sim::default());
    let n = start(node(Arc::clone(&sim)).max_outgoing_bytes(64 * 1024));

    // each round: a read answered with 2 KiB (counted by the handler) and a ping
    let flooder = stuck_client(n.local_addr(), false).await;
    let (mut reader, mut writer) = flooder.into_split();
    let send = tokio::spawn(async move {
        for i in 0..ROUNDS {
            writer
                .write_all(format!("read t1:chunk\nping {i}\n").as_bytes())
                .await
                .unwrap();
        }
        writer
    });

    // wait until the node stops taking requests: the count must stay unchanged for a
    // full second (socket buffers fill at different speeds on different platforms)
    let reads = || sim.reads.load(std::sync::atomic::Ordering::SeqCst);
    let deadline = Instant::now() + Duration::from_secs(10);
    let (mut last, mut unchanged_since) = (reads(), Instant::now());
    while unchanged_since.elapsed() < Duration::from_secs(1) {
        assert!(
            Instant::now() < deadline,
            "node kept taking requests: {} of {ROUNDS}",
            reads()
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
        let now = reads();
        if now != last {
            (last, unchanged_since) = (now, Instant::now());
        }
    }
    assert!(
        last > 0 && last < ROUNDS,
        "node handled {last} of {ROUNDS} reads before stalling"
    );

    // other clients are unaffected, and the flooding connection stays open
    let mut other = Client::connect(n.local_addr()).await;
    assert!(other.request("ping other").await.starts_with("pong other "));

    // once the client reads, all replies arrive in order
    let mut lines = tokio::io::BufReader::new(&mut reader);
    let mut expected_ping = 0;
    let mut line = String::new();
    while expected_ping < ROUNDS {
        line.clear();
        let n_read = tokio::time::timeout(
            Duration::from_secs(10),
            tokio::io::AsyncBufReadExt::read_line(&mut lines, &mut line),
        )
        .await
        .expect("replies stopped")
        .unwrap();
        assert!(n_read > 0, "connection closed");
        if line.starts_with("pong ") {
            assert!(
                line.starts_with(&format!("pong {expected_ping} ")),
                "out of order: {line}"
            );
            expected_ping += 1;
        } else {
            assert!(line.starts_with("reply t1:chunk "), "{line}");
        }
    }
    send.await.unwrap();
    assert_eq!(
        reads(),
        ROUNDS,
        "all requests handled after the client read"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn large_describe_is_not_a_slow_client() {
    let huge = Module::new("h", &"d".repeat(2 * MIB)).interface_classes([]);
    let n = start(node(Arc::new(Sim::default())).module(huge).unwrap());
    let mut c = Client::connect(n.local_addr()).await;
    let line = c.request("describe").await;
    assert!(line.len() > 2 * MIB && line.ends_with('}'));
    assert!(c.request("ping after").await.starts_with("pong after "));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn oversized_activation() {
    // the snapshot and each of its reports exceed the limit
    let builder = NodeBuilder::new("n", "a node")
        .bind(SocketAddr::from(([127, 0, 0, 1], 0)))
        .log_files(must_server::logfiles::LogFiles::off())
        .discovery(must_server::Discovery::off())
        .max_outgoing_bytes(64 * 1024);
    let n = start(builder.module(big()).unwrap());
    let mut events = n.subscribe();
    let mut c = Client::connect(n.local_addr()).await;
    c.send_raw(b"activate\nactivate big\nping end\n").await;
    let mut received = Vec::new();
    for reply in ["active", "active big"] {
        for i in 0..BIG {
            let line = c.line().await;
            assert!(is_big(&line, i), "{i}: {}", &line[..line.len().min(80)]);
            received.push(line);
        }
        received.push(c.line().await);
        assert_eq!(received.last().unwrap(), reply);
    }
    received.push(c.line().await);
    assert!(received.last().unwrap().starts_with("pong end "));

    // each line is announced once
    let mut announced = Vec::new();
    while announced
        .last()
        .is_none_or(|l: &String| !l.starts_with("pong"))
    {
        let line = event(&mut events, |e| match e {
            NodeEvent::MessageSent { line, .. } => Some(line.to_string()),
            _ => None,
        });
        announced.push(line.await);
    }
    assert!(announced == received, "{} lines", announced.len());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn publication_while_a_snapshot_is_stalled() {
    let n = start(
        node(Arc::new(Sim::default()))
            .module(big())
            .unwrap()
            .max_outgoing_bytes(MIB),
    );
    let mut good = Client::connect(n.local_addr()).await;
    good.send("activate t1").await;
    while good.line().await != "active t1" {}

    let mut events = n.subscribe();
    let mut stuck = stuck_client(n.local_addr(), false).await;
    stuck.write_all(b"activate big\nping late\n").await.unwrap();
    event(&mut events, |e| {
        matches!(e, NodeEvent::ClientActivated { .. }).then_some(())
    })
    .await;
    // both the first and the last one were captured before
    for parameter in ["p0", "p39"] {
        n.update("big", parameter, Value::String("new".into()))
            .unwrap();
    }
    for i in 0..20 {
        let pushed = Instant::now();
        n.update("t1", "value", Value::Double(f64::from(i)))
            .unwrap();
        let line = good.line().await;
        assert!(line.starts_with(&format!("update t1:value [{i}.0,")));
        assert!(pushed.elapsed() < Duration::from_millis(500), "{i} delayed");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    while let Ok(event) = events.try_recv() {
        let late =
            matches!(&event, NodeEvent::MessageReceived { line, .. } if &**line == "ping late");
        assert!(!late, "request taken before the snapshot was sent");
    }

    // the snapshot of the moment of the activation, then what was published since
    let mut lines = tokio::io::BufReader::new(stuck);
    let mut next = async || {
        let mut line = String::new();
        let read = tokio::io::AsyncBufReadExt::read_line(&mut lines, &mut line);
        let read = tokio::time::timeout(Duration::from_secs(10), read).await;
        assert!(read.expect("no line").unwrap() > 0, "connection closed");
        line
    };
    for i in 0..BIG {
        assert!(is_big(&next().await, i), "{i}");
    }
    assert_eq!(next().await, "active big\n");
    assert!(next().await.starts_with("update big:p0 [\"new\","));
    assert!(next().await.starts_with("update big:p39 [\"new\","));
    assert!(next().await.starts_with("pong late "));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stalled_snapshot_ends_with_the_connection() {
    let limit = MIB;
    let build = || {
        let builder = node(Arc::new(Sim::default())).max_outgoing_bytes(limit);
        start(builder.module(big()).unwrap().module(strings()).unwrap())
    };
    let activated = |e| matches!(e, NodeEvent::ClientActivated { .. }).then_some(());

    // updates have their own limit, also behind a snapshot
    let n = build();
    let mut events = n.subscribe();
    let _stuck = stuck_client(n.local_addr(), true).await;
    event(&mut events, activated).await;
    let chunk = "y".repeat(limit / 4);
    for _ in 0..3 {
        n.update("s", "text", Value::String(chunk.clone())).unwrap();
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    n.update("s", "text", Value::String(chunk)).unwrap();
    let mut announced = 0;
    loop {
        let sent = event(&mut events, |e| match e {
            NodeEvent::MessageSent { .. } => Some(true),
            NodeEvent::ClientDisconnected { reason, .. } => {
                assert_eq!(reason, "too much unread data");
                Some(false)
            }
            _ => None,
        });
        if !sent.await {
            break;
        }
        announced += 1;
    }
    assert!(announced < BIG, "{announced} of {BIG} lines announced");
    tokio::time::sleep(Duration::from_millis(100)).await;
    while let Ok(event) = events.try_recv() {
        let sent = matches!(event, NodeEvent::MessageSent { .. });
        assert!(!sent, "announced after the end");
    }

    // a stopping node does not wait for the client
    let n = build();
    let mut events = n.subscribe();
    let _stuck = stuck_client(n.local_addr(), true).await;
    event(&mut events, activated).await;
    tokio::time::timeout(Duration::from_secs(5), n.stop())
        .await
        .expect("the node did not stop");
}
