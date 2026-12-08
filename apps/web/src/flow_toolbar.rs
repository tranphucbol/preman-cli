//! The flow tab's floating toolbar, centred under the canvas: undo and redo, fit and auto
//! layout, Run with its options, the run history and the block menu.

use dioxus::prelude::*;
use protocol::flow::{FlowEditOp, KindDescriptor, PaletteGroup};

use crate::controls::{Choice, Labelled, Select, Tier};
use crate::dom;
use crate::flow_canvas::{INSET, SceneMemo, fit};
use crate::flow_editor::{FlowState, Popup, cancel_flow, group_glyph, kind_glyph};
use crate::flow_problems::{ProblemsPopover, try_run};
use crate::icons::{self, ICON_SIZE, MARK_SIZE, glyph};
use crate::model::flow::edit::node_position;
use crate::model::flow::view::arrange;
use crate::session::SessionStore;
use crate::shell::FIELD;
use crate::workspace::WorkspaceStore;

const BAR: &str = "absolute left-1/2 z-chrome flex -translate-x-1/2 items-center gap-1 rounded-md border border-line bg-panel p-1 shadow-float";
const TOOL: &str = "inline-flex h-control shrink-0 items-center justify-center gap-1.5 rounded-sm px-1.5 text-xs text-ink-dim hover:bg-hover hover:text-ink disabled:text-ink-faint disabled:hover:bg-transparent aria-pressed:bg-selected aria-pressed:text-ink";
const DIVIDER: &str = "mx-1 h-4 w-px shrink-0 bg-line";
const RUN: &str = "inline-flex h-control items-center gap-1.5 rounded-l-sm bg-accent pr-2.5 pl-2 text-xs font-medium text-canvas hover:bg-accent/85 disabled:bg-control disabled:text-ink-faint";
const RUN_OPTIONS: &str = "inline-flex h-control items-center rounded-r-sm border-l border-canvas/40 bg-accent px-1 text-canvas hover:bg-accent/85";
const CANCEL: &str = "inline-flex h-control items-center gap-1.5 rounded-sm border border-line-strong bg-control px-2.5 text-xs text-ink hover:bg-hover";
const POPUP: &str =
    "absolute bottom-full mb-2 flex flex-col rounded-popover border border-line-strong bg-panel shadow-popover";
const BLOCK_ROW: &str = "flex h-row w-full items-center gap-2 rounded-sm px-2 text-left text-xs text-ink hover:bg-hover focus-visible:bg-hover outline-none";
/// A block in the menu reads like Postman's tile: the glyph in its own square, the title, and one
/// line saying what the block does.
const BLOCK_TILE: &str = "flex w-full items-center gap-2 rounded-sm px-2 py-1 text-left hover:bg-hover focus-visible:bg-hover outline-none disabled:hover:bg-transparent";
const TILE_GLYPH: &str = "flex size-control shrink-0 items-center justify-center rounded-sm bg-control";
const GROUP_LABEL: &str = "flex h-control items-center px-2 text-2xs text-ink-faint";
const NOT_BUILT: &str = "Not built yet";
const NO_SCENARIO: &str = "";
const NO_ENVIRONMENT: &str = "\u{0}none";
const TAB_BAR_ENVIRONMENT: &str = "\u{0}unchosen";
const MS_PER_SECOND: f64 = 1000.0;
/// Below this canvas width the toolbar drops auto layout and the text tool and shows "+ Block"
/// as its glyph, so it never runs past the canvas's edges.
const COMPACT_BELOW: f64 = 560.0;

/// The block menu's groups, in the order Postman's own menu lists them.
const GROUPS: [(PaletteGroup, &str); 7] = [
    (PaletteGroup::Requests, "Requests"),
    (PaletteGroup::Logic, "Logic"),
    (PaletteGroup::Looping, "Looping"),
    (PaletteGroup::Data, "Data"),
    (PaletteGroup::Output, "Output"),
    (PaletteGroup::Messaging, "Messaging"),
    (PaletteGroup::Callbacks, "Callbacks"),
];

