//! `panes/KeyValueGrid.tsx`: a list of key-value pairs the reader grows and shrinks, or the same
//! list as text. The grid reports by index; the pane that owns the list turns that into edits.

use dioxus::prelude::*;

use crate::controls::{IconButton, Tone, cell_class, cell_metrics, cell_token_class};
use crate::dom;
use crate::icons::{self, ICON_SIZE, glyph};
use crate::model::request::{Pair, PairEntry, pairs_to_text, text_to_pairs};
use crate::model::suggest::{Offer, header_names_besides, value_offer};
use crate::suggest::use_input_suggest;
use crate::token_box::{ClickedToken, TokenBox, TokenOverlay, clicked_token, follow};

const COMMIT_DEBOUNCE_MS: u32 = 150;
pub const GRID_TEMPLATE: &str = "grid-template-columns: 1.75rem minmax(8rem, 1fr) minmax(10rem, 2fr) 1.75rem";
const TOKEN_CELL_CLASS: &str = "relative block w-full min-w-0 focus-within:bg-control";
/// Holds a cell and the list beside it in the one grid column.
const LIST_CELL_CLASS: &str = "block w-full min-w-0";
pub const HEADER_CELL: &str = "px-2 text-2xs font-medium tracking-wide text-ink-faint uppercase";

/// "1 header", "2 headers", "2 metadata entries": the count at the head of a pair list.
pub fn counted(count: usize, noun: &str) -> String {
    if count == 1 {
        return format!("{count} {noun}");
    }
    match noun.strip_suffix('y') {
        Some(stem) if !stem.ends_with(['a', 'e', 'i', 'o', 'u']) => format!("{count} {stem}ies"),
        _ => format!("{count} {noun}s"),
    }
}

#[component]
pub fn KeyValueGrid(
    pairs: Vec<Pair>,
    noun: &'static str,
    /// Absent where a pair cannot be switched off; the checkbox column stays, empty.
    #[props(default)]
    toggles: bool,
    /// An HTTP request's headers: the key cells list header names and a known header's value
    /// cell its usual values (record 121).
    #[props(default)]
    headers: bool,
    /// Drawn at the start of the header bar: the Params sub-tab's Edit | Preview switch.
    #[props(default)]
    lead: Option<Element>,
    on_toggle: EventHandler<(usize, bool)>,
    on_key: EventHandler<(usize, String)>,
    on_value: EventHandler<(usize, String)>,
    on_remove: EventHandler<usize>,
    on_add: EventHandler<String>,
    on_bulk: EventHandler<Vec<PairEntry>>,
) -> Element {
    let mut bulk = use_signal(|| false);
    // One box for the whole grid: only one cell can be clicked at a time.
    let mut clicked = use_signal(|| None::<ClickedToken>);
    let count = counted(pairs.len(), noun);
    let keys: Vec<&str> = pairs.iter().map(|pair| pair.key.as_str()).collect();
    rsx! {
        div { class: "flex min-h-0 flex-1 flex-col",
            div { class: "flex h-tab shrink-0 items-center gap-2 border-b border-line px-gutter",
                {lead}
                span { class: "text-2xs text-ink-dim", "{count}" }
                div { class: "ml-auto",
                    IconButton {
                        label: if bulk() { "Back to the grid" } else { "Edit as text" },
                        active: bulk(),
                        onclick: move |_| bulk.toggle(),
                        {glyph(icons::FILTER, ICON_SIZE, "")}
                    }
                }
            }
            if bulk() {
                div { class: "flex min-h-0 flex-1 flex-col",
                    textarea {
                        class: "min-h-0 flex-1 resize-none bg-transparent p-gutter font-mono text-xs text-ink placeholder:text-ink-faint focus:outline-none",
                        spellcheck: "false",
                        placeholder: "One {noun} per line, as key: value. Prefix a line with // to disable it.",
                        initial_value: pairs_to_text(&pairs),
                        onblur: move |event: FocusEvent| {
                            if let Some(text) = dom::event_value(&event) {
                                on_bulk.call(text_to_pairs(&text));
                            }
                        },
                    }
                    p { class: "shrink-0 border-t border-line px-gutter py-1.5 text-2xs text-ink-faint",
                        "Parsed when you click away."
                    }
                }
            } else {
                div { class: "min-h-0 flex-1 overflow-auto",
                    div { class: "grid h-row items-center border-b border-line", style: GRID_TEMPLATE, role: "row",
                        span {}
                        span { class: HEADER_CELL, "Key" }
                        span { class: HEADER_CELL, "Value" }
                        span {}
                    }
                    for (at , pair) in pairs.iter().enumerate() {
                        div {
                            key: "{pair.at:?}",
                            class: "group grid items-center border-b border-line hover:bg-hover",
                            style: GRID_TEMPLATE,
                            role: "row",
                            div { class: "flex h-row items-center justify-center",
                                if toggles {
                                    input {
                                        r#type: "checkbox",
                                        class: "size-3 accent-accent",
                                        checked: !pair.disabled,
                                        "aria-label": if pair.key.is_empty() { format!("Include this {noun}") } else { format!("Include {}", pair.key) },
                                        onchange: move |event| on_toggle.call((at, !event.checked())),
                                    }
                                }
                            }
                            DebouncedCell {
                                value: pair.key.clone(),
                                label: format!("{noun} key"),
                                tone: if pair.disabled { Tone::Struck } else { Tone::Normal },
                                offer: headers.then(|| header_names_besides(&keys, Some(at))),
                                on_commit: move |text| on_key.call((at, text)),
                            }
                            DebouncedCell {
                                value: pair.value.clone(),
                                label: format!("{noun} value"),
                                tone: if pair.disabled { Tone::Struck } else { Tone::Normal },
                                // Core interpolates a pair's value and never its key.
                                on_token: move |token| clicked.set(Some(token)),
                                offer: Some(value_offer(headers, &pair.key)),
                                on_commit: move |text| on_value.call((at, text)),
                            }
                            div { class: "flex h-row items-center justify-center opacity-0 group-hover:opacity-100 focus-within:opacity-100",
                                IconButton {
                                    label: if pair.key.is_empty() { format!("Remove {noun}") } else { format!("Remove {}", pair.key) },
                                    onclick: move |_| on_remove.call(at),
                                    {glyph(icons::DELETE, ICON_SIZE, "")}
                                }
                            }
                        }
                    }
                    AddRow { noun, offer: headers.then(|| header_names_besides(&keys, None)), on_add }
                    for token in clicked().into_iter() {
                        TokenBox {
                            key: "{token.name}",
                            clicked: token.clone(),
                            on_dismiss: move |()| clicked.set(None),
                        }
                    }
                }
            }
        }
    }
}

