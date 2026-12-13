//! The workspace's mock server inside its engine host (record 122, decision 16): the host holds the
//! catalog, the watcher and the variables the routes need, so the listener lives beside them.
//!
//! The window starts and stops it with `EngineCall::Mock*`. Calls reach the shell in batches, one
//! `mock-calls` push per [`MOCK_FLUSH`] at most (record 052), with their bodies, for history; the
//! host keeps the latest session's calls for the window to read one at a time. Its log lines name
//! the port and counts, never a call's path, headers or body (decision 21).

use std::collections::VecDeque;
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use preman_api::PremanError;
use preman_api::mock::{MockRoutes, load_mock_routes};
use preman_api::selection::EnvironmentChoice;
use preman_mock::{
    CaptureSink, DynamicValues, MOCK_DRAIN_MS, MockConfig, MockHandle, MockServer, RouteTable, UnmatchedAnswer,
    routes_document,
};
use preman_runner::SharedFaker;
use protocol::mock::{
    CapturedCall, MOCK_CALLS_KEPT, MockRouteTable, MockSettings, MockState, MockStatus, mock_preview, mock_summary,
};
use protocol::{EngineCall, EngineError, EnginePush};

use crate::diagnostics::{Level, tag_line};
use crate::live::engine_error;
use crate::runs::Post;
use crate::workspace::lock;

/// How long calls gather before one push carries them.
pub const MOCK_FLUSH: Duration = Duration::from_millis(32);
/// The most calls one push carries; a burst past it takes several.
pub const MOCK_FLUSH_MAX: usize = 500;
/// The bodies the host keeps for the window across the latest session's calls; past it the oldest
/// go, as history's own cap does.
pub const MOCK_KEPT_BYTES: usize = 64 * 1024 * 1024;
const SESSION_PREFIX: &str = "mock-app-";
const LOCALHOST: &str = "localhost";
const NOT_KEPT_DETAIL: &str = "the window keeps the latest 1000 calls of the running mock; history keeps the rest";

/// One workspace's mock server, stopped until the window starts it.
pub struct MockHost {
    root: String,
    post: Post,
    inner: Mutex<Inner>,
    kept: Arc<Mutex<Kept>>,
    sessions: AtomicU64,
}

#[derive(Default)]
struct Inner {
    state: MockState,
    running: Option<Running>,
}

struct Running {
    handle: MockHandle,
    routes: Arc<RwLock<Arc<RouteTable>>>,
    environment: EnvironmentChoice,
    batcher: Arc<Batcher>,
    pump: JoinHandle<()>,
}

/// The latest session's calls, oldest first, bounded by count and bytes.
#[derive(Default)]
struct Kept {
    calls: VecDeque<CapturedCall>,
    bytes: usize,
}

impl Kept {
    fn push(&mut self, call: CapturedCall) {
        self.bytes += weight(&call);
        self.calls.push_back(call);
        while self.calls.len() > MOCK_CALLS_KEPT || (self.bytes > MOCK_KEPT_BYTES && self.calls.len() > 1) {
            if let Some(old) = self.calls.pop_front() {
                self.bytes -= weight(&old);
            }
        }
    }

    fn clear(&mut self) {
        self.calls.clear();
        self.bytes = 0;
    }
}

fn weight(call: &CapturedCall) -> usize {
    call.body.len() + call.response.as_ref().map_or(0, |response| response.body.len())
}

impl MockHost {
    pub fn new(root: &str, post: Post) -> Arc<Self> {
        Arc::new(MockHost {
            root: root.to_owned(),
            post,
            inner: Mutex::new(Inner::default()),
            kept: Arc::new(Mutex::new(Kept::default())),
            sessions: AtomicU64::new(0),
        })
    }

    /// The answer to a `Mock*` call, or `None` for any other call.
    pub fn answer(&self, call: &EngineCall) -> Option<Result<serde_json::Value, EngineError>> {
        let value = match call {
            EngineCall::MockStart { settings, remembered } => to_value(&self.start(settings, *remembered)),
            EngineCall::MockStop => to_value(&self.stop()),
            EngineCall::MockStatus => to_value(&self.status()),
            EngineCall::MockRoutes { environment } => self.routes(environment.as_deref()).and_then(|t| to_value(&t)),
            EngineCall::MockCall { call_id } => self.call(*call_id).and_then(|call| to_value(&call)),
            EngineCall::MockClear => {
                lock(&self.kept).clear();
                Ok(serde_json::Value::Null)
            }
            _ => return None,
        };
        Some(value)
    }

