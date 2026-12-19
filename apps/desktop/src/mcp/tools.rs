//! The tools an agent sees (record 092). Each is engine calls to the workspace's engine host, the
//! calls the window makes for the same thing. Reading is always offered; running and editing only
//! when the MCP tab allows them, and a tool not allowed is not listed at all.
//!
//! A tool that fails answers with the engine's message and details as the tool's result, marked
//! an error, so the agent reads why. Nothing here deletes: an agent edits and adds, and the user
//! removes.

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::http::request::Parts;
use preman_api::flow_file::{FlowMatch, match_flow};
use protocol::flow::FlowRunRequest;
use protocol::history::{
    FlowRunQuery, HistoryAgent, HistoryOutcome, HistoryQuery, HistorySource, LAST_RUN, MASK, is_secret,
};
use protocol::mcp::McpSettings;
use protocol::mcp::{McpActivity, McpOutcome};
use protocol::scratch::ScratchItem;
use protocol::{
    Catalog, CatalogNode, CatalogNodeKind, EngineCall, EngineError, EngineRequest, EngineResponse, MutateOp,
    RequestDraft, RunArgs, VariableScope, VariableWrite,
};
use rmcp::handler::server::common::Extension;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock};
use rmcp::schemars::JsonSchema;
use rmcp::{ErrorData, ServerHandler, tool, tool_handler, tool_router};
use serde::Deserialize;
use serde_json::{Value, json};

use super::runs::BODY_TEXT_BYTES;
use super::{Known, Shared};
use crate::engine_host::HostCall;
use crate::hosts::{self, Reply};

const RUN_TOOLS: [&str; 5] = ["run", "wait_run", "cancel_run", "send_tab", "run_flow"];
const EDIT_TOOLS: [&str; 6] = [
    "write_request",
    "import_request",
    "set_variable",
    "create_request",
    "edit_tab",
    "select_environment",
];
/// How long `run` waits for the run before answering with what it has so far.
const DEFAULT_WAIT_SECONDS: u64 = 60;
/// The longest an agent may hold a call open; a longer run is waited on again with `wait_run`.
const MAX_WAIT_SECONDS: u64 = 600;
const DEFAULT_SEARCH_LIMIT: u64 = 50;
const MS_PER_SECOND: u64 = 1000;
/// The Start node's kind, whatever its version: its outputs are the flow's inputs.
const START_KIND: &str = "ev/endpoint@";
/// The engine's request id; nothing here has two calls in flight on one request.
const REQUEST_ID: u64 = 1;
const LIST_WORKSPACES: &str = "list_workspaces";
const RUN_TOOL: &str = "run";
const RUN_FLOW_TOOL: &str = "run_flow";
const DEFAULT_HISTORY_LIMIT: u64 = 20;
/// `schema.source` of a request that asks its server for the schema.
const REFLECTION: &str = "reflection";
const MAX_HISTORY_LIMIT: u64 = 200;

/// Who called a tool and on what, for the activity record.
pub(super) struct Called {
    pub(super) client: Option<String>,
    workspace: Option<String>,
    target: Option<String>,
}

impl Called {
    pub(super) fn new(shared: &Shared, parts: &Parts, workspace: Option<String>, target: Option<String>) -> Self {
        Self {
            client: shared.client(&parts.headers),
            workspace,
            target,
        }
    }
}

#[derive(Clone)]
pub struct Server {
    pub(super) shared: Arc<Shared>,
    tool_router: ToolRouter<Self>,
}

/// Why a tool could not do what was asked, in the engine's words.
pub(super) struct Refusal {
    pub(super) message: String,
    pub(super) details: Vec<String>,
}

impl Refusal {
    pub(super) fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            details: Vec::new(),
        }
    }

    pub(super) fn with_details(mut self, details: Vec<String>) -> Self {
        self.details = details;
        self
    }
}

impl From<EngineError> for Refusal {
    fn from(error: EngineError) -> Self {
        Self {
            message: error.message,
            details: error.details,
        }
    }
}

impl From<preman_api::PremanError> for Refusal {
    fn from(error: preman_api::PremanError) -> Self {
        Self {
            message: error.message,
            details: error.details,
        }
    }
}

