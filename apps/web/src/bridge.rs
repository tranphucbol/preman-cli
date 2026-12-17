//! The page's side of the shell: what the Tauri runtime injected, and the two calls it offers.
//!
//! Hand-written bindings to `window.__TAURI__` (`withGlobalTauri`), because no maintained crate
//! wraps Tauri 2's JavaScript API for wasm and the page needs three functions of it. Every call is
//! `catch`: outside the shell — a plain browser on the dev server — `__TAURI__` is undefined, and
//! the page then runs on its defaults rather than failing.

use appearance::preferences::Preferences;
use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};

use futures_channel::oneshot;

use protocol::cli::CliView;
use protocol::history::{
    FlowPacket, FlowRunQuery, FlowRunRecord, FlowRunRow, HistoryEntry, HistoryQuery, HistoryRow, HistorySettings,
    HistoryStatus,
};
use protocol::mcp::{McpLive, McpSettings, McpStatus, McpUiAnswer};
use protocol::mock::MockSettings;
use protocol::scratch::ScratchList;
use protocol::session::{CreateWorkspaceResult, DiagnosticsInfo, SessionSnapshot, SharedProtoRoot, WorkspaceHandle};
use protocol::update::UpdateView;
use protocol::{
    BodyMatch, BodyWindow, Catalog, CloudWorkspaceList, DialogAnswer, DialogAsk, EngineCall, EngineError,
    EngineRequest, EngineResponse, GitStatus, Intent, MigrateResult,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

use crate::model::protos::OpenAt;

/// What the shell writes onto `window` before any script of the page runs, so the first frame is
/// already the stored theme. The shell's `boot_script` writes the same shape.
pub const BOOT_GLOBAL: &str = "__PREMAN_BOOT__";

/// Menu items arrive as this event, with the item's id as the payload.
pub const MENU_EVENT: &str = "menu";

/// A whole new catalog, pushed by the shell: the engine's `catalog` push after files changed, and
/// the e2e build's when a spec switches sample workspaces.
pub const CATALOG_EVENT: &str = "catalog";

/// Everything the engine says without being asked: run events, run ends, external changes.
pub const ENGINE_PUSH_EVENT: &str = "engine-push";

/// The window now shows another workspace, with its root as the payload: the menu's Open
/// Workspace, a file opened from Finder, a second launch, or the page's own `open_workspace`.
pub const WORKSPACE_EVENT: &str = "workspace";

/// A workspace's engine stopped for good (`HostFailure`).
pub const HOST_FAILURE_EVENT: &str = "host-failure";

/// The updater moved to another phase (`UpdateStatus`).
pub const UPDATE_STATE_EVENT: &str = "update-state";

static NEXT_REQUEST: AtomicU64 = AtomicU64::new(1);

thread_local! {
    /// Resolves when the intent sent last has been answered (or given up on).
    static INTENT_TAIL: RefCell<Option<oneshot::Receiver<()>>> = const { RefCell::new(None) };
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Boot {
    pub preferences: Preferences,
    /// The space the window's own controls take at the start of the title bar; 0 when it has a
    /// native frame.
    pub title_bar_gutter: f64,
    /// Where the dividers were left at the last launch.
    pub layout: protocol::session::Layout,
}

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = ["window", "__TAURI__", "core"], js_name = invoke, catch)]
    async fn tauri_invoke(command: &str, args: JsValue) -> Result<JsValue, JsValue>;

    /// The same call, not awaited: what a panic hook can still make before the module aborts.
    #[wasm_bindgen(js_namespace = ["window", "__TAURI__", "core"], js_name = invoke, catch)]
    fn tauri_invoke_now(command: &str, args: JsValue) -> Result<js_sys::Promise, JsValue>;

    #[wasm_bindgen(js_namespace = ["window", "__TAURI__", "event"], js_name = listen, catch)]
    async fn tauri_listen(event: &str, handler: &Closure<dyn FnMut(JsValue)>) -> Result<JsValue, JsValue>;
}

