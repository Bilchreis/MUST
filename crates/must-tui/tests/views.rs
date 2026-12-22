// SPDX-License-Identifier: LGPL-3.0-or-later

//! The views, drawn into a test terminal: snapshots of the screens (insta) and checks of
//! colors, filters and pausing.

use must_monitor::protocol::{
    ClientInfo, Direction, Event, LogRecord, NodeInfo, NodeState, ParameterState, ProcessInfo,
    ServerMessage, Snapshot,
};
use must_tui::app::{App, Effect, EndpointMsg, Msg, ProcessKey, View};
use must_tui::checker::{Diagnostic, Severity};
use must_tui::ui::{self, BINDINGS, Theme};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::Color;
use serde_json::{Value as Json, json};

const NOW: f64 = 1_793_118_200.0;
const LABVIEW: ProcessKey = (4242, 1);
const PYTHON: ProcessKey = (777, 2);

fn theme() -> Theme {
    Theme {
        color: true,
        unicode: true,
        offset: Some(jiff::tz::offset(1)),
    }
}

fn no_color() -> Theme {
    Theme {
        color: false,
        ..theme()
    }
}

fn parameter(module: &str, parameter: &str, report: Json, error: bool) -> ParameterState {
    ParameterState {
        module: module.into(),
        parameter: parameter.into(),
        report,
        error,
    }
}

fn node(id: u64, name: &str, state: NodeState, context: Option<&str>) -> NodeInfo {
    NodeInfo {
        id,
        equipment_id: name.into(),
        address: None,
        state,
        context: context.map(Into::into),
        messages: vec![],
        structure: None,
        parameters: vec![],
        clients: vec![],
        log_file: None,
    }
}

fn structure() -> Json {
    json!({"equipment_id": "cryo", "modules": {"t1": {"accessibles": {
        "value": {"datainfo": {"type": "double", "unit": "K", "fmtstr": "%.3f"}},
        "status": {"datainfo": {"type": "tuple", "members": [
            {"type": "enum", "members": {"IDLE": 100, "BUSY": 300}}, {"type": "string"}]}},
        "target": {"datainfo": {"type": "double", "unit": "K"}},
        "stop": {"datainfo": {"type": "command"}}
    }}}})
}

fn cryo() -> NodeInfo {
    NodeInfo {
        address: Some("0.0.0.0:2055".into()),
        structure: Some(structure()),
        parameters: vec![
            parameter(
                "t1",
                "value",
                json!(["HardwareError", "sensor disconnected", {"t": NOW - 3.0}]),
                true,
            ),
            parameter(
                "t1",
                "status",
                json!([[300, "ramping"], {"t": NOW - 1.0}]),
                false,
            ),
            parameter("t1", "target", json!([300.0, {"t": NOW - 10.0}]), false),
        ],
        clients: vec![ClientInfo {
            id: 3,
            peer: "192.168.1.20:51234".into(),
            connected_at: NOW - 125.0,
            active_all: true,
            active_modules: vec![],
        }],
        log_file: Some("/home/u/.local/state/must/logs/cryo/2026-10-27.log".into()),
        ..node(1, "cryo", NodeState::Running, Some("lv_a"))
    }
}

fn log(time: f64, level: &str, node: Option<u64>, module: Option<&str>, text: &str) -> LogRecord {
    LogRecord {
        time,
        level: level.into(),
        node,
        module: module.map(Into::into),
        message: text.into(),
    }
}

fn process(name: &str, pid: u32) -> ProcessInfo {
    ProcessInfo {
        pid,
        name: name.into(),
        library_version: "0.1.0".into(),
        start_time: NOW - 3600.0,
    }
}

fn connected(key: ProcessKey, process: ProcessInfo, snapshot: Snapshot) -> Msg {
    Msg::Endpoint {
        key,
        msg: EndpointMsg::Connected { process, snapshot },
    }
}

/// Two processes: LabVIEW with nodes `cryo` (running, BUSY, an error), `magnet`
/// (failed) and `probe` (building); python with node `test`.
fn app() -> App {
    app_focused(None)
}

