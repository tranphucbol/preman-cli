//! The sidebar's lower sections under Collections (record 099): the environments to send with,
//! and the agents that called preman with what they called. Each folds under its header, and the
//! folds are part of the layout, so the next launch opens the same way.

use std::rc::Rc;

use dioxus::prelude::*;
use protocol::MutateOp;
use protocol::mcp::{McpCall, McpState};
use protocol::mock::CodeMock;

use crate::agent_window::AgentsStore;
use crate::code_mock_pane::{CodeMockStore, ask_new_mock};
use crate::controls::{CopyButton, CopyRead};
use crate::dom;
use crate::fold::use_fold;
use crate::icons::{self, CARET_SIZE, ICON_SIZE, MARK_SIZE, glyph};
use crate::layout::LayoutStore;
use crate::menu::{ContextMenu, Entry};
use crate::method::method_class;
use crate::mock_pane::{MockStore, sidebar_state};
use crate::model::agents::{self, Agent, RECENT_MS, Topic};
use crate::model::code_mock::code_sidebar_words;
use crate::model::mock::{address_url, state_tag};
use crate::popover::{Align, Anchor};
use crate::session::{Ask, Overlay, SessionStore, open_node};
use crate::workspace::WorkspaceStore;
use futures_util::FutureExt;

pub(crate) const HEADER: &str = "flex h-tab shrink-0 items-center gap-1 px-2";
const TOGGLE: &str = "flex min-w-0 items-center gap-1 rounded-sm text-xs font-medium text-ink-dim hover:text-ink";
pub(crate) const CARET_OPEN: &str = "text-glyph transition-transform duration-(--duration-glyph) ease-out rotate-90";
pub(crate) const CARET_FOLDED: &str = "text-glyph transition-transform duration-(--duration-glyph) ease-out";
/// A lower section is as tall as its rows and gives way only when Collections reaches its floor;
/// then it scrolls. Environments keeps its rows, up to a third of the column, so a long Agents
/// list cannot squeeze the environments down to one row. A shrinking section stops at its header:
/// at zero height the header would still paint, over the section under it.
const AGENTS_SECTION_ID: &str = "sidebar-agents";
const LOWER: &str = "flex min-h-tab shrink flex-col border-t border-line";
/// The mocks' list is the column's last and gives way like Agents, so a short window keeps both
/// headers and scrolls the endpoints instead of cutting them off at the bottom.
const MOCKS: &str = "flex max-h-[35%] min-h-tab shrink flex-col border-t border-line";
pub(crate) const ENVIRONMENTS: &str = "flex max-h-[35%] min-h-0 shrink-0 flex-col border-t border-line";
pub(crate) const LOWER_FOLDED: &str = "flex shrink-0 flex-col border-t border-line";
/// The gap under the last row is a pseudo-element, not padding: padding would hold a shutting
/// list open by its own height.
pub(crate) const LIST: &str = "min-h-0 overflow-y-auto after:block after:h-1";
pub(crate) const LIST_MOVING: &str = "min-h-0 overflow-hidden after:block after:h-1";
/// The tree's row: a 7ch lead column, then the name, then the meta, so the three sections share
/// their edges.
pub(crate) const ROW: &str = "group flex h-row w-full min-w-0 items-center gap-1.5 pr-gutter text-left";
pub(crate) const LEAD: &str = "flex shrink-0 items-center justify-end gap-0.5 overflow-hidden font-mono text-2xs";
pub(crate) const LEAD_WIDTH: &str = "width: 7ch";
pub(crate) const NAME: &str = "min-w-0 flex-1 truncate text-xs text-ink";
const NAME_CHOSEN: &str = "min-w-0 flex-1 truncate text-xs font-medium text-ink";
const META: &str = "shrink-0 text-2xs tabular-nums text-ink-faint";
/// An environment row's send-with control. Every row keeps its room, so the names and metas share
/// one right edge; the ones not chosen show on hover or focus and stay in the tab order.
const RADIO: &str =
    "flex h-full shrink-0 items-center rounded-sm px-1 transition-[color,opacity] duration-(--duration-press) ease-out";
