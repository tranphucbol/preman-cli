//! The page of the preman desktop app: Dioxus 0.7 on its web renderer, inside the Tauri webview.
//!
//! Holds no workspace state and reaches no engine. What it shows today is the shell's skeleton —
//! title bar, sidebar, tab strip, request editor, response pane, status bar — in the design tokens
//! of `app.css`, with the appearance preferences live.

mod bridge;
mod editor;
mod model;
mod settings;
mod shell;
mod style;

fn main() {
    dioxus::launch(shell::App);
}
