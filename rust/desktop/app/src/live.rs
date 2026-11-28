//! The real engine (ADR-016, ADR-030): one `core_api_rs` host for the workspace `PREMAN_WORKSPACE`
//! names. It answers `engine` and the intents that write files, and pushes a new catalog, external
//! changes, the git overlay and a degraded watcher to the page as Electron's engine does.
//!
//! Runs and protos are not ported yet (MAP wave 5): a send, the method picker and message
//! skeletons answer with an error that says so, and the stub keeps serving the sample workspaces.

use core_api_rs::host::{EngineHost, HostPush, MutateOp, MutateResult};
use core_api_rs::mutate::FieldEdit;
use core_api_rs::{PremanError, Step, Value};
use protocol::{EngineCall, EngineError, EnginePush, EngineRequest, EngineResponse, Intent, PathStep};
use serde::Serialize;

/// The workspace directory to open; without it the window shows a sample or nothing.
pub const WORKSPACE_ENV: &str = "PREMAN_WORKSPACE";
/// An intent has no request id; its answer carries this one.
const INTENT_ID: u64 = 0;
const NOT_PORTED: &str = "the desktop engine does not do this yet";
const NOT_PORTED_DETAIL: &str = "runs and protos wait for the run side of core/api (MAP wave 5)";

/// What the host says to the page: a catalog goes out as `catalog` with its JSON text, the rest
/// as `engine-push`.
pub enum Outgoing {
    Catalog(String),
    Push(EnginePush),
}

/// The host, when a workspace was named.
pub struct Live(Option<EngineHost>);

fn engine_error(error: PremanError) -> EngineError {
    EngineError {
        message: error.message,
        details: error.details,
        exit_code: error.exit_code.code(),
    }
}

fn not_ported(kind: &str) -> EngineError {
    EngineError {
        message: format!("{NOT_PORTED}: {kind}"),
        details: vec![NOT_PORTED_DETAIL.to_owned()],
        exit_code: 1,
    }
}

fn respond<T: Serialize>(id: u64, result: Result<T, EngineError>) -> EngineResponse {
    match result {
        Ok(data) => EngineResponse::ok(id, &data),
        Err(error) => EngineResponse::err(id, error),
    }
}

/// The page's shape of a value, read as core's: both are the same JSON.
fn convert<T: Serialize, U: serde::de::DeserializeOwned>(value: &T) -> Result<U, EngineError> {
    serde_json::to_value(value)
        .and_then(serde_json::from_value)
        .map_err(|error| engine_error(PremanError::new(error.to_string())))
}

fn field_edits(edits: &[protocol::FieldEdit]) -> Vec<FieldEdit> {
    edits
        .iter()
        .map(|edit| FieldEdit {
            path: edit
                .path
                .iter()
                .map(|step| match step {
                    PathStep::Index(index) => Step::Index(*index),
                    PathStep::Key(key) => Step::Key(key.clone()),
                })
                .collect(),
            value: edit.value.as_ref().map(Value::from_json),
        })
        .collect()
}

/// A host push as the page reads it.
pub fn outgoing(push: HostPush) -> Option<Outgoing> {
    match push {
        HostPush::Catalog(catalog) => serde_json::to_string(&catalog).ok().map(Outgoing::Catalog),
        HostPush::ExternalChange(node_ids) => Some(Outgoing::Push(EnginePush::ExternalChange { node_ids })),
        HostPush::GitStatus(status) => convert(&status)
            .ok()
            .map(|status| Outgoing::Push(EnginePush::GitStatus { status })),
        HostPush::Degraded(message) => Some(Outgoing::Push(EnginePush::Degraded { message })),
    }
}

impl Live {
    /// The host for `PREMAN_WORKSPACE`, posting through `post`; nothing is read until the page asks.
    pub fn from_env(post: impl Fn(Outgoing) + Send + Sync + 'static) -> Self {
        let root = std::env::var_os(WORKSPACE_ENV)
            .filter(|dir| !dir.is_empty())
            .and_then(|dir| std::path::absolute(dir).ok());
        Self(root.map(|root| {
            EngineHost::new(&root.to_string_lossy(), move |push| {
                if let Some(out) = outgoing(push) {
                    post(out);
                }
            })
        }))
    }

    #[cfg(test)]
    pub fn open(host: EngineHost) -> Self {
        Self(Some(host))
    }

    pub fn is_open(&self) -> bool {
        self.0.is_some()
    }