/// [`app`], started with `--focus-pid`.
fn app_focused(focus_pid: Option<u32>) -> App {
    let mut app = App::new(NOW, focus_pid);
    let mut magnet = node(2, "magnet", NodeState::Failed, Some("lv_a"));
    magnet.messages = vec!["magnet:m1:value: no datainfo given".into()];
    let labview = Snapshot {
        process: process("LabVIEW.exe", 4242),
        nodes: vec![
            cryo(),
            magnet,
            node(3, "probe", NodeState::Building, Some("lv_b")),
        ],
        logs: vec![
            log(NOW - 50.0, "INFO", None, None, "library started"),
            log(
                NOW - 40.0,
                "WARN",
                Some(1),
                Some("t1"),
                "reading value failed",
            ),
            log(
                NOW - 30.0,
                "ERROR",
                Some(1),
                Some("t1"),
                "sensor disconnected",
            ),
            log(NOW - 20.0, "ERROR", Some(2), None, "no datainfo"),
        ],
    };
    let mut test = node(1, "test", NodeState::Running, None);
    test.address = Some("127.0.0.1:2056".into());
    test.structure = Some(json!({"modules": {"s": {"accessibles": {
        "status": {"datainfo": {"type": "tuple", "members": [
            {"type": "enum", "members": {"IDLE": 100}}, {"type": "string"}]}}}}}}));
    test.parameters = vec![parameter(
        "s",
        "status",
        json!([[100, "ok"], {"t": NOW}]),
        false,
    )];
    let python = Snapshot {
        process: process("python3", 777),
        nodes: vec![test],
        logs: vec![log(NOW - 25.0, "ERROR", Some(1), None, "python node error")],
    };
    for (key, name) in [(LABVIEW, "LabVIEW.exe"), (PYTHON, "python3")] {
        app.update(Msg::Endpoint {
            key,
            msg: EndpointMsg::Connecting { name: name.into() },
        });
    }
    app.update(connected(LABVIEW, labview.process.clone(), labview));
    app.update(connected(PYTHON, python.process.clone(), python));
    for (key, node, rx, tx) in [(LABVIEW, 1, 2.0, 3.5), (PYTHON, 1, 0.0, 0.0)] {
        app.update(Msg::Endpoint {
            key,
            msg: EndpointMsg::Message(ServerMessage::Counters {
                node,
                rx: 0,
                tx: 0,
                rx_per_second: rx,
                tx_per_second: tx,
            }),
        });
    }
    app
}

fn press(app: &mut App, code: KeyCode) -> Vec<must_tui::app::Effect> {
    app.update(Msg::Key(KeyEvent::new(code, KeyModifiers::NONE)))
}

fn terminal(app: &App, width: u16, height: u16, theme: Theme) -> Terminal<TestBackend> {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|f| ui::draw(f, app, theme)).unwrap();
    terminal
}

fn screen(app: &App, width: u16, height: u16) -> String {
    terminal(app, width, height, theme()).backend().to_string()
}

/// Foreground colors of the cells that show `needle` (first occurrence).
fn colors_of(terminal: &Terminal<TestBackend>, needle: &str) -> Vec<Color> {
    let buffer = terminal.backend().buffer();
    let width = usize::from(buffer.area.width);
    let cells = &buffer.content;
    for row in cells.chunks(width) {
        let text: String = row.iter().map(ratatui::buffer::Cell::symbol).collect();
        if let Some(byte) = text.find(needle) {
            let start = text[..byte].chars().count();
            return row[start..start + needle.chars().count()]
                .iter()
                .map(|c| c.fg)
                .collect();
        }
    }
    panic!("{needle:?} not on screen");
}

fn message(node: u64, direction: Direction, time: f64, text: &str) -> Msg {
    Msg::Endpoint {
        key: LABVIEW,
        msg: EndpointMsg::Message(ServerMessage::Event(Event::Message {
            node,
            client: 3,
            direction,
            time,
            text: text.into(),
            truncated: false,
        })),
    }
}

#[test]
fn overview_several_hosts() {
    let app = app();
    let small = screen(&app, 80, 24);
    for name in [
        "LabVIEW.exe (4242)",
        "python3 (777)",
        "cryo",
        "magnet",
        "probe",
        "test",
    ] {
        assert!(small.contains(name), "{name} in\n{small}");
    }
    insta::assert_snapshot!("overview_80x24", small);
    insta::assert_snapshot!("overview_120x40", screen(&app, 120, 40));
}

#[test]
fn empty_overview_shows_the_logo() {
    let app = App::new(NOW, None);
    insta::assert_snapshot!("overview_empty", screen(&app, 60, 12));
    let colored = terminal(&app, 60, 10, theme());
    assert_eq!(colors_of(&colored, "▀▀▀▀")[0], Color::Indexed(202));
    let plain = Theme {
        unicode: false,
        ..no_color()
    };
    let ascii = terminal(&app, 60, 10, plain).backend().to_string();
    assert!(ascii.contains("=====") && ascii.contains("MUST"), "{ascii}");
    assert!(ascii.is_ascii(), "{ascii}");
}

#[test]
fn overview_states_contexts_and_status_colors() {
    let app = app();
    let shown = screen(&app, 100, 20);
    let line = |name: &str| {
        shown
            .lines()
            .find(|l| l.contains(&format!("  {name} ")))
            .unwrap()
            .to_owned()
    };
    assert!(line("probe").contains("building") && line("probe").contains("lv_b"));
    assert!(line("magnet").contains("failed") && line("magnet").contains("lv_a"));
    assert!(line("cryo").contains("running") && line("cryo").contains("BUSY t1"));
    assert!(line("cryo").contains("5.5"), "msg/s");
    let colored = terminal(&app, 100, 20, theme());
    assert!(
        colors_of(&colored, "BUSY t1")
            .iter()
            .all(|c| *c == Color::Blue)
    );
    assert!(
        colors_of(&colored, "IDLE s")
            .iter()
            .all(|c| *c == Color::Green)
    );
}

