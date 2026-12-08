//! What the flow tests share: the HTTP server the runner's tests use, a server that never
//! answers, a throwaway copy of the HTTP fixture workspace, an event collector, and two kinds that
//! exist only here so the Source and Await contract is proven before a real one ships.

// Each test binary uses its own part of this module.
#![allow(dead_code)]

pub mod kinds;
pub mod servers;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use indexmap::IndexMap;
use preman_flow::engine::{Compiled, FlowEventSink, compile_with};
use preman_flow::kind::NodeKind;
use preman_flow::wire::{FlowEnvelope, FlowEvent};
use preman_flow::{FlowOutcome, FlowPorts, FlowRunArgs, KINDS, read_flow, run_flow};
use preman_runner::EnvironmentChoice;
use preman_workspace::discover::{Workspace, require_workspace};
use serde_json::Value;
use tempfile::TempDir;

pub type Failure = Box<dyn std::error::Error + Send + Sync>;

pub const ENVIRONMENT: &str = "QC";
/// Long enough for a debug build on a busy machine, short enough that a hang fails the suite.
pub const REQUEST_TIMEOUT_MS: u64 = 10_000;

struct Http {
    origin: String,
    _runtime: tokio::runtime::Runtime,
}

/// The routes of `servers::start_http`, started once for the whole binary on a runtime of its
/// own: a flow run builds its own current-thread runtime, which may not nest inside another.
pub fn http_origin() -> &'static str {
    static HTTP: OnceLock<Http> = OnceLock::new();
    &HTTP
        .get_or_init(|| {
            let runtime = server_runtime();
            let origin = runtime
                .block_on(servers::start_http())
                .expect("start the HTTP server");
            Http {
                origin,
                _runtime: runtime,
            }
        })
        .origin
}

fn server_runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("build the server runtime")
}

/// A server that reads one request and never answers; `received` fires when the request is in,
/// `closed` when the client drops the socket.
pub struct Hanging {
    pub origin: String,
    pub received: std::sync::mpsc::Receiver<()>,
    pub closed: std::sync::mpsc::Receiver<()>,
    _runtime: tokio::runtime::Runtime,
}

pub fn hanging_server() -> Hanging {
    let runtime = server_runtime();
    let (received_tx, received) = std::sync::mpsc::channel();
    let (closed_tx, closed) = std::sync::mpsc::channel();
    let origin = runtime
        .block_on(servers::start_hanging(received_tx, closed_tx))
        .expect("start the hanging server");
    Hanging {
        origin,
        received,
        closed,
        _runtime: runtime,
    }
}

pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("the repository root")
        .to_path_buf()
}

pub fn fixture_http_ws() -> PathBuf {
    repo_root().join("tests").join("fixtures").join("http-ws")
}

pub fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("create the copy");
    for entry in std::fs::read_dir(from).expect("read the fixture") {
        let entry = entry.expect("a fixture entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("a file type").is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).expect("copy a fixture file");
        }
    }
}

/// A copy of `tests/fixtures/http-ws`: tests write flows into it.
pub struct Ws {
    pub dir: TempDir,
    pub workspace: Workspace,
}

impl Ws {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().expect("a temp dir");
        copy_dir(&fixture_http_ws(), dir.path());
        let workspace =
            require_workspace(&dir.path().to_string_lossy()).expect("the copied workspace");
        Self { dir, workspace }
    }

    pub fn root(&self) -> &Path {
        self.dir.path()
    }

    pub fn flow_path(&self, name: &str) -> PathBuf {
        self.root().join("postman").join("flows").join(name)
    }

    /// Writes `doc` as `postman/flows/<name>` and returns its path.
    pub fn write_flow(&self, name: &str, doc: &Value) -> PathBuf {
        let path = self.flow_path(name);
        std::fs::create_dir_all(path.parent().expect("a flows dir")).expect("create postman/flows");
        std::fs::write(
            &path,
            serde_json::to_string_pretty(doc).expect("render the flow"),
        )
        .expect("write the flow");
        path
    }

    pub fn compile(&self, name: &str) -> Result<Compiled, preman_errors::PremanError> {
        self.compile_with(name, KINDS)
    }

    pub fn compile_with(
        &self,
        name: &str,
        kinds: &[&dyn NodeKind],
    ) -> Result<Compiled, preman_errors::PremanError> {
        let flow = read_flow(&self.flow_path(name))?;
        compile_with(&flow, &self.workspace, kinds, Vec::new())
    }
}