#[component]
pub fn Toolbar(bottom: f64) -> Element {
    let mut state = use_context::<FlowState>();
    let session = use_context::<SessionStore>();
    let workspace = use_context::<WorkspaceStore>();
    let scene = use_context::<SceneMemo>().0;
    let file = state.node_id.read().clone();
    let running = session.flow_runs.read().live(&file).is_some();
    // A flow with problems still offers Run: pressing it lists what to fix. Only a file the
    // engine cannot read at all has nothing to run.
    let compiles =
        state.error.read().is_none() && state.draft.read().as_ref().is_some_and(|draft| draft.view.is_some());
    let popup = (state.popup)();
    let can_undo = !state.undo.read().is_empty();
    let can_redo = !state.redo.read().is_empty();
    let drawer = (state.drawer)();
    let compact = state.size.read().0 < COMPACT_BELOW;
    let mut toggle = move |which: Popup| {
        let open = *state.popup.peek();
        state.popup.set(if open == Some(which) { None } else { Some(which) });
    };
    let cancel_file = file.clone();

    rsx! {
        div {
            id: "flow-toolbar",
            class: BAR,
            style: "bottom: {bottom + INSET}px",
            role: "toolbar",
            "aria-label": "Flow",
            onpointerdown: move |event| event.stop_propagation(),
            onkeydown: move |event: KeyboardEvent| {
                if event.key() == Key::Escape && state.popup.peek().is_some() {
                    event.stop_propagation();
                    state.popup.set(None);
                }
            },
            button {
                id: "flow-undo",
                r#type: "button",
                class: TOOL,
                title: "Undo",
                "aria-label": "Undo",
                disabled: !can_undo,
                onclick: move |_| state.undo(session, workspace),
                {glyph(icons::UNDO, ICON_SIZE, "")}
            }
            button {
                id: "flow-redo",
                r#type: "button",
                class: TOOL,
                title: "Redo",
                "aria-label": "Redo",
                disabled: !can_redo,
                onclick: move |_| state.redo(session, workspace),
                {glyph(icons::REDO, ICON_SIZE, "")}
            }
            span { class: DIVIDER }
            button {
                id: "flow-fit",
                r#type: "button",
                class: TOOL,
                title: "Fit to view",
                "aria-label": "Fit to view",
                onclick: move |_| fit(state, scene),
                {glyph(icons::FIT, ICON_SIZE, "")}
            }
            if !compact {
                button {
                    id: "flow-arrange",
                    r#type: "button",
                    class: TOOL,
                    title: "Auto layout",
                    "aria-label": "Auto layout",
                    onclick: move |_| {
                        let ops = arrange_ops(state, &scene.peek());
                        state.edit(session, workspace, ops);
                        fit(state, scene);
                    },
                    {glyph(icons::AUTO_LAYOUT, ICON_SIZE, "")}
                }
            }
            span { class: DIVIDER }
            if running {
                button {
                    id: "flow-cancel",
                    r#type: "button",
                    class: CANCEL,
                    onclick: move |_| cancel_flow(session, &cancel_file),
                    {glyph(icons::STOP, MARK_SIZE, "")}
                    "Cancel"
                }
            } else {
                div { class: "relative flex items-center",
                    button {
                        id: "flow-run",
                        r#type: "button",
                        class: RUN,
                        title: "Run (Cmd+Enter)",
                        disabled: !compiles,
                        onclick: move |_| try_run(state, session, &scene.peek()),
                        {glyph(icons::PLAY, MARK_SIZE, "")}
                        "Run"
                    }
                    button {
                        id: "flow-run-options",
                        r#type: "button",
                        class: RUN_OPTIONS,
                        title: "Run options",
                        "aria-label": "Run options",
                        "aria-expanded": "{popup == Some(Popup::RunOptions)}",
                        onclick: move |_| toggle(Popup::RunOptions),
                        {glyph(icons::CARET_DOWN, MARK_SIZE, "")}
                    }
                    if popup == Some(Popup::RunOptions) {
                        RunOptions {}
                    }
                    if popup == Some(Popup::RunProblems) {
                        ProblemsPopover { over_run: true }
                    }
                }
            }
            span { class: DIVIDER }
            button {
                id: "flow-history",
                r#type: "button",
                class: TOOL,
                title: "Run history",
                "aria-label": "Run history",
                "aria-pressed": "{drawer}",
                onclick: move |_| state.drawer.set(!drawer),
                {glyph(icons::HISTORY, ICON_SIZE, "")}
            }
            span { class: DIVIDER }
            div { class: "relative flex items-center",
                button {
                    id: "flow-add-block",
                    r#type: "button",
                    class: TOOL,
                    "aria-expanded": "{popup == Some(Popup::Blocks)}",
                    "aria-haspopup": "menu",
                    "aria-label": "Add a block",
                    title: "Add a block",
                    onclick: move |_| toggle(Popup::Blocks),
                    {glyph(icons::ADD, ICON_SIZE, "")}
                    if !compact {
                        "Block"
                    }
                }
                if popup == Some(Popup::Blocks) {
                    Blocks {}
                }
            }
            if !compact {
                button {
                    r#type: "button",
                    class: TOOL,
                    title: "Text annotations are not built yet",
                    "aria-label": "Text annotation",
                    disabled: true,
                    {glyph(icons::TEXT, ICON_SIZE, "")}
                }
            }
        }
    }
}