const RADIO_CHOSEN: &str = "text-accent";
const RADIO_IDLE: &str = "text-glyph opacity-0 hover:text-ink focus-visible:opacity-100 group-hover:opacity-100";
pub(crate) const EMPTY: &str = "px-3 py-2 text-xs text-ink-faint";
/// What the sidebar and Settings → MCP both say before any agent called.
pub const NO_AGENT_YET: &str = "No agent has called preman yet.";
/// One tree level, as Collections steps it: a request sits one under its agent, its calls one
/// more. A request's lead keeps a glyph's room after its caret, as a folder's does, so carets
/// and names both step by one level.
const TOPIC_INDENT: &str = "padding-left: 12px";
const CALL_INDENT: &str = "padding-left: 24px";
const FAILED: &str = "failed";
/// A row's one action, shown on hover or focus. It takes no room until shown, so the meta keeps
/// its column's edge.
const HOVER_ACTION: &str = "hidden shrink-0 rounded-sm px-1 text-2xs text-ink-dim hover:text-ink focus-visible:inline-flex group-hover:inline-flex";
/// Joins an agent's name and a request's key into one fold; neither holds it.
const FOLD_SEPARATOR: char = '\u{1f}';
/// How an agent names a request by its path: `Collection/Folder/Request`.
const PATH_SEPARATOR: &str = "/";
const RUNNING: &str = "running";
const PERSONAL: &str = "personal";

#[derive(Clone, Copy, PartialEq)]
pub enum Section {
    Collections,
    Flows,
    Environments,
    Connections,
    Agents,
    Mock,
}

impl Section {
    fn id(self) -> &'static str {
        match self {
            Section::Collections => "collections",
            Section::Flows => "flows",
            Section::Environments => "environments",
            Section::Connections => "connections",
            Section::Agents => "agents",
            Section::Mock => "mock",
        }
    }

    pub fn open(self, layout: LayoutStore) -> bool {
        let sections = layout.sections.read();
        match self {
            Section::Collections => sections.collections,
            Section::Flows => sections.flows,
            Section::Environments => sections.environments,
            Section::Connections => sections.connections,
            Section::Agents => sections.agents,
            Section::Mock => sections.mock,
        }
    }

    pub fn toggle(self, layout: LayoutStore) {
        let mut sections = layout.sections;
        let mut sections = sections.write();
        let open = match self {
            Section::Collections => &mut sections.collections,
            Section::Flows => &mut sections.flows,
            Section::Environments => &mut sections.environments,
            Section::Connections => &mut sections.connections,
            Section::Agents => &mut sections.agents,
            Section::Mock => &mut sections.mock,
        };
        *open = !*open;
    }
}

/// The header's label as a fold button: the caret says which way it goes.
#[component]
pub fn SectionToggle(section: Section, label: String, #[props(default)] label_id: Option<&'static str>) -> Element {
    let layout = use_context::<LayoutStore>();
    let open = section.open(layout);
    rsx! {
        button {
            r#type: "button",
            id: "section-{section.id()}",
            class: TOGGLE,
            aria_expanded: if open { "true" } else { "false" },
            onclick: move |_| section.toggle(layout),
            {glyph(icons::CARET_RIGHT, CARET_SIZE, if open { CARET_OPEN } else { CARET_FOLDED })}
            span { id: label_id, class: "truncate", "{label}" }
        }
    }
}

pub(crate) const NEW_FLOW_BUTTON: &str = "flex size-control shrink-0 items-center justify-center rounded-sm text-glyph hover:bg-hover hover:text-ink disabled:opacity-40";