    /// Starts listening with `settings`; already listening, the state as it is.
    pub fn start(&self, settings: &MockSettings, remembered: bool) -> MockState {
        let mut inner = lock(&self.inner);
        if inner.running.is_some() {
            return inner.state.clone();
        }
        let state = match self.listen(settings, remembered) {
            Ok((running, state)) => {
                inner.running = Some(running);
                state
            }
            Err(state) => state,
        };
        inner.state = state.clone();
        drop(inner);
        self.say(&state);
        self.publish(&state);
        state
    }

    fn listen(&self, settings: &MockSettings, remembered: bool) -> Result<(Running, MockState), MockState> {
        let environment = match &settings.environment {
            Some(name) => EnvironmentChoice::Named(name.clone()),
            None => EnvironmentChoice::NoEnvironment,
        };
        let loaded = load_mock_routes(&self.root, None, &environment).map_err(failed)?;
        let host = host_address(&settings.host).ok_or_else(|| MockState::Failed {
            message: format!("address \"{}\" is not an IP address", settings.host),
            details: vec!["use 127.0.0.1 for this machine only, or 0.0.0.0 for the network".to_owned()],
            busy_port: None,
        })?;
        let config = MockConfig {
            host,
            port: settings.port,
            dynamic: DynamicValues::from_source(SharedFaker),
            delay: Duration::from_millis(settings.delay_ms),
            unmatched: settings
                .unmatched_status
                .map_or(UnmatchedAnswer::NoMatch, |status| UnmatchedAnswer::Fixed {
                    status,
                    headers: Vec::new(),
                    body: Vec::new(),
                }),
            ..MockConfig::default()
        };
        let session = format!(
            "{SESSION_PREFIX}{}-{}",
            now_ms(),
            self.sessions.fetch_add(1, Ordering::Relaxed) + 1
        );
        lock(&self.kept).clear();
        let summary = (loaded.table.routes.len(), loaded.conflicts.len());
        let routes = Arc::new(RwLock::new(Arc::new(loaded.table)));
        let batcher = Arc::new(Batcher::new(session.clone(), Arc::clone(&self.kept)));
        let mut moved_from = None;
        let handle = match MockServer::start(
            config.clone(),
            Arc::clone(&routes),
            Arc::clone(&batcher) as Arc<dyn CaptureSink>,
        ) {
            Ok(handle) => handle,
            Err(error) if is_busy(&error, settings.port) && remembered => {
                moved_from = settings.port;
                MockServer::start(
                    MockConfig { port: None, ..config },
                    Arc::clone(&routes),
                    Arc::clone(&batcher) as Arc<dyn CaptureSink>,
                )
                .map_err(failed)?
            }
            Err(error) => {
                let busy_port = settings.port.filter(|_| is_busy(&error, settings.port));
                return Err(MockState::Failed {
                    message: error.message,
                    details: error.details,
                    busy_port,
                });
            }
        };
        let pump = {
            let batcher = Arc::clone(&batcher);
            let post = Arc::clone(&self.post);
            std::thread::spawn(move || batcher.pump(&post))
        };
        let state = MockState::Listening {
            address: handle.address().to_string(),
            session,
            routes: summary.0,
            conflicts: summary.1,
            moved_from,
        };
        Ok((
            Running {
                handle,
                routes,
                environment,
                batcher,
                pump,
            },
            state,
        ))
    }

    /// Stops listening after the calls in flight finish; their captures still arrive.
    pub fn stop(&self) -> MockState {
        let running = {
            let mut inner = lock(&self.inner);
            inner.state = MockState::Stopped;
            inner.running.take()
        };
        if let Some(running) = running {
            let stopped = running.handle.stop(Duration::from_millis(MOCK_DRAIN_MS));
            running.batcher.finish();
            let _ = running.pump.join();
            eprintln!(
                "{}",
                tag_line(
                    Level::Info,
                    &format!(
                        "the mock server stopped after {} calls ({} not shown)",
                        running.batcher.seen.load(Ordering::Relaxed),
                        stopped.dropped_captures
                    )
                )
            );
            self.publish(&MockState::Stopped);
        }
        MockState::Stopped
    }

