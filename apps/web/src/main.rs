//! The page of the preman desktop app: Dioxus 0.7 on its web renderer, inside the Tauri webview.
//!
//! Reaches no engine in process. It shows the catalog the shell hands it — a sample until the
//! engine is ported — in a virtualized sidebar with its tabs, the request editor and the response
//! pane, in the design tokens of `app.css` with the appearance preferences live. Reads go through
//! the shell's `engine` command and runs come back as pushes; what changes something leaves as a
//! typed `Intent` the shell logs (ADR-030).

mod agent_window;
mod body_preview;
mod body_viewer;
mod brand;
mod bridge;
mod cli_pane;
mod code_mock_pane;
mod command_pane;
mod connection_editor;
mod connections;
mod console_drawer;
mod controls;
mod diagnostics_pane;
mod dialog;
mod dom;
mod editor;
mod flow_canvas;
mod flow_drawer;
mod flow_editor;
mod flow_inspector;
mod flow_packet;
mod flow_panels;
mod flow_pick;
mod flow_problems;
mod flow_toolbar;
mod fold;
mod history_pane;
mod history_settings;
mod icons;
mod import_pane;
mod kafka_editor;
mod kafka_view;
mod key_value_grid;
mod layout;
mod mcp_chip;
mod mcp_pane;
mod menu;
mod method;
mod migrate_pane;
mod mock_pane;
mod model;
mod motion;
mod open_file;
mod pair_preview;
mod palette;
mod past_responses;
mod persist;
mod popover;
mod proto_chip;
mod proto_failure;
mod protos_pane;
mod request_editor;
mod response_pane;
mod runner_pane;
mod search_pane;
mod select;
mod session;
mod settings;
mod shell;
mod shortcuts;
mod sidebar;
mod sidebar_connections;
mod sidebar_flows;
mod sidebar_sections;
mod sql_editor;
mod sql_view;
mod stream_viewer;
mod style;
mod suggest;
mod tab_strip;
mod token_box;
mod update;
mod variables_pane;
mod virtual_rows;
mod workspace;

fn main() {
    std::panic::set_hook(Box::new(|info| bridge::report_panic(&format!("panicked: {info}"))));
    dioxus::launch(shell::App);
}
