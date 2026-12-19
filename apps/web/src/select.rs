//! `Select` in `ui/Controls.tsx`: Radix's select, trigger and list both drawn by the app.
//!
//! It was a native `<select>` dressed as the trigger, which put the one moment the control does
//! its job - the open list - in the system's hands: a macOS menu with its own font, tick column
//! and highlight, overlaying the trigger instead of dropping below it (ADR-060). The list is now
//! Radix's popper list: under the trigger, at least as wide as it, the tick on the right, a command
//! row wearing an icon, and Radix's keyboard - arrows without wrapping, Home and End, typeahead,
//! Enter or Space to pick, Escape to close, focus back on the trigger. Like Radix's it closes when
//! the window blurs or resizes, and follows its trigger when a pane under it scrolls.

use dioxus::prelude::*;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};

use crate::controls::Tier;
use crate::dom;
use crate::icons::{self, ICON_SIZE, glyph};
use crate::popover::{self, Align, Anchor, PROBE_CLASS, Rect, SELECT_PADDING_PX};

/// The trigger's resting classes, Radix's states included.
const TRIGGER: &str = "inline-flex cursor-default select-none items-center gap-1 rounded-sm border border-line-strong bg-control pr-1 pl-2 text-xs text-ink outline-none transition-[color,background-color,border-color] duration-(--duration-press) ease-out data-placeholder:text-ink-faint data-disabled:text-ink-faint";
/// `SELECT_CONTENT_CLASS` and `SELECT_VIEWPORT_CLASS` on one element: the width floor and the
/// height bound are written by the placement, as Radix writes its two custom properties.
const CONTENT: &str = "surface-enter fixed z-menu w-max overflow-y-auto rounded-popover border border-line-strong bg-panel p-1 shadow-popover outline-none";
const ITEM: &str = "flex h-control cursor-default select-none items-center gap-4 rounded-sm px-2 text-xs text-ink outline-none data-highlighted:bg-hover data-disabled:text-ink-faint";
const COMMAND: &str = "flex h-control cursor-default select-none items-center gap-2 rounded-sm px-2 text-xs text-ink outline-none data-highlighted:bg-hover";
const SEPARATOR: &str = "-mx-1 my-1 h-px bg-line";
const MONO: &str = "font-mono";
const DETAIL: &str = "pointer-events-none text-2xs text-ink-faint";
/// A list long enough to search: the filter field stays on top while the rows scroll under it.
const FILTER: &str = "sticky -top-1 z-1 -mx-1 -mt-1 mb-1 border-b border-line bg-panel p-1";
const FILTER_INPUT: &str = "h-control w-full min-w-0 rounded-sm border border-line-strong bg-control px-2 text-xs text-ink outline-none placeholder:text-ink-faint focus:border-accent";
/// A filtered list stays readable at a window's edge: long rows truncate rather than widen it.
const FILTERED: &str = "max-w-md";
const NO_MATCH: &str = "flex h-control items-center px-2 text-xs text-ink-faint";
const SWATCHES: &str = "ml-auto flex w-24 shrink-0 gap-px overflow-hidden rounded-xs";
const SWATCH: &str = "h-3 flex-1";
/// Radix's typeahead forgets what was typed after this long without a key.
const TYPEAHEAD_RESET_MS: f64 = 1000.0;

/// One row of a [`Select`]: a value with a label, or (with `icon`) a command row that does
/// something instead of being an answer - `SelectCommand`, which wears its icon and never a tick.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub value: String,
    pub label: String,
    pub class: &'static str,
    pub disabled: bool,
    pub icon: Option<&'static str>,
    /// A faint word after the label, on the trigger too: what tells two same-named rows apart.
    pub detail: Option<String>,
    /// Colours drawn at the row's end, so a row previews what picking it paints.
    pub swatches: Vec<String>,
    /// A mark before the label, on the trigger too: a database's logo.
    pub mark: Option<Element>,
    /// A faint mono word at the row's end, in the list only: what picking it sets besides.
    pub end: Option<String>,
}

