//! The sidebar: its header, the name filter and the virtualized tree. Port of `Sidebar.tsx`,
//! `TreeFilterBox.tsx` and the `WorkspaceTree` header in `App.tsx`, with their class strings whole
//! and literal so Tailwind finds them here.
//!
//! The list is its own virtualizer, as `research/desktop-ui.md` planned: every row is absolutely
//! placed at `index × row height`, the row height is the density token, and only the rows in view
//! plus an overscan are mounted.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use dioxus::core::spawn_forever;
use dioxus::prelude::*;
use protocol::{CatalogNode, CatalogNodeKind, Intent, MutateOp, RequestKind};
use wasm_bindgen::JsCast;

use crate::agent_window::{AgentsStore, held};
use crate::brand::SqlMarkGlyph;
use crate::bridge;
use crate::controls::skeleton_block;
use crate::dom;
use crate::flow_editor::CANVAS_SELECTOR as FLOW_CANVAS;
use crate::icons::{self, CARET_SIZE, ICON_SIZE, MARK_SIZE, glyph};
use crate::layout::LayoutStore;
use crate::menu::{ContextMenu, Entry};
use crate::method::{GRPC_LABEL, KAFKA_CLASS, UNSUPPORTED_LABEL, Verb, kind_glyph, verb};
use crate::model::git::{self, GitDecoration};
use crate::model::opening::{SKELETON_DELAY_MS, skeleton_row_count, skeleton_widths};
use crate::model::order::{DropSide, resolve_drop};
use crate::model::tree::{Fold, Move, Tree, TreeKey, navigate, split_name};
use crate::popover::Anchor;
use crate::search_pane::{SearchPane, SearchStore};
use crate::session::{Ask, FlowDrop, ImportAsk, Overlay, SessionStore, open_node};
use crate::shell::AppearanceStore;
use crate::sidebar_flows::FlowsSection;
use crate::sidebar_sections::{AgentsSection, EnvironmentsSection, MockSection, Section, SectionToggle};
use crate::workspace::{Status, WorkspaceStore};

/// Rows mounted beyond each edge of the viewport, so a fast scroll does not show a gap.
const OVERSCAN: usize = 8;
pub(crate) const INDENT_PX: f64 = 12.0;
/// Where a drop line starts, past the depth's indent: the caret's column.
const DROP_LINE_INSET_PX: f64 = 16.0;
/// How far the pointer moves before a press becomes a drag, so a click stays a click.
pub(crate) const DRAG_THRESHOLD_PX: f64 = 4.0;
/// The share of a group row at each edge that drops beside it; the middle drops inside.
const EDGE_RATIO: f64 = 0.28;
/// A click arriving this soon after a drop is the drop's own click, not an activation.
pub(crate) const DROP_CLICK_MS: f64 = 50.0;
/// Before the viewport is measured: tall enough that the first paint is not short of rows.
const FALLBACK_VIEWPORT_PX: f64 = 1200.0;
pub const TREE_ID: &str = "tree";
/// A folded group's mark when a request inside it is an agent's.
const HELD_INSIDE: &str = "Holds a request an agent opened or drafted";

const ICON_BUTTON: &str = "inline-flex size-control shrink-0 items-center justify-center rounded-sm transition-[color,background-color,transform] duration-(--duration-press) ease-out hover:bg-hover active:scale-[0.97] disabled:text-ink-faint disabled:hover:bg-transparent disabled:active:scale-100 aria-disabled:text-ink-faint aria-disabled:hover:bg-transparent aria-disabled:active:scale-100";
const ICON_BUTTON_SIZE: &str = "size-control ";
const ICON_BUTTON_LARGE: &str = "size-control-lg ";
/// `IconButton`'s `active`: a toggle that is on.
const ICON_BUTTON_ACTIVE: &str = "bg-selected text-ink";
const FILTER_FIELD: &str = "h-control-lg w-full min-w-0 border text-xs px-2 rounded-sm border-line-strong transition-[color,background-color,border-color] duration-(--duration-press) ease-out placeholder:text-ink-faint disabled:text-ink-faint text-ink bg-control";
const ROW: &str = "absolute inset-x-0 top-0 flex h-row items-center gap-1.5 pr-gutter transition-transform duration-(--duration-panel) ease-out";
const CARET_OPEN: &str = "text-glyph transition-transform duration-(--duration-glyph) ease-out rotate-90";
const CARET_FOLDED: &str = "text-glyph transition-transform duration-(--duration-glyph) ease-out";
pub(crate) const NAME_GROUP: &str = "min-w-0 flex-1 truncate text-xs font-medium text-ink";
const NAME_REQUEST: &str = "min-w-0 flex-1 truncate text-xs text-ink";
const NAME_UNSUPPORTED: &str = "min-w-0 flex-1 truncate text-xs text-ink-faint";
/// A draft can be sent, so it is not the grey of a row the app cannot send (record 100).
const NAME_DRAFT: &str = "min-w-0 flex-1 truncate text-xs text-ink-dim italic";
pub(crate) const DROP_INSIDE: &str =
    "pointer-events-none absolute inset-x-0 z-drag h-row rounded-xs ring-1 ring-accent ring-inset";
const DROP_LINE: &str = "pointer-events-none absolute right-gutter z-drag h-0.5 -translate-y-px bg-accent";
pub(crate) const DRAG_PILL: &str = "pointer-events-none fixed z-drag flex h-row max-w-64 items-center rounded-sm border bg-control px-2 text-xs shadow-float border-accent text-ink";
pub(crate) const DRAG_PILL_REFUSED: &str = "pointer-events-none fixed z-drag flex h-row max-w-64 items-center rounded-sm border bg-control px-2 text-xs shadow-float border-line text-ink-faint";

