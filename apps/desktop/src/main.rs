//! The preman desktop shell (ADR-002, ADR-014): one Tauri 2 window around the Dioxus page.
//!
//! Holds no workspace state. It owns the window's chrome, the menu, the app data file, the log, and
//! one engine process per open workspace (`hosts.rs`); the page owns everything drawn inside the
//! window. Started as `preman --engine-host <root>` the same binary is that engine process instead
//! (`engine_host.rs`).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod cli;
mod code_mock;
mod code_mock_shell;
mod diagnostics;
mod dialogs;
mod editor;
mod engine;
mod engine_host;
mod flows;
mod hosts;
mod lifecycle;
mod live;
mod mcp;
mod menu;
mod migration;
mod mock;
mod protos;
mod reports;
mod resources;
mod run_live;
mod runs;
mod scratch;
mod store;
#[cfg(target_os = "macos")]
#[expect(
    unsafe_code,
    reason = "ADR-029: AppKit's window buttons have no safe binding to move them"
)]
mod traffic_lights;
mod update;
mod updates;
mod window;
mod workspace;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use appearance::preferences::Preferences;
use preman_runner::BodyStore;
use protocol::history::{HISTORY_EVENT, HistoryEntry, HistoryQuery, HistoryRow, HistorySettings, HistoryStatus};
use protocol::mcp::{MCP_BRIDGE_FLAG, McpLive, McpSettings, McpStatus, McpUiAnswer};
use protocol::mock::{MockSettings, MockState, mock_preview, mock_summary};
use protocol::scratch::{ScratchItem, ScratchList};
use protocol::session::{
    CreateWorkspaceResult, DiagnosticsInfo, HostFailure, Layout, SessionSnapshot, WorkspaceHandle,
};
use protocol::{
    DialogAnswer, DialogAsk, EngineCall, EngineError, EnginePush, EngineRequest, EngineResponse, GitStatus, Intent,
    RunAcknowledgement,
};
use serde_json::value::RawValue;
use tauri::ipc::Response;
use tauri::{AppHandle, Emitter, Manager, RunEvent, Runtime, State, WindowEvent};

use crate::diagnostics::{Diagnostics, LOG_TAIL_LINES, Level, LogRecord};
use crate::engine::{Engine, SampleFlows};
use crate::engine_host::{ENGINE_HOST_FLAG, HostCall};
use crate::hosts::{HostEvent, Hosts, Reply};
use crate::lifecycle::{Instance, NOT_A_WORKSPACE_MESSAGE, REFUSED_LAUNCH_PREFIX};
use crate::runs::{Post, Runs};
use crate::scratch::Scratch;
use crate::store::{Store, WindowBounds};
use crate::updates::AppUpdater;
use crate::workspace::Workspace;
use preman_history::{History, Origin};

/// If the page never says it painted — a wasm that failed to load — the window still appears,
/// showing the background colour and whatever the page did manage, rather than nothing at all.
const SHOW_FALLBACK: Duration = Duration::from_secs(3);
const STARTUP_LABEL: &str = "preman: first frame ";
const SHELL_PANIC_LABEL: &str = "panic in the main process: ";
/// The workspace the window now shows (`String`, or `null` for none): the page resumes it.
const WORKSPACE_EVENT: &str = "workspace";
/// `onHostFailure`: an engine that stopped, as the banner shows it.
const HOST_FAILURE_EVENT: &str = "host-failure";
/// The id of the stop a workspace close sends its mock server; nobody reads the answer.
const MOCK_STOP_ID: u64 = 1;
/// `logLines`: the streamed log's batches.
const LOG_LINES_EVENT: &str = "log-lines";
const SHARED_PROTO_ROOT_ENV: &str = "PREMAN_SHARED_PROTO_ROOT";
/// A moved id that is a flow's file, not a folder of flows.
const FLOW_FILE_SUFFIX: &str = ".flow";

struct Shell {
    store: Store,
    diagnostics: Arc<Diagnostics>,
    hosts: Hosts,
    /// The workspace the window talks to: `main.ts`'s `attached`. Its engine's pushes reach the
    /// page; another's are dropped.
    attached: Mutex<Option<String>>,
    /// Where the window was last, kept as it moves and written when it closes.
    bounds: Mutex<Option<WindowBounds>>,
    started: Instant,
    shown: AtomicBool,
    /// The View menu's zoom level, as Chromium counts it: 0 is actual size.
    zoom: Mutex<f64>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shell {
    fn note(&self, level: Level, line: &str) {
        self.diagnostics.write(level, line);
    }

    fn attached(&self) -> Option<String> {
        lock(&self.attached).clone()
    }

    /// `openWorkspace`: the previous workspace's engine released, `root` reopened next launch and
    /// first in the list, its engine open, and the window talking to it.
    fn open_workspace(&self, root: &str) {
        let previous = self.store.read().active_root;
        if let Some(previous) = previous.filter(|previous| previous != root) {
            self.hosts.release(&previous);
        }
        if let Err(error) = self.store.opened(root) {
            self.note(Level::Error, &format!("the workspace could not be recorded: {error}"));
        }
        self.hosts.open(root);
        *lock(&self.attached) = Some(root.to_owned());
    }

    fn save_bounds(&self) {
        if let Some(bounds) = *lock(&self.bounds)
            && let Err(error) = self.store.save_window(bounds)
        {
            self.note(Level::Error, &format!("the window bounds could not be saved: {error}"));
        }
    }
}

fn show<R: Runtime>(app: &AppHandle<R>, shell: &Shell) {
    if shell.shown.swap(true, Ordering::SeqCst) {
        return;
    }
    if let Some(window) = app.get_webview_window(window::MAIN_LABEL) {
        let _ = window.show();
        let _ = window.set_focus();
    }
    eprintln!("{STARTUP_LABEL}{} ms after launch", shell.started.elapsed().as_millis());
}

/// `refuseLaunch`: said, and shown, never thrown: nothing waits on an open-file for an answer.
fn refuse<R: Runtime>(app: &AppHandle<R>, root: &Path) {
    let root = root.to_string_lossy();
    app.state::<Shell>()
        .note(Level::Warn, &format!("{REFUSED_LAUNCH_PREFIX}{root}"));
    dialogs::warn(
        app,
        &app.state::<dialogs::Queued>(),
        NOT_A_WORKSPACE_MESSAGE,
        &lifecycle::not_a_workspace_detail(&root),
    );
}

/// `showWorkspace`: a folder from Finder, the dock or a second launch, on screen. The window is
/// made again if it was closed, and switched if it shows another workspace.
fn show_workspace<R: Runtime>(app: &AppHandle<R>, root: &Path) {
    if !lifecycle::looks_like_workspace(root) {
        refuse(app, root);
        return;
    }
    let shell = app.state::<Shell>();
    let root = root.to_string_lossy().into_owned();
    if shell.attached().as_deref() != Some(root.as_str()) {
        shell.open_workspace(&root);
        let _ = app.emit(WORKSPACE_EVENT, Some(&root));
    }
    focus(app);
}

/// The window, made again when none is open, brought forward.
fn focus<R: Runtime>(app: &AppHandle<R>) {
    match app.get_webview_window(window::MAIN_LABEL) {
        Some(window) => {
            let _ = window.unminimize();
            let _ = window.show();
            let _ = window.set_focus();
        }
        None => {
            if let Err(error) = create_window(app) {
                app.state::<Shell>()
                    .note(Level::Error, &format!("the window could not be made: {error}"));
            }
        }
    }
}

fn create_window<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    let shell = app.state::<Shell>();
    shell.shown.store(false, Ordering::SeqCst);
    let state = shell.store.read();
    let window = window::create(app, &shell.store.preferences(), &shell.store.layout(), state.window)?;
    *lock(&shell.bounds) = window::bounds(&window);
    let handle = app.clone();
    window.on_window_event(move |event| match event {
        WindowEvent::Moved(_) | WindowEvent::Resized(_) => {
            if let Some(window) = handle.get_webview_window(window::MAIN_LABEL)
                && let Some(bounds) = window::bounds(&window)
                // A minimised or full-screen window is not where it should reopen.
                && !window.is_minimized().unwrap_or(false)
                && !window.is_fullscreen().unwrap_or(false)
            {
                *lock(&handle.state::<Shell>().bounds) = Some(bounds);
            }
        }
        WindowEvent::CloseRequested { .. } => handle.state::<Shell>().save_bounds(),
        // `updater.stop()` on `closed`: no check runs for a window that is not there to show it.
        WindowEvent::Destroyed => {
            if let Some(updater) = handle.try_state::<AppUpdater>() {
                updater.stop();
            }
        }
        _ => {}
    });
    let handle = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(SHOW_FALLBACK);
        show(&handle, &handle.state::<Shell>());
    });
    Ok(())
}

