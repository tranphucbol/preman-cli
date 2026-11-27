//! The window's layout: title bar, sidebar, tab strip, request editor, response pane, status bar.
//!
//! The class strings are `App.tsx`'s, `Island.tsx`'s and `Controls.tsx`'s, whole and literal so
//! Tailwind finds them when `web/shell.css` scans this file (`@source`). The panes are skeletons:
//! nothing here holds a workspace.

use appearance::islands::WindowStyle;
use appearance::preferences::Preferences;
use dioxus::prelude::*;
use futures_util::StreamExt;

use crate::bridge;
use crate::dom;
use crate::editor::{CodeEditor, EditorEvent, Unresolved};
use crate::settings::SettingsPane;
use crate::shortcuts::{self, Shortcut};
use crate::sidebar::Sidebar;
use crate::style;
use crate::tab_strip::{CloseConfirm, TabStrip};
use crate::workspace::WorkspaceStore;
use protocol::{Catalog, Intent};

/// `Island.tsx`: a pane as a rounded `canvas` card on the frame, re-pointing `--color-panel`.
const ISLAND_SURFACE: &str = "flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden rounded-island border border-island-edge bg-canvas [--color-panel:var(--color-canvas)] [&_:focus-visible]:-outline-offset-2";
const CLASSIC_SURFACE: &str = "flex min-h-0 min-w-0 flex-1 flex-col";
/// The chrome that sits on the frame under Islands: its `bg-panel` reads as the frame.
const FRAME_SURFACE: &str = "bg-panel [--color-panel:var(--color-frame)] [--color-hover:var(--color-frame-raised)]";

pub const BUTTON_PRIMARY: &str = "inline-flex h-control-lg shrink-0 items-center rounded-sm bg-accent px-3 text-xs font-medium text-canvas hover:bg-accent/85";
pub const BUTTON_QUIET: &str = "inline-flex h-control shrink-0 items-center gap-1.5 rounded-sm px-2 text-xs text-ink-dim hover:bg-hover hover:text-ink";
pub const FIELD: &str = "h-control-lg w-full min-w-0 rounded-sm border border-line-strong bg-control px-2 text-xs text-ink outline-none focus:border-accent";

/// The menu item that opens Settings, as the shell names it.
const MENU_SETTINGS: &str = "settings";
/// Frames to wait for the first row before giving up on timing a catalog's paint.
const PAINT_FRAMES: u32 = 120;