pub fn boot() -> Boot {
    let Some(window) = web_sys::window() else {
        return Boot::default();
    };
    js_sys::Reflect::get(&window, &JsValue::from_str(BOOT_GLOBAL))
        .ok()
        .filter(|value| !value.is_undefined())
        .and_then(|value| serde_wasm_bindgen::from_value(value).ok())
        .unwrap_or_default()
}

#[derive(Serialize)]
struct Dialog<'a> {
    ask: &'a DialogAsk,
}

/// A native picker, shown by the shell: what was picked, empty when the reader cancelled. A report
/// is written by the shell too, so the page never holds a path it did not get from a dialog.
pub async fn dialog(ask: &DialogAsk) -> Result<DialogAnswer, EngineError> {
    let args = to_js(&Dialog { ask }).map_err(unreachable)?;
    invoke_json("dialog", args).await
}

#[derive(Serialize)]
struct SavePreferences<'a> {
    preferences: &'a Preferences,
}

/// Persist, and let the shell repaint what no stylesheet reaches: the window's background.
pub async fn save_preferences(preferences: &Preferences) -> Result<(), String> {
    let args = to_js(&SavePreferences { preferences })?;
    tauri_invoke("save_preferences", args).await.map(drop).map_err(describe)
}

#[derive(Serialize)]
struct SaveLayout<'a> {
    layout: &'a protocol::session::Layout,
}

pub async fn save_layout(layout: &protocol::session::Layout) -> Result<(), String> {
    let args = to_js(&SaveLayout { layout })?;
    tauri_invoke("save_layout", args).await.map(drop).map_err(describe)
}

/// The first frame is on screen: the shell shows the window, which it kept hidden until now so
/// the first thing the user sees is the page and not an empty frame.
/// Hands a panic's message to the shell's log. The build aborts on panic, so the message is the
/// only trace left: without it the log says only that unreachable code ran.
pub fn report_panic(message: &str) {
    let args = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&args, &JsValue::from_str("message"), &JsValue::from_str(message));
    let _ = tauri_invoke_now("page_error", args.into());
}

/// One of the title bar's window gestures (`control_window`), sent while the press that asked for
/// it is still down: AppKit can only start a window drag from the event it is handling.
pub fn control_window(action: &str) {
    let args = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&args, &JsValue::from_str("action"), &JsValue::from_str(action));
    let _ = tauri_invoke_now("control_window", args.into());
}

pub async fn page_ready() -> Result<(), String> {
    tauri_invoke("page_ready", JsValue::UNDEFINED)
        .await
        .map(drop)
        .map_err(describe)
}

/// The open workspace's catalog, or `None` when there is none.
///
/// The shell answers with the JSON's bytes rather than a parsed object: reading five thousand
/// nodes back out of JavaScript objects one property at a time costs several times what parsing
/// the text in wasm does.
pub async fn catalog() -> Result<Option<Catalog>, String> {
    let value = tauri_invoke("catalog", JsValue::UNDEFINED).await.map_err(describe)?;
    let bytes = js_sys::Uint8Array::new(&value).to_vec();
    serde_json::from_slice(&bytes).map_err(|error| error.to_string())
}

/// A catalog the shell pushed as `CATALOG_EVENT`, whose payload is the catalog's JSON text.
pub fn parse_catalog(text: &str) -> Result<Option<Catalog>, String> {
    serde_json::from_str(text).map_err(|error| error.to_string())
}

/// The workspace's git status, or `None` outside a repository.
pub async fn git_status() -> Result<Option<GitStatus>, String> {
    let value = tauri_invoke("git_status", JsValue::UNDEFINED).await.map_err(describe)?;
    serde_wasm_bindgen::from_value(value).map_err(|error| error.to_string())
}

#[derive(Serialize)]
struct SendIntent<'a> {
    intent: &'a Intent,
}

/// Waits for every intent sent before this one to be answered, and makes the next one wait for
/// this: the shell runs commands off its main thread, where two in flight may finish in either
/// order, and a rename must not overtake the save before it. Queries (`engine`) do not queue.
async fn intent_turn() -> oneshot::Sender<()> {
    let (done, turn) = oneshot::channel();
    let previous = INTENT_TAIL.with(|tail| tail.replace(Some(turn)));
    if let Some(previous) = previous {
        // A dropped sender (an intent whose future went away) is as good as an answered one.
        let _ = previous.await;
    }
    done
}