/// The menu of one environment, opened by a right-click or the menu key on its row.
#[derive(Clone, PartialEq)]
struct EnvironmentMenu {
    id: String,
    name: String,
    anchor: Anchor,
}

#[derive(Clone, Copy, PartialEq)]
enum EnvironmentAction {
    Rename,
    Delete,
}

fn environment_entries() -> Vec<Entry<EnvironmentAction>> {
    vec![
        Entry::item("Rename", glyph(icons::RENAME, ICON_SIZE, ""), EnvironmentAction::Rename),
        Entry::Separator,
        Entry::item("Delete", glyph(icons::DELETE, ICON_SIZE, ""), EnvironmentAction::Delete).danger(),
    ]
}

/// The row button of the environment `name`, for its menu to open below and focus to return to
/// when the menu closes. The radio at the row's end is too narrow to anchor a menu.
fn environment_row(name: &str) -> String {
    let quoted = name.replace('\\', "\\\\").replace('"', "\\\"");
    format!("#sidebar-environments [data-environment=\"{quoted}\"] > button[data-variables]")
}

fn perform_environment(
    workspace: WorkspaceStore,
    session: SessionStore,
    action: EnvironmentAction,
    target: &EnvironmentMenu,
) {
    let id = target.id.clone();
    let name = target.name.clone();
    match action {
        EnvironmentAction::Rename => {
            // The chosen one is chosen again under its new name: the engine sends with a name,
            // and the old one is gone.
            let chosen = session.environment.peek().clone().flatten().as_deref() == Some(name.as_str());
            session.ask_checked_name(
                format!("Rename {name}"),
                "Rename",
                name.clone(),
                Rc::new(move |name: String| {
                    let op = MutateOp::Rename {
                        target_id: id.clone(),
                        name,
                    };
                    if chosen {
                        Box::pin(session.make_environment(workspace, op))
                    } else {
                        Box::pin(session.mutate_checked(workspace, op, false))
                    }
                }),
            );
        }
        // A deleted chosen environment is dropped when the catalog without it arrives
        // (`adopt_sole_environment`), as one deleted outside preman is.
        EnvironmentAction::Delete => session.ask(Ask::Confirm {
            title: format!("Delete {name}?"),
            body: ENVIRONMENT_DELETE_WARNING.to_owned(),
            submit: "Delete".to_owned(),
            on_confirm: Rc::new(move || session.mutate(MutateOp::Delete { target_id: id.clone() })),
        }),
    }
}

const ENVIRONMENT_DELETE_WARNING: &str =
    "The environment file is removed from disk. preman has no undo for this, so recover it with git if you need to.";

#[component]
pub fn EnvironmentsSection() -> Element {
    let layout = use_context::<LayoutStore>();
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let mut menu = use_signal(|| None::<EnvironmentMenu>);
    let fold = use_fold(Section::Environments.open(layout));
    let environments = workspace.environments.read().clone();
    let chosen = session.environment.read().clone();
    let closed = workspace.root.read().is_none();
    let no_environment = chosen == Some(None);
    // The environment whose table is open, as the pane resolves it.
    let viewed = match &*session.overlay.read() {
        Some(Overlay::Variables { environment }) => environment
            .clone()
            .filter(|named| environments.iter().any(|candidate| &candidate.name == named))
            .or_else(|| chosen.clone().flatten()),
        _ => None,
    };
    rsx! {
        // The section keeps its open shape while its rows shut, so they fold inside it.
        section { id: "sidebar-environments", class: if fold.present() { ENVIRONMENTS } else { LOWER_FOLDED }, aria_label: "Environments",
            div { class: HEADER,
                SectionToggle { section: Section::Environments, label: "Environments" }
            }
            if fold.present() {
                div {
                    class: if fold.moving() { LIST_MOVING } else { LIST },
                    role: "radiogroup",
                    aria_label: "Environment",
                    onmounted: move |event| fold.mounted(&event),
                    if closed {
                        p { class: EMPTY, "No workspace is open." }
                    } else {
                        EnvironmentRow {
                            id: None,
                            name: None,
                            label: "No environment".to_owned(),
                            chosen: no_environment,
                            viewed: false,
                            personal: false,
                            menu,
                        }
                        for environment in environments {
                            EnvironmentRow {
                                key: "{environment.name}",
                                chosen: chosen.as_ref().and_then(|chosen| chosen.as_deref()) == Some(environment.name.as_str()),
                                viewed: viewed.as_deref() == Some(environment.name.as_str()),
                                label: environment.name.clone(),
                                id: Some(environment.id.clone()),
                                name: Some(environment.name.clone()),
                                personal: environment.personal,
                                menu,
                            }
                        }
                    }
                }
            }
        }
        // A list, so a menu opened on another row mounts afresh and takes focus again.
        for target in menu() {
            ContextMenu {
                key: "{target.id}-{target.anchor.rect.left}-{target.anchor.rect.top}",
                anchor: target.anchor,
                entries: environment_entries(),
                on_pick: {
                    let target = target.clone();
                    move |action| perform_environment(workspace, session, action, &target)
                },
                on_dismiss: move |()| {
                    menu.set(None);
                    dom::focus(&environment_row(&target.name));
                },
            }
        }
    }
}