const SAMPLE_BODY: &str = "{\n  // Templates resolve against the selected environment.\n  \"name\": \"{{userName}}\",\n  \"email\": \"{{$randomEmail}}\",\n  \"active\": true,\n  \"roles\": [\"admin\", \"viewer\"],\n  \"quota\": 1024\n}\n";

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
    let mut settings_open = use_signal(|| false);
    let mut sidebar_open = use_signal(|| true);
    let confirm = use_signal(|| None::<String>);

    use_future(move || async move {
        let started = dom::now();
        let catalog = bridge::catalog().await.unwrap_or_else(|error| {
            web_sys::console::warn_1(&format!("no catalog: {error}").into());
            None
        });
        show_catalog(workspace, catalog, started, true).await;
        match bridge::git_status().await {
            Ok(status) => workspace.apply_git(status),
            Err(error) => web_sys::console::info_1(&format!("no git status: {error}").into()),
        }
        let (sender, mut pushed) = futures_channel::mpsc::unbounded::<String>();
        if let Err(error) = bridge::listen(bridge::CATALOG_EVENT, move |text: String| {
            drop(sender.unbounded_send(text))
        })
        .await
        {
            web_sys::console::info_1(&format!("no catalog pushes: {error}").into());
            return;
        }
        while let Some(text) = pushed.next().await {
            let started = dom::now();
            match bridge::parse_catalog(&text) {
                Ok(catalog) => show_catalog(workspace, catalog, started, false).await,
                Err(error) => web_sys::console::warn_1(&format!("catalog push unreadable: {error}").into()),
            }
        }
    });

    use_future(move || async move {
        shortcuts::listen(move |shortcut| {
            let active = workspace.tabs.peek().active.clone();
            match shortcut {
                Shortcut::Filter => {
                    sidebar_open.set(true);
                    let mut focus = workspace.filter_focus;
                    focus += 1;
                }
                Shortcut::Sidebar => sidebar_open.toggle(),
                Shortcut::Settings => settings_open.set(true),
                Shortcut::Save => {
                    if let Some(node_id) = active {
                        let mut tabs = workspace.tabs;
                        tabs.write().set_dirty(&node_id, false);
                        workspace.intent(Intent::Save { node_id });
                    }
                }
                Shortcut::Send => {
                    if let Some(node_id) = active {
                        workspace.intent(Intent::Send { node_id });
                    }
                }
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
            if id == MENU_SETTINGS {
                settings_open.set(true);
            }
        }
    });

    use_effect(|| {
        spawn(async {
            // Outside the shell there is no window to show.
            let _ = bridge::page_ready().await;
        });
    });

    let islands = store.islands();
    rsx! {
        div { class: if islands { "flex h-full flex-col bg-frame" } else { "flex h-full flex-col" },
            TitleBar { gutter: boot.title_bar_gutter, on_settings: move |_| settings_open.set(true) }
            div { class: if islands { "flex min-h-0 flex-1 pt-island-gap pr-island-gap pb-island-gap" } else { "flex min-h-0 flex-1" },
                if sidebar_open() {
                    aside {
                        id: "sidebar",
                        class: if islands { "flex w-64 shrink-0 flex-col" } else { "flex w-64 shrink-0 flex-col border-r border-line bg-panel" },
                        div { class: island_class(islands, if islands { "ml-island-gap" } else { "" }), Sidebar {} }
                    }
                }
                if islands {
                    div { class: "w-island-gap shrink-0" }
                }
                main { class: "flex min-w-0 flex-1 flex-col",
                    div { class: island_class(islands, ""),
                        if settings_open() {
                            SettingsPane { on_dismiss: move |_| settings_open.set(false) }
                        } else {
                            EditorPane { confirm }
                        }
                    }
                }
            }
            StatusBar {}
            CloseConfirm { confirm }
        }
    }
}

/// Hands a catalog to the store and, once its first row is on screen, writes how long that took
/// where the end-to-end specs read it: `data-catalog-ms` from asking (or from a push arriving) to
/// the painted row, and on the launch's own catalog `data-first-row-ms`, the page clock at that
/// moment.
async fn show_catalog(workspace: WorkspaceStore, catalog: Option<Catalog>, started: f64, launch: bool) {
    let nodes = catalog.as_ref().map_or(0, |catalog| catalog.nodes.len());
    let received = dom::now();
    workspace.replace(catalog);
    if nodes == 0 {
        return;
    }
    for _ in 0..PAINT_FRAMES {
        dom::next_frame().await;
        if dom::exists("[role=treeitem]") {
            // The frame that mounted the row has run; the next one has painted it.
            dom::next_frame().await;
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

#[component]
fn TitleBar(gutter: f64, on_settings: EventHandler<()>) -> Element {
    let store = use_context::<AppearanceStore>();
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
    rsx! {
        header {
            id: "title-bar",
            class: "flex h-bar shrink-0 items-center gap-2 px-2 drag-region {surface}",
            style: padding,
            "data-tauri-drag-region": "true",
            div { class: "flex items-center no-drag",
                button { class: BUTTON_QUIET, r#type: "button",
                    span { class: "font-medium text-ink", "No workspace" }
                    span { class: "text-ink-faint", "▾" }
                }
            }
            div { class: "h-full flex-1", "data-tauri-drag-region": "true" }
            div { class: "flex items-center gap-1 no-drag",
                button {
                    id: "open-settings",
                    class: BUTTON_QUIET,
                    r#type: "button",
                    title: "Settings",
                    onclick: move |_| on_settings.call(()),
                    "Settings"
                }
            }
        }
    }
}

#[component]
fn EditorPane(confirm: Signal<Option<String>>) -> Element {
    let store = use_context::<AppearanceStore>();
    let workspace = use_context::<WorkspaceStore>();
    let variant = use_memo(move || (store.preferences)().theme().variant);
    let doc = use_signal(|| SAMPLE_BODY.to_owned());
    let mut committed = use_signal(|| None::<usize>);
    let mut unresolved = use_signal(|| None::<Unresolved>);
    let mut focus_requests = use_signal(|| 0_u32);
    let on_event = move |event: EditorEvent| {
        if let EditorEvent::Commit { doc } = event {
            committed.set(Some(doc.chars().count()));
            // Until the editor holds the tab's own document, an edit to the sample marks the
            // active tab unsaved, which is what the strip's dot and the close question read.
            let active = workspace.tabs.peek().active.clone();
            if let Some(node_id) = active.filter(|_| doc != SAMPLE_BODY) {
                let mut tabs = workspace.tabs;
                tabs.write().set_dirty(&node_id, true);
            }
        }
    };
    rsx! {
        div { class: "flex h-tab shrink-0 items-stretch border-b border-line bg-canvas",
            TabStrip { confirm }
        }
        section { id: "request-editor", class: "flex min-h-0 flex-1 flex-col",
            div { class: "flex shrink-0 items-center gap-1.5 border-b border-line px-gutter py-2",
                span { class: "inline-flex h-control-lg w-16 shrink-0 items-center rounded-sm border border-line-strong bg-control px-2 font-mono text-xs text-method-post",
                    "POST"
                }
                input { class: "{FIELD} font-mono", value: "{{{{baseUrl}}}}/users", readonly: true, aria_label: "URL" }
                button { class: BUTTON_PRIMARY, r#type: "button", "Send" }
            }
            div { class: "flex h-tab shrink-0 items-center gap-1 border-b border-line px-2",
                button {
                    class: "inline-flex h-control items-center rounded-sm bg-hover px-2 text-xs text-ink",
                    r#type: "button",
                    onclick: move |_| focus_requests += 1,
                    "Body"
                }
                span { class: "inline-flex h-control items-center px-2 text-xs text-ink-dim", "Headers" }
                span { class: "inline-flex h-control items-center px-2 text-xs text-ink-dim", "Auth" }
                span { class: "inline-flex h-control items-center px-2 text-xs text-ink-dim", "Scripts" }
                div { class: "flex-1" }
                button {
                    id: "check-variables",
                    class: BUTTON_QUIET,
                    r#type: "button",
                    // A stand-in for the engine's answer: what `previewText` would report for a
                    // workspace with no environment selected.
                    onclick: move |_| {
                        let next = match unresolved() {
                            Some(_) => None,
                            None => Some(Unresolved { names: vec!["userName".to_owned()], environment: "No environment".to_owned() }),
                        };
                        unresolved.set(next);
                    },
                    if unresolved().is_some() { "Clear check" } else { "Check variables" }
                }
                span { id: "editor-commit", class: "text-2xs text-ink-faint",
                    match committed() {
                        Some(count) => format!("{count} characters saved"),
                        None => "JSON".to_owned(),
                    }
                }
            }
            CodeEditor { doc, variant, unresolved, focus_requests, on_event, class: "flex flex-col" }
        }
        section { id: "response-pane", class: "flex min-h-0 flex-1 flex-col border-t border-line",
            div { class: "flex h-tab shrink-0 items-center gap-2 border-b border-line px-gutter",
                span { class: "text-xs text-ink-dim", "Response" }
            }
            div { class: "grid flex-1 place-items-center p-8",
                div { class: "max-w-xs text-center",
                    p { class: "text-sm text-ink-dim", "No response yet." }
                    p { class: "mt-1 text-xs leading-relaxed text-ink-faint", "Send the request to see what came back." }
                }
            }
        }
    }
}

#[component]
fn StatusBar() -> Element {
    let store = use_context::<AppearanceStore>();
    let preferences = (store.preferences)();
    let surface = if store.islands() {
        FRAME_SURFACE
    } else {
        "border-t border-line bg-panel"
    };
    let variant = preferences.theme().variant.as_str();
    rsx! {
        footer { class: "flex h-tab shrink-0 items-center gap-2 px-2 {surface}",
            span { class: "text-2xs text-ink-faint", "preman" }
            div { class: "flex-1" }
            span { id: "status-theme", class: "text-2xs text-ink-faint",
                "{preferences.theme().name} · {variant} · {preferences.density.as_str()}"
            }
        }
    }
}