/// Hands the shell something only an engine can do, without waiting for what it did.
pub fn intent(intent: Intent) {
    wasm_bindgen_futures::spawn_local(async move {
        let done = intent_turn().await;
        let sent = match to_js(&SendIntent { intent: &intent }) {
            Ok(args) => tauri_invoke("intent", args).await.map(drop).map_err(describe),
            Err(error) => Err(error),
        };
        let _ = done.send(());
        if let Err(error) = sent {
            web_sys::console::info_1(&format!("intent {intent:?} not delivered: {error}").into());
        }
    });
}

/// Hands the shell an intent that writes (a save, a tree change) and waits for what it did: `None`
/// from the stub, which writes nothing, and the engine's answer as `T` from the real engine.
pub async fn intent_answer<T: DeserializeOwned>(intent: Intent) -> Result<Option<T>, EngineError> {
    let args = to_js(&SendIntent { intent: &intent }).map_err(unreachable)?;
    let done = intent_turn().await;
    let response: Result<Option<EngineResponse>, EngineError> = invoke_json("intent", args).await;
    let _ = done.send(());
    response?.map(EngineResponse::into_result).transpose()
}

#[derive(Serialize)]
struct SendRequest<'a> {
    request: &'a EngineRequest,
}

/// Asks the engine one question and reads its answer as `T`, the request kind's result type.
pub async fn engine<T: DeserializeOwned>(call: EngineCall) -> Result<T, EngineError> {
    let request = EngineRequest {
        id: NEXT_REQUEST.fetch_add(1, Ordering::Relaxed),
        call,
    };
    let args = to_js(&SendRequest { request: &request }).map_err(unreachable)?;
    let response: EngineResponse = invoke_json("engine", args).await?;
    response.into_result()
}

/// A failure of the bridge itself, read as the engine error the caller already shows.
fn unreachable(message: String) -> EngineError {
    EngineError {
        message,
        details: Vec::new(),
        exit_code: 1,
    }
}

async fn invoke_json<T: DeserializeOwned>(command: &str, args: JsValue) -> Result<T, EngineError> {
    let value = tauri_invoke(command, args)
        .await
        .map_err(|error| unreachable(describe(error)))?;
    // Through JSON text rather than `serde_wasm_bindgen`: a JavaScript number reads back as a
    // float, and `serde_json` will not turn `65536.0` into the `u64` an offset is.
    let text = js_sys::JSON::stringify(&value)
        .map(String::from)
        .map_err(|error| unreachable(describe(error)))?;
    serde_json::from_str(&text).map_err(|error| unreachable(error.to_string()))
}

#[derive(Serialize)]
struct Root<'a> {
    root: &'a str,
}

#[derive(Serialize)]
struct Name<'a> {
    name: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SaveSession<'a> {
    root: &'a str,
    snapshot: &'a SessionSnapshot,
}

/// The workspace the shell has open, or is about to: known before its catalog is.
pub async fn reopening() -> Result<Option<String>, EngineError> {
    invoke_json("reopening", JsValue::UNDEFINED).await
}

/// The running version, the auto-check preference and the updater's phase now.
pub async fn update_view() -> Result<UpdateView, EngineError> {
    invoke_json("update_view", JsValue::UNDEFINED).await
}

/// Settings → Command line: whether the app carries the CLI and where a terminal finds it.
pub async fn cli_view() -> Result<CliView, EngineError> {
    invoke_json("cli_view", JsValue::UNDEFINED).await
}

/// `install_cli` or `uninstall_cli`: both answer the view as it stands after the change.
pub async fn cli_command(command: &str) -> Result<CliView, EngineError> {
    invoke_json(command, JsValue::UNDEFINED).await
}

