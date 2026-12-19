//! The real engine (ADR-016, ADR-030): one `preman_api` host for the workspace `PREMAN_WORKSPACE`
//! names. It answers `engine` and the intents that write files, and pushes a new catalog, external
//! changes, the git overlay and a degraded watcher to the page as Electron's engine does.
//!
//! A send goes through the run seam to `preman-runner` (`run_live.rs`), which shares this host's
//! catalog and keeps each run's outcome in `Reports` for export. The proto calls, the specs calls
//! and the command plan go to `protos.rs`; the stub keeps serving the sample workspaces.

use std::sync::Arc;

use preman_api::connections;
use preman_api::host::{EngineHost, HostOptions, HostPush, MutateOp, MutateResult, VariableScope, VariableWrite};
use preman_api::mutate::FieldEdit;
use preman_api::specs;
use preman_api::{PremanError, Step, Value};
use preman_scripts::faker::FakerSource;
use protocol::{CatalogNode, EngineCall, EngineError, EnginePush, EngineRequest, EngineResponse, Intent, PathStep};
use serde::Serialize;

use crate::protos::{Protos, SkeletonAsk, plan_command, plan_options};
use crate::reports::{CoreWriter, Reports};

/// An intent has no request id; its answer carries this one.
const INTENT_ID: u64 = 0;
const NOT_PORTED: &str = "the desktop engine does not do this yet";
const NOT_PORTED_DETAIL: &str = "a run and its cancel go through the run seam, not this call";

/// What the host says to the page: a catalog goes out as `catalog` with its JSON text, the rest
/// as `engine-push`.
pub enum Outgoing {
    Catalog(String),
    Push(EnginePush),
}

/// The host, when a workspace was named; shared with the runner, which selects from its catalog
/// and keeps its outcomes in `reports`.
pub struct Live {
    host: Option<Arc<EngineHost>>,
    protos: Protos,
    reports: Arc<Reports>,
}

pub fn engine_error(error: PremanError) -> EngineError {
    EngineError {
        message: error.message,
        details: error.details,
        exit_code: error.exit_code.code(),
    }
}