/// A row opens its environment's table and only the radio at its end sends with it: browsing the
/// variables of STAGING must not quietly point the next Send at STAGING. "No environment" has no
/// table, so its row chooses it.
#[component]
fn EnvironmentRow(
    id: Option<String>,
    name: Option<String>,
    label: String,
    chosen: bool,
    viewed: bool,
    personal: bool,
    menu: Signal<Option<EnvironmentMenu>>,
) -> Element {
    let session = use_context::<SessionStore>();
    let key = name.clone().unwrap_or_default();
    let chooses = name.clone();
    // "No environment" is not a file, so it has nothing to rename or delete.
    let target = id.zip(name.clone());
    let keyed_target = target.clone();
    let opened = name.clone();
    let has_table = name.is_some();
    let (radio_tone, radio_path) = if chosen {
        (RADIO_CHOSEN, icons::ACTIVE_ON)
    } else {
        (RADIO_IDLE, icons::ACTIVE_OFF)
    };
    let radio_title = if chosen {
        format!("Sending with {label}")
    } else {
        format!("Send with {label}")
    };
    rsx! {
        // The fill says whose table is open, as the tree's says whose tab is; the check says
        // which one requests are sent with.
        div {
            class: if viewed { "{ROW} bg-selected" } else { "{ROW} hover:bg-hover" },
            "data-environment": key,
            "data-viewed": viewed.then_some(""),
            oncontextmenu: move |event| {
                event.prevent_default();
                event.stop_propagation();
                if let Some((id, name)) = target.clone() {
                    let point = event.client_coordinates();
                    menu.set(Some(EnvironmentMenu { id, name, anchor: Anchor::pointer(point.x, point.y) }));
                }
            },
            button {
                r#type: "button",
                class: "flex h-full min-w-0 flex-1 items-center gap-1.5 text-left",
                onkeydown: move |event| {
                    let shifted_f10 = event.key() == Key::F10 && event.modifiers().shift();
                    if event.key() != Key::ContextMenu && !shifted_f10 {
                        return;
                    }
                    let Some((id, name)) = keyed_target.clone() else { return };
                    let Some(anchor) = Anchor::below_element(&environment_row(&name), Align::Start) else {
                        return;
                    };
                    event.prevent_default();
                    menu.set(Some(EnvironmentMenu { id, name, anchor }));
                },
                "data-variables": has_table.then_some(""),
                aria_current: viewed.then_some("true"),
                title: has_table.then(|| format!("Show the variables of {label}")),
                onclick: move |_| match opened.clone() {
                    Some(environment) => {
                        let mut overlay = session.overlay;
                        overlay.set(Some(Overlay::Variables { environment: Some(environment) }));
                    }
                    None => session.choose_environment(None),
                },
                span { class: LEAD, style: LEAD_WIDTH }
                span { class: if chosen { NAME_CHOSEN } else { NAME }, "{label}" }
                if personal {
                    span { class: META, "{PERSONAL}" }
                }
            }
            button {
                r#type: "button",
                role: "radio",
                aria_checked: if chosen { "true" } else { "false" },
                aria_label: "{label}",
                title: radio_title,
                class: "{RADIO} {radio_tone}",
                onclick: move |_| session.choose_environment(chooses.clone()),
                {glyph(radio_path, MARK_SIZE, "")}
            }
        }
    }
}

