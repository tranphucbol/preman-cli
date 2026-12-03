//! Why a proto in the method picker's "Not loaded" group gave no methods: the loader's message,
//! the line it stopped on with a caret under the column, and the three ways on from there - open
//! the file, show it in the file manager, compile again (record 085: failures say where).

use dioxus::prelude::*;

use crate::controls::{Tier, Variant, button_class};
use crate::model::palette::{ProtoFailure, RowAction};
use crate::open_file::use_line_editor;

const BLOCK_CLASS: &str = "rounded-sm border border-danger/30 bg-danger/10 px-2 py-1.5 select-text";
const MESSAGE_CLASS: &str = "font-mono text-xs break-words whitespace-pre-wrap text-danger";
const PLACE_CLASS: &str = "mt-1 font-mono text-2xs break-all text-ink-dim";
const DETAILS_CLASS: &str = "mt-1 font-mono text-2xs break-all whitespace-pre-wrap text-ink-dim";
/// `pre` keeps the expanded spaces, so the caret stays under its cell; a long line scrolls rather
/// than wraps, which would move the caret off it.
const EXCERPT_CLASS: &str = "mt-1.5 grid grid-cols-[auto_1fr] gap-x-2 overflow-x-auto font-mono text-2xs leading-snug";
const GUTTER_CLASS: &str = "text-right text-ink-faint select-none";
const KEYS_CLASS: &str = "ml-1.5 text-ink-faint";
const REVEAL_LABEL: &str = "Reveal";
const RETRY_LABEL: &str = "Retry";
const RETRYING_LABEL: &str = "Retrying…";

/// The active "Not loaded" row's failure, under the picker's rows. Its buttons keep the filter
/// focused, so the keys on them still work after a click.
#[component]
pub fn ProtoFailureView(failure: ProtoFailure, retrying: bool, on_action: EventHandler<RowAction>) -> Element {
    let neutral = button_class(Variant::Neutral, Some(Tier::Chrome));
    let quiet = button_class(Variant::Quiet, Some(Tier::Chrome));
    let line_editor = use_line_editor();
    let editor = line_editor.read().clone();
    let open_label = failure.open_label(editor.is_some());
    let open_hint = failure.open.as_ref().map(|open| open.hint(editor.as_deref()));
    rsx! {
        div { id: "method-picker-failure", class: BLOCK_CLASS,
            p { id: "method-picker-failure-message", class: MESSAGE_CLASS, "{failure.message}" }
            if let Some(place) = &failure.place {
                p { id: "method-picker-failure-place", class: PLACE_CLASS, "{place}" }
            }
            if let Some(excerpt) = &failure.excerpt {
                div { id: "method-picker-failure-excerpt", class: EXCERPT_CLASS,
                    pre { class: GUTTER_CLASS, "{excerpt.line}" }
                    pre { "data-excerpt": "text", class: "text-ink", "{excerpt.text}" }
                    if let Some(caret) = &excerpt.caret {
                        pre { class: GUTTER_CLASS }
                        pre { "data-excerpt": "caret", class: "text-danger", "{caret}" }
                    }
                }
            }
            for detail in failure.details.iter() {
                p { class: DETAILS_CLASS, "{detail}" }
            }
        }
        div { class: "flex flex-wrap items-center gap-2",
            if let Some(hint) = open_hint {
                ActionButton {
                    id: "method-picker-open-file",
                    class: neutral.clone(),
                    action: RowAction::Open,
                    disabled: false,
                    title: hint,
                    on_action,
                    "{open_label}"
                }
                ActionButton {
                    id: "method-picker-reveal-file",
                    class: quiet.clone(),
                    action: RowAction::Reveal,
                    disabled: false,
                    on_action,
                    "{REVEAL_LABEL}"
                }
            }
            ActionButton {
                id: "method-picker-retry",
                class: quiet,
                action: RowAction::Retry,
                disabled: retrying,
                on_action,
                if retrying { "{RETRYING_LABEL}" } else { "{RETRY_LABEL}" }
            }
        }
    }
}

#[component]
fn ActionButton(
    id: &'static str,
    class: String,
    action: RowAction,
    disabled: bool,
    #[props(into)] title: Option<String>,
    on_action: EventHandler<RowAction>,
    children: Element,
) -> Element {
    rsx! {
        button {
            id,
            r#type: "button",
            class,
            disabled,
            title,
            "data-action": format!("{action:?}").to_lowercase(),
            // Pressed, the filter would lose focus and with it the keys; the click still lands.
            onmousedown: move |event| event.prevent_default(),
            onclick: move |_| on_action.call(action),
            {children}
            span { class: KEYS_CLASS, "{action.keys()}" }
        }
    }
}