impl Choice {
    pub fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            class: "",
            disabled: false,
            icon: None,
            detail: None,
            swatches: Vec::new(),
            mark: None,
            end: None,
        }
    }

    pub fn command(value: impl Into<String>, label: impl Into<String>, icon: &'static str) -> Self {
        Self {
            icon: Some(icon),
            ..Self::new(value, label)
        }
    }
}

/// The next row a key reaches from `from`: Radix's select moves through enabled rows and stops at
/// either end rather than wrapping.
fn step(choices: &[Choice], from: Option<usize>, forward: bool) -> Option<usize> {
    let enabled = |at: &usize| !choices[*at].disabled;
    match (from, forward) {
        (None, true) => (0..choices.len()).find(enabled),
        (None, false) => (0..choices.len()).rev().find(enabled),
        (Some(at), true) => (at + 1..choices.len()).find(enabled).or(Some(at)),
        (Some(at), false) => (0..at).rev().find(enabled).or(Some(at)),
    }
}

fn first(choices: &[Choice], last: bool) -> Option<usize> {
    step(choices, None, !last)
}

/// Radix's `getNextMatch`: the first enabled row after `from`, wrapping, whose label starts with
/// what was typed. A run of one repeated letter cycles through the rows starting with it.
fn next_match(choices: &[Choice], typed: &str, from: Option<usize>) -> Option<usize> {
    let typed = typed.to_lowercase();
    let repeated = typed
        .chars()
        .next()
        .filter(|first| typed.chars().all(|each| each == *first));
    let search = repeated.map_or(typed.clone(), String::from);
    let start = from.map_or(0, |at| at + 1);
    let len = choices.len();
    (0..len)
        .map(|offset| (start + offset) % len)
        .filter(|at| !(repeated.is_some() && Some(*at) == from))
        .find(|at| !choices[*at].disabled && choices[*at].label.to_lowercase().starts_with(&search))
}

/// Whether a row answers a filter: every word typed appears in its label or its detail, in any
/// order and any case, so `login admin` finds `Login` under `admin`.
fn matches(choice: &Choice, filter: &str) -> bool {
    let text = format!("{} {}", choice.label, choice.detail.as_deref().unwrap_or_default()).to_lowercase();
    filter.to_lowercase().split_whitespace().all(|word| text.contains(word))
}

/// The next shown row a key reaches from `from`, as [`step`] does over the rows a filter keeps.
fn step_shown(choices: &[Choice], shown: &[usize], from: Option<usize>, forward: bool) -> Option<usize> {
    let kept: Vec<Choice> = shown.iter().map(|at| choices[*at].clone()).collect();
    let from = from.and_then(|from| shown.iter().position(|at| *at == from));
    step(&kept, from, forward).map(|at| shown[at])
}

/// What a typed key adds to the typeahead: one printable character, unmodified.
fn typed_character(event: &KeyboardEvent) -> Option<String> {
    let modifiers = event.modifiers();
    if modifiers.ctrl() || modifiers.meta() || modifiers.alt() {
        return None;
    }
    match event.key() {
        Key::Character(text) if text.chars().count() == 1 => Some(text),
        _ => None,
    }
}

/// The typeahead's buffer and when it last grew.
#[derive(Clone, Default)]
struct Typeahead {
    typed: String,
    at: f64,
}

impl Typeahead {
    fn push(&mut self, character: &str, now: f64) -> String {
        if now - self.at > TYPEAHEAD_RESET_MS {
            self.typed.clear();
        }
        self.typed.push_str(character);
        self.at = now;
        self.typed.clone()
    }

    fn active(&self, now: f64) -> bool {
        !self.typed.is_empty() && now - self.at <= TYPEAHEAD_RESET_MS
    }
}