#[test]
fn detail_busy_module_error_log_file_clients() {
    let mut app = app();
    app.update(Msg::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)));
    assert_eq!(app.view, View::Detail);
    let shown = screen(&app, 100, 30);
    assert!(shown.contains("t1  BUSY ramping"), "{shown}");
    assert!(
        shown.contains("! HardwareError: sensor disconnected  3s"),
        "{shown}"
    );
    assert!(shown.contains("300 K  10s"), "{shown}");
    assert!(shown.contains("/home/u/.local/state/must/logs/cryo/2026-10-27.log"));
    assert!(shown.contains("192.168.1.20:51234") && shown.contains("2m ago"));
    assert!(!shown.contains("stop"), "commands are not listed");
    insta::assert_snapshot!("detail_cryo", shown);

    // colors, and none with NO_COLOR, with the text label in both
    let colored = terminal(&app, 100, 30, theme());
    assert!(
        colors_of(&colored, "BUSY ramping")
            .iter()
            .all(|c| *c == Color::Blue)
    );
    assert!(
        colors_of(&colored, "! HardwareError")
            .iter()
            .all(|c| *c == Color::Red)
    );
    let plain = terminal(&app, 100, 30, no_color());
    for cell in &plain.backend().buffer().content {
        assert_eq!(cell.fg, Color::Reset, "no colors with NO_COLOR");
    }
    assert!(plain.backend().to_string().contains("BUSY ramping"));
}

#[test]
fn detail_failed_node_and_no_log_file() {
    let mut app = app();
    press(&mut app, KeyCode::Down); // magnet
    press(&mut app, KeyCode::Enter);
    let shown = screen(&app, 100, 20);
    assert!(shown.contains("magnet  failed"));
    assert!(
        shown.contains("error   magnet:m1:value: no datainfo given"),
        "{shown}"
    );
    assert!(shown.contains("no log file (file logging off or stopped)"));
    insta::assert_snapshot!("detail_magnet", shown);

    // the log file follows the node's log_file events
    let mut app = app_with_cryo_detail();
    app.update(Msg::Endpoint {
        key: LABVIEW,
        msg: EndpointMsg::Message(ServerMessage::Event(Event::LogFile {
            node: 1,
            path: Some("/home/u/.local/state/must/logs/cryo/2026-10-28-4242.log".into()),
        })),
    });
    assert!(screen(&app, 100, 20).contains("cryo/2026-10-28-4242.log"));
    app.update(Msg::Endpoint {
        key: LABVIEW,
        msg: EndpointMsg::Message(ServerMessage::Event(Event::LogFile {
            node: 1,
            path: None,
        })),
    });
    assert!(screen(&app, 100, 20).contains("no log file"));
}

