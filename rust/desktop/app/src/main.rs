//! The preman desktop shell (ADR-002, ADR-014): one Tauri 2 window around the Dioxus page.
//!
//! Holds no workspace state. It owns the window's chrome, the menu, and the app data file; the
//! page owns everything drawn inside the window.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod menu;
mod store;
#[cfg(target_os = "macos")]
#[expect(
    unsafe_code,
    reason = "ADR-029: AppKit's window buttons have no safe binding to move them"
)]
mod traffic_lights;
mod window;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use appearance::preferences::Preferences;
use tauri::{AppHandle, Manager, Runtime, State};

use crate::store::{PROFILE_ENV, Store};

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
            e2e_traffic_light_frame
        ]);
    #[cfg(not(feature = "e2e"))]
    let builder = builder.invoke_handler(tauri::generate_handler![save_preferences, page_ready, page_error]);
    let result = builder
        .menu(menu::build)
        .on_menu_event(|app, event| menu::forward(app, event.id().as_ref()))
        .setup(move |app| {
            #[cfg(feature = "e2e")]
            app.add_capability(include_str!("../e2e/capability.json"))?;
            let store = Store::new(&profile_dir(app.handle())?);
            let preferences = store.preferences();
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
