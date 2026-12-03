//! The History overlay: every request this app sent in the open workspace, by the reader or by an
//! agent through MCP, with the response it got. The shell keeps the file; the pane only reads it,
//! and re-reads when the shell says the workspace's history changed.

use std::rc::Rc;

use appearance::density::search_row_height;
use dioxus::prelude::*;
use futures_util::FutureExt;
use protocol::SentRequest;
use protocol::history::{
    HistoryEntry, HistoryKind, HistoryOutcome, HistoryQuery, HistoryRow, HistorySource, HistoryStatus, HistoryVia,
};

use crate::bridge;
use crate::controls::{
    Banner, BannerTone, Button, Choice, CopyButton, CopyRead, IconButton, Select, TabTrigger, Variant, notice,
    status_tag, tone_tag,
};
use crate::dom;
use crate::editor::CodeEditor;
use crate::icons::{self, ICON_SIZE, glyph};
use crate::method::{GRPC_LABEL, method_class};
use crate::model::body::language_for;
use crate::model::history::{
    FAILED_TAG, ListItem, Sender, agent_lead, cut_note, day_stamp, entry_run, facts_via, failed_without_status,
    full_date, header_meta, list_items, outcome_tag, row_sender, sender_label, sent_command, sent_line, sent_parts,
    shown_rows, source_counts, workspace_name,
};
use crate::model::response::{Tone, format_duration};
use crate::model::stream::row_window;
use crate::response_pane::{ResponseView, pairs};
use crate::session::{Ask, Overlay, SessionStore, open_node};
use crate::shell::AppearanceStore;
use crate::variables_pane::use_escape;
use crate::workspace::WorkspaceStore;

const OVERSCAN: usize = 12;
const FALLBACK_VIEWPORT_PX: f64 = 1200.0;
const MS_PER_DAY: f64 = 24.0 * 60.0 * 60.0 * 1000.0;
const GRPC_CLASS: &str = "text-method-grpc";
/// The method column of a tool row: what an agent called that was not a request.
const TOOL_LABEL: &str = "mcp";
const FILTER_PLACEHOLDER: &str = "Filter by name, URL or status";
const FILTER_FIELD: &str = "h-control-lg w-full min-w-0 flex-1 rounded-sm border border-line-strong bg-control px-2 text-xs text-ink placeholder:text-ink-faint outline-none focus:border-accent";
const SEGMENTS: &str = "flex h-control-lg shrink-0 items-stretch rounded-sm border border-line-strong bg-control p-px";
const SEGMENT: &str = "flex items-center gap-1 rounded-sm px-2 text-xs text-ink-dim hover:text-ink aria-pressed:bg-selected aria-pressed:text-ink";
const ROW: &str = "absolute inset-x-0 flex flex-col justify-center gap-0.5 px-gutter text-left hover:bg-hover aria-selected:bg-selected";
const DAY: &str = "absolute inset-x-0 flex items-end px-gutter pb-1 text-2xs font-medium text-ink-faint";
/// Neutral, not accent: the accent fills once per pane, and a list of agents would fill it often.
const AGENT_CHIP: &str = "inline-flex h-3.5 min-w-4 shrink-0 items-center justify-center rounded-sm bg-control px-0.5 font-mono text-2xs leading-none text-ink-dim";
/// The method column as wide as the sidebar's, so `DELETE` fits and the names start in one line.
const METHOD_WIDTH: &str = "width: 7ch";
const METHOD_COLUMN: &str = "shrink-0 text-right font-mono text-2xs";
const EMPTY_HINT: &str = "Requests you send, and requests agents send through MCP, show here.";
const OFF_TITLE: &str = "History is off";
const NO_MATCH_HINT: &str = "No entry matches the filter.";
const NOT_SELECTED_HINT: &str = "Select an entry to see what was sent and what came back.";
const LOADING_HINT: &str = "Reading the entry…";
const GONE_HINT: &str = "This entry is no longer kept.";
const NOTHING_SENT_HINT: &str = "Nothing was sent. The request failed before it went out.";
const NO_BODY_SENT_HINT: &str = "No body was sent.";
const SENT_CAPTION: &str = "Request, as sent";
const FAINT_LINE: &str = "px-gutter py-1.5 text-2xs text-ink-faint";
const NO_HEADERS_SENT_HINT: &str = "Sent without headers.";
const NO_PARAMS_SENT_HINT: &str = "The URL had no query.";
const NO_METADATA_SENT_HINT: &str = "Sent without metadata.";
const OUTCOMES: [(HistoryOutcome, &str, &str); 3] = [
    (HistoryOutcome::Any, "any", "Any status"),
    (HistoryOutcome::Ok, "ok", "Succeeded"),
    (HistoryOutcome::Failed, "failed", "Failed"),
];

