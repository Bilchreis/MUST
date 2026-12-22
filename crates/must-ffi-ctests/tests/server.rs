// SPDX-License-Identifier: LGPL-3.0-or-later

//! Runs the C tests of the `SECoP_S_*` functions (c/server.c) and checks the nodes they
//! build over TCP, as a SECoP client would.

mod common;

use std::ffi::{CStr, c_int};
use std::time::{Duration, Instant};

use common::{Client, closed, data, free_port, serial};
use must_ffi_ctests::server as c;

fn check(test: &str, line: c_int) {
    assert_eq!(line, 0, "C test {test} failed at c/server.c line {line}");
}

fn done(context: &CStr) {
    // SAFETY: a C test taking a NUL-terminated string
    check("done", unsafe { c::ctest_server_done(context.as_ptr()) });
}

#[test]
fn basics() {
    let _serial = serial();
    // SAFETY: a C test without arguments
    check("basics", unsafe { c::ctest_server_basics() });
}

#[test]
fn shall_example() {
    let _serial = serial();
    let port = free_port();
    // SAFETY: a C test with a port argument
    check("example", unsafe { c::ctest_server_example(port) });
    let description = Client::connect(port).describe();
    assert_eq!(description["equipment_id"], "my_node");
    let value = &description["modules"]["mod1"]["accessibles"]["value"];
    assert_eq!(value["description"], "actual value");
    assert_eq!(value["datainfo"]["type"], "double");
    assert_eq!(value["datainfo"]["unit"], "mm");
    done(c"example");
    assert!(closed(port));
}

#[test]
fn two_contexts_and_done_for_one() {
    let _serial = serial();
    let (port1, port2) = (free_port(), free_port());
    // SAFETY: a C test with port arguments
    check("two_contexts", unsafe {
        c::ctest_server_two_contexts(port1, port2)
    });
    let node1 = Client::connect(port1).describe();
    let node2 = Client::connect(port2).describe();
    assert_eq!(node1["modules"]["m1"]["description"], "module of id1");
    assert_eq!(node1["modules"]["m1"]["_tag"], "one");
    assert_eq!(
        node1["modules"]["m1"]["accessibles"]["value"]["description"],
        "value of id1"
    );
    assert_eq!(node2["modules"]["m2"]["description"], "module of id2");
    assert_eq!(
        node2["modules"]["m2"]["accessibles"]["value"]["datainfo"]["type"],
        "int"
    );

    let mut client1 = Client::connect(port1);
    // SAFETY: a C test taking a NUL-terminated string
    check("done_nodes", unsafe {
        c::ctest_server_done_nodes(c"id2".as_ptr())
    });
    assert!(closed(port2), "the node of id2 stopped");
    assert!(client1.request("ping p").starts_with("pong p"));
    assert_eq!(Client::connect(port1).describe()["equipment_id"], "node1");
    done(c"id2");
    done(c"id1");
    assert!(closed(port1));
}

#[test]
fn two_threads_build_at_the_same_time() {
    let _serial = serial();
    let (port1, port2) = (free_port(), free_port());
    let build = |context: &'static CStr, node: &'static CStr, port| {
        std::thread::spawn(move || {
            // SAFETY: a C test taking NUL-terminated strings and a port
            unsafe { c::ctest_server_build_many(context.as_ptr(), node.as_ptr(), port) }
        })
    };
    let a = build(c"ctxa", c"nodea", port1);
    let b = build(c"ctxb", c"nodeb", port2);
    check("build_many a", a.join().unwrap());
    check("build_many b", b.join().unwrap());
    for (port, context) in [(port1, "ctxa"), (port2, "ctxb")] {
        let description = Client::connect(port).describe();
        let modules = description["modules"].as_object().unwrap();
        assert_eq!(modules.len(), 20);
        for module in modules.values() {
            assert_eq!(module["description"], context);
            assert_eq!(module["accessibles"]["value"]["description"], context);
        }
    }
    done(c"ctxa");
    done(c"ctxb");
}

#[test]
fn validation_failure_and_warnings() {
    let _serial = serial();
    let port = free_port();
    // SAFETY: a C test with a port argument
    check("validation_fails", unsafe {
        c::ctest_server_validation_fails(port)
    });
    assert!(closed(port), "an invalid node does not listen");
    // SAFETY: a C test without arguments
    check("validation_fixed", unsafe {
        c::ctest_server_validation_fixed()
    });
    let description = Client::connect(port).describe();
    let module = &description["modules"]["m"];
    assert_eq!(module["description"], "now with description");
    assert_eq!(module["myprop"], "x", "custom property published as given");
    assert_eq!(module["visibility"], "advanced");
    assert_eq!(module["accessibles"]["value"]["_flag"], true);
    done(c"val");
}

#[test]
fn callbacks() {
    let _serial = serial();
    let port = free_port();
    // SAFETY: a C test with a port argument
    check("callbacks", unsafe { c::ctest_server_callbacks(port) });
    let mut client = Client::connect(port);

    // getter with uncertainty
    let reply = client.request("read mod1:value");
    assert!(reply.starts_with("reply mod1:value "), "{reply}");
    let report = data(&reply);
    assert_eq!(report[0], 4.2);
    assert_eq!(report[1]["e"], 0.1);
    assert!(report[1]["t"].as_f64().unwrap() > 1.0e9);

    // setter and getter with timestamp
    let reply = client.request("change mod1:target 5");
    assert!(reply.starts_with("changed mod1:target "), "{reply}");
    assert_eq!(data(&reply)[0], 5.0);
    let reply = client.request("read mod1:target");
    assert_eq!(data(&reply)[0], 5.0);
    assert_eq!(data(&reply)[1]["t"], 1000.5);

    // an error code of the setter
    let reply = client.request("change mod1:target 500");
    assert!(reply.starts_with("error_change mod1:target "), "{reply}");
    assert_eq!(data(&reply)[0], "IsBusy");

    // commands
    let reply = client.request("do mod1:reset");
    assert!(reply.starts_with("done mod1:reset "), "{reply}");
    let reply = client.request("do mod1:plus1 2");
    assert_eq!(data(&reply)[0], 3.0);

    // a slow callback does not hold up other modules
    let mut slow = Client::connect(port);
    slow.send("read slow:value");
    std::thread::sleep(Duration::from_millis(100));
    let start = Instant::now();
    let reply = client.request("read mod1:value");
    assert!(reply.starts_with("reply mod1:value "));
    assert!(start.elapsed() < Duration::from_millis(500));
    assert!(slow.recv().starts_with("reply slow:value "));

    // pollinterval: the getter is called and the result sent as update
    let mut active = Client::connect(port);
    active.send("activate counter");
    active.recv_until("active");
    let first = data(&active.recv_until("update counter:value "))[0]
        .as_i64()
        .unwrap();
    let second = data(&active.recv_until("update counter:value "))[0]
        .as_i64()
        .unwrap();
    assert!(second > first);

    done(c"cb");
    assert!(closed(port));
}

