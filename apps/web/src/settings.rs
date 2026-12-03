//! `panes/SettingsPane.tsx`: Appearance (window style, density, type and theme, each applied the
//! moment it changes), Protos (the shared proto root), MCP (record 092; no TypeScript original),
//! History (no TypeScript original either), Diagnostics and Resources.

use appearance::density::Density;
use appearance::fonts::{MONO_SUGGESTIONS, SANS_SUGGESTIONS, sanitise_family};
use appearance::islands::WindowStyle;
use appearance::preferences::{MAX_EDITOR_FONT_PX, MIN_EDITOR_FONT_PX, Preferences, clamp_editor_font_size};
use appearance::theme::Variant;
use appearance::themes::themes;
use dioxus::prelude::*;

use crate::bridge;
use crate::controls::{Button, IconButton, Labelled, TabTrigger, Variant as ButtonVariant};
use crate::diagnostics_pane::{DiagnosticsSection, ResourcesSection, Section};
use crate::icons::{self, ICON_SIZE, glyph};
use crate::session::SessionStore;
use crate::shell::{AppearanceStore, FIELD};
use crate::style::is_font_available;
use crate::variables_pane::use_escape;
use crate::workspace::WorkspaceStore;

/// `SETTINGS_TABS`. Which one shows is not remembered: Settings opens on Appearance.
const TABS: [(SettingsTab, &str); 6] = [
    (SettingsTab::Appearance, "Appearance"),
    (SettingsTab::Protos, "Protos"),
    (SettingsTab::Mcp, "MCP"),
    (SettingsTab::History, "History"),
    (SettingsTab::Diagnostics, "Diagnostics"),
    (SettingsTab::Resources, "Resources"),
];
const PANE: &str = "min-h-0 flex-1 overflow-y-auto overscroll-contain p-gutter focus:outline-none";
const PROTO_ROOT_FIELD: &str = "h-control-lg w-full min-w-0 rounded-sm border border-line-strong bg-control px-2 font-mono text-2xs text-ink placeholder:text-ink-faint";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SettingsTab {
    Appearance,
    Protos,
    Mcp,
    History,
    Diagnostics,
    Resources,
}

impl SettingsTab {
    fn id(self) -> &'static str {
        match self {
            Self::Appearance => "appearance",
            Self::Protos => "protos",
            Self::Mcp => "mcp",
            Self::History => "history",
            Self::Diagnostics => "diagnostics",
            Self::Resources => "resources",
        }
    }
}

#[component]
pub fn SettingsPane(on_dismiss: EventHandler<()>) -> Element {
    let session = use_context::<SessionStore>();
    let mut tab = use_signal(|| SettingsTab::Appearance);
    // Also while open: the menu item moves an open pane to Updates too.
    use_effect(move || {
        let mut on_updates = session.settings_on_updates;
        if on_updates() {
            on_updates.set(false);
            tab.set(SettingsTab::Diagnostics);
        }
    });
    use_effect(move || {
        let mut on_history = session.settings_on_history;
        if on_history() {
            on_history.set(false);
            tab.set(SettingsTab::History);
        }
    });
    // Unclaimed Escape only: the log's search claims its own.
    use_escape(on_dismiss);
    let current = tab();
    rsx! {
        div { id: "settings", class: "flex min-h-0 flex-1 flex-col", "data-tab": current.id(),
            div { class: "flex h-tab shrink-0 items-center gap-2 border-b border-line px-gutter",
                span { class: "text-xs font-medium text-ink", "Settings" }
                div { class: "flex-1" }
                IconButton { id: "close-settings", label: "Close settings", onclick: move |_| on_dismiss.call(()),
                    {glyph(icons::CLOSE, ICON_SIZE, "")}
                }
            }
            div { role: "tablist", aria_label: "Settings sections", class: "flex shrink-0 items-center border-b border-line px-gutter",
                for (each , label) in TABS {
                    TabTrigger {
                        key: "{each.id()}",
                        id: format!("settings-tab-{}", each.id()),
                        label,
                        active: each == current,
                        onclick: move |_| tab.set(each),
                    }
                }
            }
            div { class: PANE, role: "tabpanel", tabindex: "-1",
                div { class: "flex max-w-4xl flex-col gap-6",
                    match current {
                        SettingsTab::Appearance => rsx! { AppearanceSection {} },
                        SettingsTab::Protos => rsx! { ProtosSection {} },
                        SettingsTab::Mcp => rsx! { crate::mcp_pane::McpSection {} },
                        SettingsTab::History => rsx! { crate::history_settings::HistorySettingsSection {} },
                        // Above Diagnostics, as in Electron: both answer "which build is this".
                        SettingsTab::Diagnostics => rsx! {
                            crate::update::UpdatesSection {}
                            DiagnosticsSection {}
                        },
                        SettingsTab::Resources => rsx! { ResourcesSection {} },
                    }
                }
            }
        }
    }
}

