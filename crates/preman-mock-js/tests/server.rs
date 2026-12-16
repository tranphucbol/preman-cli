//! A code mock over a real socket, on a copy of `tests/fixtures/http-ws`, whose `cart-api` mock has
//! the scenarios `default`, `slow` (latency 300 ms) and `flaky` (error 503).

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use preman_errors::Exit;
use preman_mock::{AnswerKind, CaptureSink, CapturedCall, ScriptAnswer, ScriptEnd, ScriptNote};
use preman_mock_js::state::{KeptValue, StateChange, StateKeeper, StateStore};
use preman_mock_js::{
    CodeMockHandle, CodeMockOptions, CodeMockServer, MockLog, MockPort, SHARED_SESSION,
};
use preman_workspace::discover::require_workspace;
use preman_workspace::mocks::{CodeMock, code_mocks};
use serde_json::{Value, json};

const WAIT: Duration = Duration::from_secs(5);
const CART: &str = "postman/mocks/cart-api";

struct Workspace {
    _dir: tempfile::TempDir,
    root: String,
}

impl Workspace {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("a temp dir");
        let root = dir.path().join("ws");
        copy(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/http-ws"),
            &root,
        );
        let root = std::fs::canonicalize(&root).expect("the copy");
        Self {
            _dir: dir,
            root: root.to_string_lossy().into_owned(),
        }
    }

    fn write(&self, relative: &str, text: &str) {
        let path = Path::new(&self.root).join(relative);
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("the folder");
        std::fs::write(path, text).expect("the file");
    }

    fn mock(&self, name: &str) -> CodeMock {
        let ws = require_workspace(&self.root).expect("the workspace");
        let listing = code_mocks(&ws).expect("the mocks");
        listing
            .mocks
            .into_iter()
            .find(|mock| mock.name == name)
            .expect("the mock")
    }
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("a dir");
    for entry in std::fs::read_dir(from).expect("the fixture").flatten() {
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).expect("a file");
        }
    }
}

#[derive(Default)]
struct Kept {
    calls: Mutex<Vec<CapturedCall>>,
    arrived: Condvar,
}

impl CaptureSink for Kept {
    fn captured(&self, call: CapturedCall) {
        if let Ok(mut calls) = self.calls.lock() {
            calls.push(call);
        }
        self.arrived.notify_all();
    }
}

impl Kept {
    fn wait_for(&self, count: usize) -> Vec<CapturedCall> {
        let calls = self.calls.lock().expect("the captures");
        let (calls, _) = self
            .arrived
            .wait_timeout_while(calls, WAIT, |calls| calls.len() < count)
            .expect("the captures");
        assert!(calls.len() >= count, "{} of {count} captures", calls.len());
        calls.clone()
    }
}

#[derive(Default)]
struct Lines(Mutex<Vec<ScriptNote>>);

impl MockLog for Lines {
    fn note(&self, note: &ScriptNote) {
        if let Ok(mut lines) = self.0.lock() {
            lines.push(note.clone());
        }
    }
}

impl Lines {
    fn texts(&self) -> Vec<String> {
        self.0
            .lock()
            .expect("the lines")
            .iter()
            .map(|n| n.text.clone())
            .collect()
    }
}

struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl Reply {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    fn json(&self) -> Value {
        serde_json::from_str(&self.body).expect("a JSON body")
    }
}

