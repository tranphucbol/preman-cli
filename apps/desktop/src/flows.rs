//! Flows in the engine process (plan 034): a flow tab's document, the canvas's edits, and runs.
//!
//! `preman-api` cannot read a flow's graph: `preman-flow` runs its requests through
//! `preman-runner`, which already depends on `preman-api`. So the host hands this module a flow's
//! text and the splices it writes, and the compiling happens here, as the command line does it.
//!
//! A run's events leave in batches every [`FLOW_FLUSH`], so a source that sees hundreds of items
//! a second repaints the canvas once a frame; `flow-done` is always the last word.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use preman_api::PremanError;
use preman_api::flow_settings::{SettingScope, set_scripts_write as set_scripts_write_in};
use preman_api::host::{EngineHost, NodeDocument, resolve_within_root};
use preman_flow::wire::{Canceller, FlowDocument, FlowEditOp, FlowEnvelope};
use preman_flow::{FlowEventSink, FlowPorts, FlowRunArgs, RawFlow, compile, inspect, read_flow, run_flow};
use preman_runner::{AbortSignal, BodyStore};
use preman_workspace::discover::require_workspace;
use protocol::flow::{FlowEdited, FlowRunRequest};
use protocol::{EngineError, EnginePush};

use crate::live::engine_error;
use crate::runs::Post;
use crate::workspace::lock;

/// How long a flow's events may wait for company before they leave: about three frames.
pub const FLOW_FLUSH: Duration = Duration::from_millis(50);
pub(crate) const FLOW_RUN_PREFIX: &str = "flow-";

/// A flow node's document as the tab reads it: the file's JSON, and the graph `preman-flow` makes
/// of it, or why it could not.
pub fn flow_document(root: &str, file: &str, text: &str) -> FlowDocument {
    let doc = serde_json::from_str(text).unwrap_or(serde_json::Value::Null);
    let flow = match RawFlow::parse(Path::new(file), text.to_owned()) {
        Ok(flow) => flow,
        Err(error) => {
            return FlowDocument {
                doc,
                view: None,
                error: Some(error.message),
            };
        }
    };
    match require_workspace(root) {
        Ok(workspace) => FlowDocument {
            view: Some(inspect(&flow, &workspace)),
            doc,
            error: None,
        },
        Err(error) => FlowDocument {
            doc,
            view: None,
            error: Some(error.message),
        },
    }
}

/// `document` with a flow's `data` replaced by its [`FlowDocument`]; any other kind unchanged.
pub fn with_flow_data(root: &str, mut document: NodeDocument) -> NodeDocument {
    if document.kind == preman_api::host::DocumentKind::Flow {
        let data = flow_document(root, &document.file, &document.text);
        document.data = serde_json::to_value(data).unwrap_or(serde_json::Value::Null);
    }
    document
}

/// The canvas's edits to one flow, as splices of its file.
pub fn edit_flow(host: &EngineHost, node_id: &str, ops: &[FlowEditOp]) -> Result<FlowEdited, EngineError> {
    let mut created = Vec::new();
    let document = host
        .edit_flow(node_id, |text| {
            let (next, result) = preman_flow::apply_edits(text, ops)?;
            created = result.created;
            Ok(next)
        })
        .map_err(engine_error)?;
    let document = with_flow_data(host.root(), document);
    let document = serde_json::to_value(&document)
        .and_then(serde_json::from_value)
        .map_err(|error| engine_error(PremanError::new(format!("unreadable flow document: {error}"))))?;
    Ok(FlowEdited { document, created })
}

/// The palette's kinds.
pub fn kinds() -> Vec<&'static preman_flow::kind::KindDescriptor> {
    preman_flow::kinds()
}

/// A JSON Schema the example validates against, for Validate's `Generate from example`. Both
/// engines answer it the same: it reads no workspace.
pub fn schema_from_example(json: &str) -> Result<serde_json::Value, EngineError> {
    serde_json::from_str(json)
        .map(|example| preman_flow::schema_from_example(&example))
        .map_err(|error| EngineError {
            message: format!("the example is not JSON: {error}"),
            details: Vec::new(),
            exit_code: 1,
        })
}