pub(super) type Answer = Result<Value, Refusal>;

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct ListRequests {
    /// The workspace's name or root. Defaults to the one open in the window.
    #[serde(default)]
    workspace: Option<String>,
    /// Only what is under this collection or folder: its id, its path of names, or its name.
    #[serde(default)]
    under: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct OneRequest {
    /// The workspace's name or root. Defaults to the one open in the window.
    #[serde(default)]
    workspace: Option<String>,
    /// The request's id from `list_requests`, its path of names (`Collection/Folder/Request`), or
    /// its name when only one request has it.
    request: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct Search {
    /// The workspace's name or root. Defaults to the one open in the window.
    #[serde(default)]
    workspace: Option<String>,
    /// Text to find in request names, URLs, headers, bodies, scripts and variables.
    query: String,
    /// At most this many matches; 50 when absent.
    #[serde(default)]
    limit: Option<u64>,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct Variables {
    /// The workspace's name or root. Defaults to the one open in the window.
    #[serde(default)]
    workspace: Option<String>,
    /// The environment's name. Defaults to the one chosen in the window.
    #[serde(default)]
    environment: Option<String>,
    /// A request, to include its collection's variables.
    #[serde(default)]
    request: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct AsCommand {
    /// The workspace's name or root. Defaults to the one open in the window.
    #[serde(default)]
    workspace: Option<String>,
    /// The request's id, path of names, or unique name.
    request: String,
    /// The environment's name. Defaults to the one chosen in the window.
    #[serde(default)]
    environment: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct ReadBody {
    /// The workspace the run was in. Defaults to the one open in the window.
    #[serde(default)]
    workspace: Option<String>,
    /// `body.handle` from a run's answer.
    handle: String,
    /// The byte to start at; 0 when absent.
    #[serde(default)]
    offset: Option<u64>,
    /// At most this many bytes, and never more than 32 KiB.
    #[serde(default)]
    length: Option<u64>,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct Run {
    /// The workspace's name or root. Defaults to the one open in the window.
    #[serde(default)]
    workspace: Option<String>,
    /// A request, or a folder or collection to run every request in it, in order: its id, path
    /// of names, or unique name.
    request: String,
    /// The environment's name. Defaults to the one chosen in the window.
    #[serde(default)]
    environment: Option<String>,
    /// How many times to run it; once when absent.
    #[serde(default)]
    iterations: Option<u64>,
    /// How long to wait for the run before answering with what it has so far; 60 when absent,
    /// at most 600. A run still going is waited on again with `wait_run`.
    #[serde(default)]
    wait_seconds: Option<u64>,
    /// One line on why you are sending it; the user sees it beside the run in preman's history.
    #[serde(default)]
    purpose: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct ListHistory {
    /// The workspace's name or root. Defaults to the one open in the window.
    #[serde(default)]
    workspace: Option<String>,
    /// Only this request's entries: its id, path of names, or unique name.
    #[serde(default)]
    request: Option<String>,
    /// Matched, ignoring case, against the name, URL, status and agent.
    #[serde(default)]
    text: Option<String>,
    /// `all` (the default), `you` (the user's sends) or `agents`.
    #[serde(default)]
    source: Option<Source>,
    /// `any` (the default), `ok` or `failed`.
    #[serde(default)]
    outcome: Option<Outcome>,
    /// At most this many, newest first; 20 when absent, at most 200.
    #[serde(default)]
    limit: Option<u64>,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "lowercase")]
pub enum Source {
    All,
    You,
    Agents,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Any,
    Ok,
    Failed,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct ReadHistory {
    /// `id` from `list_history`.
    id: i64,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct RunId {
    /// The workspace the run is in. Defaults to the one open in the window.
    #[serde(default)]
    workspace: Option<String>,
    /// `runId` from `run`'s answer.
    run_id: String,
    /// For `wait_run`: how long to wait; 60 when absent, at most 600.
    #[serde(default)]
    wait_seconds: Option<u64>,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct ListFlows {
    /// The workspace's name or root. Defaults to the one open in the window.
    #[serde(default)]
    workspace: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct RunFlow {
    /// The workspace's name or root. Defaults to the one open in the window.
    #[serde(default)]
    workspace: Option<String>,
    /// The flow: its id from `list_flows` (`postman/flows/<name>.flow`), its file name without
    /// `.flow`, or its name when only one flow has it.
    flow: String,
    /// The environment's name. Defaults to the one chosen in the window.
    #[serde(default)]
    environment: Option<String>,
    /// One of the flow's scenarios, by name: a row of input values.
    #[serde(default)]
    scenario: Option<String>,
    /// Input values by key, over the scenario's.
    #[serde(default)]
    inputs: Option<serde_json::Map<String, Value>>,
    /// The run's whole budget in seconds, more than 0; 300 when absent.
    #[serde(default)]
    timeout_seconds: Option<u64>,
    /// Stop as soon as an Output node receives a value, as `preman flow run --until output`.
    #[serde(default)]
    until_output: Option<bool>,
    /// How long to wait for the run before answering with what it has so far; 60 when absent,
    /// at most 600. A run still going is waited on again with `wait_run`.
    #[serde(default)]
    wait_seconds: Option<u64>,
    /// One line on why you are running it; the user sees it beside the run in preman's history.
    #[serde(default)]
    purpose: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct ReadFlowRun {
    /// The workspace's name or root. Defaults to the one open in the window.
    #[serde(default)]
    workspace: Option<String>,
    /// `last`, the history's number for the run, or the `runId` `run_flow` answered.
    run: String,
    /// With `last`: the newest run of this flow rather than of the workspace.
    #[serde(default)]
    flow: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct WriteRequest {
    /// The workspace's name or root. Defaults to the one open in the window.
    #[serde(default)]
    workspace: Option<String>,
    /// The request's id, path of names, or unique name.
    request: String,
    /// The request file's whole new text: `read_request`'s `text`, edited. Checked before it is
    /// written; a file that would not load is refused and left as it was.
    text: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct ImportRequest {
    /// The workspace's name or root. Defaults to the one open in the window.
    #[serde(default)]
    workspace: Option<String>,
    /// A `curl` or `grpcurl` command line.
    command: String,
    /// The collection or folder to add the request to: its id, path of names, or unique name.
    into: String,
    /// The new request's name. Derived from the command when absent.
    #[serde(default)]
    name: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    Environment,
    Collection,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct SetVariable {
    /// The workspace's name or root. Defaults to the one open in the window.
    #[serde(default)]
    workspace: Option<String>,
    /// Write into an environment file, or into a request's collection.
    scope: Scope,
    /// For `environment`: the environment's name. Defaults to the one chosen in the window.
    #[serde(default)]
    environment: Option<String>,
    /// For `collection`: a request in the collection.
    #[serde(default)]
    request: Option<String>,
    key: String,
    value: String,
}

impl Server {
    pub fn new(shared: Arc<Shared>) -> Self {
        let settings = shared.settings();
        Self {
            tool_router: allowed(
                Self::tool_router() + Self::window_router() + Self::mock_router(),
                &settings,
            ),
            shared,
        }
    }

    /// Runs `work` off the async runtime (engine calls block), notes the tool and how long it
    /// took — never its arguments or answer (record 035) — and turns a refusal into the tool's
    /// error result.
    pub(super) async fn serve(
        &self,
        tool: &'static str,
        called: Called,
        work: impl FnOnce(&Shared) -> Answer + Send + 'static,
    ) -> Result<CallToolResult, ErrorData> {
        let shared = Arc::clone(&self.shared);
        let started = Instant::now();
        let at = crate::store::now_ms() as u64;
        let answer = tokio::task::spawn_blocking(move || {
            // The workspace it was called on, when there is one an agent may name; never the
            // arguments or the answer beyond the request it named.
            let root = (tool != LIST_WORKSPACES)
                .then(|| workspace(&shared, called.workspace.as_deref()).ok())
                .flatten();
            let live = shared
                .live
                .begin(called.client.clone(), tool, root.clone(), called.target.clone(), at);
            shared.backend.live_changed();
            let answer = work(&shared);
            let outcome = if answer.is_ok() {
                McpOutcome::Ok
            } else {
                McpOutcome::Refused
            };
            let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            shared.live.end(live, outcome, duration_ms);
            shared.backend.live_changed();
            shared
                .backend
                .note(&format!("mcp: {tool} {} in {duration_ms} ms", outcome.as_str()));
            shared.backend.activity(McpActivity {
                at,
                tool: tool.to_owned(),
                outcome,
                duration_ms,
                client: called.client,
                root,
                target: called.target,
            });
            answer
        })
        .await
        .map_err(|error| ErrorData::internal_error(error.to_string(), None))?;
        Ok(match answer {
            Ok(value) => CallToolResult::success(vec![ContentBlock::text(pretty(&value))]),
            Err(refusal) => {
                let mut text = refusal.message;
                for detail in refusal.details {
                    text.push('\n');
                    text.push_str(&detail);
                }
                CallToolResult::error(vec![ContentBlock::text(text)])
            }
        })
    }
}

fn allowed(mut router: ToolRouter<Server>, settings: &McpSettings) -> ToolRouter<Server> {
    if !settings.allow_run {
        RUN_TOOLS
            .iter()
            .chain(&super::mock::MOCK_RUN_TOOLS)
            .for_each(|name| router.remove_route(name));
    }
    if !settings.allow_edit {
        EDIT_TOOLS.iter().for_each(|name| router.remove_route(name));
    }
    router
}

fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
}

#[tool_router(router = tool_router)]
impl Server {
    #[tool(
        name = "list_workspaces",
        description = "The workspaces opened in preman, the one open in the window first. Other tools take one's name or root as `workspace`.",
        annotations(read_only_hint = true)
    )]
    async fn list_workspaces(&self, Extension(parts): Extension<Parts>) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, None, None);
        self.serve("list_workspaces", called, |shared| {
            let known = shared.backend.workspaces();
            Ok(json!(
                known
                    .iter()
                    .map(|known| json!({ "name": known.name, "root": known.root, "open": known.open }))
                    .collect::<Vec<_>>()
            ))
        })
        .await
    }

    #[tool(
        name = "list_requests",
        description = "The workspace's collections, folders and requests in order, each with its id and path of names, and the environments it has.",
        annotations(read_only_hint = true)
    )]
    async fn list_requests(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<ListRequests>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), args.under.clone());
        self.serve("list_requests", called, move |shared| {
            let root = workspace(shared, args.workspace.as_deref())?;
            let catalog = catalog(shared, &root)?;
            let under = args
                .under
                .as_deref()
                .map(|under| resolve(&catalog, under))
                .transpose()?;
            let nodes: Vec<Value> = catalog
                .nodes
                .iter()
                .filter(|node| {
                    under
                        .as_ref()
                        .is_none_or(|under| node.id != under.id && within(&catalog, node, &under.id))
                })
                .map(|node| {
                    let mut entry = json!({ "id": node.id, "path": path(&catalog, node), "kind": node.kind });
                    if let Some(protocol) = &node.protocol {
                        entry["protocol"] = json!(protocol);
                    }
                    if let Some(label) = &node.label {
                        entry["method"] = json!(label);
                    }
                    entry
                })
                .collect();
            let environments: Vec<&str> = catalog.environments.iter().map(|env| env.name.as_str()).collect();
            Ok(json!({ "workspace": root, "environments": environments, "nodes": nodes }))
        })
        .await
    }

    #[tool(
        name = "read_request",
        description = "A request's file: its path and its whole YAML text, as `write_request` takes it back.",
        annotations(read_only_hint = true)
    )]
    async fn read_request(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<OneRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), Some(args.request.clone()));
        self.serve("read_request", called, move |shared| {
            let root = workspace(shared, args.workspace.as_deref())?;
            let node = resolve(&catalog(shared, &root)?, &args.request)?;
            let document = engine(
                shared,
                &root,
                EngineCall::ReadNode {
                    node_id: node.id.clone(),
                },
            )?;
            Ok(json!({ "id": node.id, "file": document["file"], "kind": document["kind"], "text": document["text"] }))
        })
        .await
    }

    #[tool(
        name = "search",
        description = "Finds text across the workspace's requests and variables: names, URLs, headers, bodies, scripts.",
        annotations(read_only_hint = true)
    )]
    async fn search(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<Search>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), Some(args.query.clone()));
        self.serve("search", called, move |shared| {
            let root = workspace(shared, args.workspace.as_deref())?;
            engine(
                shared,
                &root,
                EngineCall::Grep {
                    query: args.query,
                    limit: Some(args.limit.unwrap_or(DEFAULT_SEARCH_LIMIT)),
                },
            )
        })
        .await
    }

    #[tool(
        name = "get_variables",
        description = "The variables a run would use, each scope's layer and which value wins. Values of keys that look like secrets are masked.",
        annotations(read_only_hint = true)
    )]
    async fn get_variables(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<Variables>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), args.request.clone());
        self.serve("get_variables", called, move |shared| {
            let root = workspace(shared, args.workspace.as_deref())?;
            let at = match args.request.as_deref() {
                Some(request) => Some(resolve(&catalog(shared, &root)?, request)?.id),
                None => None,
            };
            let environment = args.environment.or_else(|| shared.backend.environment(&root).flatten());
            let mut view = engine(shared, &root, EngineCall::Variables { environment, at })?;
            mask(&mut view);
            Ok(view)
        })
        .await
    }

    #[tool(
        name = "describe_grpc",
        description = "A gRPC request's services and methods, and its .proto schema; for a request with schema.source reflection, the methods its server answers.",
        annotations(read_only_hint = true)
    )]
    async fn describe_grpc(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<OneRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), Some(args.request.clone()));
        self.serve("describe_grpc", called, move |shared| {
            let root = workspace(shared, args.workspace.as_deref())?;
            let node = resolve(&catalog(shared, &root)?, &args.request)?;
            let document = engine(
                shared,
                &root,
                EngineCall::ReadNode {
                    node_id: node.id.clone(),
                },
            )?;
            // A reflected request's methods are its server's, asked as Send would reach it (D18).
            if document["data"]["schema"]["source"] == REFLECTION {
                let mut run = RunArgs::new(node.id.clone());
                run.draft = draft_of(shared, &root, &node.id).map(|item| RequestDraft::Text { text: item.text });
                run.environment = shared.backend.environment(&root);
                let methods = engine(
                    shared,
                    &root,
                    EngineCall::ReflectMethods {
                        args: run,
                        fresh: false,
                    },
                )?;
                return Ok(json!({ "methods": methods, "schema": { "source": REFLECTION } }));
            }
            let methods = engine(
                shared,
                &root,
                EngineCall::ListMethods {
                    node_id: Some(node.id.clone()),
                    draft: None,
                },
            )?;
            let schema = engine(
                shared,
                &root,
                EngineCall::DescribeSchema {
                    node_id: node.id,
                    draft: None,
                    proto: None,
                },
            )?;
            Ok(json!({ "methods": methods, "schema": schema }))
        })
        .await
    }

    #[tool(
        name = "describe_topic",
        description = "The topics of a Kafka request's cluster, each with its partition count, listed from the brokers the request names.",
        annotations(read_only_hint = true)
    )]
    async fn describe_topic(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<OneRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), Some(args.request.clone()));
        self.serve("describe_topic", called, move |shared| {
            let root = workspace(shared, args.workspace.as_deref())?;
            let node = resolve(&catalog(shared, &root)?, &args.request)?;
            let draft = draft_of(shared, &root, &node.id).map(|item| RequestDraft::Text { text: item.text });
            let mut run = RunArgs::new(node.id);
            run.draft = draft;
            run.environment = shared.backend.environment(&root);
            let topics = engine(shared, &root, EngineCall::KafkaTopics { args: run })?;
            Ok(json!({ "topics": topics }))
        })
        .await
    }

    #[tool(
        name = "as_command",
        description = "The request as a curl or grpcurl command line, with variables resolved.",
        annotations(read_only_hint = true)
    )]
    async fn as_command(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<AsCommand>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), Some(args.request.clone()));
        self.serve("as_command", called, move |shared| {
            let root = workspace(shared, args.workspace.as_deref())?;
            let node = resolve(&catalog(shared, &root)?, &args.request)?;
            let environment = args.environment.map(Some).or_else(|| shared.backend.environment(&root));
            engine(
                shared,
                &root,
                EngineCall::PlanCommand {
                    node_id: node.id,
                    environment,
                    draft: None,
                },
            )
        })
        .await
    }

    #[tool(
        name = "read_body",
        description = "More of a response body than a run's answer carries: up to 32 KiB from `offset`. `nextOffset` reads on; `eof` says it was the end.",
        annotations(read_only_hint = true)
    )]
    async fn read_body(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<ReadBody>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), Some(args.handle.clone()));
        self.serve("read_body", called, move |shared| {
            let root = workspace(shared, args.workspace.as_deref())?;
            let limit = BODY_TEXT_BYTES as u64;
            engine(
                shared,
                &root,
                EngineCall::BodyWindow {
                    handle: args.handle,
                    offset: args.offset.unwrap_or(0),
                    length: Some(args.length.unwrap_or(limit).min(limit)),
                },
            )
        })
        .await
    }

    #[tool(
        name = "list_history",
        description = "What preman sent in a workspace and what came back, newest first: the user's sends and agents' runs, with each one's status, duration and size, and the agents' edits and refused calls. `read_history` reads one whole.",
        annotations(read_only_hint = true)
    )]
    async fn list_history(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<ListHistory>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), args.request.clone());
        self.serve("list_history", called, move |shared| {
            let root = workspace(shared, args.workspace.as_deref())?;
            let node_id = match &args.request {
                Some(request) => Some(resolve(&catalog(shared, &root)?, request)?.id),
                None => None,
            };
            let query = HistoryQuery {
                root,
                text: args.text.unwrap_or_default(),
                source: match args.source {
                    None | Some(Source::All) => HistorySource::All,
                    Some(Source::You) => HistorySource::You,
                    Some(Source::Agents) => HistorySource::Agents,
                },
                outcome: match args.outcome {
                    None | Some(Outcome::Any) => HistoryOutcome::Any,
                    Some(Outcome::Ok) => HistoryOutcome::Ok,
                    Some(Outcome::Failed) => HistoryOutcome::Failed,
                },
                requests_only: node_id.is_some(),
                node_id,
            };
            let limit = args.limit.unwrap_or(DEFAULT_HISTORY_LIMIT).min(MAX_HISTORY_LIMIT);
            let rows = shared.backend.history(&query).map_err(Refusal::new)?;
            let rows: Vec<_> = rows
                .into_iter()
                .take(usize::try_from(limit).unwrap_or(usize::MAX))
                .collect();
            Ok(json!(rows))
        })
        .await
    }

    #[tool(
        name = "read_history",
        description = "One entry of `list_history` whole: the request exactly as it was sent (secrets masked), the response's status, headers and body (cut at 32 KiB), test results and console.",
        annotations(read_only_hint = true)
    )]
    async fn read_history(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<ReadHistory>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, None, Some(args.id.to_string()));
        self.serve("read_history", called, move |shared| {
            let entry = shared
                .backend
                .history_entry(args.id)
                .map_err(Refusal::new)?
                .ok_or_else(|| Refusal::new(format!("no history entry {} is kept", args.id)))?;
            let known = shared.backend.workspaces();
            if !known.iter().any(|known| known.root == entry.root) {
                return Err(Refusal::new(format!("no history entry {} is kept", args.id)));
            }
            let body = entry
                .body
                .as_ref()
                .and_then(|_| shared.backend.history_body(args.id, BODY_TEXT_BYTES as u64));
            let mut answer = serde_json::to_value(&entry).unwrap_or_default();
            mask_sent(&mut answer);
            if let Some(text) = body {
                answer["body"]["text"] = json!(text);
            }
            Ok(answer)
        })
        .await
    }

    #[tool(
        name = "list_flows",
        description = "The workspace's flows (`postman/flows/*.flow`), each with its id, name, inputs, scenarios and the problems that keep it from running, and its last run's outcome.",
        annotations(read_only_hint = true)
    )]
    async fn list_flows(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<ListFlows>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), None);
        self.serve("list_flows", called, move |shared| {
            let root = workspace(shared, args.workspace.as_deref())?;
            let catalog = catalog(shared, &root)?;
            let flows: Vec<Value> = catalog
                .nodes
                .iter()
                .filter(|node| node.kind == CatalogNodeKind::Flow)
                .map(|node| {
                    let mut entry = json!({ "id": node.id, "name": node.name });
                    if let Ok(document) = engine(
                        shared,
                        &root,
                        EngineCall::ReadNode {
                            node_id: node.id.clone(),
                        },
                    ) {
                        let view = &document["data"]["view"];
                        let start = view["nodes"].as_array().and_then(|nodes| {
                            nodes
                                .iter()
                                .find(|node| node["typeId"].as_str().is_some_and(|kind| kind.starts_with(START_KIND)))
                        });
                        if let Some(start) = start {
                            entry["inputs"] = json!(
                                start["outputs"]
                                    .as_array()
                                    .map(|ports| ports.iter().map(|port| port["label"].clone()).collect::<Vec<_>>())
                                    .unwrap_or_default()
                            );
                        }
                        entry["scenarios"] = json!(
                            view["scenarios"]
                                .as_array()
                                .map(|rows| rows.iter().map(|row| row["name"].clone()).collect::<Vec<_>>())
                                .unwrap_or_default()
                        );
                        let mut problems: Vec<Value> = view["problems"].as_array().cloned().unwrap_or_default();
                        if let Some(nodes) = view["nodes"].as_array() {
                            problems.extend(
                                nodes
                                    .iter()
                                    .flat_map(|node| node["problems"].as_array().cloned().unwrap_or_default()),
                            );
                        }
                        if let Some(error) = document["data"]["error"].as_str() {
                            problems.push(json!(error));
                        }
                        entry["problems"] = Value::Array(problems);
                    }
                    let last = shared.backend.flow_runs(&FlowRunQuery {
                        root: root.clone(),
                        file: Some(node.id.clone()),
                        limit: Some(1),
                    });
                    if let Some(row) = last.ok().and_then(|rows| rows.into_iter().next()) {
                        entry["lastRun"] =
                            json!({ "id": row.id, "runId": row.run_id, "exitCode": row.exit_code, "stop": row.stop });
                    }
                    entry
                })
                .collect();
            Ok(json!({ "workspace": root, "flows": flows }))
        })
        .await
    }

    #[tool(
        name = "run_flow",
        description = "Runs a flow as the window's Run does; the run shows on its canvas. Answers how it stopped and why, every firing with its status and the requests it sent, what its sources saw and missed grouped by reason, and the start of each packet. A run still going is waited on again with `wait_run` and stopped with `cancel_run`.",
        annotations(read_only_hint = false, destructive_hint = false, open_world_hint = true)
    )]
    async fn run_flow(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<RunFlow>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), Some(args.flow.clone()));
        let client = called.client.clone();
        self.serve(RUN_FLOW_TOOL, called, move |shared| {
            let root = workspace(shared, args.workspace.as_deref())?;
            let flow = resolve_flow(&catalog(shared, &root)?, &args.flow)?;
            let mut request = FlowRunRequest::new(flow.id);
            let named_environment = args.environment.clone();
            request.environment = args.environment.map(Some).or_else(|| shared.backend.environment(&root));
            request.inputs = args.inputs.unwrap_or_default();
            request.scenario = args.scenario;
            request.timeout_ms = budget(args.timeout_seconds)?;
            request.until_output = args.until_output.unwrap_or(false);
            let pending = shared.runs.begin();
            let acknowledged = engine(shared, &root, EngineCall::FlowRun { args: request })?;
            let run_id = acknowledged["runId"]
                .as_str()
                .ok_or_else(|| Refusal::new("the engine started no flow run"))?;
            shared.runs.claim(&root, run_id);
            drop(pending);
            shared.backend.attribute(
                &root,
                run_id,
                HistoryAgent {
                    client,
                    tool: RUN_FLOW_TOOL.to_owned(),
                    purpose: args
                        .purpose
                        .map(|purpose| purpose.trim().to_owned())
                        .filter(|p| !p.is_empty()),
                },
                named_environment,
            );
            waited(shared, &root, run_id, args.wait_seconds)
        })
        .await
    }

    #[tool(
        name = "read_flow_run",
        description = "A flow run preman kept, the app's, an agent's or the command line's: why it stopped, every firing and its outcome, the items its sources missed grouped by reason, and the start of each packet. `run` is `last`, the run's number, or a `runId`.",
        annotations(read_only_hint = true)
    )]
    async fn read_flow_run(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<ReadFlowRun>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), Some(args.run.clone()));
        self.serve("read_flow_run", called, move |shared| {
            let root = workspace(shared, args.workspace.as_deref())?;
            let file = match &args.flow {
                Some(flow) => Some(resolve_flow(&catalog(shared, &root)?, flow)?.id),
                None => None,
            };
            let rows = shared
                .backend
                .flow_runs(&FlowRunQuery {
                    root: root.clone(),
                    file,
                    limit: None,
                })
                .map_err(Refusal::new)?;
            let found = if args.run == LAST_RUN {
                rows.first()
            } else {
                rows.iter()
                    .find(|row| row.id.to_string() == args.run)
                    .or_else(|| rows.iter().find(|row| row.run_id == args.run))
            };
            let Some(row) = found else {
                // A run of this agent's that history did not keep, with history off.
                if let Some(run) = shared.runs.wait(&root, &args.run, Duration::ZERO) {
                    return Ok(run.summary());
                }
                return Err(Refusal::new(format!(
                    "no flow run \"{}\" is kept in this workspace",
                    args.run
                )));
            };
            let record = shared
                .backend
                .flow_run(row.id)
                .map_err(Refusal::new)?
                .ok_or_else(|| Refusal::new(format!("no flow run \"{}\" is kept in this workspace", args.run)))?;
            let titles = flow_titles(shared, &root, &record.row.file);
            let mut answer = super::flows::summary(&record.events, &record.packets, &titles);
            answer["id"] = json!(record.row.id);
            answer["started"] = json!(record.row.started);
            answer["done"] = json!(record.row.exit_code.is_some());
            answer["via"] = json!(record.row.via);
            if let Some(agent) = &record.row.agent {
                answer["agent"] = json!(agent);
            }
            Ok(answer)
        })
        .await
    }

    #[tool(
        name = "run",
        description = "Sends a request, or every request in a folder or collection, with its scripts and tests, as the window's Send does; the run shows in the window. Answers each request's status, headers, timings, body (cut at 32 KiB; read the rest with `read_body`), test results and console. A gRPC stream's messages are its `frames`, each with event `sent` or `received` and the message as JSON; its body is the array of the messages received. A client or bidi stream sends the request's message, each item of an array as one message, then ends its side.",
        annotations(read_only_hint = false, destructive_hint = false, open_world_hint = true)
    )]
    async fn run(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<Run>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), Some(args.request.clone()));
        let client = called.client.clone();
        self.serve("run", called, move |shared| {
            let root = workspace(shared, args.workspace.as_deref())?;
            let node = resolve(&catalog(shared, &root)?, &args.request)?;
            let started = Started {
                client,
                tool: RUN_TOOL,
                environment: args.environment,
                iterations: args.iterations,
                purpose: args.purpose,
                wait_seconds: args.wait_seconds,
                draft: None,
            };
            started.run(shared, &root, node.id)
        })
        .await
    }

    #[tool(
        name = "wait_run",
        description = "Waits for a run `run` answered before it finished, and answers it as `run` does.",
        annotations(read_only_hint = true)
    )]
    async fn wait_run(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<RunId>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), Some(args.run_id.clone()));
        self.serve("wait_run", called, move |shared| {
            let root = workspace(shared, args.workspace.as_deref())?;
            waited(shared, &root, &args.run_id, args.wait_seconds)
        })
        .await
    }

    #[tool(
        name = "cancel_run",
        description = "Stops a run in flight.",
        annotations(read_only_hint = false, destructive_hint = false)
    )]
    async fn cancel_run(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<RunId>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), Some(args.run_id.clone()));
        self.serve("cancel_run", called, move |shared| {
            let root = workspace(shared, args.workspace.as_deref())?;
            let call = if args.run_id.starts_with(crate::flows::FLOW_RUN_PREFIX) {
                EngineCall::FlowCancel { run_id: args.run_id }
            } else {
                EngineCall::Cancel { run_id: args.run_id }
            };
            engine(shared, &root, call)?;
            Ok(json!({ "cancelled": true }))
        })
        .await
    }

    #[tool(
        name = "write_request",
        description = "Replaces a request's text with `text`: read it with `read_request`, edit, write it back. The file is not written: the text is kept as the agent's draft of the request, which `run` sends and the window shows as unsaved changes until the user saves or discards them. A text that is not YAML is refused.",
        annotations(read_only_hint = false, destructive_hint = false, idempotent_hint = true)
    )]
    async fn write_request(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<WriteRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), Some(args.request.clone()));
        let client = called.client.clone();
        self.serve("write_request", called, move |shared| {
            let root = workspace(shared, args.workspace.as_deref())?;
            let catalog = catalog(shared, &root)?;
            let node = resolve(&catalog, &args.request)?;
            if node.kind.is_group() || node.kind == protocol::CatalogNodeKind::FlowFolder {
                return Err(Refusal::new(format!("\"{}\" is not a request", node.id)));
            }
            let item = redraft(shared, &root, &catalog, &node, args.text, client)?;
            Ok(json!({ "id": node.id, "draft": true, "text": item.text }))
        })
        .await
    }

    #[tool(
        name = "import_request",
        description = "Adds a request made from a curl or grpcurl command line to a collection or folder. Answers the new request's id and what the command had that a request cannot hold.",
        annotations(read_only_hint = false, destructive_hint = false)
    )]
    async fn import_request(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<ImportRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), Some(args.into.clone()));
        self.serve("import_request", called, move |shared| {
            may_write_collection(shared)?;
            let root = workspace(shared, args.workspace.as_deref())?;
            let into = resolve(&catalog(shared, &root)?, &args.into)?;
            if !into.kind.is_group() {
                return Err(Refusal::new(format!(
                    "\"{}\" is a request; name a collection or folder to add to",
                    into.id
                )));
            }
            let plan = engine(
                shared,
                &root,
                EngineCall::PlanImport {
                    text: args.command,
                    format: None,
                    parent_id: Some(into.id.clone()),
                },
            )?;
            let warnings = json!({ "dropped": plan["dropped"], "warnings": plan["warnings"] });
            let plan = serde_json::from_value(plan).map_err(|error| Refusal::new(error.to_string()))?;
            let created = engine(
                shared,
                &root,
                EngineCall::Mutate {
                    op: MutateOp::ImportRequest {
                        parent_id: into.id,
                        plan: Box::new(plan),
                        name: args.name,
                    },
                },
            )?;
            Ok(json!({ "id": created["nodeId"], "dropped": warnings["dropped"], "warnings": warnings["warnings"] }))
        })
        .await
    }

    #[tool(
        name = "set_variable",
        description = "Sets a variable in an environment file, or in a request's collection. Changes the file on disk, as the window's variable editor does.",
        annotations(read_only_hint = false, destructive_hint = true, idempotent_hint = true)
    )]
    async fn set_variable(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<SetVariable>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), Some(args.key.clone()));
        self.serve("set_variable", called, move |shared| {
            let root = workspace(shared, args.workspace.as_deref())?;
            let at = match args.request.as_deref() {
                Some(request) => Some(resolve(&catalog(shared, &root)?, request)?.id),
                None => None,
            };
            let scope = match args.scope {
                Scope::Environment => VariableScope::Environment,
                Scope::Collection => VariableScope::Collection,
            };
            let environment = args.environment.or_else(|| shared.backend.environment(&root).flatten());
            engine(
                shared,
                &root,
                EngineCall::WriteVariable {
                    write: VariableWrite {
                        scope,
                        environment,
                        at,
                        key: args.key,
                        value: args.value,
                    },
                },
            )?;
            Ok(json!({ "written": true }))
        })
        .await
    }
}

