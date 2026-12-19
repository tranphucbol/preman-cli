//! The strip of open requests: `TabStrip.tsx`, and the confirmation `App.tsx` asks before closing
//! a tab with unsaved edits.
//!
//! Two things Electron's strip does not do yet: it reorders (drag a tab, or Alt+Left/Right on a
//! focused one), and the arrow keys move between tabs as the WAI-ARIA tabs pattern has them.

use std::rc::Rc;

use dioxus::html::input_data::MouseButton;
use dioxus::prelude::*;
use protocol::DocumentKind;

use crate::brand::SqlMarkGlyph;
use crate::dom;
use crate::icons::{self, ICON_SIZE, glyph};
use crate::menu::{ContextMenu, Entry};
use crate::method::{GRPC_LABEL, KAFKA_CLASS, UNSUPPORTED_LABEL, Verb, verb};
use crate::model::tabs::Tab;
use crate::popover::{Align, Anchor};
use crate::session::{Ask, SessionStore};
use crate::workspace::WorkspaceStore;

// The underline is drawn, not slid: the strip animates never (design-system.md, "Motion"), and a
// pseudo-element keeps it out of the tab's hit area and its children.
const TAB_ACTIVE: &str = "group relative flex h-full min-w-32 max-w-56 shrink-0 items-center gap-1.5 border-r border-line px-2 text-xs bg-panel text-ink after:absolute after:inset-x-0 after:bottom-0 after:h-0.5 after:bg-accent";
const TAB_IDLE: &str = "group flex h-full min-w-32 max-w-56 shrink-0 items-center gap-1.5 border-r border-line px-2 text-xs bg-canvas text-ink-dim hover:bg-hover hover:text-ink";
const TAB_DRAGGED: &str = "group flex h-full min-w-32 max-w-56 shrink-0 items-center gap-1.5 border-r border-line px-2 text-xs bg-panel text-ink opacity-40";
const CLOSE_BUTTON: &str =
    "ml-auto grid size-4 shrink-0 place-items-center rounded-xs text-glyph hover:bg-line-strong hover:text-ink";
const DRAG_THRESHOLD_PX: f64 = 4.0;
/// A click arriving this soon after a drop is the drop's own click, not an activation.
const DROP_CLICK_MS: f64 = 50.0;

const OVERLAY: &str = "scrim-enter fixed inset-0 z-menu bg-black/50";
const DIALOG: &str = "modal-enter fixed left-1/2 top-1/3 z-menu w-96 -translate-x-1/2 -translate-y-1/2 rounded-dialog border border-line-strong bg-panel p-4 shadow-dialog outline-none";
const NEUTRAL_BUTTON: &str = "inline-flex h-control-lg select-none items-center justify-center gap-1.5 rounded-sm text-xs whitespace-nowrap transition-[color,background-color,border-color,transform] duration-(--duration-press) ease-out active:scale-[0.97] disabled:text-ink-faint disabled:active:scale-100 border border-line-strong bg-control px-3 text-ink hover:bg-hover";
const DANGER_BUTTON: &str = "inline-flex h-control-lg select-none items-center justify-center gap-1.5 rounded-sm text-xs whitespace-nowrap transition-[color,background-color,border-color,transform] duration-(--duration-press) ease-out active:scale-[0.97] disabled:text-ink-faint disabled:active:scale-100 border border-danger/40 px-3 text-danger hover:bg-danger/15";

pub const ACTIVE_TAB_SELECTOR: &str = "#tab-strip [role=tab][aria-selected=true]";

/// A press on a tab that may become a drag.
#[derive(Debug, Clone)]
struct Drag {
    id: String,
    start_x: f64,
    active: bool,
}

/// Closes a clean tab, and asks first for a dirty one: `closeTabOrAsk`.
pub fn close_or_ask(store: WorkspaceStore, mut confirm: Signal<Option<String>>, id: &str) {
    let dirty = store
        .tabs
        .peek()
        .tabs
        .iter()
        .any(|tab| tab.node_id == id && tab.dirty());
    if dirty {
        confirm.set(Some(id.to_owned()));
    } else {
        store.close(id);
    }
}

/// The menu of one tab, opened by a right-click or the menu key on it.
#[derive(Clone, PartialEq)]
struct TabMenu {
    id: String,
    anchor: Anchor,
}

