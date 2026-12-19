//! `panes/SettingsPane.tsx`, drawn as record 096 lays it out: a side list of views grouped by what
//! they are for, and each view a title over rows of a label column beside its controls.
//! Appearance (window style, density, type and theme, each applied the moment it changes), Protos
//! (the shared proto root), MCP (record 092; no TypeScript original), History (record 095),
//! Updates, Diagnostics and Resources.

use appearance::alerts::AlertPosition;
use appearance::density::Density;
use appearance::fonts::{MONO_SUGGESTIONS, SANS_SUGGESTIONS, sanitise_family};
use appearance::islands::WindowStyle;
use appearance::preferences::{MAX_EDITOR_FONT_PX, MIN_EDITOR_FONT_PX, Preferences, clamp_editor_font_size};
use appearance::sql_mark::SqlMark;
use appearance::themes::themes;
use dioxus::prelude::*;
use protocol::flow::{FlowDefaults, ScriptsWrite};
use protocol::update::UpdateStatus;
use protocol::{DialogAsk, EngineCall};

use crate::brand::brand_glyph;
use crate::bridge;
use crate::controls::{
    Banner, BannerPresence, BannerTone, Button, Choice as SelectChoice, IconButton, Labelled, Select, Switch,
    Variant as ButtonVariant, tone_tag,
};
use crate::diagnostics_pane::{DiagnosticsSection, ResourcesSection};
use crate::icons::{self, ICON_SIZE, glyph};
use crate::method::{SQL_CLASS, SQL_LABEL};
use crate::model::response::Tone;
use crate::model::settings::{GROUPS, SettingsView, dark_then_light, flows_summary, variant_note};
use crate::session::{Failure, SessionStore};
use crate::shell::AppearanceStore;
use crate::style::is_font_available;
use crate::update::UpdateStore;
use crate::variables_pane::use_escape;
use crate::workspace::WorkspaceStore;

const NAV: &str = "flex w-44 shrink-0 flex-col gap-4 overflow-y-auto overscroll-contain border-r border-line px-2 py-3";
const NAV_GROUP: &str = "px-2.5 pb-1 text-2xs text-ink-faint";
const NAV_ITEM: &str = "flex h-row w-full shrink-0 items-center gap-2 rounded-sm px-2.5 text-left text-xs text-ink-dim transition-[color,background-color] duration-(--duration-press) ease-out hover:bg-hover hover:text-ink focus:outline-none focus-visible:ring-1 focus-visible:ring-accent data-[state=active]:bg-selected data-[state=active]:text-ink";
const VIEW: &str = "@container min-h-0 flex-1 overflow-y-auto overscroll-contain focus:outline-none";
const VIEW_BODY: &str = "flex max-w-5xl flex-col gap-8 px-8 pt-6 pb-10";
/// A row: its label column beside its controls, stacked once the view is too narrow for both.
const ROW: &str = "grid grid-cols-1 gap-x-10 gap-y-3 @3xl:grid-cols-[15rem_minmax(0,1fr)]";
/// Side by side, the title shares a baseline with the first line of text in its controls, so it
/// sits on the line it names whether that is inside a panel or bare.
const ROW_ON_TEXT: &str = "@3xl:items-baseline";
/// Cards open on a drawing, not a line of text: their title sits on their top edge.
const ROW_ON_TOP: &str = "items-start";
/// How long "Saved" stays after a change that shows nowhere else.
const SAVED_FOR_MS: u32 = 2000;
/// The controls of one row, grouped: a frame and no fill, so it reads on canvas and on panel, in
/// either window style, and the fields inside keep their own fill.
pub const PANEL: &str = "flex min-w-0 flex-col gap-4 rounded-md border border-line p-4";
const PROTO_ROOT_FIELD: &str = "h-control-lg w-full min-w-0 flex-1 rounded-sm border border-line-strong bg-control px-2 font-mono text-2xs text-ink placeholder:text-ink-faint";

/// Settings saves every change as it is made, so a typed value committed on blur or Enter has no
/// button to say it worked. This counts those commits; the view's heading prints "Saved" for a
/// moment after each.
#[derive(Clone, Copy)]
pub struct Saved(Signal<u64>);

impl Saved {
    pub fn mark(mut self) {
        *self.0.write() += 1;
    }
}

