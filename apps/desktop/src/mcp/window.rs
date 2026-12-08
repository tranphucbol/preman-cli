//! The window tools (record 099): an agent opens, reads, edits and sends the window's tabs, and
//! finds a request the way a person names it, by collection, folder and name. Each tool asks the
//! page through [`Backend::window`](super::Backend::window) and acts only on the workspace the
//! window shows; it never switches the window to another one.

use axum::http::request::Parts;
use protocol::mcp::{McpTextEdit, McpUiAnswer, McpUiRequest};
use protocol::{Catalog, CatalogNode, CatalogNodeKind, EngineCall, MutateOp, RequestKind};
use rmcp::handler::server::common::Extension;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::schemars::JsonSchema;
use rmcp::{ErrorData, tool, tool_router};
use serde::Deserialize;
use serde_json::{Value, json};

use super::Shared;
use preman_workspace::paths::{node_id_for, request_path_for};
use protocol::RequestDraft;
use protocol::scratch::ScratchItem;

use super::tools::{
    Answer, Called, Refusal, Server, Started, catalog, draft_of, engine, keep_draft, may_write_collection, path,
    redraft, resolve, workspace,
};

/// The name a tab is marked with when the client gave none.
const UNNAMED_AGENT: &str = "An agent";
/// What `tab` may say instead of a request: the tab the user is on.
const ACTIVE_TAB: &str = "active";
const SEND_TAB_TOOL: &str = "send_tab";
const SHOWN_ACTIVE: &str = "active";
const SHOWN_BACKGROUND: &str = "background";

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct OpenRequest {
    /// The workspace's name or root. Defaults to the one open in the window, the only one these
    /// tools act on.
    #[serde(default)]
    workspace: Option<String>,
    /// The collection's name or id.
    #[serde(default)]
    collection: Option<String>,
    /// A folder inside the collection, as a path of names: `Orders/Refunds`.
    #[serde(default)]
    folder: Option<String>,
    /// The request's name inside that folder, or its id, or its whole path of names.
    request: String,
    /// Show the tab rather than adding it in the background. Honoured only when Settings → MCP
    /// lets the agent decide.
    #[serde(default)]
    focus: Option<bool>,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct Reveal {
    #[serde(default)]
    workspace: Option<String>,
    /// The collection's name or id.
    #[serde(default)]
    collection: Option<String>,
    /// A folder inside the collection, as a path of names.
    #[serde(default)]
    folder: Option<String>,
    /// A request inside that folder; without it the folder or collection is shown.
    #[serde(default)]
    request: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct ListTabs {
    #[serde(default)]
    workspace: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct TabRef {
    #[serde(default)]
    workspace: Option<String>,
    /// The tab: its request's id as `list_tabs` gives it, its path of names, or `active` for the
    /// tab the user is on.
    tab: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    Http,
    Grpc,
}

/// Where a new request is kept (record 100).
#[derive(Deserialize, JsonSchema, Default, PartialEq, Eq)]
#[schemars(crate = "rmcp::schemars", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// A draft in the app's profile: a grey row in its folder until the user saves it.
    #[default]
    Draft,
    /// A file in the collection, when Settings → MCP allows it.
    Collection,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct CreateRequest {
    #[serde(default)]
    workspace: Option<String>,
    /// The collection's name or id.
    collection: String,
    /// A folder inside the collection, as a path of names. Defaults to the collection itself.
    #[serde(default)]
    folder: Option<String>,
    /// The new request's name; a name the folder already holds is refused.
    name: String,
    protocol: Protocol,
    /// The request file's whole YAML text, as `read_request` shows one. Without it the request
    /// is the window's new blank one.
    #[serde(default)]
    text: Option<String>,
    /// `draft` (the default) keeps the request in the app until the user saves it to the
    /// collection; `collection` writes the collection's file now.
    #[serde(default)]
    mode: Mode,
    /// Show the new tab rather than adding it in the background, when Settings → MCP lets the
    /// agent decide.
    #[serde(default)]
    focus: Option<bool>,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct TextEdit {
    /// Text the draft holds exactly once.
    old_text: String,
    new_text: String,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct EditTab {
    #[serde(default)]
    workspace: Option<String>,
    /// The tab: its request's id, its path of names, or `active`.
    tab: String,
    /// Replacements made in order, as one change the user can undo by discarding.
    edits: Vec<TextEdit>,
    /// The `revision` `read_tab` gave; an edit to a draft that changed since is refused.
    #[serde(default)]
    revision: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct SendTab {
    #[serde(default)]
    workspace: Option<String>,
    /// The tab: its request's id, its path of names, or `active`.
    tab: String,
    /// The environment's name. Defaults to the one chosen in the window.
    #[serde(default)]
    environment: Option<String>,
    /// Seconds to wait for the response; 60 when absent, at most 600.
    #[serde(default)]
    wait_seconds: Option<u64>,
    /// Why the agent sends it, kept in the history beside the run.
    #[serde(default)]
    purpose: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct SelectEnvironment {
    #[serde(default)]
    workspace: Option<String>,
    /// The environment's name; absent or null chooses no environment.
    #[serde(default)]
    environment: Option<String>,
}

#[tool_router(router = window_router, vis = "pub(super)")]
impl Server {
    #[tool(
        name = "open_request",
        description = "Opens a request in the window's tab strip, found by collection, folder and name. By default the tab is added in the background and the user stays where they are; Settings → MCP decides. The tab carries a mark naming the agent. Answers the tab's id, which the other tab tools take.",
        annotations(read_only_hint = true)
    )]
    async fn open_request(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<OpenRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), Some(args.request.clone()));
        let client = agent(&called);
        self.serve("open_request", called, move |shared| {
            let root = shown(shared, args.workspace.as_deref())?;
            let catalog = catalog(shared, &root)?;
            let node = locate(
                &catalog,
                args.collection.as_deref(),
                args.folder.as_deref(),
                Some(&args.request),
            )?;
            if node.kind.is_group() || node.kind == CatalogNodeKind::FlowFolder {
                return Err(Refusal::new(format!(
                    "\"{}\" is a {}; reveal shows it in the tree, open_request opens a request",
                    path(&catalog, &node),
                    kind_name(node.kind)
                )));
            }
            open(shared, &catalog, &node, client, args.focus)
        })
        .await
    }

    #[tool(
        name = "reveal",
        description = "Shows a collection, folder or request in the window's tree: unfolds down to it, selects it and scrolls to it. Opens no tab.",
        annotations(read_only_hint = true)
    )]
    async fn reveal(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<Reveal>,
    ) -> Result<CallToolResult, ErrorData> {
        let target = args
            .request
            .clone()
            .or_else(|| args.folder.clone())
            .or_else(|| args.collection.clone());
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), target);
        self.serve("reveal", called, move |shared| {
            let root = shown(shared, args.workspace.as_deref())?;
            let catalog = catalog(shared, &root)?;
            let node = locate(
                &catalog,
                args.collection.as_deref(),
                args.folder.as_deref(),
                args.request.as_deref(),
            )?;
            ask(
                shared,
                McpUiRequest::Reveal {
                    node_id: node.id.clone(),
                },
            )?;
            Ok(json!({ "id": node.id, "path": path(&catalog, &node) }))
        })
        .await
    }

    #[tool(
        name = "list_tabs",
        description = "The window's open tabs in strip order: each request's id and path, whether it is the tab the user is on, whether it has unsaved changes, and the agent that opened or edited it.",
        annotations(read_only_hint = true)
    )]
    async fn list_tabs(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<ListTabs>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), None);
        self.serve("list_tabs", called, move |shared| {
            let root = shown(shared, args.workspace.as_deref())?;
            let catalog = catalog(shared, &root)?;
            let mut tabs = ask(shared, McpUiRequest::Tabs)?;
            if let Some(tabs) = tabs.as_array_mut() {
                for tab in tabs {
                    with_path(&catalog, tab);
                }
            }
            Ok(tabs)
        })
        .await
    }

    #[tool(
        name = "read_tab",
        description = "One tab as the window holds it: the request's YAML text with any unsaved changes, whether it has them, and a `revision` that `edit_tab` takes to refuse an edit to a draft that changed since.",
        annotations(read_only_hint = true)
    )]
    async fn read_tab(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<TabRef>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), Some(args.tab.clone()));
        self.serve("read_tab", called, move |shared| {
            let root = shown(shared, args.workspace.as_deref())?;
            let catalog = catalog(shared, &root)?;
            let node_id = tab(shared, &catalog, &args.tab)?;
            let mut read = ask(shared, McpUiRequest::Read { node_id })?;
            with_path(&catalog, &mut read);
            Ok(read)
        })
        .await
    }

    #[tool(
        name = "create_request",
        description = "Adds a new request to a collection or folder, optionally with its whole YAML text, and opens it in the window as `open_request` does. By default it is a draft the app keeps beside the collection, shown as a grey row in its folder, which every tool reads and sends; the collection's file is written only when the user saves it, or now with `mode: collection` when Settings → MCP allows it. A name the folder already holds is refused.",
        annotations(read_only_hint = false, destructive_hint = false)
    )]
    async fn create_request(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<CreateRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), Some(args.name.clone()));
        let client = agent(&called);
        self.serve("create_request", called, move |shared| {
            let root = shown(shared, args.workspace.as_deref())?;
            let before = catalog(shared, &root)?;
            let parent = locate(&before, Some(&args.collection), args.folder.as_deref(), None)?;
            let name = args.name.trim();
            if let Some(taken) = children(&before, &parent.id).find(|node| node.name == name) {
                return Err(Refusal::new(format!(
                    "\"{}\" already holds \"{name}\"; open_request opens it, or choose another name",
                    path(&before, &parent)
                ))
                .with_details(vec![format!("  {} ({})", taken.id, path(&before, taken))]));
            }
            if args.mode == Mode::Draft {
                let node = drafted(shared, &root, &parent, name, &args.protocol, args.text, &client)?;
                let after = catalog(shared, &root)?;
                let mut opened = open(shared, &after, &node, client, args.focus)?;
                opened["draft"] = json!(true);
                return Ok(opened);
            }
            may_write_collection(shared)?;
            let kind = match args.protocol {
                Protocol::Http => RequestKind::HttpRequest,
                Protocol::Grpc => RequestKind::GrpcRequest,
            };
            let created = engine(
                shared,
                &root,
                EngineCall::Mutate {
                    op: MutateOp::CreateRequest {
                        parent_id: parent.id.clone(),
                        name: name.to_owned(),
                        kind,
                        order: None,
                    },
                },
            )?;
            let node_id = created["nodeId"]
                .as_str()
                .ok_or_else(|| Refusal::new("the engine created no request"))?
                .to_owned();
            if let Some(text) = args.text {
                engine(
                    shared,
                    &root,
                    EngineCall::WriteText {
                        node_id: node_id.clone(),
                        text,
                    },
                )?;
            }
            let after = catalog(shared, &root)?;
            let node = after
                .nodes
                .iter()
                .find(|node| node.id == node_id)
                .cloned()
                .ok_or_else(|| Refusal::new(format!("the new request \"{node_id}\" is not in the catalog")))?;
            open(shared, &after, &node, client, args.focus)
        })
        .await
    }

    #[tool(
        name = "edit_tab",
        description = "Replaces text in a tab's YAML draft, the tab the user is on included. Each `oldText` must occur exactly once. The collection's file is not written: the app keeps the text as the request's draft, the tab shows it as unsaved changes marked with the agent's name, and the user saves or discards them. A tab with unsaved form edits is refused.",
        annotations(read_only_hint = false, destructive_hint = false)
    )]
    async fn edit_tab(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<EditTab>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), Some(args.tab.clone()));
        let client = agent(&called);
        self.serve("edit_tab", called, move |shared| {
            let root = shown(shared, args.workspace.as_deref())?;
            let catalog = catalog(shared, &root)?;
            let node_id = tab(shared, &catalog, &args.tab)?;
            let edits = args
                .edits
                .into_iter()
                .map(|edit| McpTextEdit {
                    old_text: edit.old_text,
                    new_text: edit.new_text,
                })
                .collect();
            let mut edited = ask(
                shared,
                McpUiRequest::Edit {
                    node_id: node_id.clone(),
                    client: client.clone(),
                    edits,
                    revision: args.revision,
                },
            )?;
            // The page answers with the whole text; it is kept as the request's draft so it
            // outlives the window and the collection's file stays as the user saved it.
            if let Some(text) = edited.as_object_mut().and_then(|answer| answer.remove("text"))
                && let Some(text) = text.as_str()
                && let Some(node) = catalog.nodes.iter().find(|node| node.id == node_id)
            {
                redraft(shared, &root, &catalog, node, text.to_owned(), Some(client))?;
            }
            with_path(&catalog, &mut edited);
            edited["draft"] = json!(true);
            Ok(edited)
        })
        .await
    }

    #[tool(
        name = "send_tab",
        description = "Sends what a tab shows, its unsaved changes and the agent's draft included, without writing any file: the response shows in the window and the run is the agent's in the history. Answers as `run` does.",
        annotations(read_only_hint = false, destructive_hint = false, open_world_hint = true)
    )]
    async fn send_tab(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<SendTab>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), Some(args.tab.clone()));
        let client = called.client.clone();
        self.serve(SEND_TAB_TOOL, called, move |shared| {
            let root = shown(shared, args.workspace.as_deref())?;
            let catalog = catalog(shared, &root)?;
            let node_id = tab(shared, &catalog, &args.tab)?;
            let read = ask(
                shared,
                McpUiRequest::Read {
                    node_id: node_id.clone(),
                },
            )?;
            // What the tab shows is sent, unsaved changes included, and nothing is written: the
            // user saves a draft, an agent never does (record 100).
            let draft = (read["dirty"].as_bool() == Some(true) || draft_of(shared, &root, &node_id).is_some())
                .then(|| read["text"].as_str().map(str::to_owned))
                .flatten()
                .map(|text| RequestDraft::Text { text });
            let started = Started {
                client,
                tool: SEND_TAB_TOOL,
                environment: args.environment,
                iterations: None,
                purpose: args.purpose,
                wait_seconds: args.wait_seconds,
                draft,
            };
            started.run(shared, &root, node_id)
        })
        .await
    }

    #[tool(
        name = "select_environment",
        description = "Chooses the environment the window sends with, as its environment picker does. Without a name, no environment.",
        annotations(read_only_hint = false, destructive_hint = false, idempotent_hint = true)
    )]
    async fn select_environment(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<SelectEnvironment>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), args.environment.clone());
        self.serve("select_environment", called, move |shared| {
            let root = shown(shared, args.workspace.as_deref())?;
            let catalog = catalog(shared, &root)?;
            let name = args
                .environment
                .map(|name| name.trim().to_owned())
                .filter(|name| !name.is_empty());
            if let Some(name) = &name
                && !catalog.environments.iter().any(|environment| &environment.name == name)
            {
                return Err(Refusal::new(format!("no environment \"{name}\"")).with_details(
                    std::iter::once("environments:".to_owned())
                        .chain(
                            catalog
                                .environments
                                .iter()
                                .map(|environment| format!("  {}", environment.name)),
                        )
                        .collect(),
                ));
            }
            ask(shared, McpUiRequest::SelectEnvironment { name: name.clone() })?;
            Ok(json!({ "environment": name }))
        })
        .await
    }

    #[tool(
        name = "close_tab",
        description = "Closes a tab this agent opened, when it has no unsaved changes. The user's own tabs are theirs to close.",
        annotations(read_only_hint = true)
    )]
    async fn close_tab(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<TabRef>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), Some(args.tab.clone()));
        let client = agent(&called);
        self.serve("close_tab", called, move |shared| {
            let root = shown(shared, args.workspace.as_deref())?;
            let catalog = catalog(shared, &root)?;
            let node_id = tab(shared, &catalog, &args.tab)?;
            ask(
                shared,
                McpUiRequest::Close {
                    node_id: node_id.clone(),
                    client,
                },
            )?;
            Ok(json!({ "closed": node_id }))
        })
        .await
    }
}