#[tauri::command]
fn save_preferences(app: AppHandle, shell: State<'_, Shell>, preferences: Preferences) -> Result<(), String> {
    window::apply_chrome(&app, &preferences).map_err(|error| error.to_string())?;
    shell
        .store
        .save_preferences(&preferences)
        .map_err(|error| error.to_string())
}

/// Where the dividers were left, for the next launch's first frame.
#[tauri::command]
fn save_layout(shell: State<'_, Shell>, layout: Layout) -> Result<(), String> {
    shell.store.save_layout(&layout).map_err(|error| error.to_string())
}

/// What went wrong in the page, in the log: a webview's console is not somewhere anyone looks,
/// and an uncaught error there is otherwise silent.
#[tauri::command]
fn page_error(shell: State<'_, Shell>, message: String) {
    shell.note(Level::Error, &format!("the page reported: {message}"));
}

/// The page has rendered its first frame: Electron's `ready-to-show`.
#[tauri::command]
fn page_ready(app: AppHandle, shell: State<'_, Shell>, updater: State<'_, AppUpdater>) {
    show(&app, &shell);
    updates::start(&updater, &shell);
}

fn degraded(app: &AppHandle, shell: &Shell, error: protocol::EngineError) -> Response {
    let message = std::iter::once(error.message)
        .chain(error.details)
        .collect::<Vec<_>>()
        .join("\n");
    shell.note(Level::Warn, &message);
    let _ = app.emit(engine::PUSH_EVENT, EnginePush::Degraded { message });
    Response::new(b"null".to_vec())
}

/// The open workspace's catalog as JSON bytes (`null` with none): the page parses them in wasm,
/// which costs a fraction of reading five thousand nodes back out of JavaScript objects.
///
/// A workspace that does not open answers `null` and says why as a `degraded` push, which the
/// page shows as a banner.
///
/// This and the other engine commands are `async`: Tauri runs them off the main thread, and each
/// waits on the workspace's engine process (`hosts.rs`), which answers each call on its own
/// thread. What must stay in order is kept in order where it is decided: the host's lock orders
/// its pushes, and the page sends its intents one at a time (`bridge::intent`).
#[tauri::command(async)]
fn catalog(app: AppHandle, shell: State<'_, Shell>, workspace: State<'_, Workspace>) -> Response {
    let Some(root) = shell.attached() else {
        return Response::new(workspace.catalog_bytes());
    };
    match shell.hosts.call(&root, HostCall::Catalog) {
        Some(Reply::Catalog(bytes)) => Response::new(bytes),
        Some(Reply::CatalogError(error)) => degraded(&app, &shell, error),
        Some(Reply::Json(_)) | None => degraded(&app, &shell, hosts::stopped()),
    }
}

#[tauri::command(async)]
fn git_status(shell: State<'_, Shell>, workspace: State<'_, Workspace>) -> Option<GitStatus> {
    let Some(root) = shell.attached() else {
        return workspace.git_status();
    };
    match shell.hosts.call(&root, HostCall::GitStatus) {
        Some(Reply::Json(json)) => serde_json::from_str(&json).ok().flatten(),
        _ => None,
    }
}

fn raw<T: serde::Serialize>(value: &T) -> Box<RawValue> {
    serde_json::value::to_raw_value(value).unwrap_or_else(|_| RawValue::NULL.to_owned())
}

fn engine_reply(reply: Option<Reply>, id: u64) -> Box<RawValue> {
    match reply {
        Some(Reply::Json(json)) => {
            RawValue::from_string(json).unwrap_or_else(|_| raw(&EngineResponse::err(id, hosts::stopped())))
        }
        _ => raw(&EngineResponse::err(id, hosts::stopped())),
    }
}

/// Something only an engine can do: run, save, write a file. The real engine answers a save with
/// the re-read document and an apply with the last change's result; the stub answers nothing. A
/// send starts a run through the run seam, whose events arrive as `engine-push`. Every intent is
/// recorded either way.
#[tauri::command(async)]
fn intent(
    app: AppHandle,
    shell: State<'_, Shell>,
    workspace: State<'_, Workspace>,
    runs: State<'_, Arc<Runs>>,
    scratch: State<'_, Arc<Scratch>>,
    history: State<'_, Arc<History>>,
    intent: Intent,
) -> Option<Box<RawValue>> {
    workspace.record(intent.clone());
    let applies = matches!(intent, Intent::Apply { .. });
    if let Some(root) = shell.attached() {
        let saved_draft = match &intent {
            Intent::Save { node_id, .. } => scratch.get(&root, node_id),
            _ => None,
        };
        if let Some(item) = &saved_draft
            && let Err(error) = scratch::promote(&shell.hosts, &root, item)
        {
            return Some(raw(&EngineResponse::err(0, error)));
        }
        let reply = shell.hosts.call(&root, HostCall::Intent { intent });
        if let Some(item) = saved_draft
            && matches!(
                &reply,
                Some(Reply::Json(json))
                    if matches!(serde_json::from_str::<EngineResponse>(json), Ok(EngineResponse::Ok { .. }))
            )
        {
            let _ = scratch.remove(&root, &item.node_id);
            scratch::changed(&app, &root);
        }
        if applies && let Some(Reply::Json(json)) = &reply {
            follow_moved_flows(&history, &root, json);
        }
        return match reply {
            Some(Reply::Json(json)) => RawValue::from_string(json).ok().filter(|json| json.get() != "null"),
            _ => Some(raw(&EngineResponse::err(0, hosts::stopped()))),
        };
    }
    match &intent {
        Intent::Send {
            node_id,
            environment,
            draft,
            interactive,
        } => {
            let mut args = protocol::RunArgs::new(node_id.clone());
            args.environment.clone_from(environment);
            args.draft.clone_from(draft);
            args.interactive = *interactive;
            runs.start(args, sample_node(&workspace, node_id));
        }
        Intent::Cancel { run_id } => runs.cancel(run_id),
        _ => {}
    }
    None
}

/// A rename or a move gave flow files new paths: their recorded runs follow them (decision 116).
fn follow_moved_flows(history: &History, root: &str, reply: &str) {
    let Ok(EngineResponse::Ok { data, .. }) = serde_json::from_str::<EngineResponse>(reply) else {
        return;
    };
    let Ok(result) = serde_json::from_value::<protocol::MutateResult>(data) else {
        return;
    };
    let flows = result
        .moved
        .into_iter()
        .filter(|moved| moved.from.ends_with(FLOW_FILE_SUFFIX))
        .map(|moved| (moved.from, moved.to))
        .collect();
    history.move_flow_runs(root, flows);
}

fn sample_node(workspace: &Workspace, node_id: &str) -> Option<protocol::CatalogNode> {
    workspace.with_catalog(|catalog| {
        catalog.and_then(|catalog| catalog.nodes.iter().find(|node| node.id == node_id).cloned())
    })
}

