//! `panes/ResponsePane.tsx` and `panes/ResponseFailure.tsx`: the latest run of the open request,
//! as body, headers, cookies, tests and timeline.

use std::rc::Rc;

use dioxus::prelude::*;
use protocol::mock::{ExampleSource, SavedExample};
use protocol::run::{EXIT_BUSINESS, ExitCode};
use protocol::{ConsoleLine, FailureStage, HeaderPairs, ResponseFailure as Failure, ResponseHead, SentRequest, Status};
use serde_json::{Map, Value};

use crate::body_viewer::BodyViewer;
use crate::console_drawer::LineRow;
use crate::controls::{Banner, BannerTone, TabTrigger, Variant, button_class, hint, status_tag};
use crate::dom;
use crate::editor::CodeEditor;
use crate::icons::{self, CARET_SIZE, glyph};
use crate::kafka_view::{ConsumerView, ProducerResult};
use crate::mock_pane::{ExampleFrom, ask_example, saved_line};
use crate::model::body::{CodeLanguage, format_bytes};
use crate::model::format::stringify_pretty;
use crate::model::history::{cut_note, entry_run};
use crate::model::mock::example_requests;
use crate::model::protos::OpenAt;
use crate::model::response::{
    ELAPSED_TICK_MS, KAFKA_WRITTEN, Tone, build_part, build_part_label, duration_of, elapsed_ms, exit_label, exit_tone,
    failure_copy, failure_text, format_duration, headers_ms_of, is_clean_exit, parse_set_cookie, settled_ms, test_tone,
    test_totals, tone_class, tone_tag_class, waited_ms, warning_headline,
};
use crate::model::runs::{RequestRun, RequestStatus};
use crate::model::sql::{SQL_CONTENT_TYPE, SqlGrid};
use crate::model::stream::{frame_tally, message_tally, stream_content_type};
use crate::open_file::OpenFileButton;
use crate::past_responses::{PastPicker, use_past_responses};
use crate::session::SessionStore;
use crate::shell::AppearanceStore;
use crate::sql_view::SqlResultView;
use crate::stream_viewer::StreamViewer;
use crate::workspace::WorkspaceStore;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResponseTab {
    Body,
    Headers,
    Cookies,
    Tests,
    Timeline,
    Console,
}

const TABS: [(ResponseTab, &str); 6] = [
    (ResponseTab::Body, "Body"),
    (ResponseTab::Headers, "Headers"),
    (ResponseTab::Cookies, "Cookies"),
    (ResponseTab::Tests, "Tests"),
    (ResponseTab::Timeline, "Timeline"),
    (ResponseTab::Console, "Console"),
];

const IDLE_HINT: &str = "Send this request to see the response.";
const RUNNING_HINT: &str = "Running…";
const NO_HEADERS_HINT: &str = "The response carried no headers.";
const NO_COOKIES_HINT: &str = "The response set no cookies.";
const NO_TESTS_HINT: &str = "This request ran no assertions.";
const NO_BODY_HINT: &str = "This request returned no body.";
const NOTHING_SENT: &str = "Nothing was sent.";
const NOT_SENT: &str = "Not sent";
const NO_CONSOLE_HINT: &str = "The scripts logged nothing.";
const KAFKA_BODY_LABEL: &str = "Records";
const SQL_BODY_LABEL: &str = "Rows";
const SOLE_REQUEST: usize = 1;
const PART_TAG: &str = "shrink-0 rounded-sm px-1.5 py-px font-mono text-2xs";
const PANE: &str = "flex min-h-0 flex-1 flex-col focus:outline-none";

/// The response section a request tab shows, kept by whatever outlives one request's exchange:
/// Electron's `ResponsePane` is not remounted when the active tab changes, so the section the
/// reader was on stays picked across tabs.
#[derive(Clone, Copy)]
pub struct ResponseTabMemory(pub Signal<ResponseTab>);

impl ResponseTabMemory {
    pub fn new() -> Self {
        Self(Signal::new(ResponseTab::Body))
    }
}

