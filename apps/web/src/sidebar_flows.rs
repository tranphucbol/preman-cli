//! The sidebar's Flows section: the workspace's flows and the folders that hold them, which are
//! plain directories under `postman/flows` as Postman's Local View writes them (decision 116). A
//! row renames in place, moves by a drag or by Move to…, and a folder folds as a collection does.

use std::rc::Rc;

use dioxus::core::spawn_forever;
use dioxus::prelude::*;
use protocol::{CatalogNode, CatalogNodeKind, MutateOp};

use crate::dom;
use crate::fold::use_fold;
use crate::icons::{self, CARET_SIZE, ICON_SIZE, MARK_SIZE, glyph};
use crate::layout::LayoutStore;
use crate::menu::{ContextMenu, Entry};
use crate::model::flow_tree::{FLOWS_ROOT, can_drop, delete_body, destinations, is_inside};
use crate::model::tree::is_flows;
use crate::popover::{Align, Anchor};
use crate::session::{Ask, SessionStore, open_node};
use crate::sidebar::{DRAG_PILL, DRAG_PILL_REFUSED, DRAG_THRESHOLD_PX, DROP_CLICK_MS, INDENT_PX, NAME_GROUP};
use crate::sidebar_sections::{
    CARET_FOLDED, CARET_OPEN, EMPTY, ENVIRONMENTS, HEADER, LEAD, LEAD_WIDTH, LIST, LIST_MOVING, LOWER_FOLDED, NAME,
    NEW_FLOW_BUTTON, ROW, Section, SectionToggle,
};
use crate::workspace::WorkspaceStore;

const NEW_FLOW: &str = "New flow";
const NEW_FOLDER: &str = "New folder";
const MOVE_TO: &str = "Move to";
const NOWHERE: &str = "No other folder";
/// The row a drag would drop into: the ring Collections draws around a group it drops inside.
const DROP_INTO: &str = "rounded-xs ring-1 ring-accent ring-inset";
const RENAME_FIELD: &str =
    "h-control min-w-0 flex-1 rounded-sm border border-accent bg-control px-1 text-xs text-ink outline-none";
const REFUSED: &str = "pr-gutter pb-1 text-2xs text-danger";
/// What deleting a flow does, said the same way wherever a flow can be deleted.
pub const FLOW_DELETE_WARNING: &str = "Deletes the flow's file. Its runs stay in history. This can't be undone.";
/// The drag pill's offset from the pointer, as Collections places its own.
const PILL_OFFSET_PX: f64 = 8.0;
const ROW_HALF_PX: f64 = 12.0;

/// The menu of one row, opened by a right-click or the menu key on it.
#[derive(Clone, PartialEq)]
struct FlowMenu {
    id: String,
    name: String,
    folder: bool,
    anchor: Anchor,
}

#[derive(Clone, Copy, PartialEq)]
enum FlowAction {
    Open,
    NewFlow,
    NewFolder,
    Rename,
    MoveTo,
    Duplicate,
    Delete,
}

/// A row being carried, and the folder it would land in.
#[derive(Clone, PartialEq)]
struct Carried {
    id: String,
    name: String,
    start: (f64, f64),
    pointer: (f64, f64),
    active: bool,
    into: Option<String>,
}

/// The row of `id`, for a menu to open below and the focus to return to.
fn row_selector(id: &str) -> String {
    let quoted = id.replace('\\', "\\\\").replace('"', "\\\"");
    format!("#sidebar-flows [data-flow-row=\"{quoted}\"] > button")
}

fn entries(folder: bool) -> Vec<Entry<FlowAction>> {
    let mut entries = if folder {
        vec![
            Entry::item(NEW_FLOW, glyph(icons::ADD, ICON_SIZE, ""), FlowAction::NewFlow),
            Entry::item(
                NEW_FOLDER,
                glyph(icons::NEW_FOLDER, ICON_SIZE, ""),
                FlowAction::NewFolder,
            ),
            Entry::Separator,
        ]
    } else {
        vec![Entry::item("Open", glyph(icons::FLOW, ICON_SIZE, ""), FlowAction::Open)]
    };
    entries.push(Entry::item("Rename", glyph(icons::RENAME, ICON_SIZE, ""), FlowAction::Rename).shortcut("F2"));
    entries.push(Entry::item(
        "Move to…",
        glyph(icons::FOLDER, ICON_SIZE, ""),
        FlowAction::MoveTo,
    ));
    if !folder {
        entries.push(Entry::item(
            "Duplicate",
            glyph(icons::DUPLICATE, ICON_SIZE, ""),
            FlowAction::Duplicate,
        ));
    }
    entries.push(Entry::Separator);
    entries.push(Entry::item("Delete", glyph(icons::DELETE, ICON_SIZE, ""), FlowAction::Delete).danger());
    entries
}