pub fn not_ported(kind: &str) -> EngineError {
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

/// `text` checked the way the runner reads `check`; it needs no workspace.
pub fn check_text(check: protocol::TextKind, text: &str) -> Vec<protocol::TextProblem> {
    let kind = match check {
        protocol::TextKind::GrpcMessage => preman_api::TextKind::GrpcMessage,
        protocol::TextKind::GraphqlVariables => preman_api::TextKind::GraphqlVariables,
        protocol::TextKind::HttpJsonBody => preman_api::TextKind::HttpJsonBody,
        protocol::TextKind::Script => preman_api::TextKind::Script,
    };
    preman_api::check_text(kind, text)
        .into_iter()
        .map(|finding| protocol::TextProblem {
            severity: match finding.severity {
                preman_api::lint::LintSeverity::Error => protocol::ProblemSeverity::Error,
                preman_api::lint::LintSeverity::Warning => protocol::ProblemSeverity::Warning,
            },
            message: finding.message,
            remedy: finding.remedy,
            from: finding.from,
            to: finding.to,
        })
        .collect()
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
    /// The host for `root`, posting through `post`; nothing is read until the page asks. Each
    /// engine process (`engine_host.rs`) holds one.
    pub fn for_root(root: &str, post: impl Fn(Outgoing) + Send + Sync + 'static) -> Self {
        Self::with_host(Some(Arc::new(EngineHost::with_options(
            root,
            HostOptions::default(),
            move |push| {
                if let Some(out) = outgoing(push) {
                    post(out);
                }
            },
        ))))
    }

    fn with_host(host: Option<Arc<EngineHost>>) -> Self {
        Self {
            host,
            protos: Protos::default(),
            reports: Arc::new(Reports::new(Box::new(CoreWriter))),
        }
    }

    #[cfg(test)]
    pub fn open(host: EngineHost) -> Self {
        Self::with_host(Some(Arc::new(host)))
    }

    #[cfg(test)]
    pub fn is_open(&self) -> bool {
        self.host.is_some()
    }

    pub fn host(&self) -> Option<Arc<EngineHost>> {
        self.host.clone()
    }

    /// Where the runner keeps what each run produced, and `run-report` reads it back.
    pub fn reports(&self) -> Arc<Reports> {
        Arc::clone(&self.reports)
    }

    /// The catalog's JSON bytes; `Err` carries the reason the workspace did not open.
    pub fn catalog_bytes(&self) -> Option<Result<Vec<u8>, EngineError>> {
        let host = self.host.as_ref()?;
        Some(
            host.catalog()
                .map_err(engine_error)
                .and_then(|catalog| serde_json::to_vec(&catalog).map_err(|error| not_ported(&error.to_string()))),
        )
    }

    /// The catalog node `node_id` names, for the run seam to report a run that never started.
    pub fn node(&self, node_id: &str) -> Option<CatalogNode> {
        let catalog = self.host.as_ref()?.shared_catalog().ok()?;
        let node = catalog.nodes.iter().find(|node| node.id == node_id)?;
        convert(node).ok()
    }

    pub fn git_status(&self) -> Option<protocol::GitStatus> {
        let host = self.host.as_ref()?;
        host.git_status().ok().and_then(|status| convert(&status).ok())
    }

    /// `None` for a call the stub still answers: the body store, which only runs fill.
    pub fn answer(&self, request: &EngineRequest) -> Option<EngineResponse> {
        let host = self.host.as_ref()?;
        let id = request.id;
        Some(match &request.call {
            EngineCall::Catalog => respond(id, host.catalog().map_err(engine_error)),
            EngineCall::GitStatus => respond(id, host.git_status().map_err(engine_error)),
            EngineCall::ReadNode { node_id } => respond(
                id,
                host.read_node(node_id)
                    .map(|document| crate::flows::with_flow_data(host.root(), document))
                    .map_err(engine_error),
            ),
            EngineCall::FlowKinds => respond(id, Ok::<_, EngineError>(crate::flows::kinds())),
            EngineCall::SqlConnections { environment, at } => respond(
                id,
                preman_api::sql::list_connections(host.root(), environment.as_deref(), at.as_deref())
                    .map_err(engine_error),
            ),
            EngineCall::SqlTarget {
                connection,
                environment,
                at,
            } => respond(
                id,
                preman_api::sql::target(host.root(), connection, environment.as_deref(), at.as_deref())
                    .map_err(engine_error),
            ),
            EngineCall::SqlBrands { environment } => respond(
                id,
                host.shared_catalog()
                    .and_then(|catalog| preman_api::sql::brands(host.root(), &catalog.nodes, environment.as_deref()))
                    .map_err(engine_error),
            ),
            EngineCall::SqlFormat {
                text,
                connection,
                environment,
                at,
            } => respond(
                id,
                preman_api::sql::format_query(host.root(), text, connection, environment.as_deref(), at.as_deref())
                    .map_err(engine_error),
            ),
            // The transaction is held by this engine process, which ran the statement.
            EngineCall::SqlFinish { hold_id, commit } => respond(
                id,
                preman_api::sql::finish_transaction(*hold_id, *commit).map_err(engine_error),
            ),
            EngineCall::SqlConnectionPlaces { environment } => respond(
                id,
                connections::places(host.root(), environment.as_deref()).map_err(engine_error),
            ),
            EngineCall::SqlConnectionRead { name, environment } => respond(
                id,
                connections::read(host.root(), name, environment.as_deref()).map_err(engine_error),
            ),
            EngineCall::SqlConnectionSave {
                previous,
                name,
                url,
                label,
            } => respond(
                id,
                host.locked_write(|root| connections::save(root, previous.as_deref(), name, url, label.as_deref()))
                    .map_err(engine_error),
            ),
            EngineCall::SqlConnectionDuplicate { name } => respond(
                id,
                host.locked_write(|root| connections::duplicate(root, name))
                    .map_err(engine_error),
            ),
            EngineCall::SqlConnectionDelete { name } => respond(
                id,
                host.locked_write(|root| connections::delete(root, name))
                    .map_err(engine_error),
            ),
            // Connects, so it holds no lock: a slow server must not stall a save.
            EngineCall::SqlConnectionTest { url, environment } => respond(
                id,
                connections::test(host.root(), url, environment.as_deref()).map_err(engine_error),
            ),
            EngineCall::SqlConnectionUsedBy { name, environment } => respond(
                id,
                connections::used_by(host.root(), name, environment.as_deref()).map_err(engine_error),
            ),
            EngineCall::SqlConnectionMovePassword { name, url, environment } => respond(
                id,
                host.locked_write(|root| connections::move_password(root, name, url, Some(environment)))
                    .map_err(engine_error),
            ),
            EngineCall::SqlConnectionSources { url, environment } => respond(
                id,
                connections::sources(host.root(), url, environment.as_deref()).map_err(engine_error),
            ),
            EngineCall::FlowSchemaFromExample { json } => respond(id, crate::flows::schema_from_example(json)),
            EngineCall::FlowScriptsWrite { flow, value } => {
                respond(id, crate::flows::set_scripts_write(host.root(), flow, *value))
            }
            EngineCall::FlowDefaults => respond(id, crate::flows::flow_defaults(host.root())),
            EngineCall::SetFlowDefaults { scripts_write } => {
                respond(id, crate::flows::set_flow_defaults(host.root(), *scripts_write))
            }
            EngineCall::WriteNode { node_id, edits } => {
                respond(id, host.write_node(node_id, &field_edits(edits)).map_err(engine_error))
            }
            EngineCall::WriteText { node_id, text } => {
                respond(id, host.write_text(node_id, text).map_err(engine_error))
            }
            EngineCall::Mutate { op } => respond(id, self.mutate(host, std::slice::from_ref(op))),
            EngineCall::Variables { environment, at } => respond(
                id,
                host.variables(environment.as_deref(), at.as_deref())
                    .map_err(engine_error),
            ),
            EngineCall::DynamicVariables => respond(
                id,
                Ok::<_, EngineError>(preman_api::variables::dynamic_variable_names()),
            ),
            EngineCall::CheckText { check, text } => respond(id, Ok::<_, EngineError>(check_text(*check, text))),
            EngineCall::WriteVariable { write } => respond(
                id,
                convert::<_, VariableWrite>(write).and_then(|write| host.write_variable(&write).map_err(engine_error)),
            ),
            EngineCall::MoveVariable { write, from } => respond(
                id,
                convert::<_, VariableWrite>(write).and_then(|write| {
                    convert::<_, VariableScope>(from)
                        .and_then(|from| host.move_variable(&write, from).map_err(engine_error))
                }),
            ),
            EngineCall::Preview { text, environment, at } => respond(
                id,
                host.preview(
                    text,
                    environment.as_deref(),
                    at.as_deref(),
                    &mut FakerSource::from_env(),
                )
                .map_err(engine_error),
            ),
            EngineCall::PreviewMany { texts, environment, at } => respond(
                id,
                host.preview_many(
                    texts,
                    environment.as_deref(),
                    at.as_deref(),
                    &mut FakerSource::from_env(),
                )
                .map_err(engine_error),
            ),
            EngineCall::Grep { query, limit } => respond(
                id,
                host.grep(query, limit.and_then(|limit| usize::try_from(limit).ok()))
                    .map_err(engine_error),
            ),
            EngineCall::ListMethods { node_id, draft } => respond(
                id,
                self.protos
                    .list_methods(host, node_id.as_deref(), draft.as_ref())
                    .map_err(engine_error),
            ),
            EngineCall::DescribeSchema { node_id, draft, proto } => respond(
                id,
                self.protos
                    .describe_schema(host, node_id, draft.as_ref(), proto.as_deref())
                    .map_err(engine_error),
            ),
            EngineCall::MessageSkeleton {
                method_path,
                environment,
                at,
                node_id,
                draft,
            } => respond(
                id,
                self.protos
                    .message_skeleton(
                        host,
                        SkeletonAsk {
                            method_path: method_path.as_deref(),
                            environment: environment.as_deref(),
                            at: at.as_deref(),
                            node_id: node_id.as_deref(),
                            draft: draft.as_ref(),
                        },
                    )
                    .map_err(engine_error),
            ),
            EngineCall::MessageShape { node_id, draft, .. } => respond(
                id,
                self.protos
                    .message_shape(host, node_id, draft.as_ref())
                    .map_err(engine_error),
            ),
            EngineCall::PlanCommand {
                node_id,
                environment,
                draft,
            } => respond(
                id,
                plan_command(host, node_id, environment.as_ref(), draft.as_ref()).map_err(engine_error),
            ),
            EngineCall::RunReport { run_id, format } => respond(id, self.reports.report(run_id, *format)),
            EngineCall::Specs => respond(id, specs::describe_specs(host.root()).map_err(engine_error)),
            EngineCall::ProtoHealth { fresh } => {
                respond(id, self.protos.proto_health(host, *fresh).map_err(engine_error))
            }
            EngineCall::CollectProtos { dir } => respond(id, Ok(specs::collect_proto_files(dir))),
            EngineCall::PlanSpecs {
                files,
                overrides,
                links,
            } => respond(
                id,
                plan_options(overrides.as_ref(), *links)
                    .and_then(|options| specs::plan_specs(host.root(), files, &options))
                    .map_err(engine_error),
            ),
            EngineCall::PlanConversion { overrides, links } => respond(
                id,
                plan_options(overrides.as_ref(), *links)
                    .and_then(|options| specs::plan_spec_conversion(host.root(), &options))
                    .map_err(engine_error),
            ),
            EngineCall::ApplySpecs { plan } => {
                respond(id, self.protos.apply_specs(host.root(), plan).map_err(engine_error))
            }
            EngineCall::UnlinkSpec { declared } => {
                respond(id, self.protos.unlink_spec(host.root(), declared).map_err(engine_error))
            }
            EngineCall::RemoveSpec { declared } => {
                respond(id, self.protos.remove_spec(host.root(), declared).map_err(engine_error))
            }
            EngineCall::AddIncludeDir { dir } => {
                respond(id, self.protos.add_include_dir(host.root(), dir).map_err(engine_error))
            }
            EngineCall::RemoveIncludeDir { declared } => respond(
                id,
                self.protos
                    .remove_include_dir(host.root(), declared)
                    .map_err(engine_error),
            ),
            EngineCall::PlanImport {
                text,
                format,
                parent_id,
            } => respond(
                id,
                convert(format).and_then(|format| {
                    host.plan_import(text, format, parent_id.as_deref())
                        .map_err(engine_error)
                }),
            ),
            EngineCall::LinkCheckout { name, target, repoint } => respond(
                id,
                self.protos
                    .link_checkout(host.root(), name, target, repoint.unwrap_or(false))
                    .map_err(engine_error),
            ),
            EngineCall::BodyHead { .. }
            | EngineCall::BodyWindow { .. }
            | EngineCall::BodySearch { .. }
            | EngineCall::BodyFormat { .. }
            | EngineCall::BodyRelease { .. }
            | EngineCall::KafkaRows { .. }
            | EngineCall::KafkaRecord { .. } => return None,
            other => EngineResponse::err(id, not_ported(&kind(other))),
        })
    }

    /// The answer to an intent that writes: the re-read document of a save, the result of the last
    /// change of an apply. `None` for one the page does not wait on.
    pub fn intent(&self, intent: &Intent) -> Option<EngineResponse> {
        let host = self.host.as_ref()?;
        match intent {
            Intent::Save { node_id, edits, text } => Some(respond(
                INTENT_ID,
                match text {
                    // Field edits made over a YAML draft land on it, not on the file it replaces.
                    Some(text) if !edits.is_empty() => host
                        .write_text(node_id, text)
                        .and_then(|_| host.write_node(node_id, &field_edits(edits))),
                    Some(text) => host.write_text(node_id, text),
                    None => host.write_node(node_id, &field_edits(edits)),
                }
                .map_err(engine_error),
            )),
            Intent::Apply { ops } => Some(respond(INTENT_ID, self.mutate(host, ops))),
            Intent::FlowEdit { node_id, ops } => Some(respond(INTENT_ID, crate::flows::edit_flow(host, node_id, ops))),
            _ => None,
        }
    }

    /// Stops the watcher: the engine process calls this when the shell closes its input.
    pub fn dispose(&self) {
        if let Some(host) = &self.host {
            host.dispose();
        }
    }
}

/// Each change in order, stopping at the first that fails; the last one's result.
impl Live {
    /// An import may declare the spec its request names, so the proto cache goes with it, as
    /// `host.ts` drops `protos` after `import-request`.
    fn mutate(&self, host: &EngineHost, ops: &[protocol::MutateOp]) -> Result<Option<MutateResult>, EngineError> {
        let mut last: Option<MutateResult> = None;
        for op in ops {
            let imports = matches!(op, protocol::MutateOp::ImportRequest { .. });
            let op: MutateOp = convert(op)?;
            let mut result = host.mutate(&op).map_err(engine_error)?;
            // Every flow an earlier change moved is still moved: the page re-keys its tabs by them.
            if let Some(earlier) = last.take() {
                let mut moved = earlier.moved;
                moved.append(&mut result.moved);
                result.moved = moved;
            }
            last = Some(result);
            if imports {
                self.protos.forget();
            }
        }
        Ok(last)
    }
}

fn kind(call: &EngineCall) -> String {
    serde_json::to_value(call)
        .ok()
        .and_then(|value| value.get("kind").and_then(|kind| kind.as_str().map(str::to_owned)))
        .unwrap_or_default()
}

#[cfg(test)]
pub(crate) mod tests {
    use std::path::Path;
    use std::sync::Mutex;

    use protocol::{DocumentKind, MutateResult as PageMutateResult, NodeDocument};

    use super::*;

    const ECHO: &str = "postman/collections/payment/Echo.request.yaml";

    pub(crate) fn fixture() -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/ws");
        copy(&source, dir.path());
        let root = dir.path().canonicalize().unwrap().to_string_lossy().into_owned();
        (dir, root)
    }

    pub(crate) fn copy(from: &Path, to: &Path) {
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
        let live = Live::with_host(None);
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
    fn given_field_edits_over_a_yaml_draft_when_saved_then_both_reach_the_file() {
        let (_dir, root) = fixture();
        let (live, _) = live(&root);
        let file = Path::new(&root).join(ECHO);
        let text = std::fs::read_to_string(&file)
            .unwrap()
            .replace("name: Echo", "name: Echo draft");
        let save = Intent::Save {
            node_id: ECHO.to_owned(),
            edits: vec![protocol::FieldEdit {
                path: vec![PathStep::Key("url".to_owned())],
                value: Some(serde_json::json!("localhost:6000")),
            }],
            text: Some(text),
        };
        let document: NodeDocument = live.intent(&save).unwrap().into_result().unwrap();
        assert_eq!(document.data["name"], "Echo draft");
        assert_eq!(document.data["url"], "localhost:6000");
        let on_disk = std::fs::read_to_string(&file).unwrap();
        assert!(on_disk.contains("name: Echo draft") && on_disk.contains("url: localhost:6000"));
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
    fn given_a_send_when_live_then_the_run_seam_has_it_and_bodies_stay_with_the_shared_store() {
        let (_dir, root) = fixture();
        let (live, _) = live(&root);
        let send: Intent =
            serde_json::from_value(serde_json::json!({"intent": "send", "nodeId": ECHO, "environment": null})).unwrap();
        assert!(live.intent(&send).is_none());
        live.catalog_bytes().unwrap().unwrap();
        assert_eq!(live.node(ECHO).unwrap().name, "Echo");
        assert_eq!(not_ported("cancel").message, format!("{NOT_PORTED}: cancel"));
        let body = live.answer(&request(EngineCall::BodyRelease { handle: "h".to_owned() }));
        assert!(body.is_none());
        live.dispose();
    }

    /// `scripts/record-host-protos.ts`: Electron's host on the same fixture.
    const HOST_PROTOS: &str = include_str!("testdata/host-protos.json");
    const RECORDED_KINDS: &str = "supported kinds: grpc-request, http-request";
    const RUNNABLE_KINDS_NOW: &str = "supported kinds: grpc-request, http-request, kafka-request, sql-request";

    /// The golden file's placeholders put back, or put in: the copy's root, this checkout, the
    /// shared root, and every `{{$guid}}` value.
    fn redact(text: &str, root: &str) -> String {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        let shared = preman_workspace::links::shared_proto_root();
        let text = text
            .replace(root, "<root>")
            .replace(&*repo.to_string_lossy(), "<repo>")
            .replace(&shared, "<shared>");
        let mut out = String::with_capacity(text.len());
        let mut rest = text.as_str();
        while let Some((start, len)) = guid_at(rest) {
            out.push_str(&rest[..start]);
            out.push_str("<guid>");
            rest = &rest[start + len..];
        }
        out.push_str(rest);
        out
    }

    fn guid_at(text: &str) -> Option<(usize, usize)> {
        const GROUPS: [usize; 5] = [8, 4, 4, 4, 12];
        let bytes = text.as_bytes();
        (0..bytes.len()).find_map(|start| {
            let mut at = start;
            for (index, group) in GROUPS.iter().enumerate() {
                if index > 0 {
                    (bytes.get(at) == Some(&b'-')).then_some(())?;
                    at += 1;
                }
                let hex = bytes.get(at..at + group)?;
                hex.iter()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
                    .then_some(())?;
                at += group;
            }
            Some((start, at - start))
        })
    }

    #[test]
    fn given_electrons_answers_when_the_rust_host_is_asked_the_same_then_they_match() {
        let (_dir, root) = fixture();
        let (live, _) = live(&root);
        let golden: Vec<serde_json::Value> = serde_json::from_str(HOST_PROTOS).unwrap();
        for case in golden {
            let mut wire = case["request"].clone();
            wire["id"] = case["response"]["id"].clone();
            let wire = serde_json::to_string(&wire).unwrap().replace("<root>", &root);
            let request: EngineRequest = serde_json::from_str(&wire).unwrap();
            let response = live.answer(&request).unwrap();
            let mut actual: serde_json::Value =
                serde_json::from_str(&redact(&serde_json::to_string(&response).unwrap(), &root)).unwrap();
            let mut expected = case["response"].clone();
            // The shared root is this machine's: whatever else is linked there is not the fixture's.
            for value in [&mut actual, &mut expected] {
                if let Some(links) = value.pointer_mut("/data/links") {
                    *links = serde_json::json!([]);
                }
            }
            // Electron's picker had no per-file state; the next test holds what the host adds.
            if let Some(data) = actual.get_mut("data").and_then(|data| data.as_object_mut()) {
                data.remove("protos");
            }
            // ADR-003: the YAML parser's own text of why a draft does not parse.
            if expected["error"]["message"] == "the draft is not valid YAML" {
                for value in [&mut actual, &mut expected] {
                    value["error"]["details"] = serde_json::json!([]);
                }
            }
            // Record 124: kafka-request is the third kind preman runs, so the line names it.
            if let Some(detail) = expected.pointer_mut("/error/details/0")
                && detail == RECORDED_KINDS
            {
                *detail = serde_json::json!(RUNNABLE_KINDS_NOW);
            }
            assert_eq!(actual, expected, "{}", case["request"]);
        }
        live.dispose();
    }

    #[test]
    fn given_the_fixtures_declared_protos_when_methods_are_listed_then_each_file_says_what_it_gave() {
        let (_dir, root) = fixture();
        let (live, _) = live(&root);
        let choices: protocol::MethodChoices = live
            .answer(&request(EngineCall::ListMethods {
                node_id: Some("postman/collections/payment/Echo.request.yaml".to_owned()),
                draft: None,
            }))
            .unwrap()
            .into_result()
            .unwrap();
        let protos: Vec<_> = choices
            .protos
            .iter()
            .map(|source| {
                (
                    source.spec_label.as_str(),
                    source.origin,
                    source.health.methods,
                    source.health.state,
                )
            })
            .collect();
        assert_eq!(
            protos,
            [
                (
                    "src/main/proto/echo/echo.proto",
                    protocol::ProtoOrigin::Declared,
                    2,
                    protocol::SpecState::Ok
                ),
                (
                    "src/main/proto/echo/common.proto",
                    protocol::ProtoOrigin::Declared,
                    0,
                    protocol::SpecState::Ok
                ),
            ]
        );
        assert!(choices.protos.iter().all(|source| source.health.failure.is_none()));
        live.dispose();
    }

    #[test]
    fn given_a_pasted_curl_when_planned_and_imported_then_the_request_is_written_where_asked() {
        let (_dir, root) = fixture();
        let (live, _) = live(&root);
        let parent = "postman/collections/payment".to_owned();
        let plan: protocol::ImportPlan = live
            .answer(&request(EngineCall::PlanImport {
                text: "curl -X POST https://api.example.com/orders -d '{}'".to_owned(),
                format: None,
                parent_id: Some(parent.clone()),
            }))
            .unwrap()
            .into_result()
            .unwrap();
        assert_eq!(plan.label(), "POST");
        assert_eq!(plan.target(), "https://api.example.com/orders");
        let result: PageMutateResult = live
            .answer(&request(EngineCall::Mutate {
                op: protocol::MutateOp::ImportRequest {
                    parent_id: parent.clone(),
                    plan: Box::new(plan),
                    name: Some("Place order".to_owned()),
                },
            }))
            .unwrap()
            .into_result()
            .unwrap();
        let node = result.node_id.unwrap();
        assert!(node.starts_with(&parent), "{node}");
        assert!(Path::new(&root).join(&node).is_file(), "{node}");
        let refused = live.answer(&request(EngineCall::PlanImport {
            text: "wget https://x".to_owned(),
            format: None,
            parent_id: None,
        }));
        assert!(refused.unwrap().into_result::<protocol::ImportPlan>().is_err());
        live.dispose();
    }

    #[test]
    fn given_the_live_engine_when_dynamic_variables_are_asked_then_guid_is_listed() {
        let (_dir, root) = fixture();
        let (live, _) = live(&root);
        let names: Vec<String> = live
            .answer(&request(EngineCall::DynamicVariables))
            .unwrap()
            .into_result()
            .unwrap();
        assert!(names.iter().any(|name| name == "$guid"), "{names:?}");
        live.dispose();
    }

    #[test]
    fn given_a_broken_message_when_the_live_engine_checks_it_then_one_error_problem() {
        let (_dir, root) = fixture();
        let (live, _) = live(&root);
        let problems: Vec<protocol::TextProblem> = live
            .answer(&request(EngineCall::CheckText {
                check: protocol::TextKind::GrpcMessage,
                text: "{\n  \"a\": 1\n  \"b\": 2\n}".to_owned(),
            }))
            .unwrap()
            .into_result()
            .unwrap();
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert_eq!(problems[0].severity, protocol::ProblemSeverity::Error);
        assert_eq!(problems[0].from, "{\n  \"a\": 1\n  ".len());
        live.dispose();
    }

    #[test]
    fn given_the_echo_request_when_its_shape_is_asked_then_the_page_type_reads_its_mode_values() {
        let (_dir, root) = fixture();
        let (live, _) = live(&root);
        let shape: protocol::MessageShape = live
            .answer(&request(EngineCall::MessageShape {
                node_id: ECHO.to_owned(),
                draft: None,
                environment: None,
            }))
            .unwrap()
            .into_result()
            .unwrap();
        let mode = shape.messages[&shape.root]
            .fields
            .iter()
            .find(|field| field.key == "mode")
            .unwrap();
        assert_eq!(mode.kind, protocol::FieldKind::Enum);
        assert!(mode.values.iter().any(|value| value == "BUSINESS_FAIL"), "{mode:?}");
        live.dispose();
    }

    #[test]
    fn given_variables_when_read_written_and_previewed_then_the_page_types_read_them() {
        let (_dir, root) = fixture();
        let (live, _) = live(&root);
        let view: protocol::VariableView = live
            .answer(&request(EngineCall::Variables {
                environment: Some("LOCAL".to_owned()),
                at: Some(ECHO.to_owned()),
            }))
            .unwrap()
            .into_result()
            .unwrap();
        assert!(!view.layers.is_empty(), "{view:?}");
        let written: protocol::VariableView = live
            .answer(&request(EngineCall::WriteVariable {
                write: protocol::VariableWrite {
                    scope: protocol::VariableScope::Environment,
                    environment: Some("LOCAL".to_owned()),
                    at: Some(ECHO.to_owned()),
                    key: "salutation".to_owned(),
                    value: "hi".to_owned(),
                },
            }))
            .unwrap()
            .into_result()
            .unwrap();
        assert!(
            written
                .bindings
                .iter()
                .any(|binding| binding.key == "salutation" && binding.value == "hi")
        );
        let preview: protocol::TextPreview = live
            .answer(&request(EngineCall::Preview {
                text: "{{greeting}} {{nope}}".to_owned(),
                environment: Some("LOCAL".to_owned()),
                at: Some(ECHO.to_owned()),
            }))
            .unwrap()
            .into_result()
            .unwrap();
        assert_eq!(preview.text, "hello {{nope}}");
        assert_eq!(preview.missing, ["nope"]);
        let previews: Vec<protocol::TextPreview> = live
            .answer(&request(EngineCall::PreviewMany {
                texts: vec!["{{greeting}}".to_owned(), "{{nope}}".to_owned()],
                environment: Some("LOCAL".to_owned()),
                at: Some(ECHO.to_owned()),
            }))
            .unwrap()
            .into_result()
            .unwrap();
        assert_eq!(
            previews.iter().map(|preview| preview.text.as_str()).collect::<Vec<_>>(),
            ["hello", "{{nope}}"]
        );
        assert_eq!(previews[1].missing, ["nope"]);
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
