//! `panes/ConsoleDrawer.tsx`: every request sent, script log and `pm.sendRequest`, in the order
//! they happened, across runs. It follows the bottom while the reader is there.

use dioxus::prelude::*;
use futures_util::FutureExt;
use protocol::{ConsoleLevel, ConsoleLine, HeaderPairs, SentRequest, SideRequestRecord};

use crate::controls::{CopyButton, CopyRead, IconButton};
use crate::dom;
use crate::icons::{self, CARET_SIZE, ICON_SIZE, glyph};
use crate::model::body::format_bytes;
use crate::model::format::stringify_pretty;
use crate::model::response::{
    ConsoleRow, call_status, clamp_body, duration_of, format_duration, level_tone, show_all_label, side_request_status,
    status_tone, tone_class,
};
use crate::model::runs::RequestRun;
use crate::motion;
use crate::session::{SessionStore, open_node};
use crate::workspace::WorkspaceStore;

const EMPTY_HINT: &str = "Nothing has been sent yet. Requests, script logs and pm.sendRequest calls appear here.";
const LIST: &str = "#console-list";
/// Within this many pixels of the bottom, a new row scrolls the list with it.
const FOLLOW_THRESHOLD_PX: f64 = 40.0;
const CAUSED_INDENT: &str = "py-1 pr-2 pl-7";
const SHOW_LESS: &str = "Show less";
const TRUNCATED_NOTE: &str = "The engine kept only this much. Open the response pane.";

fn level_name(level: ConsoleLevel) -> &'static str {
    match level {
        ConsoleLevel::Log => "log",
        ConsoleLevel::Info => "info",
        ConsoleLevel::Warn => "warn",
        ConsoleLevel::Error => "error",
        ConsoleLevel::Debug => "debug",
    }
}

#[component]
pub fn ConsoleDrawer() -> Element {
    let session = use_context::<SessionStore>();
    let mut pinned = use_signal(|| true);
    let rows = session.runs.read().console_rows();
    let count = rows.len();

    use_effect(move || {
        let _ = session.runs.read().console_len();
        if *pinned.peek() {
            dom::scroll_to_bottom(LIST);
        }
    });

    rsx! {
        div { id: "console-drawer", class: "flex h-full min-h-0 flex-col bg-panel",
            div { class: "flex h-tab shrink-0 items-center gap-2 border-b border-line px-2",
                span { class: "text-2xs tracking-wide text-ink-dim uppercase", "Console" }
                if count > 0 {
                    span { id: "console-count", class: "text-2xs text-ink-faint", "{count}" }
                }
                div { class: "flex-1" }
                IconButton {
                    id: "console-clear",
                    label: "Clear the console",
                    onclick: move |_| {
                        let mut runs = session.runs;
                        runs.write().clear_console();
                    },
                    {glyph(icons::CLEAR, ICON_SIZE, "")}
                }
                IconButton {
                    id: "console-hide",
                    label: "Hide the console",
                    onclick: move |_| {
                        let mut open = session.console_open;
                        open.set(false);
                    },
                    {glyph(icons::CLOSE, ICON_SIZE, "")}
                }
            }
            if rows.is_empty() {
                p { class: "p-gutter text-xs text-ink-faint", "{EMPTY_HINT}" }
            } else {
                div {
                    id: "console-list",
                    class: "min-h-0 flex-1 overflow-y-auto overscroll-contain",
                    onscroll: move |_| {
                        let near = dom::distance_from_bottom(LIST).is_none_or(|distance| distance <= FOLLOW_THRESHOLD_PX);
                        if near != *pinned.peek() {
                            pinned.set(near);
                        }
                    },
                    for row in rows {
                        {console_row(session, row)}
                    }
                }
            }
        }
    }
}

fn console_row(session: SessionStore, row: ConsoleRow) -> Element {
    match row {
        ConsoleRow::Line { seq, line, .. } => rsx! {
            LineRow { key: "{seq}", line }
        },
        ConsoleRow::SideRequest { seq, summary, .. } => rsx! {
            SideRequestRow { key: "{seq}", summary }
        },
        ConsoleRow::Call { seq, item_key, .. } => {
            let request = session.runs.read().request(&item_key).cloned();
            match request {
                Some(request) => rsx! {
                    CallRow { key: "{seq}", item_key, request }
                },
                None => rsx! {},
            }
        }
    }
}

#[component]
pub(crate) fn LineRow(line: ConsoleLine) -> Element {
    let tone = tone_class(level_tone(line.level));
    rsx! {
        div { class: "flex items-baseline gap-2 {CAUSED_INDENT} select-text", "data-console": "line",
            span { class: "w-10 shrink-0 text-2xs {tone}", "{level_name(line.level)}" }
            span { class: "w-28 shrink-0 truncate text-2xs text-ink-faint", "{line.origin.label}" }
            span { class: "min-w-0 font-mono text-2xs break-words whitespace-pre-wrap text-ink", "{line.text}" }
        }
    }
}