/// What the page asks an engine and waits for: a document, a window of a body. Electron's
/// `EngineRequest`, answered by the workspace's engine process, or by the stub for a sample.
///
/// `run` and `cancel` are the runner's: Electron's host answers `run` with the run id and streams
/// the rest, so both go to the run seam, as a Send intent does.
#[tauri::command(async)]
// Tauri hands each managed state over as its own argument.
#[allow(clippy::too_many_arguments)]
fn engine(
    shell: State<'_, Shell>,
    history: State<'_, Arc<History>>,
    workspace: State<'_, Workspace>,
    engine: State<'_, Arc<Engine>>,
    runs: State<'_, Arc<Runs>>,
    flows: State<'_, Arc<SampleFlows>>,
    scratch: State<'_, Arc<Scratch>>,
    request: EngineRequest,
) -> Box<RawValue> {
    if let Some(root) = shell.attached() {
        let id = request.id;
        // A request an agent drafted has no file yet: its tab reads the draft (record 100). An
        // edit of a file reads the file, and the page lays the draft over it as unsaved text.
        if let EngineCall::ReadNode { node_id } = &request.call
            && let Some(item) = scratch.get(&root, node_id).filter(ScratchItem::is_new)
        {
            return raw(&match scratch::document(&root, &item) {
                Ok(document) => EngineResponse::ok(id, &document),
                Err(error) => EngineResponse::err(id, live::engine_error(error)),
            });
        }
        if let EngineCall::MockStart { settings, .. } = &request.call
            && let Err(error) = shell.store.save_mock_settings(&root, settings)
        {
            shell.note(Level::Error, &format!("the mock settings could not be saved: {error}"));
        }
        let history: &History = &history;
        return engine_reply(code_mock_call(&shell, Some(history), &root, request), id);
    }
    if let Some(answer) = sample_mock(&request.call) {
        return raw(&match answer {
            Ok(data) => EngineResponse::ok(request.id, &data),
            Err(error) => EngineResponse::err(request.id, error),
        });
    }
    match &request.call {
        EngineCall::Run { args } => {
            let run_id = runs.start(args.clone(), sample_node(&workspace, &args.node_id));
            return raw(&EngineResponse::ok(request.id, &RunAcknowledgement { run_id }));
        }
        EngineCall::Cancel { run_id } => {
            runs.cancel(run_id);
            return raw(&EngineResponse::ok(request.id, &serde_json::Value::Null));
        }
        EngineCall::StreamSend { run_id, message } => {
            return raw(&match runs.send(run_id, message.clone()) {
                Ok(()) => EngineResponse::ok(request.id, &serde_json::Value::Null),
                Err(error) => EngineResponse::err(request.id, error),
            });
        }
        EngineCall::StreamClose { run_id } => {
            return raw(&match runs.close(run_id) {
                Ok(()) => EngineResponse::ok(request.id, &serde_json::Value::Null),
                Err(error) => EngineResponse::err(request.id, error),
            });
        }
        EngineCall::FlowRun { args } => {
            return raw(&match flows.start(args) {
                Ok(run_id) => EngineResponse::ok(request.id, &RunAcknowledgement { run_id }),
                Err(error) => EngineResponse::err(request.id, error),
            });
        }
        EngineCall::FlowCancel { run_id } => {
            flows.cancel(run_id);
            return raw(&EngineResponse::ok(request.id, &serde_json::Value::Null));
        }
        _ => {}
    }
    let git = workspace.git_status();
    raw(&workspace.with_catalog(|catalog| engine.answer(catalog, git, request)))
}

/// An engine call on `root`'s host, with what the shell adds to a code mock's (record 126).
pub(crate) fn code_mock_call(
    shell: &Shell,
    history: Option<&History>,
    root: &str,
    mut request: EngineRequest,
) -> Option<Reply> {
    if let Err(error) = code_mock_shell::prepare(&shell.store, history, root, &mut request.call) {
        shell.note(Level::Error, &error);
    }
    let call = request.call.clone();
    let reply = shell.hosts.call(root, HostCall::Engine { request });
    code_mock_shell::settle(history, root, &call, reply)
}

/// A native picker, or for a report the save sheet and the write (`dialogs.rs`).
#[tauri::command(async)]
fn dialog(app: AppHandle, queued: State<'_, dialogs::Queued>, ask: DialogAsk) -> Result<DialogAnswer, String> {
    dialogs::answer(&app, &queued, &ask)
}

/// `listWorkspaces`: the registered workspaces, newest first.
#[tauri::command]
fn list_workspaces(shell: State<'_, Shell>) -> Vec<WorkspaceHandle> {
    shell.store.handles()
}

/// `pickWorkspace`: a directory from the picker, or `None` when cancelled or not a workspace
/// (which is said in a message box, as Electron does).
#[tauri::command(async)]
fn pick_workspace(app: AppHandle, queued: State<'_, dialogs::Queued>) -> Result<Option<String>, String> {
    let picked = dialogs::answer(&app, &queued, &DialogAsk::Workspace)?;
    let Some(root) = picked.into_iter().next() else {
        return Ok(None);
    };
    if !lifecycle::looks_like_workspace(Path::new(&root)) {
        dialogs::warn(
            &app,
            &queued,
            NOT_A_WORKSPACE_MESSAGE,
            &lifecycle::not_a_workspace_detail(&root),
        );
        return Ok(None);
    }
    Ok(Some(root))
}

/// `openWorkspace`: the window switches to `root`; the page resumes it on the `workspace` event.
#[tauri::command]
fn open_workspace(app: AppHandle, shell: State<'_, Shell>, root: String) {
    shell.open_workspace(&root);
    let _ = app.emit(WORKSPACE_EVENT, Some(&root));
}

/// `readReopening`: the workspace the window shows, which at launch is the one being reopened.
#[tauri::command]
fn reopening(shell: State<'_, Shell>) -> Option<String> {
    shell.attached()
}

#[tauri::command(async)]
fn create_workspace(app: AppHandle, name: String) -> Result<CreateWorkspaceResult, String> {
    let home = app.path().home_dir().map_err(|error| error.to_string())?;
    Ok(lifecycle::create_workspace(&home, &name))
}

/// `forgetWorkspace`: off the list; its engine released.
#[tauri::command]
fn forget_workspace(shell: State<'_, Shell>, history: State<'_, Arc<History>>, root: String) -> Result<(), String> {
    // Closing a workspace stops its mocks (decision 16); the host then goes as any other.
    for mock in shell.hosts.pins(&root) {
        let call = if mock == hosts::EXAMPLE_MOCK {
            EngineCall::MockStop
        } else {
            EngineCall::CodeMockStop { mock }
        };
        let _ = shell.hosts.call(
            &root,
            HostCall::Engine {
                request: EngineRequest { id: MOCK_STOP_ID, call },
            },
        );
    }
    shell.hosts.release(&root);
    shell.store.forget(&root).map_err(|error| error.to_string())?;
    history.clear(Some(&root))
}

/// `listPostmanWorkspaces`: what the signed-in Postman Desktop can see.
#[tauri::command]
async fn list_postman_workspaces() -> protocol::CloudWorkspaceList {
    migration::list().await
}

/// `migratePostmanWorkspace`: a destination from the sheet, then the migration, its steps pushed
/// as `migrate-progress`. The page opens the migrated workspace itself.
#[tauri::command]
async fn migrate_postman_workspace(app: AppHandle, workspace_id: String) -> protocol::MigrateResult {
    let asking = app.clone();
    let picked = tauri::async_runtime::spawn_blocking(move || {
        dialogs::migrate_destination(&asking, &asking.state::<dialogs::Queued>())
    })
    .await
    .ok()
    .flatten();
    let Some(target) = picked else {
        return protocol::MigrateResult::Cancelled;
    };
    let pushing = app.clone();
    let on_progress = Box::new(move |progress| {
        let _ = pushing.emit(migration::PROGRESS_EVENT, migration::progress_push(progress));
    });
    let result = migration::migrate(workspace_id, target, on_progress).await;
    if let protocol::MigrateResult::Failed { message, .. } = &result {
        app.state::<Shell>()
            .note(Level::Warn, &format!("the Postman migration failed: {message}"));
    }
    result
}

#[tauri::command]
fn reveal_in_file_manager(
    #[cfg_attr(not(feature = "e2e"), expect(unused_variables))] app: AppHandle,
    target: String,
) -> Result<(), String> {
    #[cfg(feature = "e2e")]
    if let Some(launches) = app.try_state::<E2eLaunches>() {
        launches.record(E2eLaunches::REVEAL, &target);
        return Ok(());
    }
    lifecycle::reveal_in_file_manager(Path::new(&target)).map_err(|error| error.to_string())
}

/// The editor `open_file` takes to a line, by name; none when a file opens in its default app, at
/// its top. The page promises a line only when there is one to take it there.
#[tauri::command]
async fn line_editor(#[cfg_attr(not(feature = "e2e"), expect(unused_variables))] app: AppHandle) -> Option<String> {
    #[cfg(feature = "e2e")]
    if let Some(editor) = app.try_state::<E2eEditor>() {
        return lock(&editor.0).clone();
    }
    tauri::async_runtime::spawn_blocking(|| editor::here().map(|found| found.name.to_owned()))
        .await
        .ok()
        .flatten()
}