#[component]
fn ProtosSection() -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let mut root = use_resource(|| async { bridge::shared_proto_root().await.ok() });
    let current = root.read().clone().flatten();
    let Some(current) = current else {
        return rsx! {
            Section { title: "Protos", hint: PROTOS_HINT }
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
                    root.restart();
                    // Bound first: a peek guard held across the await meets the catalog's write.
                    let open = workspace.root.peek().clone();
                    if let Some(open) = open
                        && let Err(error) = bridge::open_workspace(&open).await
                    {
                        session.fail(error);
                    }
                }
                Err(error) => session.fail(error),
            }
        });
    };
    rsx! {
        Section { title: "Protos", hint: PROTOS_HINT,
            Labelled {
                label: "Shared proto root",
                id: "settings-shared-proto-root",
                hint: "Workspaces always record the default. Overriding it only moves where this machine looks, and re-opens the workspace.".to_owned(),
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
                        onblur: move |event| {
                            let typed = crate::dom::event_value(&event).unwrap_or_default();
                            let next = Some(typed.trim().to_owned()).filter(|typed| !typed.is_empty());
                            commit(next);
                        },
                    }
                }
                // Beside the field it resets and in its content tier, so the two line up.
                Button { id: "settings-default-proto-root", variant: ButtonVariant::Neutral, disabled: current.configured.is_none(), onclick: move |_| commit(None), "Use the default" }
                }
            }
        }
    }
}

const PROTOS_HINT: &str = "Where a declared proto path is resolved to a checkout on this machine.";

/// `Choice`'s radio groups: one name each, so the arrow keys move within a group and Tab leaves it.
const THEME_GROUP: &str = "preman-theme";
const DENSITY_GROUP: &str = "preman-density";
const WINDOW_STYLE_GROUP: &str = "preman-window-style";
const CHOICE: &str = "flex cursor-default flex-col gap-2 rounded-md border p-2 select-none has-[:focus-visible]:ring-1 has-[:focus-visible]:ring-accent";
const CHOICE_ON: &str = "border-accent bg-selected";
const CHOICE_OFF: &str = "border-line-strong bg-control hover:bg-hover";
/// The tokens a theme card previews, in `SWATCHES` order: the two surfaces, the accent, and every
/// method colour, so two palettes that share a background still look different here.
const SWATCHES: [&str; 9] = [
    "canvas",
    "panel",
    "accent",
    "method-get",
    "method-post",
    "method-put",
    "method-patch",
    "method-delete",
    "method-grpc",
];
const FONT_FIELD: &str =
    "h-control-lg w-full min-w-0 rounded-sm border bg-control px-2 text-xs text-ink placeholder:text-ink-faint";
const MISSING_FONT_HINT: &str = "Not installed on this machine — the shipped stack is being used instead.";