/// What failed in the view on screen: a banner over that view, where the change was made, rather
/// than an alert in the window's corner (record 097). Picking another view clears it. A task that
/// outlives the pane falls back to the window's failure.
#[derive(Clone, Copy)]
pub struct ViewFailure {
    shown: Signal<Option<Failure>>,
    session: SessionStore,
}

impl ViewFailure {
    pub fn fail(self, failure: impl Into<Failure>) {
        let failure = failure.into();
        let mut shown = self.shown;
        match shown.try_write() {
            Ok(mut current) => *current = Some(failure),
            Err(_) => self.session.fail(failure),
        }
    }
}

/// Which view shows is not remembered: Settings opens on Appearance.
#[component]
pub fn SettingsPane(on_dismiss: EventHandler<()>) -> Element {
    let session = use_context::<SessionStore>();
    let mut view = use_signal(|| SettingsView::Appearance);
    let saved = use_context_provider(|| Saved(Signal::new(0)));
    let mut view_failure = use_context_provider(|| ViewFailure {
        shown: Signal::new(None),
        session,
    })
    .shown;
    let mut saved_shown = use_signal(|| false);
    // Here, not where the commit happened: a view switched away from would drop the timer.
    use_effect(move || {
        let count = (saved.0)();
        if count == 0 {
            return;
        }
        saved_shown.set(true);
        spawn(async move {
            crate::dom::sleep(SAVED_FOR_MS).await;
            if *saved.0.peek() == count {
                saved_shown.set(false);
            }
        });
    });
    // Also while open: the menu item moves an open pane to Updates too.
    use_effect(move || {
        let mut on_updates = session.settings_on_updates;
        if on_updates() {
            on_updates.set(false);
            view.set(SettingsView::Updates);
        }
    });
    // History's "Settings" link lands here.
    use_effect(move || {
        let mut on_history = session.settings_on_history;
        if on_history() {
            on_history.set(false);
            view.set(SettingsView::History);
        }
    });
    // The MCP chip lands here when the server failed.
    use_effect(move || {
        let mut on_mcp = session.settings_on_mcp;
        if on_mcp() {
            on_mcp.set(false);
            view.set(SettingsView::Mcp);
        }
    });
    // A flow's "Workspace default" link lands here.
    use_effect(move || {
        let mut on_flows = session.settings_on_flows;
        if on_flows() {
            on_flows.set(false);
            view.set(SettingsView::Flows);
        }
    });
    // Unclaimed Escape only: the log's search claims its own.
    use_escape(on_dismiss);
    let current = view();
    let workspace = use_context::<WorkspaceStore>();
    let summary = match current {
        SettingsView::Flows => Some(flows_summary(
            workspace_name(workspace.root.read().as_deref()).as_deref(),
        )),
        other => other.summary().map(str::to_owned),
    };
    let mut pick = move |next: SettingsView| {
        if next != current {
            view_failure.set(None);
        }
        view.set(next);
        crate::dom::focus(&format!("#settings-tab-{}", next.id()));
    };
    rsx! {
        div { id: "settings", class: "flex min-h-0 flex-1 flex-col", "data-tab": current.id(),
            div { class: "flex h-tab shrink-0 items-center gap-2 border-b border-line px-gutter",
                span { class: "text-xs font-medium text-ink", "Settings" }
                div { class: "flex-1" }
                IconButton { id: "close-settings", label: "Close settings", onclick: move |_| on_dismiss.call(()),
                    {glyph(icons::CLOSE, ICON_SIZE, "")}
                }
            }
            div { class: "flex min-h-0 flex-1",
                nav {
                    role: "tablist",
                    aria_label: "Settings sections",
                    aria_orientation: "vertical",
                    class: NAV,
                    onkeydown: move |event: KeyboardEvent| {
                        let next = match event.key() {
                            Key::ArrowDown => current.step(1),
                            Key::ArrowUp => current.step(-1),
                            Key::Home => crate::model::settings::ORDER[0],
                            Key::End => crate::model::settings::ORDER[crate::model::settings::ORDER.len() - 1],
                            _ => return,
                        };
                        event.prevent_default();
                        pick(next);
                    },
                    for (group , views) in GROUPS {
                        div { key: "{group}", role: "presentation", class: "flex flex-col gap-px",
                            p { role: "presentation", class: NAV_GROUP, {group} }
                            for each in views.iter().copied() {
                                NavItem { key: "{each.id()}", view: each, active: each == current, on_pick: pick }
                            }
                        }
                    }
                }
                div { class: "flex min-w-0 flex-1 flex-col",
                BannerPresence {
                    shown: view_failure(),
                    render: move |failure: Failure| rsx! {
                        div { id: "settings-failure-banner", class: "contents",
                            Banner { tone: BannerTone::Danger, message: failure.message, details: failure.details,
                                Button { variant: ButtonVariant::Neutral, onclick: move |_| view_failure.set(None), "Dismiss" }
                            }
                        }
                    },
                }
                div {
                    id: "settings-view",
                    class: VIEW,
                    role: "tabpanel",
                    tabindex: "-1",
                    aria_labelledby: "settings-tab-{current.id()}",
                    div { class: VIEW_BODY,
                        header { class: "flex flex-col gap-1",
                            div { class: "flex items-baseline gap-3",
                                h1 { id: "settings-title", class: "text-lg font-medium text-ink", {current.title()} }
                                span { id: "settings-saved", role: "status", class: "text-2xs text-ink-faint",
                                    if saved_shown() { "Saved" }
                                }
                            }
                            if let Some(summary) = summary {
                                p { id: "settings-summary", class: "text-xs text-ink-faint", {summary} }
                            }
                        }
                        match current {
                            SettingsView::Appearance => rsx! { AppearanceSection {} },
                            SettingsView::Protos => rsx! { ProtosSection {} },
                            SettingsView::Mcp => rsx! { crate::mcp_pane::McpSection {} },
                            SettingsView::History => rsx! { crate::history_settings::HistorySettingsSection {} },
                            SettingsView::Flows => rsx! { FlowsSection {} },
                            SettingsView::Updates => rsx! { crate::update::UpdatesSection {} },
                            SettingsView::CommandLine => rsx! { crate::cli_pane::CommandLineSection {} },
                            SettingsView::Diagnostics => rsx! { DiagnosticsSection {} },
                            SettingsView::Resources => rsx! { ResourcesSection {} },
                        }
                    }
                }
                }
            }
        }
    }
}

