//! The native pickers: Electron main's `pick*Dialog` and `saveReportDialog`, through
//! `tauri-plugin-dialog`. The page names what it wants, never a path; the shell shows the dialog,
//! and for a report writes the engine's text where the reader said.
//!
//! Under `e2e` the WebdriverIO suite queues answers first (`e2e_answer_dialog`): a native sheet is
//! a window WebDriver cannot reach. A queued answer is taken in place of the next dialog, and an
//! empty queue shows the real one.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Mutex;

use protocol::{DialogAnswer, DialogAsk};
use tauri::{AppHandle, Manager, Runtime};
use tauri_plugin_dialog::{DialogExt, FileDialogBuilder};

use crate::window;

const DATA_DIALOG_TITLE: &str = "Choose iteration data";
const DATA_FILTER_NAME: &str = "Iteration data";
/// What core's `loadIterationData` reads. Offering more would only produce a refusal later.
const ITERATION_DATA_EXTENSIONS: [&str; 2] = ["json", "csv"];
const PROTO_DIALOG_TITLE: &str = "Choose .proto files to declare";
const REQUEST_PROTO_DIALOG_TITLE: &str = "Choose the request's .proto file";
const PROTO_FILTER_NAME: &str = "Protocol buffers";
const PROTO_EXTENSIONS: [&str; 1] = ["proto"];
const PROTO_FOLDER_DIALOG_TITLE: &str = "Choose a directory to search for .proto files";
const INCLUDE_DIR_DIALOG_TITLE: &str = "Choose a directory imports resolve from";
const CHECKOUT_DIALOG_TITLE_PREFIX: &str = "Locate the ";
const CHECKOUT_DIALOG_TITLE_SUFFIX: &str = " checkout";
const REPORT_DIALOG_TITLE: &str = "Export run report";
const WORKSPACE_DIALOG_TITLE: &str = "Open a Postman workspace";
const SQLITE_DIALOG_TITLE: &str = "Choose the SQLite file";
const MIGRATE_DIALOG_TITLE: &str = "Choose an empty directory for the migrated workspace";

/// Answers queued by the WebdriverIO suite, taken before any native dialog is shown; and in an
/// `e2e` build the message boxes, kept for the suite to read instead of shown, since WebDriver
/// cannot reach a native sheet to dismiss it.
#[derive(Default)]
pub struct Queued {
    answers: Mutex<VecDeque<DialogAnswer>>,
    #[cfg(feature = "e2e")]
    messages: Mutex<Vec<[String; 2]>>,
}

impl Queued {
    #[cfg(feature = "e2e")]
    pub fn push(&self, answer: DialogAnswer) {
        if let Ok(mut queue) = self.answers.lock() {
            queue.push_back(answer);
        }
    }

    fn take(&self) -> Option<DialogAnswer> {
        self.answers.lock().ok().and_then(|mut queue| queue.pop_front())
    }

    /// Every message box shown so far, as `[message, detail]`.
    #[cfg(feature = "e2e")]
    pub fn messages(&self) -> Vec<[String; 2]> {
        self.messages.lock().map(|shown| shown.clone()).unwrap_or_default()
    }
}

/// `dialog.showMessageBox` with `type: "warning"`: `message` as the title line, `detail` under it.
/// Not waited on: nothing depends on its dismissal.
pub fn warn<R: Runtime>(app: &AppHandle<R>, queued: &Queued, message: &str, detail: &str) {
    #[cfg(feature = "e2e")]
    {
        let _ = app;
        if let Ok(mut shown) = queued.messages.lock() {
            shown.push([message.to_owned(), detail.to_owned()]);
        }
    }
    #[cfg(not(feature = "e2e"))]
    {
        let _ = queued;
        let builder = app
            .dialog()
            .message(detail)
            .title(message)
            .kind(tauri_plugin_dialog::MessageDialogKind::Warning);
        let builder = match app.get_webview_window(window::MAIN_LABEL) {
            Some(parent) => builder.parent(&parent),
            None => builder,
        };
        builder.show(drop);
    }
}