    /// The catalog's JSON bytes; `Err` carries the reason the workspace did not open.
    pub fn catalog_bytes(&self) -> Option<Result<Vec<u8>, EngineError>> {
        let host = self.0.as_ref()?;
        Some(
            host.catalog()
                .map_err(engine_error)
                .and_then(|catalog| serde_json::to_vec(&catalog).map_err(|error| not_ported(&error.to_string()))),
        )
    }

    pub fn git_status(&self) -> Option<protocol::GitStatus> {
        let host = self.0.as_ref()?;
        host.git_status().ok().and_then(|status| convert(&status).ok())
    }

    /// `None` for a call the stub still answers: the body store, which only runs fill.
    pub fn answer(&self, request: &EngineRequest) -> Option<EngineResponse> {
        let host = self.0.as_ref()?;
        let id = request.id;
        Some(match &request.call {
            EngineCall::Catalog => respond(id, host.catalog().map_err(engine_error)),
            EngineCall::GitStatus => respond(id, host.git_status().map_err(engine_error)),
            EngineCall::ReadNode { node_id } => respond(id, host.read_node(node_id).map_err(engine_error)),
            EngineCall::WriteNode { node_id, edits } => {
                respond(id, host.write_node(node_id, &field_edits(edits)).map_err(engine_error))
            }
            EngineCall::WriteText { node_id, text } => {
                respond(id, host.write_text(node_id, text).map_err(engine_error))
            }
            EngineCall::Mutate { op } => respond(id, mutate(host, std::slice::from_ref(op))),
            EngineCall::BodyHead { .. }
            | EngineCall::BodyWindow { .. }
            | EngineCall::BodySearch { .. }
            | EngineCall::BodyFormat { .. }
            | EngineCall::BodyRelease { .. } => return None,
            other => EngineResponse::err(id, not_ported(&kind(other))),
        })
    }

    /// The answer to an intent that writes: the re-read document of a save, the result of the last
    /// change of an apply. `None` for one the page does not wait on.
    pub fn intent(&self, intent: &Intent) -> Option<EngineResponse> {
        let host = self.0.as_ref()?;
        match intent {
            Intent::Save { node_id, edits, text } => Some(respond(
                INTENT_ID,
                match text {
                    Some(text) => host.write_text(node_id, text),
                    None => host.write_node(node_id, &field_edits(edits)),
                }
                .map_err(engine_error),
            )),
            Intent::Apply { ops } => Some(respond(INTENT_ID, mutate(host, ops))),
            Intent::Send { .. } => Some(EngineResponse::err(INTENT_ID, not_ported("run"))),
            _ => None,
        }
    }

    /// The process exiting stops the watcher today; switching workspaces will call this.
    #[cfg(test)]
    pub fn dispose(&self) {
        if let Some(host) = &self.0 {
            host.dispose();
        }
    }
}

/// Each change in order, stopping at the first that fails; the last one's result.
fn mutate(host: &EngineHost, ops: &[protocol::MutateOp]) -> Result<Option<MutateResult>, EngineError> {
    let mut last = None;
    for op in ops {
        let op: MutateOp = convert(op)?;
        last = Some(host.mutate(&op).map_err(engine_error)?);
    }
    Ok(last)
}