/// Writes whether request blocks' scripts may update the environment for the flow `node_id`
/// (record 115), and answers what the flow now reads.
pub fn set_scripts_write(
    root: &str,
    node_id: &str,
    value: Option<bool>,
) -> Result<preman_flow::wire::ScriptsWrite, EngineError> {
    let file = resolve_within_root(root, node_id).map_err(engine_error)?;
    let ws = require_workspace(root).map_err(engine_error)?;
    let flow = preman_workspace::path::relative(&ws.root, &file).replace('\\', "/");
    set_scripts_write_in(root, SettingScope::Flow(&flow), value).map_err(engine_error)?;
    preman_flow::scripts_write(&ws, Path::new(&file)).map_err(engine_error)
}

/// What `.postman/preman.yaml` says for every flow of the workspace at `root`.
pub fn flow_defaults(root: &str) -> Result<preman_flow::wire::FlowDefaults, EngineError> {
    let ws = require_workspace(root).map_err(engine_error)?;
    preman_flow::flow_defaults(&ws).map_err(engine_error)
}

/// Writes the workspace's flow defaults, as Settings > Flows edits them, and answers them as
/// they now read.
pub fn set_flow_defaults(
    root: &str,
    scripts_write: Option<bool>,
) -> Result<preman_flow::wire::FlowDefaults, EngineError> {
    set_scripts_write_in(root, SettingScope::Workspace, scripts_write).map_err(engine_error)?;
    flow_defaults(root)
}

/// The events waiting for their batch, and whether the run is over.
#[derive(Default)]
struct Batch {
    events: Vec<FlowEnvelope>,
    done: bool,
}

/// One run's sink: it keeps the events in order and a thread of its own hands them over.
struct Sink {
    run_id: String,
    batch: Mutex<Batch>,
    wake: Condvar,
    post: Post,
}

impl Sink {
    fn flush(&self) {
        let events = std::mem::take(&mut lock(&self.batch).events);
        if !events.is_empty() {
            (self.post)(EnginePush::FlowEvent { events });
        }
    }

    /// Hands a batch over every [`FLOW_FLUSH`] until the run is done.
    fn pump(&self) {
        loop {
            let batch = lock(&self.batch);
            let (batch, _) = self
                .wake
                .wait_timeout_while(batch, FLOW_FLUSH, |batch| !batch.done)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let done = batch.done;
            drop(batch);
            self.flush();
            if done {
                return;
            }
        }
    }

    fn close(&self) {
        lock(&self.batch).done = true;
        self.wake.notify_all();
    }
}

impl FlowEventSink for Sink {
    fn run_id(&self) -> &str {
        &self.run_id
    }

    fn emit(&self, envelope: FlowEnvelope) {
        lock(&self.batch).events.push(envelope);
    }
}

/// The workspace's flow runs: started, cancelled, and each one's `flow-done`.
pub struct FlowRuns {
    root: String,
    bodies: Arc<Mutex<BodyStore>>,
    post: Post,
    next: AtomicU64,
    /// When this engine began, in unix ms: part of every run id, so a run of an engine started
    /// later never takes an id an agent still waits on.
    began: u64,
    live: Mutex<HashMap<String, AbortSignal>>,
}

