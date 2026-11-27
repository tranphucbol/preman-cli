//! The preman desktop shell (ADR-002, ADR-014): one Tauri 2 window around the Dioxus page.
//!
//! Holds no workspace state. It owns the window's chrome, the menu, and the app data file; the
//! page owns everything drawn inside the window.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bodies;
mod engine;
mod menu;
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
use std::time::{Duration, Instant};

use appearance::preferences::Preferences;
use protocol::{EnginePush, EngineRequest, EngineResponse, GitStatus, Intent};
use tauri::ipc::Response;
use tauri::{AppHandle, Emitter, Manager, Runtime, State};

use crate::engine::Engine;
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
#[tauri::command]
fn catalog(workspace: State<'_, Workspace>) -> Response {
    Response::new(workspace.catalog_bytes())
}

#[tauri::command]
fn git_status(workspace: State<'_, Workspace>) -> Option<GitStatus> {
    workspace.git_status()
}

/// Something only an engine can do: run, save, write a file. There is no engine yet, so the shell
/// logs it; a send or a cancel also plays the stub's run back as `engine-push` events.
#[tauri::command]
fn intent(app: AppHandle, workspace: State<'_, Workspace>, engine: State<'_, Engine>, intent: Intent) {
    match &intent {
        Intent::Send { node_id, .. } => {
            let (run_id, steps) = workspace.with_catalog(|catalog| engine.send(catalog, node_id));
            std::thread::spawn(move || play(&app, &run_id, steps));
        }
        Intent::Cancel { run_id } => engine.cancel(run_id),
        _ => {}
    }
    workspace.record(intent);
}

/// Emits a run's events in order, ending it early with a cancelled `run-done` once asked to.
fn play(app: &AppHandle, run_id: &str, steps: Vec<engine::Step>) {
    let engine = app.state::<Engine>();
    for step in steps {
        std::thread::sleep(step.delay);
        if engine.take_cancelled(run_id) {
            let _ = app.emit(
                engine::PUSH_EVENT,
                EnginePush::RunDone {
                    run_id: run_id.to_owned(),
                    warnings: Vec::new(),
                    cancelled: true,
                    error: None,
                },
            );
            return;
        }
        let _ = app.emit(engine::PUSH_EVENT, step.push);
    }
}

/// What the page asks an engine and waits for: a document, a window of a body. Electron's
/// `EngineRequest`, answered by the stub until the engine round.
#[tauri::command]
fn engine(workspace: State<'_, Workspace>, engine: State<'_, Engine>, request: EngineRequest) -> EngineResponse {
    let git = workspace.git_status();
    workspace.with_catalog(|catalog| engine.answer(catalog, git, request))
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
        engine
    ]);
    let result = builder
        .menu(menu::build)
        .on_menu_event(|app, event| menu::forward(app, event.id().as_ref()))
        .setup(move |app| {
            #[cfg(feature = "e2e")]
            app.add_capability(include_str!("../e2e/capability.json"))?;
            let store = Store::new(&profile_dir(app.handle())?);
            let preferences = store.preferences();
            app.manage(Workspace::from_env());
            app.manage(Engine::new());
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