fn poll_count(parameter: &CStr) -> c_int {
    // SAFETY: a C helper taking a NUL-terminated string
    unsafe { c::ctest_server_poll_count(parameter.as_ptr()) }
}

/// Reads per parameter during `d`.
fn reads_during(d: Duration) -> [c_int; 4] {
    let params = [c"value", c"status", c"target", c"ramp"];
    let before = params.map(poll_count);
    std::thread::sleep(d);
    let after = params.map(poll_count);
    std::array::from_fn(|i| after[i] - before[i])
}

/// Builds the C test module `drv` in the given poll configuration (see c/server.c) and
/// lets its startup reads pass.
fn poll_config(port: u16, mode: c_int) {
    // SAFETY: a C test with a port and a mode
    check("poll_config", unsafe {
        c::ctest_server_poll_config(port, mode)
    });
    std::thread::sleep(Duration::from_millis(300));
}

#[test]
fn module_property_polls_all_parameters() {
    let _serial = serial();
    let port = free_port();
    poll_config(port, 0);
    let [value, status, target, ramp] = reads_during(Duration::from_secs(2));
    // no tiers with SHALL's property: target is polled like value and status
    for (name, reads) in [("value", value), ("status", status), ("target", target)] {
        assert!(
            (7..=11).contains(&reads),
            "{name}: about 10 reads, got {reads}"
        );
    }
    assert!((1..=3).contains(&ramp), "ramp's own 1 s wins, got {ramp}");
    done(c"poll");
    assert!(closed(port));
}

#[test]
fn only_parameter_properties() {
    let _serial = serial();
    let port = free_port();
    poll_config(port, 2);
    let [value, status, target, ramp] = reads_during(Duration::from_millis(2500));
    assert_eq!([value, status, target], [0, 0, 0], "only ramp is polled");
    assert!((2..=3).contains(&ramp), "ramp every second, got {ramp}");
    done(c"poll");
    assert!(closed(port));
}

#[test]
fn declared_pollinterval_parameter() {
    let _serial = serial();
    let port = free_port();
    poll_config(port, 1);
    let mut client = Client::connect(port);
    let reply = client.request("read drv:pollinterval");
    assert_eq!(data(&reply)[0], 0.0, "the getter answers reads: {reply}");
    let reply = client.request("change drv:pollinterval 0.05");
    assert!(reply.starts_with("changed drv:pollinterval "), "{reply}");
    assert_eq!(data(&reply)[0], 0.05);
    assert_eq!(
        poll_count(c"pollinterval_sets"),
        1,
        "the setter answers first"
    );
    let [value, status, target, ramp] = reads_during(Duration::from_secs(1));
    for (name, reads) in [("value", value), ("status", status)] {
        assert!(
            (12..=22).contains(&reads),
            "{name}: about 20 reads, got {reads}"
        );
    }
    // the properties are ignored: target and ramp are in the 60 s slow tier
    assert_eq!([target, ramp], [0, 0]);
    done(c"poll");
    assert!(closed(port));
}

#[test]
fn no_poll_configuration() {
    let _serial = serial();
    let port = free_port();
    poll_config(port, 3);
    let [value, status, target, ramp] = reads_during(Duration::from_millis(5000));
    assert_eq!([value, status], [1, 1], "value and status every 5 s");
    assert_eq!([target, ramp], [0, 0], "the rest every 60 s");
    done(c"poll");
    assert!(closed(port));
}

#[test]
fn polling_mode_default_requests() {
    let _serial = serial();
    let port = free_port();
    // SAFETY: a C test with a port argument
    check("poll_default_requests", unsafe {
        c::ctest_server_poll_default_requests(port)
    });
    assert!(closed(port));
}

#[test]
fn missing_functions() {
    let _serial = serial();
    // SAFETY: a C test without arguments
    check("missing_functions", unsafe {
        c::ctest_server_missing_functions()
    });
}

/// Sends a request on another thread, runs a step of the C polling test and returns the
/// reply.
fn poll_step(port: u16, request: &'static str, step: c_int) -> String {
    let client = std::thread::spawn(move || Client::connect(port).request(request));
    // SAFETY: a C test with a step number
    check(&format!("poll step {step}"), unsafe {
        c::ctest_server_poll_step(step)
    });
    client.join().unwrap()
}

#[test]
fn polling() {
    let _serial = serial();
    let port = free_port();
    // SAFETY: a C test with a port argument
    check("polling", unsafe { c::ctest_server_polling(port) });
    // SHALL's 60 s, published to clients
    assert_eq!(Client::connect(port).describe()["timeout"], 60.0);

    let mut active = Client::connect(port);
    active.send("activate mod1");
    let initial = active.recv_until("update mod1:value ");
    assert_eq!(
        data(&initial)[0],
        1.5,
        "the value pushed before nodeComplete"
    );
    active.recv_until("active");

    let reply = poll_step(port, "change mod1:target 500", 1);
    assert!(reply.starts_with("changed mod1:target "), "{reply}");
    assert_eq!(data(&reply)[0], 500.0);

    let reply = poll_step(port, "read mod1:value", 2);
    assert!(reply.starts_with("reply mod1:value "), "{reply}");
    assert_eq!(data(&reply)[0], 2.5);
    assert_eq!(data(&reply)[1]["e"], 0.25);
    assert_eq!(data(&reply)[1]["t"], 1000.5);

    let reply = poll_step(port, "do mod1:go 3", 3);
    assert!(reply.starts_with("done mod1:go "), "{reply}");

    let reply = poll_step(port, "change mod1:target 7", 4);
    assert!(reply.starts_with("error_change mod1:target "), "{reply}");
    assert_eq!(data(&reply)[0], "IsBusy");

    // unanswered: the client gets a timeout, a late answer is refused
    must_ffi::testing::set_poll_timeout(Duration::from_millis(300));
    let reply = poll_step(port, "read mod1:value", 5);
    must_ffi::testing::set_poll_timeout(Duration::from_secs(60));
    assert!(reply.starts_with("error_read mod1:value "), "{reply}");
    assert_eq!(data(&reply)[0], "TimeoutError");
    // SAFETY: a C test with a step number
    check("poll step 6", unsafe { c::ctest_server_poll_step(6) });

    // pushed updates reach activated clients
    // SAFETY: a C test with a step number
    check("poll step 7", unsafe { c::ctest_server_poll_step(7) });
    let update = data(&active.recv_until("update mod1:value [3.5"));
    assert!(update[1]["t"].as_f64().unwrap() > 1.0e9, "NaN means now");
    let update = data(&active.recv_until("update mod1:value "));
    assert_eq!(update[0], 4.5);
    assert_eq!(update[1]["t"], 1234.5);
    assert_eq!(update[1]["e"], 0.5);
    // sizes that count the NUL, or a buffer with text after it, as in SHALL
    assert_eq!(data(&active.recv_until("update mod1:value "))[0], 5.5);
    let update = data(&active.recv_until("update mod1:value "));
    assert_eq!(update[0], 6.5);
    assert_eq!(update[1]["e"], 0.5);
    let reply = poll_step(port, "read mod1:value", 8);
    assert!(reply.starts_with("reply mod1:value "), "{reply}");
    assert_eq!(data(&reply)[0], 7.5);
    assert_eq!(data(&reply)[1]["e"], 0.75);

    done(c"poll");
    assert!(closed(port));
}