#[component]
pub fn ResponsePane(node_id: String) -> Element {
    let session = use_context::<SessionStore>();
    let runs = session.runs.read();
    let run = runs.latest_for(&node_id).cloned();
    // A run's warnings are the run's, not one request's: only a send of this request alone can
    // lay them on its response.
    let warnings = run
        .as_ref()
        .and_then(|latest| runs.run(&latest.run_id))
        .filter(|whole| whole.done && whole.items.len() == SOLE_REQUEST)
        .map(|whole| whole.warnings.clone())
        .unwrap_or_default();
    drop(runs);
    let remembered = try_use_context::<ResponseTabMemory>().map(|memory| memory.0);
    let past = use_past_responses(&node_id);
    let live = run.as_ref().map(|run| run.run_id.clone());
    if let Some(entry) = past.shown(&node_id, live.as_deref()) {
        let id = entry.row.id;
        let note = entry
            .body
            .as_ref()
            .and_then(|body| cut_note(body.stored, body.byte_length));
        return rsx! {
            ResponseView {
                run: Some(entry_run(&entry)),
                remembered,
                group: "response-sections",
                history: Some(id),
                console: entry.console,
                note,
                PastPicker { node_id, live, past }
            }
        };
    }
    if run.is_none() && past.any(&node_id) {
        // Not sent since the app opened, but sent before: the earlier responses are a pick away.
        return rsx! {
            div { id: "response-pane", class: "relative flex min-h-0 flex-1 flex-col",
                div { class: "flex h-tab shrink-0 items-center justify-end gap-2 border-b border-line pr-2",
                    PastPicker { node_id, live, past }
                }
                {hint(IDLE_HINT)}
            }
        };
    }
    let saving = run
        .clone()
        .filter(|run| run.status != RequestStatus::Running && run.stream.is_none());
    rsx! {
        ResponseView { run, warnings, remembered, group: "response-sections",
            if let Some(run) = saving {
                SaveExample { node_id: node_id.clone(), run }
            }
            PastPicker { node_id, live, past }
        }
    }
}

/// `Save as example` on an HTTP response: the request's own request part, this response's status,
/// headers and body, under a name the reader gives.
#[component]
fn SaveExample(node_id: String, run: RequestRun) -> Element {
    let session = use_context::<SessionStore>();
    let workspace = use_context::<WorkspaceStore>();
    let saved = use_signal(|| None::<SavedExample>);
    let Some(head) = run.head.clone() else {
        return rsx! {};
    };
    let Status::Code(status) = head.status else {
        return rsx! {};
    };
    let nodes = workspace.base.read().clone();
    let requests: Vec<(String, String)> = example_requests(&nodes)
        .into_iter()
        .filter(|(id, _)| *id == node_id)
        .collect();
    if requests.is_empty() {
        return rsx! {};
    }
    let body = run.body.as_ref().map(|body| body.handle.clone());
    let name = format!("{status} {}", run.name);
    let save = move |_| {
        let headers = head.headers.clone();
        let body = body.clone();
        let from: ExampleFrom = Rc::new(move |_| ExampleSource::Response {
            status,
            status_text: None,
            headers: headers.clone(),
            body: body.clone(),
        });
        ask_example(
            session,
            requests.clone(),
            node_id.clone(),
            name.clone(),
            None,
            from,
            saved,
        );
    };
    rsx! {
        button {
            id: "response-save-example",
            r#type: "button",
            class: button_class(Variant::Quiet, None),
            title: saved().map(|saved| saved_line(&saved)).unwrap_or_default(),
            "data-saved": saved().map(|saved| saved.file).unwrap_or_default(),
            onclick: save,
            if saved().is_some() { "Saved" } else { "Save as example" }
        }
    }
}