#[tool_handler(
    router = self.tool_router,
    name = "preman",
    instructions = "preman runs the HTTP, gRPC, Kafka and SQL requests of Postman workspaces saved as files. Start with list_workspaces and list_requests; name a request by the id list_requests gives. run sends it as the window would and shows it there. A SQL request runs read-only here: a statement that changes data is refused."
)]
impl ServerHandler for Server {}

/// A run an agent starts, by `run` or `send_tab`: it shows in the window and is the agent's in
/// the history (record 095).
pub(super) struct Started {
    pub(super) client: Option<String>,
    pub(super) tool: &'static str,
    pub(super) environment: Option<String>,
    pub(super) iterations: Option<u64>,
    pub(super) purpose: Option<String>,
    pub(super) wait_seconds: Option<u64>,
    /// What to send instead of the file; without it, the request's draft when it has one.
    pub(super) draft: Option<RequestDraft>,
}

impl Started {
    pub(super) fn run(self, shared: &Shared, root: &str, node_id: String) -> Answer {
        let draft = self
            .draft
            .or_else(|| draft_of(shared, root, &node_id).map(|item| RequestDraft::Text { text: item.text }));
        let mut run = RunArgs::new(node_id);
        run.draft = draft;
        let named_environment = self.environment.clone();
        run.environment = self.environment.map(Some).or_else(|| shared.backend.environment(root));
        run.iteration_count = self.iterations;
        // An agent reads a database but never writes one (record 131).
        run.read_only = true;
        let pending = shared.runs.begin();
        let acknowledged = engine(shared, root, EngineCall::Run { args: run })?;
        let run_id = acknowledged["runId"]
            .as_str()
            .ok_or_else(|| Refusal::new("the engine started no run"))?;
        shared.runs.claim(root, run_id);
        drop(pending);
        shared.backend.attribute(
            root,
            run_id,
            HistoryAgent {
                client: self.client,
                tool: self.tool.to_owned(),
                purpose: self
                    .purpose
                    .map(|purpose| purpose.trim().to_owned())
                    .filter(|p| !p.is_empty()),
            },
            named_environment,
        );
        waited(shared, root, run_id, self.wait_seconds)
    }
}