#[component]
pub fn Sidebar() -> Element {
    let store = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let search = use_context::<SearchStore>();
    let searching = (search.showing)();
    let fold = use_memo(move || store.tree.read().fold(&store.collapsed.read()));
    let root = store.root.read().clone();
    let closed = root.is_none();
    let fold_button = fold().map(|fold| match fold {
        Fold::Collapse => (fold, "Collapse all", icons::COLLAPSE_ALL),
        Fold::Expand => (fold, "Expand all", icons::EXPAND_ALL),
    });
    let layout = use_context::<LayoutStore>();
    let open = Section::Collections.open(layout);
    let title = if searching { "Search" } else { "Collections" };
    rsx! {
        section {
            id: "sidebar-collections",
            // The lower sections take what they need; the tree keeps at least this share.
            class: if open { "flex min-h-[30%] flex-1 flex-col" } else { "flex shrink-0 flex-col" },
            aria_label: "Collections",
        div { class: if open { "flex h-tab shrink-0 items-center gap-1 border-b border-line px-2" } else { "flex h-tab shrink-0 items-center gap-1 px-2" },
            SectionToggle { section: Section::Collections, label: title.to_owned(), label_id: Some("sidebar-title") }
            div { class: "flex-1" }
            // A folded section offers nothing to act on: its tools come back with its rows.
            if open {
            if let Some((fold, label, path)) = fold_button {
                IconButton {
                    id: "fold-all",
                    label,
                    disabled: searching,
                    onclick: move |_| store.fold_all(fold),
                    {glyph(path, ICON_SIZE, "")}
                }
            }
            IconButton {
                id: "search-workspace",
                label: "Search (Cmd+Shift+F)",
                disabled: closed,
                active: searching,
                onclick: move |_| {
                    if !Section::Collections.open(layout) {
                        Section::Collections.toggle(layout);
                    }
                    search.toggle();
                },
                {glyph(icons::SEARCH, ICON_SIZE, "")}
            }
            IconButton {
                id: "open-history",
                label: "History (Cmd+Y)",
                disabled: closed,
                active: matches!(*session.overlay.read(), Some(Overlay::History { .. })),
                onclick: move |_| {
                    let mut overlay = session.overlay;
                    overlay.set(Some(Overlay::History { focus: None }));
                },
                {glyph(icons::HISTORY, ICON_SIZE, "")}
            }
            IconButton {
                id: "new-collection",
                label: "New collection",
                disabled: closed || searching,
                onclick: move |_| {
                    session.ask_name("New collection".to_owned(), CREATE_SUBMIT, String::new(), move |name| {
                        session.mutate(MutateOp::CreateCollection { name, order: None });
                    });
                },
                {glyph(icons::NEW_FOLDER, ICON_SIZE, "")}
            }
            IconButton {
                id: "import-request",
                label: "Import from cURL or grpcurl…",
                disabled: closed || searching,
                onclick: move |_| {
                    let mut import = session.import;
                    import.set(Some(ImportAsk { parent_id: None }));
                },
                {glyph(icons::IMPORT, ICON_SIZE, "")}
            }
            }
        }
        // Swapped, not stacked: both want the whole pane.
        if !open {
        } else if searching {
            SearchPane {}
        } else {
            // Keyed in a list so another workspace mounts a fresh box: Dioxus ignores a lone key.
            for root in root {
                TreeFilterBox { key: "{root}" }
            }
            TreeView {}
        }
        }
        FlowsSection {}
        EnvironmentsSection {}
        crate::sidebar_connections::ConnectionsSection {}
        AgentsSection {}
        MockSection {}
    }
}

#[component]
fn IconButton(
    id: &'static str,
    label: &'static str,
    disabled: bool,
    #[props(default)] active: bool,
    /// As tall as the filter field beside it, rather than the header's controls.
    #[props(default)]
    large: bool,
    onclick: EventHandler<MouseEvent>,
    children: Element,
) -> Element {
    let base = if large {
        ICON_BUTTON.replacen(ICON_BUTTON_SIZE, ICON_BUTTON_LARGE, 1)
    } else {
        ICON_BUTTON.to_owned()
    };
    let class = if active {
        format!("{base} {ICON_BUTTON_ACTIVE}")
    } else {
        base
    };
    rsx! {
        button {
            id,
            class,
            aria_pressed: active.then_some("true"),
            r#type: "button",
            aria_label: label,
            title: label,
            aria_disabled: disabled.then_some("true"),
            onclick: move |event| {
                if !disabled {
                    onclick.call(event);
                }
            },
            {children}
        }
    }
}

#[component]
fn TreeFilterBox() -> Element {
    let mut store = use_context::<WorkspaceStore>();
    let search = use_context::<SearchStore>();
    let mut input = use_signal(|| None::<web_sys::HtmlInputElement>);
    // Cmd+F asks by bumping a counter; the count at mount is not a request.
    let mut seen = use_signal(|| *store.filter_focus.peek());
    use_effect(move || {
        let requests = (store.filter_focus)();
        if requests != *seen.peek() {
            seen.set(requests);
            if let Some(field) = input.peek().as_ref() {
                let _ = field.focus();
                field.select();
            }
        }
    });
    let agents = use_context::<AgentsStore>();
    let holds = !held(
        &store.tabs.read(),
        &store.scratch.read(),
        &agents.live.read(),
        &store.tree.read(),
    )
    .is_empty();
    let held_only = (store.held_only)() && holds;
    rsx! {
        div { class: "flex shrink-0 items-center gap-1 border-b border-line p-2",
            input {
                id: "tree-filter",
                class: FILTER_FIELD,
                r#type: "text",
                spellcheck: "false",
                autocomplete: "off",
                placeholder: "Filter by name, Enter to search",
                aria_label: "Filter the tree by name",
                value: "{store.filter}",
                onmounted: move |event| {
                    input.set(dom::element_of(&event.data()).and_then(|element| element.dyn_into().ok()));
                },
                oninput: move |event| store.filter.set(event.value()),
                onkeydown: move |event| match event.key() {
                    Key::Enter => {
                        let query = store.filter.peek().clone();
                        search.run(query);
                    }
                    Key::Escape if !store.filter.peek().is_empty() => {
                        event.prevent_default();
                        event.stop_propagation();
                        store.filter.set(String::new());
                    }
                    // Not in Electron, whose tree takes no keys: down from the filter goes to the tree.
                    Key::ArrowDown => {
                        event.prevent_default();
                        dom::focus(&format!("#{TREE_ID}"));
                    }
                    _ => {}
                },
            }
            if holds {
                IconButton {
                    id: "held-filter",
                    label: "Show only requests agents opened or drafted",
                    disabled: false,
                    active: held_only,
                    large: true,
                    onclick: move |_| {
                        let mut held_only = store.held_only;
                        held_only.toggle();
                    },
                    {glyph(icons::AGENT, ICON_SIZE, "")}
                }
            }
        }
    }
}