/// One request's response, wherever it came from: a request tab's latest send, the item the
/// runner has focused, or an entry of request history. The runner's detail is this same view, so
/// the eleventh iteration of a request gets the same headers, cookies and assertions as any other.
///
/// `history` names the history entry the run was read from, so its body is read from history;
/// `console` is the lines a history entry kept, the only place the view shows them; `note` is a
/// quiet fact for the summary; `children` sit after the summary.
#[component]
pub fn ResponseView(
    run: Option<RequestRun>,
    #[props(default)] warnings: Vec<String>,
    #[props(default)] remembered: Option<Signal<ResponseTab>>,
    #[props(default)] group: Option<&'static str>,
    #[props(default)] history: Option<i64>,
    #[props(default)] console: Vec<ConsoleLine>,
    #[props(default)] note: Option<String>,
    children: Element,
) -> Element {
    let local = use_signal(|| ResponseTab::Body);
    let mut tab = remembered.unwrap_or(local);
    let Some(run) = run else {
        return rsx! {
            div { id: "response-pane", class: "relative flex min-h-0 flex-1 flex-col",
                {hint(IDLE_HINT)}
            }
        };
    };
    let running = run.status == RequestStatus::Running;
    if !running
        && run.tests.is_empty()
        && let Some(failure) = run
            .failure
            .clone()
            .filter(|failure| failure.stage == FailureStage::Build)
    {
        return rsx! { NotSent { run_id: run.run_id.clone(), failure } };
    }
    let has_console = !console.is_empty();
    let kafka = run.kafka.is_some() || matches!(run.sent, Some(SentRequest::Kafka { .. }));
    let sql = matches!(run.sent, Some(SentRequest::Sql { .. }));
    // A database answers with rows, not headers or cookies.
    let headless = kafka || sql;
    let current = match tab() {
        ResponseTab::Console if !has_console => ResponseTab::Body,
        ResponseTab::Headers | ResponseTab::Cookies if headless => ResponseTab::Body,
        picked => picked,
    };
    rsx! {
        div {
            id: "response-pane",
            class: "relative flex min-h-0 flex-1 flex-col",
            "data-run": "{run.run_id}",
            "data-status": if running { "running" } else { "done" },
            if running {
                div { class: "inflight-bar" }
            }
            div { class: "flex shrink-0 items-center gap-2 border-b border-line pr-2",
                div {
                    role: "tablist",
                    "aria-label": "Response sections",
                    class: "flex min-w-0 flex-1 items-center overflow-x-auto px-1",
                    for (each , label) in TABS
                        .into_iter()
                        .filter(|(each, _)| has_console || *each != ResponseTab::Console)
                        .filter(|(each, _)| !headless || !matches!(each, ResponseTab::Headers | ResponseTab::Cookies))
                        .map(|(each, label)| (each, match each {
                            ResponseTab::Body if kafka => KAFKA_BODY_LABEL,
                            ResponseTab::Body if sql => SQL_BODY_LABEL,
                            _ => label,
                        }))
                    {
                        TabTrigger {
                            key: "{label}",
                            id: format!("response-tab-{}", label.to_lowercase()),
                            group,
                            label,
                            active: each == current,
                            count: match each {
                                ResponseTab::Tests if !run.tests.is_empty() => Some(run.tests.len()),
                                ResponseTab::Console => Some(console.len()),
                                _ => None,
                            },
                            onclick: move |_| tab.set(each),
                        }
                    }
                }
                // The picker before the facts, so going back to the latest never moves it.
                {children}
                Summary { run: run.clone(), note }
            }
            if let Some(headline) = warning_headline(&warnings) {
                div { id: "response-warnings", class: "flex shrink-0 flex-col",
                    Banner { tone: BannerTone::Warn, message: headline, details: warnings.clone() }
                }
            }
            div { class: PANE, role: "tabpanel",
                match current {
                    ResponseTab::Body => body(&run, running, history),
                    ResponseTab::Headers => headers(run.head.as_ref()),
                    ResponseTab::Cookies => cookies(run.head.as_ref()),
                    ResponseTab::Tests => tests(&run),
                    ResponseTab::Timeline => rsx! { Timeline { run: run.clone() } },
                    ResponseTab::Console => console_lines(&console),
                }
            }
        }
    }
}

