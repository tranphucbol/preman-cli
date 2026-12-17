//! `panes/StreamViewer.tsx`: a `text/event-stream` response, one row per event, newest first.
//!
//! Virtualized by `VirtualRows`, keyed by the frame's sequence.

use std::collections::HashSet;

use dioxus::prelude::*;
use protocol::SseFrame;

use crate::dom;
use crate::editor::CodeEditor;
use crate::icons::{self, CARET_SIZE, glyph};
use crate::model::body::{CodeLanguage, format_bytes};
use crate::model::runs::StreamState;
use crate::model::stream::{frame_count_label, frame_detail_lines, frame_pretty, frame_summary, frame_time};
use crate::shell::AppearanceStore;
use crate::virtual_rows::VirtualRows;

const ARROW_SIZE: u32 = 12;
const WAITING_HINT: &str = "Waiting for the first event…";
const EMPTY_HINT: &str = "The stream closed without sending an event.";
const OPEN_LABEL: &str = "Streaming";
const CLOSED_LABEL: &str = "Connection closed";
const DEFAULT_CONTENT_TYPE: &str = "text/event-stream";
const TIME_COLUMN: &str = "w-[6.5rem]";

#[component]
pub fn StreamViewer(stream: StreamState, content_type: Option<String>) -> Element {
    let mut expanded = use_signal(HashSet::<String>::new);
    // Newest first: the store appends in wire order, reversing is this pane's business.
    let rows: Vec<SseFrame> = stream.frames.iter().rev().cloned().collect();
    let keys: Vec<String> = rows.iter().map(|frame| frame.seq.to_string()).collect();
    let shown = stream.frames.len() as u64;
    let content_type = content_type.unwrap_or_else(|| DEFAULT_CONTENT_TYPE.to_owned());
    let (state_class, state_label) = if stream.open {
        ("text-ok", OPEN_LABEL)
    } else {
        ("text-ink-faint", CLOSED_LABEL)
    };
    let offset = dom::utc_offset_minutes();
    let paint = use_callback(move |index: usize| {
        let Some(frame) = rows.get(index).cloned() else {
            return rsx! {};
        };
        let key = frame.seq.to_string();
        rsx! {
            FrameRow {
                open: expanded.read().contains(&key),
                frame,
                offset,
                on_toggle: move |seq: u64| {
                    let key = seq.to_string();
                    let mut open = expanded.write();
                    if !open.remove(&key) {
                        open.insert(key);
                    }
                },
            }
        }
    });

    rsx! {
        div { id: "stream-viewer", class: "flex min-h-0 flex-1 flex-col",
            div { class: "flex h-tab shrink-0 items-center gap-2 border-b border-line px-2",
                span { class: "truncate font-mono text-2xs text-ink-dim", "{content_type}" }
                span { id: "stream-count", class: "text-2xs text-ink-faint",
                    "{frame_count_label(shown, stream.total)}"
                }
                span { class: "text-2xs text-ink-faint", "{format_bytes(stream.byte_length)}" }
                div { class: "flex-1" }
                span { id: "stream-state", class: "shrink-0 text-2xs {state_class}", "{state_label}" }
            }
            if let Some(reason) = &stream.cut_short {
                p { class: "shrink-0 border-b border-line px-2 py-1.5 text-2xs text-warn", "{reason}" }
            }
            if stream.frames.is_empty() {
                p { class: "p-gutter text-xs text-ink-faint",
                    if stream.open { "{WAITING_HINT}" } else { "{EMPTY_HINT}" }
                }
            } else {
                VirtualRows { keys, expanded, row: paint }
            }
        }
    }
}

#[component]
fn FrameRow(frame: SseFrame, open: bool, offset: i32, on_toggle: EventHandler<u64>) -> Element {
    let seq = frame.seq;
    let caret = format!(
        "shrink-0 transition-transform duration-(--duration-glyph) ease-out text-glyph{}",
        if open { " rotate-90" } else { "" }
    );
    rsx! {
        div { class: "border-b border-line/50", "data-frame": "{seq}",
            button {
                class: "flex h-row w-full items-center gap-2 px-2 text-left hover:bg-hover",
                "aria-expanded": "{open}",
                onclick: move |_| on_toggle.call(seq),
                {glyph(icons::INBOUND, ARROW_SIZE, "shrink-0 text-accent")}
                if !frame.event.is_empty() {
                    span { class: "shrink-0 font-mono text-2xs text-accent", "{frame.event}" }
                }
                span { class: "min-w-0 flex-1 truncate font-mono text-2xs text-ink",
                    "{frame_summary(&frame.data)}"
                }
                span { class: "shrink-0 text-right font-mono text-2xs text-ink-faint {TIME_COLUMN}",
                    "{frame_time(frame.at, offset)}"
                }
                {glyph(icons::CARET_RIGHT, CARET_SIZE, &caret)}
            }
            if open {
                FrameDetail { frame: frame.clone() }
            }
        }
    }
}

#[component]
fn FrameDetail(frame: SseFrame) -> Element {
    let store = use_context::<AppearanceStore>();
    let variant = use_memo(move || (store.preferences)().theme().variant);
    let pretty = frame_pretty(&frame.data);
    let language = if pretty.is_some() {
        CodeLanguage::Json
    } else {
        CodeLanguage::Text
    };
    let text = pretty.unwrap_or_else(|| frame.data.clone());
    let height = editor_box_height(frame_detail_lines(&text));
    rsx! {
        div { class: "flex flex-col gap-1 pt-0.5 pr-2 pb-2 pl-7",
            if !frame.id.is_empty() {
                p { class: "font-mono text-2xs text-ink-faint",
                    "id: "
                    span { class: "text-ink-dim", "{frame.id}" }
                }
            }
            div {
                class: "flex flex-col overflow-hidden rounded-sm border border-line bg-canvas",
                style: "height: {height}",
                CodeEditor { doc: text, variant, language, read_only: true, on_event: |_| {} }
            }
        }
    }
}

/// `ui/editorTheme.ts` `editorBoxHeight`: the box that shows `lines` editor lines and its padding.
pub(crate) fn editor_box_height(lines: usize) -> String {
    format!("calc(var(--editor-font-size) * 1.55 * {lines} + 12px)")
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_box_fits_the_lines_the_way_the_editor_theme_does() {
        assert_eq!(
            super::editor_box_height(3),
            "calc(var(--editor-font-size) * 1.55 * 3 + 12px)"
        );
    }
}
