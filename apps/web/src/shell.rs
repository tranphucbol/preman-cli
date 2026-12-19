//! The window's layout: title bar, sidebar, tab bar, the exchange (request above, response below),
//! the console, and the status bar.
//!
//! The class strings are `App.tsx`'s, `Island.tsx`'s, `Handle.tsx`'s and `Controls.tsx`'s, whole
//! and literal so Tailwind finds them when `apps/web/island/shell.css` scans this file (`@source`).

use appearance::alerts::AlertPosition;
use appearance::islands::WindowStyle;
use appearance::preferences::Preferences;
use dioxus::prelude::*;
use futures_util::StreamExt;
use std::rc::Rc;

use protocol::session::{CreateWorkspaceResult, HostFailure, SessionSnapshot, WorkspaceHandle};
use protocol::{Catalog, DocumentKind, EnginePush, MethodChoice, MutateOp, RequestKind};

use crate::brand::SqlBrandsReader;
use crate::bridge;
use crate::code_mock_pane::{CodeMockPane, CodeMockStore, use_code_mocks};
use crate::command_pane::CommandPane;
use crate::console_drawer::ConsoleDrawer;
use crate::controls::{
    Alert, BannerPresence, BannerTone, Button, Choice, IconButton, NoticeEdge, Select, Tier, Variant, skeleton_block,
};
use crate::diagnostics_pane::{LogStore, ResourcesStore, use_diagnostics_listeners};
use crate::dialog::AskDialog;
use crate::dom;
use crate::flow_editor::FlowEditor;
use crate::history_pane::{HistoryFeed, HistoryPane, use_history_listener};
use crate::icons::{self, ICON_SIZE, glyph};
use crate::import_pane::ImportPane;
use crate::layout::{LayoutStore, sidebar_share as sidebar_share_within, use_layout_persistence};
use crate::menu::{ContextMenu, Entry};
use crate::migrate_pane::{MigratePane, MigrationFeed};
use crate::mock_pane::{MockPane, MockStore, use_mock};
use crate::model::destination::{ROOT_DESTINATION_ID, default_destination, group_destinations};
use crate::model::opening::{SKELETON_DELAY_MS, skeleton_widths};
use crate::motion;
use crate::palette::CommandPalette;
use crate::persist::{self, Persistence};
use crate::popover::{Align, Anchor};
use crate::protos_pane::ProtosPane;
use crate::request_editor::{GroupEditor, RequestEditor};
use crate::response_pane::{ResponsePane, ResponseTabMemory};
use crate::runner_pane::RunnerPane;
use crate::search_pane::SearchStore;
use crate::session::{Ask, CreateTarget, Failure, ImportAsk, Overlay, SessionStore};
use crate::settings::SettingsPane;
use crate::shortcuts::{self, Shortcut};
use crate::sidebar::Sidebar;
use crate::style;
use crate::tab_strip::{CloseConfirm, TabStrip};
use crate::variables_pane::VariablesPane;
use crate::workspace::{Status, WorkspaceStore};

/// `Island.tsx`: a pane as a rounded `canvas` card on the frame, re-pointing `--color-panel`.
const ISLAND_SURFACE: &str = "flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden rounded-island border border-island-edge bg-canvas [--color-panel:var(--color-canvas)] [&_:focus-visible]:-outline-offset-2";
const CLASSIC_SURFACE: &str = "flex min-h-0 min-w-0 flex-1 flex-col";
/// Where the window's alerts float: a right-hand corner of the workspace, inside its column so the
/// status bar's console toggle stays reachable. The stack itself lets clicks through; only an alert
/// takes them. `max-w` keeps a gutter either side in a narrow window. `--alert-inset` is a gutter
/// in from the pane's edge: under Islands the column's own island gap is added, so the alert keeps
/// clear of the island's rounded corner and the response's scrollbar.
const ALERT_STACK: &str = "pointer-events-none absolute right-(--alert-inset) z-alert flex w-[22.5rem] max-w-[calc(100%-2*var(--alert-inset))] flex-col gap-2";
const ALERT_INSET_CLASSIC: &str = "[--alert-inset:var(--spacing-gutter)]";
const ALERT_INSET_ISLANDS: &str = "[--alert-inset:calc(var(--spacing-gutter)+var(--spacing-island-gap))]";
/// The default corner: over the end of the response rather than the request line, the tabs or Send.
const ALERT_AT_BOTTOM: &str = "bottom-(--alert-inset)";
/// The corner Settings offers instead hangs a gutter below the editor's header, its top set from
/// [`header_end`], so it never covers the tabs, the environment picker or Send.
const ALERT_AT_TOP: &str = "";
/// The last row of a document's header: a request's bar, a group's section tabs (where Save is).
const ALERT_ANCHOR: &str = "[data-alert-anchor]";
/// The header when no document is open, or an overlay stands in for it.
const TAB_STRIP: &str = "#tab-strip";
/// The chrome that sits on the frame under Islands: its `bg-panel` reads as the frame.
const FRAME_SURFACE: &str = "bg-panel [--color-panel:var(--color-frame)] [--color-hover:var(--color-frame-raised)]";
pub const FIELD: &str = "h-control-lg w-full min-w-0 rounded-sm border border-line-strong bg-control px-2 text-xs text-ink outline-none focus:border-accent";

/// The menu items the page answers, as the shell names them.
const MENU_SETTINGS: &str = "settings";
/// The shell has started the check; the page shows it where the Updates section is.
const MENU_CHECK_FOR_UPDATES: &str = "check-for-updates";
const MENU_CREATE_WORKSPACE: &str = "create-workspace";
const MENU_IMPORT: &str = "import-command";
const MENU_COPY_COMMAND: &str = "copy-command";
const MENU_MIGRATE: &str = "migrate-postman";
/// `CREATE_WORKSPACE_ASK`'s title in `App.tsx`.
const CREATE_WORKSPACE_TITLE: &str = "Create new workspace";
/// Frames to wait for the first row before giving up on timing a catalog's paint.
const PAINT_FRAMES: u32 = 120;

/// `App.tsx`'s split defaults, as shares of the group: the console's height when it opens, the
/// request's share of the exchange, and the floors a drag stops at.
/// The defaults themselves are `layout.rs`'s, which keeps what a drag left.
const CONSOLE_MIN: f64 = 0.12;
const REQUEST_MIN: f64 = 0.20;
const RESPONSE_MIN: f64 = 0.15;
const EDITOR_SKELETON_LINES: usize = 6;
const NO_WORKSPACE_HINT: &str = "Open a workspace with Cmd+Shift+O.";
const NO_REQUESTS_HINT: &str = "Add a collection in the sidebar first.";
const PICK_REQUEST_HINT: &str = "Pick one from the sidebar.";

/// `EnvironmentPicker`'s sentinels: a NUL never appears in an environment's name.
const NO_ENVIRONMENT: &str = "\u{0}none";
const UNCHOSEN_ENVIRONMENT: &str = "\u{0}unchosen";
const CREATE_ENVIRONMENT: &str = "\u{0}create";
const CREATE_PERSONAL_ENVIRONMENT: &str = "\u{0}create-personal";
const PERSONAL_SUFFIX: &str = " · personal";
const CHOOSE_ENVIRONMENT: &str = "Select environment";
const NO_ENVIRONMENTS_YET: &str = "No environments yet";

/// `Handle.tsx`: a hairline inside a pane, or under Islands the gap between two islands.
const HANDLE_PAINT: &str = "relative z-handle shrink-0 bg-line transition-colors duration-(--duration-glyph) ease-out data-[separator=hover]:bg-glyph data-[separator=active]:bg-accent";
const HANDLE_ROW: &str = "h-px cursor-row-resize";
const HANDLE_GUTTER_PAINT: &str = "relative z-handle shrink-0 outline-none after:rounded-full after:transition-colors after:duration-(--duration-glyph) after:ease-out data-[separator=hover]:after:bg-glyph data-[separator=active]:after:bg-accent focus-visible:after:bg-accent";
const HANDLE_GUTTER_ROW: &str =
    "h-island-gap cursor-row-resize after:absolute after:inset-x-0 after:top-1/2 after:h-0.5 after:-translate-y-1/2";