#[component]
pub fn AgentsSection() -> Element {
    let layout = use_context::<LayoutStore>();
    let store = use_context::<AgentsStore>();
    let session = use_context::<SessionStore>();
    let fold = use_fold(Section::Agents.open(layout));
    let live = store.live.read();
    let off = matches!(live.state, McpState::Off);
    let list = agents::agents(&live);
    drop(live);
    // A one-line note has nothing to scroll: shrunk, it would show half a line under the header.
    let note = off || list.is_empty();
    let now = (store.now)();
    rsx! {
        section { id: AGENTS_SECTION_ID, class: if fold.present() && !note { LOWER } else { LOWER_FOLDED }, aria_label: "Agents",
            div { class: HEADER,
                SectionToggle { section: Section::Agents, label: "Agents" }
            }
            if fold.present() {
                div {
                    class: if fold.moving() { LIST_MOVING } else { LIST },
                    onmounted: move |event| fold.mounted(&event),
                    if off {
                        div { class: "flex items-center gap-2 px-3 py-2 text-xs text-ink-faint",
                            span { "MCP is off." }
                            button {
                                r#type: "button",
                                id: "agents-open-settings",
                                class: "rounded-sm text-xs text-ink-dim underline-offset-2 hover:text-ink hover:underline",
                                onclick: move |_| {
                                    let mut on_mcp = session.settings_on_mcp;
                                    on_mcp.set(true);
                                    let mut overlay = session.overlay;
                                    overlay.set(Some(Overlay::Settings));
                                },
                                "Open settings"
                            }
                        }
                    } else if list.is_empty() {
                        p { id: "agents-empty", class: EMPTY, "{NO_AGENT_YET}" }
                    } else {
                        for agent in list {
                            AgentRows { key: "{agent.name}", agent, now }
                        }
                    }
                }
            }
        }
    }
}