/// One of the updater's commands that take nothing and answer nothing; the result arrives as an
/// `UPDATE_STATE_EVENT`. `install_update` quits the app when it answers `true`.
pub async fn update_command(command: &str) -> Result<(), EngineError> {
    invoke_json::<Option<bool>>(command, JsValue::UNDEFINED).await.map(drop)
}

#[derive(Serialize)]
struct Version<'a> {
    version: &'a str,
}

#[derive(Serialize)]
struct Enabled {
    enabled: bool,
}

pub async fn skip_update(version: &str) -> Result<(), EngineError> {
    let args = to_js(&Version { version }).map_err(unreachable)?;
    invoke_json::<Option<()>>("skip_update", args).await.map(drop)
}

pub async fn set_auto_check(enabled: bool) -> Result<(), EngineError> {
    let args = to_js(&Enabled { enabled }).map_err(unreachable)?;
    invoke_json::<Option<()>>("set_auto_check", args).await.map(drop)
}

/// The workspaces opened before, newest first.
pub async fn list_workspaces() -> Result<Vec<WorkspaceHandle>, EngineError> {
    invoke_json("list_workspaces", JsValue::UNDEFINED).await
}

/// Asks the shell for a workspace directory: the picked root, or `None` when the reader
/// cancelled or picked a directory that is not a workspace (the shell said so itself).
pub async fn pick_workspace() -> Result<Option<String>, EngineError> {
    invoke_json("pick_workspace", JsValue::UNDEFINED).await
}

/// Opens `root` in the window. The shell answers with `WORKSPACE_EVENT` once it has switched.
pub async fn open_workspace(root: &str) -> Result<(), EngineError> {
    let args = to_js(&Root { root }).map_err(unreachable)?;
    invoke_json::<Option<()>>("open_workspace", args).await.map(drop)
}

pub async fn create_workspace(name: &str) -> Result<CreateWorkspaceResult, EngineError> {
    let args = to_js(&Name { name }).map_err(unreachable)?;
    invoke_json("create_workspace", args).await
}

/// What the window looked like when `root` was last open; empty when it never was.
pub async fn read_session(root: &str) -> Result<SessionSnapshot, EngineError> {
    let args = to_js(&Root { root }).map_err(unreachable)?;
    invoke_json("read_session", args).await
}

pub async fn save_session(root: &str, snapshot: &SessionSnapshot) -> Result<(), EngineError> {
    let args = to_js(&SaveSession { root, snapshot }).map_err(unreachable)?;
    invoke_json::<Option<()>>("save_session", args).await.map(drop)
}

#[derive(Serialize)]
struct Target<'a> {
    target: &'a str,
}

/// Shows `target` in Finder (or the platform's file manager), selected.
pub async fn reveal_in_file_manager(target: &str) -> Result<(), EngineError> {
    let args = to_js(&Target { target }).map_err(unreachable)?;
    invoke_json::<Option<()>>("reveal_in_file_manager", args)
        .await
        .map(drop)
}

#[derive(Serialize)]
struct OpenFile<'a> {
    target: &'a str,
    line: Option<u32>,
    column: Option<u32>,
}

/// Opens `open`'s file at its line and column in the user's editor when one takes a line, and in
/// the app the platform opens its kind of file with otherwise.
pub async fn open_file(open: &OpenAt) -> Result<(), EngineError> {
    let args = to_js(&OpenFile {
        target: &open.file,
        line: open.line,
        column: open.column,
    })
    .map_err(unreachable)?;
    invoke_json::<Option<()>>("open_file", args).await.map(drop)
}

/// The editor `open_file` takes to a line, by name; `None` when files open at their top.
pub async fn line_editor() -> Result<Option<String>, EngineError> {
    invoke_json("line_editor", JsValue::UNDEFINED).await
}

/// The text on the clipboard, read by the shell: the webview's own clipboard API asks the user
/// for permission on every read, which Electron's `clipboard.readText` never does.
pub async fn read_clipboard() -> Result<String, EngineError> {
    invoke_json("read_clipboard", JsValue::UNDEFINED).await
}