const HANDLE_COLUMN: &str = "w-px cursor-col-resize";
/// `react-resizable-panels`' keyboard step, 5% of the group, and Home/End's "as far as it goes".
const HANDLE_KEY_STEP: f64 = 0.05;
const HANDLE_FAR: f64 = 20.0;
const HANDLE_GUTTER_COLUMN: &str =
    "w-island-gap cursor-col-resize after:absolute after:inset-y-0 after:left-1/2 after:w-0.5 after:-translate-x-1/2";
/// `App.tsx`'s `COMMAND_MIN`: the aside opens on a third of the exchange (`COMMAND_DEFAULT`).
const COMMAND_MIN: f64 = 0.20;
const EXCHANGE_MIN: f64 = 0.30;

/// The appearance preferences and the one way to change them.
#[derive(Clone, Copy)]
pub struct AppearanceStore {
    pub preferences: Signal<Preferences>,
}

impl AppearanceStore {
    /// Apply, tell the shell, persist: `stores/appearance.ts`'s `commit`, in its order. The shell
    /// repaints the window background and writes the file in one call.
    pub fn commit(mut self, next: Preferences) {
        style::apply_preferences(&next);
        self.preferences.set(next.clone());
        spawn(async move {
            if let Err(error) = bridge::save_preferences(&next).await {
                web_sys::console::warn_1(&format!("preferences not saved: {error}").into());
            }
        });
    }

    pub fn islands(&self) -> bool {
        (self.preferences)().window_style == WindowStyle::Islands
    }
}

fn island_class(islands: bool, extra: &str) -> String {
    format!("{} {extra}", if islands { ISLAND_SURFACE } else { CLASSIC_SURFACE })
}

/// A share kept between a floor and what the other side's floor leaves.
pub(crate) fn clamp_share(share: f64, min: f64, other_min: f64) -> f64 {
    share.clamp(min, 1.0 - other_min)
}

