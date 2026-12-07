//! A variable fed by a wire, and the popover that picks what it reads of the wire's value.

use std::collections::{HashSet, VecDeque};

use dioxus::prelude::*;
use protocol::flow::{FlowEditOp, KindDescriptor};
use protocol::{EngineCall, NodeDocument, VariableView};
use serde_json::{Map, Value};

use crate::bridge;
use crate::controls::{Button, Tier, Variant};
use crate::flow_canvas::{INSET, SceneMemo};
use crate::flow_editor::{FlowState, Picking, shown_run};
use crate::flow_packet::packet_shown;
use crate::icons::{self, ICON_SIZE, glyph};
use crate::menu::{ContextMenu, Entry};
use crate::model::flow::pick::{self, Reading, Row};
use crate::model::flow::view::{Hit, Scene, Sections};
use crate::popover::Anchor;
use crate::session::SessionStore;
use crate::shell::FIELD;
use crate::token_box::session_environment;
use crate::workspace::WorkspaceStore;

/// What a variable made by a dropped wire is called until a key is picked.
const FRESH_NAME: &str = "value";
/// What one added by hand is called until it is renamed.
const ADDED_NAME: &str = "variable";
const PICKER_WIDTH: f64 = 320.0;
/// The most the picker is tall, so it is kept whole inside the canvas.
const PICKER_HEIGHT: f64 = 420.0;
/// How far right of the port it opens from.
const PORT_GAP: f64 = 16.0;
const ROW_INDENT: f64 = 12.0;
const ROW_PAD: f64 = 8.0;
const NO_RUN: &str = "Run the flow once to pick from what it gives, or type the path.";
const NO_WIRE: &str = "Wire an output to this variable to pick from what it gives.";
const NAMED_REQUEST_VARIABLE: &str = "The request uses these and nothing sets them:";

const PICKER: &str =
    "absolute z-menu flex flex-col overflow-hidden rounded-popover border border-line-strong bg-panel shadow-popover";
const PICK_ROW: &str =
    "flex h-row w-full min-w-0 items-center gap-2 rounded-xs pr-2 text-left font-mono text-2xs hover:bg-hover";
const PICK_ROW_ON: &str =
    "flex h-row w-full min-w-0 items-center gap-2 rounded-xs bg-selected pr-2 text-left font-mono text-2xs";
const QUICK: &str = "h-control shrink-0 rounded-sm border border-line px-1.5 font-mono text-2xs text-ink-dim hover:border-accent hover:text-ink";
const LABEL: &str = "flex flex-col gap-1 px-3 pt-2 text-xs text-ink-dim";

/// A node's kind and config as the draft holds them.
fn kind_and_config<'k>(
    state: FlowState,
    kinds: &'k [KindDescriptor],
    node: &str,
) -> Option<(&'k KindDescriptor, Value)> {
    let draft = state.draft.peek();
    let entry = draft.as_ref()?.doc.get("flow")?.get("nodes")?.get(node)?;
    let type_id = entry.get("type")?.as_str()?;
    let kind = kinds.iter().find(|kind| kind.reads(type_id))?;
    let config = entry
        .get("config")
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));
    Some((kind, config))
}