/// One entry of the side list. Updates carries a word when there is something to act on, so a
/// new version is seen without opening the view.
#[component]
fn NavItem(view: SettingsView, active: bool, on_pick: EventHandler<SettingsView>) -> Element {
    let updates = use_context::<UpdateStore>();
    let waiting = view == SettingsView::Updates
        && matches!(
            *updates.status.read(),
            UpdateStatus::Available { .. } | UpdateStatus::Released { .. } | UpdateStatus::Ready { .. }
        );
    rsx! {
        button {
            r#type: "button",
            role: "tab",
            id: "settings-tab-{view.id()}",
            class: NAV_ITEM,
            aria_selected: "{active}",
            aria_controls: "settings-view",
            "data-state": if active { "active" } else { "inactive" },
            tabindex: if active { "0" } else { "-1" },
            onclick: move |_| on_pick.call(view),
            span { class: "min-w-0 flex-1 truncate", {view.label()} }
            if waiting {
                {tone_tag("new", Tone::Ok)}
            }
        }
    }
}

/// `SettingRow`: what the setting is and what it does on the left, its controls on the right. A
/// row is the one shape every view is drawn in, so the eye finds every setting on one edge.
///
/// `on_top` is for controls that open on a drawing rather than a line of text.
#[component]
pub fn SettingRow(
    title: &'static str,
    #[props(default)] hint: Option<&'static str>,
    #[props(default)] id: Option<String>,
    #[props(default)] on_top: bool,
    children: Element,
) -> Element {
    rsx! {
        section { id, class: format!("{ROW} {}", if on_top { ROW_ON_TOP } else { ROW_ON_TEXT }),
            div { class: "flex min-w-0 flex-col gap-1",
                h2 { class: "text-sm font-medium text-ink", {title} }
                if let Some(hint) = hint {
                    p { class: "text-xs text-ink-faint", {hint} }
                }
            }
            div { class: "flex min-w-0 flex-col gap-3", {children} }
        }
    }
}