#[component]
pub fn App() -> Element {
    let boot = use_hook(bridge::boot);
    let store = use_context_provider(|| {
        // The shell already wrote these before the first frame; writing them again costs one
        // style flush and covers a page served without it.
        style::apply_preferences(&boot.preferences);
        AppearanceStore {
            preferences: Signal::new(boot.preferences.clone()),
        }
    });
    let workspace = use_context_provider(WorkspaceStore::new);
    let session = use_context_provider(SessionStore::new);
    use_context_provider(crate::suggest::SuggestStore::new);
    crate::update::use_updates();
    let search = use_context_provider(SearchStore::new);
    let feed = use_context_provider(|| MigrationFeed(Signal::new(None)));
    let log = use_context_provider(LogStore::new);
    let resources = use_context_provider(ResourcesStore::new);
    use_context_provider(crate::open_file::LineEditor::default);
    use_diagnostics_listeners(log, resources);
    let history = use_context_provider(HistoryFeed::new);
    use_history_listener(history, workspace);
    crate::connections::use_connection_places(workspace, session);
    let mock = use_context_provider(MockStore::new);
    use_mock(mock, workspace, session);
    let mut code_mocks = use_context_provider(CodeMockStore::new);
    use_code_mocks(code_mocks, workspace);
    let mut overlay = session.overlay;
    let layout = use_context_provider(|| LayoutStore::new(&boot.layout));
    use_hook(move || {
        let mut console_open = session.console_open;
        console_open.set(boot.layout.console_open.unwrap_or(false));
    });
    use_layout_persistence(layout, session.console_open);
    crate::agent_window::use_agents(workspace, session, layout);
    crate::session::use_draft_parsing(workspace);
    let mut sidebar_open = layout.sidebar_open;
    let mut sidebar_share = layout.sidebar;
    let slide = use_sidebar_slide(sidebar_open, sidebar_share);
    let sidebar_present = (slide.present)();
    let sidebar_sliding = (slide.sliding)();
    let mut row_width = use_signal(|| 0.0_f64);
    let confirm = use_signal(|| None::<String>);
    let mut console_share = layout.console;
    let mut group_height = use_signal(|| 0.0_f64);

    let mut host_failure = session.host_failure;

    // What the window shows, in the order it was told: the workspace at launch, another one
    // opened later, and the catalogs the engine pushes in between. One queue, so a catalog pushed
    // for the last workspace is never painted over the next one's.
    use_future(move || async move {
        let (sender, mut shown) = futures_channel::mpsc::unbounded::<Shown>();
        let reopening = bridge::reopening().await.unwrap_or_else(|error| {
            web_sys::console::info_1(&format!("no workspace to reopen: {}", error.message).into());
            None
        });
        drop(sender.unbounded_send(Shown::Workspace {
            root: reopening,
            launch: true,
        }));
        let catalogs = sender.clone();
        if let Err(error) = bridge::listen(bridge::CATALOG_EVENT, move |text: String| {
            drop(catalogs.unbounded_send(Shown::Catalog(text)))
        })
        .await
        {
            web_sys::console::info_1(&format!("no catalog pushes: {error}").into());
        }
        let workspaces = sender.clone();
        if let Err(error) = bridge::listen(bridge::WORKSPACE_EVENT, move |root: Option<String>| {
            drop(workspaces.unbounded_send(Shown::Workspace { root, launch: false }))
        })
        .await
        {
            web_sys::console::info_1(&format!("no workspace switches: {error}").into());
        }
        drop(sender);
        let mut held = None;
        while let Some(arrived) = match held.take() {
            Some(held) => Some(held),
            None => shown.next().await,
        } {
            let (next, after) = newest_catalog(arrived, || shown.try_recv().ok());
            held = after;
            match next {
                Shown::Workspace { root, launch } => {
                    host_failure.set(None);
                    if !launch {
                        search.clear();
                    }
                    open_session(workspace, session, root, launch).await;
                }
                Shown::Catalog(text) => {
                    let started = dom::now();
                    match bridge::parse_catalog(&text) {
                        Ok(catalog) => show_catalog(workspace, session, catalog, started, false, None).await,
                        Err(error) => web_sys::console::warn_1(&format!("catalog push unreadable: {error}").into()),
                    }
                }
            }
        }
    });

    use_future(move || async move {
        if let Err(error) = bridge::listen(bridge::HOST_FAILURE_EVENT, move |failure: HostFailure| {
            host_failure.set(Some(failure));
        })
        .await
        {
            web_sys::console::info_1(&format!("no host failures: {error}").into());
        }
    });

    use_future(move || async move {
        let mut progress = feed.0;
        if let Err(error) = bridge::listen(
            bridge::MIGRATE_PROGRESS_EVENT,
            move |next: protocol::MigrationProgress| {
                progress.set(Some(next));
            },
        )
        .await
        {
            web_sys::console::info_1(&format!("no migration progress: {error}").into());
        }
    });

    // The engine's pushes: a run's events as they happen, and its end.
    use_future(move || async move {
        let (sender, mut pushed) = futures_channel::mpsc::unbounded::<EnginePush>();
        if let Err(error) = bridge::listen(bridge::ENGINE_PUSH_EVENT, move |push: EnginePush| {
            drop(sender.unbounded_send(push))
        })
        .await
        {
            web_sys::console::info_1(&format!("no engine pushes: {error}").into());
            return;
        }
        while let Some(push) = pushed.next().await {
            match push {
                EnginePush::MockState { .. } | EnginePush::MockCalls { .. } => mock.receive(push),
                EnginePush::CodeMocks { .. }
                | EnginePush::CodeMockState { .. }
                | EnginePush::CodeMockCalls { .. }
                | EnginePush::CodeMockLogs { .. }
                | EnginePush::CodeMockStateChanged { .. } => code_mocks.receive(push),
                push => session.receive(workspace, push),
            }
        }
    });

    use_future(move || async move {
        shortcuts::listen(move |shortcut| {
            match shortcut {
                Shortcut::Palette => {
                    let mut palette = session.palette;
                    palette.set(true);
                }
                Shortcut::Search => {
                    sidebar_open.set(true);
                    search.go_to();
                }
                Shortcut::Filter => {
                    sidebar_open.set(true);
                    search.dismiss();
                    // The box may only mount this frame (sidebar shut, or search showing), and
                    // it takes the count it mounts with as already answered.
                    spawn(async move {
                        dom::next_frame_within().await;
                        let mut focus = workspace.filter_focus;
                        focus += 1;
                    });
                }
                Shortcut::Sidebar => sidebar_open.toggle(),
                Shortcut::Settings => overlay.set(Some(Overlay::Settings)),
                Shortcut::History => overlay.set(Some(Overlay::History { focus: None })),
                // An open code mock saves its script; its overlay covers the tabs.
                Shortcut::Save if matches!(*overlay.peek(), Some(Overlay::CodeMock { .. })) => {
                    code_mocks.save_requests += 1;
                }
                Shortcut::Save => save_active(workspace, session),
                Shortcut::Send => send_active(workspace, session),
                Shortcut::NextTab(step) => {
                    let next = workspace.tabs.peek().neighbour(step).map(|tab| tab.node_id.clone());
                    if let Some(next) = next {
                        let mut tabs = workspace.tabs;
                        tabs.write().activate(&next);
                    }
                }
            }
        })
        .await;
    });

    use_future(move || async move {
        let (sender, mut picks) = futures_channel::mpsc::unbounded::<String>();
        if let Err(error) = bridge::on_menu(move |id| drop(sender.unbounded_send(id))).await {
            web_sys::console::info_1(&format!("no shell menu: {error}").into());
            return;
        }
        while let Some(id) = picks.next().await {
            match id.as_str() {
                MENU_SETTINGS => overlay.set(Some(Overlay::Settings)),
                MENU_CHECK_FOR_UPDATES => {
                    let mut on_updates = session.settings_on_updates;
                    on_updates.set(true);
                    overlay.set(Some(Overlay::Settings));
                }
                MENU_CREATE_WORKSPACE => ask_create_workspace(session),
                "new-request" => ask_create_request(workspace, session),
                "close-tab" | "force-close-tab" => {
                    let active = workspace.tabs.peek().active.clone();
                    if let Some(active) = active {
                        if id == "force-close-tab" {
                            workspace.close(&active);
                        } else {
                            crate::tab_strip::close_or_ask(workspace, confirm, &active);
                        }
                    }
                }
                MENU_IMPORT if workspace.root.peek().is_some() => {
                    let mut import = session.import;
                    import.set(Some(ImportAsk { parent_id: None }));
                }
                MENU_MIGRATE => {
                    let mut migrate = session.migrate;
                    migrate.set(true);
                }
                MENU_COPY_COMMAND => {
                    let mut command_open = session.command_open;
                    command_open.toggle();
                }
                _ => {}
            }
        }
    });

    use_effect(|| {
        spawn(async {
            // Outside the shell there is no window to show.
            let _ = bridge::page_ready().await;
        });
    });

    let mut open_flows = use_signal(std::collections::HashSet::<String>::new);
    use_effect(move || {
        let now = crate::flow_editor::cancel_closed(session, &open_flows.peek(), &workspace.tabs.read());
        open_flows.set(now);
    });

    // The top corner hangs from the editor's header, measured whenever an alert is up and the
    // layout under it may have moved: the window, the tabs, an overlay.
    let mut column = use_signal(|| None::<web_sys::Element>);
    let mut alert_top = use_signal(|| 0.0_f64);
    use_effect(move || {
        let hanging = (store.preferences)().alert_position == AlertPosition::TopRight;
        let shown = host_failure.read().is_some()
            || session.degraded.read().is_some()
            || floating(session, workspace).is_some();
        let _ = (group_height(), row_width());
        let _ = workspace.tabs.read();
        if !(hanging && shown) {
            return;
        }
        if let Some(column) = column.peek().as_ref() {
            alert_top.set(header_end(column));
        }
    });

    let islands = store.islands();
    let alert_position = (store.preferences)().alert_position;
    let (alert_edge, alert_corner) = match alert_position {
        AlertPosition::BottomRight => (NoticeEdge::Bottom, ALERT_AT_BOTTOM),
        AlertPosition::TopRight => (NoticeEdge::Top, ALERT_AT_TOP),
    };
    let alert_inset = if islands {
        ALERT_INSET_ISLANDS
    } else {
        ALERT_INSET_CLASSIC
    };
    let console_open = (session.console_open)();
    let mut failure = session.failure;
    let mut degraded = session.degraded;
    let workspace_style = if console_open {
        format!("flex: {} 1 0%", 1.0 - console_share())
    } else {
        "flex: 1 1 0%".to_owned()
    };
    rsx! {
        div { class: if islands { "flex h-full flex-col bg-frame" } else { "flex h-full flex-col" },
            TitleBar { gutter: boot.title_bar_gutter, on_settings: move |_| overlay.set(Some(Overlay::Settings)) }
            SqlBrandsReader {}
            div {
                class: if islands { "relative flex min-h-0 flex-1 flex-col pt-island-gap pr-island-gap" } else { "relative flex min-h-0 flex-1 flex-col" },
                onmounted: move |event| column.set(dom::element_of(&event.data())),
                onresize: move |event| {
                    if let Ok(size) = event.data().get_content_box_size() {
                        group_height.set(size.height);
                    }
                },
                // Keyed by the corner, so a move remounts the presences with the new corner's travel:
                // a presence keeps the motion it was mounted with.
                for position in std::iter::once(alert_position) {
                div {
                    key: "{position.as_str()}",
                    id: "alerts",
                    class: "{ALERT_STACK} {alert_corner} {alert_inset}",
                    style: (alert_position == AlertPosition::TopRight).then(|| format!("top: calc({}px + var(--spacing-gutter))", alert_top())),
                    "data-position": position.as_str(),
                    // The engine's own state has no pane of its own either: it floats first, and
                    // stays until the workspace is reopened (record 097).
                    BannerPresence {
                        edge: alert_edge,
                        shown: host_failure(),
                        render: move |current: HostFailure| rsx! {
                            div { id: "host-failure-alert", class: "contents",
                                Alert { tone: BannerTone::Danger, message: current.message.clone(), details: current.details.clone(),
                                    Button {
                                        variant: Variant::Neutral,
                                        onclick: move |_| {
                                            let root = current.root.clone();
                                            spawn(async move {
                                                if let Err(error) = bridge::open_workspace(&root).await {
                                                    web_sys::console::warn_1(&format!("workspace not reopened: {}", error.message).into());
                                                }
                                            });
                                        },
                                        "Reopen"
                                    }
                                }
                            }
                        },
                    }
                    BannerPresence {
                        edge: alert_edge,
                        shown: degraded(),
                        render: move |message: String| rsx! {
                            div { id: "degraded-alert", class: "contents",
                                Alert { tone: BannerTone::Warn, message, on_dismiss: move |()| degraded.set(None) }
                            }
                        },
                    }
                    BannerPresence {
                        edge: alert_edge,
                        shown: floating(session, workspace),
                        render: move |current: Failure| rsx! {
                            div { id: "failure-alert", class: "contents",
                                Alert { tone: BannerTone::Danger, message: current.message, details: current.details,
                                    on_dismiss: move |()| failure.set(None),
                                }
                            }
                        },
                    }
                }
                }
                div { class: "flex min-h-0 flex-col", style: workspace_style,
                    div {
                        class: "flex min-h-0 flex-1",
                        onresize: move |event| {
                            if let Ok(size) = event.data().get_content_box_size() {
                                row_width.set(size.width);
                            }
                        },
                        if sidebar_present {
                            aside {
                                id: "sidebar",
                                class: format!(
                                    "flex min-w-0 flex-col{}{}",
                                    if islands { "" } else { " bg-panel" },
                                    if sidebar_sliding { " overflow-hidden" } else { "" },
                                ),
                                style: "flex: {sidebar_share()} 1 0%",
                                "data-share": "{sidebar_share()}",
                                "data-sliding": sidebar_sliding.then_some(""),
                                onmounted: move |event| slide.arrive(dom::element_of(&event.data())),
                                div { class: island_class(islands, if islands { "ml-island-gap" } else { "" }), Sidebar {} }
                            }
                        }
                        if sidebar_present || islands {
                            Handle {
                                gutter: true,
                                column: true,
                                label: "Resize the sidebar",
                                on_drag: move |delta: f64| {
                                    let width = *row_width.peek();
                                    if width > 0.0 && *sidebar_open.peek() {
                                        let next = sidebar_share_within(*sidebar_share.peek() + delta / width);
                                        sidebar_share.set(next);
                                    }
                                },
                            }
                        }
                        main {
                            class: "flex min-w-0 flex-col",
                            style: if sidebar_present { format!("flex: {} 1 0%", 1.0 - sidebar_share()) } else { "flex: 1 1 0%".to_owned() },
                            "data-sliding": sidebar_sliding.then_some(""),
                            onmounted: move |event| {
                                let mut main = slide.main;
                                main.set(dom::element_of(&event.data()));
                            },
                            div { class: island_class(islands, ""),
                                EditorPane { confirm }
                            }
                        }
                    }
                }
                if console_open || islands {
                    Handle {
                        gutter: true,
                        label: "Resize the console",
                        on_drag: move |delta: f64| {
                            let height = *group_height.peek();
                            if height > 0.0 && *session.console_open.peek() {
                                let next = clamp_share(*console_share.peek() - delta / height, CONSOLE_MIN, REQUEST_MIN);
                                console_share.set(next);
                            }
                        },
                    }
                }
                if console_open {
                    div { class: "flex min-h-0 flex-col overflow-hidden", style: "flex: {console_share()} 1 0%",
                        div { class: island_class(islands, if islands { "mb-island-gap ml-island-gap" } else { "" }),
                            ConsoleDrawer {}
                        }
                    }
                }
            }
            StatusBar { sidebar_open }
            CloseConfirm { confirm }
            AskDialog {}
            ImportPane {}
            MigratePane {}
            CommandPalette { sidebar_open }
            Persistence {}
        }
    }
}