fn kind(call: &EngineCall) -> String {
    serde_json::to_value(call)
        .ok()
        .and_then(|value| value.get("kind").and_then(|kind| kind.as_str().map(str::to_owned)))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::{Arc, Mutex};

    use protocol::{DocumentKind, MutateResult as PageMutateResult, NodeDocument};

    use super::*;

    const ECHO: &str = "postman/collections/payment/Echo.request.yaml";

    fn fixture() -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../test/fixtures/ws");
        copy(&source, dir.path());
        let root = dir.path().canonicalize().unwrap().to_string_lossy().into_owned();
        (dir, root)
    }

    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy(&entry.path(), &target);
            } else {
                std::fs::copy(entry.path(), target).unwrap();
            }
        }
    }

    fn live(root: &str) -> (Live, Arc<Mutex<Vec<String>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        let host = EngineHost::new(root, move |push| {
            if let Some(out) = outgoing(push) {
                log.lock().unwrap().push(match out {
                    Outgoing::Catalog(_) => "catalog".to_owned(),
                    Outgoing::Push(push) => serde_json::to_value(&push).unwrap()["push"]
                        .as_str()
                        .unwrap()
                        .to_owned(),
                });
            }
        });
        (Live::open(host), seen)
    }

    fn request(call: EngineCall) -> EngineRequest {
        EngineRequest { id: 7, call }
    }

    #[test]
    fn given_no_workspace_when_asked_then_the_stub_answers() {
        let live = Live(None);
        assert!(!live.is_open());
        assert!(live.catalog_bytes().is_none());
        assert!(live.answer(&request(EngineCall::Catalog)).is_none());
    }

    #[test]
    fn given_a_workspace_when_its_catalog_is_read_then_the_page_parses_it() {
        let (_dir, root) = fixture();
        let (live, _) = live(&root);
        let bytes = live.catalog_bytes().unwrap().unwrap();
        let catalog: protocol::Catalog = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(catalog.root, root);
        assert!(catalog.nodes.iter().any(|node| node.id == ECHO));
        live.dispose();
    }

    #[test]
    fn given_a_save_intent_when_answered_then_the_file_is_written_and_reread() {
        let (_dir, root) = fixture();
        let (live, _) = live(&root);
        let save = Intent::Save {
            node_id: ECHO.to_owned(),
            edits: vec![protocol::FieldEdit {
                path: vec![PathStep::Key("url".to_owned())],
                value: Some(serde_json::json!("localhost:6000")),
            }],
            text: None,
        };
        let document: NodeDocument = live.intent(&save).unwrap().into_result().unwrap();
        assert_eq!(document.kind, DocumentKind::Request);
        assert_eq!(document.data["url"], "localhost:6000");
        let on_disk = std::fs::read_to_string(Path::new(&root).join(ECHO)).unwrap();
        assert!(on_disk.contains("url: localhost:6000"));
        live.dispose();
    }

    #[test]
    fn given_an_apply_intent_when_answered_then_the_tree_changes_and_a_catalog_is_pushed() {
        let (_dir, root) = fixture();
        let (live, seen) = live(&root);
        let apply = Intent::Apply {
            ops: vec![protocol::MutateOp::CreateRequest {
                parent_id: "postman/collections/payment".to_owned(),
                name: "Orders".to_owned(),
                kind: protocol::RequestKind::HttpRequest,
                order: None,
            }],
        };
        let result: Option<PageMutateResult> = live.intent(&apply).unwrap().into_result().unwrap();
        let node_id = result.unwrap().node_id.unwrap();
        assert_eq!(node_id, "postman/collections/payment/Orders.request.yaml");
        assert!(Path::new(&root).join(&node_id).is_file());
        assert!(seen.lock().unwrap().contains(&"catalog".to_owned()));
        live.dispose();
    }

    #[test]
    fn given_a_bad_edit_when_saved_then_the_engine_error_reaches_the_page() {
        let (_dir, root) = fixture();
        let (live, _) = live(&root);
        let save = Intent::Save {
            node_id: "../outside.request.yaml".to_owned(),
            edits: Vec::new(),
            text: None,
        };
        let error = live.intent(&save).unwrap().into_result::<NodeDocument>().unwrap_err();
        assert_eq!(error.message, "\"../outside.request.yaml\" is outside the workspace");
        assert_eq!(error.exit_code, 1);
        live.dispose();
    }

    #[test]
    fn given_a_send_when_live_then_it_says_runs_are_not_ported() {
        let (_dir, root) = fixture();
        let (live, _) = live(&root);
        let send: Intent =
            serde_json::from_value(serde_json::json!({"intent": "send", "nodeId": ECHO, "environment": null})).unwrap();
        let error = live.intent(&send).unwrap().into_result::<()>().unwrap_err();
        assert_eq!(error.message, format!("{NOT_PORTED}: run"));
        let body = live.answer(&request(EngineCall::BodyRelease { handle: "h".to_owned() }));
        assert!(body.is_none());
        live.dispose();
    }

    #[test]
    fn given_an_external_edit_when_the_watcher_fires_then_the_page_hears_of_it() {
        let (_dir, root) = fixture();
        let (live, seen) = live(&root);
        live.catalog_bytes().unwrap().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let file = Path::new(&root).join(ECHO);
        let text = std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, text.replace("name: Echo", "name: Echoed")).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < deadline && !seen.lock().unwrap().contains(&"external-change".to_owned()) {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let seen = seen.lock().unwrap().clone();
        assert!(seen.contains(&"catalog".to_owned()), "{seen:?}");
        assert!(seen.contains(&"external-change".to_owned()), "{seen:?}");
        live.dispose();
    }
}