/// `target` at `line` and `column` in the user's editor when one takes a line (`editor.rs`), and in
/// its default app otherwise, or when that editor would not start. Async, so the wait for macOS
/// `open` to find a handler is not on the main thread.
#[tauri::command]
async fn open_file(app: AppHandle, target: String, line: Option<u32>, column: Option<u32>) -> Result<(), String> {
    #[cfg(feature = "e2e")]
    if let Some(launches) = app.try_state::<E2eLaunches>() {
        let editor = app.try_state::<E2eEditor>().and_then(|editor| lock(&editor.0).clone());
        let opened = match (editor, line) {
            (Some(_), Some(line)) => match column {
                Some(column) => format!("{target}:{line}:{column}"),
                None => format!("{target}:{line}"),
            },
            _ => target,
        };
        launches.record(E2eLaunches::OPEN, &opened);
        return Ok(());
    }
    let opened = tauri::async_runtime::spawn_blocking(move || {
        let path = Path::new(&target);
        let at_line = line.and_then(|line| editor::here().map(|found| (found, line)));
        let refused = match at_line {
            Some((found, line)) => match found.open_at(path, line, column) {
                Ok(command) => {
                    return Ok(Some((
                        Level::Info,
                        format!("opened {target} in {}: {command}", found.name),
                    )));
                }
                Err(error) => format!("{} did not start for {target}: {error}", found.name),
            },
            None => return lifecycle::open_in_default_app(path).map(|()| None),
        };
        lifecycle::open_in_default_app(path)
            .map(|()| Some((Level::Warn, format!("{refused}; opened it in its default app"))))
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(|error| error.to_string())?;
    if let Some((level, note)) = opened {
        app.state::<Shell>().note(level, &note);
    }
    Ok(())
}

#[tauri::command]
fn read_session(shell: State<'_, Shell>, root: String) -> SessionSnapshot {
    shell.store.session_for(&root).unwrap_or_else(|error| {
        shell.note(
            Level::Error,
            &format!("the session for {root} could not be read: {error}"),
        );
        SessionSnapshot::default()
    })
}

#[tauri::command]
fn save_session(shell: State<'_, Shell>, root: String, snapshot: SessionSnapshot) -> Result<(), String> {
    shell
        .store
        .save_session(&root, snapshot)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn diagnostics(app: AppHandle, shell: State<'_, Shell>) -> DiagnosticsInfo {
    DiagnosticsInfo {
        log_file: shell.diagnostics.log_file().to_string_lossy().into_owned(),
        directory: shell.diagnostics.directory().to_string_lossy().into_owned(),
        app_version: app.package_info().version.to_string(),
        tauri_version: tauri::VERSION.to_owned(),
        webview_version: tauri::webview_version().unwrap_or_default(),
    }
}

/// `watchLog`: the Diagnostics tab's stream switch; batches arrive as `log-lines`.
#[tauri::command]
fn watch_log(shell: State<'_, Shell>, watching: bool) {
    shell.diagnostics.watch_log(watching);
}

/// The log's last lines, for the Settings pane's Diagnostics tab.
#[tauri::command(async)]
fn read_log(shell: State<'_, Shell>) -> Vec<LogRecord> {
    shell.diagnostics.read_tail(LOG_TAIL_LINES)
}

/// The Protos tab's shared proto root: what this machine chose, and the default.
#[tauri::command]
fn shared_proto_root(shell: State<'_, Shell>) -> protocol::session::SharedProtoRoot {
    protocol::session::SharedProtoRoot {
        configured: shell.store.shared_proto_root(),
        default_root: preman_workspace::links::DEFAULT_SHARED_PROTO_ROOT.to_owned(),
    }
}

/// `savePreferences` with a moved `sharedProtoRoot`: an engine reads the root from its
/// environment, fixed at spawn, so the running ones are closed; the page then reopens its
/// workspace, which spawns the one it needs with the new value.
#[tauri::command]
fn save_shared_proto_root(shell: State<'_, Shell>, root: Option<String>) -> Result<(), String> {
    let root = root.map(|root| root.trim().to_owned()).filter(|root| !root.is_empty());
    if shell.store.shared_proto_root() == root {
        return Ok(());
    }
    shell
        .store
        .save_shared_proto_root(root.as_deref())
        .map_err(|error| error.to_string())?;
    shell.hosts.set_env(SHARED_PROTO_ROOT_ENV, root);
    shell.hosts.close_all();
    Ok(())
}

/// The MCP tab's view (record 092).
#[tauri::command]
fn mcp_status(mcp: State<'_, mcp::Mcp>, history: State<'_, Arc<History>>) -> McpStatus {
    McpStatus {
        settings: mcp.settings(),
        state: mcp.state(),
        token: mcp.token(),
        bridge_program: std::env::current_exe()
            .map(|exe| exe.display().to_string())
            .unwrap_or_default(),
        activity: history.recent_activity(SHOWN_ACTIVITY),
    }
}

/// Saved first, so the choice survives a port that cannot be opened; the tab reads the state
/// it ended in from [`mcp_status`].
#[tauri::command]
fn save_mcp_settings(
    shell: State<'_, Shell>,
    mcp: State<'_, mcp::Mcp>,
    history: State<'_, Arc<History>>,
    settings: McpSettings,
) -> Result<McpStatus, String> {
    shell
        .store
        .save_mcp_settings(&settings)
        .map_err(|error| error.to_string())?;
    mcp.apply(settings);
    Ok(mcp_status(mcp, history))
}

/// The chip's and the Agents section's first view; later ones arrive on `mcp-live` (record 099).
#[tauri::command]
fn mcp_live(mcp: State<'_, mcp::Mcp>) -> McpLive {
    mcp.live()
}

/// The drafts agents left in the window's workspace (record 100); later ones arrive on
/// `scratch`.
#[tauri::command]
fn scratch_list(shell: State<'_, Shell>, scratch: State<'_, Arc<Scratch>>) -> ScratchList {
    let root = shell.attached().unwrap_or_default();
    ScratchList {
        items: if root.is_empty() {
            Vec::new()
        } else {
            scratch.list(&root)
        },
        root,
    }
}

/// The mock settings the window's workspace last started with, or the defaults (decision 12).
#[tauri::command]
fn mock_settings(shell: State<'_, Shell>) -> (MockSettings, bool) {
    match shell.attached().and_then(|root| shell.store.mock_settings(&root)) {
        Some(settings) => (settings, true),
        None => (MockSettings::default(), false),
    }
}

/// "Open as request" (decision 23): a received call kept as a new request's draft; the draft's id,
/// for the window to open its tab.
#[tauri::command]
fn mock_open_call(
    app: AppHandle,
    shell: State<'_, Shell>,
    scratch: State<'_, Arc<Scratch>>,
    id: u64,
    mock: Option<String>,
) -> Result<String, EngineError> {
    let Some(root) = shell.attached() else {
        return Err(EngineError {
            message: "open a workspace to keep a call as a request".to_owned(),
            details: Vec::new(),
            exit_code: 1,
        });
    };
    let node_id = scratch::open_received(&shell.hosts, &scratch, &root, mock, id)?;
    scratch::changed(&app, &root);
    Ok(node_id)
}

/// The user threw a draft away: a new request's row goes, an edited one's tab shows its file.
#[tauri::command]
fn scratch_discard(
    app: AppHandle,
    shell: State<'_, Shell>,
    scratch: State<'_, Arc<Scratch>>,
    node_id: String,
) -> Result<(), String> {
    let Some(root) = shell.attached() else {
        return Ok(());
    };
    scratch.remove(&root, &node_id).map_err(|error| error.to_string())?;
    scratch::changed(&app, &root);
    Ok(())
}

/// A YAML draft as the form panes read it; `None` while it is not valid YAML. The page has no YAML
/// parser of its own, and a draft typed or written by an agent must show in the fields too.
#[tauri::command]
fn parse_draft(text: String) -> Option<serde_json::Value> {
    preman_api::host::parsed(&text).ok()
}

/// The page's answer to a window tool's request.
#[tauri::command]
fn mcp_ui_answer(replies: State<'_, Arc<mcp::ui::UiReplies>>, request_id: u64, answer: McpUiAnswer) {
    replies.answer(request_id, answer);
}

/// A new token; every agent holding the old one is refused from its next request.
#[tauri::command]
fn regenerate_mcp_token(
    shell: State<'_, Shell>,
    mcp: State<'_, mcp::Mcp>,
    history: State<'_, Arc<History>>,
) -> Result<McpStatus, String> {
    let token = mcp::new_token();
    shell.store.save_mcp_token(&token).map_err(|error| error.to_string())?;
    mcp.set_token(token);
    Ok(mcp_status(mcp, history))
}

fn history_status_of(shell: &Shell, history: &History) -> HistoryStatus {
    let handles = shell.store.handles();
    history.status(|root| {
        handles
            .iter()
            .find(|handle| handle.root == root)
            .map_or_else(|| basename(root), |handle| handle.name.clone())
    })
}

fn basename(root: &str) -> String {
    Path::new(root)
        .file_name()
        .map_or_else(|| root.to_owned(), |name| name.to_string_lossy().into_owned())
}

/// A workspace's timeline, newest first (record 095).
#[tauri::command(async)]
fn history_list(history: State<'_, Arc<History>>, query: HistoryQuery) -> Result<Vec<HistoryRow>, String> {
    history.list(&query)
}

#[tauri::command(async)]
fn history_entry(history: State<'_, Arc<History>>, id: i64) -> Result<Option<HistoryEntry>, String> {
    history.entry(id)
}

/// A workspace's flow runs, newest first; one still running has no exit code (record 105).
#[tauri::command(async)]
fn flow_runs(
    history: State<'_, Arc<History>>,
    query: protocol::history::FlowRunQuery,
) -> Result<Vec<protocol::history::FlowRunRow>, String> {
    history.flow_runs(&query)
}

/// One flow run whole, to replay on the canvas: its row, its kept events in order, its packets.
#[tauri::command(async)]
fn flow_run(history: State<'_, Arc<History>>, id: i64) -> Result<Option<protocol::history::FlowRunRecord>, String> {
    history.flow_run(id)
}

/// One packet of the flow run `run` names in `root` (its run id or its history number), as far as
/// the history kept it: what the canvas reads when the body store no longer holds the packet.
#[tauri::command(async)]
fn flow_run_packet(
    history: State<'_, Arc<History>>,
    root: String,
    run: String,
    packet: u64,
) -> Result<Option<protocol::history::FlowPacket>, String> {
    history.flow_packet(&root, &run, packet)
}

/// A flow run's kept events after `after` (every one when absent).
#[tauri::command(async)]
fn flow_run_events(
    history: State<'_, Arc<History>>,
    id: i64,
    after: Option<u64>,
) -> Result<Vec<protocol::flow::FlowEnvelope>, String> {
    history.flow_events(id, after)
}

#[tauri::command(async)]
fn flow_run_delete(app: AppHandle, history: State<'_, Arc<History>>, id: i64) -> Result<(), String> {
    if let Some(root) = history.delete_flow_run(id)? {
        let _ = app.emit(HISTORY_EVENT, Some(root));
    }
    Ok(())
}

/// A window of an entry's kept body, shaped as the engine's.
#[tauri::command(async)]
fn history_body(
    history: State<'_, Arc<History>>,
    id: i64,
    offset: u64,
    length: Option<u64>,
) -> Result<protocol::BodyWindow, String> {
    history.window(id, offset, length.unwrap_or(protocol::BODY_WINDOW_BYTES))
}

#[tauri::command(async)]
fn history_body_search(
    history: State<'_, Arc<History>>,
    id: i64,
    query: String,
    limit: Option<u64>,
) -> Result<Vec<protocol::BodyMatch>, String> {
    history.search(id, &query, limit)
}

#[tauri::command(async)]
fn history_body_format(history: State<'_, Arc<History>>, id: i64) -> Result<String, String> {
    history.format(id)
}

#[tauri::command(async)]
fn history_delete(app: AppHandle, history: State<'_, Arc<History>>, id: i64) -> Result<(), String> {
    if let Some(root) = history.delete(id)? {
        let _ = app.emit(HISTORY_EVENT, Some(root));
    }
    Ok(())
}

/// One workspace's history, or everything when `root` is absent.
#[tauri::command(async)]
fn history_clear(
    app: AppHandle,
    shell: State<'_, Shell>,
    history: State<'_, Arc<History>>,
    root: Option<String>,
) -> Result<HistoryStatus, String> {
    history.clear(root.as_deref())?;
    let _ = app.emit(HISTORY_EVENT, root);
    Ok(history_status_of(&shell, &history))
}

#[tauri::command(async)]
fn history_status(shell: State<'_, Shell>, history: State<'_, Arc<History>>) -> HistoryStatus {
    history_status_of(&shell, &history)
}

#[tauri::command]
fn save_history_settings(
    shell: State<'_, Shell>,
    history: State<'_, Arc<History>>,
    settings: HistorySettings,
) -> Result<HistoryStatus, String> {
    history.apply(settings)?;
    Ok(history_status_of(&shell, &history))
}

/// `watchResources`: the Resources tab's sampler, on only while the tab is showing (repo ADR 040).
#[tauri::command]
fn watch_resources(sampler: State<'_, resources::Sampler>, watching: bool) {
    sampler.watch(watching);
}

/// `clipboard.readText()`: the import dialog's paste. Read by the shell, as Electron's main
/// process would, because WebKit asks the reader before a page may read the clipboard.
#[tauri::command]
fn read_clipboard(app: AppHandle) -> String {
    use tauri_plugin_clipboard_manager::ClipboardExt;
    app.clipboard().read_text().unwrap_or_default()
}

/// `windowControl`: the buttons a frameless window draws itself, and the title bar's own two
/// gestures - a press that drags the window and a double click that zooms it. `-webkit-app-region`
/// gives Electron both; here the page asks for them (ADR-059).
#[tauri::command]
fn control_window(app: AppHandle, action: String) -> Result<(), String> {
    let Some(window) = app.get_webview_window(window::MAIN_LABEL) else {
        return Ok(());
    };
    #[cfg(feature = "e2e")]
    if let Some(gestures) = app.try_state::<E2eGestures>()
        && gestures.record(&action)
    {
        return Ok(());
    }
    match action.as_str() {
        "drag" => window.start_dragging(),
        "title-bar-double-click" => window::title_bar_double_click(&window),
        "close" => window.close(),
        "minimise" => window.minimize(),
        "maximise" => match window.is_maximized() {
            Ok(true) => window.unmaximize(),
            _ => window.maximize(),
        },
        _ => Ok(()),
    }
    .map_err(|error| error.to_string())
}

/// The title bar's gestures while a spec records them, instead of dragging or zooming the window:
/// the page's `__TAURI__` is frozen, so a spec cannot stand in front of `control_window` there.
#[cfg(feature = "e2e")]
#[derive(Default)]
struct E2eGestures(Mutex<Option<Vec<String>>>);

#[cfg(feature = "e2e")]
impl E2eGestures {
    const RECORDED: [&str; 2] = ["drag", "title-bar-double-click"];

    /// Whether `action` was taken down rather than performed.
    fn record(&self, action: &str) -> bool {
        let mut recording = lock(&self.0);
        match recording.as_mut() {
            Some(seen) if Self::RECORDED.contains(&action) => {
                seen.push(action.to_owned());
                true
            }
            _ => false,
        }
    }
}

/// Starts (with an empty log) or stops recording the title bar's gestures.
#[cfg(feature = "e2e")]
#[tauri::command]
fn e2e_record_gestures(gestures: State<'_, E2eGestures>, on: bool) {
    *lock(&gestures.0) = on.then(Vec::new);
}

/// The gestures recorded since recording started.
#[cfg(feature = "e2e")]
#[tauri::command]
fn e2e_gestures(gestures: State<'_, E2eGestures>) -> Vec<String> {
    lock(&gestures.0).clone().unwrap_or_default()
}

/// The files the app handed to another app, as `open <path>` or `reveal <path>`, instead of
/// handing them: a spec proves the page asked without a Finder or an editor coming up mid-run.
#[cfg(feature = "e2e")]
#[derive(Default)]
struct E2eLaunches(Mutex<Vec<String>>);

#[cfg(feature = "e2e")]
impl E2eLaunches {
    const OPEN: &str = "open";
    const REVEAL: &str = "reveal";
    /// Set to `real`, the e2e build hands files on for real and names this machine's editor: a
    /// live check that the click lands in the editor at the line, which no recording proves.
    const REAL_ENV: &str = "PREMAN_E2E_LAUNCHES";
    const REAL: &str = "real";

    fn held() -> bool {
        std::env::var(Self::REAL_ENV).as_deref() != Ok(Self::REAL)
    }

    fn record(&self, verb: &str, target: &str) {
        lock(&self.0).push(format!("{verb} {target}"));
    }
}

/// The editor `line_editor` names while a spec runs, instead of whatever this machine has: none
/// until a spec sets one, so a run here and one in CI see the same page.
#[cfg(feature = "e2e")]
#[derive(Default)]
struct E2eEditor(Mutex<Option<String>>);

/// Stands an editor that takes a line in, or takes it away (`None`).
#[cfg(feature = "e2e")]
#[tauri::command]
fn e2e_line_editor(editor: State<'_, E2eEditor>, name: Option<String>) {
    *lock(&editor.0) = name;
}

/// What the app would have opened or revealed since it started; `open <path>:<line>:<column>` when
/// an editor would have been taken to the place.
#[cfg(feature = "e2e")]
#[tauri::command]
fn e2e_launches(launches: State<'_, E2eLaunches>) -> Vec<String> {
    lock(&launches.0).clone()
}

/// The answer the next dialog gives instead of showing: WebDriver cannot reach a native sheet.
#[cfg(feature = "e2e")]
#[tauri::command]
fn e2e_answer_dialog(queued: State<'_, dialogs::Queued>, answer: DialogAnswer) {
    queued.push(answer);
}

/// The message boxes the app would have shown, as `[message, detail]`.
#[cfg(feature = "e2e")]
#[tauri::command]
fn e2e_messages(queued: State<'_, dialogs::Queued>) -> Vec<[String; 2]> {
    queued.messages()
}

/// Moves and sizes the window, as a person dragging it would, for the bounds to be restored.
#[cfg(feature = "e2e")]
#[tauri::command]
fn e2e_set_bounds(app: AppHandle, x: f64, y: f64, width: f64, height: f64) -> Result<(), String> {
    let window = app
        .get_webview_window(window::MAIN_LABEL)
        .ok_or_else(|| "no window".to_owned())?;
    window
        .set_position(tauri::LogicalPosition::new(x, y))
        .and_then(|()| window.set_size(tauri::LogicalSize::new(width, height)))
        .map_err(|error| error.to_string())
}

/// The window's bounds now, as the store keeps them, for the lifecycle specs.
#[cfg(feature = "e2e")]
#[tauri::command]
fn e2e_bounds(app: AppHandle) -> Option<WindowBounds> {
    app.get_webview_window(window::MAIN_LABEL)
        .and_then(|window| window::bounds(&window))
}

/// Picks a menu item as a click would: WebDriver reaches only the page, never the native menu.
#[cfg(feature = "e2e")]
#[tauri::command]
fn e2e_menu(app: AppHandle, id: String) {
    on_menu(&app, &id);
}

/// The menu bar as `[title, items]`, each item its text, `-` a separator, and a disabled one
/// marked `(disabled)`.
#[cfg(feature = "e2e")]
#[tauri::command]
fn e2e_menu_items(app: AppHandle) -> Vec<(String, Vec<String>)> {
    app.menu().map(|bar| menu::describe(&bar)).unwrap_or_default()
}

/// Quits as ⌘Q does, a moment after answering: a killed app would save no window bounds.
#[cfg(feature = "e2e")]
#[tauri::command]
fn e2e_quit(app: AppHandle) {
    std::thread::spawn(move || {
        std::thread::sleep(E2E_QUIT_DELAY);
        app.exit(0);
    });
}

#[cfg(feature = "e2e")]
const E2E_QUIT_DELAY: Duration = Duration::from_millis(100);

/// Every intent the page sent, for the WebdriverIO suite to check what a gesture asked for.
#[cfg(feature = "e2e")]
#[tauri::command]
fn e2e_intents(workspace: State<'_, Workspace>) -> Vec<Intent> {
    workspace.intents()
}

/// Opens another sample and pushes it, as the engine pushes a new catalog when files change.
#[cfg(feature = "e2e")]
#[tauri::command]
fn e2e_load_sample(app: AppHandle, workspace: State<'_, Workspace>, name: String) -> Result<(), String> {
    let json = workspace.load(&name)?.unwrap_or_else(|| "null".to_owned());
    app.emit(workspace::CATALOG_EVENT, json)
        .map_err(|error| error.to_string())
}

/// Where the close button sits, for the WebdriverIO suite to see the buttons follow the density:
/// a WebDriver session reaches only the page, never the window's own chrome.
#[cfg(feature = "e2e")]
#[tauri::command]
fn e2e_traffic_light_frame(app: AppHandle) -> Option<(f64, f64, f64)> {
    #[cfg(target_os = "macos")]
    return app
        .get_webview_window(window::MAIN_LABEL)
        .and_then(|window| traffic_lights::close_button_frame(&window));
    #[cfg(not(target_os = "macos"))]
    {
        drop(app);
        None
    }
}

/// The app data directory: `PREMAN_PROFILE_DIR` for a throwaway one, else Electron's `userData`
/// (`<platform app data>/preman`), whose `state.json` this build reads in place (ADR-004). The
/// command line finds the history file through the same function.
fn profile_dir() -> (PathBuf, bool) {
    preman_history::profile_dir()
}

/// The MCP activity Settings → MCP shows.
const SHOWN_ACTIVITY: i64 = 20;

/// What history asks of the app: bodies from the engine that holds them, the environment the
/// window chose, and the window told when a workspace's history changed.
struct HistoryPorts(AppHandle);

/// The engine request id history's body reads go out with; nothing waits on two at once.
const HISTORY_REQUEST_ID: u64 = 1;

impl preman_history::Ports for HistoryPorts {
    fn body(&self, root: &str, handle: &str, offset: u64, length: u64) -> Option<protocol::BodyWindow> {
        let shell = self.0.try_state::<Shell>()?;
        let request = EngineRequest {
            id: HISTORY_REQUEST_ID,
            call: EngineCall::BodyWindow {
                handle: handle.to_owned(),
                offset,
                length: Some(length),
            },
        };
        let Some(Reply::Json(json)) = shell.hosts.call(root, HostCall::Engine { request }) else {
            return None;
        };
        match serde_json::from_str::<EngineResponse>(&json).ok()? {
            EngineResponse::Ok { data, .. } => serde_json::from_value(data).ok(),
            EngineResponse::Err { .. } => None,
        }
    }

    fn environment(&self, root: &str) -> Option<String> {
        self.0.try_state::<Shell>()?.store.active_environment(root).flatten()
    }

    fn changed(&self, root: Option<&str>) {
        let _ = self.0.emit(HISTORY_EVENT, root);
    }

    fn note(&self, line: &str) {
        if let Some(shell) = self.0.try_state::<Shell>() {
            shell.note(Level::Info, line);
        }
    }
}

/// Why a flow run that was going when its engine died ends cut off in History.
const ENGINE_STOPPED: &str = "the engine stopped";
/// A failure's exit code when the engine's does not fit one.
const ENGINE_FAILURE_EXIT: u8 = 1;

/// How often the shell looks for entries another process wrote: `preman run` in a terminal.
const HISTORY_POLL: std::time::Duration = std::time::Duration::from_secs(1);

/// The command line writes the same file (record 095); its entries reach an open History
/// without a reopen. `data_version` is one read of the file's header, so looking is cheap.
fn watch_history(app: AppHandle, history: std::sync::Weak<History>) {
    let _ = std::thread::Builder::new()
        .name("history-watch".to_owned())
        .spawn(move || {
            while let Some(history) = history.upgrade() {
                if history.written_elsewhere() {
                    let _ = app.emit(HISTORY_EVENT, None::<String>);
                }
                drop(history);
                std::thread::sleep(HISTORY_POLL);
            }
        });
}

/// An engine's word for the window, when the window talks to that engine.
/// What the shell does with a workspace's mock server as it runs: its calls into history, a
/// listening host pinned (decision 16), and the port it got remembered (decision 12).
fn follow_mock<R: Runtime>(app: &AppHandle<R>, shell: &Shell, root: &str, push: &EnginePush) {
    match push {
        EnginePush::MockCalls { session, calls } => {
            if let Some(history) = app.try_state::<Arc<History>>() {
                for call in calls {
                    history.observe_mock(root, session, call);
                }
            }
        }
        EnginePush::MockState {
            state: MockState::Listening { address, .. },
        } => {
            shell.hosts.pin(root, hosts::EXAMPLE_MOCK);
            let port = address.rsplit(':').next().and_then(|port| port.parse().ok());
            let mut settings = shell.store.mock_settings(root).unwrap_or_default();
            if port.is_some() && settings.port != port {
                settings.port = port;
                if let Err(error) = shell.store.save_mock_settings(root, &settings) {
                    shell.note(Level::Error, &format!("the mock settings could not be saved: {error}"));
                }
            }
        }
        EnginePush::MockState { .. } => shell.hosts.unpin(root, hosts::EXAMPLE_MOCK),
        _ => {}
    }
}

/// The mock server before there is an engine: the sample's, so the window can be shown without a
/// socket.
fn sample_mock(call: &EngineCall) -> Option<Result<serde_json::Value, EngineError>> {
    use protocol::sample;
    let value = match call {
        EngineCall::MockStart { settings, .. } => serde_json::to_value(sample::mock_start(settings)),
        EngineCall::MockStop => serde_json::to_value(MockState::Stopped),
        EngineCall::MockStatus => serde_json::to_value(sample::mock_status()),
        EngineCall::MockRoutes { .. } => serde_json::to_value(sample::mock_routes()),
        EngineCall::MockCall { call_id: id } => {
            return Some(
                sample::mock_call(*id)
                    .map(mock_preview)
                    .ok_or_else(|| EngineError {
                        message: format!("mock call {id} is not kept"),
                        details: Vec::new(),
                        exit_code: 1,
                    })
                    .and_then(|call| {
                        serde_json::to_value(call).map_err(|error| EngineError {
                            message: error.to_string(),
                            details: Vec::new(),
                            exit_code: 1,
                        })
                    }),
            );
        }
        EngineCall::MockClear => Ok(serde_json::Value::Null),
        // The sample workspace has no code mocks; the live suite runs them.
        EngineCall::CodeMocks => serde_json::to_value(protocol::mock::CodeMockList::default()),
        EngineCall::SaveExample { node_id, name, .. } => serde_json::to_value(sample::saved_example(node_id, name)),
        _ => return None,
    };
    Some(value.map_err(|error| EngineError {
        message: error.to_string(),
        details: Vec::new(),
        exit_code: 1,
    }))
}

fn deliver<R: Runtime>(app: &AppHandle<R>, event: HostEvent) {
    let Some(shell) = app.try_state::<Shell>() else {
        return;
    };
    // Every workspace's runs, the window's or not: an agent may run in any it knows.
    if let (HostEvent::Push { root, push }, Some(mcp)) = (&event, app.try_state::<mcp::Mcp>()) {
        mcp.observe(root, push);
    }
    if let (HostEvent::Push { root, push }, Some(history)) = (&event, app.try_state::<Arc<History>>()) {
        match push {
            EnginePush::RunEvent { event } => history.observe(root, event),
            EnginePush::RunDone { run_id, .. } => history.run_done(root, run_id),
            EnginePush::FlowEvent { events } => history.observe_flow(root, events),
            EnginePush::FlowDone { run_id, error } => history.flow_done(
                root,
                run_id,
                error.as_ref().map(|error| {
                    (
                        error.message.as_str(),
                        u8::try_from(error.exit_code).unwrap_or(ENGINE_FAILURE_EXIT),
                    )
                }),
            ),
            _ => {}
        }
    }
    if let (HostEvent::Stopped { root }, Some(history)) = (&event, app.try_state::<Arc<History>>()) {
        history.flows_stopped(root, ENGINE_STOPPED);
    }
    if let HostEvent::Push { root, push } = &event {
        let history = app.try_state::<Arc<History>>();
        if !code_mock_shell::follow(&shell.hosts, history.as_deref().map(|h| &**h), root, push) {
            follow_mock(app, &shell, root, push);
        }
    }
    let attached = shell.attached();
    let current = |root: &str| attached.as_deref() == Some(root);
    let _ = match event {
        HostEvent::Catalog { root, json } if current(&root) => app.emit(workspace::CATALOG_EVENT, json),
        // The window lists calls; it reads a call's bodies when it shows that call (decision 17).
        HostEvent::Push {
            root,
            push: EnginePush::MockCalls { session, calls },
        } if current(&root) => app.emit(
            engine::PUSH_EVENT,
            EnginePush::MockCalls {
                session,
                calls: calls.into_iter().map(mock_summary).collect(),
            },
        ),
        HostEvent::Push {
            root,
            push: EnginePush::CodeMockCalls { mock, session, calls },
        } if current(&root) => app.emit(
            engine::PUSH_EVENT,
            EnginePush::CodeMockCalls {
                mock,
                session,
                calls: code_mock_shell::summaries(&calls),
            },
        ),
        HostEvent::Push { root, push } if current(&root) => app.emit(engine::PUSH_EVENT, push),
        HostEvent::Stopped { root } if current(&root) => app.emit(
            HOST_FAILURE_EVENT,
            HostFailure {
                root,
                message: hosts::STOPPED_MESSAGE.to_owned(),
                details: hosts::STOPPED_DETAILS
                    .iter()
                    .map(|detail| (*detail).to_owned())
                    .collect(),
            },
        ),
        HostEvent::Respawned { root } if current(&root) => app.emit(WORKSPACE_EVENT, Some(root)),
        HostEvent::Failure(failure) => app.emit(HOST_FAILURE_EVENT, failure),
        _ => Ok(()),
    };
}

fn on_menu<R: Runtime>(app: &AppHandle<R>, id: &str) {
    match id {
        menu::OPEN_WORKSPACE => open_workspace_dialog(app),
        // Checked here, shown there: the page opens Settings, where the Updates section is.
        menu::CHECK_FOR_UPDATES => {
            if let Some(updater) = app.try_state::<AppUpdater>() {
                updates::check_manually(&updater);
            }
            menu::forward(app, menu::CHECK_FOR_UPDATES);
        }
        menu::RELOAD
        | menu::FORCE_RELOAD
        | menu::TOGGLE_DEVTOOLS
        | menu::RESET_ZOOM
        | menu::ZOOM_IN
        | menu::ZOOM_OUT => {
            view_menu(app, id);
        }
        id => menu::forward(app, id),
    }
}

/// The View menu: the webview reloads (the page resumes the attached workspace), its inspector
/// toggles, or its zoom moves. Force Reload is a reload: WebKit has no cache-bypassing one.
fn view_menu<R: Runtime>(app: &AppHandle<R>, id: &str) {
    let Some(window) = app.get_webview_window(window::MAIN_LABEL) else {
        return;
    };
    let shell = app.state::<Shell>();
    let zoomed = {
        let mut zoom = lock(&shell.zoom);
        menu::zoom_level(id, *zoom).inspect(|level| *zoom = *level)
    };
    if let Some(level) = zoomed {
        let _ = window.set_zoom(menu::zoom_factor(level));
        return;
    }
    match id {
        menu::RELOAD | menu::FORCE_RELOAD => {
            let _ = window.reload();
        }
        #[cfg(debug_assertions)]
        menu::TOGGLE_DEVTOOLS => {
            if window.is_devtools_open() {
                window.close_devtools();
            } else {
                window.open_devtools();
            }
        }
        _ => {}
    }
}

fn on_run_event<R: Runtime>(app: &AppHandle<R>, event: RunEvent) {
    match event {
        // The last window closed: `window-all-closed`. The engines go; on macOS the app stays.
        RunEvent::ExitRequested { code: None, api, .. } => {
            // Nobody sent `watch_resources(false)`: the page that would have is gone.
            app.state::<resources::Sampler>().watch(false);
            app.state::<Shell>().hosts.close_all();
            if cfg!(target_os = "macos") {
                api.prevent_exit();
            }
        }
        RunEvent::Exit => {
            app.state::<resources::Sampler>().watch(false);
            let shell = app.state::<Shell>();
            shell.save_bounds();
            shell.hosts.close_all();
            if let Some(updater) = app.try_state::<AppUpdater>() {
                updater.stop();
            }
            if let Some(mcp) = app.try_state::<mcp::Mcp>() {
                mcp.stop();
            }
            if let Some(history) = app.try_state::<Arc<History>>() {
                history.stop();
            }
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => focus(app),
        // A folder from Finder's Open With, a drop on the dock icon, or `open -a preman <dir>`.
        #[cfg(target_os = "macos")]
        RunEvent::Opened { urls } => {
            for url in urls {
                if let Ok(path) = url.to_file_path() {
                    show_workspace(app, &path);
                }
            }
        }
        _ => {}
    }
}

fn main() {
    let argv: Vec<String> = std::env::args().collect();
    if argv.get(1).map(String::as_str) == Some(ENGINE_HOST_FLAG) {
        std::process::exit(engine_host::serve(&argv[2..]));
    }
    // Before the single-instance claim: the bridge runs beside the app, never instead of it.
    if argv.get(1).map(String::as_str) == Some(MCP_BRIDGE_FLAG) {
        std::process::exit(mcp::serve_bridge(&profile_dir().0));
    }
    let started = Instant::now();
    let cwd = std::env::current_dir().unwrap_or_default();
    let (profile, throwaway) = profile_dir();
    let listener = match lifecycle::claim(&profile, &argv, &cwd) {
        Instance::Forwarded => return,
        Instance::First(listener) => listener,
    };
    let log = Arc::new(Diagnostics::new(diagnostics::log_directory(
        &profile,
        throwaway,
        dirs::home_dir().as_deref(),
    )));
    // Electron's `uncaughtExceptionMonitor`: observe and die. The build aborts on a panic, so this
    // line is the only account of it the log gets.
    let dying = Arc::clone(&log);
    std::panic::set_hook(Box::new(move |info| {
        dying.write(Level::Fatal, &format!("{SHELL_PANIC_LABEL}{info}"));
    }));
    let refusals = Arc::clone(&log);
    let store = Store::open(&profile, move |file, code| {
        refusals.write(
            Level::Error,
            &format!("the app data file could not be read ({code}): {}", file.display()),
        );
    });
    let requested = lifecycle::requested_workspace(&argv, &cwd);
    let refused = requested.clone().filter(|root| !lifecycle::looks_like_workspace(root));
    let reopened = requested
        .filter(|root| lifecycle::looks_like_workspace(root))
        .map(|root| root.to_string_lossy().into_owned())
        .or_else(|| {
            store
                .read()
                .active_root
                .filter(|root| lifecycle::looks_like_workspace(Path::new(root)))
        });
    // A host reads the shared root from its environment. Electron applies the stored preference
    // over the environment, and removes the variable when the preference is unset; here an unset
    // preference leaves a variable the launch was given.
    let mut engine_env = Vec::new();
    if let Some(root) = store.shared_proto_root() {
        engine_env.push((SHARED_PROTO_ROOT_ENV.to_owned(), root));
    }
    let history_profile = profile.clone();
    let scratch_profile = profile.clone();
    let builder = tauri::Builder::default();
    #[cfg(feature = "e2e")]
    let builder = builder
        .plugin(tauri_plugin_wdio::init())
        .plugin(tauri_plugin_wdio_webdriver::init())
        .invoke_handler(tauri::generate_handler![
            save_preferences,
            save_layout,
            page_ready,
            page_error,
            catalog,
            git_status,
            intent,
            engine,
            dialog,
            list_workspaces,
            pick_workspace,
            open_workspace,
            reopening,
            create_workspace,
            forget_workspace,
            reveal_in_file_manager,
            line_editor,
            open_file,
            list_postman_workspaces,
            migrate_postman_workspace,
            read_session,
            save_session,
            diagnostics,
            read_log,
            watch_log,
            watch_resources,
            shared_proto_root,
            save_shared_proto_root,
            mcp_status,
            mcp_live,
            mcp_ui_answer,
            scratch_list,
            mock_settings,
            mock_open_call,
            parse_draft,
            scratch_discard,
            save_mcp_settings,
            regenerate_mcp_token,
            history_list,
            history_entry,
            flow_runs,
            flow_run,
            flow_run_events,
            flow_run_packet,
            flow_run_delete,
            history_body,
            history_body_search,
            history_body_format,
            history_delete,
            history_clear,
            history_status,
            save_history_settings,
            read_clipboard,
            control_window,
            updates::update_view,
            updates::check_for_update,
            updates::download_update,
            updates::install_update,
            updates::skip_update,
            updates::set_auto_check,
            updates::open_update_notes,
            cli::cli_view,
            cli::install_cli,
            cli::uninstall_cli,
            e2e_answer_dialog,
            e2e_messages,
            e2e_set_bounds,
            e2e_bounds,
            e2e_quit,
            e2e_menu,
            e2e_menu_items,
            e2e_intents,
            e2e_load_sample,
            e2e_traffic_light_frame,
            e2e_record_gestures,
            e2e_gestures,
            e2e_launches,
            e2e_line_editor
        ]);
    #[cfg(not(feature = "e2e"))]
    let builder = builder.invoke_handler(tauri::generate_handler![
        save_preferences,
        save_layout,
        page_ready,
        page_error,
        catalog,
        git_status,
        intent,
        engine,
        dialog,
        list_workspaces,
        pick_workspace,
        open_workspace,
        reopening,
        create_workspace,
        forget_workspace,
        reveal_in_file_manager,
        line_editor,
        open_file,
        list_postman_workspaces,
        migrate_postman_workspace,
        read_session,
        save_session,
        diagnostics,
        read_log,
        watch_log,
        watch_resources,
        shared_proto_root,
        save_shared_proto_root,
        mcp_status,
        mcp_live,
        mcp_ui_answer,
        scratch_list,
        mock_settings,
        mock_open_call,
        parse_draft,
        scratch_discard,
        save_mcp_settings,
        regenerate_mcp_token,
        history_list,
        history_entry,
        flow_runs,
        flow_run,
        flow_run_events,
        flow_run_packet,
        flow_run_delete,
        history_body,
        history_body_search,
        history_body_format,
        history_delete,
        history_clear,
        history_status,
        save_history_settings,
        read_clipboard,
        control_window,
        updates::update_view,
        updates::check_for_update,
        updates::download_update,
        updates::install_update,
        updates::skip_update,
        updates::set_auto_check,
        updates::open_update_notes,
        cli::cli_view,
        cli::install_cli,
        cli::uninstall_cli
    ]);
    let app = builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .menu(menu::build)
        .on_menu_event(|app, event| on_menu(app, event.id().as_ref()))
        .setup(move |app| {
            #[cfg(feature = "e2e")]
            app.add_capability(include_str!("../e2e/capability.json"))?;
            #[cfg(feature = "e2e")]
            app.manage(E2eGestures::default());
            #[cfg(feature = "e2e")]
            if E2eLaunches::held() {
                app.manage(E2eLaunches::default());
                app.manage(E2eEditor::default());
            }
            let webview = tauri::webview_version().unwrap_or_default();
            log.write(
                Level::Info,
                &format!(
                    "preman starting: {} (tauri {}, webview {webview})",
                    app.package_info().version,
                    tauri::VERSION
                ),
            );
            let streaming = app.handle().clone();
            log.stream_to(move |batch| {
                let _ = streaming.emit(LOG_LINES_EVENT, batch);
            });
            app.manage(resources::Sampler::new(app.handle().clone()));
            app.manage(Workspace::from_env());
            app.manage(dialogs::Queued::default());
            let bodies = Arc::new(Mutex::new(BodyStore::default()));
            let engine = Arc::new(Engine::new(Arc::clone(&bodies)));
            let handle = app.handle().clone();
            let post: Post = Arc::new(move |push: EnginePush| {
                let _ = handle.emit(engine::PUSH_EVENT, push);
            });
            // The sample's run seam; a real workspace runs in its engine process.
            app.manage(Arc::new(SampleFlows::new(Arc::clone(&bodies), Arc::clone(&post))));
            app.manage(Arc::new(Runs::new(engine.clone(), bodies, post)));
            app.manage(engine);
            let handle = app.handle().clone();
            let exe = std::env::current_exe()?;
            let hosts = Hosts::new(
                exe,
                Arc::clone(&log),
                Arc::new(move |event| deliver(&handle, event)),
                engine_env,
            );
            app.manage(Shell {
                store,
                diagnostics: log,
                hosts,
                attached: Mutex::new(None),
                bounds: Mutex::new(None),
                started,
                shown: AtomicBool::new(false),
                zoom: Mutex::new(0.0),
            });
            let shell = app.state::<Shell>();
            app.manage(updates::create(app.handle(), &shell.diagnostics));
            cli::refresh_in_background(Arc::clone(&shell.diagnostics));
            let token = shell.store.mcp_token().unwrap_or_else(|| {
                let token = mcp::new_token();
                if let Err(error) = shell.store.save_mcp_token(&token) {
                    shell.note(Level::Error, &format!("the MCP token could not be saved: {error}"));
                }
                token
            });
            let history = Arc::new(History::open(
                &history_profile,
                Origin::default(),
                Arc::new(HistoryPorts(app.handle().clone())),
            ));
            app.manage(Arc::clone(&history));
            watch_history(app.handle().clone(), Arc::downgrade(&history));
            app.manage(Arc::new(mcp::ui::UiReplies::default()));
            app.manage(Arc::new(Scratch::new(&scratch_profile)));
            let server = mcp::Mcp::new(Box::new(mcp::AppBackend(app.handle().clone())), token);
            server.apply(shell.store.mcp_settings());
            app.manage(server);
            if let Some(root) = &reopened {
                shell.open_workspace(root);
            }
            create_window(app.handle())?;
            if let Some(root) = &refused {
                refuse(app.handle(), root);
            }
            if let Some(listener) = listener {
                let handle = app.handle().clone();
                listener.serve(move |forwarded| {
                    let target = lifecycle::workspace_argument(&forwarded.argv, &forwarded.cwd);
                    let app = handle.clone();
                    let _ = handle.run_on_main_thread(move || match target {
                        Some(root) => show_workspace(&app, &root),
                        None => focus(&app),
                    });
                });
            }
            Ok(())
        })
        .build(tauri::generate_context!());
    match app {
        Ok(app) => app.run(on_run_event),
        Err(error) => {
            eprintln!("preman: {error}");
            std::process::exit(1);
        }
    }
}

/// File ▸ Open Workspace…: the picker, then the workspace on screen (`openWorkspaceDialog`).
fn open_workspace_dialog<R: Runtime>(app: &AppHandle<R>) {
    let app = app.clone();
    std::thread::spawn(move || {
        let queued = app.state::<dialogs::Queued>();
        let Ok(picked) = dialogs::answer(&app, &queued, &DialogAsk::Workspace) else {
            return;
        };
        if let Some(root) = picked.into_iter().next() {
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || show_workspace(&handle, Path::new(&root)));
        }
    });
}