/// The failure that floats: one with no request, or one whose request's editor is off screen
/// (another tab, or a pane over the editor). On screen, the editor shows it as its own banner.
fn floating(session: SessionStore, workspace: WorkspaceStore) -> Option<Failure> {
    let failure = (session.failure)()?;
    let Some(request) = failure.request.as_deref() else {
        return Some(failure);
    };
    let on_screen = (session.overlay)().is_none() && workspace.tabs.read().active.as_deref() == Some(request);
    (!on_screen).then_some(failure)
}

/// How far below the top of the workspace `column` the editor's header ends, in pixels: the
/// request bar or a group's section tabs, else the tab strip, else nothing.
fn header_end(column: &web_sys::Element) -> f64 {
    let top = column.get_bounding_client_rect().top();
    dom::bottom_of(ALERT_ANCHOR)
        .or_else(|| dom::bottom_of(TAB_STRIP))
        .map_or(0.0, |bottom| (bottom - top).max(0.0))
}

/// `App.tsx`'s sidebar slide: the sidebar and the editor beside it trade `flex-grow` over
/// `SIDEBAR_SLIDE_MS` on `--ease-drawer` whenever the sidebar opens or shuts, however that was
/// asked for. Both panes move on one curve, so their shares still sum to one and the editor fills
/// every frame. The sidebar stays mounted until it has slid shut; Electron keeps it mounted at
/// size zero, which here would leave its tree rendering behind nothing.
#[derive(Clone, Copy)]
struct SidebarSlide {
    present: Signal<bool>,
    sliding: Signal<bool>,
    aside: Signal<Option<web_sys::Element>>,
    main: Signal<Option<web_sys::Element>>,
    running: Signal<Vec<motion::Running>>,
    arriving: Signal<bool>,
    share: Signal<f64>,
}

impl SidebarSlide {
    /// The sidebar just mounted: slide it open from nothing, unless it mounted with the window.
    fn arrive(mut self, element: Option<web_sys::Element>) {
        if std::mem::take(&mut *self.arriving.write())
            && let (Some(aside), Some(main)) = (element.as_ref(), self.main.peek().as_ref())
        {
            let share = *self.share.peek();
            let started = [
                motion::slide_grow(aside, 0.0, share, false),
                motion::slide_grow(main, 1.0, 1.0 - share, false),
            ];
            self.running.write().extend(started.into_iter().flatten());
        }
        self.aside.set(element);
    }
}

fn use_sidebar_slide(open: Signal<bool>, share: Signal<f64>) -> SidebarSlide {
    let mut present = use_signal(|| *open.peek());
    let mut sliding = use_signal(|| false);
    let mut aside = use_signal(|| None::<web_sys::Element>);
    let main = use_signal(|| None::<web_sys::Element>);
    let mut running = use_signal(Vec::<motion::Running>::new);
    let mut arriving = use_signal(|| false);
    let mut closing = use_signal(|| false);
    let mut turn = use_signal(|| 0_u32);
    use_effect(move || {
        let open = open();
        let shutting = *closing.peek();
        if open == *present.peek() && !shutting {
            return;
        }
        let this_turn = *turn.peek() + 1;
        turn.set(this_turn);
        let reduced = motion::reduced_motion();
        let target = *share.peek();
        let panes = aside.peek().clone().zip(main.peek().clone());
        // Where the row is now, read before the slide that put it there stops.
        let at = panes
            .as_ref()
            .and_then(|(aside, main)| motion::grow_of(aside).zip(motion::grow_of(main)));
        for slide in running.write().drain(..) {
            slide.cancel();
        }
        let settle = move |shut: bool| {
            spawn(async move {
                dom::sleep(motion::SIDEBAR_SLIDE_MS).await;
                if *turn.peek() != this_turn {
                    return;
                }
                sliding.set(false);
                if shut {
                    closing.set(false);
                    aside.set(None);
                    present.set(false);
                    // The editor holds its last frame until the style it slid to is its own.
                    dom::next_frame_within().await;
                    if *turn.peek() != this_turn {
                        return;
                    }
                }
                for slide in running.write().drain(..) {
                    slide.cancel();
                }
            });
        };
        if open {
            closing.set(false);
            if shutting {
                // Opened again mid-shut: back from where the shut got to.
                if let (false, Some((aside, main)), Some((aside_at, main_at))) = (reduced, panes.as_ref(), at) {
                    let started = [
                        motion::slide_grow(aside, aside_at, target, false),
                        motion::slide_grow(main, main_at, 1.0 - target, false),
                    ];
                    running.set(started.into_iter().flatten().collect());
                    sliding.set(true);
                    settle(false);
                } else {
                    sliding.set(false);
                }
            } else {
                arriving.set(!reduced);
                sliding.set(!reduced);
                present.set(true);
                if !reduced {
                    settle(false);
                }
            }
        } else {
            arriving.set(false);
            match (reduced, panes.as_ref()) {
                (false, Some((aside, main))) => {
                    let (aside_at, main_at) = at.unwrap_or((target, 1.0 - target));
                    let started = [
                        motion::slide_grow(aside, aside_at, 0.0, true),
                        motion::slide_grow(main, main_at, 1.0, true),
                    ];
                    running.set(started.into_iter().flatten().collect());
                    closing.set(true);
                    sliding.set(true);
                    settle(true);
                }
                _ => {
                    closing.set(false);
                    sliding.set(false);
                    aside.set(None);
                    present.set(false);
                }
            }
        }
    });
    SidebarSlide {
        present,
        sliding,
        aside,
        main,
        running,
        arriving,
        share,
    }
}

/// What the window is told to show next.
#[derive(Debug, PartialEq)]
enum Shown {
    /// A workspace to open, or `None` for none; `launch` for the one the window opened with.
    Workspace { root: Option<String>, launch: bool },
    /// A catalog the engine pushed, as JSON text.
    Catalog(String),
}

