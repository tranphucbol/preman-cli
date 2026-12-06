//! The right sidebar's views besides the inspector: the flow's settings, its inputs and
//! scenarios, an outline of its blocks and its runs.

use dioxus::prelude::*;
use protocol::flow::FlowView;
use serde_json::Value;

use crate::controls::{IconButton, hint};
use crate::flow_canvas::{SceneMemo, centre_node, outline};
use crate::flow_drawer::{pick_run, run_choices};
use crate::flow_editor::{FlowState, Selection};
use crate::icons::{self, ICON_SIZE, glyph};
use crate::model::flow::problem::readable;
use crate::session::SessionStore;
use crate::shell::AppearanceStore;

const HEADER: &str = "flex h-tab shrink-0 items-center gap-2 border-b border-line pr-1 pl-gutter";
const BODY: &str = "flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto p-gutter";
const TERM: &str = "text-2xs text-ink-dim";
const VALUE: &str = "min-w-0 break-words text-xs text-ink";
/// A scenario: its id, its name and its data as key and value.
type Scenario = (String, String, Vec<(String, String)>);

const ROW: &str = "flex h-row w-full min-w-0 items-center gap-2 rounded-sm px-2 text-left text-xs";

#[component]
fn PanelHeader(title: &'static str) -> Element {
    let mut state = use_context::<FlowState>();
    rsx! {
        div { class: HEADER,
            h2 { class: "min-w-0 flex-1 truncate text-sm font-semibold text-ink", "{title}" }
            IconButton {
                label: "Close the panel".to_owned(),
                onclick: move |_| state.panel.set(None),
                {glyph(icons::CLOSE, ICON_SIZE, "")}
            }
        }
    }
}