/// A node with parameters of nested datainfos, after secop-ophyd's test modules.
fn nested() -> NodeInfo {
    let metres = json!({"type": "double", "min": 0.0, "max": 100.0, "unit": "m"});
    let structure = json!({"equipment_id": "geo", "modules": {"geo": {"accessibles": {
        "status": {"datainfo": {"type": "tuple", "members": [
            {"type": "enum", "members": {"IDLE": 100, "BUSY": 300}}, {"type": "string"}]}},
        "value": {"datainfo": {"type": "array", "maxlen": 4, "members": {"type": "array",
            "minlen": 0, "maxlen": 3, "members": {"type": "double", "unit": "K"}}}},
        "arr3d": {"datainfo": {"type": "array", "maxlen": 2, "members": {"type": "array", "maxlen": 2,
            "members": {"type": "array", "maxlen": 2, "members": {"type": "int", "min": 0, "max": 100}}}}},
        "tuple_arr": {"datainfo": {"type": "tuple", "members": [
            {"type": "array", "maxlen": 50, "members": {"type": "double"}}, {"type": "string"}]}},
        "tuple_struct": {"datainfo": {"type": "tuple", "members": [
            {"type": "struct", "members": {"x": metres, "y": metres}},
            {"type": "struct", "members": {"name": {"type": "string"}, "on": {"type": "bool"}}}]}},
        "nested_struct": {"datainfo": {"type": "struct", "members": {
            "number": {"type": "double", "unit": "s"}, "string": {"type": "string"},
            "tupl": {"type": "tuple", "members": [metres, metres, metres]},
            "pos_struct": {"type": "struct", "members": {"x": metres, "y": metres, "z": metres,
                "col": {"type": "string"},
                "enum": {"type": "enum", "members": {"mode_zero": 0, "mode_one": 1, "mode_max": 2}}}}}}},
        "points": {"datainfo": {"type": "array", "maxlen": 5, "members": {"type": "struct",
            "members": {"a": {"type": "double"}, "b": {"type": "string"},
                        "c": {"type": "tuple", "members": [{"type": "double"}, {"type": "double"}]}}}}},
        "struct_tuple": {"datainfo": {"type": "struct", "members": {
            "limits": {"type": "tuple", "members": [metres, metres]},
            "mode": {"type": "enum", "members": {"off": 0, "on": 1}}}}},
        "path": {"datainfo": {"type": "struct", "members": {"name": {"type": "string"},
            "points": {"type": "array", "maxlen": 5, "members": {"type": "struct", "members": {
                "x": metres, "y": metres,
                "tags": {"type": "array", "maxlen": 3, "members": {"type": "string"}}}}}}}},
        "spectrum": {"datainfo": {"type": "struct", "members": {
            "mass": {"type": "array", "maxlen": 100, "members": {"type": "double", "unit": "u"}},
            "pressure": {"type": "array", "maxlen": 100, "members": {"type": "double", "unit": "mbar"}}}}},
    }}}});
    let at = |value: Json| json!([value, {"t": NOW - 2.0}]);
    let parameters = [
        ("status", json!([100, "ok"])),
        ("value", json!([[1.0], [2.0, 3.0, 4.0], []])),
        ("arr3d", json!([[[1, 2], [3, 4]], [[5, 6], [7, 8]]])),
        ("tuple_arr", json!([[1.0, 2.0, 3.0], "blah"])),
        (
            "tuple_struct",
            json!([{"x": 1.5, "y": 2.5}, {"name": "probe", "on": true}]),
        ),
        (
            "nested_struct",
            json!({"number": 5.0, "string": "blue", "tupl": [1.0, 2.0, 3.0],
            "pos_struct": {"x": 1.0, "y": 2.0, "z": 3.0, "col": "red", "enum": 2}}),
        ),
        (
            "points",
            json!([{"a": 1.0, "b": "x", "c": [1.0, 2.0]}, {"a": 2.0, "b": "", "c": [3.0, 4.0]}]),
        ),
        ("struct_tuple", json!({"limits": [0.0, 50.0], "mode": 1})),
        (
            "path",
            json!({"name": "a, b", "points": [{"x": 0.0, "y": 0.0, "tags": []},
                                                   {"x": 1.5, "y": 2.5, "tags": ["start", "fast"]}]}),
        ),
        (
            "spectrum",
            json!({"mass": [1.0, 2.0, 4.0, 18.0, 28.0, 32.0, 44.0],
                            "pressure": [1e-9, 2.5e-10, 3e-11, 1.2e-8, 4e-9, 1e-9, 5e-10]}),
        ),
    ];
    NodeInfo {
        address: Some("0.0.0.0:2060".into()),
        structure: Some(structure),
        parameters: parameters
            .into_iter()
            .map(|(name, value)| parameter("geo", name, at(value), false))
            .collect(),
        ..node(1, "geo", NodeState::Running, None)
    }
}

/// How the detail view shows values of nested datainfos: one line each, cut at
/// `MAX_VALUE_CHARS`, units on every element, strings without quotes.
#[test]
fn detail_nested_datainfos() {
    let mut app = App::new(NOW, None);
    let snapshot = Snapshot {
        process: process("python3", 777),
        nodes: vec![nested()],
        logs: vec![],
    };
    app.update(connected(PYTHON, snapshot.process.clone(), snapshot));
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.view, View::Detail);
    let shown = screen(&app, 120, 30);
    assert!(shown.contains("[[1 K], [2 K, 3 K, 4 K], []]"), "{shown}");
    assert!(
        shown.contains("[[[1, 2], [3, 4]], [[5, 6], [7, 8]]]"),
        "{shown}"
    );
    assert!(
        shown.contains("({x: 1.5 m, y: 2.5 m}, {name: probe, on: true})"),
        "{shown}"
    );
    assert!(shown.contains("{limits: (0 m, 50 m), mode: on}"), "{shown}");
    insta::assert_snapshot!("detail_nested", shown);
}

/// The `Effect::Check` among `effects`: its id and structure report.
fn check_of(effects: &[Effect]) -> Option<(u64, Json)> {
    effects.iter().find_map(|e| match e {
        Effect::Check {
            key: LABVIEW,
            node: 1,
            id,
            structure,
        } => Some((*id, structure.clone())),
        _ => None,
    })
}

fn checked(id: u64, outcome: Result<Vec<Diagnostic>, String>) -> Msg {
    Msg::Checked {
        key: LABVIEW,
        node: 1,
        id,
        outcome,
    }
}

fn diagnostic(severity: Severity, context: &[&str], message: &str) -> Diagnostic {
    Diagnostic {
        severity,
        step: "test".into(),
        context: context.iter().map(|c| (*c).to_owned()).collect(),
        message: message.into(),
    }
}

