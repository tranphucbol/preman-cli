//! What a Kafka request did: the records a producer wrote, or a consumer's read as it arrives
//! (record 124).
//!
//! A read is drawn from the window's newest `KAFKA_MAX_ROWS` records; older kept records are asked
//! of the engine `KAFKA_PAGE_ROWS` at a time, and one record's whole value only when its row opens.

use std::collections::HashSet;

use dioxus::prelude::*;
use protocol::{
    EngineCall, KafkaMessageRow, KafkaPreview, KafkaRows, MutateOp, RequestKind, ResponseFailure as Failure,
};
use serde_json::{Map, Value, json};

use crate::bridge;
use crate::controls::{Button, Variant, hint};
use crate::dom;
use crate::editor::CodeEditor;
use crate::icons::{self, CARET_SIZE, glyph};
use crate::model::body::CodeLanguage;
use crate::model::format::stringify_pretty;
use crate::model::kafka::{
    CANCELLED_REASON, KAFKA_PAGE_ROWS, KafkaRead, Lane, ListRow, Written, consumer_at, list_rows, older_than_window,
    read_from_name, written_records,
};
use crate::model::response::failure_copy;
use crate::model::stream::frame_time;
use crate::response_pane::ResponseFailure;
use crate::session::SessionStore;
use crate::shell::AppearanceStore;
use crate::stream_viewer::editor_box_height;
use crate::virtual_rows::VirtualRows;
use crate::workspace::WorkspaceStore;

const NO_MESSAGES_YET: &str = "No records yet. They show here as they arrive.";
const NO_MESSAGES: &str = "The read kept no record.";
const NO_LANE_MESSAGES: &str = "No record from this partition is among the rows shown.";
const READING: &str = "Reading";
const BACK_TO_NEWEST: &str = "Back to newest";
const LOAD_OLDER: &str = "Show older";
const LOADING_OLDER: &str = "Loading…";
const UNCOUNTED_OLDER: &str = "Older records";
const OLDER_GONE: &str = "The engine no longer holds older records.";
const FAILED: &str = "Failed";
const NOT_HELD: &str = "The engine no longer holds this read, so only the preview is shown.";
const READ_FROM_OFFSET: &str = "Read from this offset";
const NOTHING_WRITTEN: &str = "The producer wrote no record.";
const NO_VALUE: &str = "no value";
const DETAIL_MAX_LINES: usize = 24;
const ARROW_SIZE: u32 = 12;
const TIME_COLUMN: &str = "w-[6.5rem] shrink-0";
const PARTITION_COLUMN: &str = "w-14 shrink-0 text-right";
const OFFSET_COLUMN: &str = "w-20 shrink-0 text-right";
const KEY_COLUMN: &str = "w-36 shrink-0";
const COLUMN_HEAD: &str = "text-2xs text-ink-faint";
const FIGURE: &str = "text-2xl font-medium text-ink tabular-nums";
const FIGURE_LABEL: &str = "text-2xs text-ink-dim";

/// Why a read stopped, as the reader would say it.
fn stopped_label(reason: &str) -> &'static str {
    match reason {
        "count" => "Stopped at record limit",
        "timeout" => "Stopped at time limit",
        "idle" => "Stopped after idle time",
        "end" => "Reached end offsets",
        CANCELLED_REASON => "Stopped",
        _ => "Done",
    }
}

fn count_label(count: u64, one: &str, many: &str) -> String {
    match count {
        1 => format!("1 {one}"),
        count => format!("{count} {many}"),
    }
}

fn preview_text(preview: Option<&KafkaPreview>) -> (String, bool) {
    match preview {
        None => (NO_VALUE.to_owned(), true),
        Some(preview) => match &preview.error {
            Some(error) => (error.clone(), true),
            None => (crate::model::stream::frame_summary(&preview.text), false),
        },
    }
}