fn text_of(doc: &Value, pointer: &str) -> String {
    doc.pointer(pointer)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

#[component]
pub fn SettingsPanel() -> Element {
    let state = use_context::<FlowState>();
    let session = use_context::<SessionStore>();
    let kinds = session.flow_kinds.read().clone().unwrap_or_default();
    let draft = state.draft.read();
    let Some(draft) = draft.as_ref() else {
        return rsx! {};
    };
    let name = draft
        .view
        .as_ref()
        .map(|view| view.name.clone())
        .unwrap_or_else(|| text_of(&draft.doc, "/name"));
    let description = text_of(&draft.doc, "/description");
    let file = state.node_id.read().clone();
    let said = |list: fn(&FlowView) -> &Vec<String>| {
        draft.view.as_ref().map_or_else(Vec::new, |view| {
            list(view)
                .iter()
                .map(|problem| readable(problem, view, &kinds))
                .collect::<Vec<_>>()
        })
    };
    let problems = said(|view| &view.problems);
    let warnings = said(|view| &view.warnings);
    let hash = draft
        .view
        .as_ref()
        .map(|view| view.graph_hash.clone())
        .unwrap_or_default();
    rsx! {
        div { id: "flow-settings", class: "flex min-h-0 flex-1 flex-col",
            PanelHeader { title: "Flow settings" }
            dl { class: BODY,
                div { class: "flex flex-col gap-1",
                    dt { class: TERM, "Name" }
                    dd { class: VALUE, "{name}" }
                }
                div { class: "flex flex-col gap-1",
                    dt { class: TERM, "File" }
                    dd { class: "{VALUE} font-mono", "{file}" }
                }
                if !description.is_empty() {
                    div { class: "flex flex-col gap-1",
                        dt { class: TERM, "Description" }
                        dd { class: VALUE, "{description}" }
                    }
                }
                if !hash.is_empty() {
                    div { class: "flex flex-col gap-1",
                        dt { class: TERM, "Graph" }
                        dd { class: "{VALUE} font-mono text-ink-dim", "{hash}" }
                    }
                }
                div { class: "flex flex-col gap-1",
                    dt { class: TERM, "Problems" }
                    if problems.is_empty() {
                        dd { class: "text-xs text-ink-faint", "None" }
                    }
                    for problem in problems {
                        dd { class: "{VALUE} text-danger", "{problem}" }
                    }
                }
                if !warnings.is_empty() {
                    div { class: "flex flex-col gap-1",
                        dt { class: TERM, "Warnings" }
                        for warning in warnings {
                            dd { class: "{VALUE} text-warn", "{warning}" }
                        }
                    }
                }
            }
        }
    }
}

/// The flow's inputs, as the Start block declares them, and the scenarios that fill them.
#[component]
pub fn VariablesPanel() -> Element {
    let state = use_context::<FlowState>();
    let session = use_context::<SessionStore>();
    let draft = state.draft.read();
    let Some(draft) = draft.as_ref() else {
        return rsx! {};
    };
    let file = state.node_id.read().clone();
    let chosen = session.flow_scenarios.read().get(&file).cloned();
    let scenarios: Vec<Scenario> = draft
        .doc
        .pointer("/flow/scenarios")
        .and_then(Value::as_object)
        .map(|scenarios| {
            scenarios
                .iter()
                .map(|(id, scenario)| {
                    let name = scenario.get("name").and_then(Value::as_str).unwrap_or(id).to_owned();
                    let data = scenario
                        .get("data")
                        .and_then(Value::as_object)
                        .map(|data| {
                            data.values()
                                .map(|item| {
                                    let key = item.get("key").and_then(Value::as_str).unwrap_or_default().to_owned();
                                    let value = match item.get("value") {
                                        Some(Value::String(text)) => text.clone(),
                                        Some(other) => other.to_string(),
                                        None => String::new(),
                                    };
                                    (key, value)
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    (id.clone(), name, data)
                })
                .collect()
        })
        .unwrap_or_default();
    rsx! {
        div { id: "flow-variables", class: "flex min-h-0 flex-1 flex-col",
            PanelHeader { title: "Inputs and scenarios" }
            div { class: BODY,
                if scenarios.is_empty() {
                    p { class: "text-xs text-ink-faint", "This flow has no scenarios. Its inputs come from the Start block." }
                }
                for (id, name, data) in scenarios {
                    section { key: "{id}", class: "flex flex-col gap-1.5", "data-scenario": "{id}",
                        h3 { class: "flex items-center gap-2 text-xs font-medium text-ink",
                            "{name}"
                            if chosen.as_deref() == Some(id.as_str()) {
                                span { class: "text-2xs text-ink-faint", "used by Run" }
                            }
                        }
                        div { class: "flex flex-col rounded-sm border border-line",
                            for (key, value) in data {
                                div { class: "flex min-h-row items-center gap-3 border-b border-line px-2 last:border-b-0",
                                    span { class: "w-24 shrink-0 truncate font-mono text-2xs text-ink-dim", "{key}" }
                                    span { class: "min-w-0 flex-1 truncate font-mono text-2xs text-ink", title: "{value}", "{value}" }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Every block in reading order; a click selects it and brings it into view.
#[component]
pub fn OutlinePanel() -> Element {
    let state = use_context::<FlowState>();
    let scene = use_context::<SceneMemo>().0;
    let row = use_context::<AppearanceStore>().preferences.read().density.tokens().row;
    let selected = state.selected.read().clone();
    let items = {
        let draft = state.draft.read();
        match draft.as_ref().and_then(|draft| draft.view.as_ref()) {
            Some(view) => outline(&scene.read(), view, row),
            None => Vec::new(),
        }
    };
    rsx! {
        div { id: "flow-outline", class: "flex min-h-0 flex-1 flex-col",
            PanelHeader { title: "Outline" }
            div { class: "flex min-h-0 flex-1 flex-col overflow-y-auto p-1", role: "list",
                for (id, title) in items {
                    button {
                        key: "{id}",
                        r#type: "button",
                        role: "listitem",
                        "data-outline": "{id}",
                        class: if selected.has(&id) { "{ROW} bg-selected text-ink" } else { "{ROW} text-ink hover:bg-hover" },
                        onclick: move |_| {
                            state.select(Selection::Nodes(vec![id.clone()]));
                            centre_node(state, &scene.peek(), &id);
                        },
                        span { class: "min-w-0 truncate", "{title}" }
                    }
                }
            }
        }
    }
}

/// This flow's runs, newest first; a click shows one in the drawer and on the canvas.
#[component]
pub fn RunsPanel() -> Element {
    let mut state = use_context::<FlowState>();
    let session = use_context::<SessionStore>();
    let (choices, value) = run_choices(state, session);
    rsx! {
        div { id: "flow-runs", class: "flex min-h-0 flex-1 flex-col",
            PanelHeader { title: "Runs" }
            if choices.is_empty() {
                {hint("No runs yet. Run the flow and it shows here.")}
            }
            div { class: "flex min-h-0 flex-1 flex-col overflow-y-auto p-1", role: "list",
                for choice in choices {
                    button {
                        key: "{choice.value}",
                        r#type: "button",
                        role: "listitem",
                        "data-run": "{choice.value}",
                        class: if choice.value == value { "{ROW} bg-selected text-ink" } else { "{ROW} text-ink hover:bg-hover" },
                        onclick: move |_| {
                            pick_run(state, session, &choice.value);
                            state.drawer.set(true);
                        },
                        span { class: "min-w-0 truncate", "{choice.label}" }
                    }
                }
            }
        }
    }
}