fn agent(called: &Called) -> String {
    called.client.clone().unwrap_or_else(|| UNNAMED_AGENT.to_owned())
}

/// The text of a new request no one wrote yet, as the window's blank one.
fn blank(name: &str, protocol: &Protocol) -> String {
    use preman_yaml::{Map, Value as Yaml, emit::stringify};
    let text = |value: &str| Yaml::Str(value.into());
    let mut map = Map::new();
    let (kind, method_key, method) = match protocol {
        Protocol::Http => ("http-request", "method", "GET"),
        Protocol::Grpc => ("grpc-request", "methodPath", ""),
    };
    map.insert("$kind", text(kind));
    map.insert("name", text(name));
    map.insert("url", text(""));
    map.insert(method_key, text(method));
    // Emitted as the engine emits a new request, so a name is quoted only where YAML needs it.
    stringify(&Yaml::Map(map))
}

/// Keeps a new request as a draft in `parent` (record 100): its id is the file it would be
/// saved as, so every tool finds it where the user will.
fn drafted(
    shared: &Shared,
    root: &str,
    parent: &CatalogNode,
    name: &str,
    protocol: &Protocol,
    text: Option<String>,
    client: &str,
) -> Result<CatalogNode, Refusal> {
    let file = request_path_for(&parent.file, name)?;
    let node_id = node_id_for(root, &file);
    let text = text.unwrap_or_else(|| blank(name, protocol));
    preman_api::host::parsed(&text)?;
    let node = crate::scratch::row(parent, &node_id, &file, &text);
    keep_draft(
        shared,
        root,
        ScratchItem {
            node_id,
            node: Some(node.clone()),
            client: Some(client.to_owned()),
            at: crate::store::now_ms() as u64,
            text,
        },
    )?;
    Ok(node)
}