#[test]
fn abandoned_request_is_not_handed_out() {
    let _serial = serial();
    let port = free_port();
    // SAFETY: a C test with a step and a port
    check("abandoned", unsafe { c::ctest_server_abandoned(0, port) });
    let mut client = Client::connect(port);
    assert_eq!(client.describe()["timeout"], 0.5, "the host's timeout wins");
    // the node gives up after its timeout, before the 60 s of a polled request
    let reply = client.request("read mod1:value");
    assert!(reply.starts_with("error_read mod1:value "), "{reply}");
    assert_eq!(data(&reply)[0], "TimeoutError");
    // SAFETY: a C test with a step and a port
    check("abandoned step 1", unsafe {
        c::ctest_server_abandoned(1, port)
    });
    done(c"abandon");
    assert!(closed(port));
}

// --- several requests of one module at once

/// `SECoP_S_ACTION_READ` and `SECoP_S_ACTION_CHANGE`.
const ACTION_CHANGE: c_int = 2;
const ACTION_READ: c_int = 1;

fn fetch(name: Option<&CStr>, action: c_int) {
    let name = name.map_or(std::ptr::null(), CStr::as_ptr);
    // SAFETY: a C test taking a NUL-terminated string or NULL
    check("conc_fetch", unsafe { c::ctest_conc_fetch(name, action) });
}

fn nothing_more() {
    // SAFETY: a C test without arguments
    check("conc_none", unsafe { c::ctest_conc_none() });
}

fn answer(name: &CStr, value: &CStr) {
    // SAFETY: a C test taking NUL-terminated strings
    check("conc_answer", unsafe {
        c::ctest_conc_answer(name.as_ptr(), value.as_ptr())
    });
}

/// A polling-mode node of `ctest_conc_build`, and its port.
fn conc_node(kind: c_int) -> u16 {
    let port = free_port();
    // SAFETY: a C test with a port and a number
    check("conc_build", unsafe { c::ctest_conc_build(port, kind) });
    port
}

/// Time for requests sent to reach the library's queue.
fn settle() {
    std::thread::sleep(Duration::from_millis(100));
}

#[test]
fn requests_of_one_module_at_once() {
    let _serial = serial();
    let port = conc_node(0);
    let mut clients = Vec::new();
    for p in 0..4 {
        let mut client = Client::connect(port);
        client.send(&format!("read mod1:p{p}"));
        clients.push(client);
    }
    settle();
    for _ in 0..4 {
        fetch(None, ACTION_READ);
    }
    nothing_more();
    answer(c"cn:mod1:p0", c"0.5");
    answer(c"cn:mod1:p1", c"1.5");
    answer(c"cn:mod1:p2", c"2.5");
    answer(c"cn:mod1:p3", c"3.5");
    for (p, (client, value)) in clients.iter_mut().zip([0.5, 1.5, 2.5, 3.5]).enumerate() {
        let reply = client.recv();
        assert!(reply.starts_with(&format!("reply mod1:p{p} ")), "{reply}");
        assert_eq!(data(&reply)[0], value);
    }
    done(c"conc");
}

#[test]
fn answers_in_any_order() {
    let _serial = serial();
    let port = conc_node(0);
    let (mut c0, mut c1) = (Client::connect(port), Client::connect(port));
    c0.send("read mod1:p0");
    c1.send("read mod1:p1");
    fetch(None, ACTION_READ);
    fetch(None, ACTION_READ);
    answer(c"cn:mod1:p1", c"1.5");
    let reply = c1.recv();
    assert!(reply.starts_with("reply mod1:p1 "), "at once: {reply}");
    answer(c"cn:mod1:p0", c"0.5");
    assert!(c0.recv().starts_with("reply mod1:p0 "));
    done(c"conc");
}

/// A host that never published `target_max` still gets changes of `target`; the limit
/// counts once the host has answered a request for it.
#[test]
fn dynamic_limit_known_only_later() {
    let _serial = serial();
    let port = conc_node(3);
    let (mut c0, mut c1) = (Client::connect(port), Client::connect(port));
    c0.send("change mod1:target 250");
    fetch(Some(c"cn:mod1:target"), ACTION_CHANGE);
    answer(c"cn:mod1:target", c"250");
    assert!(c0.recv().starts_with("changed mod1:target "));

    // while the host works on the limit, other changes are handed out too
    c1.send("change mod1:target_max 200");
    fetch(Some(c"cn:mod1:target_max"), ACTION_CHANGE);
    c0.send("change mod1:target 240");
    fetch(Some(c"cn:mod1:target"), ACTION_CHANGE);
    answer(c"cn:mod1:target_max", c"200");
    assert!(c1.recv().starts_with("changed mod1:target_max "));
    answer(c"cn:mod1:target", c"240");
    assert!(c0.recv().starts_with("changed mod1:target "));

    let reply = c0.request("change mod1:target 250");
    assert!(reply.starts_with("error_change mod1:target "), "{reply}");
    assert_eq!(data(&reply)[0], "RangeError");
    nothing_more();

    // a failed read of the limit suspends it, until there is a value again
    c1.send("read mod1:target_max");
    fetch(Some(c"cn:mod1:target_max"), ACTION_READ);
    // SAFETY: a C test taking a NUL-terminated string and NULL for an error
    check("conc_answer", unsafe {
        c::ctest_conc_answer(c"cn:mod1:target_max".as_ptr(), std::ptr::null())
    });
    assert!(c1.recv().starts_with("error_read mod1:target_max "));
    c0.send("change mod1:target 250");
    fetch(Some(c"cn:mod1:target"), ACTION_CHANGE);
    answer(c"cn:mod1:target", c"250");
    assert!(c0.recv().starts_with("changed mod1:target "));
    c1.send("read mod1:target_max");
    fetch(Some(c"cn:mod1:target_max"), ACTION_READ);
    answer(c"cn:mod1:target_max", c"200");
    assert!(c1.recv().starts_with("reply mod1:target_max "));
    let reply = c0.request("change mod1:target 250");
    assert_eq!(data(&reply)[0], "RangeError", "{reply}");
    nothing_more();
    done(c"conc");
}