#[test]
fn detail_checks_the_description_once() {
    let mut app = app();
    assert!(
        check_of(&press(&mut app, KeyCode::Char('3'))).is_none(),
        "not in traffic"
    );
    let (id, structure) = check_of(&press(&mut app, KeyCode::Char('2'))).expect("checked");
    assert_eq!(structure, self::structure());
    assert!(screen(&app, 100, 30).contains("checking the description…"));
    // switching away and back does not check again while it runs or after
    press(&mut app, KeyCode::Char('1'));
    assert!(check_of(&press(&mut app, KeyCode::Char('2'))).is_none());

    // a stale answer is ignored
    app.update(checked(id + 100, Ok(vec![])));
    assert!(screen(&app, 100, 30).contains("checking the description…"));

    let effects = app.update(checked(
        id,
        Ok(vec![
            diagnostic(Severity::Warning, &["SECNode", "Module t1"], "odd\nunit"),
            diagnostic(
                Severity::Error,
                &["SECNode", "Module t1"],
                "missing required properties: 'implementation'",
            ),
        ]),
    ));
    assert!(check_of(&effects).is_none());
    let shown = screen(&app, 100, 30);
    assert!(shown.contains("SECoP check: 1 error, 1 warning"), "{shown}");
    assert!(
        shown.contains("error    Module t1: missing required properties: 'implementation'"),
        "{shown}"
    );
    assert!(shown.contains("warning  Module t1: odd unit"), "{shown}");
    let colored = terminal(&app, 100, 30, theme());
    assert!(
        colors_of(&colored, "error    ")
            .iter()
            .all(|c| *c == Color::Red)
    );
    assert!(
        colors_of(&colored, "warning  ")
            .iter()
            .all(|c| *c == Color::Yellow)
    );

    // c checks again; a new description is checked again too
    let (again, _) = check_of(&press(&mut app, KeyCode::Char('c'))).expect("rechecked");
    assert!(again > id);
    app.update(checked(again, Ok(vec![])));
    assert!(screen(&app, 100, 30).contains("SECoP check: ok"));
    let effects = app.update(Msg::Endpoint {
        key: LABVIEW,
        msg: EndpointMsg::Message(ServerMessage::Event(Event::NodeStarted {
            node: 1,
            address: "0.0.0.0:2055".into(),
            structure: json!({"modules": {}}),
            messages: vec![],
        })),
    });
    assert_eq!(
        check_of(&effects).map(|(_, s)| s),
        Some(json!({"modules": {}}))
    );
}

#[test]
fn detail_check_failures_and_many_findings() {
    let mut app = app();
    let (id, _) = check_of(&press(&mut app, KeyCode::Char('2'))).unwrap();
    app.update(checked(id, Err("uvx not found: install uv".into())));
    let shown = screen(&app, 100, 30);
    assert!(shown.contains("SECoP check: not run"), "{shown}");
    assert!(shown.contains("uvx not found: install uv"), "{shown}");

    let (id, _) = check_of(&press(&mut app, KeyCode::Char('c'))).unwrap();
    let many = (0..20)
        .map(|i| diagnostic(Severity::Hint, &["SECNode"], &format!("hint {i}")))
        .collect();
    app.update(checked(id, Ok(many)));
    let shown = screen(&app, 100, 40);
    assert!(shown.contains("SECoP check: 20 hints"), "{shown}");
    assert!(
        shown.contains("hint     hint 6") && !shown.contains("hint 7 "),
        "{shown}"
    );
    assert!(shown.contains("… 13 more"), "{shown}");
    // a short terminal: fewer rows, still with the count of those left out
    let shown = screen(&app, 100, 20);
    assert!(
        shown.contains("hint     hint 5") && !shown.contains("hint 6 "),
        "{shown}"
    );
    assert!(shown.contains("… 14 more"), "{shown}");

    // narrow: words wrap whole (one 22-letter word per row here), and a finding shown is
    // shown to its end
    let (id, _) = check_of(&press(&mut app, KeyCode::Char('c'))).unwrap();
    let words = |end: &str| format!("{} {end}", ["abcdefghijklmnopqrstuv"; 4].join(" "));
    app.update(checked(
        id,
        Ok(vec![
            diagnostic(
                Severity::Error,
                &["SECNode", "Module t1"],
                &words("endoffirstfinding00001"),
            ),
            diagnostic(
                Severity::Error,
                &["SECNode", "Module t1"],
                &words("endofsecondfinding0002"),
            ),
        ]),
    ));
    let shown = screen(&app, 44, 40);
    assert!(shown.contains("endoffirstfinding00001"), "{shown}");
    assert!(
        shown.contains("… 1 more") && !shown.contains("endofsecond"),
        "{shown}"
    );

    // one finding too long for the rows there are is shown cut, not left out
    let (id, _) = check_of(&press(&mut app, KeyCode::Char('c'))).unwrap();
    app.update(checked(
        id,
        Ok(vec![diagnostic(
            Severity::Error,
            &["SECNode", "Module t1"],
            &format!("startofthelongfinding {}", "word ".repeat(200)),
        )]),
    ));
    let shown = screen(&app, 60, 40);
    assert!(
        shown.contains("startofthelongfinding") && !shown.contains("more"),
        "{shown}"
    );
    // no room at all: no section, the clients keep their rows
    let shown = screen(&app, 100, 13);
    assert!(
        !shown.contains("SECoP check") && shown.contains("Clients (1)"),
        "{shown}"
    );

    // no section for a node without a description
    press(&mut app, KeyCode::Right); // magnet
    assert!(!screen(&app, 100, 30).contains("SECoP check"));
}

