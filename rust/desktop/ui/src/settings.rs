//! The appearance half of Settings: theme, density, window style and fonts, each applied the
//! moment it changes.

use appearance::density::Density;
use appearance::fonts::{MONO_SUGGESTIONS, SANS_SUGGESTIONS};
use appearance::islands::WindowStyle;
use appearance::preferences::{MAX_EDITOR_FONT_PX, MIN_EDITOR_FONT_PX, Preferences, clamp_editor_font_size};
use appearance::theme::Variant;
use appearance::themes::themes;
use dioxus::prelude::*;

use crate::shell::{AppearanceStore, BUTTON_QUIET, FIELD};
use crate::style::is_font_available;

const SEGMENT_ON: &str = "inline-flex h-control items-center rounded-sm bg-selected px-3 text-xs text-ink";
const SEGMENT_OFF: &str =
    "inline-flex h-control items-center rounded-sm px-3 text-xs text-ink-dim hover:bg-hover hover:text-ink";
const LABEL: &str = "text-2xs text-ink-dim";

#[component]
pub fn SettingsPane(on_dismiss: EventHandler<()>) -> Element {
    let store = use_context::<AppearanceStore>();
    let preferences = (store.preferences)();
    let change = move |edit: fn(&mut Preferences, String), value: String| {
        let mut next = (store.preferences)();
        edit(&mut next, value);
        store.commit(next);
    };

    rsx! {
        div { id: "settings", class: "flex min-h-0 flex-1 flex-col",
            div { class: "flex h-tab shrink-0 items-center gap-2 border-b border-line px-gutter",
                span { class: "text-xs font-medium text-ink", "Settings" }
                div { class: "flex-1" }
                button { id: "close-settings", class: BUTTON_QUIET, r#type: "button", onclick: move |_| on_dismiss.call(()), "Done" }
            }
            div { class: "flex min-h-0 flex-1 flex-col gap-5 overflow-y-auto p-gutter",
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
                crate::update::UpdatesSection {}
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