/// The rows the tree paints, in order, as positions in the catalog.
#[derive(Debug, PartialEq)]
struct Rows {
    rows: Vec<usize>,
    matched: HashSet<usize>,
    filtering: bool,
}

/// A press on a row that may become a drag.
#[derive(Debug, Clone)]
struct Drag {
    id: String,
    name: String,
    start: (f64, f64),
    pointer: (f64, f64),
    active: bool,
    /// The row index under the pointer, the side the plan settled on, and the plan's writes.
    target: Option<(usize, DropSide, Vec<MutateOp>)>,
}

/// `sideFor`: a request splits at its middle, a group keeps a band at each edge for beside.
fn side_for(offset: f64, row: f64, group: bool) -> DropSide {
    if !group {
        return if offset < row / 2.0 {
            DropSide::Before
        } else {
            DropSide::After
        };
    }
    if offset < row * EDGE_RATIO {
        DropSide::Before
    } else if offset > row * (1.0 - EDGE_RATIO) {
        DropSide::After
    } else {
        DropSide::Inside
    }
}

/// `destinationOf`: the group a drop moves into, which unfolds so the moved row stays in view.
fn destination(ops: &[MutateOp]) -> Option<&str> {
    ops.iter().find_map(|op| match op {
        MutateOp::Move { parent_id, .. } => Some(parent_id.as_str()),
        _ => None,
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Action {
    Send,
    CopyAsCommand,
    Edit,
    Run,
    NewRequest(RequestKind),
    NewFolder,
    Import,
    Duplicate,
    Rename,
    Reveal,
    Delete,
    SaveDraft,
    DiscardDraft,
}

/// What a row stands for besides its file (record 100).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Draft {
    /// A request an agent drafted that no file holds yet.
    New,
    /// An agent's edit of a request whose file is as it was.
    Edited,
}

fn draft_of(store: WorkspaceStore, node_id: &str) -> Option<Draft> {
    store
        .scratch
        .peek()
        .iter()
        .find(|item| item.node_id == node_id)
        .map(|item| if item.is_new() { Draft::New } else { Draft::Edited })
}

/// The kinds a group's New request submenu makes, in the `+` form's order.
const NEW_REQUEST_KINDS: [(RequestKind, &str); 5] = [
    (RequestKind::HttpRequest, "HTTP"),
    (RequestKind::GrpcRequest, "gRPC"),
    (RequestKind::KafkaProducer, "Kafka producer"),
    (RequestKind::KafkaConsumer, "Kafka consumer"),
    (RequestKind::SqlRequest, "SQL"),
];

/// The title of the dialog that names a request the submenu makes.
fn new_request_title(kind: RequestKind) -> &'static str {
    match kind {
        RequestKind::HttpRequest => "New HTTP request",
        RequestKind::GrpcRequest => "New gRPC request",
        RequestKind::KafkaProducer => "New Kafka producer",
        RequestKind::KafkaConsumer => "New Kafka consumer",
        RequestKind::SqlRequest => "New SQL request",
    }
}

/// `SidebarContextMenu`: what a right-click on `node` offers, in Electron's order. A draft adds
/// saving it into the collection and throwing it away; one no file holds yet offers nothing that
/// needs the file.
fn entries(node: &CatalogNode, draft: Option<Draft>) -> Vec<Entry<Action>> {
    let mut list = Vec::new();
    let group = node.kind.is_group();
    if !group && !matches!(verb(node), Verb::Unsupported) {
        list.push(Entry::item("Send", icons::send(), Action::Send).shortcut("Enter"));
        list.push(Entry::item(
            "Copy as cURL or grpcurl",
            glyph(icons::COMMAND, ICON_SIZE, ""),
            Action::CopyAsCommand,
        ));
        list.push(Entry::Separator);
    }
    if draft.is_some() {
        list.extend([
            Entry::item(
                "Save to collection",
                glyph(icons::SAVE, ICON_SIZE, ""),
                Action::SaveDraft,
            ),
            Entry::item(
                "Discard draft",
                glyph(icons::CLOSE, ICON_SIZE, ""),
                Action::DiscardDraft,
            )
            .danger(),
        ]);
        if draft == Some(Draft::New) {
            return list;
        }
        list.push(Entry::Separator);
    }
    if group {
        let (label, path) = if node.kind == CatalogNodeKind::Collection {
            ("Edit collection", icons::COLLECTION)
        } else {
            ("Edit folder", icons::FOLDER)
        };
        list.extend([
            Entry::item(label, glyph(path, ICON_SIZE, ""), Action::Edit),
            Entry::Separator,
            Entry::item("Run…", icons::run_all(), Action::Run),
            Entry::Separator,
            Entry::submenu(
                "New request",
                glyph(icons::NEW_REQUEST, ICON_SIZE, ""),
                NEW_REQUEST_KINDS
                    .iter()
                    .map(|&(kind, label)| {
                        let (path, tint) = kind_glyph(kind);
                        Entry::item(label, glyph(path, ICON_SIZE, tint), Action::NewRequest(kind))
                    })
                    .collect(),
            ),
            Entry::item("New folder", glyph(icons::NEW_FOLDER, ICON_SIZE, ""), Action::NewFolder),
            Entry::item(
                "Import from cURL or grpcurl…",
                glyph(icons::IMPORT, ICON_SIZE, ""),
                Action::Import,
            ),
            Entry::Separator,
        ]);
    } else {
        list.push(Entry::item(
            "Duplicate",
            glyph(icons::DUPLICATE, ICON_SIZE, ""),
            Action::Duplicate,
        ));
    }
    list.extend([
        Entry::item("Rename", glyph(icons::RENAME, ICON_SIZE, ""), Action::Rename),
        Entry::item("Reveal in Finder", glyph(icons::REVEAL, ICON_SIZE, ""), Action::Reveal),
        Entry::Separator,
        Entry::item("Delete", glyph(icons::DELETE, ICON_SIZE, ""), Action::Delete).danger(),
    ]);
    list
}

/// What App.tsx's sidebar callbacks do. The questions are the page's own dialogs; what they
/// decide leaves as a mutation, and the rest as the intent the engine round will carry out.
fn perform(store: WorkspaceStore, session: SessionStore, action: Action, node: &CatalogNode) {
    let node_id = node.id.clone();
    match action {
        Action::Send => {
            open_node(store, &node_id);
            session.send(store, &node_id);
        }
        // Both stay in the page, as Electron's renderer keeps them: the aside and the runner are
        // views, and the engine hears from them only when they ask it something.
        Action::CopyAsCommand => {
            open_node(store, &node_id);
            let mut open = session.command_open;
            open.set(true);
        }
        Action::Edit => open_node(store, &node_id),
        Action::Run => {
            store.select(&node_id);
            let mut overlay = session.overlay;
            overlay.set(Some(Overlay::Runner { node_id }));
        }
        // The `+` form's Method field too, so a request made here is sendable as made.
        Action::NewRequest(RequestKind::GrpcRequest) => {
            session.ask(Ask::GrpcRequest {
                title: new_request_title(RequestKind::GrpcRequest).to_owned(),
                on_confirm: Rc::new(move |name, method| {
                    let op = MutateOp::CreateRequest {
                        parent_id: node_id.clone(),
                        name,
                        kind: RequestKind::GrpcRequest,
                        order: None,
                    };
                    session.create_and_open(store, op, method);
                }),
            });
        }
        Action::NewRequest(kind) => {
            session.ask_name(
                new_request_title(kind).to_owned(),
                CREATE_SUBMIT,
                String::new(),
                move |name| {
                    session.mutate_and_open(
                        store,
                        MutateOp::CreateRequest {
                            parent_id: node_id.clone(),
                            name,
                            kind,
                            order: None,
                        },
                    );
                },
            );
        }
        Action::NewFolder => {
            session.ask_name("New folder".to_owned(), CREATE_SUBMIT, String::new(), move |name| {
                session.mutate(MutateOp::CreateFolder {
                    parent_id: node_id.clone(),
                    name,
                    order: None,
                });
            });
        }
        Action::Import => {
            store.select(&node_id);
            let mut import = session.import;
            import.set(Some(ImportAsk {
                parent_id: Some(node_id),
            }));
        }
        Action::Duplicate => session.duplicate(store, &node_id),
        Action::Rename => {
            session.ask_name(
                format!("Rename {}", node.name),
                "Rename",
                node.name.clone(),
                move |name| {
                    session.mutate(MutateOp::Rename {
                        target_id: node_id.clone(),
                        name,
                    });
                },
            );
        }
        Action::Reveal => {
            let file = node.file.clone();
            spawn_forever(async move {
                if let Err(error) = bridge::reveal_in_file_manager(&file).await {
                    session.fail(error);
                }
            });
        }
        Action::Delete => {
            let closes_unsaved = closes_unsaved(store, node);
            session.ask(Ask::Confirm {
                title: format!("Delete {}?", node.name),
                body: delete_warning(node.kind.is_group(), closes_unsaved),
                submit: "Delete".to_owned(),
                on_confirm: Rc::new(move || {
                    // `deleteNode`: a file deleted from here closes its tabs, where one that went
                    // from outside leaves them orphaned. Only on success: a refused delete keeps
                    // tabs whose files are still there.
                    let doomed = doomed_tabs(store, &node_id);
                    let op = MutateOp::Delete {
                        target_id: node_id.clone(),
                    };
                    spawn_forever(async move {
                        if session.mutated(op).await {
                            let mut tabs = store.tabs;
                            let mut tabs = tabs.write();
                            for id in &doomed {
                                tabs.close(id);
                            }
                        }
                    });
                }),
            });
        }
        Action::SaveDraft => session.save_draft(store, &node_id),
        // Asked first: the draft is the agent's work, and nothing else holds a copy of it.
        Action::DiscardDraft => {
            let body = if draft_of(store, &node_id) == Some(Draft::New) {
                DISCARD_NEW_WARNING
            } else {
                DISCARD_EDITED_WARNING
            };
            session.ask(Ask::Confirm {
                title: format!("Discard the draft of {}?", node.name),
                body: body.to_owned(),
                submit: "Discard".to_owned(),
                on_confirm: Rc::new(move || session.discard_draft(store, &node_id)),
            });
        }
    }
}

const DISCARD_NEW_WARNING: &str = "The request was never saved to the collection, so it goes with the draft.";
const DISCARD_EDITED_WARNING: &str = "The collection's file stays as it was before the agent edited it.";

const CREATE_SUBMIT: &str = "Create";

/// The open tabs deleting `node_id` closes: the node's own, and every one under it.
fn doomed_tabs(store: WorkspaceStore, node_id: &str) -> Vec<String> {
    let tree = store.tree.peek().clone();
    let tabs = store.tabs.peek();
    tabs.tabs
        .iter()
        .filter(|tab| {
            let mut at = tree.get(&tab.node_id);
            while let Some(current) = at {
                if current.id == node_id {
                    return true;
                }
                at = current.parent_id.as_deref().and_then(|parent| tree.get(parent));
            }
            false
        })
        .map(|tab| tab.node_id.clone())
        .collect()
}

/// Whether deleting `node` closes a tab with unsaved edits: the node's own, or one under it.
fn closes_unsaved(store: WorkspaceStore, node: &CatalogNode) -> bool {
    let doomed = doomed_tabs(store, &node.id);
    let tabs = store.tabs.peek();
    doomed.iter().any(|id| tabs.get(id).is_some_and(|tab| tab.dirty()))
}

/// `deleteWarning` in `App.tsx`.
fn delete_warning(group: bool, closes_unsaved: bool) -> String {
    let what = if group {
        "The directory and everything inside it is removed from disk."
    } else {
        "The request file is removed from disk."
    };
    let unsaved = if closes_unsaved {
        " Unsaved edits in the tabs this closes go with it."
    } else {
        ""
    };
    format!("{what} preman has no undo for this, so recover it with git if you need to.{unsaved}")
}

/// A row's click: select it, then fold a group (not while filtering, where every group shows open)
/// or open a request's tab.
fn activate(store: WorkspaceStore, tree: &Tree, at: usize, filtering: bool) {
    let node = &tree.nodes[at];
    if node.kind.is_group() {
        store.select(&node.id);
        if !filtering {
            store.toggle(&node.id);
        }
    } else {
        open_node(store, &node.id);
    }
}

/// `SkeletonList` under the sidebar header while a workspace opens, after `SKELETON_DELAY_MS`:
/// before then the catalog is usually there, and a placeholder would live two frames.
#[component]
fn OpeningSkeleton() -> Element {
    let appearance = use_context::<AppearanceStore>();
    let row_height = appearance.preferences.read().density.tokens().row;
    let mut elapsed = use_signal(|| false);
    let mut height = use_signal(|| FALLBACK_VIEWPORT_PX);
    use_future(move || async move {
        dom::sleep(SKELETON_DELAY_MS).await;
        elapsed.set(true);
    });
    let widths = skeleton_widths(skeleton_row_count(height(), row_height));
    rsx! {
        div {
            class: "flex min-h-0 flex-1 flex-col overflow-hidden",
            aria_busy: "true",
            onresize: move |event| {
                if let Ok(size) = event.data().get_content_box_size() {
                    height.set(size.height);
                }
            },
            if elapsed() {
                span { id: "sidebar-skeleton", role: "status", class: "sr-only", "Opening workspace" }
                for (index, width) in widths.into_iter().enumerate() {
                    div {
                        key: "{index}",
                        aria_hidden: "true",
                        class: "flex shrink-0 items-center px-gutter",
                        style: "height: {row_height}px",
                        {skeleton_block(Some(width), "h-2")}
                    }
                }
            }
        }
    }
}

#[component]
fn EmptyPane(message: &'static str, hint: &'static str) -> Element {
    rsx! {
        div { class: "flex min-h-0 flex-1 flex-col items-center justify-center gap-1 px-6 text-center",
            p { class: "text-xs text-ink-dim", "{message}" }
            p { class: "text-2xs text-ink-faint", "{hint}" }
        }
    }
}

#[component]
fn TreeView() -> Element {
    let store = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let appearance = use_context::<AppearanceStore>();
    let agents = use_context::<AgentsStore>();
    let row_height = use_memo(move || appearance.preferences.read().density.tokens().row);
    let held = use_memo(move || {
        held(
            &store.tabs.read(),
            &store.scratch.read(),
            &agents.live.read(),
            &store.tree.read(),
        )
    });
    let rows = use_memo(move || {
        let tree = store.tree.read();
        let held = held.read();
        if *store.held_only.read() && !held.is_empty() {
            let mut ids: HashSet<String> = held.keys().cloned().collect();
            // Both filters narrow: the agent's requests whose names the typed text matches.
            if let Some(named) = tree.filter(&store.filter.read()) {
                let matched: HashSet<&str> = named.matched.iter().map(|&at| tree.nodes[at].id.as_str()).collect();
                ids.retain(|id| matched.contains(id.as_str()));
            }
            let filtered = tree.held(&ids);
            return Rows {
                rows: filtered.rows,
                matched: filtered.matched,
                filtering: true,
            };
        }
        match tree.filter(&store.filter.read()) {
            Some(filtered) => Rows {
                rows: filtered.rows,
                matched: filtered.matched,
                filtering: true,
            },
            None => Rows {
                rows: tree.visible(&store.collapsed.read()),
                matched: HashSet::new(),
                filtering: false,
            },
        }
    });
    let mut scroll_top = use_signal(|| 0.0_f64);
    let mut viewport = use_signal(|| {
        web_sys::window()
            .and_then(|window| window.inner_height().ok())
            .and_then(|height| height.as_f64())
            .unwrap_or(FALLBACK_VIEWPORT_PX)
    });
    let mut scroller = use_signal(|| None::<web_sys::Element>);
    let mut menu = use_signal(|| None::<(String, f64, f64)>);
    let mut drag = use_signal(|| None::<Drag>);
    let mut dropped_at = use_signal(|| f64::NEG_INFINITY);
    // An agent's reveal, or the reader's from the Agents section: the selected row, centred.
    use_effect(move || {
        if (store.reveal)() == 0 {
            return;
        }
        spawn(async move {
            dom::next_frame_within().await;
            let Some(element) = scroller.peek().clone() else {
                return;
            };
            let tree = store.tree.peek().clone();
            let Some(index) = store
                .selected
                .peek()
                .as_deref()
                .and_then(|id| tree.position(id))
                .and_then(|at| rows.peek().rows.iter().position(|row| *row == at))
            else {
                return;
            };
            let row = *row_height.peek();
            let top = index as f64 * row - (*viewport.peek() - row) / 2.0;
            element.set_scroll_top(top.max(0.0) as i32);
        });
    });

    let tree: Rc<Tree> = store.tree.read().clone();
    let status = *store.status.read();
    if store.root.read().is_none() {
        return match status {
            // `quiet`: the catalog is a few milliseconds away; a placeholder would live two frames.
            Status::Opening => rsx! { OpeningSkeleton {} },
            Status::Ready => rsx! { EmptyPane { message: "No workspace open.", hint: "Open one with Cmd+Shift+O." } },
        };
    }
    if tree.nodes.iter().all(|node| crate::model::tree::is_flows(node.kind)) {
        return rsx! { EmptyPane { message: "This workspace has no requests yet.", hint: "Add one with New collection." } };
    }
    if rows.read().rows.is_empty() {
        return rsx! { EmptyPane { message: "No requests match", hint: "Press Enter to search inside requests." } };
    }

    let row = row_height();
    // Keeps the selected row in view after a key moved it.
    let reveal = move |index: usize| {
        let Some(element) = scroller.peek().clone() else {
            return;
        };
        let row = *row_height.peek();
        let top = index as f64 * row;
        let current = f64::from(element.scroll_top());
        let height = *viewport.peek();
        if top < current {
            element.set_scroll_top(top as i32);
        } else if top + row > current + height {
            element.set_scroll_top((top + row - height).ceil() as i32);
        }
    };
    let mut open_menu_at_selection = move || {
        let Some(element) = scroller.peek().clone() else {
            return;
        };
        let tree = store.tree.peek().clone();
        let rows = rows.peek();
        let Some((index, node)) = store
            .selected
            .peek()
            .as_deref()
            .and_then(|id| tree.position(id))
            .and_then(|at| {
                rows.rows
                    .iter()
                    .position(|row| *row == at)
                    .map(|index| (index, &tree.nodes[at]))
            })
        else {
            return;
        };
        let rect = element.get_bounding_client_rect();
        let row = *row_height.peek();
        let y = rect.top() + (index as f64 + 1.0) * row - f64::from(element.scroll_top());
        menu.set(Some((node.id.clone(), rect.left() + DROP_LINE_INSET_PX, y)));
    };

    let all = rows.read();
    let total = all.rows.len();
    let first = ((scroll_top() / row).floor() as usize)
        .saturating_sub(OVERSCAN)
        .min(total);
    let last = (((scroll_top() + viewport()) / row).ceil() as usize + OVERSCAN).min(total);
    let collapsed = store.collapsed.read();
    let selected_at = store.selected.read().as_deref().and_then(|id| tree.position(id));
    let decorations = store.git.read();
    let held_rows = held.read();
    let holding = if all.filtering {
        HashSet::new()
    } else {
        tree.holding(&held_rows.keys().cloned().collect())
    };
    let tabs = store.tabs.read();
    let unsaved: HashSet<&str> = tabs
        .tabs
        .iter()
        .filter(|tab| tab.dirty())
        .map(|tab| tab.node_id.as_str())
        .collect();
    let scratch = store.scratch.read();
    let drafts: HashMap<&str, Draft> = scratch
        .iter()
        .map(|item| {
            let kind = if item.is_new() { Draft::New } else { Draft::Edited };
            (item.node_id.as_str(), kind)
        })
        .collect();
    let filter = store.filter.read().clone();
    let filtering = all.filtering;
    let active_descendant = selected_at
        .filter(|at| all.rows.contains(at))
        .map(|at| format!("tree-row-{at}"));
    let dragging = drag.read().as_ref().filter(|state| state.active).cloned();
    let dragged_at = dragging.as_ref().and_then(|state| tree.position(&state.id));

    let painted = all.rows[first..last].iter().enumerate().map(|(offset, &at)| {
        let index = first + offset;
        let node = &tree.nodes[at];
        let group = node.kind.is_group();
        let folded = group && !filtering && collapsed.contains(&node.id);
        let selected = selected_at == Some(at);
        let state = match (selected, dragged_at == Some(at)) {
            (_, true) => "opacity-40",
            (true, false) => "bg-selected",
            (false, false) => "hover:bg-hover",
        };
        let unsaved = unsaved.contains(node.id.as_str());
        let agent_mark = match held_rows.get(&node.id) {
            Some((title, running)) => Some((title.clone(), *running)),
            None if folded && holding.contains(&at) => Some((HELD_INSIDE.to_owned(), false)),
            None => None,
        };
        let decoration = decorations.get(&node.id).copied();
        let mark_title = git::title(unsaved, decoration);
        let draft = drafts.get(node.id.as_str()).copied();
        let name_class = match verb(node) {
            _ if group => NAME_GROUP,
            // Grey until saved: the row is where the request will go, not a file that is there.
            Verb::Unsupported => NAME_UNSUPPORTED,
            _ if draft == Some(Draft::New) => NAME_DRAFT,
            _ => NAME_REQUEST,
        };
        let draggable = draft != Some(Draft::New);
        let split = if filtering { split_name(&node.name, &filter) } else { None };
        let click_tree = tree.clone();
        let menu_id = node.id.clone();
        let press_id = node.id.clone();
        let press_name = node.name.clone();
        rsx! {
            div {
                key: "{node.id}",
                id: "tree-row-{at}",
                "data-node-id": "{node.id}",
                "data-scratch": match draft {
                    Some(Draft::New) => Some("new"),
                    Some(Draft::Edited) => Some("edited"),
                    None => None,
                },
                role: "treeitem",
                aria_level: "{node.depth + 1}",
                aria_selected: if selected { "true" } else { "false" },
                aria_expanded: group.then_some(if folded { "false" } else { "true" }),
                tabindex: "-1",
                class: "{ROW} {state}",
                style: "transform: translateY({index as f64 * row}px); padding-left: {f64::from(node.depth) * INDENT_PX}px",
                onclick: move |_| {
                    if dom::now() - *dropped_at.peek() < DROP_CLICK_MS {
                        return;
                    }
                    activate(store, &click_tree, at, filtering);
                    dom::focus(&format!("#{TREE_ID}"));
                },
                oncontextmenu: move |event| {
                    event.prevent_default();
                    event.stop_propagation();
                    let point = event.client_coordinates();
                    menu.set(Some((menu_id.clone(), point.x, point.y)));
                },
                onpointerdown: move |event| {
                    let mut carried = session.flow_carried;
                    carried.set(None);
                    if filtering
                        || !draggable
                        || event.trigger_button() != Some(dioxus::html::input_data::MouseButton::Primary)
                    {
                        return;
                    }
                    let point = event.client_coordinates();
                    drag.set(Some(Drag {
                        id: press_id.clone(),
                        name: press_name.clone(),
                        start: (point.x, point.y),
                        pointer: (point.x, point.y),
                        active: false,
                        target: None,
                    }));
                },
                span {
                    class: "flex shrink-0 items-center justify-end gap-0.5 overflow-hidden font-mono text-2xs",
                    style: "width: 7ch",
                    if group {
                        {glyph(icons::CARET_RIGHT, CARET_SIZE, if folded { CARET_FOLDED } else { CARET_OPEN })}
                        if node.kind == CatalogNodeKind::Collection {
                            {glyph(icons::COLLECTION, ICON_SIZE, "text-ink-dim")}
                        } else {
                            {glyph(icons::FOLDER, ICON_SIZE, "text-ink-dim")}
                        }
                    } else {
                        match verb(node) {
                            Verb::Unsupported => rsx! { span { class: "font-mono text-2xs text-ink-faint", "{UNSUPPORTED_LABEL}" } },
                            Verb::Grpc => rsx! { span { class: "font-mono text-2xs text-method-grpc", "{GRPC_LABEL}" } },
                            Verb::Kafka { label } => rsx! { span { class: "font-mono text-2xs {KAFKA_CLASS}", "{label}" } },
                            Verb::Sql => rsx! { SqlMarkGlyph { node_id: node.id.clone(), class: "" } },
                            Verb::Http { label, class } => rsx! { span { class: "font-mono text-2xs uppercase {class}", "{label}" } },
                        }
                    }
                }
                span { class: name_class,
                    match split {
                        Some((before, matched, after)) => rsx! {
                            "{before}"
                            strong { class: "font-bold", "{matched}" }
                            "{after}"
                        },
                        None => rsx! { "{node.name}" },
                    }
                }
                if let Some((title, running)) = agent_mark {
                    span {
                        class: "flex shrink-0 items-center",
                        "data-agent-mark": if running { "running" } else { "held" },
                        title: "{title}",
                        role: "img",
                        aria_label: "{title}",
                        {glyph(icons::AGENT, MARK_SIZE, if running { "text-ok" } else { "text-glyph" })}
                    }
                }
                span {
                    class: "shrink-0 text-center font-mono text-2xs leading-none",
                    style: "width: 10px",
                    title: mark_title,
                    if unsaved {
                        span { class: "inline-block size-1.5 rounded-full bg-accent", role: "img", aria_label: git::UNSAVED_TITLE }
                    } else if let Some(decoration) = decoration {
                        {mark(decoration)}
                    }
                }
            }
        }
    });

    let indicator = dragging.as_ref().and_then(|state| state.target.as_ref()).filter(|target| !target.2.is_empty()).map(|(index, side, _)| {
        let top = *index as f64 * row;
        let depth = all.rows.get(*index).map_or(0.0, |at| f64::from(tree.nodes[*at].depth));
        match side {
            DropSide::Inside => rsx! { div { class: DROP_INSIDE, style: "top: {top}px" } },
            DropSide::Before | DropSide::After => {
                let line = if *side == DropSide::Before { top } else { top + row };
                rsx! { div { class: DROP_LINE, style: "top: {line}px; left: {depth * INDENT_PX + DROP_LINE_INSET_PX}px" } }
            }
        }
    });
    let pill = dragging.as_ref().map(|state| {
        let refused = state.target.as_ref().is_none_or(|target| target.2.is_empty());
        rsx! {
            div {
                class: if refused { DRAG_PILL_REFUSED } else { DRAG_PILL },
                style: "left: {state.pointer.0 + 8.0}px; top: {state.pointer.1 - row / 2.0}px",
                span { class: "truncate", "{state.name}" }
            }
        }
    });
    let menu_node = menu
        .read()
        .as_ref()
        .and_then(|(id, x, y)| tree.get(id).map(|node| (node.clone(), *x, *y)));

    rsx! {
        div { class: "min-h-0 flex-1",
            div {
                id: TREE_ID,
                role: "tree",
                aria_label: "Requests",
                tabindex: "0",
                aria_activedescendant: active_descendant,
                class: "h-full overflow-x-hidden overflow-y-auto overscroll-contain select-none outline-none",
                onmounted: move |event| scroller.set(dom::element_of(&event.data())),
                onscroll: move |event| scroll_top.set(event.data().scroll_top()),
                onresize: move |event| {
                    if let Ok(size) = event.data().get_content_box_size() {
                        viewport.set(size.height);
                    }
                },
                oncontextmenu: move |event| event.prevent_default(),
                onkeydown: move |event| {
                    let key = match event.key() {
                        Key::ArrowUp => TreeKey::Up,
                        Key::ArrowDown => TreeKey::Down,
                        Key::ArrowLeft => TreeKey::Left,
                        Key::ArrowRight => TreeKey::Right,
                        Key::Home => TreeKey::Home,
                        Key::End => TreeKey::End,
                        Key::Enter => {
                            event.prevent_default();
                            let tree = store.tree.peek().clone();
                            let filtering = rows.peek().filtering;
                            if let Some(at) = store.selected.peek().as_deref().and_then(|id| tree.position(id)) {
                                activate(store, &tree, at, filtering);
                            }
                            return;
                        }
                        Key::ContextMenu => {
                            event.prevent_default();
                            open_menu_at_selection();
                            return;
                        }
                        Key::F10 if event.modifiers().shift() => {
                            event.prevent_default();
                            open_menu_at_selection();
                            return;
                        }
                        _ => return,
                    };
                    event.prevent_default();
                    let tree = store.tree.peek().clone();
                    let rows = rows.peek();
                    let collapsed = store.collapsed.peek();
                    let selected = store.selected.peek().as_deref().and_then(|id| tree.position(id));
                    let folded = |at: usize| !rows.filtering && collapsed.contains(&tree.nodes[at].id);
                    let next = navigate(&tree, &rows.rows, selected, key, folded);
                    drop(collapsed);
                    match next {
                        Some(Move::Select(at)) => {
                            store.select(&tree.nodes[at].id);
                            if let Some(index) = rows.rows.iter().position(|row| *row == at) {
                                reveal(index);
                            }
                        }
                        Some(Move::Toggle(at)) if !rows.filtering => store.toggle(&tree.nodes[at].id),
                        _ => {}
                    }
                },
                onpointermove: move |event| {
                    if drag.peek().is_none() {
                        return;
                    }
                    let point = event.client_coordinates();
                    let Some(element) = scroller.peek().clone() else {
                        return;
                    };
                    let mut state = drag.write();
                    let Some(state) = state.as_mut() else {
                        return;
                    };
                    if !state.active
                        && (point.x - state.start.0).hypot(point.y - state.start.1) < DRAG_THRESHOLD_PX
                    {
                        return;
                    }
                    if !state.active {
                        // Captured, so a request can be carried out of the sidebar onto a flow.
                        dom::capture_pointer(&event);
                        let tree = store.tree.peek().clone();
                        if let Some(node) = tree.get(&state.id).filter(|node| node.kind == CatalogNodeKind::Request) {
                            let mut carried = session.flow_carried;
                            carried.set(Some(FlowDrop {
                                node_id: node.id.clone(),
                                name: node.name.clone(),
                                method: node.label.clone(),
                                x: point.x,
                                y: point.y,
                            }));
                        }
                    }
                    state.active = true;
                    state.pointer = (point.x, point.y);
                    let row = *row_height.peek();
                    let rect = element.get_bounding_client_rect();
                    if point.x < rect.left() || point.x > rect.right() || point.y < rect.top() || point.y > rect.bottom() {
                        state.target = None;
                        return;
                    }
                    let y = point.y - rect.top() + f64::from(element.scroll_top());
                    let tree = store.tree.peek().clone();
                    let rows = rows.peek();
                    let index = (y / row).floor();
                    state.target = (index >= 0.0)
                        .then_some(index as usize)
                        .and_then(|index| rows.rows.get(index).map(|at| (index, *at)))
                        .map(|(index, at)| {
                            let over = &tree.nodes[at];
                            let side = side_for(y - index as f64 * row, row, over.kind.is_group());
                            let plan = resolve_drop(&tree.nodes, &state.id, &over.id, side);
                            (index, plan.side, plan.ops)
                        });
                },
                onpointerup: move |_| {
                    let Some(state) = drag.take() else {
                        return;
                    };
                    if !state.active {
                        return;
                    }
                    dropped_at.set(dom::now());
                    let (x, y) = state.pointer;
                    let mut carried = session.flow_carried;
                    let request = carried.take();
                    if dom::covers(FLOW_CANVAS, x, y) {
                        if let Some(request) = request {
                            let mut flow_drop = session.flow_drop;
                            flow_drop.set(Some(FlowDrop { x, y, ..request }));
                        }
                        return;
                    }
                    if let Some((_, _, ops)) = state.target.filter(|target| !target.2.is_empty()) {
                        if let Some(parent) = destination(&ops) {
                            store.expand(parent);
                        }
                        store.intent(Intent::Apply { ops });
                    }
                },
                onpointerleave: move |_| drag.set(None),
                onpointercancel: move |_| drag.set(None),
                // A one-item keyed list, because Dioxus ignores a key outside a list: a new row
                // height mounts fresh rows rather than sliding every row to its new offset.
                for height in std::iter::once(row) {
                    div {
                        key: "{height}",
                        class: "relative w-full",
                        style: "height: {total as f64 * height}px",
                        {painted.clone()}
                        {indicator.clone()}
                    }
                }
            }
            {pill}
        }
        // A list, so a menu opened somewhere else mounts afresh and takes focus again.
        for (node, x, y) in menu_node {
            ContextMenu {
                key: "{node.id}-{x}-{y}",
                anchor: Anchor::pointer(x, y),
                entries: entries(&node, draft_of(store, &node.id)),
                on_pick: move |action| perform(store, session, action, &node),
                on_dismiss: move |()| {
                    menu.set(None);
                    dom::focus(&format!("#{TREE_ID}"));
                },
            }
        }
    }
}

/// `NodeMark`'s git half: the status letter in its tone.
fn mark(decoration: GitDecoration) -> Element {
    let (glyph, tone, _) = decoration.mark();
    rsx! { span { class: tone, "{glyph}" } }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_a_request_row_when_pointing_then_it_splits_at_the_middle() {
        assert_eq!(side_for(5.0, 24.0, false), DropSide::Before);
        assert_eq!(side_for(12.0, 24.0, false), DropSide::After);
    }

    #[test]
    fn given_a_group_row_when_pointing_then_the_edges_are_beside_and_the_middle_inside() {
        assert_eq!(side_for(6.0, 24.0, true), DropSide::Before);
        assert_eq!(side_for(12.0, 24.0, true), DropSide::Inside);
        assert_eq!(side_for(18.0, 24.0, true), DropSide::After);
    }

    #[test]
    fn given_a_request_when_listing_the_menu_then_it_matches_electron() {
        let node = crate::model::tests::request("c/r", "c", 1000.0, 1);
        assert_eq!(
            labels(&entries(&node, None)),
            [
                "Send",
                "Copy as cURL or grpcurl",
                "-",
                "Duplicate",
                "Rename",
                "Reveal in Finder",
                "-",
                "Delete"
            ]
        );
    }

    fn labels(all: &[Entry<Action>]) -> Vec<&str> {
        all.iter()
            .map(|entry| match entry {
                Entry::Item { label, .. } | Entry::Submenu { label, .. } => label.as_ref(),
                Entry::Separator => "-",
                Entry::Label(text) => text.as_ref(),
            })
            .collect()
    }

    #[test]
    fn given_a_new_draft_when_listing_the_menu_then_it_offers_nothing_that_needs_a_file() {
        let node = crate::model::tests::request("c/r", "c", 1000.0, 1);
        assert_eq!(
            labels(&entries(&node, Some(Draft::New))),
            [
                "Send",
                "Copy as cURL or grpcurl",
                "-",
                "Save to collection",
                "Discard draft"
            ]
        );
        let edited = entries(&node, Some(Draft::Edited));
        assert_eq!(labels(&edited)[3..6], ["Save to collection", "Discard draft", "-"]);
        assert_eq!(labels(&edited).last(), Some(&"Delete"));
    }
}