/// A consumer's read: its counts, its partitions and its records, newest first.
#[component]
pub fn ConsumerView(read: KafkaRead, failure: Option<Failure>) -> Element {
    let mut lane = use_signal(|| None::<Lane>);
    let mut older = use_signal(|| None::<KafkaRows>);
    let mut loading = use_signal(|| false);
    let mut page_note = use_signal(|| None::<String>);
    let mut older_gone = use_signal(|| false);
    let mut expanded = use_signal(HashSet::<String>::new);
    let handle = read.handle.clone();
    let newest: Vec<KafkaMessageRow> = read.messages.iter().rev().cloned().collect();
    let picked = lane();
    let rows = match older() {
        Some(window) => list_rows(&window.messages, picked.as_ref(), window.older),
        None => list_rows(&newest, picked.as_ref(), older_than_window(&read)),
    };
    let keys: Vec<String> = rows.iter().map(ListRow::key).collect();
    let empty = rows.is_empty();
    let paging = older.read().is_some();
    let widest = read
        .partitions
        .iter()
        .map(|count| count.matched)
        .max()
        .unwrap_or(0)
        .max(1);
    let many_topics = read.many_topics();
    let offset_minutes = dom::utc_offset_minutes();
    let load = {
        let handle = handle.clone();
        move |before: u64| {
            let Some(handle) = handle.clone() else {
                return;
            };
            loading.set(true);
            page_note.set(None);
            spawn(async move {
                let answer = bridge::engine::<KafkaRows>(EngineCall::KafkaRows {
                    handle,
                    before,
                    limit: Some(KAFKA_PAGE_ROWS as u64),
                })
                .await;
                loading.set(false);
                match answer {
                    Ok(window) if window.messages.is_empty() => older_gone.set(true),
                    Ok(window) => {
                        expanded.write().clear();
                        older.set(Some(window));
                    }
                    Err(error) => page_note.set(Some(error.message)),
                }
            });
        }
    };
    let paint = use_callback(move |index: usize| {
        let Some(row) = rows.get(index).cloned() else {
            return rsx! {};
        };
        match row {
            ListRow::Gap { count, before } => rsx! {
                GapRow {
                    count,
                    held: handle.is_some(),
                    loading: loading(),
                    gone: older_gone(),
                    note: page_note(),
                    on_load: {
                        let mut load = load.clone();
                        move |()| load(before)
                    },
                }
            },
            ListRow::Message(message) => {
                let key = ListRow::Message(message.clone()).key();
                rsx! {
                    MessageRow {
                        open: expanded.read().contains(&key),
                        handle: handle.clone(),
                        message: *message,
                        offset_minutes,
                        on_toggle: move |()| {
                            let mut open = expanded.write();
                            if !open.remove(&key) {
                                open.insert(key.clone());
                            }
                        },
                    }
                }
            }
        }
    });
    // A read that broke after records arrived keeps them on screen, so its failure goes above them.
    let broke = (!empty)
        .then_some(failure.as_ref())
        .flatten()
        .filter(|_| read.reason.as_deref() != Some(CANCELLED_REASON));
    let (state_class, state_label) = if read.open {
        ("text-ok", READING.to_owned())
    } else if broke.is_some() {
        ("text-danger", FAILED.to_owned())
    } else {
        (
            "text-ink-dim",
            stopped_label(read.reason.as_deref().unwrap_or_default()).to_owned(),
        )
    };
    rsx! {
        div { id: "kafka-read-view", class: "flex min-h-0 flex-1 flex-col",
            "data-open": "{read.open}",
            "data-matched": "{read.matched}",
            div { class: "flex h-tab shrink-0 items-center gap-3 border-b border-line px-2 text-2xs",
                span { id: "kafka-read-state", class: "shrink-0 {state_class}", "{state_label}" }
                span { id: "kafka-read-counts", class: "text-ink-dim tabular-nums",
                    span { class: "text-ink", "{read.matched}" }
                    " kept of "
                    span { class: "text-ink", "{read.scanned}" }
                    " read"
                }
                div { class: "flex-1" }
                if paging {
                    Button {
                        id: "kafka-newest",
                        variant: Variant::Quiet,
                        onclick: move |_| {
                            expanded.write().clear();
                            older.set(None);
                            page_note.set(None);
                        },
                        "{BACK_TO_NEWEST}"
                    }
                }
            }
            if !read.partitions.is_empty() {
                div {
                    id: "kafka-lanes",
                    role: "group",
                    "aria-label": "Partitions",
                    class: "flex shrink-0 items-stretch gap-1 overflow-x-auto border-b border-line px-2 py-1.5",
                    for count in read.partitions.iter().cloned() {
                        {
                            let this = Lane { topic: count.topic.clone(), partition: count.partition };
                            let on = picked.as_ref() == Some(&this);
                            let share = count.matched * 100 / widest;
                            let name = if many_topics {
                                format!("{} {}", count.topic, count.partition)
                            } else {
                                format!("Partition {}", count.partition)
                            };
                            let title = format!("{name}: {} kept of {} read", count.matched, count.scanned);
                            rsx! {
                                button {
                                    key: "{count.topic}/{count.partition}",
                                    r#type: "button",
                                    class: "flex min-w-24 shrink-0 flex-col gap-1 rounded-sm px-2 py-1 text-left hover:bg-hover aria-pressed:bg-selected",
                                    "aria-pressed": "{on}",
                                    "data-lane": "{count.topic}/{count.partition}",
                                    title: "{title}",
                                    onclick: move |_| {
                                        let next = (!on).then(|| this.clone());
                                        expanded.write().clear();
                                        lane.set(next);
                                    },
                                    span { class: "truncate text-2xs text-ink-dim", "{name}" }
                                    span { class: "text-xs text-ink tabular-nums", "{count.matched}" }
                                    span { class: "h-0.5 w-full rounded-full bg-line",
                                        span { class: "block h-full rounded-full bg-accent", style: "width: {share}%" }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if let Some(failure) = broke {
                {
                    let copy = failure_copy(failure, None);
                    rsx! {
                        div { id: "kafka-read-failed", role: "alert", class: "shrink-0 border-b border-line px-2 py-1.5 text-2xs",
                            p { class: "text-danger", "{copy.title}" }
                            p { class: "font-mono break-words text-ink-dim select-text", "{failure.message}" }
                        }
                    }
                }
            }
            if empty {
                match (&failure, read.open, picked.is_some()) {
                    (Some(failure), _, _) => rsx! { ResponseFailure { status: None, failure: failure.clone() } },
                    (None, _, true) => hint(NO_LANE_MESSAGES),
                    (None, true, false) => hint(NO_MESSAGES_YET),
                    (None, false, false) => hint(NO_MESSAGES),
                }
            } else {
                div { class: "flex h-row shrink-0 items-center gap-2 border-b border-line pr-6 pl-7",
                    span { class: "{TIME_COLUMN} {COLUMN_HEAD}", "Time" }
                    span { class: "{PARTITION_COLUMN} {COLUMN_HEAD}", "Partition" }
                    span { class: "{OFFSET_COLUMN} {COLUMN_HEAD}", "Offset" }
                    span { class: "{KEY_COLUMN} {COLUMN_HEAD}", "Key" }
                    span { class: "min-w-0 flex-1 {COLUMN_HEAD}", "Value" }
                }
                VirtualRows { id: "kafka-messages", keys, expanded, row: paint }
            }
        }
    }
}

#[component]
fn GapRow(
    count: u64,
    held: bool,
    loading: bool,
    gone: bool,
    note: Option<String>,
    on_load: EventHandler<()>,
) -> Element {
    let label = if count == 0 {
        UNCOUNTED_OLDER.to_string()
    } else {
        count_label(count, "older record", "older records")
    };
    rsx! {
        div { class: "flex h-row items-center gap-2 border-b border-line/50 pl-7 text-2xs", "data-gap": "{count}",
            span { class: "text-ink-faint tabular-nums", "{label}" }
            // Records the ring dropped never come back; a failed ask may, so its button stays.
            if gone {
                span { class: "text-ink-dim", "data-older-note": "", "{OLDER_GONE}" }
            } else if held {
                button {
                    r#type: "button",
                    class: "rounded-sm px-1.5 text-accent hover:bg-hover disabled:text-ink-faint",
                    disabled: loading,
                    "data-load-older": "",
                    onclick: move |_| on_load.call(()),
                    if loading { "{LOADING_OLDER}" } else { "{LOAD_OLDER}" }
                }
                if let Some(note) = note {
                    span { class: "text-danger", "data-older-note": "", "{note}" }
                }
            }
        }
    }
}

#[component]
fn MessageRow(
    message: KafkaMessageRow,
    handle: Option<String>,
    open: bool,
    offset_minutes: i32,
    on_toggle: EventHandler<()>,
) -> Element {
    let caret = format!(
        "shrink-0 transition-transform duration-(--duration-glyph) ease-out text-glyph{}",
        if open { " rotate-90" } else { "" }
    );
    let (key, key_quiet) = match &message.key {
        None => (String::new(), true),
        some => preview_text(some.as_ref()),
    };
    let (value, value_quiet) = preview_text(message.value.as_ref());
    let time = frame_time(message.timestamp_ms as f64, offset_minutes);
    let quiet = |faint: bool| if faint { "text-ink-faint" } else { "text-ink" };
    rsx! {
        div { class: "border-b border-line/50", "data-seq": "{message.seq}", "data-partition": "{message.partition}",
            button {
                r#type: "button",
                class: "flex h-row w-full items-center gap-2 px-2 text-left hover:bg-hover",
                "aria-expanded": "{open}",
                onclick: move |_| on_toggle.call(()),
                {glyph(icons::INBOUND, ARROW_SIZE, "shrink-0 text-method-kafka")}
                span { class: "{TIME_COLUMN} font-mono text-2xs text-ink-faint", "{time}" }
                span { class: "{PARTITION_COLUMN} font-mono text-2xs text-ink-dim tabular-nums", "{message.partition}" }
                span { class: "{OFFSET_COLUMN} font-mono text-2xs text-ink-dim tabular-nums", "{message.offset}" }
                span { class: "{KEY_COLUMN} truncate font-mono text-2xs {quiet(key_quiet)}", "{key}" }
                span { class: "min-w-0 flex-1 truncate font-mono text-2xs {quiet(value_quiet)}", "{value}" }
                {glyph(icons::CARET_RIGHT, CARET_SIZE, &caret)}
            }
            if open {
                RecordDetail { handle, message: message.clone() }
            }
        }
    }
}

/// The row's record as JSON from its preview, for when the engine cannot give the whole one.
fn preview_json(message: &KafkaMessageRow) -> Value {
    let part = |preview: Option<&KafkaPreview>| match preview {
        None => Value::Null,
        Some(preview) => serde_json::from_str(&preview.text).unwrap_or_else(|_| Value::String(preview.text.clone())),
    };
    let headers: Map<String, Value> = message
        .headers
        .iter()
        .map(|header| (header.key.clone(), Value::String(header.value.text.clone())))
        .collect();
    json!({
        "topic": message.topic,
        "partition": message.partition,
        "offset": message.offset,
        "timestamp": message.timestamp_ms,
        "key": part(message.key.as_ref()),
        "value": part(message.value.as_ref()),
        "headers": headers,
    })
}

/// One record whole: read from the engine's kept records, a spilled value from disk.
#[component]
fn RecordDetail(handle: Option<String>, message: KafkaMessageRow) -> Element {
    let store = use_context::<AppearanceStore>();
    let variant = use_memo(move || (store.preferences)().theme().variant);
    let seq = message.seq;
    let whole = use_resource(use_reactive!(|handle| async move {
        let handle = handle?;
        Some(bridge::engine::<Value>(EngineCall::KafkaRecord { handle, seq }).await)
    }));
    let (record, note) = match &*whole.read() {
        Some(Some(Ok(record))) => (record.clone(), None),
        Some(Some(Err(_))) | Some(None) => (preview_json(&message), Some(NOT_HELD)),
        None => (preview_json(&message), None),
    };
    let text = stringify_pretty(&record);
    let lines = text.lines().count().clamp(1, DETAIL_MAX_LINES);
    let height = editor_box_height(lines);
    rsx! {
        div { class: "flex flex-col gap-1 pt-0.5 pr-2 pb-2 pl-7", "data-record": "{seq}",
            if let Some(note) = note {
                p { class: "text-2xs text-ink-faint", "{note}" }
            }
            div {
                class: "flex flex-col overflow-hidden rounded-sm border border-line bg-canvas",
                style: "height: {height}",
                CodeEditor { doc: text, variant, language: CodeLanguage::Json, read_only: true, on_event: |_| {} }
            }
        }
    }
}

/// What a producer wrote: where the record landed first, every record when there are several.
#[component]
pub fn ProducerResult(node_id: String, body: String) -> Element {
    let written = written_records(&body);
    let Some(last) = written.last().cloned() else {
        return hint(NOTHING_WRITTEN);
    };
    let offset_minutes = dom::utc_offset_minutes();
    let time = last
        .timestamp
        .map(|at| frame_time(at as f64, offset_minutes))
        .unwrap_or_default();
    rsx! {
        div { id: "kafka-written", class: "flex min-h-0 flex-1 flex-col overflow-auto",
            div { class: "flex shrink-0 flex-wrap items-end gap-x-8 gap-y-3 border-b border-line p-gutter",
                div { class: "flex flex-col",
                    span { class: FIGURE_LABEL, "Partition" }
                    span { id: "kafka-written-partition", class: FIGURE, "{last.partition}" }
                }
                div { class: "flex flex-col",
                    span { class: FIGURE_LABEL, "Offset" }
                    span { id: "kafka-written-offset", class: FIGURE, "{last.offset}" }
                }
                div { class: "flex min-w-0 flex-col gap-0.5 pb-1 text-xs",
                    span { class: "truncate font-mono text-ink", "{last.topic}" }
                    span { class: "flex gap-3 text-ink-dim",
                        if !last.key.is_empty() {
                            span { class: "truncate font-mono", "key {last.key}" }
                        }
                        if !time.is_empty() {
                            span { class: "font-mono tabular-nums", "{time}" }
                        }
                    }
                }
                div { class: "ml-auto pb-0.5",
                    ReadFromOffset { node_id: node_id.clone(), written: last.clone(), id: "kafka-read-from" }
                }
            }
            if written.len() > 1 {
                table { class: "w-full border-collapse text-2xs",
                    thead {
                        tr { class: "border-b border-line text-ink-faint",
                            th { class: "px-2 py-1 text-left font-normal", "Topic" }
                            th { class: "px-2 py-1 text-right font-normal", "Partition" }
                            th { class: "px-2 py-1 text-right font-normal", "Offset" }
                            th { class: "px-2 py-1 text-left font-normal", "Key" }
                            th { class: "px-2 py-1" }
                        }
                    }
                    tbody {
                        for (at , record) in written.iter().cloned().enumerate() {
                            tr { key: "{at}", class: "border-b border-line/50",
                                td { class: "px-2 py-1 font-mono text-ink", "{record.topic}" }
                                td { class: "px-2 py-1 text-right font-mono text-ink tabular-nums", "{record.partition}" }
                                td { class: "px-2 py-1 text-right font-mono text-ink tabular-nums", "{record.offset}" }
                                td { class: "px-2 py-1 font-mono text-ink-dim", "{record.key}" }
                                td { class: "px-2 py-1 text-right",
                                    ReadFromOffset { node_id: node_id.clone(), written: record }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// A new consumer beside the producer, reading the record's partition from its offset, saved and
/// opened so Send reads it back.
#[component]
fn ReadFromOffset(node_id: String, written: Written, #[props(default)] id: Option<String>) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    rsx! {
        Button {
            id,
            variant: Variant::Neutral,
            onclick: move |_| {
                let tree = workspace.tree.peek();
                let Some(node) = tree.get(&node_id) else {
                    return;
                };
                let Some(parent_id) = node.parent_id.clone() else {
                    return;
                };
                let name = read_from_name(&node.name, &written, |name| tree.has_child(&parent_id, name));
                drop(tree);
                let producer = workspace.tabs.peek().get(&node_id).and_then(|tab| tab.data()).unwrap_or_default();
                session.create_saved_and_open(
                    workspace,
                    MutateOp::CreateRequest { parent_id, name, kind: RequestKind::KafkaConsumer, order: None },
                    consumer_at(&producer, &written),
                );
            },
            "{READ_FROM_OFFSET}"
        }
    }
}
