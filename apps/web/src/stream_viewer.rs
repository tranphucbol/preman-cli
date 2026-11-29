//! `panes/StreamViewer.tsx`: a `text/event-stream` response, one row per event, newest first.
//!
//! Virtualized as Electron's is: a collapsed row is estimated at the density's row height plus its
//! rule, every painted row reports its measured height, and only the rows in view and `OVERSCAN`
//! either side are in the document. Heights are keyed by the frame's sequence, so an expanded row
//! keeps its size while newer frames arrive above it.

use std::collections::{HashMap, HashSet};

use dioxus::prelude::*;
use protocol::SseFrame;

use crate::dom;
use crate::editor::CodeEditor;
use crate::icons::{self, CARET_SIZE, glyph};
use crate::model::body::{CodeLanguage, format_bytes};
use crate::model::runs::StreamState;
use crate::model::stream::{
    frame_count_label, frame_detail_lines, frame_pretty, frame_summary, frame_time, row_window,
};
use crate::shell::AppearanceStore;

const OVERSCAN: usize = 12;
/// The `border-b` under each row, which the density's row height does not include.
const ROW_RULE_PX: f64 = 1.0;
/// Until the list reports its size: enough rows for any window the app opens at.
const FALLBACK_VIEWPORT_PX: f64 = 1200.0;
const ARROW_SIZE: u32 = 12;
const WAITING_HINT: &str = "Waiting for the first event…";
const EMPTY_HINT: &str = "The stream closed without sending an event.";
const OPEN_LABEL: &str = "Streaming";
const CLOSED_LABEL: &str = "Connection closed";
const DEFAULT_CONTENT_TYPE: &str = "text/event-stream";
const TIME_COLUMN: &str = "w-[6.5rem]";

#[component]
pub fn StreamViewer(stream: StreamState, content_type: Option<String>) -> Element {
    let mut expanded = use_signal(HashSet::<u64>::new);
    let mut measured = use_signal(HashMap::<u64, f64>::new);
    let mut scroll_top = use_signal(|| 0.0_f64);
    let mut viewport = use_signal(|| FALLBACK_VIEWPORT_PX);
    let appearance = use_context::<AppearanceStore>();
    let estimate = appearance.preferences.read().density.tokens().row + ROW_RULE_PX;
    let shown = stream.frames.len() as u64;
    let content_type = content_type.unwrap_or_else(|| DEFAULT_CONTENT_TYPE.to_owned());
    let (state_class, state_label) = if stream.open {
        ("text-ok", OPEN_LABEL)
    } else {
        ("text-ink-faint", CLOSED_LABEL)
    };
    let offset = dom::utc_offset_minutes();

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
                div {
                    class: "min-h-0 flex-1 overflow-y-auto overscroll-contain",
                    onscroll: move |event| scroll_top.set(event.data().scroll_top()),
                    onresize: move |event| {
                        if let Ok(size) = event.data().get_content_box_size() {
                            viewport.set(size.height);
                        }
                    },
                    {
                        // Newest first: the store appends in wire order, reversing is this pane's business.
                        let rows: Vec<&SseFrame> = stream.frames.iter().rev().collect();
                        let open = expanded.read();
                        let sizes = measured.read();
                        let heights: Vec<f64> = rows
                            .iter()
                            .map(|frame| match open.contains(&frame.seq) {
                                true => sizes.get(&frame.seq).copied().unwrap_or(estimate),
                                false => estimate,
                            })
                            .collect();
                        let window = row_window(&heights, scroll_top(), viewport(), OVERSCAN);
                        rsx! {
                            div { class: "relative w-full", style: "height: {window.total}px",
                                for index in window.first..window.last {
                                    div {
                                        key: "{rows[index].seq}",
                                        class: "absolute top-0 left-0 w-full",
                                        style: "transform: translateY({window.tops[index]}px)",
                                        onresize: {
                                            let seq = rows[index].seq;
                                            move |event: Event<ResizeData>| {
                                                // Only an open row can differ from the estimate.
                                                if let Ok(size) = event.data().get_border_box_size()
                                                    && expanded.peek().contains(&seq)
                                                    && measured.peek().get(&seq) != Some(&size.height)
                                                {
                                                    measured.write().insert(seq, size.height);
                                                }
                                            }
                                        },
                                        FrameRow {
                                            frame: rows[index].clone(),
                                            open: open.contains(&rows[index].seq),
                                            offset,
                                            on_toggle: move |seq: u64| {
                                                let mut open = expanded.write();
                                                if !open.remove(&seq) {
                                                    open.insert(seq);
                                                }
                                            },
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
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
        div { class: "flex flex-col gap-1 px-2 pt-0.5 pb-2 pl-6",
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
fn editor_box_height(lines: usize) -> String {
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
