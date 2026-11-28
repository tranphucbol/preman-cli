//! `panes/SettingsPane.tsx`: Appearance (theme, density, window style and fonts, each applied
//! the moment it changes), Protos (the shared proto root), Diagnostics and Resources.

use appearance::density::Density;
use appearance::fonts::{MONO_SUGGESTIONS, SANS_SUGGESTIONS};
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

const SEGMENT_ON: &str = "inline-flex h-control items-center rounded-sm bg-selected px-3 text-xs text-ink";
const SEGMENT_OFF: &str =
    "inline-flex h-control items-center rounded-sm px-3 text-xs text-ink-dim hover:bg-hover hover:text-ink";
const LABEL: &str = "text-2xs text-ink-dim";

/// `SETTINGS_TABS`. Which one shows is not remembered: Settings opens on Appearance.
const TABS: [(SettingsTab, &str); 4] = [
    (SettingsTab::Appearance, "Appearance"),
    (SettingsTab::Protos, "Protos"),
    (SettingsTab::Diagnostics, "Diagnostics"),
    (SettingsTab::Resources, "Resources"),
];
const PANE: &str = "min-h-0 flex-1 overflow-y-auto overscroll-contain p-gutter focus:outline-none";
const PROTO_ROOT_FIELD: &str = "h-control-lg w-full min-w-0 rounded-sm border border-line-strong bg-control px-2 font-mono text-2xs text-ink placeholder:text-ink-faint";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SettingsTab {
    Appearance,
    Protos,
    Diagnostics,
    Resources,
}

impl SettingsTab {
    fn id(self) -> &'static str {
        match self {
            Self::Appearance => "appearance",
            Self::Protos => "protos",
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
    // Unclaimed Escape only: the log's search claims its own.
    use_escape(on_dismiss);
    let current = tab();
    rsx! {
        div { id: "settings", class: "flex min-h-0 flex-1 flex-col", "data-tab": current.id(),
            div { class: "flex h-tab shrink-0 items-center gap-2 border-b border-line px-gutter",
                span { class: "text-xs font-medium text-ink", "Settings" }
                div { role: "tablist", aria_label: "Settings sections", class: "ml-2 flex items-center",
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
                div { class: "flex-1" }
                IconButton { id: "close-settings", label: "Close settings", onclick: move |_| on_dismiss.call(()),
                    {glyph(icons::CLOSE, ICON_SIZE, "")}
                }
            }
            div { class: PANE, role: "tabpanel", tabindex: "-1",
                div { class: "flex max-w-4xl flex-col gap-6",
                    match current {
                        SettingsTab::Appearance => rsx! { AppearanceSection {} },
                        SettingsTab::Protos => rsx! { ProtosSection {} },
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
            }
            div {
                Button { id: "settings-default-proto-root", variant: ButtonVariant::Neutral, disabled: current.configured.is_none(), onclick: move |_| commit(None), "Use the default" }
            }
        }
    }
}

const PROTOS_HINT: &str = "Where a declared proto path is resolved to a checkout on this machine.";

#[component]
fn AppearanceSection() -> Element {
    let store = use_context::<AppearanceStore>();
    let preferences = (store.preferences)();
    let change = move |edit: fn(&mut Preferences, String), value: String| {
        let mut next = (store.preferences)();
        edit(&mut next, value);
        store.commit(next);
    };

    rsx! {
            div { class: "flex flex-col gap-5",
                Field { label: "Theme",
                    select {
                        id: "theme-select",
                        class: FIELD,
                        value: "{preferences.theme().id}",
                        onchange: move |event| change(|next, id| next.theme_id = id, event.value()),
                        for (group , variant) in [("Dark", Variant::Dark), ("Light", Variant::Light)] {
                            optgroup { label: group,
                                for theme in themes().filter(move |theme| theme.variant == variant) {
                                    option { value: "{theme.id}", selected: theme.id == preferences.theme().id, "{theme.name}" }
                                }
                            }
                        }
                    }
                }
                Field { label: "Density",
                    div { class: "flex gap-1",
                        for density in Density::ALL {
                            button {
                                id: "density-{density.as_str()}",
                                r#type: "button",
                                class: if density == preferences.density { SEGMENT_ON } else { SEGMENT_OFF },
                                aria_pressed: density == preferences.density,
                                onclick: move |_| change(|next, name| next.density = Density::parse(&name), density.as_str().to_owned()),
                                "{title_case(density.as_str())}"
                            }
                        }
                    }
                }
                Field { label: "Window style",
                    div { class: "flex gap-1",
                        for style in WindowStyle::ALL {
                            button {
                                id: "window-style-{style.as_str()}",
                                r#type: "button",
                                class: if style == preferences.window_style { SEGMENT_ON } else { SEGMENT_OFF },
                                aria_pressed: style == preferences.window_style,
                                onclick: move |_| change(|next, name| next.window_style = WindowStyle::parse(&name), style.as_str().to_owned()),
                                "{title_case(style.as_str())}"
                            }
                        }
                    }
                }
                Field { label: "Editor font size",
                    input {
                        id: "editor-font-size",
                        class: "{FIELD} max-w-24",
                        r#type: "number",
                        min: MIN_EDITOR_FONT_PX,
                        max: MAX_EDITOR_FONT_PX,
                        step: 1,
                        value: preferences.editor_font_size,
                        onchange: move |event| change(
                            |next, text| {
                                if let Ok(px) = text.parse::<f64>() {
                                    next.editor_font_size = clamp_editor_font_size(px);
                                }
                            },
                            event.value(),
                        ),
                    }
                }
                FontField {
                    id: "font-mono",
                    label: "Monospace font",
                    family: preferences.font_mono.clone(),
                    suggestions: &MONO_SUGGESTIONS,
                    on_change: move |family: String| change(|next, family| next.font_mono = non_empty(family), family),
                }
                FontField {
                    id: "font-sans",
                    label: "Interface font",
                    family: preferences.font_sans.clone(),
                    suggestions: &SANS_SUGGESTIONS,
                    on_change: move |family: String| change(|next, family| next.font_sans = non_empty(family), family),
                }
            }
    }
}

#[component]
fn Field(label: &'static str, children: Element) -> Element {
    rsx! {
        label { class: "flex max-w-md flex-col gap-1.5",
            span { class: LABEL, "{label}" }
            {children}
        }
    }
}

#[component]
fn FontField(
    id: &'static str,
    label: &'static str,
    family: Option<String>,
    suggestions: &'static [&'static str],
    on_change: EventHandler<String>,
) -> Element {
    let value = family.clone().unwrap_or_default();
    let missing = !value.trim().is_empty() && !is_font_available(&value);
    rsx! {
        Field { label,
            input {
                id,
                class: FIELD,
                list: "{id}-suggestions",
                placeholder: "System default",
                value,
                onchange: move |event| on_change.call(event.value()),
            }
            datalist { id: "{id}-suggestions",
                for name in suggestions.iter() {
                    option { value: *name }
                }
            }
            if missing {
                span { class: "text-2xs text-warn", "Not installed here; the default stands in." }
            }
        }
    }
}

fn non_empty(family: String) -> Option<String> {
    if family.trim().is_empty() { None } else { Some(family) }
}

fn title_case(name: &str) -> String {
    let mut letters = name.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default()
}