/// The newest of the catalogs already queued behind `arrived`, and what ended the run of them.
/// Each catalog is a whole tree, so one with a newer behind it would only be painted over, and
/// each paint waits on frames a hidden window runs four times a second: a burst of writes (a
/// proto applied, a request rewritten) left the tree seconds behind the disk. A workspace stops
/// the run and is handed back, so nothing is shown out of the order it was told.
fn newest_catalog(arrived: Shown, mut ready: impl FnMut() -> Option<Shown>) -> (Shown, Option<Shown>) {
    if !matches!(arrived, Shown::Catalog(_)) {
        return (arrived, None);
    }
    let mut newest = arrived;
    while let Some(next) = ready() {
        match next {
            Shown::Catalog(_) => newest = next,
            other => return (newest, Some(other)),
        }
    }
    (newest, None)
}

/// `resume` and `setClient` in `stores/session.ts`: a workspace other than the one on screen
/// clears everything the last one left, then its catalog and its saved session come back
/// together, and from then on its session is persisted.
async fn open_session(workspace: WorkspaceStore, session: SessionStore, root: Option<String>, launch: bool) {
    let started = dom::now();
    if !launch {
        persist::stop(workspace, session).await;
        session.reset();
        workspace.replace(None);
        workspace.apply_git(None);
        let mut status = workspace.status;
        status.set(Status::Opening);
    }
    let resume = match &root {
        Some(root) => bridge::read_session(root).await.ok(),
        None => None,
    };
    let catalog = bridge::catalog().await.unwrap_or_else(|error| {
        web_sys::console::warn_1(&format!("no catalog: {error}").into());
        None
    });
    show_catalog(workspace, session, catalog, started, launch, resume.as_ref()).await;
    // Electron does not wait for git either: the session is kept from the moment it is restored.
    if let Some(root) = root {
        persist::start(root, resume, workspace, session);
    }
    match bridge::git_status().await {
        Ok(status) => workspace.apply_git(status),
        Err(error) => web_sys::console::info_1(&format!("no git status: {error}").into()),
    }
}

/// The one naming dialog a workspace is created from: the File menu and the title bar's picker.
pub(crate) fn ask_create_workspace(session: SessionStore) {
    session.ask_checked_name(
        CREATE_WORKSPACE_TITLE.to_owned(),
        "Create",
        String::new(),
        Rc::new(|name: String| {
            Box::pin(async move {
                match bridge::create_workspace(&name).await {
                    Ok(CreateWorkspaceResult::Created { root, .. }) => {
                        if let Err(error) = bridge::open_workspace(&root).await {
                            return Some(error.message);
                        }
                        None
                    }
                    Ok(CreateWorkspaceResult::Refused { message, .. }) => Some(message),
                    Err(error) => Some(error.message),
                }
            })
        }),
    );
}

/// `CREATE_ENVIRONMENT_ASK` and its personal twin: the picker's last two entries and the
/// palette's two commands. A refused name keeps the dialog open; a created one is selected.
pub(crate) fn ask_create_environment(workspace: WorkspaceStore, session: SessionStore, personal: bool) {
    let title = if personal {
        "New personal environment"
    } else {
        "New environment"
    };
    session.ask_checked_name(
        title.to_owned(),
        "Create",
        String::new(),
        Rc::new(move |name: String| {
            let op = MutateOp::CreateEnvironment {
                name,
                personal: personal.then_some(true),
            };
            Box::pin(session.make_environment(workspace, op))
        }),
    );
}

/// `saveActiveTab`: Cmd+S and the palette's Save.
pub(crate) fn save_active(workspace: WorkspaceStore, session: SessionStore) {
    let active = workspace.tabs.peek().active.clone();
    if let Some(node_id) = active {
        session.save(workspace, &node_id);
    }
}

/// `sendActiveTab`: Cmd+Enter and the palette's Send, on a request tab; on a flow tab it runs the
/// flow.
pub(crate) fn send_active(workspace: WorkspaceStore, session: SessionStore) {
    let active = workspace.tabs.peek().active.clone();
    let flow = active.clone().filter(|id| {
        workspace
            .tabs
            .peek()
            .get(id)
            .is_some_and(|tab| tab.kind == DocumentKind::Flow)
    });
    if let Some(node_id) = flow {
        let mut asked = session.flow_run_asked;
        asked.set(Some(node_id));
        return;
    }
    let request = active.filter(|id| {
        workspace
            .tabs
            .peek()
            .get(id)
            .is_some_and(|tab| tab.kind == DocumentKind::Request)
    });
    if let Some(node_id) = request {
        session.send_from_editor(workspace, &node_id);
    }
}

/// Hands a catalog to the store and, once its first row is on screen, writes how long that took
/// where the end-to-end specs read it: `data-catalog-ms` from asking (or from a push arriving) to
/// the painted row, and on the launch's own catalog `data-first-row-ms`, the page clock at that
/// moment.
async fn show_catalog(
    workspace: WorkspaceStore,
    session: SessionStore,
    catalog: Option<Catalog>,
    started: f64,
    launch: bool,
    resume: Option<&SessionSnapshot>,
) {
    let nodes = catalog.as_ref().map_or(0, |catalog| catalog.nodes.len());
    let received = dom::now();
    if let Some(catalog) = &catalog {
        session.adopt_sole_environment(&catalog.environments);
    }
    workspace.replace(catalog);
    if let Some(resume) = resume {
        // In the same turn as the catalog, so the first paint already has the folds and tabs.
        persist::restore_collapse(workspace, resume);
        for node_id in persist::restore_open_state(workspace, session, resume) {
            crate::session::load(workspace, node_id);
        }
    }
    if nodes == 0 {
        return;
    }
    for _ in 0..PAINT_FRAMES {
        dom::next_frame_within().await;
        if dom::exists("[role=treeitem]") {
            // The frame that mounted the row has run; the next one has painted it.
            dom::next_frame_within().await;
            let painted = dom::now();
            dom::record("catalogReceivedMs", received - started);
            dom::record("catalogMs", painted - started);
            dom::record("catalogNodes", nodes as f64);
            if launch {
                dom::record("firstRowMs", painted);
            }
            return;
        }
    }
}

/// A boundary you drag up and down, or with `column` left and right. `react-resizable-panels`
/// sets `data-separator`; here the pointer handlers do, and report each move's distance for the
/// owner to turn into a share. The library's keys too: an arrow along the axis moves it by a
/// twentieth of the group, Home and End as far as it goes.
#[component]
pub(crate) fn Handle(
    #[props(default)] gutter: bool,
    #[props(default)] column: bool,
    label: &'static str,
    on_drag: EventHandler<f64>,
) -> Element {
    let islands = use_context::<AppearanceStore>().islands();
    let mut state = use_signal(|| "inactive");
    let mut last = use_signal(|| None::<f64>);
    let class = match (gutter && islands, column) {
        (true, false) => format!("{HANDLE_GUTTER_PAINT} {HANDLE_GUTTER_ROW}"),
        (true, true) => format!("{HANDLE_GUTTER_PAINT} {HANDLE_GUTTER_COLUMN}"),
        (false, false) => format!("{HANDLE_PAINT} {HANDLE_ROW}"),
        (false, true) => format!("{HANDLE_PAINT} {HANDLE_COLUMN}"),
    };
    let along = move |event: &PointerEvent| {
        let point = event.client_coordinates();
        if column { point.x } else { point.y }
    };
    rsx! {
        div {
            role: "separator",
            aria_orientation: if column { "vertical" } else { "horizontal" },
            aria_label: label,
            tabindex: "0",
            class,
            "data-separator": state(),
            onkeydown: move |event: KeyboardEvent| {
                let sign = match (event.key(), column) {
                    (Key::ArrowRight, true) | (Key::ArrowDown, false) => 1.0,
                    (Key::ArrowLeft, true) | (Key::ArrowUp, false) => -1.0,
                    (Key::End, _) => HANDLE_FAR,
                    (Key::Home, _) => -HANDLE_FAR,
                    _ => return,
                };
                event.prevent_default();
                if let Some(extent) = dom::focused_parent_extent(column) {
                    on_drag.call(sign * extent * HANDLE_KEY_STEP);
                }
            },
            onpointerenter: move |_| {
                if last.peek().is_none() {
                    state.set("hover");
                }
            },
            onpointerleave: move |_| {
                if last.peek().is_none() {
                    state.set("inactive");
                }
            },
            onpointerdown: move |event| {
                event.prevent_default();
                dom::capture_pointer(&event);
                last.set(Some(along(&event)));
                state.set("active");
            },
            onpointermove: move |event| {
                let Some(previous) = *last.peek() else {
                    return;
                };
                let at = along(&event);
                last.set(Some(at));
                on_drag.call(at - previous);
            },
            onpointerup: move |_| {
                last.set(None);
                state.set("hover");
            },
            onpointercancel: move |_| {
                last.set(None);
                state.set("inactive");
            },
        }
    }
}