fn send(
    address: SocketAddr,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> Reply {
    let mut stream = TcpStream::connect(address).expect("connect");
    stream
        .set_read_timeout(Some(WAIT * 8))
        .expect("a read timeout");
    let mut raw = format!(
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (key, value) in headers {
        raw.push_str(&format!("{key}: {value}\r\n"));
    }
    raw.push_str("\r\n");
    raw.push_str(body);
    stream.write_all(raw.as_bytes()).expect("write the call");
    let mut bytes = Vec::new();
    let _ = stream.read_to_end(&mut bytes);
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let mut lines = head.lines();
    let status = lines
        .next()
        .and_then(|line| line.split(' ').nth(1))
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    let headers = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(key, value)| (key.trim().to_string(), value.trim().to_string()))
        .collect();
    Reply {
        status,
        headers,
        body: body.to_string(),
    }
}

const JSON: (&str, &str) = ("Content-Type", "application/json");

fn start_with(ws: &Workspace, name: &str, options: CodeMockOptions) -> (CodeMockHandle, Arc<Kept>) {
    let kept = Arc::new(Kept::default());
    let sink: Arc<dyn CaptureSink> = kept.clone();
    let mock =
        CodeMockServer::start(&ws.root, &ws.mock(name), options, sink).expect("the mock starts");
    (mock, kept)
}

fn start(ws: &Workspace) -> (CodeMockHandle, Arc<Kept>) {
    start_with(
        ws,
        "cart-api",
        CodeMockOptions {
            port: MockPort::Any,
            ..CodeMockOptions::default()
        },
    )
}

fn told(call: &CapturedCall) -> &ScriptAnswer {
    match &call.answer {
        AnswerKind::Script(told) => told,
        other => panic!("a script answer, not {other:?}"),
    }
}

#[test]
fn given_cart_mock_when_items_added_and_checked_out_then_state_carries_between_calls() {
    let ws = Workspace::new();
    let (mock, kept) = start(&ws);
    let address = mock.address();

    let added = send(address, "POST", "/cart/items", &[JSON], r#"{"sku":"A1"}"#);
    assert_eq!((added.status, added.json()), (201, json!({"items": 1})));
    assert_eq!(added.header("x-preman-mock"), Some("script"));
    assert_eq!(added.header("x-preman-mock-scenario"), Some("default"));
    assert_eq!(added.header("content-type"), Some("application/json"));

    let cart = send(address, "GET", "/cart", &[], "");
    assert_eq!(cart.json(), json!({"items": [{"sku": "A1", "qty": 1}]}));
    let order = send(address, "POST", "/checkout", &[], "");
    assert_eq!(
        (order.status, order.json()),
        (200, json!({"order": 1, "items": 1}))
    );
    let empty = send(address, "POST", "/checkout", &[], "");
    assert_eq!(empty.status, 409);

    let calls = kept.wait_for(4);
    let first = told(&calls[0]);
    assert_eq!(
        (first.mock.as_str(), first.session.as_str()),
        ("cart-api", SHARED_SESSION)
    );
    let notes: Vec<(&str, &str)> = first
        .notes
        .iter()
        .map(|n| (n.kind.as_str(), n.text.as_str()))
        .collect();
    assert_eq!(
        notes,
        vec![
            ("state", r#"pm.state set "cart" (shared)"#),
            ("log", "added A1")
        ]
    );
    let state = mock.state();
    let state = state.lock().expect("the state");
    assert_eq!(state.get(SHARED_SESSION, "orders"), Some(&json!(1)));
    assert_eq!(state.get(SHARED_SESSION, "cart"), Some(&json!([])));
}

#[test]
fn given_scenario_header_when_called_then_that_scenario_answers_with_its_conditions() {
    let ws = Workspace::new();
    let (mock, kept) = start(&ws);
    let address = mock.address();

    let started = Instant::now();
    let slow = send(
        address,
        "GET",
        "/cart?x=1",
        &[("x-mock-scenario", "slow")],
        "",
    );
    assert!(started.elapsed() >= Duration::from_millis(300));
    assert_eq!(
        slow.json(),
        json!({"scenario": "slow", "path": "/cart?x=1"})
    );
    assert_eq!(slow.header("x-preman-mock-scenario"), Some("slow"));

    let flaky = send(address, "GET", "/cart", &[("X-Mock-Scenario", "flaky")], "");
    assert_eq!(flaky.status, 503);
    assert_eq!(
        flaky.json(),
        json!({"error": {"message": "Service Unavailable", "statusCode": 503}, "scenario": "flaky"})
    );

    let calls = kept.wait_for(2);
    assert_eq!(told(&calls[0]).delay_ms, Some(300));
    assert_eq!(
        told(&calls[1]).end,
        Some(ScriptEnd::Injected {
            condition: "error".into(),
            status: 503
        })
    );
}

#[test]
fn given_unknown_scenario_when_called_then_default_answers_and_call_is_marked() {
    let ws = Workspace::new();
    let (mock, kept) = start(&ws);
    let reply = send(
        mock.address(),
        "GET",
        "/cart",
        &[("x-mock-scenario", "nope")],
        "",
    );
    assert_eq!(reply.status, 200);
    assert_eq!(reply.header("x-preman-mock-scenario"), Some("default"));
    assert_eq!(reply.header("x-preman-mock-unknown-scenario"), Some("nope"));
    let calls = kept.wait_for(1);
    assert_eq!(told(&calls[0]).unknown_scenario.as_deref(), Some("nope"));
}

#[test]
fn given_scenario_option_when_called_without_header_then_it_is_the_default() {
    let ws = Workspace::new();
    let (mock, _) = start_with(
        &ws,
        "cart-api",
        CodeMockOptions {
            port: MockPort::Any,
            scenario: Some("flaky".into()),
            ..CodeMockOptions::default()
        },
    );
    assert_eq!(mock.default_scenario(), "flaky");
    assert_eq!(send(mock.address(), "GET", "/cart", &[], "").status, 503);
    let asked = send(
        mock.address(),
        "GET",
        "/cart",
        &[("x-mock-scenario", "default")],
        "",
    );
    assert_eq!(asked.status, 200);
}

#[test]
fn given_unknown_scenario_option_when_started_then_error_lists_the_scenarios() {
    let ws = Workspace::new();
    let error = CodeMockServer::start(
        &ws.root,
        &ws.mock("cart-api"),
        CodeMockOptions {
            port: MockPort::Any,
            scenario: Some("nope".into()),
            ..CodeMockOptions::default()
        },
        Arc::new(Kept::default()),
    )
    .err()
    .expect("the mock does not start");
    assert_eq!(error.message, r#"mock "cart-api" has no scenario "nope""#);
    assert_eq!(
        error.details,
        vec!["scenarios: default, slow, flaky".to_string()]
    );
}

#[test]
fn given_sessions_when_called_with_session_header_then_each_has_its_own_state() {
    let ws = Workspace::new();
    let (mock, _) = start(&ws);
    let address = mock.address();
    send(
        address,
        "POST",
        "/cart/items",
        &[JSON, ("x-mock-session", "alice")],
        r#"{"sku":"A"}"#,
    );
    send(address, "POST", "/cart/items", &[JSON], r#"{"sku":"S"}"#);
    let alice = send(address, "GET", "/cart", &[("x-mock-session", "alice")], "");
    assert_eq!(alice.json(), json!({"items": [{"sku": "A", "qty": 1}]}));
    let shared = send(address, "GET", "/cart", &[], "");
    assert_eq!(shared.json(), json!({"items": [{"sku": "S", "qty": 1}]}));
    let state = mock.state();
    let sessions = state.lock().expect("the state").sessions();
    assert_eq!(
        sessions,
        vec![SHARED_SESSION.to_string(), "alice".to_string()]
    );
}

#[test]
fn given_handler_that_throws_when_called_then_500_like_postman_and_mock_keeps_answering() {
    let ws = Workspace::new();
    ws.write(
        &format!("{CART}/default.js"),
        "const http = require('http');\nhttp.createServer((req, res) => {\n  if (req.url === '/boom') throw new Error('kaboom');\n  res.end('ok');\n}).listen(process.env.PORT);\n",
    );
    let (mock, kept) = start(&ws);
    let boom = send(mock.address(), "GET", "/boom", &[], "");
    assert_eq!(boom.status, 500);
    assert_eq!(
        boom.json(),
        json!({"error": "Handler error", "message": "kaboom"})
    );
    assert_eq!(send(mock.address(), "GET", "/fine", &[], "").body, "ok");
    let calls = kept.wait_for(1);
    assert!(matches!(
        told(&calls[0]).end,
        Some(ScriptEnd::HandlerError { ref message, .. }) if message == "kaboom"
    ));
}

#[test]
fn given_handler_that_never_answers_when_called_then_504_at_once() {
    let ws = Workspace::new();
    ws.write(
        &format!("{CART}/default.js"),
        "require('http').createServer((req, res) => {}).listen(process.env.PORT);\n",
    );
    let (mock, kept) = start(&ws);
    let reply = send(mock.address(), "GET", "/", &[], "");
    assert_eq!(reply.status, 504);
    assert_eq!(reply.json(), json!({"error": "Handler did not respond"}));
    assert_eq!(told(&kept.wait_for(1)[0]).end, Some(ScriptEnd::NoAnswer));
}

#[test]
fn given_endless_loop_when_called_then_500_and_the_next_call_gets_a_fresh_realm() {
    let ws = Workspace::new();
    ws.write(
        &format!("{CART}/default.js"),
        "let calls = 0;\nrequire('http').createServer(async (req, res) => {\n  calls += 1;\n  await pm.state.increment('calls');\n  if (req.url === '/spin') { for (;;) {} }\n  res.end(String(calls));\n}).listen(process.env.PORT);\n",
    );
    let (mock, kept) = start_with(
        &ws,
        "cart-api",
        CodeMockOptions {
            port: MockPort::Any,
            timeout: Duration::from_millis(200),
            ..CodeMockOptions::default()
        },
    );
    assert_eq!(send(mock.address(), "GET", "/", &[], "").body, "1");
    let spun = send(mock.address(), "GET", "/spin", &[], "");
    assert_eq!(spun.status, 500);
    // The module's own counter starts again; pm.state does not.
    assert_eq!(send(mock.address(), "GET", "/", &[], "").body, "1");
    let state = mock.state();
    assert_eq!(
        state
            .lock()
            .expect("the state")
            .get(SHARED_SESSION, "calls"),
        Some(&json!(3))
    );
    assert!(matches!(
        told(&kept.wait_for(2)[1]).end,
        Some(ScriptEnd::Interrupted { .. })
    ));
}

#[test]
fn given_missing_scenario_file_when_called_then_500_names_the_scenario() {
    let ws = Workspace::new();
    std::fs::remove_file(Path::new(&ws.root).join(CART).join("slow.js")).expect("remove slow.js");
    let (mock, _) = start(&ws);
    let reply = send(
        mock.address(),
        "GET",
        "/",
        &[("x-mock-scenario", "slow")],
        "",
    );
    assert_eq!(reply.status, 500);
    assert_eq!(reply.json()["error"], json!("scenario_handler_missing"));
    assert_eq!(reply.json()["scenario"], json!("slow"));
}

#[test]
fn given_mock_needing_node_when_started_then_error_names_the_require() {
    let ws = Workspace::new();
    ws.write(
        &format!("{CART}/default.js"),
        "const fs = require('fs');\nrequire('http').createServer((q, s) => s.end()).listen(1);\n",
    );
    let error = CodeMockServer::start(
        &ws.root,
        &ws.mock("cart-api"),
        CodeMockOptions::default(),
        Arc::new(Kept::default()),
    )
    .err()
    .expect("the mock does not start");
    assert_eq!(
        error.message,
        r#"mock "cart-api" needs Node: require("fs") at postman/mocks/cart-api/default.js:1"#
    );
    assert_eq!(error.exit_code, Exit::Cli);
}

#[test]
fn given_default_that_does_not_load_when_started_then_error_and_its_lines_logged() {
    let ws = Workspace::new();
    ws.write(
        &format!("{CART}/default.js"),
        "console.log('loading');\nthrow new Error('bad config');\n",
    );
    let lines = Arc::new(Lines::default());
    let error = CodeMockServer::start(
        &ws.root,
        &ws.mock("cart-api"),
        CodeMockOptions {
            port: MockPort::Any,
            log: lines.clone(),
            ..CodeMockOptions::default()
        },
        Arc::new(Kept::default()),
    )
    .err()
    .expect("the mock does not start");
    assert_eq!(
        error.message,
        r#"mock "cart-api" did not start: bad config"#
    );
    assert_eq!(lines.texts(), vec!["loading".to_string()]);
}

#[test]
fn given_saved_change_when_reloaded_then_new_handler_answers_and_state_stays() {
    let ws = Workspace::new();
    let (mock, _) = start(&ws);
    send(
        mock.address(),
        "POST",
        "/cart/items",
        &[JSON],
        r#"{"sku":"A1"}"#,
    );
    ws.write(
        &format!("{CART}/default.js"),
        "require('http').createServer(async (req, res) => {\n  res.end(JSON.stringify(await pm.state.get('cart')));\n}).listen(process.env.PORT);\n",
    );
    mock.reload(&ws.mock("cart-api")).expect("the reload");
    let reply = send(mock.address(), "GET", "/anything", &[], "");
    assert_eq!(reply.json(), json!([{"sku": "A1", "qty": 1}]));

    ws.write(&format!("{CART}/default.js"), "this is not javascript");
    let error = mock
        .reload(&ws.mock("cart-api"))
        .expect_err("a broken file");
    assert!(
        error
            .message
            .starts_with(r#"mock "cart-api" kept running as it was: "#),
        "{}",
        error.message
    );
    let still = send(mock.address(), "GET", "/anything", &[], "");
    assert_eq!(still.json(), json!([{"sku": "A1", "qty": 1}]));
}

#[test]
fn given_listen_callback_when_started_then_its_line_goes_to_the_log_with_the_port() {
    let ws = Workspace::new();
    let lines = Arc::new(Lines::default());
    let (mock, _) = start_with(
        &ws,
        "cart-api",
        CodeMockOptions {
            port: MockPort::Any,
            log: lines.clone(),
            ..CodeMockOptions::default()
        },
    );
    assert_eq!(
        lines.texts(),
        vec![format!("cart-api on {}", mock.address().port())]
    );
}

#[test]
fn given_rate_limit_when_past_it_then_429_with_retry_after() {
    let ws = Workspace::new();
    ws.write(
        &format!("{CART}/config.yaml"),
        "name: Cart API\nslug: cart-api\nscenarios:\n  - name: default\n    path: ./default.js\n    conditions:\n      rate_limit:\n        requests_per_minute: 1\n",
    );
    let (mock, kept) = start(&ws);
    assert_eq!(send(mock.address(), "GET", "/cart", &[], "").status, 200);
    let limited = send(mock.address(), "GET", "/cart", &[], "");
    assert_eq!(limited.status, 429);
    assert!(limited.header("retry-after").is_some());
    assert_eq!(
        told(&kept.wait_for(2)[1]).end,
        Some(ScriptEnd::RateLimited {
            requests_per_minute: 1
        })
    );
}

#[test]
fn given_shared_store_when_mock_restarts_then_state_is_kept() {
    let ws = Workspace::new();
    let store = Arc::new(Mutex::new(StateStore::new()));
    let options = || CodeMockOptions {
        port: MockPort::Any,
        state: Some(Arc::clone(&store)),
        ..CodeMockOptions::default()
    };
    let (first, _) = start_with(&ws, "cart-api", options());
    send(
        first.address(),
        "POST",
        "/cart/items",
        &[JSON],
        r#"{"sku":"A1"}"#,
    );
    first.stop(Duration::from_millis(100));
    let (second, _) = start_with(&ws, "cart-api", options());
    let cart = send(second.address(), "GET", "/cart", &[], "");
    assert_eq!(cart.json(), json!({"items": [{"sku": "A1", "qty": 1}]}));
}

/// A keeper in memory, as the front ends keep state in the history file.
#[derive(Default)]
struct Keeper {
    values: Vec<KeptValue>,
    changes: Mutex<Vec<StateChange>>,
}

impl StateKeeper for Keeper {
    fn kept(&self) -> Vec<KeptValue> {
        self.values.clone()
    }

    fn changed(&self, change: &StateChange) {
        self.changes
            .lock()
            .expect("the changes")
            .push(change.clone());
    }
}

#[test]
fn given_keeper_when_mock_starts_then_kept_state_is_back_and_changes_reach_it() {
    let ws = Workspace::new();
    let keeper = Arc::new(Keeper {
        values: vec![KeptValue {
            session: SHARED_SESSION.into(),
            key: "cart".into(),
            value: json!([{"sku": "K1", "qty": 2}]),
        }],
        ..Keeper::default()
    });
    let (mock, _) = start_with(
        &ws,
        "cart-api",
        CodeMockOptions {
            port: MockPort::Any,
            keeper: Some(Arc::clone(&keeper) as Arc<dyn StateKeeper>),
            ..CodeMockOptions::default()
        },
    );
    let cart = send(mock.address(), "GET", "/cart", &[], "");
    assert_eq!(cart.json(), json!({"items": [{"sku": "K1", "qty": 2}]}));
    send(mock.address(), "POST", "/checkout", &[], "");
    assert!(mock.delete_state(SHARED_SESSION, "orders"));
    mock.clear_state("tester");

    let changes = keeper.changes.lock().expect("the changes").clone();
    let told: Vec<(&str, Option<&str>, Option<&str>)> = changes
        .iter()
        .map(|change| {
            (
                change.action.as_str(),
                change.key.as_deref(),
                change.caused_by.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        told,
        [
            ("increment", Some("orders"), Some("POST /checkout")),
            ("set", Some("cart"), Some("POST /checkout")),
            ("delete", Some("orders"), None),
            ("clear", None, None),
        ]
    );
    assert_eq!(changes[1].value, Some(json!([])));
    assert_eq!(changes[3].session, "tester");
}