/// The cloud workspaces the signed-in Postman Desktop can see.
pub async fn list_postman_workspaces() -> Result<CloudWorkspaceList, EngineError> {
    invoke_json("list_postman_workspaces", JsValue::UNDEFINED).await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Migrate<'a> {
    workspace_id: &'a str,
}

/// Asks for an empty directory, then migrates `workspace_id` into it; progress arrives as
/// `MIGRATE_PROGRESS_EVENT` until this resolves.
pub async fn migrate_postman_workspace(workspace_id: &str) -> Result<MigrateResult, EngineError> {
    let args = to_js(&Migrate { workspace_id }).map_err(unreachable)?;
    invoke_json("migrate_postman_workspace", args).await
}

/// A migration's progress, as `MigrationProgress`.
pub const MIGRATE_PROGRESS_EVENT: &str = "migrate-progress";
/// A batch of the log, as `LogBatch`, while `watch_log(true)` holds.
pub const LOG_LINES_EVENT: &str = "log-lines";
/// One reading of every process, as `ResourceSample`, once a second while watched.
pub const RESOURCE_SAMPLE_EVENT: &str = "resource-sample";

#[derive(Serialize)]
struct Watching {
    watching: bool,
}

pub async fn watch_log(watching: bool) -> Result<(), EngineError> {
    let args = to_js(&Watching { watching }).map_err(unreachable)?;
    invoke_json::<Option<()>>("watch_log", args).await.map(drop)
}

pub async fn watch_resources(watching: bool) -> Result<(), EngineError> {
    let args = to_js(&Watching { watching }).map_err(unreachable)?;
    invoke_json::<Option<()>>("watch_resources", args).await.map(drop)
}

pub async fn diagnostics() -> Result<DiagnosticsInfo, EngineError> {
    invoke_json("diagnostics", JsValue::UNDEFINED).await
}

pub async fn shared_proto_root() -> Result<SharedProtoRoot, EngineError> {
    invoke_json("shared_proto_root", JsValue::UNDEFINED).await
}

#[derive(Serialize)]
struct ProtoRoot<'a> {
    root: Option<&'a str>,
}

/// Stores the override (`None` for the default) and stops every engine, which read it at spawn.
pub async fn save_shared_proto_root(root: Option<&str>) -> Result<(), EngineError> {
    let args = to_js(&ProtoRoot { root }).map_err(unreachable)?;
    invoke_json::<Option<()>>("save_shared_proto_root", args)
        .await
        .map(drop)
}

pub async fn mcp_status() -> Result<McpStatus, EngineError> {
    invoke_json("mcp_status", JsValue::UNDEFINED).await
}

#[derive(Serialize)]
struct SaveMcp<'a> {
    settings: &'a McpSettings,
}

/// Stores `settings` and starts, stops or moves the server as they say; answers what it made of it.
pub async fn save_mcp_settings(settings: &McpSettings) -> Result<McpStatus, EngineError> {
    let args = to_js(&SaveMcp { settings }).map_err(unreachable)?;
    invoke_json("save_mcp_settings", args).await
}

/// A new token; every agent configured with the old one is refused from then on.
pub async fn regenerate_mcp_token() -> Result<McpStatus, EngineError> {
    invoke_json("regenerate_mcp_token", JsValue::UNDEFINED).await
}

/// What agents are doing now, as `McpLive`, whole each time it changes.
pub const MCP_LIVE_EVENT: &str = protocol::mcp::MCP_LIVE_EVENT;
/// An agent asking the window to do something, as `McpUiCall`; answered with `mcp_ui_answer`.
pub const MCP_UI_EVENT: &str = protocol::mcp::MCP_UI_EVENT;

pub async fn mcp_live() -> Result<McpLive, EngineError> {
    invoke_json("mcp_live", JsValue::UNDEFINED).await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct UiAnswer<'a> {
    request_id: u64,
    answer: &'a McpUiAnswer,
}

/// What the window made of an agent's request; the shell hands it to the waiting tool call.
pub async fn mcp_ui_answer(request_id: u64, answer: &McpUiAnswer) -> Result<(), EngineError> {
    let args = to_js(&UiAnswer { request_id, answer }).map_err(unreachable)?;
    invoke_json::<Option<()>>("mcp_ui_answer", args).await.map(drop)
}