const RECENT_LABEL: &str = "Recent";

/// What the workspace picker offers.
#[derive(Clone, PartialEq)]
enum Pick {
    Switch(String),
    Open,
    Create,
}

/// `WorkspacePicker`: the workspaces opened before, newest first, then the two ways to another.
fn picker_entries(workspaces: &[WorkspaceHandle]) -> Vec<Entry<Pick>> {
    let mut entries: Vec<Entry<Pick>> = workspaces
        .iter()
        .map(|workspace| Entry::item(workspace.name.clone(), rsx! {}, Pick::Switch(workspace.root.clone())))
        .collect();
    if !entries.is_empty() {
        entries.insert(0, Entry::label(RECENT_LABEL));
        entries.push(Entry::Separator);
    }
    entries.push(Entry::item("Open workspace…", rsx! {}, Pick::Open).shortcut("⌘⇧O"));
    entries.push(Entry::item("Create new workspace…", rsx! {}, Pick::Create));
    entries
}

fn open_root(root: String) {
    spawn(async move {
        if let Err(error) = bridge::open_workspace(&root).await {
            web_sys::console::warn_1(&format!("workspace not opened: {}", error.message).into());
        }
    });
}

#[component]
fn TitleBar(gutter: f64, on_settings: EventHandler<()>) -> Element {
    let store = use_context::<AppearanceStore>();
    let workspace = use_context::<WorkspaceStore>();
    let surface = if store.islands() {
        FRAME_SURFACE
    } else {
        "border-b border-line bg-canvas"
    };
    let padding = if gutter > 0.0 {
        format!("padding-left: {gutter}px")
    } else {
        String::new()
    };
    let session = use_context::<SessionStore>();
    let mut picking = use_signal(|| None::<(Vec<WorkspaceHandle>, Anchor)>);
    // Where the second press of a double click landed: the zoom waits for its release there, as
    // AppKit's title bar does, so a double click that turns into a drag is still a drag.
    let mut second_press = use_signal(|| None::<(f64, f64)>);
    let name = workspace.root.read().as_deref().map(|root| {
        root.rsplit('/')
            .find(|part| !part.is_empty())
            .unwrap_or(root)
            .to_owned()
    });
    rsx! {
        header {
            id: "title-bar",
            class: "flex h-bar shrink-0 items-center gap-2 px-2 drag-region {surface}",
            style: padding,
            onmousedown: move |event| {
                let Some(press) = drag_press(&event) else {
                    return;
                };
                if press.detail == 1 {
                    bridge::control_window(DRAG_WINDOW);
                } else if press.detail == 2 {
                    second_press.set(Some((press.x, press.y)));
                }
            },
            onmouseup: move |event| {
                let Some(pressed) = second_press.take() else {
                    return;
                };
                if drag_press(&event).is_some_and(|release| release.detail == 2 && (release.x, release.y) == pressed) {
                    bridge::control_window(DOUBLE_CLICK_TITLE_BAR);
                }
            },
            div { class: "flex items-center no-drag",
                button {
                    id: "workspace-picker",
                    class: "flex h-control items-center gap-1.5 rounded-sm px-1.5 text-xs text-ink hover:bg-hover",
                    r#type: "button",
                    aria_haspopup: "menu",
                    "aria-expanded": "{picking.read().is_some()}",
                    "data-state": if picking.read().is_some() { "open" } else { "closed" },
                    onclick: move |_| async move {
                        let Some(anchor) = Anchor::below_element("#workspace-picker", Align::Start) else {
                            return;
                        };
                        let workspaces = bridge::list_workspaces().await.unwrap_or_default();
                        picking.set(Some((workspaces, anchor)));
                    },
                    {glyph(icons::COLLECTION, ICON_SIZE, "")}
                    span { class: "max-w-48 truncate font-medium", {name.unwrap_or_else(|| "No workspace".to_owned())} }
                    {glyph(icons::PICKER, icons::CARET_SIZE, "text-glyph")}
                }
            }
            div { class: "h-full flex-1" }
            div { class: "flex items-center gap-1 no-drag",
                crate::update::UpdateChip {}
                IconButton {
                    id: "open-settings",
                    label: "Settings",
                    onclick: move |_| on_settings.call(()),
                    {glyph(icons::SETTINGS, ICON_SIZE, "")}
                }
            }
        }
        // A list, so each opening mounts afresh and takes focus.
        for (workspaces, anchor) in picking() {
            ContextMenu {
                key: "{anchor.rect.left}-{anchor.rect.top}",
                anchor,
                entries: picker_entries(&workspaces),
                on_pick: move |pick: Pick| match pick {
                    Pick::Switch(root) => open_root(root),
                    Pick::Open => {
                        spawn(async move {
                            match bridge::pick_workspace().await {
                                Ok(Some(root)) => open_root(root),
                                Ok(None) => {}
                                Err(error) => web_sys::console::warn_1(&format!("no workspace picked: {}", error.message).into()),
                            }
                        });
                    }
                    Pick::Create => ask_create_workspace(session),
                },
                on_dismiss: move |()| {
                    picking.set(None);
                    dom::focus("#workspace-picker");
                },
            }
        }
    }
}

const DRAG_WINDOW: &str = "drag";
const DOUBLE_CLICK_TITLE_BAR: &str = "title-bar-double-click";

/// A primary press on the title bar itself: where `-webkit-app-region: drag` reaches in Electron,
/// which is everything in the header but what sits inside a `no-drag` group.
struct DragPress {
    detail: i32,
    x: f64,
    y: f64,
}

fn drag_press(event: &MouseEvent) -> Option<DragPress> {
    use wasm_bindgen::JsCast;
    let native = event.data().downcast::<web_sys::MouseEvent>()?.clone();
    if native.button() != 0 {
        return None;
    }
    let target = native.target()?.dyn_into::<web_sys::Element>().ok()?;
    if target.closest(".no-drag").ok().flatten().is_some() {
        return None;
    }
    Some(DragPress {
        detail: native.detail(),
        x: f64::from(native.client_x()),
        y: f64::from(native.client_y()),
    })
}

/// Which overlay is up, as `AnimatePresence` keys it: the runner of another node is the same pane.
fn overlay_kind(overlay: &Overlay) -> &'static str {
    match overlay {
        Overlay::Variables { .. } => "variables",
        Overlay::Protos { .. } => "protos",
        Overlay::Runner { .. } => "runner",
        Overlay::Settings => "settings",
        Overlay::History { .. } => "history",
        Overlay::Mock { .. } => "mock",
        Overlay::CodeMock { .. } => "code-mock",
    }
}