/// The edit a wire dropped from `source`'s `port` makes, and the variable it opens the picker
/// on. A drop on a variable's port wires it, turning a variable that holds its own value into
/// one that reads; a drop on the card of a kind whose variables read makes a new one for it. A
/// drop on a variable the request uses that the list has no entry for writes the entry, named
/// after the variable, as Postman keeps it.
pub fn feed(
    state: FlowState,
    kinds: &[KindDescriptor],
    source: &str,
    port: &str,
    hit: Option<Hit>,
) -> Option<(Vec<FlowEditOp>, Option<Picking>)> {
    if let Some(Hit::Input(target, target_port)) = &hit
        && target != source
        && let Some((kind, config)) = kind_and_config(state, kinds, target)
        && let Some(reading) = Reading::of(kind)
        && let Some(name) = reading.used(target_port)
    {
        let item = state.new_id();
        let ops = vec![
            reading.add(target, &config, &item, name, ""),
            FlowEditOp::Connect {
                id: Some(state.new_id()),
                source: source.to_owned(),
                source_port: port.to_owned(),
                target: target.clone(),
                target_port: reading.port(&item),
            },
        ];
        let picking = Picking {
            node: target.clone(),
            item,
            fresh: true,
            created: false,
        };
        return Some((ops, Some(picking)));
    }
    match hit {
        Some(Hit::Input(target, target_port)) if target != source => {
            let mut ops = Vec::new();
            let mut picking = None;
            if let Some((kind, config)) = kind_and_config(state, kinds, &target)
                && let Some(reading) = Reading::of(kind)
                && let Some(item) = reading.id_of(&target_port)
                && let Some(entry) = reading.entry(&config, item)
            {
                if !reading.reads(&entry) {
                    ops.extend(reading.set_reads(&target, &config, item, true));
                }
                picking = Some(Picking {
                    node: target.clone(),
                    item: item.to_owned(),
                    fresh: true,
                    created: false,
                });
            }
            ops.push(FlowEditOp::Connect {
                id: Some(state.new_id()),
                source: source.to_owned(),
                source_port: port.to_owned(),
                target,
                target_port,
            });
            Some((ops, picking))
        }
        Some(Hit::Node(target)) if target != source => {
            let (kind, config) = kind_and_config(state, kinds, &target)?;
            let reading = Reading::of(kind)?;
            let item = state.new_id();
            let name = pick::suggest_name(FRESH_NAME, &[], &reading.names(&config));
            let ops = vec![
                reading.add(&target, &config, &item, &name, ""),
                FlowEditOp::Connect {
                    id: Some(state.new_id()),
                    source: source.to_owned(),
                    source_port: port.to_owned(),
                    target: target.clone(),
                    target_port: reading.port(&item),
                },
            ];
            Some((
                ops,
                Some(Picking {
                    node: target,
                    item,
                    fresh: true,
                    created: true,
                }),
            ))
        }
        _ => None,
    }
}

/// Makes `ops` and, when the edit took, opens the picker on the variable it wired.
pub fn wire(
    mut state: FlowState,
    session: SessionStore,
    workspace: WorkspaceStore,
    ops: Vec<FlowEditOp>,
    picking: Option<Picking>,
) {
    let before = state.undo.peek().len();
    state.edit(session, workspace, ops);
    if state.undo.peek().len() > before
        && let Some(picking) = picking
    {
        state.picking.set(Some(picking));
    }
}

/// The card's "+ Add variable": a variable that reads, waiting for its wire.
pub fn add_variable(state: FlowState, session: SessionStore, workspace: WorkspaceStore, node: &str) {
    let kinds = FlowState::kinds(session);
    let Some((kind, config)) = kind_and_config(state, &kinds, node) else {
        return;
    };
    let Some(reading) = Reading::of(kind) else {
        return;
    };
    let item = state.new_id();
    let name = pick::suggest_name(ADDED_NAME, &[], &reading.names(&config));
    state.edit(session, workspace, vec![reading.add(node, &config, &item, &name, "")]);
}

/// Opens the picker on a variable already there, from its chip.
pub fn repick(mut state: FlowState, node: &str, item: &str) {
    state.picking.set(Some(Picking {
        node: node.to_owned(),
        item: item.to_owned(),
        fresh: false,
        created: false,
    }));
}

/// Writes the picked path (and name); a pick that came with its wire is undone with it.
fn confirm(mut state: FlowState, session: SessionStore, workspace: WorkspaceStore, path: &str, name: &str) {
    let Some(picking) = state.picking.peek().clone() else {
        return;
    };
    let kinds = FlowState::kinds(session);
    if let Some((kind, config)) = kind_and_config(state, &kinds, &picking.node)
        && let Some(reading) = Reading::of(kind)
    {
        let name = Some(name.trim()).filter(|name| !name.is_empty());
        let before = state.undo.peek().len();
        if let Some(op) = reading.set_path(&picking.node, &config, &picking.item, path.trim(), name) {
            state.edit(session, workspace, vec![op]);
        }
        if picking.fresh && state.undo.peek().len() == before + 1 {
            state.join_last();
        }
    }
    state.picking.set(None);
}