/// The mocks: the example mock's one row (its state and, while it listens, its address to copy),
/// then each code mock under `postman/mocks/` with the endpoints its script names (record 126).
/// A row opens its pane, where Start and Stop live.
#[component]
pub fn MockSection() -> Element {
    let layout = use_context::<LayoutStore>();
    let session = use_context::<SessionStore>();
    let workspace = use_context::<WorkspaceStore>();
    let mock = use_context::<MockStore>();
    let code = use_context::<CodeMockStore>();
    let fold = use_fold(Section::Mock.open(layout));
    let state = mock.state.read().clone();
    let (dot, words) = sidebar_state(&state, mock.host_failure.read().is_some());
    let address = state.address().map(address_url);
    let overlay_now = session.overlay.read().clone();
    let viewed = matches!(overlay_now, Some(Overlay::Mock { .. }));
    let open_key = match &overlay_now {
        Some(Overlay::CodeMock { key }) => Some(key.clone()),
        _ => None,
    };
    let closed = workspace.root.read().is_none();
    let mocks = code
        .list
        .read()
        .as_ref()
        .map(|list| list.mocks.clone())
        .unwrap_or_default();
    let listed = !mocks.is_empty();
    let read: CopyRead = {
        let address = address.clone();
        Callback::new(move |()| {
            let address = address.clone();
            async move { address }.boxed_local()
        })
    };
    let open_code = move |key: String| {
        let mut overlay = session.overlay;
        overlay.set(Some(Overlay::CodeMock { key }));
    };
    rsx! {
        section { id: "sidebar-mock", class: if fold.present() && listed { MOCKS } else { LOWER_FOLDED }, aria_label: "Mocks",
            div { class: HEADER,
                SectionToggle { section: Section::Mock, label: "Mocks" }
                div { class: "flex-1" }
                button {
                    r#type: "button",
                    id: "sidebar-new-mock",
                    class: NEW_FLOW_BUTTON,
                    aria_label: NEW_MOCK,
                    title: NEW_MOCK,
                    disabled: closed,
                    onclick: move |_| ask_new_mock(session, open_code),
                    {glyph(icons::ADD, ICON_SIZE, "")}
                }
            }
            if fold.present() {
                div {
                    class: if fold.moving() { LIST_MOVING } else { LIST },
                    onmounted: move |event| fold.mounted(&event),
                    if closed {
                        p { class: EMPTY, "No workspace is open." }
                    } else {
                        div { class: if viewed { "{ROW} bg-selected" } else { "{ROW} hover:bg-hover" },
                            button {
                                r#type: "button",
                                id: "sidebar-mock-row",
                                class: "flex h-full min-w-0 flex-1 items-center gap-1.5 text-left",
                                aria_current: viewed.then_some("true"),
                                "data-mock-state": "{state_tag(&state).0}",
                                onclick: move |_| {
                                    let mut overlay = session.overlay;
                                    overlay.set(Some(Overlay::Mock { focus: None }));
                                },
                                aria_label: "{EXAMPLES}: {words}",
                                title: "{words}",
                                span { class: LEAD, style: LEAD_WIDTH,
                                    {glyph(icons::BROADCAST, ICON_SIZE, "text-glyph")}
                                }
                                span { class: NAME, "{EXAMPLES}" }
                                span { class: "{STATUS_DOT} {dot}", aria_hidden: "true" }
                            }
                            if address.is_some() {
                                CopyButton { label: "Copy address", read }
                            }
                        }
                        for each in mocks {
                            CodeMockRows {
                                key: "{each.key}",
                                open: open_key.as_deref() == Some(each.key.as_str()),
                                mock: each,
                            }
                        }
                    }
                }
            }
        }
    }
}

const NEW_MOCK: &str = "New mock";
const EXAMPLES: &str = "Examples";
const STATUS_DOT: &str = "size-1.5 shrink-0 rounded-full";

/// One code mock's row, then a row per `// @endpoint` its default script names.
#[component]
fn CodeMockRows(mock: CodeMock, open: bool) -> Element {
    let session = use_context::<SessionStore>();
    let (dot, words) = code_sidebar_words(&mock);
    let key = mock.key.clone();
    let opened = move |_| {
        let mut overlay = session.overlay;
        overlay.set(Some(Overlay::CodeMock { key: key.clone() }));
    };
    rsx! {
        div {
            id: "sidebar-code-mock-{mock.name}",
            class: if open { "{ROW} bg-selected" } else { "{ROW} hover:bg-hover" },
            button {
                r#type: "button",
                class: "flex h-full min-w-0 flex-1 items-center gap-1.5 text-left",
                aria_current: open.then_some("true"),
                aria_label: "{mock.name}: {words}",
                title: "{words}",
                "data-code-mock": "{mock.name}",
                onclick: opened.clone(),
                span { class: LEAD, style: LEAD_WIDTH,
                    {glyph(icons::CODE, ICON_SIZE, "text-glyph")}
                }
                span { class: NAME, "{mock.name}" }
                span { class: "{STATUS_DOT} {dot}", aria_hidden: "true" }
            }
        }
        for endpoint in mock.endpoints.iter() {
            {
                let shown = format!("{} {}", endpoint.method, endpoint.path);
                let method = endpoint.method.clone();
                let path = endpoint.path.clone();
                rsx! {
                    button {
                        key: "{shown}",
                        r#type: "button",
                        class: "{ROW} hover:bg-hover",
                        style: TOPIC_INDENT,
                        title: "{shown}",
                        "data-endpoint": "{shown}",
                        onclick: opened.clone(),
                        span { class: "{LEAD} {method_class(Some(&method))}", style: LEAD_WIDTH, "{method}" }
                        span { class: "min-w-0 flex-1 truncate font-mono text-2xs text-ink-dim", "data-path": "", "{path}" }
                    }
                }
            }
        }
    }
}