    pub fn status(&self) -> MockStatus {
        let state = lock(&self.inner).state.clone();
        let calls = lock(&self.kept).calls.iter().cloned().map(mock_summary).collect();
        MockStatus { state, calls }
    }

    /// The running table, or one read now with `environment`'s variables.
    pub fn routes(&self, environment: Option<&str>) -> Result<MockRouteTable, EngineError> {
        let running = lock(&self.inner)
            .running
            .as_ref()
            .map(|running| running.environment.clone());
        let choice = running.unwrap_or_else(|| match environment {
            Some(name) => EnvironmentChoice::Named(name.to_owned()),
            None => EnvironmentChoice::NoEnvironment,
        });
        let loaded = load_mock_routes(&self.root, None, &choice).map_err(engine_error)?;
        route_table(&loaded)
    }

    pub fn call(&self, id: u64) -> Result<CapturedCall, EngineError> {
        self.whole_call(id).map(mock_preview)
    }

    /// The call as kept, bodies whole up to the capture limit: what Save as example writes from.
    pub fn whole_call(&self, id: u64) -> Result<CapturedCall, EngineError> {
        lock(&self.kept)
            .calls
            .iter()
            .find(|call| call.id == id)
            .cloned()
            .ok_or_else(|| EngineError {
                message: format!("mock call {id} is not kept"),
                details: vec![NOT_KEPT_DETAIL.to_owned()],
                exit_code: 1,
            })
    }

    /// The workspace changed: the running listener answers with the routes as they now read, whole
    /// (decision 18). A table that does not build leaves the old one answering.
    pub fn reload(&self) {
        let (routes, environment, session, address) = {
            let inner = lock(&self.inner);
            let Some(running) = inner.running.as_ref() else {
                return;
            };
            let MockState::Listening { session, address, .. } = &inner.state else {
                return;
            };
            (
                Arc::clone(&running.routes),
                running.environment.clone(),
                session.clone(),
                address.clone(),
            )
        };
        match load_mock_routes(&self.root, None, &environment) {
            Ok(loaded) => {
                let counts = (loaded.table.routes.len(), loaded.conflicts.len());
                *routes.write().unwrap_or_else(std::sync::PoisonError::into_inner) = Arc::new(loaded.table);
                let mut inner = lock(&self.inner);
                if let MockState::Listening {
                    routes: count,
                    conflicts,
                    moved_from,
                    ..
                } = &inner.state
                {
                    let state = MockState::Listening {
                        address,
                        session,
                        routes: counts.0,
                        conflicts: counts.1,
                        moved_from: *moved_from,
                    };
                    if (*count, *conflicts) != counts {
                        eprintln!(
                            "{}",
                            tag_line(
                                Level::Info,
                                &format!("the mock server reloaded {} routes ({} conflicts)", counts.0, counts.1)
                            )
                        );
                    }
                    inner.state = state.clone();
                    drop(inner);
                    self.publish(&state);
                }
            }
            Err(error) => eprintln!(
                "{}",
                tag_line(
                    Level::Warn,
                    &format!("the mock server kept its routes: {}", error.message)
                )
            ),
        }
    }

    fn publish(&self, state: &MockState) {
        (self.post)(EnginePush::MockState { state: state.clone() });
    }

    fn say(&self, state: &MockState) {
        let line = match state {
            MockState::Listening {
                address,
                routes,
                conflicts,
                moved_from,
                ..
            } => {
                let moved = moved_from.map_or_else(String::new, |port| format!(", port {port} was busy"));
                (
                    Level::Info,
                    format!("the mock server listens on {address} ({routes} routes, {conflicts} conflicts{moved})"),
                )
            }
            MockState::Failed { message, .. } => (Level::Warn, format!("the mock server did not start: {message}")),
            MockState::Stopped => return,
        };
        eprintln!("{}", tag_line(line.0, &line.1));
    }
}