/// Closes the picker; one that came with its wire takes the wire (and its variable) back.
pub fn cancel(mut state: FlowState, session: SessionStore, workspace: WorkspaceStore) {
    let picking = state.picking.take();
    if picking.is_some_and(|picking| picking.fresh) {
        state.retract(session, workspace);
    }
}

/// The `{{variables}}` a request uses that nothing sets for it, but the variables `own` names.
async fn unset_of(session: SessionStore, request: String, own: Vec<String>) -> Vec<String> {
    let Ok(document) = bridge::engine::<NodeDocument>(EngineCall::ReadNode {
        node_id: request.clone(),
    })
    .await
    else {
        return Vec::new();
    };
    let used = pick::variables_of(&document.text);
    let call = EngineCall::Variables {
        environment: session_environment(session),
        at: Some(request),
    };
    let set: HashSet<String> = match bridge::engine::<VariableView>(call).await {
        Ok(view) => view
            .bindings
            .into_iter()
            .filter(|binding| !binding.value.is_empty())
            .map(|binding| binding.key)
            .collect(),
        Err(_) => HashSet::new(),
    };
    used.into_iter()
        .filter(|name| !set.contains(name) && !own.contains(name))
        .collect()
}

/// "Select from <block>": the value the wire last brought as a tree to pick a path from, the
/// path itself with completions, and the variable's name.
#[component]
pub fn PathPicker() -> Element {
    let picking = state_picking();
    match picking {
        Some(picking) => {
            let key = format!("{}-{}", picking.node, picking.item);
            rsx! {
                for picking in std::iter::once(picking) {
                    Picker { key: "{key}", picking }
                }
            }
        }
        None => rsx! {},
    }
}

fn state_picking() -> Option<Picking> {
    let state = use_context::<FlowState>();
    state.picking.read().clone()
}