/// How an open list came to close.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dismissal {
    Escape,
    /// A press anywhere outside the list.
    Outside,
    /// `SelectContentImpl` closes on the window's `blur` and `resize`.
    WindowBlur,
    WindowResize,
}

/// Whether the trigger takes the focus back. Radix's `FocusScope` hands it back on every close
/// (`onCloseAutoFocus` focuses the trigger and Electron passes no handler of its own), and the
/// Electron app was measured doing so after a click outside, a window blur and a resize too.
fn refocuses_trigger(dismissal: Dismissal) -> bool {
    match dismissal {
        Dismissal::Escape | Dismissal::Outside | Dismissal::WindowBlur | Dismissal::WindowResize => true,
    }
}

/// Closes the list when the window loses focus or changes size, as `SelectContentImpl` does:
/// the place it was put no longer means anything after either.
fn use_window_dismiss(on_dismiss: EventHandler<Dismissal>) {
    let listeners = use_hook(|| {
        let blur = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| on_dismiss.call(Dismissal::WindowBlur));
        let resize = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| on_dismiss.call(Dismissal::WindowResize));
        if let Some(window) = web_sys::window() {
            let _ = window.add_event_listener_with_callback("blur", blur.as_ref().unchecked_ref());
            let _ = window.add_event_listener_with_callback("resize", resize.as_ref().unchecked_ref());
        }
        std::rc::Rc::new((blur, resize))
    });
    use_drop(move || {
        if let Some(window) = web_sys::window() {
            let _ = window.remove_event_listener_with_callback("blur", listeners.0.as_ref().unchecked_ref());
            let _ = window.remove_event_listener_with_callback("resize", listeners.1.as_ref().unchecked_ref());
        }
    });
}

fn focus(element: Option<&web_sys::Element>) {
    if let Some(element) = element.and_then(|element| element.dyn_ref::<web_sys::HtmlElement>()) {
        let _ = element.focus();
    }
}

/// `scrollIntoView({ block: "nearest" })` on the row the highlight moved to.
fn reveal(list: &web_sys::Element, at: usize) {
    let Ok(Some(row)) = list.query_selector(&format!("[data-index=\"{at}\"]")) else {
        return;
    };
    let options = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&options, &JsValue::from_str("block"), &JsValue::from_str("nearest"));
    if let Ok(method) = js_sys::Reflect::get(&row, &JsValue::from_str("scrollIntoView"))
        && let Ok(method) = method.dyn_into::<js_sys::Function>()
    {
        let _ = method.call1(&row, &options);
    }
}