fn picker<R: Runtime>(app: &AppHandle<R>, title: &str) -> FileDialogBuilder<R> {
    let builder = app.dialog().file().set_title(title);
    match app.get_webview_window(window::MAIN_LABEL) {
        Some(parent) => builder.set_parent(&parent),
        None => builder,
    }
}

fn paths(picked: impl IntoIterator<Item = tauri_plugin_dialog::FilePath>) -> DialogAnswer {
    picked
        .into_iter()
        .filter_map(|path| path.into_path().ok())
        .map(|path| path.to_string_lossy().into_owned())
        .collect()
}

fn native<R: Runtime>(app: &AppHandle<R>, ask: &DialogAsk) -> DialogAnswer {
    // `tauri-plugin-dialog` has no button label, so "Search here" and "Link to this" are the
    // system's "Open" (a deviation the handoff lists).
    match ask {
        DialogAsk::DataFile => paths(
            picker(app, DATA_DIALOG_TITLE)
                .add_filter(DATA_FILTER_NAME, &ITERATION_DATA_EXTENSIONS)
                .blocking_pick_file(),
        ),
        DialogAsk::ProtoFiles => paths(
            picker(app, PROTO_DIALOG_TITLE)
                .add_filter(PROTO_FILTER_NAME, &PROTO_EXTENSIONS)
                .blocking_pick_files()
                .unwrap_or_default(),
        ),
        DialogAsk::ProtoFile { start_in } => {
            let builder = picker(app, REQUEST_PROTO_DIALOG_TITLE).add_filter(PROTO_FILTER_NAME, &PROTO_EXTENSIONS);
            let builder = match start_in {
                Some(dir) => builder.set_directory(dir),
                None => builder,
            };
            paths(builder.blocking_pick_file())
        }
        DialogAsk::ProtoFolder => paths(picker(app, PROTO_FOLDER_DIALOG_TITLE).blocking_pick_folder()),
        DialogAsk::IncludeDir { start_in } => {
            let builder = picker(app, INCLUDE_DIR_DIALOG_TITLE);
            let builder = match start_in {
                Some(dir) => builder.set_directory(dir),
                None => builder,
            };
            paths(builder.blocking_pick_folder())
        }
        DialogAsk::Checkout { name, start_in } => {
            let title = format!("{CHECKOUT_DIALOG_TITLE_PREFIX}{name}{CHECKOUT_DIALOG_TITLE_SUFFIX}");
            let builder = picker(app, &title);
            let builder = match start_in {
                Some(dir) => builder.set_directory(dir),
                None => builder,
            };
            paths(builder.blocking_pick_folder())
        }
        DialogAsk::SaveReport { suggested_name, .. } => paths(
            picker(app, REPORT_DIALOG_TITLE)
                .set_file_name(suggested_name)
                .blocking_save_file(),
        ),
        DialogAsk::Workspace => paths(picker(app, WORKSPACE_DIALOG_TITLE).blocking_pick_folder()),
        DialogAsk::SqliteFile { start_in } => {
            let builder = picker(app, SQLITE_DIALOG_TITLE);
            let builder = match start_in {
                Some(dir) => builder.set_directory(dir),
                None => builder,
            };
            paths(builder.blocking_pick_file())
        }
    }
}

/// Shows `ask` (or takes the queued answer) and, for a report, writes its text to the path picked.
pub fn answer<R: Runtime>(app: &AppHandle<R>, queued: &Queued, ask: &DialogAsk) -> Result<DialogAnswer, String> {
    let picked = queued.take().unwrap_or_else(|| native(app, ask));
    if let (DialogAsk::SaveReport { text, .. }, Some(path)) = (ask, picked.first()) {
        std::fs::write(PathBuf::from(path), text).map_err(|error| format!("{path}: {error}"))?;
    }
    Ok(picked)
}

/// `migratePostmanWorkspace`'s destination: a directory, created in the sheet if need be; `None`
/// when dismissed. Electron's button reads "Migrate here"; this one is the system's "Open".
pub fn migrate_destination<R: Runtime>(app: &AppHandle<R>, queued: &Queued) -> Option<String> {
    queued
        .take()
        .unwrap_or_else(|| paths(picker(app, MIGRATE_DIALOG_TITLE).blocking_pick_folder()))
        .into_iter()
        .next()
}