/// Opens `node`'s tab, shown or in the background as the settings say, and raises the window
/// only when shown and allowed.
fn open(shared: &Shared, catalog: &Catalog, node: &CatalogNode, client: String, focus: Option<bool>) -> Answer {
    let settings = shared.settings();
    let show = settings.open_tabs.shows(focus);
    ask(
        shared,
        McpUiRequest::Open {
            node_id: node.id.clone(),
            client,
            show,
        },
    )?;
    if show && settings.allow_focus {
        shared.backend.raise();
    }
    Ok(json!({
        "tab": node.id,
        "path": path(catalog, node),
        "shown": if show { SHOWN_ACTIVE } else { SHOWN_BACKGROUND },
    }))
}

/// The workspace `named` means, which must be the one the window shows.
fn shown(shared: &Shared, named: Option<&str>) -> Result<String, Refusal> {
    let root = workspace(shared, named)?;
    let known = shared.backend.workspaces();
    if known.iter().any(|known| known.root == root && known.open) {
        return Ok(root);
    }
    let showing = known.iter().find(|known| known.open).map_or_else(
        || "the window shows no workspace".to_owned(),
        |known| format!("the window shows {} ({})", known.name, known.root),
    );
    Err(Refusal::new(format!(
        "{root} is not open in the window; tab tools act on the workspace the window shows"
    ))
    .with_details(vec![showing]))
}