#[component]
pub fn Select(
    value: String,
    choices: Vec<Choice>,
    label: String,
    #[props(default)] id: Option<String>,
    #[props(default = Tier::Content)] tier: Tier,
    #[props(default)] mono: bool,
    /// `full`: as wide as its container, where a trigger is otherwise as wide as its value.
    #[props(default)]
    full: bool,
    /// Items after this index sit below a separator: `SelectSeparator`.
    #[props(default)]
    separator_before: Option<usize>,
    /// `filter`: the open list starts with a field that narrows it, for lists too long to scan.
    #[props(default)]
    filter: bool,
    /// What the trigger shows while no row is chosen.
    #[props(default)]
    placeholder: Option<Element>,
    on_change: EventHandler<String>,
) -> Element {
    let mut trigger = use_signal(|| None::<web_sys::Element>);
    let mut open = use_signal(|| None::<Rect>);
    let mut typeahead = use_signal(Typeahead::default);
    let chosen = choices.iter().position(|choice| choice.value == value);
    let shown = chosen.map(|at| choices[at].clone());
    let mono_class = if mono { MONO } else { "" };
    let width = if full { "w-full" } else { "w-fit" };
    let grow = if full { "flex-1" } else { "" };
    let expanded = open.read().is_some();
    let list_id = id.as_ref().map(|id| format!("{id}-list"));

    let mut show = move || {
        if let Some(element) = trigger.peek().as_ref() {
            open.set(Some(Rect::of(element)));
        }
    };
    let pick = {
        let value = value.clone();
        move |next: String| {
            open.set(None);
            focus(trigger.peek().as_ref());
            if next != value {
                on_change.call(next);
            }
        }
    };
    let typed_choices = choices.clone();
    let typed_value = value.clone();

    rsx! {
        button {
            r#type: "button",
            role: "combobox",
            id,
            class: "{TRIGGER} {tier.class()} {mono_class} {width}",
            "aria-label": "{label}",
            "aria-expanded": "{expanded}",
            "aria-haspopup": "listbox",
            "aria-controls": if expanded { list_id.clone() } else { None },
            "aria-autocomplete": "none",
            "data-state": if expanded { "open" } else { "closed" },
            // What a spec or a form reads, as a `<select>`'s value was.
            value: "{value}",
            onmounted: move |event| trigger.set(dom::element_of(&event.data())),
            // Radix opens on the press for a mouse, not on the release.
            onpointerdown: move |event| {
                let mouse = event
                    .data()
                    .downcast::<web_sys::PointerEvent>()
                    .is_some_and(|native| native.pointer_type() == "mouse" && native.button() == 0);
                if mouse && open.peek().is_none() {
                    event.prevent_default();
                    show();
                }
            },
            onclick: move |_| {
                if open.peek().is_none() {
                    show();
                }
            },
            onkeydown: move |event| {
                match event.key() {
                    Key::Enter | Key::ArrowDown | Key::ArrowUp => {
                        event.prevent_default();
                        show();
                    }
                    _ => {
                        let Some(character) = typed_character(&event) else {
                            return;
                        };
                        let now = dom::now();
                        let typing = typeahead.peek().active(now);
                        if character == " " && !typing {
                            event.prevent_default();
                            show();
                            return;
                        }
                        // Typing on the closed trigger picks the match outright, as Radix's does.
                        let typed = typeahead.write().push(&character, now);
                        let from = typed_choices.iter().position(|choice| choice.value == typed_value);
                        if let Some(at) = next_match(&typed_choices, &typed, from) {
                            event.prevent_default();
                            if typed_choices[at].icon.is_none() && typed_choices[at].value != typed_value {
                                on_change.call(typed_choices[at].value.clone());
                            }
                        }
                    }
                }
            },
            // A full-width trigger keeps the chevron at its end, where the list's tick and
            // swatches sit, rather than straight after a short value.
            if shown.is_none() && let Some(placeholder) = placeholder {
                span { class: "pointer-events-none flex min-w-0 items-center gap-1.5 text-ink-faint {grow}", {placeholder} }
            }
            if let Some(mark) = shown.as_ref().and_then(|choice| choice.mark.clone()) {
                span { class: "pointer-events-none flex shrink-0 items-center", {mark} }
            }
            span { class: "pointer-events-none flex min-w-0 items-baseline gap-1.5 {grow}",
                span { class: "truncate {shown.as_ref().map_or(\"\", |choice| choice.class)}",
                    {shown.as_ref().map(|choice| choice.label.clone()).unwrap_or_default()}
                }
                if let Some(detail) = shown.as_ref().and_then(|choice| choice.detail.clone()) {
                    span { class: "{DETAIL} truncate", {detail} }
                }
            }
            if let Some(choice) = shown.as_ref().filter(|choice| !choice.swatches.is_empty()) {
                span { aria_hidden: "true", class: "{SWATCHES} mr-1",
                    for (index , colour) in choice.swatches.iter().enumerate() {
                        span { key: "{index}", class: SWATCH, style: "background-color: {colour}" }
                    }
                }
            }
            {glyph(icons::PICKER, ICON_SIZE, "shrink-0 text-glyph")}
        }
        // A list, so each opening mounts afresh: placed, focused and highlighted anew.
        for rect in open() {
            SelectList {
                key: "{rect.left}-{rect.top}",
                id: list_id.clone(),
                rect,
                trigger: trigger.peek().clone(),
                choices: choices.clone(),
                chosen,
                separator_before,
                mono,
                filter,
                label: label.clone(),
                on_pick: pick.clone(),
                on_dismiss: move |dismissal| {
                    open.set(None);
                    if refocuses_trigger(dismissal) {
                        focus(trigger.peek().as_ref());
                    }
                },
            }
        }
    }
}