/// Auto layout as move ops: only the nodes that move.
fn arrange_ops(state: FlowState, scene: &crate::model::flow::view::Scene) -> Vec<FlowEditOp> {
    let draft = state.draft.peek();
    let Some(draft) = draft.as_ref() else {
        return Vec::new();
    };
    arrange(scene)
        .into_iter()
        .filter(|(node, pos)| node_position(&draft.doc, node).is_none_or(|old| old.x != pos.x || old.y != pos.y))
        .map(|(node, pos)| FlowEditOp::MoveNode { node, pos })
        .collect()
}

/// The menu of blocks a flow can hold, from the kinds' descriptors only.
#[component]
fn Blocks() -> Element {
    let session = use_context::<SessionStore>();
    let mut query = use_signal(String::new);
    use_effect(move || {
        spawn(async move {
            dom::next_frame_within().await;
            dom::focus("#flow-block-search");
        });
    });
    let kinds = session.flow_kinds.read().clone().unwrap_or_default();
    let needle = query.read().trim().to_lowercase();
    let matches = |kind: &KindDescriptor| {
        needle.is_empty()
            || kind.title.to_lowercase().contains(&needle)
            || kind.type_id.to_lowercase().contains(&needle)
            || kind.blurb.to_lowercase().contains(&needle)
    };
    let groups: Vec<(PaletteGroup, &str, Vec<KindDescriptor>)> = GROUPS
        .iter()
        .map(|(group, label)| {
            let listed = kinds
                .iter()
                .filter(|kind| kind.group == *group && matches(kind))
                .cloned()
                .collect();
            (*group, *label, listed)
        })
        .filter(|(_, _, listed): &(PaletteGroup, &str, Vec<KindDescriptor>)| !listed.is_empty() || needle.is_empty())
        .collect();

    rsx! {
        div {
            id: "flow-blocks",
            class: "{POPUP} right-0 max-h-96 w-72",
            role: "menu",
            "aria-label": "Blocks",
            div { class: "shrink-0 border-b border-line p-2",
                input {
                    id: "flow-block-search",
                    class: FIELD,
                    r#type: "search",
                    placeholder: "Search blocks",
                    "aria-label": "Search blocks",
                    value: "{query}",
                    oninput: move |event| query.set(event.value()),
                }
            }
            div { class: "min-h-0 flex-1 overflow-y-auto p-1",
                for (group, label, listed) in groups {
                    div { key: "{label}", role: "group", "aria-label": label,
                        div { class: GROUP_LABEL, "{label}" }
                        if listed.is_empty() {
                            div { class: "{BLOCK_ROW} text-ink-faint hover:bg-transparent", "aria-disabled": "true",
                                {glyph(group_glyph(group).0, ICON_SIZE, "text-ink-faint")}
                                "{NOT_BUILT}"
                            }
                        }
                        for kind in listed {
                            BlockRow { key: "{kind.type_id}", kind: kind.clone() }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn BlockRow(kind: KindDescriptor) -> Element {
    let mut state = use_context::<FlowState>();
    let session = use_context::<SessionStore>();
    let workspace = use_context::<WorkspaceStore>();
    let (path, tint) = kind_glyph(&kind);
    let type_id = kind.type_id.to_string();
    let title = kind.title.to_string();
    let blurb = kind.blurb.to_string();
    let built = kind.feature.is_none();
    rsx! {
        button {
            r#type: "button",
            role: "menuitem",
            class: BLOCK_TILE,
            "data-kind": "{type_id}",
            title: "{blurb}",
            disabled: !built,
            onclick: move |_| {
                state.popup.set(None);
                let at = state.centre();
                state.add_node(session, workspace, &type_id, at, None);
            },
            span { class: TILE_GLYPH,
                {glyph(path, ICON_SIZE, if built { tint } else { "text-ink-faint" })}
            }
            span { class: "flex min-w-0 flex-1 flex-col",
                span { class: if built { "truncate text-xs text-ink" } else { "truncate text-xs text-ink-faint" }, "{title}" }
                if !built {
                    span { class: "truncate text-2xs text-ink-faint", "{NOT_BUILT}" }
                } else if !blurb.is_empty() {
                    span { class: "truncate text-2xs text-ink-faint", "{blurb}" }
                }
            }
        }
    }
}

/// Scenario, environment and timeout the next run takes.
#[component]
fn RunOptions() -> Element {
    let state = use_context::<FlowState>();
    let session = use_context::<SessionStore>();
    let workspace = use_context::<WorkspaceStore>();
    let file = state.node_id.read().clone();
    let scenarios = state
        .draft
        .read()
        .as_ref()
        .and_then(|draft| draft.view.as_ref())
        .map(|view| view.scenarios.clone())
        .unwrap_or_default();
    let scenario = session.flow_scenarios.read().get(&file).cloned().unwrap_or_default();
    let mut scenario_choices = vec![Choice::new(NO_SCENARIO, "No scenario")];
    scenario_choices.extend(
        scenarios
            .iter()
            .map(|scenario| Choice::new(scenario.id.clone(), scenario.name.clone())),
    );

    let environment = match session.environment.read().clone() {
        None => TAB_BAR_ENVIRONMENT.to_owned(),
        Some(None) => NO_ENVIRONMENT.to_owned(),
        Some(Some(name)) => name,
    };
    let mut environment_choices = Vec::new();
    if environment == TAB_BAR_ENVIRONMENT {
        environment_choices.push(Choice {
            disabled: true,
            ..Choice::new(TAB_BAR_ENVIRONMENT, "Choose an environment")
        });
    }
    environment_choices.push(Choice::new(NO_ENVIRONMENT, "No environment"));
    environment_choices.extend(
        workspace
            .environments
            .read()
            .iter()
            .map(|environment| Choice::new(environment.name.clone(), environment.name.clone())),
    );

    let timeout = session
        .flow_timeouts
        .read()
        .get(&file)
        .map(|ms| format!("{}", *ms as f64 / MS_PER_SECOND))
        .unwrap_or_default();
    let scenario_file = file.clone();
    let timeout_file = file.clone();

    rsx! {
        div {
            id: "flow-run-panel",
            class: "{POPUP} left-1/2 w-72 -translate-x-1/2 gap-3 p-gutter",
            role: "dialog",
            "aria-label": "Run options",
            if !scenarios.is_empty() {
                Labelled { label: "Scenario".to_owned(), id: "flow-scenario".to_owned(),
                    Select {
                        id: "flow-scenario",
                        label: "Scenario",
                        tier: Tier::Content,
                        full: true,
                        value: scenario,
                        choices: scenario_choices,
                        on_change: move |picked: String| {
                            let mut scenarios = session.flow_scenarios;
                            if picked.is_empty() {
                                scenarios.write().remove(&scenario_file);
                            } else {
                                scenarios.write().insert(scenario_file.clone(), picked);
                            }
                        },
                    }
                }
            }
            Labelled { label: "Environment".to_owned(), id: "flow-environment".to_owned(),
                Select {
                    id: "flow-environment",
                    label: "Environment",
                    tier: Tier::Content,
                    full: true,
                    value: environment,
                    choices: environment_choices,
                    on_change: move |picked: String| match picked.as_str() {
                        NO_ENVIRONMENT => session.choose_environment(None),
                        TAB_BAR_ENVIRONMENT => {}
                        _ => session.choose_environment(Some(picked)),
                    },
                }
            }
            Labelled {
                label: "Timeout in seconds".to_owned(),
                id: "flow-timeout".to_owned(),
                hint: Some("Empty runs until the flow ends.".to_owned()),
                input {
                    id: "flow-timeout",
                    class: FIELD,
                    r#type: "number",
                    min: "0",
                    step: "any",
                    value: "{timeout}",
                    oninput: move |event| {
                        let mut timeouts = session.flow_timeouts;
                        match event.value().trim().parse::<f64>() {
                            Ok(seconds) if seconds > 0.0 => {
                                timeouts.write().insert(timeout_file.clone(), (seconds * MS_PER_SECOND).round() as u64);
                            }
                            _ => {
                                timeouts.write().remove(&timeout_file);
                            }
                        }
                    },
                }
            }
        }
    }
}