#[component]
fn ProtosSection() -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let saved = use_context::<Saved>();
    let view_failure = use_context::<ViewFailure>();
    // Set by Enter, read by the blur Enter causes: leaving the field alone does not apply it.
    let mut applying = use_signal(|| false);
    let mut root = use_resource(|| async { bridge::shared_proto_root().await.ok() });
    let current = root.read().clone().flatten();
    let Some(current) = current else {
        return rsx! {
            SettingRow { title: "Shared proto root", hint: PROTOS_ROW_HINT }
        };
    };
    let commit = move |next: Option<String>| {
        let unchanged = root.peek().clone().flatten().map(|known| known.configured) == Some(next.clone());
        if unchanged {
            return;
        }
        spawn(async move {
            match bridge::save_shared_proto_root(next.as_deref()).await {
                // The shell stopped every engine on the change; this one starts again on the new root.
                Ok(()) => {
                    saved.mark();
                    root.restart();
                    // Bound first: a peek guard held across the await meets the catalog's write.
                    let open = workspace.root.peek().clone();
                    if let Some(open) = open
                        && let Err(error) = bridge::open_workspace(&open).await
                    {
                        session.fail(error);
                    }
                }
                Err(error) => view_failure.fail(error),
            }
        });
    };
    let start_in = current
        .configured
        .clone()
        .unwrap_or_else(|| current.default_root.clone());
    let choose = move |_| {
        let start_in = Some(start_in.clone());
        async move {
            let Ok(picked) = bridge::dialog(&DialogAsk::IncludeDir { start_in }).await else {
                return;
            };
            if let Some(dir) = picked.into_iter().next() {
                commit(Some(dir));
            }
        }
    };
    let overridden = current.configured.is_some();
    rsx! {
        SettingRow { title: "Shared proto root", hint: PROTOS_ROW_HINT,
            div { class: PANEL,
                div { class: "flex flex-col gap-1.5",
                    label { r#for: "settings-shared-proto-root", class: "text-2xs text-ink-dim", "Folder" }
                    div { class: "flex items-center gap-2",
                        for initial in std::iter::once(current.configured.clone().unwrap_or_default()) {
                            input {
                                key: "{initial}",
                                id: "settings-shared-proto-root",
                                class: PROTO_ROOT_FIELD,
                                spellcheck: "false",
                                autocomplete: "off",
                                placeholder: "{current.default_root}",
                                initial_value: "{initial}",
                                // Enter, not blur: a change re-opens the workspace, which is too much
                                // to happen because focus moved on.
                                onkeydown: move |event: KeyboardEvent| {
                                    if event.key() == Key::Enter {
                                        event.prevent_default();
                                        applying.set(true);
                                        crate::dom::blur_active();
                                    }
                                },
                                onblur: move |event| {
                                    if !applying() {
                                        return;
                                    }
                                    applying.set(false);
                                    let typed = crate::dom::event_value(&event).unwrap_or_default();
                                    let next = Some(typed.trim().to_owned()).filter(|typed| !typed.is_empty());
                                    commit(next);
                                },
                            }
                        }
                        // Beside the field they change and in its content tier, so the three line up.
                        Button { id: "settings-choose-proto-root", variant: ButtonVariant::Neutral, onclick: choose, "Choose…" }
                        Button { id: "settings-default-proto-root", variant: ButtonVariant::Neutral, disabled: !overridden, onclick: move |_| commit(None), "Use the default" }
                    }
                }
                div { class: "flex flex-col gap-1",
                    // The field's placeholder already shows the default while it is the one in use.
                    p { id: "settings-proto-root-source", class: "flex min-w-0 items-baseline gap-1.5 text-2xs text-ink-faint",
                        if overridden {
                            "Overriding the default,"
                            span { class: "min-w-0 truncate font-mono text-ink-dim", title: "{current.default_root}", "{current.default_root}" }
                        } else {
                            "Using the default."
                        }
                    }
                    p { class: "text-2xs text-ink-faint", {PROTOS_REOPEN} }
                }
            }
        }
    }
}

/// The workspace's folder name, as the title bar names it.
fn workspace_name(root: Option<&str>) -> Option<String> {
    let root = root?.trim_end_matches(['/', '\\']);
    Some(root.rsplit(['/', '\\']).next().unwrap_or(root).to_owned())
}

