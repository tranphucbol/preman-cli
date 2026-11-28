//! The preman desktop shell (ADR-002, ADR-014): one Tauri 2 window around the Dioxus page.
//!
//! Holds no workspace state. It owns the window's chrome, the menu, and the app data file; the
//! page owns everything drawn inside the window.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod dialogs;
mod engine;
mod live;
mod menu;
mod protos;
mod reports;
mod run_live;
mod runs;
mod store;
#[cfg(target_os = "macos")]
#[expect(
    unsafe_code,
    reason = "ADR-029: AppKit's window buttons have no safe binding to move them"
)]
mod traffic_lights;
mod window;
mod workspace;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use appearance::preferences::Preferences;
use core_runner_rs::BodyStore;
use protocol::{
    DialogAnswer, DialogAsk, EngineCall, EnginePush, EngineRequest, EngineResponse, GitStatus, Intent,
    RunAcknowledgement, RunArgs,
};
use tauri::ipc::Response;
use tauri::{AppHandle, Emitter, Manager, Runtime, State};

use crate::engine::Engine;
use crate::live::{Live, Outgoing};
use crate::run_live::LiveRunner;
use crate::runs::{Post, Runner, Runs};
use crate::store::{PROFILE_ENV, Store};
use crate::workspace::Workspace;

/// If the page never says it painted — a wasm that failed to load — the window still appears,
/// showing the background colour and whatever the page did manage, rather than nothing at all.
const SHOW_FALLBACK: Duration = Duration::from_secs(3);
const STARTUP_LABEL: &str = "preman: first frame ";