/// The drafts agents keep for the attached workspace changed, as `ScratchList` (record 100).
pub const SCRATCH_EVENT: &str = protocol::scratch::SCRATCH_EVENT;

/// The drafts agents keep for the attached workspace.
pub async fn scratch_list() -> Result<ScratchList, EngineError> {
    invoke_json("scratch_list", JsValue::UNDEFINED).await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NodeArg<'a> {
    node_id: &'a str,
}

/// Throws a draft away; the collection's file, if there is one, is what is left.
pub async fn scratch_discard(node_id: &str) -> Result<(), EngineError> {
    let args = to_js(&NodeArg { node_id }).map_err(unreachable)?;
    invoke_json::<Option<()>>("scratch_discard", args).await.map(drop)
}

#[derive(Serialize)]
struct Text<'a> {
    text: &'a str,
}

/// A YAML draft parsed by the shell; `None` while it is not valid YAML.
pub async fn parse_draft(text: &str) -> Result<Option<serde_json::Value>, EngineError> {
    let args = to_js(&Text { text }).map_err(unreachable)?;
    invoke_json("parse_draft", args).await
}

/// A workspace's history changed, with its root as the payload.
pub const HISTORY_EVENT: &str = protocol::history::HISTORY_EVENT;

#[derive(Serialize)]
struct ListHistory<'a> {
    query: &'a HistoryQuery,
}

/// The rows `query` matches, newest first.
pub async fn history_list(query: &HistoryQuery) -> Result<Vec<HistoryRow>, EngineError> {
    let args = to_js(&ListHistory { query }).map_err(unreachable)?;
    invoke_json("history_list", args).await
}

#[derive(Serialize)]
struct HistoryId {
    id: i64,
}

/// One entry whole, but for its response body; `None` once it was deleted or pruned.
pub async fn history_entry(id: i64) -> Result<Option<HistoryEntry>, EngineError> {
    let args = to_js(&HistoryId { id }).map_err(unreachable)?;
    invoke_json("history_entry", args).await
}

#[derive(Serialize)]
struct ListFlowRuns<'a> {
    query: &'a FlowRunQuery,
}

/// A workspace's recorded flow runs, newest first (record 105).
pub async fn flow_runs(query: &FlowRunQuery) -> Result<Vec<FlowRunRow>, EngineError> {
    let args = to_js(&ListFlowRuns { query }).map_err(unreachable)?;
    invoke_json("flow_runs", args).await
}

/// One recorded flow run whole, to replay; `None` once it was deleted or pruned.
pub async fn flow_run(id: i64) -> Result<Option<FlowRunRecord>, EngineError> {
    let args = to_js(&HistoryId { id }).map_err(unreachable)?;
    invoke_json("flow_run", args).await
}

#[derive(Serialize)]
struct FlowRunPacket<'a> {
    root: &'a str,
    run: &'a str,
    packet: u64,
}

/// One packet of the flow run `run` names (its run id or its history number) as far as the
/// history kept it; `None` when it kept no such run or packet.
pub async fn flow_run_packet(root: &str, run: &str, packet: u64) -> Result<Option<FlowPacket>, EngineError> {
    let args = to_js(&FlowRunPacket { root, run, packet }).map_err(unreachable)?;
    invoke_json("flow_run_packet", args).await
}

#[derive(Serialize)]
struct HistoryBodyWindow {
    id: i64,
    offset: u64,
    length: Option<u64>,
}

/// A slice of an entry's stored response body, shaped as the engine's body windows are.
pub async fn history_body(id: i64, offset: u64, length: Option<u64>) -> Result<BodyWindow, EngineError> {
    let args = to_js(&HistoryBodyWindow { id, offset, length }).map_err(unreachable)?;
    invoke_json("history_body", args).await
}

#[derive(Serialize)]
struct HistoryBodySearch {
    id: i64,
    query: String,
    limit: Option<u64>,
}