/// The registry and the test-only kinds.
pub fn all_kinds() -> Vec<&'static dyn NodeKind> {
    let mut all: Vec<&'static dyn NodeKind> = KINDS.to_vec();
    all.extend_from_slice(kinds::TEST_KINDS);
    all
}

/// A run against the shared server, `http_url` fed through the Start input of that name.
pub fn args() -> FlowRunArgs {
    FlowRunArgs {
        environment: EnvironmentChoice::Named(ENVIRONMENT.to_owned()),
        inputs: IndexMap::from([(
            "http_url".to_owned(),
            Value::String(http_origin().to_owned()),
        )]),
        request_timeout_ms: REQUEST_TIMEOUT_MS,
        ..FlowRunArgs::default()
    }
}

pub fn run(compiled: &Compiled, args: &FlowRunArgs) -> FlowOutcome {
    run_flow(compiled, args, FlowPorts::default()).expect("the run starts")
}

/// Every envelope a run emits, in the order the sink saw them.
#[derive(Default)]
pub struct Collect {
    pub events: Mutex<Vec<FlowEnvelope>>,
}

impl FlowEventSink for Collect {
    fn run_id(&self) -> &str {
        "flow-test"
    }

    fn emit(&self, envelope: FlowEnvelope) {
        self.events.lock().expect("the collector").push(envelope);
    }
}

impl Collect {
    pub fn shared() -> Arc<Self> {
        Arc::new(Self::default())
    }
}

/// The node ids of every `FiringStart`, in order.
pub fn firing_order(events: &[FlowEnvelope]) -> Vec<String> {
    events
        .iter()
        .filter_map(|envelope| match &envelope.event {
            FlowEvent::FiringStart { node, .. } => Some(node.clone()),
            _ => None,
        })
        .collect()
}

/// A flow document in Postman's shape, with `nodes` and `connections` as given.
pub fn flow_doc(name: &str, nodes: Value, connections: Value) -> Value {
    serde_json::json!({
        "version": 1,
        "name": name,
        "description": "",
        "flow": {
            "description": "",
            "nodes": nodes,
            "connections": connections,
            "annotations": {},
            "groups": {},
            "webhook": { "payloadContent": "body-only", "responseType": "default" },
            "forms": {},
            "modules": {},
            "io": {},
            "ports": {},
            "meta": {},
            "scenes": {},
            "scenarios": {},
            "config": { "definitions": {}, "constants": {} }
        },
        "lockbox": {},
        "info": { "_postman_id": "00000000-0000-4000-8000-000000000000" },
        "_postman_exported_at": "2026-01-01T00:00:00.000Z",
        "_postman_exported_using": "Postman/Local Mode"
    })
}

pub fn node(type_id: &str, config: Value) -> Value {
    serde_json::json!({
        "type": type_id,
        "pos": { "x": 0, "y": 0 },
        "config": config,
        "ui": { "data": {}, "namedInputsExpanded": false }
    })
}

pub fn connection(source: &str, source_port: &str, target: &str, target_port: &str) -> Value {
    serde_json::json!({ "source": source, "sourcePort": source_port, "target": target, "targetPort": target_port })
}

/// A Start node with one input per key.
pub fn start(inputs: &[(&str, &str)]) -> Value {
    let inputs: Vec<Value> = inputs
        .iter()
        .map(|(id, key)| serde_json::json!({ "id": id, "type": "value/reference@2", "key": key, "typeDef": { "type": "string" } }))
        .collect();
    node(
        "ev/endpoint@3",
        serde_json::json!({ "inputs": inputs, "data": {}, "language": "json", "allowAnyType": false }),
    )
}

/// A request node for `admin/<file>`, with reference variables `(id, key, path)`.
pub fn request(file: &str, vars: &[(&str, &str, &str)]) -> Value {
    let vars: Vec<Value> = vars
        .iter()
        .map(|(id, key, path)| {
            serde_json::json!({ "id": id, "type": "value/reference@2", "kind": "reference", "value": path, "key": key })
        })
        .collect();
    node(
        "task/http-request@2",
        serde_json::json!({
            "element": { "path": format!("postman/collections/admin/{file}.request.yaml") },
            "environment": null,
            "parseBody": "auto",
            "requestVariables": vars,
            "scriptsModifyEnvVars": false,
            "trackGlobalEnvironment": false,
            "ignoreTestResults": false
        }),
    )
}

/// An Output node with one entry per `(id, key)`.
pub fn output(outputs: &[(&str, &str)]) -> Value {
    let outputs: Vec<Value> = outputs
        .iter()
        .map(|(id, key)| serde_json::json!({ "id": id, "key": key }))
        .collect();
    node("ev/output@2", serde_json::json!({ "outputs": outputs }))
}
