//! The code mock's budgets that are a function call (`docs/performance.md`): starting a mock whose
//! script is 64 KiB, answering a trivial call, and one `pm.state` read or write from the script.
//!
//! As in `crates/preman-mock/tests/perf.rs`, the clock cases are skipped when
//! `PREMAN_SKIP_PERF=1`, which CI sets, and in a debug build: run them with
//! `cargo test --release -p preman-mock-js --test perf`.

use std::fmt::Write as _;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use preman_mock::{CaptureSink, CapturedCall};
use preman_mock_js::{CodeMockHandle, CodeMockOptions, CodeMockServer, MockPort};
use preman_workspace::discover::require_workspace;
use preman_workspace::mocks::{CodeMock, code_mocks};

const START_BUDGET: Duration = Duration::from_millis(50);
const CALL_P50_BUDGET: Duration = Duration::from_millis(1);
const STATE_P50_BUDGET: Duration = Duration::from_micros(50);
/// The size of the script the start budget is held for, as `docs/performance.md` states it.
const SCRIPT_BYTES: usize = 64 * 1024;
const CALLS: usize = 200;
/// Each state call reads and writes this many times, so the per-operation cost stands above the
/// cost of the call around it.
const STATE_OPS: usize = 500;
const STATE_CALLS: usize = 20;
const ATTEMPTS: usize = 3;
const SKIP_ENV_VAR: &str = "PREMAN_SKIP_PERF";
const MOCK: &str = "perf-api";
const READ_TIMEOUT: Duration = Duration::from_secs(30);

fn skipped() -> bool {
    if std::env::var(SKIP_ENV_VAR).as_deref() == Ok("1") {
        eprintln!("skipped: {SKIP_ENV_VAR}=1");
        return true;
    }
    if cfg!(debug_assertions) {
        eprintln!(
            "skipped: a debug build; run `cargo test --release -p preman-mock-js --test perf`"
        );
        return true;
    }
    false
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

/// A handler for `/ping` and `/state`, padded with route functions to 64 KiB of code the engine
/// has to compile, as a mock with many endpoints would be.
fn script() -> String {
    let mut text = String::from(
        "const http = require(\"http\");\n\
         const server = http.createServer(async (req, res) => {\n  \
           // @endpoint GET /ping\n  \
           if (req.url === \"/ping\") {\n    \
             res.writeHead(200, { \"content-type\": \"application/json\" });\n    \
             return res.end('{\"ok\":true}');\n  \
           }\n  \
           // @endpoint GET /state\n  \
           if (req.url === \"/state\") {\n    \
             for (let i = 0; i < OPS; i++) {\n      \
               await pm.state.set(\"count\", i);\n      \
               await pm.state.get(\"count\");\n    \
             }\n    \
             return res.end(\"done\");\n  \
           }\n  \
           const route = routes[req.url];\n  \
           res.writeHead(route ? 200 : 404);\n  \
           res.end(route ? JSON.stringify(route(req)) : \"\");\n\
         });\n\
         server.listen(process.env.PORT);\n\
         const routes = {};\n",
    )
    .replace("OPS", &STATE_OPS.to_string());
    let mut i = 0;
    while text.len() < SCRIPT_BYTES {
        let _ = write!(
            text,
            "// @endpoint GET /items/{i}\n\
             routes[\"/items/{i}\"] = function route{i}(req) {{\n  \
               const items = [1, 2, 3, 4].map((n) => ({{ id: n * {i}, path: req.url, name: `item ${{n}}` }}));\n  \
               return {{ route: {i}, items, total: items.reduce((sum, item) => sum + item.id, 0) }};\n\
             }};\n"
        );
        i += 1;
    }
    text
}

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
        let folder = root.join("postman/mocks").join(MOCK);
        std::fs::create_dir_all(&folder).expect("the mock folder");
        std::fs::write(
            folder.join("config.yaml"),
            format!("name: {MOCK}\nslug: {MOCK}\n"),
        )
        .expect("the manifest");
        std::fs::write(folder.join("default.js"), script()).expect("the script");
        let root = std::fs::canonicalize(&root).expect("the copy");
        Self {
            _dir: dir,
            root: root.to_string_lossy().into_owned(),
        }
    }

    fn mock(&self) -> CodeMock {
        let ws = require_workspace(&self.root).expect("the workspace");
        code_mocks(&ws)
            .expect("the mocks")
            .mocks
            .into_iter()
            .find(|mock| mock.name == MOCK)
            .expect("the mock")
    }
}

