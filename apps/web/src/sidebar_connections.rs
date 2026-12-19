//! The sidebar's Connections (record 134): one row per entry of `.postman/connections.yaml`, its
//! database's mark in the lead column and, only when it reaches nowhere in the active
//! environment, why.

use dioxus::prelude::*;

use crate::connections::{self, database_mark};
use crate::dom;
use crate::fold::use_fold;
use crate::icons::{self, ICON_SIZE, glyph};
use crate::layout::LayoutStore;
use crate::menu::{ContextMenu, Entry};
use crate::model::connection::{NEW_TITLE, is_new_tab, place_meta, tab_id};
use crate::popover::{Align, Anchor};
use crate::session::SessionStore;
use crate::sidebar_sections::{
    EMPTY, HEADER, LEAD, LEAD_WIDTH, LIST, LIST_MOVING, LOWER_FOLDED, NEW_FLOW_BUTTON, ROW, Section, SectionToggle,
};
use crate::workspace::WorkspaceStore;

const NEW_CONNECTION: &str = "New connection";
const NO_CONNECTIONS: &str = "No connections yet.";
const NAME_MONO: &str = "min-w-0 flex-1 truncate font-mono text-xs text-ink";
const NAME_NEW: &str = "min-w-0 flex-1 truncate text-xs text-ink-faint";
const META_WARN: &str = "shrink-0 text-2xs text-warn";
/// Capped like Environments, but the first to give up height: a long list scrolls here rather
/// than squeezing Agents under its own header. It keeps its header and two rows, or Agents would
/// draw over it when the tree above is long.
const OPEN: &str =
    "flex max-h-[30%] min-h-[calc(var(--spacing-tab)+var(--spacing-row)*2)] shrink-[8] flex-col border-t border-line";

#[derive(Clone, PartialEq)]
struct ConnectionMenu {
    name: String,
    anchor: Anchor,
}

#[derive(Clone, Copy, PartialEq)]
enum ConnectionAction {
    Rename,
    Duplicate,
    Delete,
}

fn entries() -> Vec<Entry<ConnectionAction>> {
    vec![
        Entry::item("Rename", glyph(icons::RENAME, ICON_SIZE, ""), ConnectionAction::Rename),
        Entry::item(
            "Duplicate",
            glyph(icons::DUPLICATE, ICON_SIZE, ""),
            ConnectionAction::Duplicate,
        ),
        Entry::Separator,
        Entry::item("Delete", glyph(icons::DELETE, ICON_SIZE, ""), ConnectionAction::Delete).danger(),
    ]
}

fn row_selector(name: &str) -> String {
    let quoted = name.replace('\\', "\\\\").replace('"', "\\\"");
    format!("#sidebar-connections [data-connection=\"{quoted}\"]")
}