#[derive(Clone, Copy, PartialEq)]
enum TabAction {
    New,
    Duplicate,
    Close,
    ForceClose,
    CloseOthers,
    CloseAll,
    ForceCloseAll,
    Reveal,
}

fn tab_entries(can_duplicate: bool, can_reveal: bool, count: usize) -> Vec<Entry<TabAction>> {
    vec![
        Entry::item("New Request", rsx! {}, TabAction::New).shortcut("⌘T"),
        Entry::item("Duplicate Tab", rsx! {}, TabAction::Duplicate).disabled(!can_duplicate),
        Entry::Separator,
        Entry::item("Close Tab", rsx! {}, TabAction::Close).shortcut("⌘W"),
        Entry::item("Force Close Tab", rsx! {}, TabAction::ForceClose).shortcut("⌥⌘W"),
        Entry::item("Close Other Tabs", rsx! {}, TabAction::CloseOthers).disabled(count < 2),
        Entry::item("Close All Tabs", rsx! {}, TabAction::CloseAll),
        Entry::item("Force Close All Tabs", rsx! {}, TabAction::ForceCloseAll),
        Entry::Separator,
        Entry::item("Reveal in Sidebar", rsx! {}, TabAction::Reveal).disabled(!can_reveal),
    ]
}

/// The tab of `id`, for a menu opened from the keyboard to hang under.
fn tab_selector(id: &str) -> String {
    let quoted = id.replace('\\', "\\\\").replace('"', "\\\"");
    format!("#tab-strip [role=tab][data-node-id=\"{quoted}\"]")
}

/// Closes every tab but `keep`, or every tab, asking once first when any of them is dirty: one
/// question for the lot, not one per tab.
fn close_many(store: WorkspaceStore, session: SessionStore, keep: Option<String>) {
    let (closing, dirty) = {
        let tabs = store.tabs.peek();
        let closing: Vec<&Tab> = tabs
            .tabs
            .iter()
            .filter(|tab| keep.as_deref() != Some(tab.node_id.as_str()))
            .collect();
        (closing.len(), closing.iter().filter(|tab| tab.dirty()).count())
    };
    if closing == 0 {
        return;
    }
    let close = Rc::new(move || {
        let mut tabs = store.tabs;
        match &keep {
            Some(id) => tabs.write().close_others(id),
            None => tabs.write().close_all(),
        }
        focus_active();
    });
    if dirty == 0 {
        close();
        return;
    }
    let title = if closing == 1 {
        "Close 1 tab?".to_owned()
    } else {
        format!("Close {closing} tabs?")
    };
    let body = if dirty == 1 {
        "One of them has unsaved changes. Closing the tabs discards them.".to_owned()
    } else {
        format!("{dirty} of them have unsaved changes. Closing the tabs discards them.")
    };
    session.ask(Ask::Confirm {
        title,
        body,
        submit: "Discard changes".to_owned(),
        on_confirm: close,
    });
}

fn perform_tab(
    store: WorkspaceStore,
    session: SessionStore,
    mut layout: crate::layout::LayoutStore,
    confirm: Signal<Option<String>>,
    action: TabAction,
    id: &str,
) {
    match action {
        TabAction::New => crate::shell::ask_create_request(store, session),
        TabAction::Duplicate => {
            if store
                .tabs
                .peek()
                .get(id)
                .is_some_and(|tab| tab.kind == DocumentKind::Request)
                && store.tree.peek().get(id).is_some()
            {
                session.duplicate(store, id);
            }
        }
        TabAction::ForceClose => {
            store.close(id);
            focus_active();
        }
        TabAction::ForceCloseAll => {
            let mut tabs = store.tabs;
            tabs.write().close_all();
        }
        TabAction::Reveal => {
            layout.sidebar_open.set(true);
            layout.sections.write().collections = true;
            let mut store = store;
            let hidden = {
                let tree = store.tree.peek();
                tree.filter(&store.filter.peek())
                    .is_some_and(|filtered| tree.position(id).is_some_and(|at| !filtered.rows.contains(&at)))
            };
            if hidden {
                store.filter.set(String::new());
            }
            store.held_only.set(false);
            store.reveal_node(id);
        }
        TabAction::Close => {
            close_or_ask(store, confirm, id);
            // A dirty tab is still open behind its question, which holds the focus.
            if store.tabs.peek().find(id).is_none() {
                focus_active();
            }
        }
        TabAction::CloseOthers => close_many(store, session, Some(id.to_owned())),
        TabAction::CloseAll => close_many(store, session, None),
    }
}