#[component]
fn AgentRows(agent: Agent, now: u64) -> Element {
    let store = use_context::<AgentsStore>();
    let workspace = use_context::<WorkspaceStore>();
    let folded = store.is_folded(&agent.name);
    let fold = use_fold(!folded);
    let topics = agents::topics(&agent.calls, |call| here(workspace, call));
    let toggled = agent.name.clone();
    // The agent's glyph says how lately it called, as the chip's dot does: lit while a call
    // runs, softer for ten minutes after, grey after that.
    let (tone, state) = if agent.running {
        ("text-ok", "running")
    } else if now.saturating_sub(agent.last_at) < RECENT_MS {
        ("text-ok/60", "recent")
    } else {
        ("text-glyph", "idle")
    };
    let ago = agents::ago(agent.last_at, now);
    rsx! {
        button {
            r#type: "button",
            class: "{ROW} hover:bg-hover",
            "data-agent": "{agent.name}",
            aria_expanded: if folded { "false" } else { "true" },
            onclick: move |_| store.toggle(&toggled),
            span { class: LEAD, style: LEAD_WIDTH,
                {glyph(icons::CARET_RIGHT, CARET_SIZE, if folded { CARET_FOLDED } else { CARET_OPEN })}
                span { class: "flex shrink-0", "data-agent-state": state,
                    {glyph(icons::AGENT, ICON_SIZE, tone)}
                }
            }
            span { class: "min-w-0 flex-1 truncate text-xs font-medium text-ink", "{agent.name}" }
            span { class: META, "{ago}" }
        }
        if fold.present() {
            div { class: "overflow-hidden", onmounted: move |event| fold.mounted(&event),
                for topic in topics {
                    TopicRows { key: "{topic.key}", agent: agent.name.clone(), topic, now }
                }
            }
        }
    }
}

/// The calls an agent made on one request, folding under the request's name.
#[component]
fn TopicRows(agent: String, topic: Topic, now: u64) -> Element {
    let store = use_context::<AgentsStore>();
    let workspace = use_context::<WorkspaceStore>();
    let key = format!("{agent}{FOLD_SEPARATOR}{}", topic.key);
    let folded = store.is_folded(&key);
    let fold = use_fold(!folded);
    let (calls, failed) = agents::tally(&topic);
    let title = topic.node_id.clone().unwrap_or_else(|| topic.label.clone());
    let opened = topic.node_id.clone();
    rsx! {
        div { class: "{ROW} hover:bg-hover", style: TOPIC_INDENT, "data-topic": "{topic.label}",
            button {
                r#type: "button",
                class: "flex h-full min-w-0 flex-1 items-center gap-1.5 text-left",
                aria_expanded: if folded { "false" } else { "true" },
                title,
                onclick: move |_| store.toggle(&key),
                span { class: LEAD, style: LEAD_WIDTH,
                    {glyph(icons::CARET_RIGHT, CARET_SIZE, if folded { CARET_FOLDED } else { CARET_OPEN })}
                    span { class: "shrink-0", style: "width: {ICON_SIZE}px" }
                }
                span { class: NAME, "{topic.label}" }
                if topic.running {
                    span { class: "shrink-0 text-2xs tabular-nums text-ink", "{RUNNING}" }
                } else {
                    span { class: META,
                        "{calls}"
                        if let Some(failed) = failed {
                            ", "
                            span { class: "text-danger", "data-failed": "", "{failed}" }
                        }
                    }
                }
            }
            if let Some(node_id) = opened {
                button {
                    r#type: "button",
                    class: HOVER_ACTION,
                    "data-open-topic": "",
                    onclick: move |_| {
                        open_node(workspace, &node_id);
                        workspace.reveal_node(&node_id);
                    },
                    "Open"
                }
            }
        }
        if fold.present() {
            div { class: "overflow-hidden", onmounted: move |event| fold.mounted(&event),
                for (index, repeat) in agents::repeats(&topic.calls).into_iter().enumerate() {
                    CallRow { key: "{repeat.call.id}-{index}", call: repeat.call, times: repeat.times, node_id: topic.node_id.clone(), now }
                }
            }
        }
    }
}