impl FlowRuns {
    pub fn new(root: &str, bodies: Arc<Mutex<BodyStore>>, post: Post) -> Self {
        Self {
            root: root.to_owned(),
            bodies,
            post,
            next: AtomicU64::new(0),
            began: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| u64::try_from(since.as_millis()).unwrap_or(u64::MAX)),
            live: Mutex::new(HashMap::new()),
        }
    }

    /// Compiles the flow and starts it on a thread of its own; a flow that does not compile is
    /// the answer, and nothing is pushed.
    pub fn start(self: &Arc<Self>, request: &FlowRunRequest) -> Result<String, EngineError> {
        let file = resolve_within_root(&self.root, &request.node_id).map_err(engine_error)?;
        let workspace = require_workspace(&self.root).map_err(engine_error)?;
        let raw = read_flow(Path::new(&file)).map_err(engine_error)?;
        let compiled = compile(&raw, &workspace).map_err(engine_error)?;
        let args = run_args(request);
        let run_id = run_id(self.began, self.next.fetch_add(1, Ordering::Relaxed) + 1);
        let signal = AbortSignal::new();
        lock(&self.live).insert(run_id.clone(), signal.clone());
        let sink = Arc::new(Sink {
            run_id: run_id.clone(),
            batch: Mutex::new(Batch::default()),
            wake: Condvar::new(),
            post: Arc::clone(&self.post),
        });
        let pump = Arc::clone(&sink);
        // The one thread that posts this run's events, so no batch overtakes another.
        let pump = std::thread::spawn(move || pump.pump());
        let runs = Arc::clone(self);
        let id = run_id.clone();
        std::thread::spawn(move || {
            let ports = FlowPorts {
                sink: Some(Arc::clone(&sink) as Arc<dyn FlowEventSink>),
                bodies: Some(Arc::clone(&runs.bodies)),
                signal: Some(signal),
                cancelled_by: Canceller::User,
            };
            // A panic in the run must still end it: the sink closes and FlowDone goes out, or the
            // page and an agent's wait_run would wait on a run that is gone.
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_flow(&compiled, &args, ports)))
                .unwrap_or_else(|panic| Err(PremanError::new(format!("{RUN_PANICKED} {}", panic_text(&*panic)))));
            sink.close();
            let _ = pump.join();
            lock(&runs.live).remove(&id);
            (runs.post)(EnginePush::FlowDone {
                run_id: id,
                error: result.err().map(engine_error),
            });
        });
        Ok(run_id)
    }

    /// Stops a run in flight; an unknown or finished one is left alone.
    pub fn cancel(&self, run_id: &str) {
        if let Some(signal) = lock(&self.live).get(run_id) {
            signal.abort();
        }
    }
}

/// What a run that panicked ends with, before the panic's own text.
const RUN_PANICKED: &str = "the flow run stopped on an internal error:";

fn panic_text(panic: &(dyn std::any::Any + Send)) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|text| (*text).to_owned())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_default()
}

/// A run's id: the engine's start and the run's number in it.
fn run_id(began: u64, number: u64) -> String {
    format!("{FLOW_RUN_PREFIX}{began}-{number}")
}