/// A request that failed before it was sent has no body, headers, cookies or timeline to show,
/// so the sections give way to what stopped it and the part of the request it was about.
#[component]
fn NotSent(run_id: String, failure: Failure) -> Element {
    let part = build_part(&failure.message);
    rsx! {
        div {
            id: "response-pane",
            class: "relative flex min-h-0 flex-1 flex-col",
            "data-run": "{run_id}",
            "data-status": "done",
            // The tab row's own height, so the failure sits where the body would and nothing jumps.
            div { class: "shrink-0 border-b border-line",
                div { id: "response-not-sent", class: "flex h-tab items-center gap-2 px-3.5 text-xs",
                    span { class: "text-ink-dim", "{NOT_SENT}" }
                    if let Some(part) = part {
                        span { id: "response-build-part", class: "{PART_TAG} {tone_tag_class(Tone::Danger)}", "{build_part_label(part)}" }
                    }
                }
            }
            div { class: PANE,
                ResponseFailure { status: None, failure }
            }
        }
    }
}

fn body(run: &RequestRun, running: bool, history: Option<i64>) -> Element {
    // A read that opened is drawn even when it ends in a failure: the counts and the partitions
    // say what it saw, and a read that kept nothing fails with why.
    if let Some(read) = &run.kafka {
        let failure = run.failure.clone();
        return rsx! {
            for key in std::iter::once(run.run_id.clone()) {
                ConsumerView { key: "{key}", read: read.clone(), failure: failure.clone() }
            }
        };
    }
    if let Some(failure) = &run.failure {
        let status = run.head.as_ref().map(|head| head.status.clone());
        return rsx! { ResponseFailure { status, failure: failure.clone() } };
    }
    if let Some(stream) = &run.stream {
        let content_type = run
            .head
            .as_ref()
            .and_then(|head| stream_content_type(&head.headers))
            .map(str::to_owned);
        let grpc = is_grpc(run);
        return rsx! { StreamViewer { stream: stream.clone(), content_type, grpc } };
    }
    if let (Some(body), Some(head)) = (&run.body, &run.head)
        && head.status == Status::Name(KAFKA_WRITTEN.to_owned())
        && history.is_none()
        && !body.truncated
    {
        return rsx! { ProducerResult { node_id: run.node_id.clone(), body: body.preview.clone() } };
    }
    // A preview cut short is not whole JSON, so a very wide result falls back to the viewer,
    // which windows the whole body.
    if let Some(body) = &run.body
        && !body.truncated
        && body.content_type.as_deref() == Some(SQL_CONTENT_TYPE)
        && let Some(grid) = SqlGrid::parse(&body.preview)
    {
        return rsx! {
            for handle in std::iter::once(body.handle.clone()) {
                SqlResultView { key: "{handle}", grid: grid.clone(), run_id: run.run_id.clone(), history }
            }
        };
    }
    match &run.body {
        None => hint(if running { RUNNING_HINT } else { NO_BODY_HINT }),
        // Keyed on the handle: a new body is a new viewer, with its own window and its own find.
        Some(body) => rsx! {
            for handle in std::iter::once(body.handle.clone()) {
                div { key: "{handle}", class: "body-enter flex min-h-0 flex-1 flex-col",
                    BodyViewer { body: body.clone(), history }
                }
            }
        },
    }
}

fn refused_sql(run: &RequestRun, code: ExitCode) -> bool {
    code == EXIT_BUSINESS && matches!(run.sent, Some(SentRequest::Sql { .. }))
}