#[component]
fn CallRow(call: McpCall, times: usize, node_id: Option<String>, now: u64) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let refused = agents::refused(&call);
    let running = call.running();
    let time = agents::duration(&call, now);
    // The request is the row above; a call names what the agent asked of it.
    let title = if refused {
        format!("{} failed", call.tool)
    } else {
        format!("{} · {}", call.tool, agents::subject(&call))
    };
    let clickable = node_id.is_some();
    rsx! {
        button {
            r#type: "button",
            class: if clickable { "{ROW} hover:bg-hover" } else { "{ROW} cursor-default" },
            style: CALL_INDENT,
            title,
            "data-call": "{call.tool}",
            "data-running": running.then_some(""),
            "data-refused": refused.then_some(""),
            onclick: move |_| {
                if let Some(node_id) = &node_id {
                    open_node(workspace, node_id);
                    workspace.reveal_node(node_id);
                }
            },
            span { class: LEAD, style: LEAD_WIDTH }
            span { class: "min-w-0 flex-1 truncate font-mono text-2xs text-ink-dim",
                "{call.tool}"
                if times > 1 {
                    span { class: "text-ink-faint", " ×{times}" }
                }
            }
            if refused {
                span { class: "shrink-0 text-2xs text-danger", "{FAILED}" }
            } else {
                span { class: if running { "shrink-0 text-2xs tabular-nums text-ink" } else { META }, "{time}" }
            }
        }
    }
}

/// The request a call was about, `(id, name)`, when it is in the workspace the window shows: by
/// id, by path of names, else by a name only one request has. A name two requests share is
/// neither.
fn here(workspace: WorkspaceStore, call: &McpCall) -> Option<(String, String)> {
    let root = workspace.root.peek().clone()?;
    if call.root.as_deref().is_some_and(|called| called != root) {
        return None;
    }
    let target = call.target.as_deref()?;
    let tree = workspace.tree.peek();
    let opens =
        |node: &&protocol::CatalogNode| !node.kind.is_group() && node.kind != protocol::CatalogNodeKind::FlowFolder;
    if let Some(node) = tree.get(target).filter(opens) {
        return Some((node.id.clone(), node.name.clone()));
    }
    let requests = || tree.nodes.iter().filter(opens);
    if target.contains(PATH_SEPARATOR) {
        let path_of = |id: &str| {
            let mut names: Vec<&str> = tree
                .ancestors(id)
                .iter()
                .filter_map(|ancestor| tree.get(ancestor).map(|node| node.name.as_str()))
                .collect();
            names.extend(tree.get(id).map(|node| node.name.as_str()));
            names.join(PATH_SEPARATOR)
        };
        if let Some(node) = requests().find(|node| path_of(&node.id) == target) {
            return Some((node.id.clone(), node.name.clone()));
        }
    }
    let mut named = requests().filter(|node| node.name == target);
    let first = named.next()?;
    named.next().is_none().then(|| (first.id.clone(), first.name.clone()))
}