fn app_with_cryo_detail() -> App {
    let mut app = app();
    press(&mut app, KeyCode::Char('2'));
    app
}

#[test]
fn long_log_file_paths_are_shortened_in_the_middle() {
    let mut app = app_with_cryo_detail();
    let path = format!("/very/{}/cryo/2026-10-27.log", "deep/".repeat(30));
    app.update(Msg::Endpoint {
        key: LABVIEW,
        msg: EndpointMsg::Message(ServerMessage::Event(Event::LogFile {
            node: 1,
            path: Some(path),
        })),
    });
    let shown = screen(&app, 80, 24);
    let line = shown.lines().find(|l| l.contains("log  ")).unwrap();
    assert!(line.contains("/very/") && line.contains('…') && line.contains("2026-10-27.log"));
}

#[test]
fn live_traffic_pause_and_filter() {
    let mut app = app();
    let effects = press(&mut app, KeyCode::Char('3'));
    assert_eq!(
        effects,
        vec![must_tui::app::Effect::Traffic {
            key: LABVIEW,
            node: 1,
            enabled: true
        }],
        "subscribed while the view is open"
    );
    app.update(message(1, Direction::Received, NOW, "read t1:value"));
    app.update(message(
        1,
        Direction::Sent,
        NOW + 0.002,
        "reply t1:value [4.2,{\"t\":1.0}]",
    ));
    let shown = screen(&app, 80, 12);
    assert!(shown.contains("> [3] read t1:value"), "{shown}");
    assert!(shown.contains("< [3] reply t1:value"), "{shown}");
    insta::assert_snapshot!("traffic", shown);

    // pause: new messages are kept but not shown, then shown on resume
    press(&mut app, KeyCode::Char('p'));
    app.update(message(1, Direction::Received, NOW + 1.0, "read t1:target"));
    app.update(message(
        1,
        Direction::Sent,
        NOW + 1.1,
        "reply t1:target [300]",
    ));
    assert_eq!(app.visible_traffic().len(), 2);
    let shown = screen(&app, 80, 12);
    assert!(
        shown.contains("PAUSED, 2 new") && !shown.contains("t1:target"),
        "{shown}"
    );
    press(&mut app, KeyCode::Char('p'));
    assert_eq!(app.visible_traffic().len(), 4);

    // filter
    press(&mut app, KeyCode::Char('/'));
    for c in "target".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.visible_traffic().len(), 2);

    // shortened messages are marked
    app.update(Msg::Endpoint {
        key: LABVIEW,
        msg: EndpointMsg::Message(ServerMessage::Event(Event::Message {
            node: 1,
            client: 3,
            direction: Direction::Sent,
            time: NOW + 2.0,
            text: "describing . {\"target\"".into(),
            truncated: true,
        })),
    });
    assert!(screen(&app, 100, 12).contains("…[cut]"));

    // leaving the view unsubscribes
    let effects = press(&mut app, KeyCode::Esc);
    assert_eq!(
        effects,
        vec![must_tui::app::Effect::Traffic {
            key: LABVIEW,
            node: 1,
            enabled: false
        }]
    );
}

#[test]
fn logs_filter_errors_of_one_node() {
    let mut app = app(); // cryo selected
    press(&mut app, KeyCode::Char('4'));
    assert_eq!(app.visible_logs().len(), 5, "all processes, merged");
    let times: Vec<f64> = app.visible_logs().iter().map(|l| l.record.time).collect();
    assert!(times.is_sorted(), "by time");
    for _ in 0..3 {
        press(&mut app, KeyCode::Char('l'));
    }
    press(&mut app, KeyCode::Char('n'));
    let shown: Vec<_> = app
        .visible_logs()
        .iter()
        .map(|l| l.record.message.clone())
        .collect();
    assert_eq!(shown, ["sensor disconnected"]);
    let screen = screen(&app, 100, 10);
    assert!(screen.contains("level ERROR | node cryo"), "{screen}");
    assert!(
        screen.contains("ERROR cryo t1: sensor disconnected"),
        "{screen}"
    );
    insta::assert_snapshot!("logs_errors_of_cryo", screen);
    // the text search
    press(&mut app, KeyCode::Char('n'));
    press(&mut app, KeyCode::Char('/'));
    for c in "python".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.visible_logs().len(), 1);
}