#[component]
fn Summary(run: RequestRun, note: Option<String>) -> Element {
    let running = run.status == RequestStatus::Running;
    rsx! {
        div { id: "response-summary", class: "flex shrink-0 items-center gap-2 text-2xs",
            if running {
                span { class: "text-ink-faint", "{RUNNING_HINT}" }
            }
            if let Some(status) = run.settled_status() {
                {status_tag(status)}
            }
            if let Some(code) = &run.return_code {
                span { class: "font-mono text-ink-dim",
                    "return_code "
                    span { class: "text-ink", "{code}" }
                }
            }
            if running {
                Ticking { started_at: run.started_at }
            } else if let Some(ms) = settled_ms(run.head.as_ref(), waited_ms(run.started_at, run.finished_at)) {
                span { id: "response-elapsed", class: "text-ink-dim tabular-nums", "{format_duration(ms)}" }
            }
            if let Some(stream) = &run.stream {
                // A gRPC stream's count heads its viewer; the summary reads as a unary call's.
                if !is_grpc(&run) {
                    span { class: "text-ink-dim", "{frame_tally(stream.total)}" }
                }
                span { class: "text-ink-dim tabular-nums", "{format_bytes(stream.byte_length)}" }
            } else if let Some(body) = &run.body {
                span { id: "response-size", class: "text-ink-dim", "{format_bytes(body.byte_length)}" }
            }
            // A refused SQL statement exits 3 like a gRPC return code; its ERROR tag already says it.
            if let Some(code) = run.exit_code.filter(|code| !is_clean_exit(*code) && !refused_sql(&run, *code)) {
                span { class: tone_class(exit_tone(code)), "{exit_label(code)}" }
            }
            if let Some(note) = note {
                span { id: "response-note", class: "text-ink-faint", "{note}" }
            }
        }
    }
}

/// The clock while a request runs: it repaints itself every tick and nothing else does.
#[component]
fn Ticking(started_at: f64) -> Element {
    let mut now = use_signal(dom::epoch_ms);
    use_future(move || async move {
        loop {
            dom::sleep(ELAPSED_TICK_MS).await;
            now.set(dom::epoch_ms());
        }
    });
    rsx! {
        span { id: "response-elapsed", class: "text-ink-dim tabular-nums",
            "{format_duration(elapsed_ms(started_at, now()))}"
        }
    }
}

fn console_lines(lines: &[ConsoleLine]) -> Element {
    if lines.is_empty() {
        return hint(NO_CONSOLE_HINT);
    }
    rsx! {
        div { class: "min-h-0 flex-1 overflow-auto py-1 select-text",
            for (at , line) in lines.iter().enumerate() {
                LineRow { key: "{at}", line: line.clone() }
            }
        }
    }
}

fn headers(head: Option<&ResponseHead>) -> Element {
    match head {
        Some(head) => pairs(&head.headers, NO_HEADERS_HINT),
        None => hint(NO_HEADERS_HINT),
    }
}

/// Name and value rows, as response headers show; `empty` when there are none.
pub(crate) fn pairs(pairs: &HeaderPairs, empty: &str) -> Element {
    if pairs.is_empty() {
        return hint(empty);
    }
    rsx! {
        div { class: "min-h-0 flex-1 overflow-auto",
            for (at , (name , value)) in pairs.iter().enumerate() {
                div {
                    key: "{at}",
                    class: "flex items-start gap-3 border-b border-line px-2 py-1.5 select-text hover:bg-hover",
                    span { class: "w-52 shrink-0 font-mono text-2xs break-all text-ink-dim", "{name}" }
                    span { class: "min-w-0 font-mono text-2xs break-all text-ink", "{value}" }
                }
            }
        }
    }
}

fn cookies(head: Option<&ResponseHead>) -> Element {
    let rows = head.map(|head| parse_set_cookie(&head.headers)).unwrap_or_default();
    if rows.is_empty() {
        return hint(NO_COOKIES_HINT);
    }
    rsx! {
        div { class: "min-h-0 flex-1 overflow-auto",
            for (at , cookie) in rows.into_iter().enumerate() {
                div { key: "{at}", class: "border-b border-line px-2 py-1.5",
                    div { class: "flex items-baseline gap-2",
                        span { class: "font-mono text-2xs text-ink", "{cookie.name}" }
                        span { class: "min-w-0 truncate font-mono text-2xs text-ink-dim", "{cookie.value}" }
                    }
                    div { class: "mt-0.5 flex flex-wrap gap-x-3 text-2xs text-ink-faint",
                        if !cookie.domain.is_empty() {
                            span { "domain {cookie.domain}" }
                        }
                        if !cookie.path.is_empty() {
                            span { "path {cookie.path}" }
                        }
                        if !cookie.expires.is_empty() {
                            span { "expires {cookie.expires}" }
                        }
                        if !cookie.same_site.is_empty() {
                            span { "samesite {cookie.same_site}" }
                        }
                        if cookie.http_only {
                            span { "httponly" }
                        }
                        if cookie.secure {
                            span { "secure" }
                        }
                    }
                }
            }
        }
    }
}