#[component]
fn Picker(picking: Picking) -> Element {
    let state = use_context::<FlowState>();
    let session = use_context::<SessionStore>();
    let workspace = use_context::<WorkspaceStore>();
    let SceneMemo(scene) = use_context::<SceneMemo>();
    let kinds = FlowState::kinds(session);
    let found = kind_and_config(state, &kinds, &picking.node);
    let reading = found.as_ref().and_then(|(kind, _)| Reading::of(kind));
    let config = found.as_ref().map(|(_, config)| config.clone()).unwrap_or(Value::Null);
    let entry = reading.and_then(|reading| reading.entry(&config, &picking.item));
    let own_names = reading
        .map(|reading| reading.names(&config))
        .unwrap_or_default()
        .into_iter()
        .filter(|name| {
            Some(name)
                != entry
                    .as_ref()
                    .zip(reading)
                    .map(|(entry, reading)| reading.name(entry))
                    .as_ref()
        })
        .collect::<Vec<_>>();
    let request = found.as_ref().and_then(|(kind, config)| {
        let field = Sections::of(kind).request?;
        config.get(field.key.as_ref())?.get("path")?.as_str().map(str::to_owned)
    });
    let initial_path = entry
        .as_ref()
        .zip(reading)
        .map(|(entry, reading)| reading.value(entry))
        .unwrap_or_default();
    let initial_name = entry
        .as_ref()
        .zip(reading)
        .map(|(entry, reading)| reading.name(entry))
        .unwrap_or_default();
    let mut path = use_signal(|| initial_path);
    let mut name = use_signal(|| initial_name);
    let mut named = use_signal(|| !picking.created);
    let mut filter = use_signal(String::new);
    let unset_own = own_names.clone();
    let unset = use_resource(move || {
        let request = request.clone();
        let own = unset_own.clone();
        async move {
            match request {
                Some(request) => unset_of(session, request, own).await,
                None => Vec::new(),
            }
        }
    });
    let unset = unset.read().clone().unwrap_or_default();

    let port = reading.map(|reading| reading.port(&picking.item)).unwrap_or_default();
    let scene = scene.read();
    let wire = scene
        .edges
        .iter()
        .rev()
        .find(|edge| edge.target == picking.node && edge.target_port == port)
        .map(|edge| (edge.source.clone(), edge.source_port.clone()));
    let draft = state.draft.read();
    let title_of = |id: &str| {
        draft
            .as_ref()
            .and_then(|draft| draft.view.as_ref())
            .and_then(|view| view.nodes.iter().find(|node| node.id == id))
            .map_or_else(|| id.to_owned(), |node| node.title.clone())
    };
    let source_title = wire.as_ref().map(|(source, _)| title_of(source));
    drop(draft);
    let value = wire.as_ref().and_then(|(source, source_port)| {
        let runs = session.flow_runs.read();
        let replayed = state.replayed.read();
        let file = state.node_id.read();
        let run = shown_run(&runs, &replayed, &state.pick.read(), &file)?;
        let fold = match *state.scrub.read() {
            Some(seq) => run.at(seq),
            None => run.fold.clone(),
        };
        let packet = fold
            .latest(source)?
            .emitted
            .iter()
            .find(|(port, _)| port == source_port)?
            .1
            .clone();
        Some(packet_shown(session, workspace, run, &packet).json())
    });
    let rows = value.as_ref().map(pick::rows).unwrap_or_default();
    let typed = path();
    let completions = pick::completions(&rows, &typed);
    let filter_text = filter();
    let shown: Vec<Row> = pick::filtered(&rows, &filter_text).into_iter().cloned().collect();

    let viewport = (state.viewport)();
    let (width, height) = (state.size)();
    let anchor = scene.node(&picking.node).and_then(|shape| shape.input(&port));
    let (x, y) = anchor.map_or((INSET, INSET), |at| {
        (
            at.x * viewport.zoom + viewport.x + PORT_GAP,
            at.y * viewport.zoom + viewport.y - PORT_GAP,
        )
    });
    let left = x.min(width - PICKER_WIDTH - INSET).max(INSET);
    let top = y.min(height - PICKER_HEIGHT - INSET).max(INSET);
    drop(scene);

    let taken = std::rc::Rc::new(own_names.clone());
    let choose = move |row_path: String, key: Option<String>, unset: &[String]| {
        path.set(row_path.clone());
        if !named() {
            let key = key
                .or_else(|| pick::last_key(&row_path))
                .unwrap_or_else(|| FRESH_NAME.to_owned());
            name.set(pick::suggest_name(&key, unset, &taken));
        }
    };
    let heading = match &source_title {
        Some(title) => format!("Select from {title}"),
        None => "Select a path".to_owned(),
    };
    let suggestions = match name().trim() {
        "" => unset.clone(),
        typed => {
            let alike = pick::similar(typed, &unset);
            if alike.is_empty() { unset.clone() } else { alike }
        }
    };
    rsx! {
        div {
            id: "flow-pick",
            class: PICKER,
            role: "dialog",
            "aria-label": "{heading}",
            style: "left: {left}px; top: {top}px; width: {PICKER_WIDTH}px; max-height: {PICKER_HEIGHT}px",
            "data-pick-node": "{picking.node}",
            "data-pick-item": "{picking.item}",
            onpointerdown: move |event| event.stop_propagation(),
            onwheel: move |event| event.stop_propagation(),
            onkeydown: move |event: KeyboardEvent| {
                event.stop_propagation();
                match event.key() {
                    Key::Escape => {
                        event.prevent_default();
                        cancel(state, session, workspace);
                    }
                    Key::Enter => {
                        event.prevent_default();
                        confirm(state, session, workspace, &path.peek(), &name.peek());
                    }
                    _ => {}
                }
            },
            div { class: "flex h-9 shrink-0 items-center gap-2 border-b border-line pr-1 pl-3",
                h2 { class: "min-w-0 flex-1 truncate text-sm font-semibold text-ink", id: "flow-pick-title", "{heading}" }
                button {
                    r#type: "button",
                    class: "flex size-control shrink-0 items-center justify-center rounded-sm text-glyph hover:bg-hover hover:text-ink",
                    "aria-label": "Close",
                    title: "Close",
                    onclick: move |_| cancel(state, session, workspace),
                    {glyph(icons::CLOSE, ICON_SIZE, "")}
                }
            }
            if value.is_some() {
                div { class: "shrink-0 px-3 pt-2",
                    input {
                        id: "flow-pick-filter",
                        class: FIELD,
                        placeholder: "Filter",
                        "aria-label": "Filter",
                        autofocus: true,
                        value: "{filter_text}",
                        oninput: move |event| filter.set(event.value()),
                    }
                }
                div { class: "min-h-0 flex-1 overflow-auto px-2 py-1", role: "listbox", "aria-label": "Fields",
                    if shown.is_empty() {
                        p { class: "px-1 py-2 text-xs text-ink-faint", "Nothing matches." }
                    }
                    for row in shown {
                        {
                            let on = row.path == typed;
                            let indent = ROW_PAD + row.depth as f64 * ROW_INDENT;
                            let row_path = row.path.clone();
                            let key = row.key.clone();
                            let unset = unset.clone();
                            let mut choose = choose.clone();
                            rsx! {
                                button {
                                    key: "{row.path}",
                                    r#type: "button",
                                    role: "option",
                                    "aria-selected": "{on}",
                                    class: if on { PICK_ROW_ON } else { PICK_ROW },
                                    style: "padding-left: {indent}px",
                                    "data-pick-row": "{row.path}",
                                    onclick: move |_| choose(row_path.clone(), key.clone(), &unset),
                                    span { class: "shrink-0", style: "color: var(--syntax-property)", "{row.name}" }
                                    span { class: "min-w-0 truncate text-ink-faint", "{row.preview}" }
                                }
                            }
                        }
                    }
                }
            } else {
                p { class: "shrink-0 px-3 pt-2 text-xs text-ink-faint", "data-pick-hint": "true",
                    if source_title.is_some() { "{NO_RUN}" } else { "{NO_WIRE}" }
                }
            }
            label { class: LABEL,
                "Path"
                input {
                    id: "flow-pick-path",
                    class: "{FIELD} font-mono",
                    placeholder: "body.id",
                    spellcheck: false,
                    autofocus: value.is_none(),
                    value: "{typed}",
                    oninput: move |event| path.set(event.value()),
                }
            }
            if !completions.is_empty() && !typed.is_empty() {
                div { class: "flex shrink-0 flex-wrap gap-1 px-3 pt-1",
                    for completion in completions {
                        {
                            let unset = unset.clone();
                            let chosen = completion.clone();
                            let mut choose = choose.clone();
                            rsx! {
                                button {
                                    key: "{completion}",
                                    r#type: "button",
                                    class: QUICK,
                                    "data-completion": "{completion}",
                                    onclick: move |_| choose(chosen.clone(), None, &unset),
                                    "{completion}"
                                }
                            }
                        }
                    }
                }
            }
            label { class: LABEL,
                "Name"
                input {
                    id: "flow-pick-name",
                    class: "{FIELD} font-mono",
                    spellcheck: false,
                    value: "{name}",
                    oninput: move |event| {
                        named.set(true);
                        name.set(event.value());
                    },
                }
            }
            if !suggestions.is_empty() {
                p { class: "px-3 pt-1 text-2xs text-ink-faint", "{NAMED_REQUEST_VARIABLE}" }
                div { class: "flex shrink-0 flex-wrap gap-1 px-3 pt-1",
                    for suggestion in suggestions {
                        {
                            let chosen = suggestion.clone();
                            rsx! {
                                button {
                                    key: "{suggestion}",
                                    r#type: "button",
                                    class: QUICK,
                                    "data-suggest": "{suggestion}",
                                    onclick: move |_| {
                                        named.set(true);
                                        name.set(chosen.clone());
                                    },
                                    "{{{{{suggestion}}}}}"
                                }
                            }
                        }
                    }
                }
            }
            div { class: "flex shrink-0 items-center justify-end gap-2 px-3 py-3",
                Button {
                    variant: Variant::Quiet,
                    tier: Tier::Chrome,
                    id: "flow-pick-cancel",
                    onclick: move |_| cancel(state, session, workspace),
                    "Cancel"
                }
                Button {
                    variant: Variant::Primary,
                    tier: Tier::Chrome,
                    id: "flow-pick-confirm",
                    onclick: move |_| confirm(state, session, workspace, &path.peek(), &name.peek()),
                    "Use"
                }
            }
        }
    }
}