/// Where `query` occurs in an entry's stored body, as the engine's body search answers.
pub async fn history_body_search(id: i64, query: String, limit: Option<u64>) -> Result<Vec<BodyMatch>, EngineError> {
    let args = to_js(&HistoryBodySearch { id, query, limit }).map_err(unreachable)?;
    invoke_json("history_body_search", args).await
}

/// An entry's stored body pretty-printed, as the engine's body format answers.
pub async fn history_body_format(id: i64) -> Result<String, EngineError> {
    let args = to_js(&HistoryId { id }).map_err(unreachable)?;
    invoke_json("history_body_format", args).await
}

pub async fn history_delete(id: i64) -> Result<(), EngineError> {
    let args = to_js(&HistoryId { id }).map_err(unreachable)?;
    invoke_json::<Option<()>>("history_delete", args).await.map(drop)
}

#[derive(Serialize)]
struct ClearHistory<'a> {
    root: Option<&'a str>,
}

/// Forgets one workspace's history, or every workspace's for `None`.
pub async fn history_clear(root: Option<&str>) -> Result<HistoryStatus, EngineError> {
    let args = to_js(&ClearHistory { root }).map_err(unreachable)?;
    invoke_json("history_clear", args).await
}

pub async fn history_status() -> Result<HistoryStatus, EngineError> {
    invoke_json("history_status", JsValue::UNDEFINED).await
}

/// The attached workspace's mock settings, and whether they were stored rather than defaulted:
/// a stored port is asked for again and moves when it is busy.
pub async fn mock_settings() -> Result<(MockSettings, bool), EngineError> {
    invoke_json("mock_settings", JsValue::UNDEFINED).await
}

#[derive(Serialize)]
struct MockCallId {
    id: u64,
    mock: Option<String>,
}

/// Keeps a received call as a new request's draft; the draft's node id, for its tab.
pub async fn mock_open_call(id: u64, mock: Option<String>) -> Result<String, EngineError> {
    let args = to_js(&MockCallId { id, mock }).map_err(unreachable)?;
    invoke_json("mock_open_call", args).await
}

#[derive(Serialize)]
struct SaveHistory<'a> {
    settings: &'a HistorySettings,
}

/// Stores `settings`; a lower limit prunes at once, so the answer is the status after it.
pub async fn save_history_settings(settings: &HistorySettings) -> Result<HistoryStatus, EngineError> {
    let args = to_js(&SaveHistory { settings }).map_err(unreachable)?;
    invoke_json("save_history_settings", args).await
}

/// Calls `handler` with the payload of every `event` the shell emits, for the page's lifetime.
pub async fn listen<T: DeserializeOwned + 'static>(
    event: &str,
    handler: impl FnMut(T) + 'static,
) -> Result<(), String> {
    let mut handler = handler;
    let closure = Closure::<dyn FnMut(JsValue)>::new(move |event: JsValue| {
        // JSON text for the same reason as `engine`: integers must read back as integers.
        let payload = js_sys::Reflect::get(&event, &JsValue::from_str("payload"))
            .and_then(|payload| js_sys::JSON::stringify(&payload))
            .ok()
            .and_then(|text| serde_json::from_str::<T>(&String::from(text)).ok());
        if let Some(payload) = payload {
            handler(payload);
        }
    });
    tauri_listen(event, &closure).await.map_err(describe)?;
    // The page never unlistens: the shell's events outlive every component.
    closure.forget();
    Ok(())
}

/// Calls `handler` with the id of every menu item the user picks, for the page's lifetime.
pub async fn on_menu(handler: impl FnMut(String) + 'static) -> Result<(), String> {
    listen(MENU_EVENT, handler).await
}

/// Serializes the way `JSON.stringify` would, so `None` reaches JavaScript as `null` — which the
/// stored preferences and the island's `setUnresolved` both expect — and not as `undefined`.
pub fn to_js(value: &impl Serialize) -> Result<JsValue, String> {
    value
        .serialize(&serde_wasm_bindgen::Serializer::json_compatible())
        .map_err(|error| error.to_string())
}

fn describe(error: JsValue) -> String {
    error.as_string().unwrap_or_else(|| format!("{error:?}"))
}