/// Asks a name and makes a folder in `parent`, the dialog showing a refusal beside the name.
fn ask_folder(session: SessionStore, workspace: WorkspaceStore, parent: String) {
    session.ask_checked_name(
        NEW_FOLDER.to_owned(),
        "Create",
        String::new(),
        Rc::new(move |name: String| {
            let parent = parent.clone();
            Box::pin(async move {
                let op = MutateOp::CreateFolder {
                    parent_id: parent.clone(),
                    name,
                    order: None,
                };
                let refused = session.mutate_checked(workspace, op, false).await;
                if refused.is_none() {
                    workspace.expand(&parent);
                }
                refused
            })
        }),
    );
}

fn ask_flow(session: SessionStore, workspace: WorkspaceStore, parent: Option<String>) {
    session.ask_name(NEW_FLOW.to_owned(), "Create", String::new(), move |name| {
        if let Some(parent) = &parent {
            workspace.expand(parent);
        }
        session.mutate_and_open(
            workspace,
            MutateOp::CreateFlow {
                name,
                parent_id: parent.clone(),
            },
        );
    });
}

/// Moves `id` into `into`, opening `into` to show it there; a refusal shows under the row.
fn move_into(
    session: SessionStore,
    workspace: WorkspaceStore,
    mut refused: Signal<Option<(String, String)>>,
    id: String,
    into: String,
) {
    spawn_forever(async move {
        let op = MutateOp::Move {
            target_id: id.clone(),
            parent_id: into.clone(),
            order: None,
        };
        match session.move_flows(workspace, op).await {
            Some(message) => refused.set(Some((id, message))),
            None => {
                refused.set(None);
                workspace.expand(&into);
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn perform(
    workspace: WorkspaceStore,
    session: SessionStore,
    mut renaming: Signal<Option<String>>,
    mut refused: Signal<Option<(String, String)>>,
    mut moving: Signal<Option<FlowMenu>>,
    action: FlowAction,
    target: &FlowMenu,
) {
    let id = target.id.clone();
    let name = target.name.clone();
    match action {
        FlowAction::Open => open_node(workspace, &id),
        FlowAction::NewFlow => ask_flow(session, workspace, Some(id)),
        FlowAction::NewFolder => ask_folder(session, workspace, id),
        FlowAction::Rename => {
            refused.set(None);
            renaming.set(Some(id));
        }
        FlowAction::MoveTo => moving.set(Some(target.clone())),
        FlowAction::Duplicate => session.mutate_and_open(
            workspace,
            MutateOp::Duplicate {
                target_id: id,
                order: None,
            },
        ),
        FlowAction::Delete => {
            let body = if target.folder {
                delete_body(&workspace.tree.peek(), &id)
            } else {
                FLOW_DELETE_WARNING.to_owned()
            };
            let folder = target.folder;
            session.ask(Ask::Confirm {
                title: format!("Delete {name}?"),
                body,
                submit: "Delete".to_owned(),
                on_confirm: Rc::new(move || {
                    let id = id.clone();
                    spawn_forever(async move {
                        if !session.mutated(MutateOp::Delete { target_id: id.clone() }).await {
                            return;
                        }
                        let doomed: Vec<String> = workspace
                            .tabs
                            .peek()
                            .tabs
                            .iter()
                            .map(|tab| tab.node_id.clone())
                            .filter(|tab| *tab == id || (folder && is_inside(tab, &id)))
                            .collect();
                        for tab in doomed {
                            workspace.close(&tab);
                        }
                    });
                }),
            });
        }
    }
}

/// The workspace's flows under Collections (plan 034, decision 19), in their folders (decision
/// 116). A flow's row opens its canvas; a folder's row folds it.
#[component]
pub fn FlowsSection() -> Element {
    let layout = use_context::<LayoutStore>();
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let fold = use_fold(Section::Flows.open(layout));
    let mut menu = use_signal(|| None::<FlowMenu>);
    let mut moving = use_signal(|| None::<FlowMenu>);
    let renaming = use_signal(|| None::<String>);
    let refused = use_signal(|| None::<(String, String)>);
    let mut carried = use_signal(|| None::<Carried>);
    let mut dropped_at = use_signal(|| f64::NEG_INFINITY);
    let closed = workspace.root.read().is_none();
    let tree = workspace.tree.read().clone();
    let collapsed = workspace.collapsed.read().clone();
    let active = workspace.tabs.read().active.clone();
    let rows: Vec<CatalogNode> = tree
        .flow_rows(&collapsed)
        .into_iter()
        .map(|at| tree.nodes[at].clone())
        .collect();
    let none = !tree.nodes.iter().any(|node| is_flows(node.kind));
    let drag = carried.read().clone().filter(|drag| drag.active);
    let into = drag.as_ref().and_then(|drag| drag.into.clone());
    let pill = drag.as_ref().map(|drag| {
        rsx! {
            div {
                class: if drag.into.is_some() { DRAG_PILL } else { DRAG_PILL_REFUSED },
                style: "left: {drag.pointer.0 + PILL_OFFSET_PX}px; top: {drag.pointer.1 - ROW_HALF_PX}px",
                span { class: "truncate", "{drag.name}" }
            }
        }
    });
    let mut menu_for = move |node: &CatalogNode, anchor: Anchor| {
        menu.set(Some(FlowMenu {
            id: node.id.clone(),
            name: node.name.clone(),
            folder: node.kind == CatalogNodeKind::FlowFolder,
            anchor,
        }));
    };
    rsx! {
        section { id: "sidebar-flows", class: if fold.present() { ENVIRONMENTS } else { LOWER_FOLDED }, aria_label: "Flows",
            div { class: HEADER,
                SectionToggle { section: Section::Flows, label: "Flows" }
                div { class: "flex-1" }
                button {
                    r#type: "button",
                    id: "sidebar-new-flow-folder",
                    class: NEW_FLOW_BUTTON,
                    aria_label: NEW_FOLDER,
                    title: NEW_FOLDER,
                    disabled: closed,
                    onclick: move |_| ask_folder(session, workspace, FLOWS_ROOT.to_owned()),
                    {glyph(icons::NEW_FOLDER, ICON_SIZE, "")}
                }
                button {
                    r#type: "button",
                    id: "sidebar-new-flow",
                    class: NEW_FLOW_BUTTON,
                    aria_label: NEW_FLOW,
                    title: NEW_FLOW,
                    disabled: closed,
                    onclick: move |_| ask_flow(session, workspace, None),
                    {glyph(icons::ADD, ICON_SIZE, "")}
                }
            }
            if fold.present() {
                div {
                    class: match (fold.moving(), into.as_deref() == Some(FLOWS_ROOT)) {
                        (true, _) => LIST_MOVING.to_owned(),
                        (false, true) => format!("{LIST} {DROP_INTO}"),
                        (false, false) => LIST.to_owned(),
                    },
                    role: "list",
                    "data-flow-drop": FLOWS_ROOT,
                    onmounted: move |event| fold.mounted(&event),
                    onpointermove: move |event| {
                        let Some(mut state) = carried.peek().clone() else {
                            return;
                        };
                        let point = event.client_coordinates();
                        if !state.active && (point.x - state.start.0).hypot(point.y - state.start.1) < DRAG_THRESHOLD_PX {
                            return;
                        }
                        state.active = true;
                        state.pointer = (point.x, point.y);
                        let tree = workspace.tree.peek().clone();
                        state.into = dom::target_attribute(&event, "data-flow-drop")
                            .filter(|into| can_drop(&tree, &state.id, into));
                        carried.set(Some(state));
                    },
                    onpointerup: move |_| {
                        let Some(state) = carried.take() else {
                            return;
                        };
                        if !state.active {
                            return;
                        }
                        dropped_at.set(dom::now());
                        if let Some(into) = state.into {
                            move_into(session, workspace, refused, state.id, into);
                        }
                    },
                    onpointerleave: move |_| carried.set(None),
                    onpointercancel: move |_| carried.set(None),
                    if closed {
                        p { class: EMPTY, "No workspace is open." }
                    } else if none {
                        p { class: EMPTY, "No flows yet." }
                    }
                    for node in rows {
                        FlowRow {
                            key: "{node.id}",
                            folder: node.kind == CatalogNodeKind::FlowFolder,
                            open: !collapsed.contains(&node.id),
                            chosen: active.as_deref() == Some(node.id.as_str()),
                            dropping: into.as_deref() == Some(node.id.as_str()),
                            renaming: renaming.read().as_deref() == Some(node.id.as_str()),
                            refusal: refused.read().as_ref().filter(|(id, _)| *id == node.id).map(|(_, message)| message.clone()),
                            node,
                            renaming_signal: renaming,
                            refused,
                            carried,
                            dropped_at,
                            on_menu: move |(node, anchor): (CatalogNode, Anchor)| menu_for(&node, anchor),
                        }
                    }
                }
            }
        }
        {pill}
        // A list, so a menu opened on another row mounts afresh and takes focus again.
        for target in menu() {
            ContextMenu {
                key: "{target.id}-{target.anchor.rect.left}-{target.anchor.rect.top}",
                anchor: target.anchor,
                entries: entries(target.folder),
                on_pick: {
                    let target = target.clone();
                    move |action| perform(workspace, session, renaming, refused, moving, action, &target)
                },
                on_dismiss: move |()| {
                    menu.set(None);
                    dom::focus(&row_selector(&target.id));
                },
            }
        }
        for target in moving() {
            ContextMenu {
                key: "move-{target.id}",
                anchor: target.anchor,
                entries: {
                    let places = destinations(&tree, &target.id);
                    let mut entries = vec![Entry::label(MOVE_TO)];
                    if places.is_empty() {
                        entries.push(Entry::label(NOWHERE));
                    }
                    entries.extend(places.into_iter().map(|place| Entry::item(place.label, glyph(icons::FOLDER, ICON_SIZE, ""), place.id)));
                    entries
                },
                on_pick: {
                    let id = target.id.clone();
                    move |into: String| move_into(session, workspace, refused, id.clone(), into)
                },
                on_dismiss: move |()| {
                    moving.set(None);
                    dom::focus(&row_selector(&target.id));
                },
            }
        }
    }
}

#[component]
#[allow(clippy::too_many_arguments)]
fn FlowRow(
    node: CatalogNode,
    folder: bool,
    open: bool,
    chosen: bool,
    dropping: bool,
    renaming: bool,
    refusal: Option<String>,
    renaming_signal: Signal<Option<String>>,
    refused: Signal<Option<(String, String)>>,
    carried: Signal<Option<Carried>>,
    dropped_at: Signal<f64>,
    on_menu: EventHandler<(CatalogNode, Anchor)>,
) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let mut renaming_signal = renaming_signal;
    let mut carried = carried;
    let indent = f64::from(node.depth) * INDENT_PX;
    let id = node.id.clone();
    let tone = match (dropping, chosen) {
        (true, _) => DROP_INTO,
        (false, true) => "bg-selected",
        (false, false) => "hover:bg-hover",
    };
    let lead = if folder {
        rsx! {
            span { class: LEAD, style: LEAD_WIDTH,
                {glyph(icons::CARET_RIGHT, CARET_SIZE, if open { CARET_OPEN } else { CARET_FOLDED })}
                {glyph(icons::FOLDER, ICON_SIZE, "text-ink-dim")}
            }
        }
    } else {
        rsx! { span { class: LEAD, style: LEAD_WIDTH, {glyph(icons::FLOW, MARK_SIZE, "text-glyph")} } }
    };
    let menu_node = node.clone();
    let key_node = node.clone();
    let press_node = node.clone();
    rsx! {
        div {
            role: "listitem",
            "data-flow-row": "{id}",
            "data-dropping": "{dropping}",
            "data-flow-drop": if folder { node.id.clone() } else { node.parent_id.clone().unwrap_or_else(|| FLOWS_ROOT.to_owned()) },
            oncontextmenu: move |event| {
                event.prevent_default();
                event.stop_propagation();
                let point = event.client_coordinates();
                on_menu.call((menu_node.clone(), Anchor::pointer(point.x, point.y)));
            },
            if renaming {
                div { class: "{ROW}", style: "padding-left: {indent}px",
                    {lead}
                    RenameField { id: id.clone(), name: node.name.clone(), renaming: renaming_signal, refused }
                }
            } else {
                button {
                    r#type: "button",
                    class: "{ROW} {tone}",
                    style: "padding-left: {indent}px",
                    "data-flow": (!folder).then(|| id.clone()),
                    "data-flow-folder": folder.then(|| id.clone()),
                    aria_expanded: folder.then_some(if open { "true" } else { "false" }),
                    onpointerdown: move |event| {
                        if event.trigger_button() != Some(dioxus::html::input_data::MouseButton::Primary) {
                            return;
                        }
                        let point = event.client_coordinates();
                        carried.set(Some(Carried {
                            id: press_node.id.clone(),
                            name: press_node.name.clone(),
                            start: (point.x, point.y),
                            pointer: (point.x, point.y),
                            active: false,
                            into: None,
                        }));
                    },
                    onclick: {
                        let id = id.clone();
                        move |_| {
                            if dom::now() - *dropped_at.peek() < DROP_CLICK_MS {
                                return;
                            }
                            if folder {
                                workspace.toggle(&id);
                            } else {
                                open_node(workspace, &id);
                            }
                        }
                    },
                    ondoubleclick: {
                        let id = id.clone();
                        move |event: MouseEvent| {
                            event.stop_propagation();
                            renaming_signal.set(Some(id.clone()));
                        }
                    },
                    onkeydown: move |event| {
                        let shifted_f10 = event.key() == Key::F10 && event.modifiers().shift();
                        if event.key() == Key::F2 {
                            event.prevent_default();
                            renaming_signal.set(Some(key_node.id.clone()));
                        } else if event.key() == Key::ContextMenu || shifted_f10 {
                            event.prevent_default();
                            if let Some(anchor) = Anchor::below_element(&row_selector(&key_node.id), Align::Start) {
                                on_menu.call((key_node.clone(), anchor));
                            }
                        }
                    },
                    {lead}
                    span { class: if folder { NAME_GROUP } else { NAME }, "{node.name}" }
                }
            }
            if let Some(message) = refusal {
                p { class: REFUSED, style: "padding-left: calc({indent}px + 7ch + 0.375rem)", "data-flow-refused": "{id}", "{message}" }
            }
        }
    }
}

/// A name typed over a row, or over the flow's title: Enter or leaving the field renames, Escape
/// keeps the old name. A refused name stays in the field, its reason beside it.
#[component]
pub(crate) fn RenameField(
    id: String,
    name: String,
    renaming: Signal<Option<String>>,
    refused: Signal<Option<(String, String)>>,
    #[props(default = "sidebar-flow-rename".to_owned())] field_id: String,
    #[props(default = RENAME_FIELD.to_owned())] class: String,
) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let mut typed = use_signal(|| name.clone());
    let mut sent = use_signal(|| false);
    let mut renaming = renaming;
    let mut refused = refused;
    let commit = {
        let id = id.clone();
        let name = name.clone();
        move || {
            if *sent.peek() {
                return;
            }
            let next = typed.peek().trim().to_owned();
            if next.is_empty() || next == name {
                refused.set(None);
                renaming.set(None);
                return;
            }
            sent.set(true);
            let id = id.clone();
            spawn_forever(async move {
                let op = MutateOp::Rename {
                    target_id: id.clone(),
                    name: next,
                };
                match session.move_flows(workspace, op).await {
                    Some(message) => {
                        refused.set(Some((id, message)));
                        sent.set(false);
                    }
                    None => {
                        refused.set(None);
                        renaming.set(None);
                    }
                }
            });
        }
    };
    let mut on_enter = commit.clone();
    let mut on_blur = commit;
    rsx! {
        input {
            r#type: "text",
            class: "{class}",
            id: "{field_id}",
            aria_label: "Name",
            spellcheck: "false",
            autocomplete: "off",
            value: "{typed}",
            onmounted: move |event| {
                let field: Option<web_sys::HtmlInputElement> =
                    dom::element_of(&event.data()).and_then(|element| wasm_bindgen::JsCast::dyn_into(element).ok());
                if let Some(field) = field {
                    let _ = field.focus();
                    field.select();
                }
            },
            oninput: move |event| {
                typed.set(event.value());
                if refused.peek().is_some() {
                    refused.set(None);
                }
            },
            onkeydown: move |event| match event.key() {
                Key::Enter => {
                    event.prevent_default();
                    on_enter();
                }
                Key::Escape => {
                    event.prevent_default();
                    event.stop_propagation();
                    refused.set(None);
                    renaming.set(None);
                }
                _ => {}
            },
            onblur: move |_| {
                // A refusal keeps the field: leaving it then gives up, as Escape does.
                if refused.peek().is_some() {
                    refused.set(None);
                    renaming.set(None);
                } else {
                    on_blur();
                }
            },
        }
    }
}