/// Moves focus to the active tab once the strip has repainted it.
fn focus_active() {
    spawn(async {
        dom::next_frame_within().await;
        dom::focus(ACTIVE_TAB_SELECTOR);
    });
}

/// Focuses a tab already on screen at once: walking the tabs moves no element, so there is no
/// repaint to wait for, and a frame (or, on a hidden page, a clamped timer) would let the next
/// key land on the tab it just left.
fn focus_tab(strip: Option<&web_sys::Element>, id: &str) {
    let Some(tabs) = strip.and_then(|strip| strip.query_selector_all("[role=tab]").ok()) else {
        return;
    };
    for at in 0..tabs.length() {
        let element = tabs
            .item(at)
            .and_then(|node| wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlElement>(node).ok());
        if let Some(element) = element
            && element.get_attribute("data-node-id").as_deref() == Some(id)
        {
            let _ = element.focus();
            return;
        }
    }
}

/// The index among the other tabs where a dragged tab lands, from where their middles are now.
fn drop_index(strip: &web_sys::Element, dragged: &str, x: f64) -> usize {
    let Ok(tabs) = strip.query_selector_all("[role=tab]") else {
        return 0;
    };
    let mut index = 0;
    for at in 0..tabs.length() {
        let Some(element) = tabs
            .item(at)
            .and_then(|node| wasm_bindgen::JsCast::dyn_into::<web_sys::Element>(node).ok())
        else {
            continue;
        };
        if element.get_attribute("data-node-id").as_deref() == Some(dragged) {
            continue;
        }
        let rect = element.get_bounding_client_rect();
        if rect.left() + rect.width() / 2.0 < x {
            index += 1;
        }
    }
    index
}