fn ask(shared: &Shared, request: McpUiRequest) -> Answer {
    match shared.backend.window(request) {
        Some(McpUiAnswer::Done { data }) => Ok(data),
        Some(McpUiAnswer::Refused { message, details }) => Err(Refusal::new(message).with_details(details)),
        None => Err(Refusal::new(
            "the window did not answer; open preman's window and call again",
        )),
    }
}

/// The request id a tab argument names: `active`, or what [`resolve`] finds.
fn tab(shared: &Shared, catalog: &Catalog, given: &str) -> Result<String, Refusal> {
    if given.trim() == ACTIVE_TAB {
        let tabs = ask(shared, McpUiRequest::Tabs)?;
        return tabs
            .as_array()
            .and_then(|tabs| tabs.iter().find(|tab| tab["active"] == true))
            .and_then(|tab| tab["tab"].as_str())
            .map(str::to_owned)
            .ok_or_else(|| Refusal::new("no tab is open in the window"));
    }
    Ok(resolve(catalog, given)?.id)
}

fn with_path(catalog: &Catalog, tab: &mut Value) {
    let path = tab["tab"]
        .as_str()
        .and_then(|id| catalog.nodes.iter().find(|node| node.id == id))
        .map(|node| path(catalog, node));
    if let (Some(path), Some(object)) = (path, tab.as_object_mut()) {
        object.insert("path".to_owned(), json!(path));
    }
}

