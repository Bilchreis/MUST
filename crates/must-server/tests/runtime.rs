// SPDX-License-Identifier: LGPL-3.0-or-later

//! End-to-end tests of the scenarios in specs/sec-node-runtime (except slow clients).

mod common;

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use common::{Client, Sim, error_class, kelvin, node, parse, sensor, status};
use must_server::{Module, NodeBuilder, NodeEvent, Parameter, RunningNode, StartError};
use must_types::Value;
use serde_json::json;
use tokio::runtime::Handle;

fn start(builder: NodeBuilder) -> RunningNode {
    builder.build().unwrap().spawn(&Handle::current()).unwrap()
}

async fn activate(c: &mut Client) {
    c.send("activate").await;
    while c.line().await != "active" {}
}

// --- 4.1 module actor: handlers, cache, timeouts, panics

#[tokio::test]
async fn failed_read_becomes_error_update() {
    let n = start(node(Arc::new(Sim::default())));
    let mut watcher = Client::connect(n.local_addr()).await;
    activate(&mut watcher).await;
    let mut c = Client::connect(n.local_addr()).await;
    c.request("read t1:broken").await;
    let line = watcher.line().await;
    assert!(
        line.starts_with("error_update t1:broken [\"HardwareError\""),
        "{line}"
    );
    // a client activating later gets the error among its initial updates
    c.send("activate").await;
    let mut initial = Vec::new();
    loop {
        let line = c.line().await;
        if line == "active" {
            break;
        }
        initial.push(line);
    }
    assert!(
        initial
            .iter()
            .any(|l| l.starts_with("error_update t1:broken [\"HardwareError\"")),
        "{initial:?}"
    );
}

#[tokio::test]
async fn activation_does_not_hit_the_hardware() {
    let sim = Arc::new(Sim::default());
    let n = start(node(Arc::clone(&sim)));
    let mut c = Client::connect(n.local_addr()).await;
    activate(&mut c).await;
    assert_eq!(sim.reads.load(Ordering::SeqCst), 0);
    // a read of a normal parameter does call the handler, and updates the cache
    c.request("read t1:value").await;
    assert_eq!(sim.reads.load(Ordering::SeqCst), 1);
}

/// The lines a client gets for an activation request, up to and without its reply.
async fn initial_reports(c: &mut Client, request: &str) -> Vec<String> {
    let reply = request.replacen("activate", "active", 1);
    c.send(request).await;
    let mut lines = Vec::new();
    loop {
        let line = c.line().await;
        if line == reply {
            return lines;
        }
        lines.push(line);
    }
}

