//! A context menu at the pointer: `Menu.tsx`'s classes, and the part of Radix's behaviour the
//! sidebar leans on — arrow keys move the highlight, Enter picks, Escape or a click outside
//! dismisses, and the menu stays inside the window.

use std::borrow::Cow;

use dioxus::prelude::*;

const CONTENT_CLASS: &str = "surface-enter fixed z-menu min-w-44 rounded-popover border border-line-strong bg-panel p-1 shadow-popover outline-none";
const ITEM_CLASS: &str = "flex h-control cursor-default select-none items-center gap-2 rounded-sm px-2 text-xs text-ink outline-none data-highlighted:bg-hover data-disabled:text-ink-faint";
const DANGER_ITEM_CLASS: &str = "flex h-control cursor-default select-none items-center gap-2 rounded-sm px-2 text-xs outline-none text-danger data-highlighted:bg-danger/15 data-highlighted:text-danger";
const SEPARATOR_CLASS: &str = "-mx-1 my-1 h-px bg-line";
const LABEL_CLASS: &str = "flex h-control items-center px-2 text-2xs tracking-wide text-ink-faint";
const SHORTCUT_CLASS: &str = "ml-auto font-mono text-2xs text-ink-faint";
/// Radix's collision padding: how close to the window's edge the menu may sit.
const EDGE_PX: f64 = 8.0;

#[derive(Clone, PartialEq)]
pub enum Entry<A: Clone + PartialEq + 'static> {
    Item {
        label: Cow<'static, str>,
        icon: Element,
        shortcut: Option<&'static str>,
        danger: bool,
        action: A,
    },
    Separator,
    /// A heading over the items after it, which the highlight passes over: `DropdownLabel`.
    Label(&'static str),
}

impl<A: Clone + PartialEq + 'static> Entry<A> {
    pub fn item(label: impl Into<Cow<'static, str>>, icon: Element, action: A) -> Self {
        Self::Item {
            label: label.into(),
            icon,
            shortcut: None,
            danger: false,
            action,
        }
    }

    pub fn shortcut(self, keys: &'static str) -> Self {
        match self {
            Self::Item {
                label,
                icon,
                danger,
                action,
                ..
            } => Self::Item {
                label,
                icon,
                shortcut: Some(keys),
                danger,
                action,
            },
            other => other,
        }
    }

    pub fn danger(self) -> Self {
        match self {
            Self::Item {
                label,
                icon,
                shortcut,
                action,
                ..
            } => Self::Item {
                label,
                icon,
                shortcut,
                danger: true,
                action,
            },
            other => other,
        }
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
        if matches!(entries[at.cast_unsigned()], Entry::Item { .. }) {
            return Some(at.cast_unsigned());
        }
    }
    None
}

#[component]
pub fn ContextMenu<A: Clone + PartialEq + 'static>(
    x: f64,
    y: f64,
    entries: Vec<Entry<A>>,
    on_pick: EventHandler<A>,
    on_dismiss: EventHandler<()>,
) -> Element {
    let mut highlighted = use_signal(|| None::<usize>);
    let mut at = use_signal(|| (x, y));
    let count = entries.len();
    let pick_entries = entries.clone();
    let pick = move |index: usize| {
        if let Some(Entry::Item { action, .. }) = pick_entries.get(index) {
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
        div {
            class: CONTENT_CLASS,
            role: "menu",
            tabindex: "-1",
            style: "left: {at().0}px; top: {at().1}px",
            onmounted: move |event| async move {
                let _ = event.set_focus(true).await;
                // Flip back inside the window, as Radix's collision handling does.
                let (Ok(rect), Some(window)) = (event.get_client_rect().await, web_sys::window()) else {
                    return;
                };
                let width = window.inner_width().ok().and_then(|value| value.as_f64()).unwrap_or(f64::MAX);
                let height = window.inner_height().ok().and_then(|value| value.as_f64()).unwrap_or(f64::MAX);
                let left = x.min(width - rect.size.width - EDGE_PX).max(EDGE_PX);
                let top = y.min(height - rect.size.height - EDGE_PX).max(EDGE_PX);
                at.set((left, top));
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
                    Entry::Item { label, icon, shortcut, danger, .. } => {
                        let click_pick = pick.clone();
                        rsx! {
                            div {
                                key: "{index}",
                                class: if danger { DANGER_ITEM_CLASS } else { ITEM_CLASS },
                                role: "menuitem",
                                "data-highlighted": (highlighted() == Some(index)).then_some(""),
                                onpointermove: move |_| {
                                    if highlighted() != Some(index) {
                                        highlighted.set(Some(index));
                                    }
                                },
                                onpointerleave: move |_| highlighted.set(None),
                                onclick: move |_| click_pick(index),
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
}
