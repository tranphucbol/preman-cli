//! A dropdown or a context menu: `Menu.tsx`'s classes, and the part of Radix's behaviour the
//! app leans on — arrow keys move the highlight, Enter picks, Escape or a click outside
//! dismisses, and the menu hangs from its anchor the way Radix's popper places it (`popover.rs`).
//! One level of submenu, as `DropdownSub`: hovering its row, ArrowRight or Enter opens it beside
//! the row, ArrowLeft closes it.

use std::borrow::Cow;

use dioxus::prelude::*;

use crate::dom;
use crate::icons::{self, ICON_SIZE, glyph};
use crate::popover::{self, Align, Anchor, MENU_PADDING_PX, PROBE_CLASS, Rect, Side};

const CONTENT_CLASS: &str = "surface-enter fixed z-menu w-max min-w-44 rounded-popover border border-line-strong bg-panel p-1 shadow-popover outline-none";
const ITEM_CLASS: &str = "flex h-control cursor-default select-none items-center gap-2 rounded-sm px-2 text-xs text-ink outline-none data-highlighted:bg-hover data-disabled:text-ink-faint";
const DANGER_ITEM_CLASS: &str = "flex h-control cursor-default select-none items-center gap-2 rounded-sm px-2 text-xs outline-none text-danger data-highlighted:bg-danger/15 data-highlighted:text-danger";
const SEPARATOR_CLASS: &str = "-mx-1 my-1 h-px bg-line";
const LABEL_CLASS: &str = "flex h-control items-center px-2 text-2xs tracking-wide text-ink-faint";
const SHORTCUT_CLASS: &str = "ml-auto font-mono text-2xs text-ink-faint";
/// The tick `select.rs` draws on its chosen choice, at the start of the row so every row keeps
/// its slot.
const CHECK_SLOT_CLASS: &str = "flex size-4 shrink-0 items-center justify-center text-accent";
const SUBMENU_CARET_CLASS: &str = "ml-auto text-ink-faint";
/// The submenu's edge on its parent's: the row sits inside the parent's `p-1` and border.
const SUBMENU_OFFSET_PX: f64 = 5.0;
/// Up by the submenu's own `p-1` and border, so its first row lines up with the row that opened it.
const SUBMENU_LIFT_PX: f64 = 5.0;

#[derive(Clone, PartialEq)]
pub enum Entry<A: Clone + PartialEq + 'static> {
    Item {
        label: Cow<'static, str>,
        icon: Element,
        shortcut: Option<&'static str>,
        danger: bool,
        disabled: bool,
        /// `Some` in a menu that picks one of its items: the tick, or the empty slot it takes.
        checked: Option<bool>,
        action: A,
    },
    Separator,
    /// A heading over the items after it, which the highlight passes over: `DropdownLabel`.
    Label(Cow<'static, str>),
    /// A row that opens `entries` beside it. Only one level: a submenu inside it is not drawn.
    Submenu {
        label: Cow<'static, str>,
        icon: Element,
        entries: Vec<Entry<A>>,
    },
}

impl<A: Clone + PartialEq + 'static> Entry<A> {
    pub fn item(label: impl Into<Cow<'static, str>>, icon: Element, action: A) -> Self {
        Self::Item {
            label: label.into(),
            icon,
            shortcut: None,
            danger: false,
            disabled: false,
            checked: None,
            action,
        }
    }

    pub fn label(text: impl Into<Cow<'static, str>>) -> Self {
        Self::Label(text.into())
    }

    pub fn submenu(label: impl Into<Cow<'static, str>>, icon: Element, entries: Vec<Self>) -> Self {
        Self::Submenu {
            label: label.into(),
            icon,
            entries,
        }
    }

    pub fn shortcut(mut self, keys: &'static str) -> Self {
        if let Self::Item { shortcut, .. } = &mut self {
            *shortcut = Some(keys);
        }
        self
    }

    pub fn danger(mut self) -> Self {
        if let Self::Item { danger, .. } = &mut self {
            *danger = true;
        }
        self
    }
    pub fn disabled(mut self, value: bool) -> Self {
        if let Self::Item { disabled, .. } = &mut self {
            *disabled = value;
        }
        self
    }

    pub fn checked(mut self, on: bool) -> Self {
        if let Self::Item { checked, .. } = &mut self {
            *checked = Some(on);
        }
        self
    }
}