fn kind_name(kind: CatalogNodeKind) -> &'static str {
    match kind {
        CatalogNodeKind::Collection => "collection",
        CatalogNodeKind::Folder => "folder",
        CatalogNodeKind::Request => "request",
        CatalogNodeKind::Flow => "flow",
        CatalogNodeKind::FlowFolder => "flow-folder",
    }
}

fn children<'a>(catalog: &'a Catalog, parent: &'a str) -> impl Iterator<Item = &'a CatalogNode> {
    catalog
        .nodes
        .iter()
        .filter(move |node| node.parent_id.as_deref() == Some(parent))
}

fn descendants<'a>(catalog: &'a Catalog, ancestor: &'a str) -> Vec<&'a CatalogNode> {
    let mut found = Vec::new();
    let mut parents = vec![ancestor];
    while let Some(parent) = parents.pop() {
        for child in children(catalog, parent) {
            found.push(child);
            parents.push(&child.id);
        }
    }
    found
}

/// The node a person's description names: a collection by name or id, a folder path of names
/// inside it, and a request's name inside that folder (or anywhere below it), its id, or its
/// whole path. Without a collection, `request` is read as `resolve` reads it. More than one match
/// is an error listing each; none lists what the folder holds.
pub(super) fn locate(
    catalog: &Catalog,
    collection: Option<&str>,
    folder: Option<&str>,
    request: Option<&str>,
) -> Result<CatalogNode, Refusal> {
    let (collection, folder, request) = (named(collection), named(folder), named(request));
    let Some(collection) = collection else {
        if folder.is_some() {
            return Err(Refusal::new(
                "a folder is a path inside a collection; name the collection too",
            ));
        }
        let request = request.ok_or_else(|| Refusal::new("name a collection, a folder or a request"))?;
        return resolve(catalog, request);
    };
    let collections: Vec<&CatalogNode> = catalog
        .nodes
        .iter()
        .filter(|node| node.kind == CatalogNodeKind::Collection)
        .collect();
    let matching: Vec<&CatalogNode> = collections
        .iter()
        .copied()
        .filter(|node| node.id == collection || node.name == collection)
        .collect();
    let mut scope = match matching.as_slice() {
        [only] => *only,
        [] => {
            return Err(Refusal::new(format!("no collection \"{collection}\"")).with_details(
                std::iter::once("collections:".to_owned())
                    .chain(collections.iter().map(|node| format!("  {}", node.name)))
                    .collect(),
            ));
        }
        many => return Err(ambiguous(catalog, collection, many)),
    };
    for step in folder
        .into_iter()
        .flat_map(|folder| folder.split('/'))
        .map(str::trim)
        .filter(|step| !step.is_empty())
    {
        let folders: Vec<&CatalogNode> = children(catalog, &scope.id)
            .filter(|node| node.kind == CatalogNodeKind::Folder)
            .collect();
        let matching: Vec<&CatalogNode> = folders.iter().copied().filter(|node| node.name == step).collect();
        scope = match matching.as_slice() {
            [only] => only,
            [] => {
                return Err(
                    Refusal::new(format!("no folder \"{step}\" in \"{}\"", path(catalog, scope)))
                        .with_details(held(catalog, scope)),
                );
            }
            many => return Err(ambiguous(catalog, step, many)),
        };
    }
    let Some(request) = request else {
        return Ok(scope.clone());
    };
    let below = descendants(catalog, &scope.id);
    let base = path(catalog, scope);
    if let Some(node) = below
        .iter()
        .find(|node| node.id == request || path(catalog, node) == request)
    {
        return Ok((*node).clone());
    }
    let relative = format!("{base}/{request}");
    let by_path: Vec<&CatalogNode> = below
        .iter()
        .copied()
        .filter(|node| path(catalog, node) == relative)
        .collect();
    let direct: Vec<&CatalogNode> = children(catalog, &scope.id)
        .filter(|node| node.name == request)
        .collect();
    let candidates = if !by_path.is_empty() {
        by_path
    } else if !direct.is_empty() {
        direct
    } else {
        below.iter().copied().filter(|node| node.name == request).collect()
    };
    match candidates.as_slice() {
        [only] => Ok((*only).clone()),
        [] => Err(Refusal::new(format!("no request \"{request}\" in \"{base}\"")).with_details(held(catalog, scope))),
        many => Err(ambiguous(catalog, request, many)),
    }
}