#[test]
fn version_error_and_unreachable_processes() {
    let mut app = App::new(NOW, None);
    for (key, msg) in [
        (
            (1, 1),
            EndpointMsg::Connecting {
                name: "old.exe".into(),
            },
        ),
        (
            (1, 1),
            EndpointMsg::Refused("protocol 2.0 not supported, endpoint speaks 1.1".into()),
        ),
        (
            (2, 2),
            EndpointMsg::Connecting {
                name: "stuck".into(),
            },
        ),
        ((2, 2), EndpointMsg::Failed("no answer within 5 s".into())),
    ] {
        app.update(Msg::Endpoint { key, msg });
    }
    app.update(Msg::Endpoint {
        key: (1, 1),
        msg: EndpointMsg::Message(ServerMessage::Lagged { dropped: 0 }),
    });
    let shown = screen(&app, 100, 10);
    assert!(
        shown.contains("old.exe (1)  version error: protocol 2.0 not supported"),
        "{shown}"
    );
    assert!(
        shown.contains("stuck (2)  not reachable: no answer within 5 s"),
        "{shown}"
    );
    let mut app = self::app();
    app.update(Msg::Endpoint {
        key: LABVIEW,
        msg: EndpointMsg::Message(ServerMessage::Lagged { dropped: 17 }),
    });
    assert!(screen(&app, 100, 10).contains("lagged: 17 events dropped"));
}

/// The snapshot of a new connection after lost events: stale clients go, the traffic view
/// and the logs go on, and nothing is there twice.
#[test]
fn activated_modules_are_in_the_nodes_order() {
    let mut app = app(); // cryo selected
    let mut cryo = cryo();
    cryo.structure = Some(json!({"modules": {"c": {}, "a": {}, "b": {}}}));
    cryo.clients[0].active_all = false;
    let id = cryo.clients[0].id;
    app.update(Msg::Endpoint {
        key: LABVIEW,
        msg: EndpointMsg::Refreshed(Snapshot {
            process: process("LabVIEW.exe", 4242),
            nodes: vec![cryo],
            logs: Vec::new(),
        }),
    });
    for module in ["b", "c", "a"] {
        app.update(Msg::Endpoint {
            key: LABVIEW,
            msg: EndpointMsg::Message(ServerMessage::Event(Event::ClientActivated {
                node: 1,
                client: id,
                module: Some(module.into()),
            })),
        });
    }
    let node = app.selected_node().unwrap();
    assert_eq!(node.info.clients[0].active_modules, ["c", "a", "b"]);
}

#[test]
fn refresh_after_lost_events() {
    let mut app = app(); // cryo selected
    let subscribed = Effect::Traffic {
        key: LABVIEW,
        node: 1,
        enabled: true,
    };
    let effects = press(&mut app, KeyCode::Char('3'));
    assert!(effects.contains(&subscribed), "{effects:?}");
    app.update(message(1, Direction::Received, NOW, "read t1:value"));
    let event = |event| Msg::Endpoint {
        key: LABVIEW,
        msg: EndpointMsg::Message(ServerMessage::Event(event)),
    };
    // two equal records, received live
    let twice = log(NOW, "INFO", Some(1), None, "twice");
    for _ in 0..2 {
        app.update(event(Event::Log(twice.clone())));
    }
    app.update(Msg::Endpoint {
        key: LABVIEW,
        msg: EndpointMsg::Message(ServerMessage::Lagged { dropped: 17 }),
    });
    assert_eq!(app.visible_logs().len(), 7);

    // the endpoint's buffer no longer has the oldest records
    let mut cryo = cryo();
    cryo.clients[0].id = 99;
    let missed = log(NOW - 1.0, "INFO", Some(1), None, "missed");
    let snapshot = Snapshot {
        process: process("LabVIEW.exe", 4242),
        nodes: vec![cryo],
        logs: vec![
            log(NOW - 20.0, "ERROR", Some(2), None, "no datainfo"),
            missed,
            twice.clone(),
            twice,
        ],
    };
    for _ in 0..2 {
        let msg = Msg::Endpoint {
            key: LABVIEW,
            msg: EndpointMsg::Refreshed(snapshot.clone()),
        };
        assert_eq!(app.update(msg), std::slice::from_ref(&subscribed));
        let node = app.selected_node().unwrap();
        assert_eq!(node.info.clients.len(), 1);
        assert_eq!(node.info.clients[0].id, 99);
        assert_eq!(app.visible_traffic().len(), 1);
        assert_eq!(node.rx_per_second, 2.0);
        let logs: Vec<&str> = app
            .visible_logs()
            .iter()
            .map(|l| l.record.message.as_str())
            .collect();
        let expected = [
            "library started",
            "reading value failed",
            "sensor disconnected",
            "python node error",
            "no datainfo",
            "missed",
            "twice",
            "twice",
        ];
        assert_eq!(logs, expected);
    }
    press(&mut app, KeyCode::Char('1'));
    assert!(screen(&app, 100, 10).contains("lagged: 17 events dropped"));

    // after a real break the ids may be those of other nodes
    press(&mut app, KeyCode::Char('3'));
    app.update(message(1, Direction::Received, NOW, "read t1:value"));
    assert_eq!(app.visible_traffic().len(), 1);
    for msg in [
        EndpointMsg::Closed,
        EndpointMsg::Connecting {
            name: "LabVIEW.exe".into(),
        },
        EndpointMsg::Connected {
            process: snapshot.process.clone(),
            snapshot,
        },
    ] {
        app.update(Msg::Endpoint { key: LABVIEW, msg });
    }
    assert_eq!(app.visible_traffic().len(), 0);
    assert_eq!(app.selected_node().unwrap().rx_per_second, 0.0);
}