/// The next item from `from` in `step`'s direction, wrapping, skipping separators.
fn step_highlight<A: Clone + PartialEq>(entries: &[Entry<A>], from: Option<usize>, step: isize) -> Option<usize> {
    let len = entries.len().cast_signed();
    if len == 0 {
        return None;
    }
    let mut at = from.map_or(if step > 0 { -1 } else { len }, usize::cast_signed);
    for _ in 0..len {
        at = (at + step).rem_euclid(len);
        if matches!(
            entries[at.cast_unsigned()],
            Entry::Item { disabled: false, .. } | Entry::Submenu { .. }
        ) {
            return Some(at.cast_unsigned());
        }
    }
    None
}

/// The action of the enabled item at `index`, inside the submenu at `parent` when there is one.
fn action_at<A: Clone + PartialEq>(entries: &[Entry<A>], parent: Option<usize>, index: usize) -> Option<A> {
    let list = match parent {
        Some(parent) => match entries.get(parent) {
            Some(Entry::Submenu { entries, .. }) => entries.as_slice(),
            _ => return None,
        },
        None => entries,
    };
    match list.get(index) {
        Some(Entry::Item {
            action,
            disabled: false,
            ..
        }) => Some(action.clone()),
        _ => None,
    }
}

fn sub_entries<A: Clone + PartialEq>(entries: &[Entry<A>], index: usize) -> &[Entry<A>] {
    match entries.get(index) {
        Some(Entry::Submenu { entries, .. }) => entries,
        _ => &[],
    }
}

/// Beside the row: Radix's `DropdownSubContent`, `side="right"` and `align="start"`.
fn submenu_anchor(row: Rect) -> Anchor {
    Anchor {
        rect: Rect {
            top: row.top - SUBMENU_LIFT_PX,
            ..row
        },
        side: Side::Right,
        align: Align::Start,
        offset: SUBMENU_OFFSET_PX,
    }
}

/// The row's content after its tick slot: the icon, the label and the shortcut or the caret.
fn row_body(icon: Element, label: &str, shortcut: Option<&'static str>, checked: Option<bool>, caret: bool) -> Element {
    rsx! {
        if let Some(on) = checked {
            span { class: CHECK_SLOT_CLASS, "aria-hidden": "true",
                if on {
                    {glyph(icons::CHECK, ICON_SIZE, "")}
                }
            }
        }
        {icon}
        "{label}"
        if let Some(keys) = shortcut {
            span { class: SHORTCUT_CLASS, "{keys}" }
        }
        if caret {
            {glyph(icons::CARET_RIGHT, ICON_SIZE, SUBMENU_CARET_CLASS)}
        }
    }
}

/// Where the row at `index` is now, so a submenu opens beside it.
fn row_rect(content: Option<&web_sys::Element>, index: usize) -> Option<Rect> {
    let row = content?
        .query_selector(&format!("[data-menu-row='{index}']"))
        .ok()
        .flatten()?;
    Some(Rect::of(&row))
}

