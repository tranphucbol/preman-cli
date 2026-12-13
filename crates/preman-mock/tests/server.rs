//! The listener over a real socket, on a copy of `tests/fixtures/http-ws` with examples written
//! into it. Calls go out as plain bytes on a `TcpStream`, so what is asserted is what a client
//! receives.
#![cfg(feature = "server")]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::{Duration, Instant};

use preman_errors::Exit;
use preman_mock::{
    AnswerKind, CaptureSink, CapturedCall, MockConfig, MockHandle, MockServer, RouteTable,
    build_routes,
};
use preman_workspace::collections::list_requests;
use preman_workspace::discover::require_workspace;

const ADMIN: &str = "postman/collections/admin";
const WAIT: Duration = Duration::from_secs(5);

/// A copy of the HTTP fixture with `Login` saved twice and two requests tied on `GET /profile`.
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
        let ws = Self {
            _dir: dir,
            root: root.to_string_lossy().into_owned(),
        };
        ws.example(
            "Login",
            "Signed in",
            "request:\n  method: POST\n  url: \"{{http_url}}/login\"\nresponse:\n  statusCode: 200\n  headers:\n    X-Trace: t-1\n  body:\n    type: json\n    content: '{\"token\":\"t-1\"}'\norder: 1000\n",
        );
        ws.example(
            "Side Login",
            "Side",
            "request:\n  method: GET\n  url: \"{{http_url}}/profile\"\nresponse:\n  statusCode: 200\n",
        );
        ws.example(
            "Callback Login",
            "Callback",
            "request:\n  method: GET\n  url: \"{{http_url}}/profile\"\nresponse:\n  statusCode: 200\n",
        );
        ws
    }

    fn example(&self, request: &str, name: &str, body: &str) {
        let dir = Path::new(&self.root)
            .join(ADMIN)
            .join(format!(".resources/{request}.resources/examples"));
        std::fs::create_dir_all(&dir).expect("the examples dir");
        std::fs::write(
            dir.join(format!("{name}.example.yaml")),
            format!("$kind: http-example\nname: {name}\n{body}"),
        )
        .expect("an example");
    }

    fn routes(&self) -> Arc<RwLock<Arc<RouteTable>>> {
        let ws = require_workspace(&self.root).expect("the workspace");
        let requests = list_requests(&ws).expect("its requests");
        let table = build_routes(Path::new(&ws.root), &requests, &|_, _| None).expect("routes");
        Arc::new(RwLock::new(Arc::new(table)))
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

/// Keeps every capture, optionally taking its time over each.
#[derive(Default)]
struct Kept {
    calls: Mutex<Vec<CapturedCall>>,
    arrived: Condvar,
    slow: Duration,
}

impl CaptureSink for Kept {
    fn captured(&self, call: CapturedCall) {
        std::thread::sleep(self.slow);
        if let Ok(mut calls) = self.calls.lock() {
            calls.push(call);
        }
        self.arrived.notify_all();
    }
}

impl Kept {
    fn slow(slow: Duration) -> Self {
        Self {
            slow,
            ..Self::default()
        }
    }

    /// The first `count` captures, once they arrived.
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
}

/// One call on its own connection, read until the server closes it.
fn send(address: SocketAddr, raw: &str) -> Reply {
    let mut stream = TcpStream::connect(address).expect("connect");
    stream.set_read_timeout(Some(WAIT)).expect("a read timeout");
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

fn get(address: SocketAddr, path: &str) -> Reply {
    send(
        address,
        &format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"),
    )
}

fn post(address: SocketAddr, path: &str, body: &str) -> Reply {
    send(
        address,
        &format!(
            "POST {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ),
    )
}

fn start(ws: &Workspace, config: MockConfig, sink: &Arc<Kept>) -> MockHandle {
    let sink: Arc<dyn CaptureSink> = sink.clone();
    MockServer::start(config, ws.routes(), sink).expect("the mock starts")
}

#[test]
fn given_port_auto_when_start_then_os_port_reported() {
    let ws = Workspace::new();
    let kept = Arc::new(Kept::default());
    let mock = start(&ws, MockConfig::default(), &kept);
    let address = mock.address();
    assert!(address.ip().is_loopback());
    assert_ne!(address.port(), 0);
    let reply = post(address, "/login", "{}");
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body, r#"{"token":"t-1"}"#);
    assert_eq!(reply.header("x-preman-mock"), Some("example"));
    assert_eq!(reply.header("x-trace"), Some("t-1"));
    assert_eq!(
        reply.header("x-preman-mock-route"),
        Some(
            "postman/collections/admin/.resources/Login.resources/examples/Signed%20in.example.yaml"
        )
    );
    let calls = kept.wait_for(1);
    assert_eq!(calls[0].method, "POST");
    assert_eq!(calls[0].body, "{}");
    assert!(matches!(&calls[0].answer, AnswerKind::Example { name, .. } if name == "Signed in"));
    assert_eq!(mock.stop(Duration::ZERO).dropped_captures, 0);
}

#[test]
fn given_busy_port_when_start_then_transport_error() {
    let ws = Workspace::new();
    let taken = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = taken.local_addr().expect("its address").port();
    let config = MockConfig {
        port: Some(port),
        ..MockConfig::default()
    };
    let sink: Arc<dyn CaptureSink> = Arc::new(Kept::default());
    let Err(error) = MockServer::start(config, ws.routes(), sink) else {
        panic!("a busy port must not start");
    };
    assert_eq!(error.exit_code, Exit::Transport);
    assert_eq!(error.message, format!("port {port} is in use"));
    assert_eq!(error.details, ["pick another with --port, or --port auto"]);
}

#[test]
fn given_ambiguous_and_unknown_calls_when_answered_then_500_and_404_with_near_routes() {
    let ws = Workspace::new();
    let kept = Arc::new(Kept::default());
    let mock = start(&ws, MockConfig::default(), &kept);
    let tied = get(mock.address(), "/profile");
    assert_eq!(tied.status, 500);
    assert_eq!(tied.header("x-preman-mock"), Some("ambiguous"));
    assert!(
        tied.body.contains("admin/Side Login (http-request)"),
        "{}",
        tied.body
    );
    let missed = get(mock.address(), "/LOGIN");
    assert_eq!(missed.status, 404);
    assert_eq!(missed.header("x-preman-mock"), Some("no-match"));
    assert!(
        missed.body.contains(r#""path":"/login""#),
        "{}",
        missed.body
    );
    let calls = kept.wait_for(2);
    assert!(
        matches!(&calls[0].answer, AnswerKind::Ambiguous { candidates } if candidates.len() == 2)
    );
    assert_eq!(calls[1].answer, AnswerKind::NoMatch);
}

#[test]
fn given_foreign_host_header_on_loopback_when_call_then_421_and_captured() {
    let ws = Workspace::new();
    let kept = Arc::new(Kept::default());
    let mock = start(&ws, MockConfig::default(), &kept);
    let reply = send(
        mock.address(),
        "POST /login HTTP/1.1\r\nHost: evil.example\r\nConnection: close\r\nContent-Length: 2\r\n\r\n{}",
    );
    assert_eq!(reply.status, 421);
    assert_eq!(reply.header("x-preman-mock"), Some("refused"));
    assert!(reply.body.contains("evil.example"), "{}", reply.body);
    let own = send(
        mock.address(),
        &format!(
            "POST /login HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
            mock.address()
        ),
    );
    assert_eq!(own.status, 200);
    let calls = kept.wait_for(2);
    assert_eq!(calls[0].answer, AnswerKind::Refused);
    assert_eq!(calls[0].status, 421);
    assert_eq!(calls[0].body_size, 2);
}

#[test]
fn given_preflight_without_options_route_when_call_then_cors_answer() {
    let ws = Workspace::new();
    let kept = Arc::new(Kept::default());
    let mock = start(&ws, MockConfig::default(), &kept);
    let reply = send(
        mock.address(),
        "OPTIONS /login HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nOrigin: http://localhost:5173\r\nAccess-Control-Request-Method: POST\r\nAccess-Control-Request-Headers: content-type\r\n\r\n",
    );
    assert_eq!(reply.status, 204);
    assert_eq!(reply.header("x-preman-mock"), Some("preflight"));
    assert_eq!(
        reply.header("access-control-allow-origin"),
        Some("http://localhost:5173")
    );
    assert_eq!(reply.header("access-control-allow-methods"), Some("POST"));
    assert_eq!(
        reply.header("access-control-allow-headers"),
        Some("content-type")
    );
    assert_eq!(kept.wait_for(1)[0].answer, AnswerKind::Preflight);
}

#[test]
fn given_body_over_limit_when_call_then_413_and_size_captured() {
    let ws = Workspace::new();
    let kept = Arc::new(Kept::default());
    let mock = start(&ws, MockConfig::default(), &kept);
    let size = preman_mock::REQUEST_BODY_MAX as u64 + 1;
    let reply = send(
        mock.address(),
        &format!(
            "POST /login HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Length: {size}\r\n\r\n"
        ),
    );
    assert_eq!(reply.status, 413);
    assert_eq!(reply.header("x-preman-mock"), Some("refused"));
    let call = &kept.wait_for(1)[0];
    assert_eq!(call.answer, AnswerKind::Refused);
    assert_eq!(call.body_size, size);
    assert!(call.body.is_empty());
}

#[test]
fn given_large_body_when_captured_then_clipped_at_limit() {
    let ws = Workspace::new();
    let kept = Arc::new(Kept::default());
    let config = MockConfig {
        body_limit: 16,
        ..MockConfig::default()
    };
    let mock = start(&ws, config, &kept);
    let body = "x".repeat(100);
    assert_eq!(post(mock.address(), "/login", &body).status, 200);
    let call = &kept.wait_for(1)[0];
    assert_eq!(call.body, "x".repeat(16));
    assert_eq!(call.body_size, 100);
    assert!(call.clipped);
}

#[test]
fn given_slow_sink_when_calls_then_answers_not_delayed() {
    let ws = Workspace::new();
    let kept = Arc::new(Kept::slow(Duration::from_millis(400)));
    let mock = start(&ws, MockConfig::default(), &kept);
    let started = Instant::now();
    for _ in 0..5 {
        assert_eq!(post(mock.address(), "/login", "{}").status, 200);
    }
    let answered = started.elapsed();
    assert!(answered < Duration::from_millis(400), "{answered:?}");
    assert_eq!(kept.wait_for(5).len(), 5);
}

#[test]
fn given_delay_option_when_call_then_answer_delayed() {
    let ws = Workspace::new();
    let kept = Arc::new(Kept::default());
    let config = MockConfig {
        delay: Duration::from_millis(200),
        ..MockConfig::default()
    };
    let mock = start(&ws, config, &kept);
    let started = Instant::now();
    assert_eq!(post(mock.address(), "/login", "{}").status, 200);
    assert!(started.elapsed() >= Duration::from_millis(200));
    assert!(kept.wait_for(1)[0].duration_ms >= 200);
}

#[test]
fn given_delay_header_when_call_then_answer_delayed() {
    let ws = Workspace::new();
    let kept = Arc::new(Kept::default());
    let config = MockConfig {
        delay: Duration::from_secs(30),
        ..MockConfig::default()
    };
    let mock = start(&ws, config, &kept);
    let delayed = |value: &str| {
        let started = Instant::now();
        let reply = send(
            mock.address(),
            &format!(
                "POST /login HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n{}: {value}\r\nContent-Length: 0\r\n\r\n",
                preman_mock::DELAY_HEADER
            ),
        );
        assert_eq!(reply.status, 200);
        started.elapsed()
    };
    // The header replaces the configured 30 s, which would outlast the read timeout.
    let took = delayed("200");
    assert!(
        took >= Duration::from_millis(200),
        "answered after {took:?}"
    );
    assert!(took < WAIT, "answered after {took:?}");
    assert!(kept.wait_for(1)[0].duration_ms >= 200);
}

#[test]
fn given_templated_example_when_body_over_capture_limit_then_whole_body_read() {
    let ws = Workspace::new();
    ws.example(
        "Echo Get Body",
        "Echo",
        "request:\n  method: POST\n  url: \"{{http_url}}/echo/:who\"\nresponse:\n  statusCode: 200\n  headers:\n    X-Who: \"{{who}}\"\n  body:\n    type: json\n    content: '{\"who\":\"{{who}}\",\"last\":{{$body ''tail''}}}'\n",
    );
    let kept = Arc::new(Kept::default());
    let config = MockConfig {
        body_limit: 8,
        ..MockConfig::default()
    };
    let mock = start(&ws, config, &kept);
    let body = format!(r#"{{"pad":"{}","tail":42}}"#, "x".repeat(64));
    let reply = post(mock.address(), "/echo/ann", &body);
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body, r#"{"who":"ann","last":42}"#);
    assert_eq!(reply.header("x-who"), Some("ann"));
    assert_eq!(reply.header("content-length"), Some("23"));
    let call = &kept.wait_for(1)[0];
    assert_eq!(call.body.len(), 8);
    assert!(call.clipped);
}

#[test]
fn given_reload_during_call_when_call_finishes_then_old_table_answered() {
    let ws = Workspace::new();
    let kept = Arc::new(Kept::default());
    let config = MockConfig {
        delay: Duration::from_millis(300),
        ..MockConfig::default()
    };
    let routes = ws.routes();
    let sink: Arc<dyn CaptureSink> = kept.clone();
    let mock = MockServer::start(config, Arc::clone(&routes), sink).expect("the mock starts");
    let address = mock.address();
    let in_flight = std::thread::spawn(move || post(address, "/login", "{}"));
    std::thread::sleep(Duration::from_millis(100));
    *routes.write().expect("the routes") = Arc::new(RouteTable::default());
    let reply = in_flight.join().expect("the call");
    assert_eq!(reply.status, 200);
    assert_eq!(reply.header("x-preman-mock"), Some("example"));
    assert_eq!(post(address, "/login", "{}").status, 404);
}

#[test]
fn given_stop_when_call_in_flight_then_drained() {
    let ws = Workspace::new();
    let kept = Arc::new(Kept::default());
    let config = MockConfig {
        delay: Duration::from_millis(300),
        ..MockConfig::default()
    };
    let mock = start(&ws, config, &kept);
    let address = mock.address();
    let in_flight = std::thread::spawn(move || post(address, "/login", "{}"));
    std::thread::sleep(Duration::from_millis(100));
    let stopped = mock.stop(Duration::from_millis(preman_mock::MOCK_DRAIN_MS));
    assert_eq!(stopped.dropped_captures, 0);
    let reply = in_flight.join().expect("the call");
    assert_eq!(reply.status, 200);
    assert_eq!(kept.wait_for(1).len(), 1);
    assert!(TcpStream::connect(address).is_err(), "still accepting");
}

fn delete(address: SocketAddr, path: &str) -> Reply {
    send(
        address,
        &format!("DELETE {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"),
    )
}

/// The ids of the calls a journal answer lists.
fn journal_ids(reply: &Reply) -> Vec<u64> {
    let body: serde_json::Value = serde_json::from_str(&reply.body).expect("a JSON journal");
    body["calls"]
        .as_array()
        .expect("a list of calls")
        .iter()
        .map(|call| call["id"].as_u64().expect("an id"))
        .collect()
}

#[test]
fn given_calls_when_journal_filtered_by_path_then_only_those() {
    let ws = Workspace::new();
    let kept = Arc::new(Kept::default());
    let mock = start(&ws, MockConfig::default(), &kept);
    post(mock.address(), "/hooks/payment", r#"{"paid":true}"#);
    post(mock.address(), "/login", "{}");
    post(mock.address(), "/hooks/payment", r#"{"paid":false}"#);
    post(mock.address(), "/hooks/refund", "{}");

    let exact = get(mock.address(), "/__preman/calls?path=/hooks/payment");
    assert_eq!(exact.status, 200);
    assert_eq!(exact.header("x-preman-mock"), Some("journal"));
    assert_eq!(journal_ids(&exact), [1, 3]);
    let body: serde_json::Value = serde_json::from_str(&exact.body).expect("JSON");
    assert_eq!(body["calls"][0]["body"], r#"{"paid":true}"#);
    assert_eq!(body["calls"][0]["bodyEncoding"], "text");
    assert_eq!(body["calls"][0]["answer"]["kind"], "noMatch");

    let prefix = get(mock.address(), "/__preman/calls?path=/hooks/*&since=1");
    assert_eq!(journal_ids(&prefix), [3, 4]);
    let posts = get(mock.address(), "/__preman/calls?method=post&limit=1");
    assert_eq!(journal_ids(&posts), [4]);
}

#[test]
fn given_wait_when_call_arrives_then_journal_answers_with_it() {
    let ws = Workspace::new();
    let kept = Arc::new(Kept::default());
    let mock = start(&ws, MockConfig::default(), &kept);
    let address = mock.address();
    post(address, "/hooks/payment", "early");
    let waiting = std::thread::spawn(move || {
        let started = Instant::now();
        let reply = get(
            address,
            "/__preman/calls?path=/hooks/payment&since=1&wait=5000",
        );
        (reply, started.elapsed())
    });
    std::thread::sleep(Duration::from_millis(300));
    post(address, "/hooks/payment", "late");
    let (reply, took) = waiting.join().expect("the waiting read");
    assert_eq!(reply.status, 200);
    assert_eq!(journal_ids(&reply), [2]);
    assert!(reply.body.contains("late"), "{}", reply.body);
    assert!(
        took >= Duration::from_millis(250),
        "answered after {took:?}"
    );
    assert!(took < Duration::from_secs(4), "answered after {took:?}");
}

#[test]
fn given_wait_when_nothing_arrives_then_empty_after_timeout() {
    let ws = Workspace::new();
    let kept = Arc::new(Kept::default());
    let mock = start(&ws, MockConfig::default(), &kept);
    let started = Instant::now();
    let reply = get(
        mock.address(),
        "/__preman/calls?path=/hooks/payment&wait=400",
    );
    let took = started.elapsed();
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body, r#"{"calls":[]}"#);
    assert!(
        took >= Duration::from_millis(400),
        "answered after {took:?}"
    );
}

#[test]
fn given_delete_journal_when_read_then_empty() {
    let ws = Workspace::new();
    let kept = Arc::new(Kept::default());
    let mock = start(&ws, MockConfig::default(), &kept);
    post(mock.address(), "/login", "{}");
    assert_eq!(journal_ids(&get(mock.address(), "/__preman/calls")), [1]);
    let cleared = delete(mock.address(), "/__preman/calls");
    assert_eq!(cleared.status, 204);
    assert_eq!(cleared.header("x-preman-mock"), Some("journal"));
    assert_eq!(
        get(mock.address(), "/__preman/calls").body,
        r#"{"calls":[]}"#
    );
    // The sink keeps what the journal forgot: history is not the journal.
    assert_eq!(kept.wait_for(1).len(), 1);
    post(mock.address(), "/login", "{}");
    assert_eq!(journal_ids(&get(mock.address(), "/__preman/calls")), [2]);
}

#[test]
fn given_journal_call_when_read_then_not_captured() {
    let ws = Workspace::new();
    let kept = Arc::new(Kept::default());
    let mock = start(&ws, MockConfig::default(), &kept);
    post(mock.address(), "/login", "{}");
    get(mock.address(), "/__preman/calls");
    let routes = get(mock.address(), "/__preman/routes");
    assert_eq!(routes.status, 200);
    let table: serde_json::Value = serde_json::from_str(&routes.body).expect("JSON routes");
    assert_eq!(table["routes"].as_array().map(Vec::len), Some(3));
    assert_eq!(table["conflicts"][0]["path"], "/profile");
    let other = get(mock.address(), "/__preman/other");
    assert_eq!(other.status, 404);
    assert_eq!(other.header("x-preman-mock"), Some("no-match"));
    post(mock.address(), "/login", "{}");

    let calls = kept.wait_for(2);
    std::thread::sleep(Duration::from_millis(100));
    let calls_now = kept.calls.lock().expect("the captures").len();
    assert_eq!(calls_now, 2, "{calls:?}");
    assert_eq!(journal_ids(&get(mock.address(), "/__preman/calls")), [1, 2]);
}

/// An address of this machine that is not loopback, when it has one.
fn outside_address() -> Option<std::net::IpAddr> {
    let probe = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    // TEST-NET-1: nothing is sent; connecting only picks the interface a packet would leave by.
    probe.connect("192.0.2.1:9").ok()?;
    let ip = probe.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then_some(ip)
}

#[test]
fn given_remote_peer_when_journal_then_403() {
    let Some(outside) = outside_address() else {
        eprintln!("skipped: this machine has no address besides loopback");
        return;
    };
    let ws = Workspace::new();
    let kept = Arc::new(Kept::default());
    let config = MockConfig {
        host: outside,
        ..MockConfig::default()
    };
    let mock = start(&ws, config, &kept);
    // Connecting to the outside address from this machine makes the peer that address too.
    let reply = get(mock.address(), "/__preman/calls");
    assert_eq!(reply.status, 403);
    assert_eq!(reply.header("x-preman-mock"), Some("refused"));
    let calls = kept.wait_for(1);
    assert_eq!(calls[0].path, "/__preman/calls");
    assert_eq!(calls[0].status, 403);
    assert!(matches!(calls[0].answer, AnswerKind::Refused));
}