/// Bumped whenever the shell says the open workspace's history changed; the pane and the
/// response picker re-read on it.
#[derive(Clone, Copy)]
pub struct HistoryFeed {
    pub changes: Signal<u64>,
}

impl HistoryFeed {
    pub fn new() -> Self {
        Self {
            changes: Signal::new(0),
        }
    }
}

/// Listens for the shell's history event for the page's lifetime. A `null` root means every
/// workspace changed, as clearing all history does.
pub fn use_history_listener(feed: HistoryFeed, workspace: WorkspaceStore) {
    use_future(move || async move {
        let mut changes = feed.changes;
        if let Err(error) = bridge::listen(bridge::HISTORY_EVENT, move |root: Option<String>| {
            let ours = root.is_none_or(|root| workspace.root.peek().as_deref() == Some(root.as_str()));
            if ours {
                changes += 1;
            }
        })
        .await
        {
            web_sys::console::info_1(&format!("no history events: {error}").into());
        }
    });
}

fn outcome_value(outcome: HistoryOutcome) -> &'static str {
    OUTCOMES
        .iter()
        .find(|(each, ..)| *each == outcome)
        .map_or(OUTCOMES[0].1, |(_, value, _)| value)
}

/// A method's colour, and its case: `gRPC` is a name and keeps its own, an HTTP verb is upper.
fn method_tone(method: &str) -> String {
    if method == GRPC_LABEL {
        GRPC_CLASS.to_owned()
    } else {
        format!("uppercase {}", method_class(Some(method)))
    }
}

pub(crate) fn clock(at: u64) -> String {
    dom::local_clock(at as f64)
}

/// The time, with its day before it unless it is today.
pub(crate) fn stamp(at: u64) -> String {
    let now = dom::epoch_ms();
    day_stamp(
        dom::local_day(at as f64),
        dom::local_day(now),
        dom::local_day(now - MS_PER_DAY),
        &clock(at),
    )
}

/// A request row's answer: its status, or a failure that never got one.
pub(crate) fn row_tag(row: &HistoryRow) -> Element {
    if let Some(status) = row.status.as_ref() {
        status_tag(status)
    } else if failed_without_status(row) {
        tone_tag(FAILED_TAG, Tone::Danger)
    } else {
        VNode::empty()
    }
}