#[component]
pub fn ConnectionsSection() -> Element {
    let layout = use_context::<LayoutStore>();
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let mut menu = use_signal(|| None::<ConnectionMenu>);
    let fold = use_fold(Section::Connections.open(layout));
    let closed = workspace.root.read().is_none();
    let places = workspace.connections.read().clone();
    let environment = connections::environment(session);
    let (active, drafts) = {
        let tabs = workspace.tabs.read();
        let drafts: Vec<String> = tabs
            .tabs
            .iter()
            .filter(|tab| is_new_tab(&tab.node_id))
            .map(|tab| tab.node_id.clone())
            .collect();
        (tabs.active.clone(), drafts)
    };
    let creating = active.as_deref().is_some_and(is_new_tab);
    rsx! {
        section {
            id: "sidebar-connections",
            class: if fold.present() { OPEN } else { LOWER_FOLDED },
            aria_label: "Connections",
            div { class: HEADER,
                SectionToggle { section: Section::Connections, label: "Connections" }
                div { class: "flex-1" }
                button {
                    r#type: "button",
                    id: "sidebar-new-connection",
                    class: "{NEW_FLOW_BUTTON}",
                    class: if creating { "bg-hover text-ink" },
                    aria_label: NEW_CONNECTION,
                    title: NEW_CONNECTION,
                    disabled: closed,
                    onclick: move |_| connections::create(workspace),
                    {glyph(icons::ADD, ICON_SIZE, "")}
                }
            }
            if fold.present() {
                div {
                    class: if fold.moving() { LIST_MOVING } else { LIST },
                    onmounted: move |event| fold.mounted(&event),
                    if closed {
                        p { class: EMPTY, "No workspace is open." }
                    } else if places.is_empty() && drafts.is_empty() {
                        p { class: EMPTY, "{NO_CONNECTIONS}" }
                    }
                    for place in places {
                        div {
                            key: "{place.name}",
                            class: if active.as_deref() == Some(tab_id(&place.name).as_str()) { "{ROW} bg-selected" } else { "{ROW} hover:bg-hover" },
                            "data-connection": "{place.name}",
                            oncontextmenu: {
                                let name = place.name.clone();
                                move |event: MouseEvent| {
                                    event.prevent_default();
                                    event.stop_propagation();
                                    let point = event.client_coordinates();
                                    menu.set(Some(ConnectionMenu { name: name.clone(), anchor: Anchor::pointer(point.x, point.y) }));
                                }
                            },
                            button {
                                r#type: "button",
                                class: "flex h-full min-w-0 flex-1 items-center gap-1.5 text-left",
                                title: place.label.clone().unwrap_or_default(),
                                onclick: {
                                    let name = place.name.clone();
                                    move |_| connections::open(workspace, session, &name)
                                },
                                onkeydown: {
                                    let name = place.name.clone();
                                    move |event: KeyboardEvent| {
                                        let shifted_f10 = event.key() == Key::F10 && event.modifiers().shift();
                                        if event.key() != Key::ContextMenu && !shifted_f10 {
                                            return;
                                        }
                                        let Some(anchor) = Anchor::below_element(&row_selector(&name), Align::Start) else {
                                            return;
                                        };
                                        event.prevent_default();
                                        menu.set(Some(ConnectionMenu { name: name.clone(), anchor }));
                                    }
                                },
                                span { class: LEAD, style: LEAD_WIDTH,
                                    {database_mark(if place.missing.is_empty() { place.database.as_deref() } else { None })}
                                }
                                span { class: NAME_MONO, "{place.name}" }
                                if let Some(meta) = place_meta(&place, environment.as_deref()) {
                                    span { class: META_WARN, "{meta}" }
                                }
                            }
                        }
                    }
                    for draft in drafts {
                        div {
                            key: "{draft}",
                            class: if active.as_deref() == Some(draft.as_str()) { "{ROW} bg-selected" } else { "{ROW} hover:bg-hover" },
                            "data-new-connection": "{draft}",
                            button {
                                r#type: "button",
                                class: "flex h-full min-w-0 flex-1 items-center gap-1.5 text-left",
                                onclick: {
                                    let draft = draft.clone();
                                    move |_| {
                                        let mut tabs = workspace.tabs;
                                        tabs.write().activate(&draft);
                                    }
                                },
                                span { class: LEAD, style: LEAD_WIDTH, {database_mark(None)} }
                                span { class: NAME_NEW, "{NEW_TITLE}" }
                            }
                        }
                    }
                }
            }
        }
        for target in menu() {
            ContextMenu {
                key: "{target.name}-{target.anchor.rect.left}-{target.anchor.rect.top}",
                anchor: target.anchor,
                entries: entries(),
                on_pick: {
                    let name = target.name.clone();
                    move |action| match action {
                        ConnectionAction::Rename => connections::ask_rename(workspace, session, &name),
                        ConnectionAction::Duplicate => connections::duplicate(workspace, session, &name),
                        ConnectionAction::Delete => connections::ask_delete(workspace, session, &name),
                    }
                },
                on_dismiss: move |()| {
                    menu.set(None);
                    dom::focus(&format!("{} > button", row_selector(&target.name)));
                },
            }
        }
    }
}