#[component]
pub fn TabStrip(confirm: Signal<Option<String>>) -> Element {
    let mut store = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let layout = use_context::<crate::layout::LayoutStore>();
    let mut strip = use_signal(|| None::<web_sys::Element>);
    let mut drag = use_signal(|| None::<Drag>);
    let mut dropped_at = use_signal(|| f64::NEG_INFINITY);
    let mut menu = use_signal(|| None::<TabMenu>);
    let tabs = store.tabs.read();
    if tabs.tabs.is_empty() {
        return rsx! {};
    }
    let tree = store.tree.read().clone();
    let active = tabs.active.clone();
    let dragging = drag
        .read()
        .as_ref()
        .filter(|state| state.active)
        .map(|state| state.id.clone());
    rsx! {
        div {
            id: "tab-strip",
            class: "flex min-w-0 flex-1 items-stretch overflow-x-auto no-scrollbar",
            role: "tablist",
            aria_label: "Open requests",
            onmounted: move |event| strip.set(dom::element_of(&event.data())),
            onpointermove: move |event| {
                if drag.peek().is_none() {
                    return;
                }
                let x = event.client_coordinates().x;
                let Some(element) = strip.peek().clone() else {
                    return;
                };
                let id = {
                    let mut state = drag.write();
                    let Some(state) = state.as_mut() else {
                        return;
                    };
                    if !state.active && (x - state.start_x).abs() < DRAG_THRESHOLD_PX {
                        return;
                    }
                    state.active = true;
                    state.id.clone()
                };
                let to = drop_index(&element, &id, x);
                if store.tabs.peek().find(&id) != Some(to) {
                    store.tabs.write().reorder(&id, to);
                }
            },
            onpointerup: move |_| {
                if drag.take().is_some_and(|state| state.active) {
                    dropped_at.set(dom::now());
                }
            },
            onpointerleave: move |_| drag.set(None),
            for (index , tab) in tabs.tabs.iter().enumerate() {
                {
                    let id = tab.node_id.clone();
                    let selected = active.as_deref() == Some(id.as_str());
                    let class = if dragging.as_deref() == Some(id.as_str()) {
                        TAB_DRAGGED
                    } else if selected {
                        TAB_ACTIVE
                    } else {
                        TAB_IDLE
                    };
                    let node = tree.get(&id).cloned();
                    let close_label = if tab.dirty() { format!("Close {}, unsaved", tab.title) } else { format!("Close {}", tab.title) };
                    let count = tabs.tabs.len();
                    let (click_id, key_id, down_id, close_id, middle_id, menu_id) = (id.clone(), id.clone(), id.clone(), id.clone(), id.clone(), id.clone());
                    rsx! {
                        div {
                            key: "{id}",
                            "data-node-id": "{id}",
                            role: "tab",
                            aria_selected: if selected { "true" } else { "false" },
                            tabindex: if selected { "0" } else { "-1" },
                            title: "{tab.title}",
                            class,
                            onmousedown: move |event| {
                                if event.trigger_button() == Some(MouseButton::Auxiliary) {
                                    event.prevent_default();
                                    close_or_ask(store, confirm, &middle_id);
                                }
                            },
                            onpointerdown: move |event| {
                                if event.trigger_button() == Some(MouseButton::Primary) {
                                    drag.set(Some(Drag { id: down_id.clone(), start_x: event.client_coordinates().x, active: false }));
                                }
                            },
                            onclick: move |_| {
                                if dom::now() - *dropped_at.peek() < DROP_CLICK_MS {
                                    return;
                                }
                                store.tabs.write().activate(&click_id);
                            },
                            oncontextmenu: move |event| {
                                event.prevent_default();
                                let point = event.client_coordinates();
                                menu.set(Some(TabMenu { id: menu_id.clone(), anchor: Anchor::pointer(point.x, point.y) }));
                            },
                            onkeydown: move |event| {
                                let alt = event.modifiers().alt();
                                let shifted_f10 = event.key() == Key::F10 && event.modifiers().shift();
                                if event.key() == Key::ContextMenu || shifted_f10 {
                                    if let Some(anchor) = Anchor::below_element(&tab_selector(&key_id), Align::Start) {
                                        event.prevent_default();
                                        menu.set(Some(TabMenu { id: key_id.clone(), anchor }));
                                    }
                                    return;
                                }
                                let target = match event.key() {
                                    Key::Enter => {
                                        store.tabs.write().activate(&key_id);
                                        return;
                                    }
                                    Key::Character(text) if text == " " => {
                                        event.prevent_default();
                                        store.tabs.write().activate(&key_id);
                                        return;
                                    }
                                    Key::ArrowLeft if alt => {
                                        event.prevent_default();
                                        store.tabs.write().reorder(&key_id, index.saturating_sub(1));
                                        focus_active();
                                        return;
                                    }
                                    Key::ArrowRight if alt => {
                                        event.prevent_default();
                                        store.tabs.write().reorder(&key_id, (index + 1).min(count - 1));
                                        focus_active();
                                        return;
                                    }
                                    Key::ArrowLeft => (index + count - 1) % count,
                                    Key::ArrowRight => (index + 1) % count,
                                    Key::Home => 0,
                                    Key::End => count - 1,
                                    _ => return,
                                };
                                event.prevent_default();
                                let next = store.tabs.peek().tabs.get(target).map(|tab| tab.node_id.clone());
                                if let Some(next) = next {
                                    store.tabs.write().activate(&next);
                                    focus_tab(strip.peek().as_ref(), &next);
                                }
                            },
                            {label(tab, node.as_ref())}
                            if let Some(mark) = &tab.agent {
                                span {
                                    class: "flex shrink-0 items-center",
                                    "data-testid": "tab-agent",
                                    title: "{mark.title()}",
                                    role: "img",
                                    aria_label: "{mark.title()}",
                                    {glyph(icons::AGENT, icons::MARK_SIZE, "text-glyph")}
                                }
                            }
                            button {
                                r#type: "button",
                                class: CLOSE_BUTTON,
                                aria_label: "{close_label}",
                                tabindex: "-1",
                                onpointerdown: move |event| event.stop_propagation(),
                                onclick: move |event| {
                                    event.stop_propagation();
                                    close_or_ask(store, confirm, &close_id);
                                },
                                if tab.dirty() {
                                    span { class: "size-1.5 rounded-full bg-accent group-hover:hidden" }
                                    span { class: "hidden group-hover:block", {glyph(icons::CLOSE, 12, "")} }
                                } else {
                                    {glyph(icons::CLOSE, 12, "")}
                                }
                            }
                        }
                    }
                }
            }
        }
        // A list, so a menu opened on another tab mounts afresh and takes focus again.
        for target in menu() {
            ContextMenu {
                key: "{target.id}-{target.anchor.rect.left}-{target.anchor.rect.top}",
                anchor: target.anchor,
                entries: tab_entries(
                    tabs.get(&target.id).is_some_and(|tab| tab.kind == DocumentKind::Request)
                        && store.tree.read().get(&target.id).is_some(),
                    store.tree.read().get(&target.id).is_some(),
                    tabs.tabs.len(),
                ),
                on_pick: {
                    let id = target.id.clone();
                    move |action| perform_tab(store, session, layout, confirm, action, &id)
                },
                on_dismiss: move |()| {
                    menu.set(None);
                    dom::focus(&tab_selector(&target.id));
                },
            }
        }
    }
}