/// A record held back during a refresh of one process arrives after newer ones of another.
#[test]
fn late_log_records_are_sorted_in() {
    let mut app = app();
    for (key, time, text) in [(PYTHON, NOW + 2.0, "newer"), (LABVIEW, NOW + 1.0, "late")] {
        let record = log(time, "INFO", None, None, text);
        app.update(Msg::Endpoint {
            key,
            msg: EndpointMsg::Message(ServerMessage::Event(Event::Log(record))),
        });
    }
    press(&mut app, KeyCode::Char('4'));
    let logs = app.visible_logs();
    let last: Vec<&str> = logs[logs.len() - 2..]
        .iter()
        .map(|l| l.record.message.as_str())
        .collect();
    assert_eq!(last, ["late", "newer"]);
}

#[test]
fn help_lists_all_bindings() {
    let mut app = app();
    press(&mut app, KeyCode::Char('?'));
    let shown = screen(&app, 80, 24);
    for (keys, what) in BINDINGS {
        assert!(
            shown.contains(keys) && shown.contains(what),
            "{keys} in\n{shown}"
        );
    }
    insta::assert_snapshot!("help_80x24", shown);
    // nothing in it writes: the only actions are views, scrolling, filters, pin, quit
    for (_, what) in BINDINGS {
        for verb in ["change", "write", "set ", "send", "stop the", "do "] {
            assert!(!what.contains(verb), "{what}");
        }
    }
    press(&mut app, KeyCode::Char('x'));
    assert!(!app.help, "any key closes it");
}

#[test]
fn resize_redraws_cleanly() {
    let mut app = app();
    for view in ['1', '2', '3', '4'] {
        press(&mut app, KeyCode::Char(view));
        let mut terminal = terminal(&app, 120, 40, theme());
        terminal.backend_mut().resize(80, 24);
        terminal.autoresize().unwrap();
        terminal.draw(|f| ui::draw(f, &app, theme())).unwrap();
        let fresh = terminal_string(&app, 80, 24);
        assert_eq!(
            terminal.backend().to_string(),
            fresh,
            "view {view} after resize"
        );
    }
}

fn terminal_string(app: &App, width: u16, height: u16) -> String {
    terminal(app, width, height, theme()).backend().to_string()
}

#[test]
fn ascii_borders_for_the_classic_windows_console() {
    let ascii = Theme {
        unicode: false,
        ..theme()
    };
    let shown = terminal(&app(), 80, 24, ascii).backend().to_string();
    assert!(shown.is_ascii() || !shown.contains('┌'), "{shown}");
    assert!(!shown.contains('┌') && !shown.contains('↑'));
}

#[test]
fn focus_on_launch() {
    // without --focus-pid, the first node is selected
    assert_eq!(app().selected, Some((LABVIEW, 1)));
    // with it, that process's first node, once it appears
    let mut app = app_focused(Some(777));
    assert_eq!(app.selected, Some((PYTHON, 1)));
    assert_eq!(app.focus_pid, None, "applied once");
    // the user's selection is kept afterwards
    press(&mut app, KeyCode::Up);
    assert_eq!(app.selected, Some((LABVIEW, 3)));
}

#[test]
fn documented_keys_match_the_help() {
    let docs = include_str!("../../../docs/status-tui.md");
    let section = docs.split("## Keys").nth(1).unwrap();
    let documented: Vec<(String, String)> = section
        .lines()
        .skip_while(|l| !l.starts_with("| Keys"))
        .skip(2)
        .take_while(|l| l.starts_with('|'))
        .map(|l| {
            let cells: Vec<&str> = l.trim_matches('|').split(" | ").map(str::trim).collect();
            (cells[0].to_owned(), cells[1].to_owned())
        })
        .collect();
    let shown: Vec<(String, String)> = BINDINGS
        .iter()
        .map(|(k, w)| ((*k).to_owned(), (*w).to_owned()))
        .collect();
    assert_eq!(documented, shown, "docs/status-tui.md and the help overlay");
}