fn tests(run: &RequestRun) -> Element {
    if run.tests.is_empty() {
        return hint(NO_TESTS_HINT);
    }
    let totals = test_totals(&run.tests);
    rsx! {
        div { class: "min-h-0 flex-1 overflow-auto",
            div { class: "flex items-center gap-3 border-b border-line px-2 py-1.5 text-2xs",
                span { class: "text-ok", "{totals.passed} passed" }
                if totals.failed > 0 {
                    span { class: "text-danger", "{totals.failed} failed" }
                }
                if totals.skipped > 0 {
                    span { class: "text-ink-faint", "{totals.skipped} skipped" }
                }
            }
            for (at , test) in run.tests.iter().enumerate() {
                div { key: "{at}", class: "border-b border-line px-2 py-1.5",
                    div { class: "flex items-baseline gap-2",
                        span { class: "w-14 shrink-0 text-2xs {tone_class(test_tone(test.status))}", "{test_status(test.status)}" }
                        span { class: "min-w-0 text-xs text-ink", "{test.name}" }
                        span { class: "ml-auto shrink-0 text-2xs text-ink-faint", "{test.origin.label}" }
                    }
                    if let Some(error) = &test.error {
                        p { class: "mt-0.5 pl-16 font-mono text-2xs break-words text-danger", "{error}" }
                    }
                }
            }
        }
    }
}