#[component]
fn SelectList(
    id: Option<String>,
    rect: Rect,
    trigger: Option<web_sys::Element>,
    choices: Vec<Choice>,
    chosen: Option<usize>,
    separator_before: Option<usize>,
    mono: bool,
    filter: bool,
    label: String,
    on_pick: EventHandler<String>,
    on_dismiss: EventHandler<Dismissal>,
) -> Element {
    use_window_dismiss(on_dismiss);
    // Opening lands on the row you are on, as Radix focuses the selected item.
    let mut highlighted = use_signal(|| chosen.filter(|at| !choices[*at].disabled));
    let mut typeahead = use_signal(Typeahead::default);
    let mut list = use_signal(|| None::<web_sys::Element>);
    let following = use_hook(popover::Following::default);
    let anchor = Anchor::below(rect, Align::Start);
    let mut query = use_signal(String::new);
    let mono_class = if mono { MONO } else { "" };
    let width_class = if filter { FILTERED } else { "" };
    let shown: Vec<usize> = (0..choices.len())
        .filter(|at| !filter || matches(&choices[*at], &query.read()))
        .collect();
    let key_choices = choices.clone();
    let key_shown = shown.clone();
    let filter_choices = choices.clone();
    let mut move_to = move |at: Option<usize>| {
        highlighted.set(at);
        if let (Some(at), Some(list)) = (at, list.peek().as_ref()) {
            reveal(list, at);
        }
    };

    rsx! {
        div {
            class: "fixed inset-0 z-menu",
            onpointerdown: move |event| {
                event.prevent_default();
                on_dismiss.call(Dismissal::Outside);
            },
            oncontextmenu: move |event| {
                event.prevent_default();
                on_dismiss.call(Dismissal::Outside);
            },
        }
        div { class: PROBE_CLASS, "aria-hidden": "true" }
        div {
            id,
            class: "{CONTENT} {mono_class} {width_class}",
            role: "listbox",
            tabindex: "-1",
            "data-state": "open",
            style: "left: {rect.left}px; top: {rect.top + rect.height + popover::TRIGGER_OFFSET_PX}px; min-width: {rect.width}px",
            onmounted: move |event| {
                let Some(element) = dom::element_of(&event.data()) else {
                    return;
                };
                let cap = |surface: &web_sys::Element, placement: &popover::Placement| {
                    if let Some(html) = surface.dyn_ref::<web_sys::HtmlElement>() {
                        let _ = html.style().set_property("max-height", &format!("{}px", placement.available_height));
                    }
                };
                following.set(match trigger.as_ref() {
                    Some(trigger) => popover::follow_trigger(&element, trigger, anchor, SELECT_PADDING_PX, cap),
                    None => popover::follow(&element, anchor, SELECT_PADDING_PX, cap),
                });
                // A filtered list takes the typing in its field; the rows still answer the keys.
                match element.query_selector("input").ok().flatten().filter(|_| filter) {
                    Some(field) => focus(Some(&field)),
                    None => focus(Some(&element)),
                }
                if let Some(at) = *highlighted.peek() {
                    reveal(&element, at);
                }
                list.set(Some(element));
            },
            onkeydown: move |event| {
                let now = dom::now();
                // Read once: a guard held across `move_to` or a pick would still be borrowed when
                // the signal is written or dropped.
                let at = *highlighted.peek();
                match event.key() {
                    Key::ArrowDown => move_to(step_shown(&key_choices, &key_shown, at, true)),
                    Key::ArrowUp => move_to(step_shown(&key_choices, &key_shown, at, false)),
                    // In a filter field Home, End and every character edit the text.
                    _ if filter && !matches!(event.key(), Key::Enter | Key::Escape | Key::Tab) => return,
                    Key::Home => move_to(first(&key_choices, false)),
                    Key::End => move_to(first(&key_choices, true)),
                    Key::Enter => {
                        if let Some(at) = at {
                            on_pick.call(key_choices[at].value.clone());
                        }
                    }
                    Key::Escape => {
                        event.stop_propagation();
                        on_dismiss.call(Dismissal::Escape);
                    }
                    // Radix keeps the focus inside an open list.
                    Key::Tab => {}
                    _ => {
                        let Some(character) = typed_character(&event) else {
                            return;
                        };
                        let typing = typeahead.peek().active(now);
                        if character == " " && !typing {
                            if let Some(at) = at {
                                on_pick.call(key_choices[at].value.clone());
                            }
                        } else {
                            let typed = typeahead.write().push(&character, now);
                            if let Some(next) = next_match(&key_choices, &typed, at) {
                                move_to(Some(next));
                            }
                        }
                    }
                }
                event.prevent_default();
            },
            if filter {
                div { class: FILTER,
                    input {
                        class: FILTER_INPUT,
                        r#type: "text",
                        placeholder: "Filter",
                        "aria-label": "Filter {label}",
                        autocomplete: "off",
                        spellcheck: false,
                        value: "{query}",
                        oninput: move |event| {
                            let text = event.value();
                            // The highlight lands on the first row still shown.
                            let next = (0..filter_choices.len())
                                .find(|at| !filter_choices[*at].disabled && matches(&filter_choices[*at], &text));
                            query.set(text);
                            highlighted.set(next);
                        },
                    }
                }
                if shown.is_empty() {
                    div { class: NO_MATCH, "Nothing matches." }
                }
            }
            for (at , choice) in shown.iter().map(|at| (*at, choices[*at].clone())) {
                Fragment { key: "{at}",
                    if separator_before == Some(at) {
                        div { class: SEPARATOR, role: "separator" }
                    }
                    div {
                        class: if choice.icon.is_some() { COMMAND } else { ITEM },
                        role: "option",
                        "data-index": "{at}",
                        "data-value": "{choice.value}",
                        "aria-selected": "{chosen == Some(at)}",
                        "aria-disabled": choice.disabled.then_some("true"),
                        "data-disabled": choice.disabled.then_some(""),
                        "data-highlighted": (*highlighted.read() == Some(at)).then_some(""),
                        onpointermove: move |_| {
                            let current = *highlighted.peek();
                            if !choice.disabled && current != Some(at) {
                                highlighted.set(Some(at));
                            }
                        },
                        onpointerleave: move |_| highlighted.set(None),
                        onclick: {
                            let value = choice.value.clone();
                            move |_| {
                                if !choice.disabled {
                                    on_pick.call(value.clone());
                                }
                            }
                        },
                        if let Some(icon) = choice.icon {
                            {glyph(icon, ICON_SIZE, "")}
                        }
                        if let Some(mark) = choice.mark.clone() {
                            span { class: "-mr-2 flex shrink-0 items-center", {mark} }
                        }
                        span { class: "flex min-w-0 items-baseline gap-1.5",
                            span { class: "shrink-0 {choice.class}", "{choice.label}" }
                            if let Some(detail) = choice.detail {
                                span { class: "{DETAIL} truncate", {detail} }
                            }
                        }
                        if let Some(end) = choice.end.clone() {
                            span { class: "ml-auto {DETAIL} font-mono", {end} }
                        }
                        if !choice.swatches.is_empty() {
                            span { aria_hidden: "true", class: SWATCHES,
                                for (index , colour) in choice.swatches.iter().enumerate() {
                                    span { key: "{index}", class: SWATCH, style: "background-color: {colour}" }
                                }
                            }
                        }
                        // A row with swatches keeps the tick's room when unticked, so every
                        // strip ends at one edge.
                        if choice.icon.is_none() && (chosen == Some(at) || !choice.swatches.is_empty()) {
                            span {
                                class: if choice.swatches.is_empty() { "ml-auto text-accent" } else { "text-accent" },
                                class: if chosen != Some(at) { "invisible" },
                                {glyph(icons::CHECK, ICON_SIZE, "")}
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choices() -> Vec<Choice> {
        vec![
            Choice {
                disabled: true,
                ..Choice::new("unchosen", "Select environment")
            },
            Choice::new("none", "No environment"),
            Choice::new("qc", "QC"),
            Choice::new("qa", "QA"),
            Choice::command("create", "New environment…", icons::ADD),
        ]
    }

    #[test]
    fn given_any_dismissal_when_the_list_closes_then_the_trigger_takes_the_focus_back_as_radix_does() {
        for dismissal in [
            Dismissal::Escape,
            Dismissal::Outside,
            Dismissal::WindowBlur,
            Dismissal::WindowResize,
        ] {
            assert!(refocuses_trigger(dismissal), "{dismissal:?}");
        }
    }

    #[test]
    fn given_the_ends_when_stepping_then_the_highlight_stops_there_and_skips_disabled_rows() {
        let choices = choices();
        assert_eq!(step(&choices, None, true), Some(1));
        assert_eq!(step(&choices, Some(1), false), Some(1));
        assert_eq!(step(&choices, Some(4), true), Some(4));
        assert_eq!(step(&choices, Some(2), true), Some(3));
        assert_eq!(first(&choices, true), Some(4));
        assert_eq!(first(&choices, false), Some(1));
    }

    #[test]
    fn given_typed_letters_when_matching_then_the_label_prefix_wins_and_a_repeat_cycles() {
        let choices = choices();
        assert_eq!(next_match(&choices, "q", None), Some(2));
        assert_eq!(next_match(&choices, "q", Some(2)), Some(3));
        assert_eq!(next_match(&choices, "qq", Some(3)), Some(2));
        assert_eq!(next_match(&choices, "qa", Some(2)), Some(3));
        assert_eq!(next_match(&choices, "s", None), None);
        assert_eq!(next_match(&choices, "new", None), Some(4));
    }

    #[test]
    fn given_words_when_filtering_then_a_row_needs_each_in_its_label_or_detail() {
        let login = Choice {
            detail: Some("POST · admin".to_owned()),
            ..Choice::new("a", "Login")
        };
        assert!(matches(&login, ""));
        assert!(matches(&login, "LOG"));
        assert!(matches(&login, "admin login"));
        assert!(matches(&login, "post"));
        assert!(!matches(&login, "login payment"));
    }

    #[test]
    fn given_a_filter_when_stepping_then_only_the_rows_it_keeps_are_reached() {
        let choices = choices();
        let shown = [2, 3];
        assert_eq!(step_shown(&choices, &shown, None, true), Some(2));
        assert_eq!(step_shown(&choices, &shown, Some(2), true), Some(3));
        assert_eq!(step_shown(&choices, &shown, Some(3), true), Some(3));
        assert_eq!(step_shown(&choices, &[], None, true), None);
    }

    #[test]
    fn given_a_pause_when_typing_then_the_typeahead_starts_over() {
        let mut typeahead = Typeahead::default();
        assert_eq!(typeahead.push("q", 0.0), "q");
        assert_eq!(typeahead.push("a", 500.0), "qa");
        assert!(typeahead.active(1400.0));
        assert_eq!(typeahead.push("n", 2600.0), "n");
    }
}