/// A cell that commits as the reader pauses and again on blur. While it has focus it shows what
/// was typed, so its own commit coming back as `value` does not move the caret.
#[component]
fn DebouncedCell(
    value: String,
    label: String,
    tone: Tone,
    /// Absent on the key column; present, the cell paints its `{{token}}`s and reports a click.
    #[props(default)]
    on_token: Option<EventHandler<ClickedToken>>,
    /// What the cell's list offers; absent, it has none.
    #[props(default)]
    offer: Option<Offer>,
    on_commit: EventHandler<String>,
) -> Element {
    let mut draft = use_signal(|| None::<String>);
    let mut typed = use_signal(|| 0_u32);
    let mut element = use_signal(|| None::<web_sys::HtmlInputElement>);
    let shown = draft().unwrap_or_else(|| value.clone());
    let flush = move |committed: &str| {
        let text = draft.peek().clone();
        if let Some(text) = text.filter(|text| text != committed) {
            on_commit.call(text);
        }
    };
    // What typing does and an accept from the list does too.
    let typed_text = use_callback({
        let committed = value.clone();
        move |text: String| {
            draft.set(Some(text));
            if let Some(input) = element.peek().as_ref() {
                follow(input);
            }
            typed += 1;
            let mine = typed();
            let committed = committed.clone();
            spawn(async move {
                dom::sleep(COMMIT_DEBOUNCE_MS).await;
                if typed() == mine {
                    flush(&committed);
                }
            });
        }
    });
    let listing = offer.is_some();
    let list = use_input_suggest(offer.unwrap_or_default(), typed_text);
    let rows = if listing { list.rows() } else { Vec::new() };
    let aria = list.aria(listing, &rows);
    let input = rsx! {
        input {
            class: if on_token.is_some() { cell_token_class(true, tone) } else { cell_class(true, tone) },
            r#type: "text",
            spellcheck: "false",
            autocomplete: "off",
            "aria-label": "{label}",
            role: aria.role,
            "aria-autocomplete": aria.autocomplete,
            "aria-expanded": aria.expanded,
            "aria-controls": aria.controls,
            "aria-activedescendant": aria.active,
            value: "{shown}",
            onmounted: move |event| {
                element.set(
                    dom::element_of(&event.data()).and_then(|element| wasm_bindgen::JsCast::dyn_into(element).ok()),
                );
            },
            onscroll: move |_| {
                if let Some(input) = element.peek().as_ref() {
                    follow(input);
                }
            },
            onmouseup: move |_| {
                if let Some(report) = on_token
                    && let Some(token) = element.peek().as_ref().and_then(clicked_token)
                {
                    report.call(token);
                }
            },
            oninput: move |event| {
                typed_text.call(event.value());
                if listing && let Some(input) = element.peek().as_ref() {
                    list.on_input(input);
                }
            },
            onkeydown: move |event: KeyboardEvent| {
                if listing && let Some(input) = element.peek().as_ref() {
                    list.on_keydown(&event, input);
                }
            },
            onkeyup: move |_| {
                if listing && let Some(input) = element.peek().as_ref() {
                    list.on_keyup(input);
                }
            },
            onfocus: move |_| {
                if listing && let Some(input) = element.peek().as_ref() {
                    list.on_focus(input);
                }
            },
            onblur: move |_| {
                list.close();
                typed += 1;
                flush(&value);
                draft.set(None);
            },
        }
    };
    if on_token.is_none() && !listing {
        return input;
    }
    rsx! {
        span { class: if on_token.is_some() { TOKEN_CELL_CLASS } else { LIST_CELL_CLASS },
            if on_token.is_some() {
                TokenOverlay { value: shown.clone(), class: cell_metrics(true) }
            }
            {input}
            {list.render(rows, element())}
        }
    }
}