/// `TabLabel`: the node's icon or verb, then its title.
fn label(tab: &Tab, node: Option<&protocol::CatalogNode>) -> Element {
    let lead = match (tab.kind, node) {
        (DocumentKind::Collection, _) => rsx! { {glyph(icons::COLLECTION, ICON_SIZE, "shrink-0 text-ink-dim")} },
        (DocumentKind::Folder, _) => rsx! { {glyph(icons::FOLDER, ICON_SIZE, "shrink-0 text-ink-dim")} },
        (DocumentKind::Flow, _) => rsx! { {glyph(icons::FLOW, ICON_SIZE, "shrink-0 text-ink-dim")} },
        (DocumentKind::Connection, _) => {
            let database = tab
                .data()
                .and_then(|data| crate::model::connection::Draft::of(&data).database())
                .map(|database| database.slug());
            crate::connections::database_mark(database)
        }
        (_, Some(node)) => match verb(node) {
            Verb::Unsupported => {
                rsx! { span { class: "shrink-0 font-mono text-2xs text-ink-faint", "{UNSUPPORTED_LABEL}" } }
            }
            Verb::Grpc => rsx! { span { class: "shrink-0 font-mono text-2xs text-method-grpc", "{GRPC_LABEL}" } },
            Verb::Kafka { label } => rsx! { span { class: "shrink-0 font-mono text-2xs {KAFKA_CLASS}", "{label}" } },
            Verb::Sql => rsx! { SqlMarkGlyph { node_id: node.id.clone(), class: "shrink-0" } },
            Verb::Http { label, class } => {
                rsx! { span { class: "shrink-0 font-mono text-2xs uppercase {class}", "{label}" } }
            }
        },
        (_, None) => rsx! {},
    };
    // A connection's name is code, as the file writes it; a new one's title is a sentence.
    let mono = tab.kind == DocumentKind::Connection && !crate::model::connection::is_new_tab(&tab.node_id);
    rsx! {
        {lead}
        span { class: if mono { "truncate font-mono" } else { "truncate" }, "{tab.title}" }
    }
}

/// The question before a dirty tab closes. Escape and the overlay cancel, as Radix's do.
#[component]
pub fn CloseConfirm(confirm: Signal<Option<String>>) -> Element {
    let store = use_context::<WorkspaceStore>();
    let Some(id) = confirm() else {
        return rsx! {};
    };
    let title = store
        .tabs
        .read()
        .tabs
        .iter()
        .find(|tab| tab.node_id == id)
        .map(|tab| tab.title.clone())
        .unwrap_or_default();
    let mut dismiss = move || {
        confirm.set(None);
        focus_active();
    };
    rsx! {
        div { class: OVERLAY, onclick: move |_| dismiss() }
        div {
            id: "close-confirm",
            class: DIALOG,
            role: "alertdialog",
            aria_modal: "true",
            aria_label: "Close {title}?",
            onkeydown: move |event| {
                if event.key() == Key::Escape {
                    event.prevent_default();
                    event.stop_propagation();
                    dismiss();
                }
            },
            h2 { class: "mb-3 text-sm font-medium text-ink", "Close {title}?" }
            p { class: "text-xs leading-relaxed text-ink-dim", "This request has unsaved changes. Closing the tab discards them." }
            div { class: "mt-4 flex justify-end gap-2",
                button {
                    id: "close-cancel",
                    r#type: "button",
                    class: NEUTRAL_BUTTON,
                    onmounted: move |event| async move {
                        let _ = event.set_focus(true).await;
                    },
                    onclick: move |_| dismiss(),
                    "Cancel"
                }
                button {
                    id: "close-discard",
                    r#type: "button",
                    class: DANGER_BUTTON,
                    onclick: move |_| {
                        store.close(&id);
                        confirm.set(None);
                        focus_active();
                    },
                    "Discard changes"
                }
            }
        }
    }
}