struct Shell {
    store: Store,
    started: Instant,
    shown: AtomicBool,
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

#[tauri::command]
fn save_preferences(app: AppHandle, shell: State<'_, Shell>, preferences: Preferences) -> Result<(), String> {
    window::apply_chrome(&app, &preferences).map_err(|error| error.to_string())?;
    shell
        .store
        .save_preferences(&preferences)
        .map_err(|error| error.to_string())
}

/// What went wrong in the page, on the shell's stderr: a webview's console is not somewhere anyone
/// looks, and an uncaught error there is otherwise silent.
#[tauri::command]
fn page_error(message: String) {
    eprintln!("preman page: {message}");
}

/// The page has rendered its first frame: Electron's `ready-to-show`.
#[tauri::command]
fn page_ready(app: AppHandle, shell: State<'_, Shell>) {
    show(&app, &shell);
}

/// The open workspace's catalog as JSON bytes (`null` with none): the page parses them in wasm,
/// which costs a fraction of reading five thousand nodes back out of JavaScript objects.
///
/// A workspace that does not open answers `null` and says why as a `degraded` push, which the
/// page shows as a banner.
///
/// This and the other engine commands are `async`: Tauri runs them off the main thread, so a slow
/// git or a large catalog never holds up another command or the window. What must stay in order
/// is kept in order where it is decided: the host's lock orders its pushes, and the page sends its
/// intents one at a time (`bridge::intent`).
#[tauri::command(async)]
fn catalog(app: AppHandle, workspace: State<'_, Workspace>, live: State<'_, Live>) -> Response {
    match live.catalog_bytes() {
        None => Response::new(workspace.catalog_bytes()),
        Some(Ok(bytes)) => Response::new(bytes),
        Some(Err(error)) => {
            let message = std::iter::once(error.message)
                .chain(error.details)
                .collect::<Vec<_>>()
                .join("\n");
            eprintln!("preman: {message}");
            let _ = app.emit(engine::PUSH_EVENT, EnginePush::Degraded { message });
            Response::new(b"null".to_vec())
        }
    }
}

#[tauri::command(async)]
fn git_status(workspace: State<'_, Workspace>, live: State<'_, Live>) -> Option<GitStatus> {
    if live.is_open() {
        return live.git_status();
    }
    workspace.git_status()
}

/// Something only an engine can do: run, save, write a file. The real engine answers a save with
/// the re-read document and an apply with the last change's result; the stub answers nothing. A
/// send starts a run through the run seam, whose events arrive as `engine-push`. Every intent is
/// recorded either way.
#[tauri::command(async)]
fn intent(
    workspace: State<'_, Workspace>,
    live: State<'_, Live>,
    runs: State<'_, Arc<Runs>>,
    intent: Intent,
) -> Option<EngineResponse> {
    let answer = live.intent(&intent);
    match &intent {
        Intent::Send { node_id, environment } => {
            let mut args = RunArgs::new(node_id.clone());
            args.environment.clone_from(environment);
            runs.start(args, node_for(&workspace, &live, node_id));
        }
        Intent::Cancel { run_id } => runs.cancel(run_id),
        _ => {}
    }
    workspace.record(intent);
    answer
}

fn node_for(workspace: &Workspace, live: &Live, node_id: &str) -> Option<protocol::CatalogNode> {
    if live.is_open() {
        return live.node(node_id);
    }
    workspace.with_catalog(|catalog| {
        catalog.and_then(|catalog| catalog.nodes.iter().find(|node| node.id == node_id).cloned())
    })
}

/// What the page asks an engine and waits for: a document, a window of a body. Electron's
/// `EngineRequest`, answered by the real engine when a workspace is open and by the stub otherwise.
///
/// `run` and `cancel` are the runner's: Electron's host answers `run` with the run id and streams
/// the rest, so both go to the run seam here, as a Send intent does.
#[tauri::command(async)]
fn engine(
    workspace: State<'_, Workspace>,
    engine: State<'_, Arc<Engine>>,
    live: State<'_, Live>,
    runs: State<'_, Arc<Runs>>,
    request: EngineRequest,
) -> EngineResponse {
    match &request.call {
        EngineCall::Run { args } => {
            let run_id = runs.start(args.clone(), node_for(&workspace, &live, &args.node_id));
            return EngineResponse::ok(request.id, &RunAcknowledgement { run_id });
        }
        EngineCall::Cancel { run_id } => {
            runs.cancel(run_id);
            return EngineResponse::ok(request.id, &serde_json::Value::Null);
        }
        _ => {}
    }
    if let Some(response) = live.answer(&request) {
        return response;
    }
    let git = workspace.git_status();
    workspace.with_catalog(|catalog| engine.answer(catalog, git, request))
}

/// A native picker, or for a report the save sheet and the write (`dialogs.rs`).
#[tauri::command(async)]
fn dialog(app: AppHandle, queued: State<'_, dialogs::Queued>, ask: DialogAsk) -> Result<DialogAnswer, String> {
    dialogs::answer(&app, &queued, &ask)
}

/// The answer the next dialog gives instead of showing: WebDriver cannot reach a native sheet.
#[cfg(feature = "e2e")]
#[tauri::command]
fn e2e_answer_dialog(queued: State<'_, dialogs::Queued>, answer: DialogAnswer) {
    queued.push(answer);
}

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

fn profile_dir<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<PathBuf> {
    match std::env::var_os(PROFILE_ENV) {
        Some(dir) => Ok(PathBuf::from(dir)),
        None => app.path().app_config_dir(),
    }
}

fn main() {
    let started = Instant::now();
    let builder = tauri::Builder::default();
    #[cfg(feature = "e2e")]
    let builder = builder
        .plugin(tauri_plugin_wdio::init())
        .plugin(tauri_plugin_wdio_webdriver::init())
        .invoke_handler(tauri::generate_handler![
            save_preferences,
            page_ready,
            page_error,
            catalog,
            git_status,
            intent,
            engine,
            dialog,
            e2e_answer_dialog,
            e2e_intents,
            e2e_load_sample,
            e2e_traffic_light_frame
        ]);
    #[cfg(not(feature = "e2e"))]
    let builder = builder.invoke_handler(tauri::generate_handler![
        save_preferences,
        page_ready,
        page_error,
        catalog,
        git_status,
        intent,
        engine,
        dialog
    ]);
    let result = builder
        .plugin(tauri_plugin_dialog::init())
        .menu(menu::build)
        .on_menu_event(|app, event| menu::forward(app, event.id().as_ref()))
        .setup(move |app| {
            #[cfg(feature = "e2e")]
            app.add_capability(include_str!("../e2e/capability.json"))?;
            let store = Store::new(&profile_dir(app.handle())?);
            let preferences = store.preferences();
            app.manage(Workspace::from_env());
            app.manage(dialogs::Queued::default());
            let pushes = app.handle().clone();
            let live = Live::from_env(move |out| match out {
                Outgoing::Catalog(json) => {
                    let _ = pushes.emit(workspace::CATALOG_EVENT, json);
                }
                Outgoing::Push(push) => {
                    let _ = pushes.emit(engine::PUSH_EVENT, push);
                }
            });
            let bodies = Arc::new(Mutex::new(BodyStore::default()));
            let engine = Arc::new(Engine::new(Arc::clone(&bodies)));
            // The run seam's one swap: `core-runner-rs` runs a real workspace, the stub a sample.
            let runner: Arc<dyn Runner> = match live.host() {
                Some(host) => Arc::new(LiveRunner::new(host, live.reports())),
                None => engine.clone(),
            };
            let handle = app.handle().clone();
            let post: Post = Arc::new(move |push: EnginePush| {
                let _ = handle.emit(engine::PUSH_EVENT, push);
            });
            app.manage(live);
            app.manage(engine);
            app.manage(Arc::new(Runs::new(runner, bodies, post)));
            app.manage(Shell {
                store,
                started,
                shown: AtomicBool::new(false),
            });
            window::create(app.handle(), &preferences)?;
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                std::thread::sleep(SHOW_FALLBACK);
                show(&handle, &handle.state::<Shell>());
            });
            Ok(())
        })
        .run(tauri::generate_context!());
    if let Err(error) = result {
        eprintln!("preman: {error}");
        std::process::exit(1);
    }
}