/// `localhost` binds the loopback address; anything else must be an address.
fn host_address(host: &str) -> Option<IpAddr> {
    let host = host.trim();
    if host.is_empty() || host.eq_ignore_ascii_case(LOCALHOST) {
        return Some(preman_mock::DEFAULT_HOST);
    }
    host.parse().ok()
}

fn is_busy(error: &PremanError, port: Option<u16>) -> bool {
    port.is_some_and(|port| error.message == format!("port {port} is in use"))
}

fn failed(error: PremanError) -> MockState {
    MockState::Failed {
        message: error.message,
        details: error.details,
        busy_port: None,
    }
}

fn route_table(loaded: &MockRoutes) -> Result<MockRouteTable, EngineError> {
    let document = serde_json::Value::Object(routes_document(&loaded.table, &loaded.conflicts));
    let mut table: MockRouteTable = serde_json::from_value(document).map_err(|error| EngineError {
        message: format!("unreadable routes: {error}"),
        details: Vec::new(),
        exit_code: 1,
    })?;
    table.without_examples = loaded.without_examples();
    Ok(table)
}

fn to_value<T: serde::Serialize>(value: &T) -> Result<serde_json::Value, EngineError> {
    serde_json::to_value(value).map_err(|error| EngineError {
        message: error.to_string(),
        details: Vec::new(),
        exit_code: 1,
    })
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX))
}

/// Gathers one session's captures into pushes of at most [`MOCK_FLUSH_MAX`], one per
/// [`MOCK_FLUSH`].
struct Batcher {
    session: String,
    kept: Arc<Mutex<Kept>>,
    batch: Mutex<Batch>,
    wake: Condvar,
    seen: AtomicU64,
}

#[derive(Default)]
struct Batch {
    calls: Vec<CapturedCall>,
    finished: bool,
}

impl CaptureSink for Batcher {
    fn captured(&self, call: CapturedCall) {
        self.seen.fetch_add(1, Ordering::Relaxed);
        lock(&self.kept).push(call.clone());
        lock(&self.batch).calls.push(call);
        self.wake.notify_one();
    }
}

impl Batcher {
    fn new(session: String, kept: Arc<Mutex<Kept>>) -> Self {
        Batcher {
            session,
            kept,
            batch: Mutex::new(Batch::default()),
            wake: Condvar::new(),
            seen: AtomicU64::new(0),
        }
    }

    fn finish(&self) {
        lock(&self.batch).finished = true;
        self.wake.notify_one();
    }