/// A run's budget in milliseconds; a budget of nothing is refused, as `preman flow run` refuses
/// `--timeout 0`.
fn budget(seconds: Option<u64>) -> Result<Option<u64>, Refusal> {
    match seconds {
        Some(0) => Err(Refusal::new(
            "invalid timeout_seconds 0; expected a positive number of seconds",
        )),
        other => Ok(other.map(|seconds| seconds.saturating_mul(MS_PER_SECOND))),
    }
}

/// The flow `given` names, as `preman flow` reads a name: its id, its file name with or without
/// `.flow`, or its name; two flows it could mean are an error naming both.
fn resolve_flow(catalog: &Catalog, given: &str) -> Result<CatalogNode, Refusal> {
    let flows: Vec<&CatalogNode> = catalog
        .nodes
        .iter()
        .filter(|node| node.kind == CatalogNodeKind::Flow)
        .collect();
    let pairs: Vec<(&str, &str)> = flows
        .iter()
        .map(|node| (node.id.as_str(), node.name.as_str()))
        .collect();
    match match_flow(&pairs, given) {
        FlowMatch::One(at) => Ok(flows[at].clone()),
        FlowMatch::None => Err(
            Refusal::new(format!("no flow \"{given}\" in this workspace")).with_details(
                flows
                    .iter()
                    .map(|node| format!("{} ({})", node.id, node.name))
                    .collect(),
            ),
        ),
        FlowMatch::Many(many) => Err(
            Refusal::new(format!("\"{given}\" names {} flows", many.len())).with_details(
                many.iter()
                    .map(|&at| format!("{} ({})", flows[at].id, flows[at].name))
                    .collect(),
            ),
        ),
    }
}