/// `AnimatePresence mode="wait" initial={false}` around the overlays: one overlay swapped for
/// another fades out, then the next fades in, so two panes (and two editors) never overlap. The
/// first overlay appears, and the last goes, with no fade: this stage mounts and unmounts with
/// them, and only a swap within it moves.
#[component]
fn OverlayStage(wanted: Overlay) -> Element {
    let session = use_context::<SessionStore>();
    let mut overlay = session.overlay;
    let mut staged = use_signal(|| wanted.clone());
    // The overlay the running fade-out gives way to; the newest wins, as `mode="wait"` keeps it.
    let mut pending = use_signal(|| None::<Overlay>);
    let mut stage = use_signal(|| None::<web_sys::Element>);
    let mut fade_in = use_signal(|| false);
    use_effect(use_reactive!(|wanted| {
        if pending.peek().is_some() {
            pending.set(Some(wanted));
            return;
        }
        if overlay_kind(&staged.peek()) == overlay_kind(&wanted) {
            if *staged.peek() != wanted {
                staged.set(wanted);
            }
            return;
        }
        pending.set(Some(wanted));
        if let Some(element) = stage.peek().as_ref() {
            motion::fade(element, 1.0, 0.0, motion::OVERLAY_FADE_MS, true);
        }
        spawn(async move {
            dom::sleep(motion::OVERLAY_FADE_MS).await;
            if let Some(next) = pending.write().take() {
                fade_in.set(true);
                staged.set(next);
            }
        });
    }));
    let shown = staged();
    let kind = overlay_kind(&shown);
    rsx! {
        // One item, keyed on the kind: a swap mounts a new pane, and only a swap.
        for kind in std::iter::once(kind) {
            div {
                key: "{kind}",
                class: "flex min-h-0 flex-1 flex-col",
                onmounted: move |event| {
                    let element = dom::element_of(&event.data());
                    if *fade_in.peek() && let Some(element) = element.as_ref() {
                        motion::fade(element, 0.0, 1.0, motion::OVERLAY_FADE_MS, false);
                    }
                    fade_in.set(false);
                    stage.set(element);
                },
                match shown.clone() {
                    Overlay::Settings => rsx! {
                        SettingsPane { on_dismiss: move |_| overlay.set(None) }
                    },
                    Overlay::Variables { environment } => rsx! {
                        VariablesPane { environment, on_dismiss: move |_| overlay.set(None) }
                    },
                    Overlay::History { focus } => rsx! {
                        HistoryPane { focus, on_dismiss: move |_| overlay.set(None) }
                    },
                    Overlay::Mock { focus } => rsx! {
                        MockPane { focus, on_dismiss: move |_| overlay.set(None) }
                    },
                    Overlay::CodeMock { key } => rsx! {
                        // Keyed: another mock's pane reads its own script, calls and state.
                        for key in std::iter::once(key) {
                            CodeMockPane { key: "{key}", mock: key.clone(), on_dismiss: move |_| overlay.set(None) }
                        }
                    },
                    Overlay::Protos { declare, focus } => rsx! {
                        ProtosPane { declare, focus, on_dismiss: move |_| overlay.set(None) }
                    },
                    Overlay::Runner { node_id } => rsx! {
                        // Keyed: another node's runner starts from its own options and no run.
                        for node_id in std::iter::once(node_id) {
                            RunnerPane { key: "{node_id}", node_id: node_id.clone(), on_dismiss: move |_| overlay.set(None) }
                        }
                    },
                }
            }
        }
    }
}

#[component]
fn EditorPane(confirm: Signal<Option<String>>) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let mut overlay = session.overlay;
    let tabs = workspace.tabs.read();
    let activations = tabs.activations;
    let active = tabs
        .active
        .as_deref()
        .and_then(|id| tabs.get(id))
        .map(|tab| (tab.node_id.clone(), tab.kind));
    drop(tabs);
    // Looking at a tab is a request to see the editor: whatever covers it stops (`revealEditor`).
    let mut seen = use_signal(|| activations);
    use_effect(use_reactive!(|activations| {
        if activations != *seen.peek() {
            seen.set(activations);
            overlay.set(None);
        }
    }));
    // The overlays replace the editor and keep the strip above them, so going back to what you
    // were editing is one click.
    let shown = overlay();
    rsx! {
        TabBar { confirm }
        match (shown, active) {
            (Some(wanted), _) => rsx! {
                OverlayStage { wanted }
            },
            (None, active) => match active {
            None => rsx! { VacantEditor {} },
            Some((node_id, DocumentKind::Flow)) => rsx! {
                for node_id in std::iter::once(node_id) {
                    FlowEditor { key: "{node_id}", node_id: node_id.clone() }
                }
            },
            Some((node_id, DocumentKind::Connection)) => rsx! {
                for node_id in std::iter::once(node_id) {
                    crate::connection_editor::ConnectionEditor { key: "{node_id}", node_id: node_id.clone() }
                }
            },
            Some((node_id, kind)) if kind != DocumentKind::Request => rsx! {
                for node_id in std::iter::once(node_id) {
                    GroupEditor { key: "{node_id}", node_id: node_id.clone(), collection: kind == DocumentKind::Collection }
                }
            },
            Some((node_id, _)) => rsx! {
                ExchangeStage { node_id }
            },
            },
        }
    }
}

/// What outlives one request's exchange while request tabs are switched, as Electron's editor
/// pane does: the response section picked. A group document or an overlay unmounts it, as it
/// unmounts Electron's `ResponsePane`.
#[component]
fn ExchangeStage(node_id: String) -> Element {
    use_context_provider(ResponseTabMemory::new);
    rsx! {
        // One item, keyed: another request mounts its own exchange, as `key` does there.
        for node_id in std::iter::once(node_id) {
            Exchange { key: "{node_id}", node_id: node_id.clone() }
        }
    }
}

/// The request above, what came back below, and the command beside both when it is open.
#[component]
fn Exchange(node_id: String) -> Element {
    let session = use_context::<SessionStore>();
    let mut command_open = session.command_open;
    let mut aside = use_context::<LayoutStore>().command;
    let mut width = use_signal(|| 0.0_f64);
    let open = command_open();
    // The exchange is the same element either way, so opening the aside keeps the editor's state.
    let share = if open { 1.0 - aside() } else { 1.0 };
    rsx! {
        div {
            class: "flex min-h-0 flex-1",
            onresize: move |event| {
                if let Ok(size) = event.data().get_content_box_size() {
                    width.set(size.width);
                }
            },
            div { class: "flex min-w-0 flex-col", style: "flex: {share} 1 0%",
                Stacked { node_id: node_id.clone() }
            }
            if open {
                Handle {
                    column: true,
                    label: "Resize the command",
                    on_drag: move |delta: f64| {
                        let total = *width.peek();
                        if total > 0.0 {
                            let current = *aside.peek();
                            aside.set(clamp_share(current - delta / total, COMMAND_MIN, EXCHANGE_MIN));
                        }
                    },
                }
                div { class: "flex min-w-0 flex-col", style: "flex: {aside()} 1 0%",
                    CommandPane { key: "{node_id}", node_id: node_id.clone(), on_dismiss: move |_| command_open.set(false) }
                }
            }
        }
    }
}

#[component]
fn Stacked(node_id: String) -> Element {
    let mut share = use_context::<LayoutStore>().request;
    let mut height = use_signal(|| 0.0_f64);
    rsx! {
        div {
            class: "flex min-h-0 flex-1 flex-col",
            onresize: move |event| {
                if let Ok(size) = event.data().get_content_box_size() {
                    height.set(size.height);
                }
            },
            div { class: "flex min-h-0 flex-col", style: "flex: {share()} 1 0%",
                RequestEditor { node_id: node_id.clone() }
            }
            Handle {
                label: "Resize the response",
                on_drag: move |delta: f64| {
                    let total = *height.peek();
                    if total > 0.0 {
                        let next = clamp_share(*share.peek() + delta / total, REQUEST_MIN, RESPONSE_MIN);
                        share.set(next);
                    }
                },
            }
            div { class: "flex min-h-0 flex-col", style: "flex: {1.0 - share()} 1 0%",
                ResponsePane { node_id }
            }
        }
    }
}

#[component]
fn TabBar(confirm: Signal<Option<String>>) -> Element {
    rsx! {
        div { class: "flex h-tab shrink-0 items-stretch border-b border-line bg-canvas",
            TabStrip { confirm }
            div { class: "ml-auto flex shrink-0 items-center gap-1 px-2",
                CreateButton {}
                EnvironmentPicker {}
            }
        }
    }
}

#[component]
fn CreateButton() -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let open = workspace.root.read().is_some();
    rsx! {
        IconButton {
            id: "create-node",
            label: if open { "New request or folder" } else { "Open a workspace first" },
            disabled: !open,
            onclick: move |_| ask_create_request(workspace, session),
            {glyph(icons::ADD, ICON_SIZE, "")}
        }
    }
}