    fn pump(&self, post: &Post) {
        loop {
            let batch = lock(&self.batch);
            let batch = self
                .wake
                .wait_while(batch, |batch| batch.calls.is_empty() && !batch.finished)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let finished = batch.finished;
            drop(batch);
            if !finished {
                // A burst lands in one push rather than one per call.
                std::thread::sleep(MOCK_FLUSH);
            }
            let calls = std::mem::take(&mut lock(&self.batch).calls);
            for chunk in calls.chunks(MOCK_FLUSH_MAX) {
                post(EnginePush::MockCalls {
                    session: self.session.clone(),
                    calls: chunk.to_vec(),
                });
            }
            if finished && lock(&self.batch).calls.is_empty() {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(id: u64, body: usize) -> CapturedCall {
        CapturedCall {
            id,
            at: id,
            method: "POST".into(),
            path: "/hooks".into(),
            query: String::new(),
            headers: Vec::new(),
            body: "a".repeat(body),
            body_encoding: protocol::mock::BodyEncoding::Text,
            body_size: body as u64,
            clipped: false,
            remote: "127.0.0.1:1".into(),
            answer: protocol::mock::AnswerKind::NoMatch,
            status: 404,
            duration_ms: 0,
            response: None,
        }
    }

    #[test]
    fn given_more_calls_than_kept_when_pushed_then_the_oldest_go() {
        let mut kept = Kept::default();
        for id in 1..=(MOCK_CALLS_KEPT as u64 + 1) {
            kept.push(call(id, 1));
        }
        assert_eq!(kept.calls.len(), MOCK_CALLS_KEPT);
        assert_eq!(kept.calls.front().map(|call| call.id), Some(2));
    }

    #[test]
    fn given_bodies_past_the_kept_bytes_when_pushed_then_the_oldest_go() {
        let mut kept = Kept::default();
        for id in 1..=3 {
            kept.push(call(id, MOCK_KEPT_BYTES / 2));
        }
        assert_eq!(kept.calls.iter().map(|call| call.id).collect::<Vec<_>>(), [2, 3]);
        assert_eq!(kept.bytes, MOCK_KEPT_BYTES);
    }

    #[test]
    fn given_localhost_or_an_address_when_read_then_it_binds_and_a_name_does_not() {
        assert_eq!(host_address("localhost"), Some(preman_mock::DEFAULT_HOST));
        assert_eq!(host_address(""), Some(preman_mock::DEFAULT_HOST));
        assert_eq!(host_address("0.0.0.0").map(|ip| ip.is_unspecified()), Some(true));
        assert_eq!(host_address("example.com"), None);
    }

    #[test]
    fn given_a_burst_when_pumped_then_pushes_carry_at_most_the_flush_max() {
        let batcher = Arc::new(Batcher::new("s".into(), Arc::new(Mutex::new(Kept::default()))));
        for id in 1..=(MOCK_FLUSH_MAX as u64 + 1) {
            batcher.captured(call(id, 0));
        }
        batcher.finish();
        let sizes = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&sizes);
        let post: Post = Arc::new(move |push| {
            if let EnginePush::MockCalls { calls, .. } = push {
                lock(&seen).push(calls.len());
            }
        });
        batcher.pump(&post);
        assert_eq!(*lock(&sizes), [MOCK_FLUSH_MAX, 1]);
    }

    mod host {
        use std::io::{Read, Write};
        use std::net::TcpStream;
        use std::path::Path;
        use std::sync::mpsc;

        use protocol::mock::MockStatus;
        use protocol::{EngineRequest, EngineResponse};

        use super::*;
        use crate::engine_host::{HostCall, InProcess};
        use crate::hosts::Reply;
        use crate::live::tests::copy;

        const WAIT: Duration = Duration::from_secs(20);
        const EXAMPLE: &str = "postman/collections/admin/.resources/Login.resources/examples/Signed in.example.yaml";

        fn workspace() -> (tempfile::TempDir, String) {
            let dir = tempfile::tempdir().unwrap();
            let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/http-ws");
            copy(&source, dir.path());
            let example = dir.path().join(EXAMPLE);
            std::fs::create_dir_all(example.parent().unwrap()).unwrap();
            std::fs::write(
                &example,
                "$kind: http-example\nname: Signed in\nrequest:\n  method: POST\n  url: \"{{http_url}}/login\"\nresponse:\n  statusCode: 200\n  body:\n    type: json\n    content: '{\"token\":\"t-1\"}'\n",
            )
            .unwrap();
            let root = dir.path().canonicalize().unwrap().to_string_lossy().into_owned();
            (dir, root)
        }

        fn host(root: &str) -> (InProcess, mpsc::Receiver<EnginePush>) {
            let (sender, receiver) = mpsc::channel();
            let sender = Mutex::new(sender);
            let post: Post = Arc::new(move |push| {
                let _ = lock(&sender).send(push);
            });
            (InProcess::new(root, post).unwrap(), receiver)
        }

        fn engine<T: serde::de::DeserializeOwned>(host: &InProcess, call: EngineCall) -> Result<T, EngineError> {
            match host.call(HostCall::Engine {
                request: EngineRequest { id: 1, call },
            }) {
                Some(Reply::Json(text)) => serde_json::from_str::<EngineResponse>(&text).unwrap().into_result(),
                _ => panic!("no answer"),
            }
        }

        fn start(host: &InProcess, port: Option<u16>, remembered: bool) -> MockState {
            engine(
                host,
                EngineCall::MockStart {
                    settings: MockSettings {
                        port,
                        environment: Some("QC".to_owned()),
                        ..MockSettings::default()
                    },
                    remembered,
                },
            )
            .unwrap()
        }

        fn post_login(address: &str) -> String {
            let mut stream = TcpStream::connect(address).unwrap();
            let body = r#"{"user":"ada"}"#;
            write!(
                stream,
                "POST /login HTTP/1.1\r\nHost: {address}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            let mut answer = String::new();
            stream.read_to_string(&mut answer).unwrap();
            answer
        }

        fn next_calls(receiver: &mpsc::Receiver<EnginePush>) -> (String, Vec<CapturedCall>) {
            loop {
                if let EnginePush::MockCalls { session, calls } = receiver.recv_timeout(WAIT).expect("a push") {
                    return (session, calls);
                }
            }
        }

        #[test]
        fn given_a_started_mock_when_a_call_arrives_then_it_is_pushed_kept_and_read_whole() {
            let (_dir, root) = workspace();
            let (host, receiver) = host(&root);
            let MockState::Listening {
                address,
                session,
                routes,
                ..
            } = start(&host, None, false)
            else {
                panic!("not listening");
            };
            assert_eq!(routes, 1);
            assert!(post_login(&address).contains(r#"{"token":"t-1"}"#));

            let (pushed, calls) = next_calls(&receiver);
            assert_eq!(pushed, session);
            assert_eq!(
                calls[0].body, r#"{"user":"ada"}"#,
                "the shell's push carries the body for history"
            );
            let status: MockStatus = engine(&host, EngineCall::MockStatus).unwrap();
            assert_eq!(status.calls.len(), 1);
            assert_eq!(status.calls[0].body, "", "the status lists calls without bodies");
            let call: CapturedCall = engine(&host, EngineCall::MockCall { call_id: calls[0].id }).unwrap();
            assert_eq!(call.body, r#"{"user":"ada"}"#);
            assert_eq!(
                call.response.map(|response| response.body),
                Some(r#"{"token":"t-1"}"#.to_owned())
            );
            let table: MockRouteTable = engine(&host, EngineCall::MockRoutes { environment: None }).unwrap();
            assert_eq!(table.routes[0].path, "/login");

            assert_eq!(
                engine::<MockState>(&host, EngineCall::MockStop).unwrap(),
                MockState::Stopped
            );
            assert!(TcpStream::connect(&address).is_err(), "the port is free again");
            let _: serde_json::Value = engine(&host, EngineCall::MockClear).unwrap();
            assert!(engine::<CapturedCall>(&host, EngineCall::MockCall { call_id: 1 }).is_err());
        }

        #[test]
        fn given_a_busy_port_when_started_then_a_typed_one_fails_and_a_remembered_one_moves() {
            let (_dir, root) = workspace();
            let (host, _receiver) = host(&root);
            let holder = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let busy = holder.local_addr().unwrap().port();

            let MockState::Failed { busy_port, .. } = start(&host, Some(busy), false) else {
                panic!("a busy typed port fails");
            };
            assert_eq!(busy_port, Some(busy));
            let MockState::Listening {
                moved_from, address, ..
            } = start(&host, Some(busy), true)
            else {
                panic!("a busy remembered port moves");
            };
            assert_eq!(moved_from, Some(busy));
            assert!(!address.ends_with(&format!(":{busy}")));
            let _: MockState = engine(&host, EngineCall::MockStop).unwrap();
        }

        #[test]
        fn given_a_running_mock_when_an_example_is_added_then_the_routes_reload() {
            let (dir, root) = workspace();
            let (host, receiver) = host(&root);
            // The watcher starts with the first catalog, as the window's open does.
            let _ = host.call(HostCall::Catalog);
            let MockState::Listening { .. } = start(&host, None, false) else {
                panic!("not listening");
            };
            let profile = dir
                .path()
                .join("postman/collections/admin/.resources/Profile.resources/examples/Main.example.yaml");
            std::fs::create_dir_all(profile.parent().unwrap()).unwrap();
            std::fs::write(
                &profile,
                "$kind: http-example\nrequest:\n  url: /profile\nresponse:\n  statusCode: 200\n",
            )
            .unwrap();
            loop {
                if let EnginePush::MockState {
                    state: MockState::Listening { routes: 2, .. },
                } = receiver.recv_timeout(WAIT).expect("a reload")
                {
                    break;
                }
            }
            let _: MockState = engine(&host, EngineCall::MockStop).unwrap();
        }
    }
}