#[component]
pub fn HistoryPane(focus: Option<i64>, on_dismiss: EventHandler<()>) -> Element {
    use_escape(on_dismiss);
    let workspace = use_context::<WorkspaceStore>();
    let mut session = use_context::<SessionStore>();
    let appearance = use_context::<AppearanceStore>();
    let feed = use_context::<HistoryFeed>();
    let mut text = use_signal(String::new);
    let mut source = use_signal(HistorySource::default);
    let mut outcome = use_signal(HistoryOutcome::default);
    let mut rows = use_signal(|| None::<Vec<HistoryRow>>);
    let mut status = use_signal(|| None::<HistoryStatus>);
    let mut failure = use_signal(|| None::<String>);
    let mut selected = use_signal(|| focus);
    let mut asked = use_signal(|| 0_u32);
    let mut scroll_top = use_signal(|| 0.0_f64);
    let mut viewport = use_signal(|| FALLBACK_VIEWPORT_PX);

    // An entry asked for from elsewhere is shown whatever the filters hid.
    use_effect(use_reactive!(|focus| {
        if let Some(id) = focus {
            text.set(String::new());
            source.set(HistorySource::All);
            outcome.set(HistoryOutcome::Any);
            selected.set(Some(id));
        }
    }));

    use_effect(move || {
        let root = workspace.root.read().clone();
        let text = text.read().clone();
        let outcome = *outcome.read();
        let _changes = (feed.changes)();
        let Some(root) = root else {
            rows.set(Some(Vec::new()));
            return;
        };
        let mine = *asked.peek() + 1;
        asked.set(mine);
        spawn(async move {
            let query = HistoryQuery {
                root,
                text,
                outcome,
                ..HistoryQuery::default()
            };
            let answer = bridge::history_list(&query).await;
            if *asked.peek() != mine {
                return;
            }
            match answer {
                Ok(list) => {
                    failure.set(None);
                    rows.set(Some(list));
                }
                Err(error) => failure.set(Some(error.message)),
            }
        });
    });

    use_effect(move || {
        let _changes = (feed.changes)();
        spawn(async move {
            if let Ok(answer) = bridge::history_status().await {
                status.set(Some(answer));
            }
        });
    });

    let shown = use_memo(move || {
        rows.read()
            .as_deref()
            .map(|rows| shown_rows(rows, source()))
            .unwrap_or_default()
    });

    // The selection stays on its entry across re-reads; when that entry went, the newest shown
    // takes its place.
    use_effect(move || {
        let shown = shown.read();
        if rows.peek().is_none() {
            return;
        }
        let current = *selected.peek();
        if current.is_none_or(|id| !shown.iter().any(|row| row.id == id)) {
            selected.set(shown.first().map(|row| row.id));
        }
    });

    let items = use_memo(move || {
        let now = dom::epoch_ms();
        list_items(
            &shown.read(),
            |at| dom::local_day(at as f64),
            dom::local_day(now),
            dom::local_day(now - MS_PER_DAY),
        )
    });

    let tokens = appearance.preferences.read().density.tokens();
    let row_height = search_row_height(&tokens);
    let heights: Vec<f64> = items
        .read()
        .iter()
        .map(|item| match item {
            ListItem::Day(_) => tokens.row,
            ListItem::Row(_) => row_height,
        })
        .collect();
    let window = row_window(&heights, scroll_top(), viewport(), OVERSCAN);

    let root = workspace.root.read().clone();
    let name = root.as_deref().map(workspace_name).unwrap_or_default().to_owned();
    let total = rows.read().as_ref().map_or(0, Vec::len);
    // The header counts what the list shows; the segments keep each source's own count.
    let meta = header_meta(&name, shown.read().len());
    let counts = rows.read().as_deref().map(source_counts).unwrap_or_default();
    let enabled = status.read().as_ref().is_none_or(|status| status.settings.enabled);
    let filtered = !text.read().is_empty() || outcome() != HistoryOutcome::Any || source() != HistorySource::All;
    let chosen = selected().and_then(|id| shown.read().iter().find(|row| row.id == id).cloned());

    let clear = move |_| {
        let Some(root) = workspace.root.peek().clone() else {
            return;
        };
        let name = workspace_name(&root).to_owned();
        session.ask(Ask::Confirm {
            title: format!("Clear the history of {name}?"),
            body: format!("Every entry kept for {name} is deleted. This cannot be undone."),
            submit: "Clear".to_owned(),
            on_confirm: Rc::new(move || {
                let root = root.clone();
                spawn(async move {
                    match bridge::history_clear(Some(&root)).await {
                        Ok(answer) => {
                            status.set(Some(answer));
                            rows.set(Some(Vec::new()));
                        }
                        Err(error) => failure.set(Some(error.message)),
                    }
                });
            }),
        });
    };
    let open_settings = move |_| {
        let mut wanted = session.settings_on_history;
        wanted.set(true);
        session.overlay.set(Some(Overlay::Settings));
    };

    rsx! {
        div { id: "history-pane", class: "flex min-h-0 flex-1 flex-col",
            div { class: "flex h-tab shrink-0 items-center gap-2 border-b border-line px-gutter",
                span { class: "text-xs font-medium text-ink", "History" }
                span { id: "history-meta", class: "truncate text-2xs text-ink-faint", "{meta}" }
                div { class: "flex-1" }
                IconButton {
                    id: "history-clear",
                    label: "Clear history",
                    disabled: total == 0,
                    onclick: clear,
                    {glyph(icons::CLEAR, ICON_SIZE, "")}
                }
                IconButton {
                    id: "history-close",
                    label: "Close history",
                    onclick: move |_| on_dismiss.call(()),
                    {glyph(icons::CLOSE, ICON_SIZE, "")}
                }
            }
            div { class: "flex h-bar shrink-0 items-center gap-2 border-b border-line px-gutter",
                input {
                    id: "history-filter",
                    class: FILTER_FIELD,
                    r#type: "text",
                    placeholder: FILTER_PLACEHOLDER,
                    "aria-label": FILTER_PLACEHOLDER,
                    spellcheck: false,
                    value: "{text}",
                    oninput: move |event| text.set(event.value()),
                }
                div { class: SEGMENTS, role: "group", "aria-label": "Sent by",
                    for (each , label , count) in [
                        (HistorySource::All, "All", counts.all),
                        (HistorySource::You, "You", counts.you),
                        (HistorySource::Agents, "Agents", counts.agents),
                    ]
                    {
                        button {
                            key: "{label}",
                            r#type: "button",
                            class: SEGMENT,
                            "aria-pressed": "{source() == each}",
                            onclick: move |_| source.set(each),
                            "{label}"
                            span { class: "text-ink-faint tabular-nums", "{count}" }
                        }
                    }
                }
                Select {
                    value: outcome_value(outcome()),
                    choices: OUTCOMES.iter().map(|(_, value, label)| Choice::new(*value, *label)).collect::<Vec<_>>(),
                    label: "Outcome",
                    id: "history-outcome",
                    on_change: move |value: String| {
                        if let Some((each, ..)) = OUTCOMES.iter().find(|(_, wanted, _)| *wanted == value) {
                            outcome.set(*each);
                        }
                    },
                }
            }
            if let Some(message) = failure() {
                div { id: "history-failure", class: "flex shrink-0 flex-col",
                    Banner { tone: BannerTone::Danger, message }
                }
            }
            div { class: "flex min-h-0 flex-1",
                div { class: "flex w-72 shrink-0 flex-col border-r border-line",
                    if rows.read().is_none() {
                        div {}
                    } else if shown.read().is_empty() {
                        if filtered {
                            {notice(NO_MATCH_HINT)}
                        } else if !enabled {
                            div { class: "flex flex-1 flex-col items-center justify-center gap-2 p-gutter text-center",
                                p { class: "text-xs text-ink-dim", "{OFF_TITLE}" }
                                Button { variant: Variant::Neutral, onclick: open_settings, "Open History settings" }
                            }
                        } else {
                            div { class: "flex flex-1 items-center justify-center p-gutter text-center text-xs text-ink-faint",
                                "{EMPTY_HINT}"
                            }
                        }
                    } else {
                        div {
                            id: "history-list",
                            class: "min-h-0 flex-1 overflow-auto",
                            role: "listbox",
                            onscroll: move |event| scroll_top.set(event.data().scroll_top()),
                            onresize: move |event| {
                                if let Ok(size) = event.data().get_content_box_size() {
                                    viewport.set(size.height);
                                }
                            },
                            div { class: "relative w-full", style: "height: {window.total}px",
                                for index in window.first..window.last {
                                    match items.read()[index].clone() {
                                        ListItem::Day(label) => rsx! {
                                            div {
                                                key: "day-{label}",
                                                class: DAY,
                                                style: "top: {window.tops[index]}px; height: {tokens.row}px",
                                                "{label}"
                                            }
                                        },
                                        ListItem::Row(at) => {
                                            let row = shown.read()[at].clone();
                                            let id = row.id;
                                            rsx! {
                                                ListRow {
                                                    key: "{id}",
                                                    row,
                                                    top: window.tops[index],
                                                    height: row_height,
                                                    selected: selected() == Some(id),
                                                    onclick: move |_| selected.set(Some(id)),
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                div { class: "flex min-w-0 flex-1 flex-col",
                    match chosen {
                        None => notice(NOT_SELECTED_HINT),
                        Some(row) if row.kind == HistoryKind::Tool => rsx! {
                            ToolDetail { row }
                        },
                        Some(row) => rsx! {
                            for id in std::iter::once(row.id) {
                                EntryDetail { key: "{id}", row: row.clone(), on_dismiss }
                            }
                        },
                    }
                }
            }
        }
    }
}

#[component]
fn ListRow(row: HistoryRow, top: f64, height: f64, selected: bool, onclick: EventHandler<MouseEvent>) -> Element {
    let time = clock(row.at);
    let who = row_sender(&row);
    let tool = row.kind == HistoryKind::Tool;
    let method = row.method.clone().unwrap_or_default();
    let duration = row.duration_ms.map(format_duration);
    let outcome = row.outcome.as_deref().map(|outcome| outcome_tag(&row.name, outcome));
    rsx! {
        button {
            r#type: "button",
            role: "option",
            class: ROW,
            style: "top: {top}px; height: {height}px",
            "aria-selected": "{selected}",
            onclick: move |event| onclick.call(event),
            span { class: "flex min-w-0 items-center gap-1.5",
                if tool {
                    span { class: "{METHOD_COLUMN} text-ink-faint", style: METHOD_WIDTH, "{TOOL_LABEL}" }
                    span { class: "shrink-0 font-mono text-xs text-ink", "{row.name}" }
                    span { class: "min-w-0 flex-1 truncate text-xs text-ink-dim", {row.target.clone().unwrap_or_default()} }
                    if let Some((label, tone)) = outcome {
                        {tone_tag(label, tone)}
                    }
                } else {
                    span { class: "{METHOD_COLUMN} {method_tone(&method)}", style: METHOD_WIDTH, "{method}" }
                    span { class: "min-w-0 flex-1 truncate text-xs text-ink", "{row.name}" }
                    {row_tag(&row)}
                }
            }
            span { class: "flex min-w-0 items-center gap-1 text-2xs text-ink-faint",
                span { class: "font-mono", "{time}" }
                if let Some(duration) = duration.filter(|_| !tool) {
                    span { "· {duration}" }
                }
                span { "·" }
                SenderLabel { who }
            }
        }
    }
}

#[component]
fn SenderLabel(who: Sender) -> Element {
    let label = sender_label(&who);
    rsx! {
        if let Sender::Agent { monogram, .. } = &who {
            span { class: AGENT_CHIP, "aria-hidden": "true", "{monogram}" }
        }
        span { class: "truncate", "{label}" }
    }
}

/// What an agent's tool call did, read from its row: the shell keeps no more for one.
#[component]
fn ToolDetail(row: HistoryRow) -> Element {
    let day = full_date(dom::local_day(row.at as f64));
    let time = clock(row.at);
    let who = row_sender(&row);
    let outcome = row.outcome.as_deref().map(|outcome| outcome_tag(&row.name, outcome));
    let duration = row.duration_ms.map(format_duration).unwrap_or_default();
    let id = row.id;
    let session = use_context::<SessionStore>();
    let delete = move |_| {
        spawn(async move {
            if let Err(error) = bridge::history_delete(id).await {
                session.fail(error);
            }
        });
    };
    rsx! {
        div { id: "history-tool", class: "flex min-h-0 flex-1 flex-col",
            div { class: "flex h-bar shrink-0 items-center gap-2 border-b border-line px-gutter",
                span { class: "shrink-0 font-mono text-2xs text-ink-faint", "{TOOL_LABEL}" }
                span { class: "min-w-0 flex-1 truncate font-mono text-xs text-ink", "{row.name}" }
                IconButton {
                    id: "history-delete",
                    label: "Delete entry",
                    onclick: delete,
                    {glyph(icons::DELETE, ICON_SIZE, "")}
                }
            }
            dl { class: "grid grid-cols-[auto_1fr] items-center gap-x-4 gap-y-1 p-gutter text-2xs",
                dt { class: "text-ink-faint", "Target" }
                dd { class: "font-mono text-ink select-text", {row.target.clone().unwrap_or_default()} }
                dt { class: "text-ink-faint", "Outcome" }
                dd { class: "flex",
                    if let Some((label, tone)) = outcome {
                        {tone_tag(label, tone)}
                    }
                }
                dt { class: "text-ink-faint", "Agent" }
                dd { class: "text-ink", "{sender_label(&who)}" }
                dt { class: "text-ink-faint", "When" }
                dd { class: "text-ink", "{day} {time}" }
                dt { class: "text-ink-faint", "Took" }
                dd { class: "text-ink tabular-nums", "{duration}" }
            }
        }
    }
}

/// A request entry: read once from the shell when selected; remounted per entry.
#[component]
fn EntryDetail(row: HistoryRow, on_dismiss: EventHandler<()>) -> Element {
    let mut entry = use_signal(|| None::<Result<Option<HistoryEntry>, String>>);
    let id = row.id;
    use_hook(move || {
        spawn(async move {
            let answer = bridge::history_entry(id).await.map_err(|error| error.message);
            entry.set(Some(answer));
        });
    });
    match entry() {
        None => notice(LOADING_HINT),
        Some(Err(message)) => rsx! {
            div { class: "flex shrink-0 flex-col",
                Banner { tone: BannerTone::Danger, message }
            }
        },
        Some(Ok(None)) => notice(GONE_HINT),
        Some(Ok(Some(entry))) => rsx! {
            Entry { entry, on_dismiss }
        },
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SentTab {
    Body,
    Headers,
    Params,
}

#[component]
fn Entry(entry: HistoryEntry, on_dismiss: EventHandler<()>) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let id = entry.row.id;
    let node_id = entry.row.node_id.clone();
    let present = node_id
        .as_deref()
        .is_some_and(|node| workspace.tree.read().get(node).is_some());
    let (method, line) = entry
        .sent
        .as_ref()
        .map(|sent| {
            let (method, line) = sent_line(sent);
            (method.to_owned(), line.to_owned())
        })
        .unwrap_or_else(|| (entry.row.method.clone().unwrap_or_default(), String::new()));
    let grpc_target = matches!(entry.sent, Some(SentRequest::Grpc { .. }))
        .then(|| entry.row.target.clone())
        .flatten();
    let sent = entry.sent.clone();
    let target = entry.row.target.clone();
    let read: CopyRead = Callback::new(move |()| {
        let command = sent.as_ref().map(|sent| sent_command(sent, target.as_deref()));
        async move { command }.boxed_local()
    });
    let refusal = entry.sent.is_none().then(|| NOTHING_SENT_HINT.to_owned());
    let when = format!(
        "{} {}",
        full_date(dom::local_day(entry.row.at as f64)),
        clock(entry.row.at)
    );
    let via = facts_via(&entry.row);
    let note = entry
        .body
        .as_ref()
        .and_then(|body| cut_note(body.stored, body.byte_length));
    let run = entry_run(&entry);

    let open = {
        let node_id = node_id.clone();
        move |_| {
            if let Some(node) = node_id.as_deref() {
                open_node(workspace, node);
                on_dismiss.call(());
            }
        }
    };
    let send = {
        let node_id = node_id.clone();
        move |_| {
            if let Some(node) = node_id.as_deref() {
                open_node(workspace, node);
                session.send(workspace, node);
                on_dismiss.call(());
            }
        }
    };
    let delete = move |_| {
        spawn(async move {
            if let Err(error) = bridge::history_delete(id).await {
                session.fail(error);
            }
        });
    };

    rsx! {
        div { id: "history-entry", class: "flex min-h-0 flex-1 flex-col",
            div { class: "flex h-bar shrink-0 items-center gap-2 border-b border-line px-gutter",
                span { class: "{METHOD_COLUMN} {method_tone(&method)}", style: METHOD_WIDTH, "{method}" }
                if let Some(host) = grpc_target {
                    span { class: "shrink-0 font-mono text-xs text-ink-dim", "{host}" }
                }
                span {
                    id: "history-url",
                    class: "min-w-0 flex-1 truncate font-mono text-xs text-ink select-text",
                    title: "{line}",
                    "{line}"
                }
                CopyButton { label: "Copy as command", read, refusal }
                IconButton {
                    id: "history-open",
                    label: "Open request",
                    disabled: !present,
                    onclick: open,
                    {glyph(icons::REQUEST, ICON_SIZE, "")}
                }
                Button {
                    id: "history-send",
                    variant: Variant::Primary,
                    disabled: !present,
                    onclick: send,
                    "Send again"
                }
                // Delete stands apart, last, so a slip off Send again never lands on it.
                span { class: "mx-0.5 h-4 w-px shrink-0 bg-line", "aria-hidden": "true" }
                IconButton {
                    id: "history-delete",
                    label: "Delete entry",
                    onclick: delete,
                    {glyph(icons::DELETE, ICON_SIZE, "")}
                }
            }
            // Status, time and size are the response strip's; the facts say only where and when.
            div {
                id: "history-facts",
                class: "flex shrink-0 flex-wrap items-center gap-x-2.5 gap-y-1 px-gutter py-1.5 text-2xs text-ink-faint",
                if let Some(environment) = entry.environment.as_ref() {
                    span { class: "text-ink-dim", "{environment}" }
                }
                span { "{when}" }
                if let Some(via) = via {
                    span { "{via}" }
                }
            }
            if let Some(agent) = entry.agent.as_ref() {
                div {
                    id: "history-agent",
                    class: "mx-gutter mb-1.5 flex shrink-0 flex-col gap-0.5 rounded-sm bg-control px-2 py-1.5 text-2xs text-ink-dim",
                    span {
                        {agent_lead(agent.client.as_deref(), entry.row.via)}
                        if entry.row.via != HistoryVia::Cli {
                            " · tool "
                            span { class: "font-mono", "{agent.tool}" }
                        }
                        " · "
                        span { class: "font-mono", "{entry.run_id}" }
                    }
                    if let Some(purpose) = agent.purpose.as_ref() {
                        span { class: "text-ink select-text", "“{purpose}”" }
                    }
                }
            }
            div { class: "flex max-h-[40%] min-h-0 shrink-0 flex-col border-y border-line",
                match entry.sent.as_ref() {
                    Some(sent) => rsx! {
                        SentView { sent: sent.clone() }
                    },
                    None => rsx! {
                        p { class: FAINT_LINE, "{NOTHING_SENT_HINT}" }
                    },
                }
            }
            div { class: "flex min-h-0 flex-1 flex-col",
                ResponseView {
                    run: Some(run),
                    group: "history-response",
                    history: Some(id),
                    console: entry.console.clone(),
                    note,
                }
            }
        }
    }
}

/// The request as it went out, in sub tabs: a gRPC call shows its message and metadata.
#[component]
fn SentView(sent: SentRequest) -> Element {
    let appearance = use_context::<AppearanceStore>();
    let variant = use_memo(move || (appearance.preferences)().theme().variant);
    let mut tab = use_signal(|| SentTab::Body);
    let grpc = matches!(sent, SentRequest::Grpc { .. });
    let parts = sent_parts(&sent);
    let counted = |count: usize| Some(count).filter(|count| *count > 0);
    let tabs: Vec<(SentTab, &str, Option<usize>)> = if grpc {
        vec![
            (SentTab::Body, "Message", None),
            (SentTab::Headers, "Metadata", counted(parts.headers.len())),
        ]
    } else {
        vec![
            (SentTab::Body, "Body", None),
            (SentTab::Headers, "Headers", counted(parts.headers.len())),
            (SentTab::Params, "Params", counted(parts.params.len())),
        ]
    };
    let content_type = parts
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
        .map(|(_, value)| value.clone());
    let language = language_for(content_type.as_deref(), &parts.body);
    let headers_hint = if grpc {
        NO_METADATA_SENT_HINT
    } else {
        NO_HEADERS_SENT_HINT
    };
    rsx! {
        div { class: "flex shrink-0 items-center border-b border-line px-gutter",
            div { role: "tablist", class: "flex",
                for (each , label , count) in tabs {
                    TabTrigger {
                        key: "{label}",
                        label,
                        active: tab() == each,
                        count,
                        group: "history-sent",
                        onclick: move |_| tab.set(each),
                    }
                }
            }
            span { class: "ml-auto text-2xs text-ink-faint", "{SENT_CAPTION}" }
        }
        div { class: "flex min-h-0 flex-1 flex-col", role: "tabpanel",
            match tab() {
                SentTab::Body if parts.body.is_empty() => rsx! {
                    p { class: FAINT_LINE, "{NO_BODY_SENT_HINT}" }
                },
                SentTab::Body => rsx! {
                    CodeEditor {
                        doc: parts.body.clone(),
                        variant,
                        language,
                        read_only: true,
                        on_event: |_| {},
                        class: "flex flex-col",
                    }
                },
                SentTab::Headers => pairs(&parts.headers, headers_hint),
                SentTab::Params => pairs(&parts.params, NO_PARAMS_SENT_HINT),
            }
        }
    }
}