#[test]
fn reads_of_one_parameter_merged() {
    let _serial = serial();
    let port = conc_node(0);
    let mut watcher = Client::connect(port);
    watcher.send("activate mod1");
    watcher.recv_until("active");
    let mut clients: Vec<_> = (0..3).map(|_| Client::connect(port)).collect();
    for client in &mut clients {
        client.send("read mod1:p0");
    }
    settle();
    fetch(Some(c"cn:mod1:p0"), ACTION_READ);
    nothing_more();
    answer(c"cn:mod1:p0", c"4.5");
    let replies: Vec<_> = clients.iter_mut().map(|c| data(&c.recv())).collect();
    assert_eq!(replies[0][0], 4.5);
    assert_eq!(replies[0], replies[1]);
    assert_eq!(replies[0], replies[2]);
    let update = watcher.recv();
    assert!(update.starts_with("update mod1:p0 "), "{update}");
    assert_eq!(data(&update), replies[0]);
    watcher.send("ping end");
    let next = watcher.recv();
    assert!(next.starts_with("pong end"), "one update only: {next}");
    done(c"conc");
}

#[test]
fn repeated_read_from_one_client() {
    let _serial = serial();
    let port = conc_node(0);
    let mut client = Client::connect(port);
    client.send("read mod1:p0");
    fetch(Some(c"cn:mod1:p0"), ACTION_READ);
    client.send("read mod1:p0");
    settle();
    nothing_more();
    answer(c"cn:mod1:p0", c"4.5");
    let (first, second) = (data(&client.recv()), data(&client.recv()));
    assert_eq!(first[0], 4.5);
    assert_eq!(first, second);
    done(c"conc");
}

#[test]
fn read_after_changed() {
    let _serial = serial();
    let port = conc_node(0);
    let (mut a, mut b) = (Client::connect(port), Client::connect(port));
    a.send("read mod1:p0");
    fetch(Some(c"cn:mod1:p0"), ACTION_READ);
    b.send("change mod1:target 5");
    fetch(Some(c"cn:mod1:target"), ACTION_CHANGE);
    answer(c"cn:mod1:target", c"5");
    assert!(b.recv().starts_with("changed mod1:target "));
    b.send("read mod1:p0");
    fetch(Some(c"cn:mod1:p0"), ACTION_READ);
    answer(c"cn:mod1:p0", c"2.5");
    assert_eq!(data(&b.recv())[0], 2.5, "the answer to its own request");
    answer(c"cn:mod1:p0", c"1.5");
    assert_eq!(data(&a.recv())[0], 1.5);
    done(c"conc");
}

#[test]
fn poll_of_a_queued_parameter() {
    let _serial = serial();
    let port = conc_node(1);
    let mut watcher = Client::connect(port);
    watcher.send("activate mod1");
    watcher.recv_until("active");
    let mut client = Client::connect(port);
    client.send("read mod1:value");
    fetch(Some(c"cn:mod1:value"), ACTION_READ);
    // ticks fall due every 0.2 s
    std::thread::sleep(Duration::from_millis(500));
    nothing_more();
    answer(c"cn:mod1:value", c"4.5");
    assert!(client.recv().starts_with("reply mod1:value [4.5,"));
    let update = watcher.recv();
    assert!(update.starts_with("update mod1:value [4.5,"), "{update}");
    done(c"conc");
}

#[test]
fn unanswered_read_does_not_block_the_module() {
    let _serial = serial();
    let port = conc_node(0);
    let (mut a, mut b) = (Client::connect(port), Client::connect(port));
    a.send("read mod1:p0");
    fetch(Some(c"cn:mod1:p0"), ACTION_READ);
    b.send("change mod1:target 5");
    fetch(Some(c"cn:mod1:target"), ACTION_CHANGE);
    answer(c"cn:mod1:target", c"5");
    assert!(b.recv().starts_with("changed mod1:target "));
    done(c"conc");
}

#[test]
fn poll_tick_queued_at_once() {
    let _serial = serial();
    let _port = conc_node(2);
    fetch(None, ACTION_READ);
    fetch(None, ACTION_READ);
    fetch(None, ACTION_READ);
    nothing_more();
    done(c"conc");
}

// --- one module at a time in callback mode

fn cb_calls(parameter: &CStr) -> c_int {
    // SAFETY: a C test taking a NUL-terminated string
    unsafe { c::ctest_cb_calls(parameter.as_ptr()) }
}