#[component]
fn SideRequestRow(summary: SideRequestRecord) -> Element {
    let tone = if summary.ok { "text-ok" } else { "text-danger" };
    rsx! {
        div { class: "flex items-baseline gap-2 {CAUSED_INDENT} select-text", "data-console": "side-request",
            span { class: "shrink-0 font-mono text-2xs {tone}", "{summary.method}" }
            span { class: "min-w-0 font-mono text-2xs break-all text-ink-dim", "{summary.url}" }
            span { class: "ml-auto shrink-0 font-mono text-2xs text-ink-faint", "{side_request_status(&summary)}" }
            span { class: "shrink-0 text-2xs text-ink-faint", "{format_duration(summary.duration_ms)}" }
        }
    }
}

const CARET_MOTION: &str = "shrink-0 transition-transform duration-(--duration-glyph) ease-out";
/// Transparent rather than `hidden` until hovered: it keeps its room, so the status and duration
/// do not jump left as the pointer crosses rows, and it stays reachable with Tab.
const OPEN_ACTION: &str = "shrink-0 opacity-0 group-hover:opacity-100 focus-within:opacity-100";
const OPEN_LABEL: &str = "Open request";
/// Shown over a body's heading while the pointer is on the body.
const COPY_ACTION: &str = "absolute -top-1 right-0 opacity-0 group-hover/body:opacity-100 focus-within:opacity-100";

#[component]
fn CallRow(item_key: String, request: RequestRun) -> Element {
    let session = use_context::<SessionStore>();
    let workspace = use_context::<WorkspaceStore>();
    let expanded = session.runs.read().is_expanded(&item_key);
    let head = request.head.as_ref();
    let status = call_status(head);
    let status_class = head.map_or("", |head| tone_class(status_tone(&head.status)));
    let duration = duration_of(head).map(format_duration);
    let label = request.target.clone().unwrap_or_else(|| request.name.clone());
    let caret = format!("{CARET_MOTION}{}", if expanded { " rotate-90" } else { "" });
    // Mounted from `expanded`, but unmounted only once its shut animation has run: the detail
    // opens and closes by height in both directions, as `AnimatePresence` does around it.
    let mut present = use_signal(|| expanded);
    let mut detail = use_signal(|| None::<web_sys::Element>);
    let mut shutting = use_signal(|| None::<motion::Running>);
    let mut turn = use_signal(|| 0_u32);
    use_effect(use_reactive!(|expanded| {
        let this_turn = *turn.peek() + 1;
        turn.set(this_turn);
        if expanded {
            // Opened again mid-shut: stop the shut and open from where it got to.
            if let Some(running) = shutting.write().take() {
                running.cancel();
                if let Some(element) = detail.peek().as_ref() {
                    motion::open_height(element);
                }
            } else if !*present.peek() {
                present.set(true);
            }
        } else if *present.peek() {
            let element = detail.peek().clone();
            shutting.set(element.as_ref().and_then(motion::shut_height));
            spawn(async move {
                dom::sleep(motion::DETAIL_MS).await;
                if *turn.peek() == this_turn {
                    shutting.set(None);
                    detail.set(None);
                    present.set(false);
                }
            });
        }
    }));
    let toggle_key = item_key.clone();
    let focus_key = item_key.clone();
    let node_id = request.node_id.clone();
    rsx! {
        div { class: "px-2", "data-console": "call",
            // The target is text, not a button, so it can be selected and copied; opening the
            // request moved to its own icon, as in History.
            div { class: "group flex items-center gap-2",
                button {
                    r#type: "button",
                    class: "shrink-0 text-glyph",
                    "aria-expanded": "{expanded}",
                    "aria-label": if expanded { "Collapse this call" } else { "Expand this call" },
                    onclick: move |_| {
                        let mut runs = session.runs;
                        runs.write().toggle_call(&toggle_key);
                    },
                    {glyph(icons::CARET_RIGHT, CARET_SIZE, &caret)}
                }
                div { class: "flex min-w-0 flex-1 items-baseline gap-2 py-1",
                    span { class: "min-w-0 cursor-text font-mono text-2xs break-all text-ink select-text", "{label}" }
                    if let Some(status) = status {
                        span { class: "ml-auto shrink-0 font-mono text-2xs {status_class}", "{status}" }
                    }
                    if let Some(duration) = duration {
                        span { class: "shrink-0 text-2xs text-ink-faint", "{duration}" }
                    }
                }
                span { class: OPEN_ACTION,
                    IconButton {
                        label: OPEN_LABEL,
                        onclick: move |_| {
                            let mut runs = session.runs;
                            runs.write().focus(&focus_key);
                            open_node(workspace, &node_id);
                        },
                        {glyph(icons::REQUEST, ICON_SIZE, "")}
                    }
                }
            }
            if present() {
                div {
                    class: "overflow-hidden",
                    onmounted: move |event| {
                        let element = dom::element_of(&event.data());
                        if let Some(element) = element.as_ref() {
                            motion::open_height(element);
                        }
                        detail.set(element);
                    },
                    CallDetail { request }
                }
            }
        }
    }
}