fn named(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

fn ambiguous(catalog: &Catalog, given: &str, candidates: &[&CatalogNode]) -> Refusal {
    Refusal::new(format!("\"{given}\" names more than one; give a folder or the id")).with_details(
        candidates
            .iter()
            .map(|node| format!("  {} ({})", node.id, path(catalog, node)))
            .collect(),
    )
}

/// What a collection or folder holds, for an error that found nothing in it.
fn held(catalog: &Catalog, scope: &CatalogNode) -> Vec<String> {
    let inside: Vec<String> = children(catalog, &scope.id)
        .map(|node| format!("  {} ({})", node.name, kind_name(node.kind)))
        .collect();
    if inside.is_empty() {
        return vec![format!("\"{}\" is empty", path(catalog, scope))];
    }
    std::iter::once(format!("\"{}\" holds:", path(catalog, scope)))
        .chain(inside)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: &str, kind: CatalogNodeKind, name: &str, parent: Option<&str>) -> CatalogNode {
        CatalogNode {
            id: id.to_owned(),
            kind,
            name: name.to_owned(),
            file: format!("/ws/{id}"),
            parent_id: parent.map(str::to_owned),
            depth: 0,
            order: 0.0,
            protocol: None,
            label: None,
            auth: None,
        }
    }

    fn shop() -> Catalog {
        use CatalogNodeKind::{Collection, Folder, Request};
        Catalog {
            root: "/ws".to_owned(),
            revision: 1,
            workspace_id: None,
            environments: Vec::new(),
            specs: Vec::new(),
            nodes: vec![
                node("c/shop", Collection, "Shop", None),
                node("c/shop/orders", Folder, "Orders", Some("c/shop")),
                node("c/shop/orders/Create.yaml", Request, "Create", Some("c/shop/orders")),
                node("c/shop/orders/refunds", Folder, "Refunds", Some("c/shop/orders")),
                node(
                    "c/shop/orders/refunds/Create.yaml",
                    Request,
                    "Create",
                    Some("c/shop/orders/refunds"),
                ),
                node("c/shop/users", Folder, "Users", Some("c/shop")),
                node("c/shop/users/Get.yaml", Request, "Get", Some("c/shop/users")),
                node("c/bank", Collection, "Bank", None),
                node("c/bank/Get.yaml", Request, "Get", Some("c/bank")),
            ],
        }
    }

    #[test]
    fn given_a_collection_folder_and_name_when_located_then_the_request_is_found() {
        let found = locate(&shop(), Some("Shop"), Some("Orders/Refunds"), Some("Create"))
            .ok()
            .unwrap();
        assert_eq!(found.id, "c/shop/orders/refunds/Create.yaml");
        let direct = locate(&shop(), Some("Shop"), Some("Orders"), Some("Create"))
            .ok()
            .unwrap();
        assert_eq!(direct.id, "c/shop/orders/Create.yaml");
    }

    #[test]
    fn given_a_name_in_two_folders_when_located_without_a_folder_then_both_are_listed() {
        let Err(refusal) = locate(&shop(), Some("Shop"), None, Some("Create")) else {
            panic!("two requests are named Create");
        };
        assert!(refusal.message.contains("names more than one"), "{}", refusal.message);
        assert_eq!(
            refusal.details,
            vec![
                "  c/shop/orders/Create.yaml (Shop/Orders/Create)",
                "  c/shop/orders/refunds/Create.yaml (Shop/Orders/Refunds/Create)",
            ]
        );
    }

    #[test]
    fn given_a_missing_request_when_located_then_the_folder_contents_are_listed() {
        let Err(refusal) = locate(&shop(), Some("Shop"), Some("Users"), Some("Delete")) else {
            panic!("there is no Delete");
        };
        assert_eq!(refusal.message, "no request \"Delete\" in \"Shop/Users\"");
        assert_eq!(refusal.details, vec!["\"Shop/Users\" holds:", "  Get (request)"]);
    }

    #[test]
    fn given_a_missing_folder_when_located_then_the_collection_contents_are_listed() {
        let Err(refusal) = locate(&shop(), Some("Shop"), Some("Carts"), Some("Get")) else {
            panic!("there is no Carts");
        };
        assert_eq!(refusal.message, "no folder \"Carts\" in \"Shop\"");
        assert_eq!(refusal.details[1], "  Orders (folder)");
    }

    #[test]
    fn given_a_name_unique_below_the_collection_when_located_then_it_is_found() {
        let found = locate(&shop(), Some("Shop"), None, Some("Get")).ok().unwrap();
        assert_eq!(found.id, "c/shop/users/Get.yaml");
    }

    #[test]
    fn given_only_a_collection_when_located_then_the_collection_is_found() {
        let found = locate(&shop(), Some("Bank"), None, None).ok().unwrap();
        assert_eq!(found.id, "c/bank");
    }

    #[test]
    fn given_no_collection_when_located_then_the_request_is_resolved_across_the_workspace() {
        let Err(refusal) = locate(&shop(), None, None, Some("Get")) else {
            panic!("two requests are named Get");
        };
        assert_eq!(refusal.details.len(), 2);
    }
}