/// Waits until the getter of `mod1:a` runs.
fn getter_running() {
    let deadline = Instant::now() + Duration::from_secs(5);
    while cb_calls(c"a") == 0 {
        assert!(Instant::now() < deadline, "the getter was not called");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn cb_node() -> u16 {
    let port = free_port();
    // SAFETY: a C test with a port
    check("cb_build", unsafe { c::ctest_cb_build(port) });
    port
}

#[test]
fn one_module_at_a_time_in_callback_mode() {
    let _serial = serial();
    let port = cb_node();
    let (mut a, mut b) = (Client::connect(port), Client::connect(port));
    a.send("read mod1:a");
    getter_running();
    b.send("read mod1:b");
    let reply = Client::connect(port).request("read mod2:c");
    assert!(
        reply.starts_with("reply mod2:c "),
        "another module: {reply}"
    );
    settle();
    assert_eq!(cb_calls(c"b"), 0, "the getter of mod1:a has not returned");
    // SAFETY: a C function without arguments
    unsafe { c::ctest_cb_release() };
    assert!(a.recv().starts_with("reply mod1:a "));
    assert!(b.recv().starts_with("reply mod1:b "));
    done(c"cbc");
}

#[test]
fn reads_in_close_succession_share_a_getter_call() {
    let _serial = serial();
    let port = cb_node();
    let (mut a, mut b) = (Client::connect(port), Client::connect(port));
    a.send("read mod1:a");
    getter_running();
    b.send("read mod1:a");
    settle();
    // SAFETY: a C function without arguments
    unsafe { c::ctest_cb_release() };
    let (first, second) = (data(&a.recv()), data(&b.recv()));
    assert_eq!(first[0], 2.5);
    assert_eq!(first, second);
    assert_eq!(cb_calls(c"a"), 1);
    done(c"cbc");
}

/// A `change` or `check` that waits for a getter that outlived its timeout is held against
/// the limit at the time the setter or check function would be called.
#[test]
fn limit_lowered_while_a_getter_hangs() {
    let _serial = serial();
    for action in ["change", "check"] {
        let port = free_port();
        // SAFETY: a C test with a port
        check("cb_limit_build", unsafe { c::ctest_cb_limit_build(port) });
        let mut client = Client::connect(port);
        // the last parameter: the startup reads are done after it
        let reply = client.request("read mod1:target_max");
        assert_eq!(data(&reply)[0], 200.0, "{reply}");
        // SAFETY: a C function without arguments
        unsafe { c::ctest_cb_hold() };
        client.send("read mod1:a");
        getter_running();
        assert_eq!(data(&client.recv())[0], "TimeoutError");

        client.send(&format!("{action} mod1:target 180"));
        settle();
        // SAFETY: a C test without arguments
        check("cb_lower_limit", unsafe { c::ctest_cb_lower_limit() });
        // SAFETY: a C function without arguments
        unsafe { c::ctest_cb_release() };
        let reply = client.recv();
        assert!(
            reply.starts_with(&format!("error_{action} mod1:target ")),
            "{reply}"
        );
        assert_eq!(data(&reply)[0], "RangeError", "{reply}");
        assert_eq!(cb_calls(c"target"), 0, "the application is not asked");
        let reply = client.request(&format!("{action} mod1:target 120"));
        assert!(
            reply.starts_with("che") || reply.starts_with("changed "),
            "{reply}"
        );
        assert_eq!(cb_calls(c"target"), 1);
        done(c"cbc");
    }
}

fn cb_hang_node(pollinterval: f64) -> u16 {
    let port = free_port();
    // SAFETY: a C test with a port and an interval
    check("cb_hang_build", unsafe {
        c::ctest_cb_hang_build(port, pollinterval)
    });
    port
}

#[test]
fn no_overlap_after_a_timeout() {
    let _serial = serial();
    let port = cb_hang_node(0.0);
    let mut client = Client::connect(port);
    client.send("read mod1:a");
    getter_running();
    let reply = client.recv();
    assert!(reply.starts_with("error_read mod1:a "), "{reply}");
    assert_eq!(data(&reply)[0], "TimeoutError");

    // the getter of mod1:a is still running: nothing else of the module starts
    let reply = client.request("read mod1:b");
    assert_eq!(data(&reply)[0], "TimeoutError", "{reply}");
    let reply = client.request("change mod1:target 1.5");
    assert_eq!(data(&reply)[0], "TimeoutError", "{reply}");
    assert_eq!(cb_calls(c"b"), 0);
    let reply = Client::connect(port).request("read mod2:c");
    assert!(
        reply.starts_with("reply mod2:c "),
        "another module: {reply}"
    );

    // a request waiting when the getter returns goes on
    client.send("read mod1:b");
    // SAFETY: a C function without arguments
    unsafe { c::ctest_cb_release() };
    let reply = client.recv();
    assert!(reply.starts_with("reply mod1:b "), "{reply}");
    settle();
    assert_eq!(cb_calls(c"a"), 1, "the getter was called once");
    assert_eq!(cb_calls(c"target"), 0, "a timed-out change stays undone");
    done(c"cbc");
}

#[test]
fn polling_does_not_pile_up_behind_a_hung_getter() {
    let _serial = serial();
    let port = cb_hang_node(0.1);
    getter_running();
    // several timeouts and poll ticks
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(cb_calls(c"a"), 1);
    assert_eq!(cb_calls(c"b"), 0);
    // SAFETY: a C function without arguments
    unsafe { c::ctest_cb_release() };
    let deadline = Instant::now() + Duration::from_secs(5);
    while cb_calls(c"b") == 0 {
        assert!(Instant::now() < deadline, "polling did not recover");
        std::thread::sleep(Duration::from_millis(5));
    }
    let reply = Client::connect(port).request("read mod1:a");
    assert!(reply.starts_with("reply mod1:a "), "{reply}");
    done(c"cbc");
}

#[test]
fn repeated_read_from_one_client_in_callback_mode() {
    let _serial = serial();
    let port = cb_node();
    let mut client = Client::connect(port);
    client.send("read mod1:a");
    getter_running();
    client.send("read mod1:a");
    settle();
    // SAFETY: a C function without arguments
    unsafe { c::ctest_cb_release() };
    let (first, second) = (data(&client.recv()), data(&client.recv()));
    assert_eq!(first[0], 2.5);
    assert_eq!(first, second);
    assert_eq!(cb_calls(c"a"), 1);
    done(c"cbc");
}

// --- user error codes (MUST addition)

/// Sends `request` and lets the C host answer it with a user error; returns the error
/// report.
fn user_error_reply(client: &mut Client, request: &str, which: c_int) -> serde_json::Value {
    client.send(request);
    // SAFETY: a C test with a number
    check("user_error_answer", unsafe {
        c::ctest_user_error_answer(which)
    });
    let reply = client.recv();
    assert!(reply.starts_with("error_change mod1:target "), "{reply}");
    data(&reply)
}

#[test]
fn user_error_codes() {
    let _serial = serial();
    let (poll_port, cb_port) = (free_port(), free_port());
    // SAFETY: a C test with two ports
    check("user_error_build", unsafe {
        c::ctest_user_error_build(poll_port, cb_port)
    });

    // register and answer, in polling mode
    let mut client = Client::connect(poll_port);
    let report = user_error_reply(&mut client, "change mod1:target 5", 0);
    assert_eq!(report[0], "_Overheated");
    assert_eq!(report[1], "target: coil too hot");
    assert!(report[2]["t"].is_f64());

    // a SECoP class with a text of its own
    let report = user_error_reply(&mut client, "change mod1:target 6", 1);
    assert_eq!(report[0], "HardwareError");
    assert_eq!(report[1], "target: sensor disconnected");

    // from a callback
    let reply = Client::connect(cb_port).request("read mod1:value");
    assert!(reply.starts_with("error_read mod1:value "), "{reply}");
    assert_eq!(data(&reply)[0], "_CbFault");
    assert_eq!(data(&reply)[1], "value: from a callback");

    // a code another context registered, of the same name: unknown here
    let report = user_error_reply(&mut client, "change mod1:target 8", 2);
    assert_eq!(report[0], "InternalError");

    // unregistered: an unknown code again
    // SAFETY: a C test without arguments
    check("user_error_unregister", unsafe {
        c::ctest_user_error_unregister()
    });
    let report = user_error_reply(&mut client, "change mod1:target 7", 0);
    assert_eq!(report[0], "InternalError");

    // SAFETY: a C test without arguments
    check("user_error_done", unsafe { c::ctest_user_error_done() });
    assert!(closed(poll_port) && closed(cb_port));
}

// --- filtered requests (MUST addition)

/// `SECoP_S_ERROR_*` codes.
const INVALID_NAME: c_int = -2;
const NO_DATA: c_int = -10;
const INVALID_VALUE: c_int = -13;
const INVALID_CONTEXT_ID: c_int = -30;

/// The result of one `SECoP_S_filterStoredCommand2` call.
fn filter_rc(filter: &CStr, action: c_int, context: &CStr) -> c_int {
    // SAFETY: a C test taking NUL-terminated strings
    unsafe { c::ctest_filter_rc(filter.as_ptr(), action, context.as_ptr()) }
}

/// What a filter call should hand out.
struct Expected<'a> {
    name: &'a CStr,
    action: c_int,
    /// The value of a `change`.
    value: Option<&'a CStr>,
}

/// Takes a request with the filter; `variant` 1 or 2 (`SECoP_S_filterStoredCommand[2]`),
/// with a name buffer of `name_cap` bytes.
fn filter_take(
    filter: &CStr,
    action: c_int,
    context: &CStr,
    expected: &Expected<'_>,
    name_cap: c_int,
    variant: c_int,
) {
    let value = expected.value.map_or(std::ptr::null(), CStr::as_ptr);
    // SAFETY: a C test taking NUL-terminated strings or NULL
    check("filter_take", unsafe {
        c::ctest_filter_take(
            filter.as_ptr(),
            action,
            context.as_ptr(),
            expected.name.as_ptr(),
            expected.action,
            value,
            name_cap,
            variant,
        )
    });
}

fn filter_answer(value: &CStr) {
    // SAFETY: a C test taking a NUL-terminated string
    check("filter_answer", unsafe {
        c::ctest_filter_answer(value.as_ptr())
    });
}

/// The two polling-mode nodes of `ctest_filter_build` and their ports.
fn filter_nodes() -> (u16, u16) {
    let (port, port2) = (free_port(), free_port());
    // SAFETY: a C test with two ports
    check("filter_build", unsafe {
        c::ctest_filter_build(port, port2)
    });
    (port, port2)
}

#[test]
fn filtered_requests() {
    let _serial = serial();
    let (port, _) = filter_nodes();
    let (mut a, mut b) = (Client::connect(port), Client::connect(port));

    // only the selected accessible; the other request stays queued
    a.send("read mod1:a");
    b.send("change mod1:b 5");
    settle();
    let change = Expected {
        name: c"fn:mod1:b",
        action: ACTION_CHANGE,
        value: Some(c"5"),
    };
    filter_take(c"fn:mod1:b", 0, c"filt", &change, 64, 2);
    filter_answer(c"5");
    assert!(b.recv().starts_with("changed mod1:b "));

    // nothing matches; refused filters, actions and contexts hand nothing out
    assert_eq!(filter_rc(c"fn:mod1:b", 0, c"filt"), NO_DATA);
    assert_eq!(filter_rc(c"fn:mod1:a:x", 0, c"filt"), INVALID_NAME);
    assert_eq!(filter_rc(c"fn:mod-1", 0, c"filt"), INVALID_NAME);
    assert_eq!(filter_rc(c"fn:mod1:a", 5, c"filt"), INVALID_VALUE);
    assert_eq!(filter_rc(c"fn:mod1:a", -1, c"filt"), INVALID_VALUE);
    assert_eq!(filter_rc(c"", 0, c"nocontext"), INVALID_CONTEXT_ID);
    let read_a = Expected {
        name: c"fn:mod1:a",
        action: ACTION_READ,
        value: None,
    };
    filter_take(c"", ACTION_READ, c"filt", &read_a, 64, 2);
    filter_answer(c"1.5");
    assert_eq!(data(&a.recv())[0], 1.5);
    done(c"filt");
    done(c"filt2");
}

#[test]
fn filtered_by_action() {
    let _serial = serial();
    let (port, _) = filter_nodes();
    let (mut a, mut b) = (Client::connect(port), Client::connect(port));
    a.send("read mod1:b");
    settle();
    b.send("change mod1:b 6");
    settle();
    // the change, with the handle variant, though the read is older
    let change = Expected {
        name: c"fn:mod1:b",
        action: ACTION_CHANGE,
        value: Some(c"6"),
    };
    filter_take(c"fn:mod1:b", ACTION_CHANGE, c"filt", &change, 64, 1);
    filter_answer(c"6");
    assert!(b.recv().starts_with("changed mod1:b "));
    // a module entry in a tab-separated list with a line end, in another case
    let read = Expected {
        name: c"fn:mod1:b",
        action: ACTION_READ,
        value: None,
    };
    filter_take(
        c"FN:MOD1\tfn:mod2:b\r\n",
        ACTION_READ,
        c"filt",
        &read,
        64,
        2,
    );
    filter_answer(c"6");
    assert!(a.recv().starts_with("reply mod1:b "));
    done(c"filt");
    done(c"filt2");
}

#[test]
fn filtered_within_one_context() {
    let _serial = serial();
    let (port, port2) = filter_nodes();
    let mut other = Client::connect(port2);
    other.send("read mod1:a");
    let mut client = Client::connect(port);
    client.send("read mod2:b");
    settle();
    // an empty filter takes this context's request only; a small name buffer
    let read = Expected {
        name: c"fn:mod2:b",
        action: ACTION_READ,
        value: None,
    };
    filter_take(c"", 0, c"filt", &read, 5, 2);
    filter_answer(c"2.5");
    assert_eq!(data(&client.recv())[0], 2.5);
    assert_eq!(filter_rc(c"", 0, c"filt"), NO_DATA);
    // the other context's request is still queued
    let other_read = Expected {
        name: c"fn2:mod1:a",
        action: ACTION_READ,
        value: None,
    };
    filter_take(c"fn2", 0, c"filt2", &other_read, 64, 1);
    filter_answer(c"3.5");
    assert_eq!(data(&other.recv())[0], 3.5);
    done(c"filt");
    done(c"filt2");
}

// --- matrix parameters

/// The specification's matrix example: 2×3 `<f4` holding 1 to 6.
const SPEC_MATRIX: &str = r#"{"len":[2,3],"blob":"AACAPwAAAEAAAEBAAACAQAAAoEAAAMBA"}"#;

fn spec_matrix() -> serde_json::Value {
    serde_json::from_str(SPEC_MATRIX).unwrap()
}

#[test]
fn matrix_in_callback_mode() {
    let _serial = serial();
    let port = free_port();
    // SAFETY: a C test with a port argument
    check("matrix_callbacks", unsafe {
        c::ctest_server_matrix_callbacks(port)
    });
    let description = Client::connect(port).describe();
    assert_eq!(
        description["modules"]["cam"]["accessibles"]["image"]["datainfo"],
        serde_json::json!({"type": "matrix", "elementtype": "<f4",
                           "names": ["x", "y"], "maxlen": [100, 100]})
    );

    let mut active = Client::connect(port);
    active.send("activate cam");
    active.recv_until("active");
    let mut client = Client::connect(port);

    // a getter that fills the struct a member at a time
    let reply = client.request("read cam:image");
    assert!(reply.starts_with("reply cam:image "), "{reply}");
    assert_eq!(data(&reply)[0], spec_matrix());
    assert_eq!(
        data(&active.recv_until("update cam:image "))[0],
        spec_matrix()
    );

    // a getter whose blob is too short for its lengths
    let reply = client.request("read cam:bad");
    assert!(reply.starts_with("error_read cam:bad "), "{reply}");
    assert_eq!(data(&reply)[0], "InternalError");
    // no update with a value reaches the activated client
    active.send("ping matrix");
    loop {
        let line = active.recv();
        assert!(!line.starts_with("update cam:bad "), "{line}");
        if line.starts_with("pong matrix") {
            break;
        }
    }
    done(c"mcb");
    assert!(closed(port));
}

fn matrix_step(port: u16, request: &'static str, step: c_int) -> String {
    let client = std::thread::spawn(move || Client::connect(port).request(request));
    // SAFETY: a C test with a step number
    check(&format!("matrix step {step}"), unsafe {
        c::ctest_server_matrix_step(step)
    });
    client.join().unwrap()
}

#[test]
fn matrix_in_polling_mode() {
    let _serial = serial();
    let port = free_port();
    // SAFETY: a C test with a port argument
    check("matrix_polling", unsafe {
        c::ctest_server_matrix_polling(port)
    });
    let mut active = Client::connect(port);
    active.send("activate cam");
    active.recv_until("active");

    // the value of a change, as a struct handle
    let reply = matrix_step(
        port,
        r#"change cam:image {"len":[1,1],"blob":"AACAPw=="}"#,
        1,
    );
    assert!(reply.starts_with("changed cam:image "), "{reply}");
    assert_eq!(
        data(&reply)[0],
        serde_json::json!({"len": [1, 1], "blob": "AACAPw=="})
    );

    // answers with the matrix arguments
    let reply = matrix_step(port, "read cam:image", 2);
    assert!(reply.starts_with("reply cam:image "), "{reply}");
    assert_eq!(data(&reply)[0], spec_matrix());
    assert_eq!(data(&reply)[1]["t"], 1000.0);
    let reply = matrix_step(port, "read cam:image", 3);
    assert!(reply.starts_with("error_read cam:image "), "{reply}");
    assert_eq!(data(&reply)[0], "CommunicationFailed");
    let reply = matrix_step(port, "read cam:plain", 4);
    assert!(reply.starts_with("reply cam:plain "), "{reply}");
    assert_eq!(data(&reply)[0], 1.5);

    // pushed matrices, after the updates of the change and the reads
    active.send("ping drained");
    active.recv_until("pong drained");
    // SAFETY: a C test with a step number
    check("matrix step 5", unsafe { c::ctest_server_matrix_step(5) });
    let now = data(&active.recv_until("update cam:image "));
    assert_eq!(now[0], spec_matrix());
    assert!(now[1]["t"].as_f64().unwrap() > 1.0e9, "NaN means now");
    // updateParameter (handle), updateParameter2 (JSON), updateParameterMatrix
    let lines: Vec<String> = (0..3)
        .map(|_| active.recv_until("update cam:image "))
        .collect();
    assert_eq!(
        lines[0],
        format!("update cam:image [{SPEC_MATRIX},{{\"t\":1000.0}}]")
    );
    assert_eq!(lines[1], lines[0], "updateParameter2 differs");
    assert_eq!(lines[2], lines[0], "updateParameterMatrix differs");
    // the failed pushes sent nothing; the empty matrix is next
    let empty = active.recv_until("update ");
    assert_eq!(
        empty,
        r#"update cam:image [{"len":[0,0],"blob":""},{"t":1000.0}]"#
    );
    done(c"mpoll");
    assert!(closed(port));
}

// --- checks (MUST addition)

/// `SECoP_S_ACTION_CHECK`.
const ACTION_CHECK: c_int = 4;

fn check_cb_last(name: &CStr, value: f64, calls: c_int, setter_calls: c_int) {
    // SAFETY: a C test taking a NUL-terminated string and numbers
    check("check_cb_last", unsafe {
        c::ctest_check_cb_last(name.as_ptr(), value, calls, setter_calls)
    });
}

fn check_cb_answer(which: c_int) {
    // SAFETY: a C test with a number
    check("check_cb_answer", unsafe {
        c::ctest_check_cb_answer(which)
    });
}

#[test]
fn checks_in_callback_mode() {
    let _serial = serial();
    let port = free_port();
    // SAFETY: a C test with a port
    check("check_cb_build", unsafe { c::ctest_check_cb_build(port) });
    let mut client = Client::connect(port);

    // the description shows checkable, also for commands, and not for the cleared one
    let description = client.describe();
    let accessibles = &description["modules"]["mod1"]["accessibles"];
    assert_eq!(accessibles["target"]["checkable"], true);
    assert_eq!(accessibles["go"]["checkable"], true);
    assert_eq!(accessibles["stop"]["checkable"], true);
    assert!(
        accessibles["other"].get("checkable").is_none(),
        "{accessibles}"
    );

    // accepted: the check function decides, the setter is not called
    let reply = client.request("check mod1:target 500");
    assert!(reply.starts_with("checked mod1:target "), "{reply}");
    assert_eq!(data(&reply)[0], 500.0);
    check_cb_last(c"cknode:mod1:target", 500.0, 1, 0);

    // rejected with a SHALL code
    check_cb_answer(1);
    let reply = client.request("check mod1:target 600");
    assert!(reply.starts_with("error_check mod1:target "), "{reply}");
    assert_eq!(data(&reply)[0], "RangeError");

    // rejected with a registered error class
    check_cb_answer(2);
    let reply = client.request("check mod1:target 700");
    assert!(reply.starts_with("error_check mod1:target "), "{reply}");
    assert_eq!(data(&reply)[0], "Impossible");
    check_cb_last(c"cknode:mod1:target", 700.0, 3, 0);
    check_cb_answer(0);

    // outside the datainfo: the check function is not asked
    let reply = client.request("check mod1:target 2000");
    assert_eq!(data(&reply)[0], "RangeError");
    check_cb_last(c"cknode:mod1:target", 700.0, 3, 0);

    // commands, with and without argument
    let reply = client.request("check mod1:go 1.5");
    assert!(reply.starts_with("checked mod1:go "), "{reply}");
    check_cb_last(c"cknode:mod1:go", 1.5, 4, 0);
    let reply = client.request("check mod1:stop");
    assert!(reply.starts_with("checked mod1:stop "), "{reply}");
    check_cb_last(c"cknode:mod1:stop", f64::NAN, 5, 0);

    // without checkable
    let reply = client.request("check mod1:other 1");
    assert!(reply.starts_with("error_check mod1:other "), "{reply}");
    assert_eq!(data(&reply)[0], "NotCheckable");
    check_cb_last(c"cknode:mod1:stop", f64::NAN, 5, 0);

    done(c"chk_cb");
    assert!(closed(port));
}

#[test]
fn checkable_without_check_function() {
    let _serial = serial();
    let port = free_port();
    // SAFETY: a C test with a port
    check("check_cb_missing", unsafe {
        c::ctest_check_cb_missing(port)
    });
    assert!(closed(port), "the port is not opened");
}

#[test]
fn checks_in_polling_mode() {
    let _serial = serial();
    let port = free_port();
    // SAFETY: a C test with a port
    check("check_poll_build", unsafe {
        c::ctest_check_poll_build(port)
    });
    let (mut a, mut b) = (Client::connect(port), Client::connect(port));

    // poll and answer a check; the answer's value is ignored
    a.send("check mod1:target 500");
    settle();
    // SAFETY: a C test with a number
    check("check_poll_answer", unsafe {
        c::ctest_check_poll_answer(500.0)
    });
    let reply = a.recv();
    assert!(reply.starts_with("checked mod1:target "), "{reply}");
    assert_eq!(data(&reply)[0], 500.0);

    // filter by the check action: the change stays queued
    a.send("change mod1:target 5");
    settle();
    b.send("check mod1:target 6");
    settle();
    let checked = Expected {
        name: c"cpnode:mod1:target",
        action: ACTION_CHECK,
        value: Some(c"6"),
    };
    filter_take(c"", ACTION_CHECK, c"chk_poll", &checked, 64, 2);
    filter_answer(c"0");
    assert!(b.recv().starts_with("checked mod1:target "));
    let change = Expected {
        name: c"cpnode:mod1:target",
        action: ACTION_CHANGE,
        value: Some(c"5"),
    };
    filter_take(c"", 0, c"chk_poll", &change, 64, 1);
    filter_answer(c"5");
    assert!(a.recv().starts_with("changed mod1:target "));

    // not checkable: nothing is queued
    let reply = a.request("check mod1:other 500");
    assert!(reply.starts_with("error_check mod1:other "), "{reply}");
    assert_eq!(data(&reply)[0], "NotCheckable");
    assert_eq!(filter_rc(c"", 0, c"chk_poll"), NO_DATA);

    // unanswered: TimeoutError, and the request is gone
    let reply = a.request("check mod1:target 7");
    assert!(reply.starts_with("error_check mod1:target "), "{reply}");
    assert_eq!(data(&reply)[0], "TimeoutError");
    assert_eq!(filter_rc(c"", 0, c"chk_poll"), NO_DATA);

    done(c"chk_poll");
    assert!(closed(port));
}

/// "Host logs for a module" and "From any thread" of `SECoP_S_logMessage` in
/// specs/shall-server-abi; c/server.c checks its error codes.
#[test]
fn application_log_messages() {
    const SUCCESS: c_int = 0;
    const DEBUG: c_int = 4;
    const INFO: c_int = 3;
    const WARNING: c_int = 2;
    let _serial = serial();
    let port = free_port();
    // SAFETY: a C test with a port argument
    check("log_build", unsafe { c::ctest_log_build(port) });
    // let the startup reads pass, whose getter logs before anyone asked for it
    std::thread::sleep(Duration::from_millis(300));
    let log = |level: c_int, text: &CStr| {
        // SAFETY: a C helper taking a NUL-terminated string
        unsafe { c::ctest_log_message(level, text.as_ptr()) }
    };

    let mut client = Client::connect(port);
    assert_eq!(
        client.request(r#"logging mod1 "info""#),
        r#"logging mod1 "info""#
    );
    assert_eq!(log(DEBUG, c"coil at 12 V"), SUCCESS);
    assert_eq!(log(INFO, c"cooling started"), SUCCESS);
    assert_eq!(log(WARNING, c"flow low"), SUCCESS);
    assert_eq!(client.recv(), r#"log mod1:info "cooling started""#);
    assert_eq!(client.recv(), r#"log mod1:error "flow low""#);

    // the getter logs for its own module while the node answers the read
    client.send("read mod1:value");
    assert_eq!(client.recv(), r#"log mod1:info "read requested""#);
    let reply = client.recv();
    assert!(reply.starts_with("reply mod1:value "), "{reply}");
    // SAFETY: a C helper without arguments
    assert_eq!(unsafe { c::ctest_log_getter_rc() }, SUCCESS);

    // at debug, debug messages arrive too
    client.request(r#"logging mod1 "debug""#);
    assert_eq!(log(DEBUG, c"coil at 12 V"), SUCCESS);
    assert_eq!(client.recv(), r#"log mod1:debug "coil at 12 V""#);

    done(c"log");
    assert!(closed(port));
}