fn test_status(status: protocol::TestStatus) -> String {
    serde_json::to_value(status)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

#[component]
fn Timeline(run: RequestRun) -> Element {
    let store = use_context::<AppearanceStore>();
    let variant = use_memo(move || (store.preferences)().theme().variant);
    let doc = sent_text(run.sent.as_ref());
    let headers = headers_ms_of(run.head.as_ref());
    let duration = duration_of(run.head.as_ref());
    let waited = waited_ms(run.started_at, run.finished_at);
    let entry = |label: &str, value: String| {
        rsx! {
            div { class: "flex gap-3",
                dt { class: "w-24 shrink-0 text-ink-faint", "{label}" }
                dd { class: "min-w-0 font-mono break-all text-ink-dim", "{value}" }
            }
        }
    };
    rsx! {
        div { class: "flex min-h-0 flex-1 flex-col",
            dl { class: "shrink-0 border-b border-line px-2 py-1.5 text-2xs",
                {entry("target", run.target.clone().unwrap_or_else(|| "not resolved".to_owned()))}
                if let Some(ms) = headers {
                    {entry("time to headers", format_duration(ms))}
                }
                if let Some(ms) = duration {
                    {entry("duration", format_duration(ms))}
                }
                if let Some(ms) = waited {
                    {entry("waited", format_duration(ms))}
                }
                if let Some(stream) = &run.stream {
                    {entry(if is_grpc(&run) { "messages" } else { "events" }, stream_tally(&run, stream.total))}
                    if let Some(cut) = &stream.cut_short {
                        {entry("stream ended", cut.clone())}
                    }
                }
                if let Some(code) = run.exit_code {
                    {entry("outcome", exit_label(code).to_owned())}
                }
                if let Some(code) = &run.return_code {
                    {entry("return_code", code.clone())}
                }
                {entry("iteration", run.iteration.to_string())}
            }
            CodeEditor {
                doc,
                variant,
                language: CodeLanguage::Json,
                read_only: true,
                placeholder: NOTHING_SENT,
                on_event: move |_| {},
                class: "flex flex-col",
            }
        }
    }
}

/// `JSON.stringify` of what was sent: the message for gRPC, the request line and headers for HTTP,
/// with an absent body left out as `undefined` is.
fn is_grpc(run: &RequestRun) -> bool {
    matches!(run.sent, Some(SentRequest::Grpc { .. }))
}

/// A gRPC stream counts messages; an HTTP one, its events.
fn stream_tally(run: &RequestRun, total: u64) -> String {
    if is_grpc(run) {
        message_tally(total)
    } else {
        frame_tally(total)
    }
}

fn sent_text(sent: Option<&SentRequest>) -> String {
    let Some(sent) = sent else {
        return String::new();
    };
    let payload = match sent {
        SentRequest::Grpc { message, .. } => message.clone(),
        SentRequest::Kafka { messages, read, .. } => crate::model::history::kafka_sent(messages, read.as_ref()),
        SentRequest::Sql {
            connection,
            query,
            params,
            ..
        } => serde_json::json!({ "connection": connection, "query": query, "params": params }),
        SentRequest::Http {
            method,
            url,
            headers,
            body,
        } => {
            let mut object = Map::new();
            object.insert("method".to_owned(), Value::String(method.clone()));
            object.insert("url".to_owned(), Value::String(url.clone()));
            object.insert("headers".to_owned(), pairs_value(headers));
            if let Some(body) = body {
                object.insert("body".to_owned(), Value::String(body.clone()));
            }
            Value::Object(object)
        }
    };
    stringify_pretty(&payload)
}

fn pairs_value(pairs: &HeaderPairs) -> Value {
    serde_json::to_value(pairs).unwrap_or(Value::Null)
}

const MARK_SIZE: u32 = 24;

/// `ResponseFailure.tsx`: what went wrong and where, centred where the body would be.
#[component]
pub fn ResponseFailure(status: Option<Status>, failure: Failure) -> Element {
    let copy = failure_copy(&failure, status.as_ref());
    let message = failure_text(&failure.message);
    let trailers = failure.trailers.len();
    let plural = if trailers == 1 { "trailer" } else { "trailers" };
    rsx! {
        // The box shrinks to the pane and scrolls inside, so its bottom edge always shows and a long
        // failure (an include dir list, the methods a service has) reads as cut, not as the end.
        div { id: "response-failure", class: "flex min-h-0 flex-1 flex-col overflow-auto p-gutter",
            div { class: "m-auto flex min-h-0 w-full max-w-lg flex-col items-center py-6",
                {glyph(icons::FAIL, MARK_SIZE, "shrink-0 text-danger/70")}
                div { class: "mt-2 flex max-w-full shrink-0 items-center gap-2",
                    p { class: "min-w-0 truncate text-sm text-ink", "{copy.title}" }
                    if let Some(status) = &status {
                        {status_tag(status)}
                    }
                }
                p { class: "mt-1 shrink-0 text-center text-xs text-ink-dim", "{copy.hint}" }
                div {
                    id: "response-failure-box",
                    class: "mt-3 min-h-0 w-full overflow-y-auto rounded-sm border border-danger/30 bg-danger/10",
                    p { class: "px-2 py-1.5 font-mono text-2xs break-words text-danger select-text", "{message}" }
                    if !failure.details.is_empty() {
                        div { class: "border-t border-danger/20 px-2 py-1.5",
                            for (at , line) in failure.details.iter().enumerate() {
                                p { key: "{at}", class: "font-mono text-2xs break-all text-ink-dim select-text", "{failure_text(line)}" }
                            }
                        }
                    }
                }
                if let Some(at) = failure.location.as_ref() {
                    div { class: "mt-3 flex shrink-0",
                        OpenFileButton { id: "response-failure-open", open: OpenAt::at(at) }
                    }
                }
                if trailers > 0 {
                    details { class: "group mt-3 w-full shrink-0 border-t border-line pt-2",
                        summary { class: "mx-auto flex w-fit cursor-default list-none items-center gap-1 text-2xs text-ink-faint hover:text-ink-dim [&::-webkit-details-marker]:hidden",
                            {glyph(icons::CARET_RIGHT, CARET_SIZE, "shrink-0 text-glyph group-open:rotate-90")}
                            "{trailers} {plural}"
                        }
                        dl { class: "mt-1.5 text-2xs",
                            for (at , (name , value)) in failure.trailers.iter().enumerate() {
                                div { key: "{at}", class: "flex gap-3",
                                    dt { class: "w-32 shrink-0 truncate text-ink-faint", "{name}" }
                                    dd { class: "min-w-0 font-mono break-all text-ink-dim select-text", "{value}" }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