pub(crate) fn ask_create_request(workspace: WorkspaceStore, session: SessionStore) {
    if workspace.root.peek().is_none() {
        return;
    }
    let tree = workspace.tree.peek().clone();
    let active = workspace.tabs.peek().active.clone();
    let selected = workspace.selected.peek().clone();
    session.ask(Ask::Create {
        title: "New request or folder".to_owned(),
        initial_target: RequestKind::HttpRequest,
        destinations: group_destinations(&tree.nodes),
        initial_destination_id: default_destination(&tree.nodes, active.as_deref(), selected.as_deref()),
        root_destination_id: ROOT_DESTINATION_ID.to_owned(),
        on_confirm: std::rc::Rc::new(
            move |name: String, destination: String, target: CreateTarget, method: Option<MethodChoice>| {
                let op = match target {
                    CreateTarget::Request(kind) => MutateOp::CreateRequest {
                        parent_id: destination,
                        name,
                        kind,
                        order: None,
                    },
                    CreateTarget::Folder if destination == ROOT_DESTINATION_ID => {
                        MutateOp::CreateCollection { name, order: None }
                    }
                    CreateTarget::Folder => MutateOp::CreateFolder {
                        parent_id: destination,
                        name,
                        order: None,
                    },
                };
                session.create_and_open(workspace, op, method);
            },
        ),
    });
}

#[component]
fn EnvironmentPicker() -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let environments = workspace.environments.read().clone();
    let chosen = session.environment.read().clone();
    let value = match &chosen {
        None => UNCHOSEN_ENVIRONMENT.to_owned(),
        Some(None) => NO_ENVIRONMENT.to_owned(),
        Some(Some(name)) => name.clone(),
    };
    let mut choices = Vec::with_capacity(environments.len() + 4);
    if chosen.is_none() {
        let label = if environments.is_empty() {
            NO_ENVIRONMENTS_YET
        } else {
            CHOOSE_ENVIRONMENT
        };
        choices.push(Choice {
            disabled: true,
            ..Choice::new(UNCHOSEN_ENVIRONMENT, label)
        });
    }
    choices.push(Choice::new(NO_ENVIRONMENT, "No environment"));
    for environment in &environments {
        let suffix = if environment.personal { PERSONAL_SUFFIX } else { "" };
        choices.push(Choice::new(
            environment.name.clone(),
            format!("{}{suffix}", environment.name),
        ));
    }
    let separator = choices.len();
    choices.push(Choice::command(CREATE_ENVIRONMENT, "New environment…", icons::ADD));
    choices.push(Choice::command(
        CREATE_PERSONAL_ENVIRONMENT,
        "New personal environment…",
        icons::ADD,
    ));
    rsx! {
        Select {
            id: "environment-select",
            label: "Environment",
            tier: Tier::Chrome,
            value,
            choices,
            separator_before: Some(separator),
            on_change: move |picked: String| match picked.as_str() {
                CREATE_ENVIRONMENT | CREATE_PERSONAL_ENVIRONMENT => {
                    ask_create_environment(workspace, session, picked == CREATE_PERSONAL_ENVIRONMENT);
                }
                NO_ENVIRONMENT => session.choose_environment(None),
                UNCHOSEN_ENVIRONMENT => {}
                _ => session.choose_environment(Some(picked)),
            },
        }
        IconButton {
            id: "environment-variables",
            label: "Variables",
            onclick: move |_| {
                let mut overlay = session.overlay;
                overlay.set(Some(Overlay::Variables { environment: None }));
            },
            {glyph(icons::ENVIRONMENT, ICON_SIZE, "")} }
    }
}

/// No tab open: the skeleton while a workspace opens (after the delay), else the empty state.
#[component]
fn VacantEditor() -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let mut elapsed = use_signal(|| false);
    use_future(move || async move {
        dom::sleep(SKELETON_DELAY_MS).await;
        elapsed.set(true);
    });
    let opening = *workspace.status.read() == Status::Opening;
    if opening && !elapsed() {
        return rsx! { div { class: "flex-1" } };
    }
    if opening {
        return rsx! {
            div { id: "editor-skeleton", class: "flex min-h-0 flex-1 flex-col", aria_busy: "true",
                div { aria_hidden: "true", class: "flex shrink-0 items-center gap-1.5 border-b border-line px-gutter py-2",
                    {skeleton_block(None, "h-control w-16 shrink-0")}
                    {skeleton_block(None, "h-control flex-1")}
                }
                div { aria_hidden: "true", class: "flex min-h-0 flex-1 flex-col gap-2 p-gutter",
                    for (index, width) in skeleton_widths(EDITOR_SKELETON_LINES).into_iter().enumerate() {
                        div { key: "{index}", class: "contents", {skeleton_block(Some(width), "h-2 shrink-0")} }
                    }
                }
            }
        };
    }
    let hint = if workspace.root.read().is_none() {
        NO_WORKSPACE_HINT
    } else if workspace.tree.read().nodes.is_empty() {
        NO_REQUESTS_HINT
    } else {
        PICK_REQUEST_HINT
    };
    rsx! {
        div { id: "empty-editor", class: "grid flex-1 place-items-center p-8",
            div { class: "max-w-xs text-center",
                p { class: "text-sm text-ink-dim", "No request open." }
                p { id: "empty-editor-hint", class: "mt-1 text-xs leading-relaxed text-ink-faint", "{hint}" }
            }
        }
    }
}

#[component]
fn StatusBar(sidebar_open: Signal<bool>) -> Element {
    let store = use_context::<AppearanceStore>();
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let surface = if store.islands() {
        FRAME_SURFACE
    } else {
        "border-t border-line bg-panel"
    };
    let branch = workspace.branch.read().clone();
    let mut console_open = session.console_open;
    let lines = session.runs.read().console_len();
    let open = sidebar_open();
    rsx! {
        footer { class: "flex h-tab shrink-0 items-center gap-2 px-2 {surface}",
            IconButton {
                id: "toggle-sidebar",
                label: if open { "Hide the sidebar (Cmd+B)" } else { "Show the sidebar (Cmd+B)" },
                active: Some(open),
                onclick: move |_| sidebar_open.toggle(),
                {glyph(icons::SIDEBAR, ICON_SIZE, "")}
            }
            if let Some(branch) = branch {
                span { id: "status-branch", class: "flex items-center gap-1 text-2xs text-ink-faint",
                    {glyph(icons::BRANCH, ICON_SIZE, "")}
                    span { class: "max-w-48 truncate font-mono", "{branch}" }
                }
            }
            div { class: "flex-1" }
            if lines > 0 && !console_open() {
                span { id: "status-console-count", class: "text-2xs text-ink-faint", "{lines}" }
            }
            crate::mcp_chip::McpChip {}
            IconButton {
                id: "toggle-console",
                label: "Console",
                active: Some(console_open()),
                onclick: move |_| console_open.toggle(),
                {glyph(icons::CONSOLE, ICON_SIZE, "")}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Shown, newest_catalog};

    fn catalog(text: &str) -> Shown {
        Shown::Catalog(text.to_owned())
    }

    fn workspace(root: &str) -> Shown {
        Shown::Workspace {
            root: Some(root.to_owned()),
            launch: false,
        }
    }

    #[test]
    fn given_catalogs_queued_behind_one_when_taken_then_only_the_newest_is_shown() {
        let mut queued = vec![catalog("2"), catalog("3")].into_iter();
        assert_eq!(newest_catalog(catalog("1"), || queued.next()), (catalog("3"), None));
        assert!(queued.next().is_none());
    }

    #[test]
    fn given_a_workspace_after_catalogs_when_taken_then_it_waits_for_the_newest_catalog_before_it() {
        let mut queued = vec![catalog("2"), workspace("/b"), catalog("3")].into_iter();
        assert_eq!(
            newest_catalog(catalog("1"), || queued.next()),
            (catalog("2"), Some(workspace("/b")))
        );
        assert_eq!(queued.next(), Some(catalog("3")));
    }

    #[test]
    fn given_a_workspace_when_taken_then_the_catalogs_behind_it_stay_queued() {
        let mut queued = vec![catalog("1")].into_iter();
        assert_eq!(
            newest_catalog(workspace("/a"), || queued.next()),
            (workspace("/a"), None)
        );
        assert_eq!(queued.next(), Some(catalog("1")));
    }
}