#[component]
fn AddRow(
    noun: &'static str,
    /// The header names a new header's key may take.
    #[props(default)]
    offer: Option<Offer>,
    on_add: EventHandler<String>,
) -> Element {
    let mut generation = use_signal(|| 0_u32);
    let mut element = use_signal(|| None::<web_sys::HtmlInputElement>);
    let listing = offer.is_some();
    // The name is in the input once accepted; Enter or leaving adds it, as with a typed one.
    let list = use_input_suggest(offer.unwrap_or_default(), use_callback(|_: String| {}));
    let rows = if listing { list.rows() } else { Vec::new() };
    let aria = list.aria(listing, &rows);
    let mut submit = move |text: Option<String>| {
        let key = text.unwrap_or_default().trim().to_owned();
        if !key.is_empty() {
            on_add.call(key);
            generation += 1;
        }
    };
    rsx! {
        div { class: "grid items-center", style: GRID_TEMPLATE,
            div { class: "flex h-row items-center justify-center text-glyph",
                {glyph(icons::ADD, ICON_SIZE, "")}
            }
            for key in std::iter::once(generation()) {
                input {
                    key: "{key}",
                    class: cell_class(true, Tone::Normal),
                    r#type: "text",
                    spellcheck: "false",
                    autocomplete: "off",
                    placeholder: "New {noun}",
                    "aria-label": "New {noun}",
                    role: aria.role,
                    "aria-autocomplete": aria.autocomplete,
                    "aria-expanded": aria.expanded,
                    "aria-controls": aria.controls.clone(),
                    "aria-activedescendant": aria.active.clone(),
                    onmounted: move |event| {
                        element.set(
                            dom::element_of(&event.data()).and_then(|element| wasm_bindgen::JsCast::dyn_into(element).ok()),
                        );
                    },
                    oninput: move |_| {
                        if listing && let Some(input) = element.peek().as_ref() {
                            list.on_input(input);
                        }
                    },
                    onkeydown: move |event: KeyboardEvent| {
                        if listing && let Some(input) = element.peek().as_ref() && list.on_keydown(&event, input) {
                            return;
                        }
                        if event.key() == Key::Enter {
                            dom::blur_active();
                        }
                    },
                    onkeyup: move |_| {
                        if listing && let Some(input) = element.peek().as_ref() {
                            list.on_keyup(input);
                        }
                    },
                    // Tab is not the list's (record 121): it leaves the input as it always did,
                    // adding what was typed, not the highlighted row.
                    onblur: move |event: FocusEvent| {
                        list.close();
                        submit(dom::event_value(&event));
                    },
                }
            }
            {list.render(rows, element())}
            span {}
            span {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::counted;

    #[test]
    fn given_a_noun_ending_in_a_consonant_and_y_when_counted_then_it_takes_ies() {
        assert_eq!(counted(2, "metadata entry"), "2 metadata entries");
        assert_eq!(counted(0, "metadata entry"), "0 metadata entries");
        assert_eq!(counted(1, "metadata entry"), "1 metadata entry");
    }

    #[test]
    fn given_any_other_noun_when_counted_then_it_takes_s() {
        assert_eq!(counted(3, "param"), "3 params");
        assert_eq!(counted(2, "key"), "2 keys");
        assert_eq!(counted(1, "header"), "1 header");
    }
}