#[tokio::test]
async fn activation_during_startup_reports_missing_values() {
    let sim = Arc::new(Sim::default());
    let module = Module::new("m", "x")
        .interface_classes([])
        .parameter(Parameter::new(
            "hang",
            kelvin(),
            "the startup read never ends",
        ))
        .unwrap()
        .parameter(Parameter::new("limit", kelvin(), "constant").constant(5.0))
        .unwrap()
        .no_polling()
        .handler_arc(Arc::clone(&sim) as Arc<dyn must_server::ModuleHandler>);
    let n = start(
        NodeBuilder::new("x", "y")
            .log_files(must_server::logfiles::LogFiles::off())
            .discovery(must_server::Discovery::off())
            .bind(SocketAddr::from(([127, 0, 0, 1], 0)))
            .module(module)
            .unwrap(),
    );
    tokio::time::timeout(Duration::from_secs(5), async {
        while sim.reads.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the startup read");
    let mut events = n.subscribe();

    let mut a = Client::connect(n.local_addr()).await;
    let mut b = Client::connect(n.local_addr()).await;
    for (client, request) in [(&mut a, "activate"), (&mut b, "activate m")] {
        let initial = initial_reports(client, request).await;
        assert_eq!(initial.len(), 1, "{initial:?}");
        assert!(
            initial[0].starts_with("error_update m:hang [\"ReadFailed\","),
            "{initial:?}"
        );
    }
    assert_eq!(sim.reads.load(Ordering::SeqCst), 1, "no read on activation");
    // the error is not a state of the parameter: neither the other client nor the
    // application hears of it
    assert_eq!(a.try_line(Duration::from_millis(200)).await, None);
    while let Ok(event) = events.try_recv() {
        assert!(!matches!(event, NodeEvent::Updated { .. }), "{event:?}");
    }

    n.update("m", "hang", Value::Double(1.5)).unwrap();
    for client in [&mut a, &mut b] {
        assert!(client.line().await.starts_with("update m:hang [1.5,"));
    }
}

#[tokio::test]
async fn activation_reports_every_parameter_once() {
    let sim = Arc::new(Sim::default());
    let n = start(node(Arc::clone(&sim)));
    let mut c = Client::connect(n.local_addr()).await;
    c.request("read t1:broken").await;
    // twice: the first activation leaves nothing behind that changes the second
    for _ in 0..2 {
        let initial = initial_reports(&mut c, "activate").await;
        let reports: Vec<_> = initial.iter().map(|line| parse(line)).collect();
        let of = |spec: &str| {
            let mut found = reports.iter().filter(|(_, s, _)| s == spec);
            let report = found
                .next()
                .map(|(action, _, data)| (action.as_str(), data));
            assert!(found.next().is_none(), "{spec} sent twice");
            report
        };
        assert_eq!(of("t2:value").unwrap().0, "update");
        let (action, data) = of("t1:broken").unwrap();
        assert_eq!(
            (action, &data[0]),
            ("error_update", &json!("HardwareError"))
        );
        let (action, data) = of("t1:hang").unwrap();
        assert_eq!((action, &data[0]), ("error_update", &json!("ReadFailed")));
        assert_eq!(of("t1:serial"), None, "a constant has no updates");
        // all parameters of `t1` but the constant, and the two of `t2`
        assert_eq!(reports.len(), 13, "{initial:?}");
    }
    assert_eq!(
        sim.reads.load(Ordering::SeqCst),
        1,
        "only the client's read"
    );
}

#[tokio::test]
async fn cached_and_constant_parameters() {
    let sim = Arc::new(Sim::default());
    let n = start(node(Arc::clone(&sim)));
    let mut c = Client::connect(n.local_addr()).await;
    // answered on purpose, though SECoP says a constant cannot be read (#75)
    let (action, _, data) = parse(&c.request("read t1:serial").await);
    assert_eq!((action.as_str(), &data[0]), ("reply", &json!("SN-1")));
    let (_, _, data) = parse(&c.request("read t1:target_max").await);
    assert_eq!(data[0], json!(200.0));
    let (_, _, data) = parse(&c.request("read t2:value").await);
    assert_eq!(data[0], json!(4.2));
    assert_eq!(
        sim.reads.load(Ordering::SeqCst),
        0,
        "no handler call for constant or cached"
    );
}

#[tokio::test]
async fn startup_reads_fill_the_cache() {
    let sim = Arc::new(Sim::default());
    let module = Module::new("m", "x")
        .interface_classes(["Readable"])
        .parameter(Parameter::new("value", kelvin(), "v"))
        .unwrap()
        .parameter(Parameter::new("status", common::status_info(), "s"))
        .unwrap()
        .handler_arc(Arc::clone(&sim) as Arc<dyn must_server::ModuleHandler>);
    let n = start(
        NodeBuilder::new("x", "y")
            .log_files(must_server::logfiles::LogFiles::off())
            .bind(SocketAddr::from(([127, 0, 0, 1], 0)))
            .module(module)
            .unwrap(),
    );
    let mut events = n.subscribe();
    let mut seen = 0;
    while seen < 2 {
        if let NodeEvent::Updated { .. } = events.recv().await.unwrap() {
            seen += 1;
        }
    }
    let mut c = Client::connect(n.local_addr()).await;
    c.send("activate").await;
    assert!(c.line().await.starts_with("update m:value [295.0,{\"t\":"));
    assert!(
        c.line()
            .await
            .starts_with("update m:status [[100,\"idle\"],")
    );
    assert_eq!(c.line().await, "active");
}

#[tokio::test]
async fn startup_reads_of_a_module_with_more_parameters_than_jobs() {
    // more than twice the jobs a module holds, so the startup reads cannot all be queued
    // at once
    const EXTRA: usize = 200;
    let sim = Arc::new(Sim::default());
    let mut module = Module::new("m", "x")
        .interface_classes(["Readable"])
        .parameter(Parameter::new("value", kelvin(), "v"))
        .unwrap()
        .parameter(Parameter::new("status", common::status_info(), "s"))
        .unwrap()
        .no_polling()
        .handler_arc(Arc::clone(&sim) as Arc<dyn must_server::ModuleHandler>);
    for i in 0..EXTRA {
        module = module
            .parameter(Parameter::new(&format!("p{i}"), kelvin(), "x"))
            .unwrap();
    }
    let n = start(
        NodeBuilder::new("x", "y")
            .log_files(must_server::logfiles::LogFiles::off())
            .bind(SocketAddr::from(([127, 0, 0, 1], 0)))
            .module(module)
            .unwrap(),
    );
    let all = EXTRA + 2;
    let read = tokio::time::timeout(Duration::from_secs(5), async {
        while sim.reads.load(Ordering::SeqCst) < all {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    assert!(
        read.is_ok(),
        "{} of {all} parameters read",
        sim.reads.load(Ordering::SeqCst)
    );
    let mut c = Client::connect(n.local_addr()).await;
    c.send("activate").await;
    let mut updates = 0;
    while c.line().await != "active" {
        updates += 1;
    }
    assert_eq!(updates, all, "an initial update for every parameter");
}

#[tokio::test]
async fn hanging_handler_times_out() {
    let n = start(node(Arc::new(Sim::default())).timeout(0.5));
    let mut c = Client::connect(n.local_addr()).await;
    let mut other = Client::connect(n.local_addr()).await;
    let started = Instant::now();
    c.send("read t1:hang").await;
    // a concurrent ping on another connection is answered immediately
    other.send("ping 1").await;
    assert!(other.line().await.starts_with("pong 1 "));
    assert!(started.elapsed() < Duration::from_millis(200));
    let line = c.line().await;
    assert_eq!(error_class(&line), "TimeoutError");
    let elapsed = started.elapsed();
    assert!(
        elapsed >= Duration::from_millis(450) && elapsed < Duration::from_secs(2),
        "{elapsed:?}"
    );
    // the module works again afterwards
    assert!(
        c.request("read t1:value")
            .await
            .starts_with("reply t1:value")
    );
}

#[tokio::test]
async fn panicking_handler_becomes_internal_error() {
    let n = start(node(Arc::new(Sim::default())));
    let mut c = Client::connect(n.local_addr()).await;
    assert_eq!(
        error_class(&c.request("read t1:panic").await),
        "InternalError"
    );
    assert!(
        c.request("read t1:value")
            .await
            .starts_with("reply t1:value")
    );
}

#[tokio::test]
async fn two_modules_in_parallel() {
    let sim = Arc::new(Sim::default());
    let slow_module = Module::new("a", "slow")
        .interface_classes([])
        .parameter(Parameter::new("slow", kelvin(), "x"))
        .unwrap()
        .handler_arc(Arc::clone(&sim) as Arc<dyn must_server::ModuleHandler>);
    let n = start(
        NodeBuilder::new("x", "y")
            .log_files(must_server::logfiles::LogFiles::off())
            .bind(SocketAddr::from(([127, 0, 0, 1], 0)))
            .initial_read(false)
            .module(slow_module)
            .unwrap()
            .module(sensor("b"))
            .unwrap(),
    );
    let mut c1 = Client::connect(n.local_addr()).await;
    let mut c2 = Client::connect(n.local_addr()).await;
    c1.send("read a:slow").await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    let started = Instant::now();
    assert!(
        c2.request("read b:value")
            .await
            .starts_with("reply b:value")
    );
    assert!(
        started.elapsed() < Duration::from_millis(200),
        "b waited for a"
    );
    assert!(c1.line().await.starts_with("reply a:slow"));
}

#[tokio::test]
async fn requests_of_one_connection_in_order() {
    let n = start(node(Arc::new(Sim::default())));
    let mut c = Client::connect(n.local_addr()).await;
    c.send("read t1:slow").await;
    c.send("ping 2").await;
    assert!(c.line().await.starts_with("reply t1:slow"));
    assert!(c.line().await.starts_with("pong 2 "));
}

// --- 4.2 ordering

#[tokio::test]
async fn status_update_before_changed() {
    let n = start(node(Arc::new(Sim::default())));
    let mut watcher = Client::connect(n.local_addr()).await;
    activate(&mut watcher).await;
    let mut c = Client::connect(n.local_addr()).await;
    activate(&mut c).await;
    c.send("change t1:target 5").await;
    for client in [&mut c, &mut watcher] {
        assert!(
            client
                .line()
                .await
                .starts_with("update t1:status [[300,\"ramping\"],")
        );
        assert!(client.line().await.starts_with("update t1:target [5.0,"));
    }
    assert!(c.line().await.starts_with("changed t1:target [5.0,"));
}

#[tokio::test]
async fn command_side_effects_before_done() {
    let n = start(node(Arc::new(Sim::default())));
    let mut c = Client::connect(n.local_addr()).await;
    activate(&mut c).await;
    c.send("do t1:stop").await;
    assert!(
        c.line()
            .await
            .starts_with("update t1:status [[100,\"stopped\"],")
    );
    assert!(c.line().await.starts_with("done t1:stop [null,"));
}

/// While values are pushed during `activate`, a client gets every parameter exactly once
/// before `active`, and afterwards every later value exactly once and in order: none is
/// lost or repeated across the activation.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn activation_neither_loses_nor_repeats_updates() {
    const PUSHES: u32 = 2000;
    let n = start(node(Arc::new(Sim::default())));
    let pusher = n.clone();
    let mut c = Client::connect(n.local_addr()).await;
    let push = tokio::spawn(async move {
        for i in 1..=PUSHES {
            pusher
                .update("t2", "value", Value::Double(f64::from(i)))
                .unwrap();
            if i % 16 == 0 {
                tokio::task::yield_now().await;
            }
        }
    });
    c.send("activate").await;

    let mut initial = std::collections::HashMap::new();
    loop {
        let line = c.line().await;
        if line == "active" {
            break;
        }
        let (action, spec, data) = parse(&line);
        if action == "error_update" {
            // a parameter nothing was read or pushed for yet
            assert_eq!(data[0], json!("ReadFailed"), "{line}");
        } else {
            assert_eq!(action, "update", "{line}");
        }
        let previous = initial.insert(spec.clone(), data);
        assert!(previous.is_none(), "{spec} sent twice before active");
    }
    for spec in [
        "t1:value",
        "t1:status",
        "t1:target",
        "t1:target_max",
        "t2:value",
        "t2:status",
    ] {
        assert!(initial.contains_key(spec), "{spec} missing before active");
        assert_ne!(initial[spec][0], json!("ReadFailed"), "{spec} has a value");
    }
    // the pushed values are 1, 2, ...; any other snapshot value (the initial 4.2) means
    // the client activated before the first push
    let mut last = initial["t2:value"][0]
        .as_f64()
        .filter(|v| v.fract() == 0.0 && *v >= 1.0)
        .unwrap_or(0.0);
    while last < f64::from(PUSHES) {
        let (action, spec, data) = parse(&c.line().await);
        if action != "update" || spec != "t2:value" {
            continue;
        }
        let value = data[0].as_f64().unwrap();
        assert_eq!(value, last + 1.0, "an update was lost or repeated");
        last = value;
    }
    push.await.unwrap();
}

// --- 4.5 polling and pushes

#[tokio::test]
async fn application_push_reaches_only_activated_clients() {
    let n = start(node(Arc::new(Sim::default())));
    let mut a = Client::connect(n.local_addr()).await;
    let mut b = Client::connect(n.local_addr()).await;
    let mut idle = Client::connect(n.local_addr()).await;
    activate(&mut a).await;
    activate(&mut b).await;
    n.update(
        "t1",
        "value",
        must_server::Reading::new(Value::Double(295.2)),
    )
    .unwrap();
    for client in [&mut a, &mut b] {
        assert!(client.line().await.starts_with("update t1:value [295.2,"));
    }
    assert_eq!(idle.try_line(Duration::from_millis(300)).await, None);
    // pushes are checked against the datainfo
    assert!(
        n.update("t1", "value", Value::String("hot".into()))
            .is_err()
    );
    assert!(n.update("t1", "nope", Value::Double(1.0)).is_err());
}

#[tokio::test]
async fn polled_values_reach_activated_clients() {
    let sim = Arc::new(Sim::default());
    let module = common::controller(Arc::clone(&sim));
    let fast = Module::new("p", "polled")
        .interface_classes([])
        .parameter(Parameter::new("value", kelvin(), "v").poll_interval(Duration::from_millis(100)))
        .unwrap()
        .handler_arc(sim as Arc<dyn must_server::ModuleHandler>);
    let n = start(
        NodeBuilder::new("x", "y")
            .log_files(must_server::logfiles::LogFiles::off())
            .bind(SocketAddr::from(([127, 0, 0, 1], 0)))
            .initial_read(false)
            .module(module)
            .unwrap()
            .module(fast)
            .unwrap(),
    );
    let mut c = Client::connect(n.local_addr()).await;
    c.send("activate p").await;
    // the first poll may or may not have come before the activation
    let initial = c.line().await;
    assert!(
        initial.starts_with("error_update p:value [\"ReadFailed\",")
            || initial.starts_with("update p:value [295.0,"),
        "{initial}"
    );
    assert_eq!(c.line().await, "active p");
    assert!(c.line().await.starts_with("update p:value [295.0,"));
    assert!(c.line().await.starts_with("update p:value [295.0,"));
}

// --- 4.6 lifecycle

#[tokio::test]
async fn port_in_use() {
    let n = start(node(Arc::new(Sim::default())));
    let taken = n.local_addr();
    let err = node(Arc::new(Sim::default()))
        .bind(taken)
        .build()
        .unwrap()
        .spawn(&Handle::current());
    let Err(StartError::Bind { addr, .. }) = err else {
        panic!("second node started")
    };
    assert_eq!(addr, taken);
    assert!(err.unwrap_err().to_string().contains(&taken.to_string()));
}

#[tokio::test]
async fn stop_one_of_two_nodes() {
    let first = start(node(Arc::new(Sim::default())));
    let second = start(node(Arc::new(Sim::default())));
    let mut c1 = Client::connect(first.local_addr()).await;
    let mut c2 = Client::connect(second.local_addr()).await;
    assert!(c1.request("ping a").await.starts_with("pong a"));

    let mut events = first.subscribe();
    first.stop().await;
    assert!(
        c1.is_closed(Duration::from_secs(2)).await,
        "client of the stopped node disconnected"
    );
    assert!(
        tokio::net::TcpStream::connect(first.local_addr())
            .await
            .is_err(),
        "port closed"
    );
    let mut saw_stopped = false;
    while let Ok(event) = events.try_recv() {
        saw_stopped |= event == NodeEvent::Stopped;
    }
    assert!(saw_stopped);

    assert!(
        c2.request("ping b").await.starts_with("pong b"),
        "the other node keeps working"
    );
    assert!(
        c2.request("read t1:value")
            .await
            .starts_with("reply t1:value")
    );
}

#[test]
fn library_owned_runtime() {
    // no tokio runtime here: `start` uses the library's own
    let n = node(Arc::new(Sim::default()))
        .build()
        .unwrap()
        .start()
        .unwrap();
    let addr = n.local_addr();
    let reply = std::thread::spawn(move || {
        use std::io::{BufRead, BufReader, Write};
        let mut s = std::net::TcpStream::connect(addr).unwrap();
        s.write_all(b"read t1:value\n").unwrap();
        let mut line = String::new();
        BufReader::new(s).read_line(&mut line).unwrap();
        line
    })
    .join()
    .unwrap();
    assert!(reply.starts_with("reply t1:value"), "{reply}");
    n.stop_blocking();
    assert!(std::net::TcpStream::connect(addr).is_err());
}

/// Keeps a publisher from its first read, as a handler feeding a background task would.
#[derive(Default)]
struct Keeper {
    publisher: std::sync::OnceLock<must_server::Publisher>,
}

#[async_trait::async_trait]
impl must_server::ModuleHandler for Keeper {
    async fn read(&self, ctx: &must_server::Ctx, _parameter: &str) -> must_server::HandlerResult {
        let _ = self.publisher.set(ctx.publisher());
        Ok(Value::Double(1.0).into())
    }
}

#[tokio::test]
async fn stored_publisher_does_not_keep_the_node_alive() {
    let keeper = Arc::new(Keeper::default());
    let n = start(
        NodeBuilder::new("keeper", "a node")
            .bind(SocketAddr::from(([127, 0, 0, 1], 0)))
            .initial_read(false)
            .monitored(false)
            .log_files(must_server::logfiles::LogFiles::off())
            .discovery(must_server::Discovery::off())
            .module(
                Module::new("m", "a module")
                    .interface_classes(["Readable"])
                    .handler_arc(Arc::clone(&keeper) as Arc<dyn must_server::ModuleHandler>)
                    .parameter(Parameter::new("value", kelvin(), "value"))
                    .unwrap()
                    .parameter(
                        Parameter::new("status", common::status_info(), "status")
                            .initial_value(status(100, "ok")),
                    )
                    .unwrap()
                    .no_polling(),
            )
            .unwrap(),
    );
    let mut c = Client::connect(n.local_addr()).await;
    assert!(c.request("read m:value").await.starts_with("reply m:value"));
    let publisher = keeper.publisher.get().expect("kept on the read").clone();

    activate(&mut c).await;
    publisher.update("value", Value::Double(42.0)).unwrap();
    let line = c.line().await;
    assert!(line.starts_with("update m:value [42"), "{line}");

    n.stop().await;
    drop(n);
    let gone = tokio::time::timeout(Duration::from_secs(5), async {
        while publisher.update("value", Value::Double(1.0)).is_ok() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    assert!(
        gone.is_ok(),
        "the node was freed although the handler keeps a publisher"
    );
}

// --- matrix parameters

/// A camera whose `image` is a `<f4` matrix of up to 4×4 elements.
#[derive(Default)]
struct Camera {
    changes: std::sync::atomic::AtomicUsize,
}

fn image_info() -> must_types::DataInfo {
    common::di(
        json!({"type": "matrix", "elementtype": "<f4", "names": ["x", "y"], "maxlen": [4, 4]}),
    )
}

#[async_trait::async_trait]
impl must_server::ModuleHandler for Camera {
    async fn read(&self, _ctx: &must_server::Ctx, parameter: &str) -> must_server::HandlerResult {
        let must_types::DataInfo::Matrix(info) = image_info() else {
            unreachable!()
        };
        match parameter {
            "image" => Ok(info
                .from_f64s(&[2, 3], &[1.0, 2.0, 3.0, 4.0, 5.0, 6.0])
                .unwrap()
                .into()),
            _ => Ok(status(100, "idle").into()),
        }
    }

    async fn change(
        &self,
        _ctx: &must_server::Ctx,
        _parameter: &str,
        value: Value,
    ) -> must_server::HandlerResult {
        self.changes.fetch_add(1, Ordering::SeqCst);
        Ok(value.into())
    }
}

#[tokio::test]
async fn matrix_parameter() {
    let camera = Arc::new(Camera::default());
    let module = Module::new("cam", "a camera")
        .interface_classes(["Readable"])
        .parameter(Parameter::new("value", kelvin(), "sensor temperature").cached())
        .unwrap()
        .parameter(Parameter::new("status", common::status_info(), "status"))
        .unwrap()
        .parameter(Parameter::new("image", image_info(), "the picture").writable())
        .unwrap()
        .no_polling()
        .handler_arc(Arc::clone(&camera) as Arc<dyn must_server::ModuleHandler>);
    let n = start(
        NodeBuilder::new("x", "y")
            .log_files(must_server::logfiles::LogFiles::off())
            .discovery(must_server::Discovery::off())
            .initial_read(false)
            .bind(SocketAddr::from(([127, 0, 0, 1], 0)))
            .module(module)
            .unwrap(),
    );
    let mut c = Client::connect(n.local_addr()).await;

    let (_, _, describe) = parse(&c.request("describe").await);
    assert_eq!(
        describe["modules"]["cam"]["accessibles"]["image"]["datainfo"],
        image_info().to_json()
    );

    let (action, spec, data) = parse(&c.request("read cam:image").await);
    assert_eq!((action.as_str(), spec.as_str()), ("reply", "cam:image"));
    assert_eq!(
        data[0],
        json!({"len": [2, 3], "blob": "AACAPwAAAEAAAEBAAACAQAAAoEAAAMBA"})
    );

    // 5 elements along x, at most 4 allowed; the 20 bytes fit the lengths
    let blob = format!("{}=", "A".repeat(27));
    let line = c
        .request(&format!(
            "change cam:image {{\"len\": [5, 1], \"blob\": \"{blob}\"}}"
        ))
        .await;
    assert_eq!(error_class(&line), "RangeError", "{line}");
    assert_eq!(camera.changes.load(Ordering::SeqCst), 0);

    let line = c
        .request("change cam:image {\"len\": [1, 1], \"blob\": \"AACAPw==\"}")
        .await;
    let (action, _, data) = parse(&line);
    assert_eq!(action, "changed", "{line}");
    assert_eq!(data[0], json!({"len": [1, 1], "blob": "AACAPw=="}));
    assert_eq!(camera.changes.load(Ordering::SeqCst), 1);
}