#[component]
pub fn ContextMenu<A: Clone + PartialEq + 'static>(
    anchor: Anchor,
    entries: Vec<Entry<A>>,
    on_pick: EventHandler<A>,
    on_dismiss: EventHandler<()>,
) -> Element {
    let mut highlighted = use_signal(|| None::<usize>);
    // The open submenu: its row and where that row was when it opened.
    let mut open = use_signal(|| None::<(usize, Rect)>);
    // `Some` once the keyboard or the pointer is inside the open submenu.
    let mut sub_highlighted = use_signal(|| None::<usize>);
    let following = use_hook(popover::Following::default);
    let sub_following = use_hook(popover::Following::default);
    let mut content = use_signal(|| None::<web_sys::Element>);
    // Where it first paints, before it is measured: `place_on` moves it once it has a size.
    let first = use_hook(|| (anchor.rect.left, anchor.rect.top + anchor.rect.height));
    let count = entries.len();
    let pick_entries = entries.clone();
    let pick = move |parent: Option<usize>, index: usize| {
        if let Some(action) = action_at(&pick_entries, parent, index) {
            on_dismiss.call(());
            on_pick.call(action);
        }
    };
    // `enter` is the submenu row the keyboard lands on; the pointer opens it with none.
    let mut open_sub = move |index: usize, enter: Option<usize>| {
        if let Some(rect) = row_rect(content.peek().as_ref(), index) {
            highlighted.set(Some(index));
            if open().map(|(at, _)| at) != Some(index) {
                open.set(Some((index, rect)));
            }
            sub_highlighted.set(enter);
        }
    };
    let mut close_sub = move || {
        open.set(None);
        sub_highlighted.set(None);
    };
    let key_entries = entries.clone();
    let key_pick = pick.clone();
    let submenu = open().map(|(parent, rect)| {
        let sub_rows = sub_entries(&entries, parent).to_vec();
        rsx! {
            div { key: "{parent}", class: "contents",
                div { class: PROBE_CLASS, "aria-hidden": "true" }
                div {
                    class: CONTENT_CLASS,
                    role: "menu",
                    style: "left: {rect.left + rect.width}px; top: {rect.top}px",
                    onmounted: move |event| {
                        if let Some(element) = dom::element_of(&event.data()) {
                            sub_following.set(popover::follow(&element, submenu_anchor(rect), MENU_PADDING_PX, |_, _| {}));
                        }
                    },
                    for (index , entry) in sub_rows.into_iter().enumerate() {
                        match entry {
                            Entry::Separator => rsx! {
                                div { key: "{index}", class: SEPARATOR_CLASS, role: "separator" }
                            },
                            Entry::Label(text) => rsx! {
                                div { key: "{index}", class: LABEL_CLASS, role: "presentation", "{text}" }
                            },
                            Entry::Submenu { .. } => rsx! {},
                            Entry::Item { label, icon, shortcut, danger, checked, disabled, .. } => {
                                let click_pick = pick.clone();
                                rsx! {
                                    div {
                                        key: "{index}",
                                        class: if danger { DANGER_ITEM_CLASS } else { ITEM_CLASS },
                                        role: "menuitem",
                                        "aria-disabled": disabled,
                                        "data-disabled": disabled.then_some(""),
                                        "data-highlighted": (sub_highlighted() == Some(index)).then_some(""),
                                        onpointermove: move |_| {
                                            if !disabled && sub_highlighted() != Some(index) {
                                                sub_highlighted.set(Some(index));
                                            }
                                        },
                                        onpointerleave: move |_| sub_highlighted.set(None),
                                        onclick: move |_| click_pick(Some(parent), index),
                                        {row_body(icon, &label, shortcut, checked, false)}
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    });
    rsx! {
        div {
            class: "fixed inset-0 z-menu",
            onpointerdown: move |event| {
                event.prevent_default();
                on_dismiss.call(());
            },
            oncontextmenu: move |event| {
                event.prevent_default();
                on_dismiss.call(());
            },
        }
        div { class: PROBE_CLASS, "aria-hidden": "true" }
        div {
            class: CONTENT_CLASS,
            role: "menu",
            tabindex: "-1",
            style: "left: {first.0}px; top: {first.1}px",
            onmounted: move |event| {
                if let Some(element) = dom::element_of(&event.data()) {
                    following.set(popover::follow(&element, anchor, MENU_PADDING_PX, |_, _| {}));
                    content.set(Some(element));
                }
                async move {
                    let _ = event.set_focus(true).await;
                }
            },
            onkeydown: move |event| {
                let key = event.key();
                if matches!(key, Key::Escape | Key::Tab) {
                    event.prevent_default();
                    event.stop_propagation();
                    on_dismiss.call(());
                    return;
                }
                let inside = open().zip(sub_highlighted());
                let choose = matches!(&key, Key::Enter) || matches!(&key, Key::Character(text) if text == " ");
                if let Some(((parent, _), index)) = inside {
                    let step = match key {
                        Key::ArrowDown => 1,
                        Key::ArrowUp => -1,
                        Key::ArrowLeft => {
                            event.prevent_default();
                            close_sub();
                            return;
                        }
                        _ if choose => {
                            event.prevent_default();
                            key_pick(Some(parent), index);
                            return;
                        }
                        _ => return,
                    };
                    event.prevent_default();
                    sub_highlighted.set(step_highlight(sub_entries(&key_entries, parent), Some(index), step));
                    return;
                }
                let on_submenu = highlighted()
                    .filter(|&index| matches!(key_entries.get(index), Some(Entry::Submenu { .. })));
                let step = match key {
                    Key::ArrowDown => 1,
                    Key::ArrowUp => -1,
                    Key::ArrowRight => {
                        event.prevent_default();
                        if let Some(index) = on_submenu {
                            open_sub(index, step_highlight(sub_entries(&key_entries, index), None, 1));
                        }
                        return;
                    }
                    _ if choose => {
                        event.prevent_default();
                        match (on_submenu, highlighted()) {
                            (Some(index), _) => open_sub(index, step_highlight(sub_entries(&key_entries, index), None, 1)),
                            (None, Some(index)) => key_pick(None, index),
                            (None, None) => {}
                        }
                        return;
                    }
                    _ => return,
                };
                event.prevent_default();
                close_sub();
                highlighted.set(step_highlight(&key_entries, highlighted(), step));
            },
            for (index , entry) in entries.clone().into_iter().enumerate() {
                match entry {
                    Entry::Separator => rsx! {
                        div { key: "{index}", class: SEPARATOR_CLASS, role: "separator" }
                    },
                    Entry::Label(text) => rsx! {
                        div { key: "{index}", class: LABEL_CLASS, role: "presentation", "{text}" }
                    },
                    Entry::Submenu { label, icon, .. } => {
                        let is_open = open().is_some_and(|(at, _)| at == index);
                        rsx! {
                            div {
                                key: "{index}",
                                class: ITEM_CLASS,
                                role: "menuitem",
                                "aria-haspopup": "menu",
                                "aria-expanded": is_open,
                                "data-menu-row": "{index}",
                                "data-highlighted": (is_open || highlighted() == Some(index)).then_some(""),
                                onpointermove: move |_| {
                                    if highlighted() != Some(index) || !is_open {
                                        open_sub(index, None);
                                    }
                                },
                                onclick: move |_| open_sub(index, None),
                                {row_body(icon, &label, None, None, true)}
                            }
                        }
                    }
                    Entry::Item { label, icon, shortcut, danger, checked, disabled, .. } => {
                        let click_pick = pick.clone();
                        rsx! {
                            div {
                                key: "{index}",
                                class: if danger { DANGER_ITEM_CLASS } else { ITEM_CLASS },
                                role: "menuitem",
                                "aria-disabled": disabled,
                                "data-disabled": disabled.then_some(""),
                                "data-highlighted": (highlighted() == Some(index)).then_some(""),
                                onpointermove: move |_| {
                                    if open().is_some() {
                                        close_sub();
                                    }
                                    if !disabled && highlighted() != Some(index) {
                                        highlighted.set(Some(index));
                                    }
                                },
                                onpointerleave: move |_| highlighted.set(None),
                                onclick: move |_| click_pick(None, index),
                                {row_body(icon, &label, shortcut, checked, false)}
                            }
                        }
                    }
                }
            }
            if count == 0 {
                div {}
            }
        }
        {submenu}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries() -> Vec<Entry<u8>> {
        vec![
            Entry::item("a", VNode::empty(), 1),
            Entry::Separator,
            Entry::item("b", VNode::empty(), 2),
        ]
    }

    #[test]
    fn given_no_highlight_when_stepping_then_ends_are_taken() {
        assert_eq!(step_highlight(&entries(), None, 1), Some(0));
        assert_eq!(step_highlight(&entries(), None, -1), Some(2));
    }

    #[test]
    fn given_highlight_when_stepping_then_separators_are_skipped_and_it_wraps() {
        assert_eq!(step_highlight(&entries(), Some(0), 1), Some(2));
        assert_eq!(step_highlight(&entries(), Some(2), 1), Some(0));
        assert_eq!(step_highlight(&entries(), Some(0), -1), Some(2));
    }

    #[test]
    fn given_disabled_items_when_stepping_then_keyboard_skips_them() {
        let entries = vec![
            Entry::item("disabled", VNode::empty(), 1).disabled(true),
            Entry::item("enabled", VNode::empty(), 2),
        ];
        assert_eq!(step_highlight(&entries, None, 1), Some(1));
        assert_eq!(step_highlight(&entries, Some(1), 1), Some(1));
        assert_eq!(step_highlight(&entries[..1], None, 1), None);
    }

    fn with_submenu() -> Vec<Entry<u8>> {
        vec![
            Entry::item("a", VNode::empty(), 1),
            Entry::submenu(
                "more",
                VNode::empty(),
                vec![
                    Entry::item("b", VNode::empty(), 2),
                    Entry::item("c", VNode::empty(), 3).disabled(true),
                ],
            ),
        ]
    }

    #[test]
    fn given_a_submenu_when_stepping_then_its_row_is_highlightable() {
        assert_eq!(step_highlight(&with_submenu(), Some(0), 1), Some(1));
    }

    #[test]
    fn given_a_submenu_when_picking_then_the_action_comes_from_inside_it() {
        let entries = with_submenu();
        assert_eq!(action_at(&entries, None, 0), Some(1));
        assert_eq!(action_at(&entries, None, 1), None);
        assert_eq!(action_at(&entries, Some(1), 0), Some(2));
        assert_eq!(action_at(&entries, Some(1), 1), None);
        assert_eq!(action_at(&entries, Some(0), 0), None);
    }
}