#[component]
fn CallDetail(request: RequestRun) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let (pairs_label, sent_pairs, sent_body) = match &request.sent {
        Some(SentRequest::Http { headers, body, .. }) => {
            ("Request headers", headers.clone(), body.clone().unwrap_or_default())
        }
        Some(SentRequest::Grpc { metadata, message, .. }) => {
            ("Request metadata", metadata.clone(), stringify_pretty(message))
        }
        Some(SentRequest::Kafka { messages, read, .. }) => (
            "Request headers",
            HeaderPairs::new(),
            stringify_pretty(&crate::model::history::kafka_sent(messages, read.as_ref())),
        ),
        Some(SentRequest::Sql { query, params, .. }) => {
            ("Bound values", crate::model::history::sql_params(params), query.clone())
        }
        None => ("Request headers", HeaderPairs::new(), String::new()),
    };
    let response_headers = request
        .head
        .as_ref()
        .map(|head| head.headers.clone())
        .unwrap_or_default();
    let body = request.body.clone();
    let node_id = request.node_id.clone();
    rsx! {
        div { class: "flex flex-col gap-1.5 pt-0.5 pb-2 pl-5 select-text",
            {pairs(pairs_label, &sent_pairs)}
            BodyBlock { label: "Request body", text: sent_body }
            {pairs("Response headers", &response_headers)}
            if let Some(body) = body {
                BodyBlock {
                    label: "Response body",
                    text: body.preview.clone(),
                    bytes: Some(body.byte_length),
                    truncated: body.truncated,
                    on_reveal: move |()| open_node(workspace, &node_id),
                }
            }
        }
    }
}

fn pairs(label: &str, pairs: &HeaderPairs) -> Element {
    if pairs.is_empty() {
        return rsx! {};
    }
    rsx! {
        section {
            h3 { class: "text-2xs text-ink-dim", "{label}" }
            for (at , (key , value)) in pairs.iter().enumerate() {
                p { key: "{at}", class: "font-mono text-2xs break-all text-ink",
                    span { class: "text-ink-faint", "{key}: " }
                    "{value}"
                }
            }
        }
    }
}

#[component]
fn BodyBlock(
    label: &'static str,
    text: String,
    #[props(default)] bytes: Option<u64>,
    #[props(default)] truncated: bool,
    #[props(default)] on_reveal: Option<EventHandler<()>>,
) -> Element {
    let mut whole = use_signal(|| false);
    let clamped = clamp_body(&text);
    if clamped.total_lines == 0 {
        return rsx! {};
    }
    let shown = if whole() { text.clone() } else { clamped.text.clone() };
    // The whole text, not what is shown: a selection can only reach the lines "Show all" revealed.
    let copy: CopyRead = Callback::new(move |()| {
        let text = text.clone();
        async move { Some(text) }.boxed_local()
    });
    let copy_label = format!("Copy {}", label.to_lowercase());
    rsx! {
        section { class: "group/body relative",
            span { class: COPY_ACTION,
                CopyButton { label: copy_label, read: copy }
            }
            h3 { class: "text-2xs text-ink-dim",
                "{label}"
                if let Some(bytes) = bytes {
                    span { class: "text-ink-faint", " · {format_bytes(bytes)}" }
                }
            }
            pre { class: "font-mono text-2xs break-all whitespace-pre-wrap text-ink", "{shown}" }
            if clamped.clamped {
                button {
                    r#type: "button",
                    class: "block text-2xs text-ink-faint hover:text-ink",
                    onclick: move |_| whole.toggle(),
                    if whole() { "{SHOW_LESS}" } else { "{show_all_label(&clamped)}" }
                }
            }
            if let Some(reveal) = on_reveal.filter(|_| truncated) {
                button {
                    r#type: "button",
                    class: "block text-2xs text-ink-faint hover:text-ink",
                    onclick: move |_| reveal.call(()),
                    "{TRUNCATED_NOTE}"
                }
            }
        }
    }
}
