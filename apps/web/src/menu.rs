//! A dropdown or a context menu: `Menu.tsx`'s classes, and the part of Radix's behaviour the
//! app leans on — arrow keys move the highlight, Enter picks, Escape or a click outside
//! dismisses, and the menu hangs from its anchor the way Radix's popper places it (`popover.rs`).

use std::borrow::Cow;

use dioxus::prelude::*;

use crate::dom;
use crate::icons::{self, ICON_SIZE, glyph};
use crate::popover::{self, Anchor, MENU_PADDING_PX, PROBE_CLASS};

const CONTENT_CLASS: &str = "surface-enter fixed z-menu w-max min-w-44 rounded-popover border border-line-strong bg-panel p-1 shadow-popover outline-none";
const ITEM_CLASS: &str = "flex h-control cursor-default select-none items-center gap-2 rounded-sm px-2 text-xs text-ink outline-none data-highlighted:bg-hover data-disabled:text-ink-faint";
const DANGER_ITEM_CLASS: &str = "flex h-control cursor-default select-none items-center gap-2 rounded-sm px-2 text-xs outline-none text-danger data-highlighted:bg-danger/15 data-highlighted:text-danger";
const SEPARATOR_CLASS: &str = "-mx-1 my-1 h-px bg-line";
const LABEL_CLASS: &str = "flex h-control items-center px-2 text-2xs tracking-wide text-ink-faint";
const SHORTCUT_CLASS: &str = "ml-auto font-mono text-2xs text-ink-faint";
/// The tick `select.rs` draws on its chosen choice, at the start of the row so every row keeps
/// its slot.
const CHECK_SLOT_CLASS: &str = "flex size-4 shrink-0 items-center justify-center text-accent";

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
        if matches!(entries[at.cast_unsigned()], Entry::Item { disabled: false, .. }) {
            return Some(at.cast_unsigned());
        }
    }
    None
}

#[component]
pub fn ContextMenu<A: Clone + PartialEq + 'static>(
    anchor: Anchor,
    entries: Vec<Entry<A>>,
    on_pick: EventHandler<A>,
    on_dismiss: EventHandler<()>,
) -> Element {
    let mut highlighted = use_signal(|| None::<usize>);
    let following = use_hook(popover::Following::default);
    // Where it first paints, before it is measured: `place_on` moves it once it has a size.
    let first = use_hook(|| (anchor.rect.left, anchor.rect.top + anchor.rect.height));
    let count = entries.len();
    let pick_entries = entries.clone();
    let pick = move |index: usize| {
        if let Some(Entry::Item {
            action,
            disabled: false,
            ..
        }) = pick_entries.get(index)
        {
            on_dismiss.call(());
            on_pick.call(action.clone());
        }
    };
    let key_entries = entries.clone();
    let key_pick = pick.clone();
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
                }
                async move {
                    let _ = event.set_focus(true).await;
                }
            },
            onkeydown: move |event| {
                let step = match event.key() {
                    Key::ArrowDown => 1,
                    Key::ArrowUp => -1,
                    Key::Enter => {
                        event.prevent_default();
                        if let Some(index) = highlighted() {
                            key_pick(index);
                        }
                        return;
                    }
                    Key::Character(text) if text == " " => {
                        event.prevent_default();
                        if let Some(index) = highlighted() {
                            key_pick(index);
                        }
                        return;
                    }
                    Key::Escape | Key::Tab => {
                        event.prevent_default();
                        event.stop_propagation();
                        on_dismiss.call(());
                        return;
                    }
                    _ => return,
                };
                event.prevent_default();
                highlighted.set(step_highlight(&key_entries, highlighted(), step));
            },
            for (index , entry) in entries.into_iter().enumerate() {
                match entry {
                    Entry::Separator => rsx! {
                        div { key: "{index}", class: SEPARATOR_CLASS, role: "separator" }
                    },
                    Entry::Label(text) => rsx! {
                        div { key: "{index}", class: LABEL_CLASS, role: "presentation", "{text}" }
                    },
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
                                    if !disabled && highlighted() != Some(index) {
                                        highlighted.set(Some(index));
                                    }
                                },
                                onpointerleave: move |_| highlighted.set(None),
                                onclick: move |_| click_pick(index),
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
                            }
                        }
                    }
                }
            }
            if count == 0 {
                div {}
            }
        }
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
}