/// The run defaults every flow of the open workspace starts from, kept in its
/// `.postman/preman.yaml` so `preman flow run` reads them too (record 115). Only what a workspace
/// keeps is here: a run's timeouts and loop limit are options of the run.
#[component]
fn FlowsSection() -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let mut session = use_context::<SessionStore>();
    let saved = use_context::<Saved>();
    let view_failure = use_context::<ViewFailure>();
    let root = workspace.root.read().clone();
    let mut defaults = use_resource(move || async move {
        if workspace.root.read().is_none() {
            return None;
        }
        bridge::engine::<FlowDefaults>(EngineCall::FlowDefaults).await.ok()
    });
    let Some(root) = root else {
        return rsx! {};
    };
    let Some(current) = (*defaults.read()).flatten() else {
        return rsx! {
            SettingRow { title: "Request scripts", hint: FLOWS_SCRIPTS_HINT }
        };
    };
    let write = move |scripts_write: Option<bool>| {
        let root = root.clone();
        spawn(async move {
            match bridge::engine::<FlowDefaults>(EngineCall::SetFlowDefaults { scripts_write }).await {
                Ok(read) => {
                    saved.mark();
                    defaults.restart();
                    session.flow_defaults.set(Some((root, read)));
                }
                Err(error) => view_failure.fail(error),
            }
        });
    };
    let set = current.scripts_write.is_some();
    let reset = write.clone();
    rsx! {
        SettingRow { id: "settings-flows-scripts".to_owned(), title: "Request scripts", hint: FLOWS_SCRIPTS_HINT,
            div { class: PANEL,
                Switch {
                    id: "settings-flows-scripts-write",
                    title: "Allow scripts to update environment variables",
                    detail: FLOWS_SCRIPTS_DETAIL,
                    checked: current.scripts_write.unwrap_or(ScriptsWrite::DEFAULT),
                    on_change: move |on| write(Some(on)),
                }
                div { class: "flex items-center gap-2",
                    p { id: "settings-flows-scripts-source", class: "min-w-0 flex-1 text-2xs text-ink-faint",
                        if set { "Set for this workspace." } else { "Postman's default." }
                    }
                    Button {
                        id: "settings-flows-scripts-default",
                        variant: ButtonVariant::Neutral,
                        disabled: !set,
                        onclick: move |_| reset(None),
                        "Use the default"
                    }
                }
            }
        }
    }
}

const FLOWS_SCRIPTS_HINT: &str = "Applies to flows and request blocks that don't set it themselves.";
const FLOWS_SCRIPTS_DETAIL: &str =
    "What a request's scripts set with pm.environment.set is written to the run's environment file.";

const PROTOS_ROW_HINT: &str = "Applies to this machine only. Workspaces still record the default.";
const PROTOS_REOPEN: &str = "Press Enter to apply. Changing it re-opens the workspace.";

/// `Choice`'s radio groups: one name each, so the arrow keys move within a group and Tab leaves it.
const DENSITY_GROUP: &str = "preman-density";
const WINDOW_STYLE_GROUP: &str = "preman-window-style";
const ALERT_POSITION_GROUP: &str = "preman-alert-position";
const SQL_MARK_GROUP: &str = "preman-sql-mark";
/// The logo the sketch of the logo choice draws; any brand would do.
const SKETCH_BRAND: &str = "postgres";
/// The window style sketch, with the alert drawn over it where the card puts it: a filled mark,
/// as the alert reads at a glance, not an outline that reads as a field.
const CORNER_SKETCH: &str = "relative flex flex-col";
const CORNER_ALERT: &str = "absolute right-2 h-2 w-2/5 rounded-xs bg-danger/60";
const CORNER_AT_BOTTOM: &str = "bottom-2";
/// Below the sketch's header, as the alert hangs below the request line.
const CORNER_AT_TOP: &str = "top-3.5";
// `relative` anchors the sr-only radio: unanchored, focusing a card low in the list scrolled the
// whole shell to where the radio landed.
const CHOICE: &str = "relative flex cursor-default flex-col gap-2 rounded-md border p-2 select-none has-[:focus-visible]:ring-1 has-[:focus-visible]:ring-accent";
const CHOICE_ON: &str = "border-accent bg-selected";
const CHOICE_OFF: &str = "border-line-strong bg-control hover:bg-hover";
/// The tokens a theme's row previews: the two surfaces, the accent, and every method colour, so
/// two palettes that share a background still look different in the list.
const SWATCHES: [&str; 11] = [
    "canvas",
    "panel",
    "accent",
    "method-get",
    "method-post",
    "method-put",
    "method-patch",
    "method-delete",
    "method-grpc",
    "method-kafka",
    "method-sql",
];
const FONT_FIELD: &str =
    "h-control-lg w-full min-w-0 rounded-sm border bg-control px-2 text-xs text-ink placeholder:text-ink-faint";