struct Dropped;

impl CaptureSink for Dropped {
    fn captured(&self, _call: CapturedCall) {}
}

fn start(ws: &Workspace, mock: &CodeMock) -> CodeMockHandle {
    let options = CodeMockOptions {
        port: MockPort::Any,
        ..CodeMockOptions::default()
    };
    CodeMockServer::start(&ws.root, mock, options, Arc::new(Dropped)).expect("the mock starts")
}

/// One call on its own connection, as a client without keep-alive sends it; the status.
fn get(address: SocketAddr, path: &str) -> u16 {
    let mut stream = TcpStream::connect(address).expect("connect");
    stream
        .set_read_timeout(Some(READ_TIMEOUT))
        .expect("a read timeout");
    let raw = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
    stream.write_all(raw.as_bytes()).expect("write the call");
    let mut bytes = Vec::new();
    let _ = stream.read_to_end(&mut bytes);
    String::from_utf8_lossy(&bytes)
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or(0)
}

fn median(mut samples: Vec<Duration>) -> Duration {
    samples.sort();
    samples[samples.len() / 2]
}

fn timed_calls(address: SocketAddr, path: &str, count: usize) -> Duration {
    let samples = (0..count)
        .map(|_| {
            let began = Instant::now();
            assert_eq!(get(address, path), 200, "{path} answers");
            began.elapsed()
        })
        .collect();
    median(samples)
}

#[test]
fn given_a_64_kib_script_when_the_mock_starts_then_it_listens_within_budget() {
    if skipped() {
        return;
    }
    let ws = Workspace::new();
    let mock = ws.mock();
    assert!(mock.endpoints.len() > 100, "the padding lists its routes");
    // The first start reads the sandbox's bundles once per process; the budget is for a start.
    start(&ws, &mock).stop(Duration::ZERO);
    let best = (0..ATTEMPTS)
        .map(|_| {
            let began = Instant::now();
            let handle = start(&ws, &mock);
            let took = began.elapsed();
            handle.stop(Duration::ZERO);
            took
        })
        .min()
        .expect("an attempt");
    eprintln!("64 KiB code mock started in {best:?} (budget {START_BUDGET:?})");
    assert!(
        best <= START_BUDGET,
        "started in {best:?}, budget {START_BUDGET:?}"
    );
}

#[test]
fn given_a_running_mock_when_called_then_a_trivial_answer_and_a_state_operation_are_within_budget()
{
    if skipped() {
        return;
    }
    let ws = Workspace::new();
    let handle = start(&ws, &ws.mock());
    let address = handle.address();
    timed_calls(address, "/ping", 20);
    let call = (0..ATTEMPTS)
        .map(|_| timed_calls(address, "/ping", CALLS))
        .min()
        .expect("an attempt");
    eprintln!("trivial call p50 {call:?} (budget {CALL_P50_BUDGET:?})");
    let ops = u32::try_from(STATE_OPS * 2).expect("a small count");
    let state = (0..ATTEMPTS)
        .map(|_| timed_calls(address, "/state", STATE_CALLS).saturating_sub(call) / ops)
        .min()
        .expect("an attempt");
    eprintln!("pm.state operation p50 {state:?} (budget {STATE_P50_BUDGET:?})");
    handle.stop(Duration::ZERO);
    assert!(
        call <= CALL_P50_BUDGET,
        "trivial call p50 {call:?}, budget {CALL_P50_BUDGET:?}"
    );
    assert!(
        state <= STATE_P50_BUDGET,
        "pm.state p50 {state:?}, budget {STATE_P50_BUDGET:?}"
    );
}
