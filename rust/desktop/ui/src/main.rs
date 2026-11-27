//! The page of the preman desktop app: Dioxus 0.7 on its web renderer, inside the Tauri webview.
//!
//! Reaches no engine. It shows the catalog the shell hands it — a sample until the engine is
//! ported — in a virtualized sidebar with its tabs, around the shell's skeleton of request editor
//! and response pane, in the design tokens of `app.css` with the appearance preferences live. What
//! needs an engine leaves as a typed `Intent` the shell logs.

mod bridge;
mod dom;
mod editor;
mod icons;
mod menu;
mod method;
mod model;
mod settings;
mod shell;
mod shortcuts;
mod sidebar;
mod style;
mod tab_strip;
mod workspace;

fn main() {
    dioxus::launch(shell::App);
}