/// The nodes downstream of `node` whose variables read, nearest first; every other such node
/// when none is downstream.
fn readers(state: FlowState, kinds: &[KindDescriptor], scene: &Scene, node: &str) -> Vec<String> {
    let reads = |id: &str| kind_and_config(state, kinds, id).is_some_and(|(kind, _)| Reading::of(kind).is_some());
    let mut seen = HashSet::from([node.to_owned()]);
    let mut queue = VecDeque::from([node.to_owned()]);
    let mut after = Vec::new();
    while let Some(at) = queue.pop_front() {
        for edge in scene.edges.iter().filter(|edge| edge.source == at) {
            if seen.insert(edge.target.clone()) {
                if reads(&edge.target) {
                    after.push(edge.target.clone());
                }
                queue.push_back(edge.target.clone());
            }
        }
    }
    if !after.is_empty() {
        return after;
    }
    scene
        .nodes
        .iter()
        .map(|shape| shape.id.clone())
        .filter(|id| id != node && reads(id))
        .collect()
}

/// The Output panel's Use menu: each request after this block, taking the field as a variable.
#[component]
pub fn UseMenu() -> Element {
    let mut state = use_context::<FlowState>();
    let session = use_context::<SessionStore>();
    let workspace = use_context::<WorkspaceStore>();
    let SceneMemo(scene) = use_context::<SceneMemo>();
    let Some(using) = state.using.read().clone() else {
        return rsx! {};
    };
    let kinds = FlowState::kinds(session);
    let targets = readers(state, &kinds, &scene.read(), &using.node);
    let draft = state.draft.read();
    let title_of = |id: &str| {
        draft
            .as_ref()
            .and_then(|draft| draft.view.as_ref())
            .and_then(|view| view.nodes.iter().find(|node| node.id == id))
            .map_or_else(|| id.to_owned(), |node| node.title.clone())
    };
    let key = using
        .key
        .clone()
        .or_else(|| pick::last_key(&using.path))
        .unwrap_or_else(|| FRESH_NAME.to_owned());
    let entries: Vec<Entry<String>> = targets
        .iter()
        .filter_map(|target| {
            let (kind, config) = kind_and_config(state, &kinds, target)?;
            let reading = Reading::of(kind)?;
            let name = pick::suggest_name(&key, &[], &reading.names(&config));
            Some(Entry::item(
                format!("{} as {{{{{name}}}}}", title_of(target)),
                glyph(icons::REQUEST, ICON_SIZE, ""),
                target.clone(),
            ))
        })
        .collect();
    drop(draft);
    let entries = if entries.is_empty() {
        vec![Entry::item(
            "No request reads variables".to_owned(),
            glyph(icons::REQUEST, ICON_SIZE, ""),
            String::new(),
        )]
    } else {
        entries
    };
    rsx! {
        ContextMenu {
            anchor: Anchor::pointer(using.x, using.y),
            entries,
            on_pick: move |target: String| {
                if target.is_empty() {
                    return;
                }
                let kinds = FlowState::kinds(session);
                let Some((kind, config)) = kind_and_config(state, &kinds, &target) else {
                    return;
                };
                let Some(reading) = Reading::of(kind) else {
                    return;
                };
                let item = state.new_id();
                let name = pick::suggest_name(&key, &[], &reading.names(&config));
                let ops = vec![
                    reading.add(&target, &config, &item, &name, &using.path),
                    FlowEditOp::Connect {
                        id: Some(state.new_id()),
                        source: using.node.clone(),
                        source_port: using.port.clone(),
                        target: target.clone(),
                        target_port: reading.port(&item),
                    },
                ];
                state.edit(session, workspace, ops);
            },
            on_dismiss: move |()| state.using.set(None),
        }
    }
}