/// The titles the flow's nodes have now, for a run's answer; empty when it no longer reads.
fn flow_titles(shared: &Shared, root: &str, file: &str) -> super::flows::Titles {
    let Ok(document) = engine(
        shared,
        root,
        EngineCall::ReadNode {
            node_id: file.to_owned(),
        },
    ) else {
        return super::flows::Titles::new();
    };
    document["data"]["view"]["nodes"]
        .as_array()
        .map(|nodes| {
            nodes
                .iter()
                .filter_map(|node| Some((node["id"].as_str()?.to_owned(), node["title"].as_str()?.to_owned())))
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn waited(shared: &Shared, root: &str, run_id: &str, wait_seconds: Option<u64>) -> Answer {
    let wait = Duration::from_secs(wait_seconds.unwrap_or(DEFAULT_WAIT_SECONDS).min(MAX_WAIT_SECONDS));
    let run = shared.runs.wait(root, run_id, wait).ok_or_else(|| {
        Refusal::new(format!(
            "no run \"{run_id}\" started by an agent in this workspace is remembered"
        ))
    })?;
    let titles = run
        .flow_file()
        .map(|file| flow_titles(shared, root, file))
        .unwrap_or_default();
    let mut summary = run.summary_titled(&titles);
    if run.done.is_none() {
        summary["hint"] = json!("still running: call wait_run with this runId, or cancel_run");
    }
    Ok(summary)
}

/// The draft an agent left for `node_id` (record 100), new or an edit of a file.
pub(super) fn draft_of(shared: &Shared, root: &str, node_id: &str) -> Option<ScratchItem> {
    shared.backend.scratch()?.get(root, node_id)
}

/// Every draft of the workspace at `root`.
pub(super) fn drafts(shared: &Shared, root: &str) -> Vec<ScratchItem> {
    shared
        .backend
        .scratch()
        .map(|scratch| scratch.list(root))
        .unwrap_or_default()
}

/// Keeps `item` as the workspace's draft for its node and tells the window.
pub(super) fn keep_draft(shared: &Shared, root: &str, item: ScratchItem) -> Result<(), Refusal> {
    let scratch = shared
        .backend
        .scratch()
        .ok_or_else(|| Refusal::new("this app keeps no drafts"))?;
    scratch
        .put(root, item)
        .map_err(|error| Refusal::new(format!("the draft could not be kept: {error}")))?;
    shared.backend.scratch_changed(root);
    Ok(())
}

/// Keeps `text` as `node`'s draft: a new request's draft takes its new name and label, any other
/// is an edit of the file kept beside it. A text that is not YAML is refused.
pub(super) fn redraft(
    shared: &Shared,
    root: &str,
    catalog: &Catalog,
    node: &CatalogNode,
    text: String,
    client: Option<String>,
) -> Result<ScratchItem, Refusal> {
    preman_api::host::parsed(&text)?;
    let row = draft_of(shared, root, &node.id).and_then(|held| held.node).map(|held| {
        catalog
            .nodes
            .iter()
            .find(|parent| held.parent_id.as_ref() == Some(&parent.id))
            .map_or_else(
                || held.clone(),
                |parent| crate::scratch::row(parent, &node.id, &held.file, &text),
            )
    });
    let item = ScratchItem {
        node_id: node.id.clone(),
        node: row,
        client,
        at: crate::store::now_ms() as u64,
        text,
    };
    keep_draft(shared, root, item.clone())?;
    Ok(item)
}

/// Refused unless Settings → MCP lets agents write the collection's files.
pub(super) fn may_write_collection(shared: &Shared) -> Result<(), Refusal> {
    if shared.settings().write_collection {
        return Ok(());
    }
    Err(
        Refusal::new("Settings → MCP keeps agents out of the collection's files").with_details(vec![
            "create_request without mode, edit_tab and write_request keep drafts the user saves".to_owned(),
        ]),
    )
}

/// An engine call, but a request's read answers with its draft when an agent left one: an agent
/// reads back what it wrote, not the file the user has not saved over.
pub(super) fn engine(shared: &Shared, root: &str, call: EngineCall) -> Answer {
    if let EngineCall::ReadNode { node_id } = &call
        && let Some(item) = draft_of(shared, root, node_id)
    {
        let document = crate::scratch::document(root, &item).map_err(Refusal::from)?;
        return serde_json::to_value(document).map_err(|error| Refusal::new(error.to_string()));
    }
    let request = EngineRequest { id: REQUEST_ID, call };
    match shared.backend.call(root, HostCall::Engine { request }) {
        Some(Reply::Json(json)) => match serde_json::from_str::<EngineResponse>(&json) {
            Ok(EngineResponse::Ok { data, .. }) => Ok(data),
            Ok(EngineResponse::Err { error, .. }) => Err(error.into()),
            Err(error) => Err(Refusal::new(format!("the engine's answer could not be read: {error}"))),
        },
        Some(Reply::CatalogError(error)) => Err(error.into()),
        Some(Reply::Catalog(_)) | None => Err(hosts::stopped().into()),
    }
}

pub(super) fn catalog(shared: &Shared, root: &str) -> Result<Catalog, Refusal> {
    match shared.backend.call(root, HostCall::Catalog) {
        Some(Reply::Catalog(bytes)) => {
            let mut catalog: Catalog = serde_json::from_slice(&bytes)
                .map_err(|error| Refusal::new(format!("the catalog could not be read: {error}")))?;
            protocol::scratch::merge(&mut catalog.nodes, &drafts(shared, root));
            Ok(catalog)
        }
        Some(Reply::CatalogError(error)) => Err(error.into()),
        Some(Reply::Json(_)) | None => Err(hosts::stopped().into()),
    }
}

/// The root `named` means: the window's when nothing is named, or the only one there is. An
/// agent reaches only a workspace the user opened in the app.
pub(super) fn workspace(shared: &Shared, named: Option<&str>) -> Result<String, Refusal> {
    let known = shared.backend.workspaces();
    let Some(named) = named.map(str::trim).filter(|named| !named.is_empty()) else {
        let chosen = known.iter().find(|known| known.open).or(match known.as_slice() {
            [only] => Some(only),
            _ => None,
        });
        return chosen
            .map(|known| known.root.clone())
            .ok_or_else(|| Refusal::new("no workspace is open in preman; name one").with_details(listed(&known)));
    };
    if let Some(found) = known.iter().find(|known| known.root == named) {
        return Ok(found.root.clone());
    }
    let matches: Vec<&Known> = known
        .iter()
        .filter(|known| known.name.eq_ignore_ascii_case(named))
        .collect();
    match matches.as_slice() {
        [found] => Ok(found.root.clone()),
        [] => Err(
            Refusal::new(format!("no workspace \"{named}\" is open or known to preman")).with_details(listed(&known)),
        ),
        _ => Err(
            Refusal::new(format!("\"{named}\" names more than one workspace; give its root"))
                .with_details(matches.iter().map(|known| format!("  {}", known.root)).collect()),
        ),
    }
}

fn listed(known: &[Known]) -> Vec<String> {
    if known.is_empty() {
        return vec!["open a workspace in preman first".to_owned()];
    }
    std::iter::once("known:".to_owned())
        .chain(known.iter().map(|known| format!("  {} ({})", known.name, known.root)))
        .collect()
}

/// The node `given` names: its id, its path of names, or its name when no other node has it.
/// More than one is an error that lists them.
pub(super) fn resolve(catalog: &Catalog, given: &str) -> Result<CatalogNode, Refusal> {
    let given = given.trim().trim_matches('/');
    if let Some(node) = catalog.nodes.iter().find(|node| node.id == given) {
        return Ok(node.clone());
    }
    let by_path: Vec<&CatalogNode> = catalog
        .nodes
        .iter()
        .filter(|node| path(catalog, node) == given)
        .collect();
    let candidates = if by_path.is_empty() {
        catalog.nodes.iter().filter(|node| node.name == given).collect()
    } else {
        by_path
    };
    match candidates.as_slice() {
        [node] => Ok((*node).clone()),
        [] => Err(Refusal::new(format!("no request, folder or collection \"{given}\""))
            .with_details(vec!["list_requests lists them".to_owned()])),
        _ => Err(
            Refusal::new(format!("\"{given}\" names more than one; give its id")).with_details(
                candidates
                    .iter()
                    .map(|node| format!("  {} ({})", node.id, path(catalog, node)))
                    .collect(),
            ),
        ),
    }
}

/// `Collection/Folder/Request`, the names down from the collection.
pub(super) fn path(catalog: &Catalog, node: &CatalogNode) -> String {
    let mut names = vec![node.name.as_str()];
    let mut parent = node.parent_id.as_deref();
    while let Some(id) = parent {
        let Some(up) = catalog.nodes.iter().find(|node| node.id == id) else {
            break;
        };
        names.push(&up.name);
        parent = up.parent_id.as_deref();
    }
    names.reverse();
    names.join("/")
}

pub(super) fn within(catalog: &Catalog, node: &CatalogNode, ancestor: &str) -> bool {
    let mut parent = node.parent_id.as_deref();
    while let Some(id) = parent {
        if id == ancestor {
            return true;
        }
        parent = catalog
            .nodes
            .iter()
            .find(|node| node.id == id)
            .and_then(|node| node.parent_id.as_deref());
    }
    false
}

/// Masks secret-looking headers and metadata in a history entry's request as sent.
fn mask_sent(entry: &mut Value) {
    let Some(sent) = entry.get_mut("sent") else {
        return;
    };
    for field in ["headers", "metadata"] {
        let Some(pairs) = sent.get_mut(field).and_then(Value::as_array_mut) else {
            continue;
        };
        for pair in pairs {
            if pair.get(0).and_then(Value::as_str).is_some_and(is_secret) {
                pair[1] = json!(MASK);
            }
        }
    }
}

/// Masks secret-looking values in a variable view, in each layer and in the bindings.
fn mask(view: &mut Value) {
    if let Some(layers) = view.get_mut("layers").and_then(Value::as_array_mut) {
        for values in layers
            .iter_mut()
            .filter_map(|layer| layer.get_mut("values"))
            .filter_map(Value::as_object_mut)
        {
            for (key, value) in values.iter_mut() {
                if is_secret(key) {
                    *value = json!(MASK);
                }
            }
        }
    }
    if let Some(bindings) = view.get_mut("bindings").and_then(Value::as_array_mut) {
        for binding in bindings {
            if binding["key"].as_str().is_some_and(is_secret) {
                binding["value"] = json!(MASK);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_secret_looking_keys_when_masked_then_only_they_are_hidden() {
        let mut view = json!({
            "layers": [{ "values": { "baseUrl": "http://x", "accessToken": "abc" } }],
            "bindings": [{ "key": "API_KEY", "value": "k" }, { "key": "host", "value": "h" }],
        });
        mask(&mut view);
        assert_eq!(view["layers"][0]["values"]["baseUrl"], "http://x");
        assert_eq!(view["layers"][0]["values"]["accessToken"], MASK);
        assert_eq!(view["bindings"][0]["value"], MASK);
        assert_eq!(view["bindings"][1]["value"], "h");
    }

    #[test]
    fn given_a_budget_of_nothing_when_a_flow_is_run_then_it_is_refused_as_the_cli_refuses_it() {
        assert!(budget(Some(0)).is_err());
        assert_eq!(budget(Some(2)).ok(), Some(Some(2000)));
        assert_eq!(budget(None).ok(), Some(None));
    }
}