const MISSING_FONT_HINT: &str = "Not installed. Using the shipped stack.";
/// `FIELD` at the width of three digits: a size is a short number, not a line.
const EDITOR_SIZE_FIELD: &str = "h-control-lg w-20 rounded-sm border border-line-strong bg-control px-2 text-xs text-ink tabular-nums outline-none focus:border-accent";
/// A density's sketch draws its rows at this fraction of their height, three of them.
const SKETCH_SCALE: f64 = 0.5;
const SKETCH_ROWS: usize = 3;
/// Wide enough for the longest theme name beside its swatches.
const THEME_FIELD: &str = "w-full max-w-sm";

#[component]
fn AppearanceSection() -> Element {
    let store = use_context::<AppearanceStore>();
    let saved = use_context::<Saved>();
    let preferences = (store.preferences)();
    let change = move |edit: &dyn Fn(&mut Preferences)| {
        let mut next = (store.preferences)();
        edit(&mut next);
        store.commit(next);
    };
    let (ordered, first_light) = dark_then_light(themes(), |theme| theme.variant);
    let theme_choices: Vec<SelectChoice> = ordered
        .into_iter()
        .map(|theme| SelectChoice {
            detail: variant_note(&theme.name, theme.variant).map(str::to_owned),
            swatches: SWATCHES
                .iter()
                .map(|token| theme.color(token).unwrap_or_default().to_string())
                .collect(),
            ..SelectChoice::new(theme.id.to_string(), theme.name.to_string())
        })
        .collect();

    rsx! {
        SettingRow { title: "Window style", on_top: true,
            div { role: "radiogroup", aria_label: "Window style", class: "grid grid-cols-2 gap-2",
                for style in WindowStyle::ALL {
                    Choice {
                        key: "{style.as_str()}",
                        id: format!("window-style-{}", style.as_str()),
                        group: WINDOW_STYLE_GROUP,
                        value: style.as_str().to_owned(),
                        checked: style == preferences.window_style,
                        on_pick: move |()| change(&|next| next.window_style = style),
                        {window_style_sketch(style)}
                        span { class: "flex items-baseline gap-1.5",
                            span { class: "text-xs text-ink", "{title_case(style.as_str())}" }
                            span { class: "text-2xs text-ink-faint", "{window_style_detail(style)}" }
                        }
                    }
                }
            }
        }
        SettingRow { title: "Alerts", hint: "Where engine errors and failed actions appear.", on_top: true,
            div { role: "radiogroup", aria_label: "Alerts", class: "grid grid-cols-2 gap-2",
                for position in AlertPosition::ALL {
                    Choice {
                        key: "{position.as_str()}",
                        id: format!("alert-position-{}", position.as_str()),
                        group: ALERT_POSITION_GROUP,
                        value: position.as_str().to_owned(),
                        checked: position == preferences.alert_position,
                        on_pick: move |()| change(&|next| next.alert_position = position),
                        {alert_position_sketch(position, preferences.window_style)}
                        span { class: "flex items-baseline gap-1.5",
                            span { class: "text-xs text-ink", "{alert_position_label(position)}" }
                            span { class: "text-2xs text-ink-faint", "{alert_position_detail(position)}" }
                        }
                    }
                }
            }
        }
        SettingRow { title: "Density", hint: "Height of rows, controls and toolbars.", on_top: true,
            div { role: "radiogroup", aria_label: "Density", class: "grid grid-cols-3 gap-2",
                for density in Density::ALL {
                    Choice {
                        key: "{density.as_str()}",
                        id: format!("density-{}", density.as_str()),
                        group: DENSITY_GROUP,
                        value: density.as_str().to_owned(),
                        checked: density == preferences.density,
                        on_pick: move |()| change(&|next| next.density = density),
                        {density_sketch(density)}
                        // The sketches differ in height on purpose; the names still share a line.
                        span { class: "mt-auto flex items-baseline gap-1.5",
                            span { class: "text-xs text-ink", "{title_case(density.as_str())}" }
                            span { class: "text-2xs whitespace-nowrap text-ink-faint tabular-nums", "{density.tokens().row}px row" }
                        }
                    }
                }
            }
        }
        SettingRow { title: "Type", hint: "A missing font falls back to the shipped stack.",
            div { class: PANEL,
                div { class: "grid grid-cols-[repeat(auto-fit,minmax(13rem,1fr))] gap-4",
                    FontField {
                        id: "settings-font-mono",
                        label: "Monospace",
                        family: preferences.font_mono.clone(),
                        suggestions: &MONO_SUGGESTIONS,
                        on_commit: move |family: Option<String>| {
                            change(&|next| next.font_mono = family.clone());
                            saved.mark();
                        },
                    }
                    FontField {
                        id: "settings-font-sans",
                        label: "Interface",
                        family: preferences.font_sans.clone(),
                        suggestions: &SANS_SUGGESTIONS,
                        on_commit: move |family: Option<String>| {
                            change(&|next| next.font_sans = family.clone());
                            saved.mark();
                        },
                    }
                    Labelled {
                        label: "Editor size",
                        id: "settings-editor-size",
                        hint: "Editor text only. The find bar follows density.".to_owned(),
                        input {
                            id: "settings-editor-size",
                            class: EDITOR_SIZE_FIELD,
                            r#type: "number",
                            min: MIN_EDITOR_FONT_PX,
                            max: MAX_EDITOR_FONT_PX,
                            step: 1,
                            value: preferences.editor_font_size,
                            // Per keystroke, as React's `onChange`; a half-typed number that does not
                            // parse is ignored rather than clamped.
                            oninput: move |event| {
                                if let Ok(px) = event.value().parse::<f64>() {
                                    change(&|next| next.editor_font_size = clamp_editor_font_size(px));
                                    saved.mark();
                                }
                            },
                        }
                    }
                }
            }
        }
        SettingRow { title: "Theme", hint: "None follow the system's light or dark mode.",
            div { class: THEME_FIELD,
                Select {
                    id: "settings-theme",
                    label: "Theme",
                    value: preferences.theme_id.clone(),
                    choices: theme_choices,
                    full: true,
                    separator_before: first_light,
                    on_change: move |id: String| change(&|next| next.theme_id = id.clone()),
                }
            }
        }
        SettingRow { title: "SQL requests show", hint: "In the sidebar and on tabs, in the session's environment.", on_top: true,
            div { role: "radiogroup", aria_label: "SQL requests show", class: "grid grid-cols-2 gap-2",
                for mark in SqlMark::ALL {
                    Choice {
                        key: "{mark.as_str()}",
                        id: format!("sql-mark-{}", mark.as_str()),
                        group: SQL_MARK_GROUP,
                        value: mark.as_str().to_owned(),
                        checked: mark == preferences.sql_mark,
                        on_pick: move |()| change(&|next| next.sql_mark = mark),
                        {sql_mark_sketch(mark)}
                        span { class: "flex items-baseline gap-1.5",
                            span { class: "text-xs text-ink", "{sql_mark_label(mark)}" }
                            span { class: "text-2xs text-ink-faint", "{sql_mark_detail(mark)}" }
                        }
                    }
                }
            }
        }
    }
}