#[component]
fn AppearanceSection() -> Element {
    let store = use_context::<AppearanceStore>();
    let preferences = (store.preferences)();
    let change = move |edit: &dyn Fn(&mut Preferences)| {
        let mut next = (store.preferences)();
        edit(&mut next);
        store.commit(next);
    };
    let current_theme = preferences.theme().id.clone();

    rsx! {
        Section { title: "Window style", hint: "Whether the panes sit as rounded islands on a frame, or meet edge to edge.",
            div { role: "radiogroup", aria_label: "Window style", class: "grid grid-cols-3 gap-2",
                for style in WindowStyle::ALL {
                    Choice {
                        key: "{style.as_str()}",
                        id: format!("window-style-{}", style.as_str()),
                        group: WINDOW_STYLE_GROUP,
                        value: style.as_str().to_owned(),
                        checked: style == preferences.window_style,
                        on_pick: move |()| change(&|next| next.window_style = style),
                        span { class: "text-xs text-ink", "{title_case(style.as_str())}" }
                        span { class: "text-2xs text-ink-faint", "{window_style_detail(style)}" }
                    }
                }
            }
        }
        Section { title: "Density", hint: "How tall a row, a control and a toolbar are, and the type that fits in them.",
            div { role: "radiogroup", aria_label: "Density", class: "grid grid-cols-3 gap-2",
                for density in Density::ALL {
                    Choice {
                        key: "{density.as_str()}",
                        id: format!("density-{}", density.as_str()),
                        group: DENSITY_GROUP,
                        value: density.as_str().to_owned(),
                        checked: density == preferences.density,
                        on_pick: move |()| change(&|next| next.density = density),
                        span { class: "text-xs text-ink", "{title_case(density.as_str())}" }
                        span { class: "font-mono text-2xs text-ink-faint", "{density.tokens().row}px row" }
                    }
                }
            }
        }
        Section { title: "Type", hint: "A family named here goes in front of the stack the app ships with, so a missing one still resolves.",
            div { class: "grid grid-cols-[repeat(auto-fit,minmax(15rem,1fr))] gap-4",
                FontField {
                    id: "settings-font-mono",
                    label: "Monospace",
                    family: preferences.font_mono.clone(),
                    suggestions: &MONO_SUGGESTIONS,
                    on_commit: move |family: Option<String>| change(&|next| next.font_mono = family.clone()),
                }
                FontField {
                    id: "settings-font-sans",
                    label: "Interface",
                    family: preferences.font_sans.clone(),
                    suggestions: &SANS_SUGGESTIONS,
                    on_commit: move |family: Option<String>| change(&|next| next.font_sans = family.clone()),
                }
                Labelled {
                    label: "Editor size",
                    id: "settings-editor-size",
                    hint: "The document only; the find bar follows the density.".to_owned(),
                    input {
                        id: "settings-editor-size",
                        class: FIELD,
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
                            }
                        },
                    }
                }
            }
        }
        Section { title: "Theme", hint: "Every palette here is contrast-audited. None of them follow the system.",
            div { role: "radiogroup", aria_label: "Theme", class: "grid grid-cols-[repeat(auto-fill,minmax(13rem,1fr))] gap-2",
                for theme in themes() {
                    Choice {
                        key: "{theme.id}",
                        id: format!("theme-{}", theme.id),
                        group: THEME_GROUP,
                        value: theme.id.to_string(),
                        checked: theme.id == current_theme,
                        on_pick: {
                            let id = theme.id.to_string();
                            move |()| change(&|next| next.theme_id = id.clone())
                        },
                        span { class: "flex min-w-0 items-baseline gap-1.5",
                            span { class: "truncate text-xs text-ink", "{theme.name}" }
                            span { class: "shrink-0 text-2xs text-ink-faint", "{variant_label(theme.variant)}" }
                        }
                        span { aria_hidden: "true", class: "flex gap-0.5 overflow-hidden rounded-xs",
                            for token in SWATCHES {
                                span { key: "{token}", class: "h-4 flex-1", style: "background-color: {theme.color(token).unwrap_or_default()}" }
                            }
                        }
                    }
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

fn variant_label(variant: Variant) -> &'static str {
    match variant {
        Variant::Dark => "Dark",
        Variant::Light => "Light",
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
                    on_commit.call((!clean.is_empty()).then_some(clean));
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