fn run_args(request: &FlowRunRequest) -> FlowRunArgs {
    let defaults = FlowRunArgs::default();
    FlowRunArgs {
        environment: crate::run_live::environment(request.environment.as_ref()),
        inputs: request
            .inputs
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
        scenario: request.scenario.clone(),
        timeout_ms: request.timeout_ms.unwrap_or(defaults.timeout_ms),
        idle_ms: request.idle_ms.unwrap_or(defaults.idle_ms),
        until_output: request.until_output,
        ..defaults
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::mpsc;

    use preman_flow::wire::{FlowEvent, Position, StopReason};
    use protocol::{EngineCall, EngineRequest, Intent, RunAcknowledgement};

    use super::*;
    use crate::engine_host::{HostCall, InProcess};
    use crate::hosts::Reply;
    use crate::live::tests::copy;

    const FLOW: &str = "postman/flows/login-profile.flow";
    /// Long enough for a debug build's refused connection, short enough that a hang fails.
    const DONE_WITHIN: Duration = Duration::from_secs(60);

    fn http_fixture() -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/http-ws");
        copy(&source, dir.path());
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

    fn answer(host: &InProcess, call: HostCall) -> serde_json::Value {
        match host.call(call) {
            Some(Reply::Json(text)) => serde_json::from_str(&text).unwrap(),
            _ => panic!("no answer"),
        }
    }

    fn engine(host: &InProcess, call: EngineCall) -> serde_json::Value {
        answer(
            host,
            HostCall::Engine {
                request: EngineRequest { id: 7, call },
            },
        )
    }

    fn until_done(receiver: &mpsc::Receiver<EnginePush>) -> Vec<EnginePush> {
        let mut pushes = Vec::new();
        loop {
            let push = receiver.recv_timeout(DONE_WITHIN).expect("the run ends");
            let done = matches!(push, EnginePush::FlowDone { .. });
            pushes.push(push);
            if done {
                return pushes;
            }
        }
    }

    #[test]
    fn given_two_engines_when_each_starts_its_first_run_then_their_ids_differ() {
        assert_ne!(run_id(1_000, 1), run_id(2_000, 1));
        assert!(run_id(1_000, 1).starts_with(FLOW_RUN_PREFIX));
    }

    #[test]
    fn given_a_flow_when_read_then_its_data_is_the_file_and_the_graph_preman_makes_of_it() {
        let (_dir, root) = http_fixture();
        let (host, _pushes) = host(&root);
        let document = engine(
            &host,
            EngineCall::ReadNode {
                node_id: FLOW.to_owned(),
            },
        );
        assert_eq!(document["data"]["kind"], "flow");
        let data = &document["data"]["data"];
        assert_eq!(data["doc"]["name"], "Login then profile");
        let nodes = data["view"]["nodes"].as_array().unwrap();
        assert_eq!(nodes.len(), 5);
        assert_eq!(data["view"]["problems"], serde_json::json!([]));
    }

    /// The stub engine shows the `flows` sample from fixtures; they must be what this engine
    /// answers. `PREMAN_WRITE_SAMPLES=1` rewrites them.
    #[test]
    fn given_the_flows_sample_when_compared_to_the_engine_then_it_is_current() {
        let (_dir, root) = http_fixture();
        let (host, _pushes) = host(&root);
        let rooted = |value: &serde_json::Value| value.to_string().replace(&root, protocol::sample::ROOT);
        let catalog = engine(&host, EngineCall::Catalog);
        let mut documents = String::new();
        for node in catalog["data"]["nodes"].as_array().unwrap() {
            if node["kind"] == "flow" {
                let node_id = node["id"].as_str().unwrap().to_owned();
                let document = engine(&host, EngineCall::ReadNode { node_id });
                documents.push_str(&rooted(&document["data"]));
                documents.push('\n');
            }
        }
        let kinds = engine(&host, EngineCall::FlowKinds);
        let expected = [
            (protocol::sample::FLOWS_CATALOG_FILE, rooted(&catalog["data"]) + "\n"),
            (protocol::sample::FLOW_DOCUMENTS_FILE, documents),
            (protocol::sample::FLOW_KINDS_FILE, rooted(&kinds["data"]) + "\n"),
        ];
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/preman-protocol");
        let write = std::env::var_os("PREMAN_WRITE_SAMPLES").is_some();
        for (file, text) in expected {
            let path = fixtures.join(file);
            if write {
                std::fs::write(&path, &text).unwrap();
            }
            let current = std::fs::read_to_string(&path).unwrap();
            assert!(
                current == text,
                "{file} is stale; rerun this test with PREMAN_WRITE_SAMPLES=1"
            );
        }
    }

    #[test]
    fn given_the_kinds_call_then_every_kind_preman_runs_is_answered() {
        let (_dir, root) = http_fixture();
        let (host, _pushes) = host(&root);
        let answer = engine(&host, EngineCall::FlowKinds);
        let kinds = answer["data"].as_array().unwrap();
        assert_eq!(kinds.len(), preman_flow::KINDS.len());
    }

    #[test]
    fn given_a_flow_edit_intent_when_applied_then_the_file_changes_and_the_document_comes_back() {
        let (_dir, root) = http_fixture();
        let (host, _pushes) = host(&root);
        let before = std::fs::read_to_string(Path::new(&root).join(FLOW)).unwrap();
        let answer = answer(
            &host,
            HostCall::Intent {
                intent: Intent::FlowEdit {
                    node_id: FLOW.to_owned(),
                    ops: vec![FlowEditOp::MoveNode {
                        node: "l0gin001".to_owned(),
                        pos: Position { x: 40.0, y: 80.0 },
                    }],
                },
            },
        );
        let edited: FlowEdited = serde_json::from_value(answer["data"].clone()).unwrap();
        let after = std::fs::read_to_string(Path::new(&root).join(FLOW)).unwrap();
        assert_ne!(before, after);
        assert_eq!(edited.document.text, after);
        assert_eq!(edited.document.data["doc"]["flow"]["nodes"]["l0gin001"]["pos"]["x"], 40);
        assert!(edited.created.is_empty());
    }

    #[test]
    fn given_a_request_block_added_empty_when_a_request_is_picked_then_its_problem_clears() {
        let (_dir, root) = http_fixture();
        let (host, _pushes) = host(&root);
        let edit = |ops: Vec<FlowEditOp>| -> FlowEdited {
            let answer = answer(
                &host,
                HostCall::Intent {
                    intent: Intent::FlowEdit {
                        node_id: FLOW.to_owned(),
                        ops,
                    },
                },
            );
            serde_json::from_value(answer["data"].clone()).unwrap()
        };
        let problems = |edited: &FlowEdited| -> Vec<String> {
            let document: FlowDocument = serde_json::from_value(edited.document.data.clone()).unwrap();
            let view = document.view.unwrap();
            view.nodes
                .into_iter()
                .find(|node| node.id == "n3wreq01")
                .unwrap()
                .problems
        };
        let added = edit(vec![FlowEditOp::AddNode {
            id: Some("n3wreq01".to_owned()),
            type_id: "task/http-request@2".to_owned(),
            pos: Position { x: 0.0, y: 400.0 },
            config: Some(serde_json::json!({})),
        }]);
        assert_eq!(problems(&added).len(), 1, "{:?}", problems(&added));
        assert!(problems(&added)[0].contains("\"element\""));
        let picked = edit(vec![FlowEditOp::SetField {
            node: "n3wreq01".to_owned(),
            path: vec!["element".to_owned()],
            value: serde_json::json!({
                "name": "Profile",
                "method": "GET",
                "path": "postman/collections/admin/Profile.request.yaml",
            }),
        }]);
        assert!(problems(&picked).is_empty(), "{:?}", problems(&picked));
    }

    #[test]
    fn given_a_flow_run_when_its_request_fails_then_events_arrive_in_order_and_flow_done_is_last() {
        let (_dir, root) = http_fixture();
        let (host, pushes) = host(&root);
        let mut request = FlowRunRequest::new(FLOW);
        request.scenario = Some("admin".to_owned());
        let answer = engine(&host, EngineCall::FlowRun { args: request });
        let acknowledged: RunAcknowledgement = serde_json::from_value(answer["data"].clone()).unwrap();
        let pushes = until_done(&pushes);
        let events: Vec<FlowEnvelope> = pushes
            .iter()
            .filter_map(|push| match push {
                EnginePush::FlowEvent { events } => Some(events.clone()),
                _ => None,
            })
            .flatten()
            .collect();
        assert!(events.iter().all(|event| event.run_id == acknowledged.run_id));
        let seqs: Vec<u64> = events.iter().map(|event| event.seq).collect();
        assert!(seqs.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(matches!(events.first().unwrap().event, FlowEvent::RunStart { .. }));
        let FlowEvent::RunEnd { stop, .. } = &events.last().unwrap().event else {
            panic!("the last event is not run-end");
        };
        assert!(matches!(stop, StopReason::NodeFailed { .. }), "{stop:?}");
        assert!(matches!(pushes.last(), Some(EnginePush::FlowDone { error: None, .. })));
    }

    #[test]
    fn given_a_flow_that_does_not_compile_when_run_then_the_call_fails_and_nothing_is_pushed() {
        let (_dir, root) = http_fixture();
        let file = Path::new(&root).join(FLOW);
        let text = std::fs::read_to_string(&file).unwrap();
        std::fs::write(
            &file,
            text.replacen("\"target\": \"pr0f1le1\"", "\"target\": \"n0wh3re1\"", 1),
        )
        .unwrap();
        let (host, pushes) = host(&root);
        let answer = engine(
            &host,
            EngineCall::FlowRun {
                args: FlowRunRequest::new(FLOW),
            },
        );
        assert_eq!(answer["ok"], false);
        assert!(answer["error"]["details"].to_string().contains("n0wh3re1"), "{answer}");
        assert!(pushes.recv_timeout(FLOW_FLUSH * 4).is_err());
    }
}