/// One sidebar row with the mark it would carry: the verb column the label shares with `GET`, or
/// the logo of the database it reaches.
fn sql_mark_sketch(mark: SqlMark) -> Element {
    rsx! {
        span { aria_hidden: "true", class: "flex h-8 items-center gap-1.5 rounded-sm bg-canvas px-2",
            match mark {
                SqlMark::Label => rsx! { span { class: "font-mono text-2xs {SQL_CLASS}", "{SQL_LABEL}" } },
                SqlMark::Logo => brand_glyph(Some(SKETCH_BRAND), ICON_SIZE, ""),
            }
            span { class: "h-1 w-12 rounded-full bg-line-strong" }
        }
    }
}

fn sql_mark_label(mark: SqlMark) -> &'static str {
    match mark {
        SqlMark::Label => "SQL label",
        SqlMark::Logo => "Database logo",
    }
}

fn sql_mark_detail(mark: SqlMark) -> &'static str {
    match mark {
        SqlMark::Label => "Reads like a verb",
        SqlMark::Logo => "Names the database",
    }
}

/// What each window style does to the panes, drawn rather than described: two panes on a frame,
/// or two panes meeting at a line.
fn window_style_sketch(style: WindowStyle) -> Element {
    match style {
        WindowStyle::Islands => rsx! {
            span { aria_hidden: "true", class: "flex h-12 gap-1 rounded-sm bg-canvas p-1",
                span { class: "w-1/3 rounded-xs bg-hover" }
                span { class: "flex-1 rounded-xs bg-hover" }
            }
        },
        WindowStyle::Classic => rsx! {
            span { aria_hidden: "true", class: "flex h-12 overflow-hidden rounded-sm bg-hover",
                span { class: "w-1/3 border-r border-line-strong" }
                span { class: "flex-1" }
            }
        },
    }
}

/// The window style sketch in the style the window has, with an alert where the card puts it, so
/// the two cards differ only where the alert sits.
fn alert_position_sketch(position: AlertPosition, style: WindowStyle) -> Element {
    let edge = match position {
        AlertPosition::BottomRight => CORNER_AT_BOTTOM,
        AlertPosition::TopRight => CORNER_AT_TOP,
    };
    rsx! {
        span { aria_hidden: "true", class: CORNER_SKETCH,
            {window_style_sketch(style)}
            span { class: "{CORNER_ALERT} {edge}" }
        }
    }
}

/// Three rows at half the height a density gives them, so the three cards compare at a glance.
fn density_sketch(density: Density) -> Element {
    let height = density.tokens().row * SKETCH_SCALE;
    rsx! {
        span { aria_hidden: "true", class: "flex flex-col overflow-hidden rounded-sm bg-canvas",
            for index in 0..SKETCH_ROWS {
                span {
                    key: "{index}",
                    class: if index == 0 { "flex items-center gap-1 bg-hover px-1.5" } else { "flex items-center gap-1 px-1.5" },
                    style: "height: {height}px",
                    span { class: "h-1 w-4 rounded-full bg-line-strong" }
                    span { class: "h-1 w-10 rounded-full bg-line" }
                }
            }
        }
    }
}

/// `Choice`: a radio card. The input is visually hidden but real, so the group gets the browser's
/// arrow keys and roving tab stop, and the ring shows only when the keyboard put focus there.
#[component]
fn Choice(
    id: String,
    group: &'static str,
    value: String,
    checked: bool,
    on_pick: EventHandler<()>,
    children: Element,
) -> Element {
    rsx! {
        label { id, class: format!("{CHOICE} {}", if checked { CHOICE_ON } else { CHOICE_OFF }),
            input {
                r#type: "radio",
                class: "sr-only",
                name: group,
                value,
                checked,
                onchange: move |_| on_pick.call(()),
            }
            {children}
        }
    }
}

fn window_style_detail(style: WindowStyle) -> &'static str {
    match style {
        WindowStyle::Islands => "Panes on a frame",
        WindowStyle::Classic => "Panes edge to edge",
    }
}

fn alert_position_label(position: AlertPosition) -> &'static str {
    match position {
        AlertPosition::BottomRight => "Bottom right",
        AlertPosition::TopRight => "Top right",
    }
}

fn alert_position_detail(position: AlertPosition) -> &'static str {
    match position {
        AlertPosition::BottomRight => "Over the response",
        AlertPosition::TopRight => "Under the request line",
    }
}

/// Uncontrolled while being typed, committed on blur: a family is not a preference until it is
/// finished, or "J", "Je", "Jet" would each repaint the app. The warning is live, though, because
/// a typo is what it exists to catch.
#[component]
fn FontField(
    id: &'static str,
    label: &'static str,
    family: Option<String>,
    suggestions: &'static [&'static str],
    on_commit: EventHandler<Option<String>>,
) -> Element {
    let mut draft = use_signal(|| family.clone().unwrap_or_default());
    let clean = sanitise_family(&draft());
    let missing = !clean.is_empty() && !is_font_available(&clean);
    let list = format!("{id}-faces");
    rsx! {
        Labelled { label, id, hint: missing.then(|| MISSING_FONT_HINT.to_owned()),
            input {
                id,
                class: format!("{FONT_FIELD} {}", if missing { "border-warn" } else { "border-line-strong" }),
                list: "{list}",
                spellcheck: "false",
                placeholder: "The shipped stack",
                value: "{draft}",
                oninput: move |event| draft.set(event.value()),
                onblur: move |_| {
                    let clean = sanitise_family(&draft.peek());
                    let next = (!clean.is_empty()).then_some(clean);
                    // Passing through the field is not a change, so it is not saved again.
                    if next != family {
                        on_commit.call(next);
                    }
                },
            }
            datalist { id: "{list}",
                for name in suggestions.iter() {
                    option { key: "{name}", value: *name }
                }
            }
        }
    }
}

fn title_case(name: &str) -> String {
    let mut letters = name.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default()
}
