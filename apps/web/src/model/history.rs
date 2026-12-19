//! The history pane's and the response picker's logic: rows grouped by day, who sent what, the
//! as-sent request as a command line, and an entry as the response view's run.

use protocol::history::{HistoryEntry, HistoryKind, HistoryRow, HistorySource, HistoryVia, UNNAMED_AGENT};
use protocol::{HeaderPairs, ResponseBody, SentRequest};

use crate::model::body::format_bytes;
use crate::model::format::stringify_pretty;
use crate::model::response::Tone;
use crate::model::runs::{RequestRun, RequestStatus, StreamState};

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const TODAY: &str = "Today";
const YESTERDAY: &str = "Yesterday";
const YOU: &str = "You";
const MCP: &str = "MCP";
const CLI: &str = "CLI";
const VIA_SEPARATOR: &str = " · ";
const THROUGH_MCP: &str = "through MCP";
const THROUGH_CLI: &str = "through the CLI";
/// The tools that change the workspace; a success of theirs reads `edited`.
const EDIT_TOOLS: [&str; 3] = ["write_request", "import_request", "set_variable"];
const CANCEL_TOOL: &str = "cancel_run";
const RUN_TOOL: &str = "run";
const EDITED: &str = "edited";
const CANCELLED: &str = "cancelled";
const RAN: &str = "ran";
const READ: &str = "read";
const OK_OUTCOME: &str = "ok";
const REFUSED_OUTCOME: &str = "refused";
const UNAUTHORIZED_OUTCOME: &str = "unauthorized";
/// What a row with no status says when it failed before an answer came back.
pub const FAILED_TAG: &str = "failed";
/// The prefix of a history body's view identity, so it never equals an engine handle.
const HISTORY_HANDLE_PREFIX: &str = "history:";
/// Characters a POSIX shell takes literally outside quotes.
const SHELL_SAFE: &str = "@%+=:,./-_";
const COMMAND_BREAK: &str = " \\\n  ";
const GET: &str = "GET";
const PLAINTEXT_SCHEME: &str = "grpc://";
const TLS_SCHEME: &str = "grpcs://";
const QUERY_MARK: char = '?';
const PAIR_SEPARATOR: char = '&';
const KEY_SEPARATOR: char = '=';
const MS_PER_SECOND: u64 = 1000;
/// The settings speak in megabytes; the shell stores bytes.
pub const BYTES_PER_MB: u64 = 1024 * 1024;

/// A local calendar day, month from 1. The page reads it from the clock; the model only compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Day {
    pub year: i32,
    pub month: u32,
    pub day: u32,
}

/// `Today`, `Yesterday`, else the date, with its year only when it is not this one.
pub fn day_label(day: Day, today: Day, yesterday: Day) -> String {
    if day == today {
        return TODAY.to_owned();
    }
    if day == yesterday {
        return YESTERDAY.to_owned();
    }
    if day.year == today.year {
        format!("{} {}", month_name(day.month), day.day)
    } else {
        full_date(day)
    }
}

/// `Dec 3, 2026`.
pub fn full_date(day: Day) -> String {
    format!("{} {}, {}", month_name(day.month), day.day, day.year)
}

fn month_name(month: u32) -> &'static str {
    let index = usize::try_from(month.saturating_sub(1)).unwrap_or_default();
    MONTHS.get(index).copied().unwrap_or_default()
}

/// One line of the history list: a day's heading, or the row at `index` of the loaded rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListItem {
    Day(String),
    Row(usize),
}

/// The rows as the list paints them, newest first, a heading wherever the day changes. Rows come
/// newest first from the shell; the order is kept, not re-sorted.
pub fn list_items(rows: &[HistoryRow], day_of: impl Fn(u64) -> Day, today: Day, yesterday: Day) -> Vec<ListItem> {
    let mut items = Vec::with_capacity(rows.len() + 1);
    let mut current = None;
    for (index, row) in rows.iter().enumerate() {
        let day = day_of(row.at);
        if current != Some(day) {
            items.push(ListItem::Day(day_label(day, today, yesterday)));
            current = Some(day);
        }
        items.push(ListItem::Row(index));
    }
    items
}

/// Whether `row` belongs under the segmented control's `source`.
pub fn matches_source(row: &HistoryRow, source: HistorySource) -> bool {
    match source {
        HistorySource::All => true,
        HistorySource::You => row.agent.is_none(),
        HistorySource::Agents => row.agent.is_some(),
    }
}

/// The segmented control's counts, over what is loaded.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SourceCounts {
    pub all: usize,
    pub you: usize,
    pub agents: usize,
}

pub fn source_counts(rows: &[HistoryRow]) -> SourceCounts {
    let agents = rows.iter().filter(|row| row.agent.is_some()).count();
    SourceCounts {
        all: rows.len(),
        you: rows.len() - agents,
        agents,
    }
}

/// Who sent a row: the reader, or an agent by the name its client gave, and the way it came in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sender {
    You { cli: bool },
    Agent { name: String, monogram: String, cli: bool },
}

/// Who sent `row`. A tool row is always an agent's MCP call, whatever it says it came through.
pub fn row_sender(row: &HistoryRow) -> Sender {
    let via = if row.kind == HistoryKind::Tool {
        HistoryVia::Mcp
    } else {
        row.via
    };
    sender(row.agent.as_deref(), via)
}

pub fn sender(agent: Option<&str>, via: HistoryVia) -> Sender {
    let cli = via == HistoryVia::Cli;
    match agent {
        None => Sender::You { cli },
        Some(name) => {
            let name = agent_name(Some(name));
            Sender::Agent {
                monogram: monogram(name),
                name: name.to_owned(),
                cli,
            }
        }
    }
}

/// `You`, `You · CLI`, `<client> · MCP` or `<client> · CLI`.
pub fn sender_label(sender: &Sender) -> String {
    match sender {
        Sender::You { cli: false } => YOU.to_owned(),
        Sender::You { cli: true } => format!("{YOU}{VIA_SEPARATOR}{CLI}"),
        Sender::Agent { name, cli, .. } => {
            let via = if *cli { CLI } else { MCP };
            format!("{name}{VIA_SEPARATOR}{via}")
        }
    }
}

/// The client's name, or what an agent is called when it gave none.
pub fn agent_name(client: Option<&str>) -> &str {
    client.filter(|name| !name.trim().is_empty()).unwrap_or(UNNAMED_AGENT)
}

/// Two letters for an agent's chip: the initials of its first two words, else the first two
/// letters of its one word, the second in lower case, so `Claude Code` is `CC` and `Cursor` `Cu`.
pub fn monogram(name: &str) -> String {
    let mut words = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty());
    let first = words.next().unwrap_or_default();
    let mut letters = first.chars();
    let Some(lead) = letters.next() else {
        return String::new();
    };
    let second = match words.next().and_then(|word| word.chars().next()) {
        Some(initial) => initial.to_uppercase().collect::<String>(),
        None => letters.next().map(|c| c.to_lowercase().collect()).unwrap_or_default(),
    };
    format!("{}{second}", lead.to_uppercase())
}

/// How an entry's agent block opens: `<client> through MCP` or `<client> through the CLI`.
pub fn agent_lead(client: Option<&str>, via: HistoryVia) -> String {
    let way = if via == HistoryVia::Cli {
        THROUGH_CLI
    } else {
        THROUGH_MCP
    };
    format!("{} {way}", agent_name(client))
}

/// What an entry's facts add for the way it came in: `CLI` for the reader's own command line.
pub fn facts_via(row: &HistoryRow) -> Option<&'static str> {
    (row.agent.is_none() && row.via == HistoryVia::Cli).then_some(CLI)
}

/// A tool call's outcome as a tag. A success says what the tool did; a refusal says so.
pub fn outcome_tag<'a>(tool: &str, outcome: &'a str) -> (&'a str, Tone) {
    match outcome {
        OK_OUTCOME => (success_verb(tool), Tone::Neutral),
        UNAUTHORIZED_OUTCOME => (UNAUTHORIZED_OUTCOME, Tone::Danger),
        REFUSED_OUTCOME => (REFUSED_OUTCOME, Tone::Warn),
        other => (other, Tone::Warn),
    }
}

fn success_verb(tool: &str) -> &'static str {
    if EDIT_TOOLS.contains(&tool) {
        EDITED
    } else if tool == CANCEL_TOOL {
        CANCELLED
    } else if tool == RUN_TOOL {
        RAN
    } else {
        READ
    }
}

/// Whether a request row ended without an answer to tag: it failed and carries no status.
pub fn failed_without_status(row: &HistoryRow) -> bool {
    row.kind == HistoryKind::Request && row.status.is_none() && row.failure.is_some()
}

/// The header's meta: `<workspace> · N entries`.
pub fn header_meta(workspace: &str, entries: usize) -> String {
    let noun = if entries == 1 { "entry" } else { "entries" };
    if workspace.is_empty() {
        format!("{entries} {noun}")
    } else {
        format!("{workspace} · {entries} {noun}")
    }
}

/// A workspace's name as the title bar shows it: its folder, the root's last segment.
pub fn workspace_name(root: &str) -> &str {
    root.rsplit(['/', '\\']).find(|part| !part.is_empty()).unwrap_or(root)
}

/// The rows the segmented control lets through, in their order.
pub fn shown_rows(rows: &[HistoryRow], source: HistorySource) -> Vec<HistoryRow> {
    rows.iter().filter(|row| matches_source(row, source)).cloned().collect()
}

/// The picker chip's count after its time: `k of n`, the newest of three being `3 of 3`.
pub fn pick_position(position: usize, total: usize) -> String {
    format!("{position} of {total}")
}

/// The picker menu's heading: `<request> · N responses`.
pub fn pick_heading(name: &str, total: usize) -> String {
    let noun = if total == 1 { "response" } else { "responses" };
    format!("{name} · {total} {noun}")
}

/// Each row's time in the picker: `clock`'s reading, with milliseconds when another row was sent
/// in the same second, so two quick sends never read alike.
pub fn pick_clocks(rows: &[HistoryRow], clock: impl Fn(u64) -> String) -> Vec<String> {
    rows.iter()
        .map(|row| {
            let second = row.at / MS_PER_SECOND;
            let shared = rows
                .iter()
                .any(|other| other.id != row.id && other.at / MS_PER_SECOND == second);
            if shared {
                format!("{}.{:03}", clock(row.at), row.at % MS_PER_SECOND)
            } else {
                clock(row.at)
            }
        })
        .collect()
}

/// Whether the rows came from more than one sender, the only time the picker names them.
pub fn senders_mixed(rows: &[HistoryRow]) -> bool {
    let mut labels = rows.iter().map(|row| sender_label(&row_sender(row)));
    let first = labels.next();
    labels.any(|label| Some(label) != first)
}

/// A time with its day before it unless it is today's: `14:02:11`, `Yesterday 14:02:11`.
pub fn day_stamp(day: Day, today: Day, yesterday: Day, clock: &str) -> String {
    if day == today {
        clock.to_owned()
    } else {
        format!("{} {clock}", day_label(day, today, yesterday))
    }
}

/// Where `id` is among `rows` (newest first), counted from 1 at the oldest, so a new send makes
/// the newest `n of n` and leaves every older position where it was.
pub fn position_of(rows: &[HistoryRow], id: i64) -> Option<usize> {
    rows.iter().position(|row| row.id == id).map(|index| rows.len() - index)
}

/// The row the picker's chip names and its position: the picked entry, or the newest while the
/// live response shows. `None` when there is nothing to name, so the chip stays away.
pub fn chip_row(rows: &[HistoryRow], picked: Option<i64>) -> Option<(&HistoryRow, usize)> {
    match picked {
        Some(id) => position_of(rows, id).map(|position| (&rows[rows.len() - position], position)),
        None => rows.first().map(|row| (row, rows.len())),
    }
}

/// The quiet note under a body the store cut, `None` for one kept whole.
pub fn cut_note(stored: u64, byte_length: u64) -> Option<String> {
    (stored < byte_length).then(|| format!("Cut at {} of {}", format_bytes(stored), format_bytes(byte_length)))
}

/// The view identity of a history body: never an engine handle, so a viewer never mixes them up.
pub fn history_handle(id: i64) -> String {
    format!("{HISTORY_HANDLE_PREFIX}{id}")
}

/// An entry as the response view's run, so an old response gets the same sections as the live
/// one. Its body reads from the history store: what was stored is all there is to read.
pub fn entry_run(entry: &HistoryEntry) -> RequestRun {
    let started_at = entry.row.at as f64;
    let stream = (!entry.frames.is_empty()).then(|| StreamState {
        frames: entry.frames.clone(),
        total: entry.frames.len() as u64,
        byte_length: entry.body.as_ref().map_or(0, |body| body.byte_length),
        open: false,
        cut_short: None,
    });
    RequestRun {
        run_id: entry.run_id.clone(),
        node_id: entry.row.node_id.clone().unwrap_or_default(),
        name: entry.row.name.clone(),
        iteration: u32::try_from(entry.iteration).unwrap_or(u32::MAX),
        status: RequestStatus::Done,
        target: entry.row.target.clone(),
        sent: entry.sent.clone(),
        head: entry.head.clone(),
        body: entry.body.as_ref().map(|body| ResponseBody {
            handle: history_handle(entry.row.id),
            byte_length: body.stored,
            content_type: body.content_type.clone(),
            // Empty and truncated: the viewer then reads its first window from the store.
            preview: String::new(),
            truncated: true,
        }),
        stream,
        // A past read's records are its stored body, shown as the JSON the scripts read.
        kafka: None,
        failure: entry.response_failure.clone(),
        tests: entry.tests.clone(),
        exit_code: entry.row.exit_code,
        return_code: entry.return_code.clone(),
        started_at,
        finished_at: Some(started_at + entry.row.duration_ms.unwrap_or_default()),
    }
}

/// The method label and the line a read-only request bar shows for what was sent. A gRPC row's
/// target is already `scheme://authority/method`, so it is the whole line, never a prefix to it.
pub fn sent_line<'a>(sent: &'a SentRequest, target: Option<&'a str>) -> (&'a str, &'a str) {
    match sent {
        SentRequest::Http { method, url, .. } => (method, url),
        SentRequest::Grpc { method_path, .. } => (crate::method::GRPC_LABEL, target.unwrap_or(method_path)),
        SentRequest::Kafka { brokers, read, .. } => (
            if read.is_some() {
                crate::method::CONSUME_LABEL
            } else {
                crate::method::PRODUCE_LABEL
            },
            brokers.first().map_or("", String::as_str),
        ),
        SentRequest::Sql { connection, .. } => (crate::method::SQL_LABEL, connection),
    }
}

/// A SQL request's bound values as pairs named by their place in the statement, the way the
/// placeholders number them, so the values read beside the query they fill.
pub fn sql_params(params: &[serde_json::Value]) -> HeaderPairs {
    params
        .iter()
        .enumerate()
        .map(|(index, value)| {
            let text = value.as_str().map_or_else(|| value.to_string(), str::to_owned);
            ((index + 1).to_string(), text)
        })
        .collect()
}

/// What a Kafka request sent: a producer's messages, or for a consumer, which sends none, the
/// read it named.
pub fn kafka_sent(messages: &[serde_json::Value], read: Option<&serde_json::Value>) -> serde_json::Value {
    read.cloned()
        .unwrap_or_else(|| serde_json::Value::Array(messages.to_vec()))
}

/// The as-sent request taken apart for its sub tabs.
#[derive(Debug, Clone, PartialEq)]
pub struct SentParts {
    /// The body as sent; a gRPC message pretty-printed.
    pub body: String,
    pub headers: HeaderPairs,
    /// The URL's query, undecoded, exactly as it went out; empty for gRPC.
    pub params: HeaderPairs,
}

pub fn sent_parts(sent: &SentRequest) -> SentParts {
    match sent {
        SentRequest::Http { url, headers, body, .. } => SentParts {
            body: body.clone().unwrap_or_default(),
            headers: headers.clone(),
            params: query_pairs(url),
        },
        SentRequest::Grpc { metadata, message, .. } => SentParts {
            body: stringify_pretty(message),
            headers: metadata.clone(),
            params: Vec::new(),
        },
        SentRequest::Kafka { messages, read, .. } => SentParts {
            body: stringify_pretty(&kafka_sent(messages, read.as_ref())),
            headers: Vec::new(),
            params: Vec::new(),
        },
        SentRequest::Sql { query, params, .. } => SentParts {
            body: query.clone(),
            headers: Vec::new(),
            params: sql_params(params),
        },
    }
}

fn query_pairs(url: &str) -> HeaderPairs {
    let Some((_, query)) = url.split_once(QUERY_MARK) else {
        return Vec::new();
    };
    let query = query.split('#').next().unwrap_or_default();
    query
        .split(PAIR_SEPARATOR)
        .filter(|pair| !pair.is_empty())
        .map(|pair| match pair.split_once(KEY_SEPARATOR) {
            Some((key, value)) => (key.to_owned(), value.to_owned()),
            None => (pair.to_owned(), String::new()),
        })
        .collect()
}

/// `word` as one POSIX shell word: bare when nothing in it is special, else single-quoted with
/// each `'` closed, escaped and reopened.
pub fn shell_quote(word: &str) -> String {
    if !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || SHELL_SAFE.contains(c))
    {
        return word.to_owned();
    }
    format!("'{}'", word.replace('\'', r"'\''"))
}

/// The as-sent request as the command line that sends it again: curl for HTTP, grpcurl for gRPC.
/// `target` is the gRPC host the row recorded; the URL carries HTTP's.
pub fn sent_command(sent: &SentRequest, target: Option<&str>) -> String {
    match sent {
        SentRequest::Http {
            method,
            url,
            headers,
            body,
        } => curl_command(method, url, headers, body.as_deref()),
        SentRequest::Grpc {
            method_path,
            metadata,
            message,
        } => grpcurl_command(target.unwrap_or_default(), method_path, metadata, message),
        // No command line sends a Kafka record the way preman does; the messages stand in.
        SentRequest::Kafka { messages, read, .. } => stringify_pretty(&kafka_sent(messages, read.as_ref())),
        // The statement as the server got it; its values are bound apart from it, never pasted in.
        SentRequest::Sql { query, .. } => query.clone(),
    }
}

pub(crate) fn curl_command(method: &str, url: &str, headers: &HeaderPairs, body: Option<&str>) -> String {
    let mut words = vec!["curl".to_owned()];
    // curl sends GET unless told otherwise, and POST once it has a body.
    if method != GET || body.is_some() {
        words.push(format!("-X {}", shell_quote(method)));
    }
    words.push(shell_quote(url));
    for (name, value) in headers {
        words.push(format!("-H {}", shell_quote(&format!("{name}: {value}"))));
    }
    if let Some(body) = body {
        words.push(format!("--data-raw {}", shell_quote(body)));
    }
    words.join(COMMAND_BREAK)
}

fn grpcurl_command(target: &str, method_path: &str, metadata: &HeaderPairs, message: &serde_json::Value) -> String {
    let mut words = vec!["grpcurl".to_owned()];
    // A bare host:port is how preman writes a plaintext target; `grpcs://` is the one with TLS.
    let host = if let Some(host) = target.strip_prefix(TLS_SCHEME) {
        host
    } else {
        words.push("-plaintext".to_owned());
        target.strip_prefix(PLAINTEXT_SCHEME).unwrap_or(target)
    };
    // The recorded target ends in `/method`; grpcurl takes the authority alone, which has no `/`.
    let host = host.split('/').next().unwrap_or(host);
    for (name, value) in metadata {
        words.push(format!("-H {}", shell_quote(&format!("{name}: {value}"))));
    }
    words.push(format!("-d {}", shell_quote(&message.to_string())));
    words.push(shell_quote(host));
    words.push(shell_quote(method_path.trim_start_matches('/')));
    words.join(COMMAND_BREAK)
}

/// Bytes in the settings' whole megabytes, rounded to the nearest.
pub fn megabytes(bytes: u64) -> u64 {
    (bytes + BYTES_PER_MB / 2) / BYTES_PER_MB
}

/// A typed megabyte count as bytes; nothing for a value that is not a positive number.
pub fn parse_megabytes(text: &str) -> Option<u64> {
    let value = text
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite() && *value > 0.0)?;
    Some((value * BYTES_PER_MB as f64).round() as u64)
}

/// A typed entry count; nothing for a value that is not a positive whole number.
pub fn parse_entries(text: &str) -> Option<u32> {
    text.trim().parse::<u32>().ok().filter(|count| *count > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::Status;
    use protocol::history::{HistoryBody, HistoryEntry};

    const TODAY_DAY: Day = Day {
        year: 2026,
        month: 12,
        day: 3,
    };
    const YESTERDAY_DAY: Day = Day {
        year: 2026,
        month: 12,
        day: 2,
    };

    fn row(id: i64, at: u64, agent: Option<&str>) -> HistoryRow {
        HistoryRow {
            id,
            kind: HistoryKind::Request,
            at,
            name: format!("request {id}"),
            node_id: Some("c/r.request.yaml".to_owned()),
            method: Some("GET".to_owned()),
            target: None,
            status: Some(Status::Code(200)),
            exit_code: Some(0),
            failure: None,
            duration_ms: Some(12.0),
            size: Some(10),
            agent: agent.map(str::to_owned),
            outcome: None,
            via: if agent.is_some() {
                HistoryVia::Mcp
            } else {
                HistoryVia::App
            },
        }
    }

    #[test]
    fn given_days_when_labelled_then_today_and_yesterday_are_words_and_older_are_dates() {
        assert_eq!(day_label(TODAY_DAY, TODAY_DAY, YESTERDAY_DAY), "Today");
        assert_eq!(day_label(YESTERDAY_DAY, TODAY_DAY, YESTERDAY_DAY), "Yesterday");
        let earlier = Day {
            year: 2026,
            month: 11,
            day: 30,
        };
        assert_eq!(day_label(earlier, TODAY_DAY, YESTERDAY_DAY), "Nov 30");
        let last_year = Day {
            year: 2025,
            month: 1,
            day: 9,
        };
        assert_eq!(day_label(last_year, TODAY_DAY, YESTERDAY_DAY), "Jan 9, 2025");
    }

    #[test]
    fn given_rows_over_two_days_when_listed_then_each_day_has_one_heading_in_order() {
        let rows = [row(3, 300, None), row(2, 200, None), row(1, 100, None)];
        let day_of = |at: u64| if at >= 200 { TODAY_DAY } else { YESTERDAY_DAY };
        assert_eq!(
            list_items(&rows, day_of, TODAY_DAY, YESTERDAY_DAY),
            [
                ListItem::Day("Today".to_owned()),
                ListItem::Row(0),
                ListItem::Row(1),
                ListItem::Day("Yesterday".to_owned()),
                ListItem::Row(2),
            ]
        );
    }

    #[test]
    fn given_no_rows_when_listed_then_there_is_no_heading() {
        assert!(list_items(&[], |_| TODAY_DAY, TODAY_DAY, YESTERDAY_DAY).is_empty());
    }

    #[test]
    fn given_mixed_senders_when_counted_and_filtered_then_agents_are_told_from_you() {
        let rows = [row(1, 1, None), row(2, 2, Some("Claude")), row(3, 3, Some("Codex"))];
        assert_eq!(
            source_counts(&rows),
            SourceCounts {
                all: 3,
                you: 1,
                agents: 2
            }
        );
        assert!(matches_source(&rows[0], HistorySource::You));
        assert!(!matches_source(&rows[0], HistorySource::Agents));
        assert!(matches_source(&rows[1], HistorySource::Agents));
        assert!(matches_source(&rows[1], HistorySource::All));
        let ids = |source| shown_rows(&rows, source).iter().map(|row| row.id).collect::<Vec<_>>();
        assert_eq!(ids(HistorySource::Agents), [2, 3]);
        assert_eq!(ids(HistorySource::You), [1]);
    }

    #[test]
    fn given_a_root_when_named_then_its_last_segment_is_the_name_on_either_separator() {
        assert_eq!(workspace_name("/Users/me/work/payments/"), "payments");
        assert_eq!(workspace_name(r"C:\work\payments"), "payments");
        assert_eq!(workspace_name("/"), "/");
    }

    #[test]
    fn given_names_when_monogrammed_then_two_words_give_initials_and_one_gives_two_letters() {
        assert_eq!(monogram("Claude Code"), "CC");
        assert_eq!(monogram("claude-code"), "CC");
        assert_eq!(monogram("Cursor"), "Cu");
        assert_eq!(monogram("X"), "X");
        assert_eq!(monogram(""), "");
    }

    #[test]
    fn given_senders_when_labelled_then_the_way_in_follows_the_name() {
        assert_eq!(sender(None, HistoryVia::App), Sender::You { cli: false });
        assert_eq!(
            sender(Some("claude-code"), HistoryVia::Mcp),
            Sender::Agent {
                name: "claude-code".to_owned(),
                monogram: "CC".to_owned(),
                cli: false,
            }
        );
        assert_eq!(sender_label(&sender(None, HistoryVia::App)), "You");
        assert_eq!(sender_label(&sender(None, HistoryVia::Cli)), "You · CLI");
        assert_eq!(sender_label(&sender(Some("Cursor"), HistoryVia::Mcp)), "Cursor · MCP");
        assert_eq!(sender_label(&sender(Some("Cursor"), HistoryVia::Cli)), "Cursor · CLI");
        assert_eq!(sender_label(&sender(Some(" "), HistoryVia::Mcp)), "Agent · MCP");
    }

    #[test]
    fn given_a_tool_row_when_its_sender_is_read_then_it_came_through_mcp() {
        let tool = HistoryRow {
            kind: HistoryKind::Tool,
            via: HistoryVia::Cli,
            ..row(1, 1, Some("Codex"))
        };
        assert_eq!(sender_label(&row_sender(&tool)), "Codex · MCP");
    }

    #[test]
    fn given_an_agent_entry_when_led_then_it_names_the_way_in() {
        assert_eq!(agent_lead(Some("Codex"), HistoryVia::Mcp), "Codex through MCP");
        assert_eq!(agent_lead(Some("Codex"), HistoryVia::Cli), "Codex through the CLI");
        assert_eq!(agent_lead(None, HistoryVia::Mcp), "Agent through MCP");
    }

    #[test]
    fn given_the_readers_cli_send_when_its_facts_are_read_then_they_say_cli() {
        let cli = HistoryRow {
            via: HistoryVia::Cli,
            ..row(1, 1, None)
        };
        assert_eq!(facts_via(&cli), Some("CLI"));
        assert_eq!(facts_via(&row(2, 2, None)), None);
        let agent = HistoryRow {
            via: HistoryVia::Cli,
            ..row(3, 3, Some("Codex"))
        };
        assert_eq!(facts_via(&agent), None);
    }

    #[test]
    fn given_tool_outcomes_when_tagged_then_a_success_says_what_the_tool_did() {
        assert_eq!(outcome_tag("set_variable", "ok"), ("edited", Tone::Neutral));
        assert_eq!(outcome_tag("cancel_run", "ok"), ("cancelled", Tone::Neutral));
        assert_eq!(outcome_tag("read_body", "ok"), ("read", Tone::Neutral));
        assert_eq!(outcome_tag("run", "ok"), ("ran", Tone::Neutral));
        assert_eq!(outcome_tag("write_request", "refused"), ("refused", Tone::Warn));
        assert_eq!(outcome_tag("run", "unauthorized"), ("unauthorized", Tone::Danger));
    }

    #[test]
    fn given_a_failure_without_status_when_read_then_it_is_tagged_failed() {
        let mut failed = row(1, 1, None);
        failed.status = None;
        failed.failure = Some("connection refused".to_owned());
        assert!(failed_without_status(&failed));
        assert!(!failed_without_status(&row(2, 2, None)));
    }

    #[test]
    fn given_counts_when_described_then_the_noun_agrees() {
        assert_eq!(header_meta("Payments", 1), "Payments · 1 entry");
        assert_eq!(header_meta("Payments", 12), "Payments · 12 entries");
        assert_eq!(header_meta("", 0), "0 entries");
    }

    #[test]
    fn given_an_entry_among_rows_when_picked_then_its_position_counts_from_the_oldest() {
        let rows = [row(9, 3, None), row(7, 2, None), row(4, 1, None)];
        assert_eq!(position_of(&rows, 9), Some(3));
        assert_eq!(position_of(&rows, 4), Some(1));
        assert_eq!(position_of(&rows, 1), None);
        assert_eq!(pick_position(3, 3), "3 of 3");
        assert_eq!(pick_heading("Login", 3), "Login · 3 responses");
        assert_eq!(pick_heading("Login", 1), "Login · 1 response");
    }

    #[test]
    fn given_rows_when_the_chip_names_one_then_it_is_the_picked_or_else_the_newest() {
        let rows = [row(9, 3, None), row(7, 2, None)];
        assert_eq!(chip_row(&rows, None).map(|(row, at)| (row.id, at)), Some((9, 2)));
        assert_eq!(chip_row(&rows, Some(7)).map(|(row, at)| (row.id, at)), Some((7, 1)));
        assert_eq!(chip_row(&rows, Some(1)).map(|(row, at)| (row.id, at)), None);
        assert_eq!(chip_row(&[], None).map(|(row, at)| (row.id, at)), None);
    }

    #[test]
    fn given_two_sends_in_one_second_when_timed_then_only_they_show_milliseconds() {
        let rows = [row(3, 5_250, None), row(2, 5_040, None), row(1, 3_000, None)];
        let clock = |at: u64| format!("t{}", at / 1000);
        assert_eq!(pick_clocks(&rows, clock), ["t5.250", "t5.040", "t3"]);
    }

    #[test]
    fn given_rows_when_their_senders_are_compared_then_only_a_mix_is_named() {
        assert!(!senders_mixed(&[row(1, 1, None), row(2, 2, None)]));
        assert!(senders_mixed(&[row(1, 1, None), row(2, 2, Some("Codex"))]));
        assert!(!senders_mixed(&[]));
    }

    #[test]
    fn given_a_time_when_stamped_then_only_another_days_names_its_day() {
        assert_eq!(day_stamp(TODAY_DAY, TODAY_DAY, YESTERDAY_DAY, "14:02:11"), "14:02:11");
        assert_eq!(
            day_stamp(YESTERDAY_DAY, TODAY_DAY, YESTERDAY_DAY, "14:02:11"),
            "Yesterday 14:02:11"
        );
    }

    #[test]
    fn given_a_cut_body_when_noted_then_both_sizes_show_and_a_whole_one_has_no_note() {
        assert_eq!(cut_note(1024, 2048), Some("Cut at 1.0 KB of 2.0 KB".to_owned()));
        assert_eq!(cut_note(10, 10), None);
    }

    #[test]
    fn given_words_when_quoted_then_only_special_ones_are_and_quotes_survive() {
        assert_eq!(shell_quote("https://x.test/a"), "https://x.test/a");
        assert_eq!(shell_quote("a b"), "'a b'");
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
        assert_eq!(shell_quote(""), "''");
        assert_eq!(shell_quote("$HOME"), "'$HOME'");
    }

    #[test]
    fn given_an_http_request_when_copied_then_curl_sends_it_as_it_was_sent() {
        let get = SentRequest::Http {
            method: "GET".to_owned(),
            url: "https://api.test/users?q=a b".to_owned(),
            headers: vec![("Accept".to_owned(), "application/json".to_owned())],
            body: None,
        };
        assert_eq!(
            sent_command(&get, None),
            "curl \\\n  'https://api.test/users?q=a b' \\\n  -H 'Accept: application/json'"
        );
        let post = SentRequest::Http {
            method: "POST".to_owned(),
            url: "https://api.test/users".to_owned(),
            headers: Vec::new(),
            body: Some(r#"{"name":"O'Neil"}"#.to_owned()),
        };
        assert_eq!(
            sent_command(&post, None),
            "curl \\\n  -X POST \\\n  https://api.test/users \\\n  --data-raw '{\"name\":\"O'\\''Neil\"}'"
        );
    }

    #[test]
    fn given_a_grpc_request_when_copied_then_grpcurl_names_host_and_method() {
        let sent = SentRequest::Grpc {
            method_path: "/demo.Users/Get".to_owned(),
            metadata: vec![("authorization".to_owned(), "Bearer t".to_owned())],
            message: serde_json::json!({"id": 1}),
        };
        assert_eq!(
            sent_command(&sent, Some("localhost:50051")),
            "grpcurl \\\n  -plaintext \\\n  -H 'authorization: Bearer t' \\\n  -d '{\"id\":1}' \\\n  localhost:50051 \\\n  demo.Users/Get"
        );
        assert!(!sent_command(&sent, Some("grpcs://api.test:443")).contains("-plaintext"));
    }

    #[test]
    fn given_a_recorded_grpc_target_when_copied_then_grpcurl_gets_the_authority_alone() {
        let sent = SentRequest::Grpc {
            method_path: "demo.Users/Get".to_owned(),
            metadata: Vec::new(),
            message: serde_json::json!({}),
        };
        assert_eq!(
            sent_command(&sent, Some("grpcs://api.test:443/demo.Users/Get")),
            "grpcurl \\\n  -d '{}' \\\n  api.test:443 \\\n  demo.Users/Get"
        );
    }

    #[test]
    fn given_a_url_with_a_query_when_taken_apart_then_params_are_as_sent() {
        let sent = SentRequest::Http {
            method: "GET".to_owned(),
            url: "https://x.test/p?a=1&b&c=%20#top".to_owned(),
            headers: Vec::new(),
            body: None,
        };
        let parts = sent_parts(&sent);
        assert_eq!(
            parts.params,
            [
                ("a".to_owned(), "1".to_owned()),
                ("b".to_owned(), String::new()),
                ("c".to_owned(), "%20".to_owned())
            ]
        );
        assert_eq!(sent_line(&sent, None), ("GET", "https://x.test/p?a=1&b&c=%20#top"));
    }

    #[test]
    fn given_a_grpc_call_when_shown_then_the_line_is_its_target_once() {
        let sent = SentRequest::Grpc {
            method_path: "echo.v1.Echo/Say".to_owned(),
            metadata: Vec::new(),
            message: serde_json::json!({}),
        };
        let target = "grpcs://echo.test:443/echo.v1.Echo/Say";

        assert_eq!(sent_line(&sent, Some(target)), ("gRPC", target));
        assert_eq!(sent_line(&sent, None), ("gRPC", "echo.v1.Echo/Say"));
    }

    #[test]
    fn given_a_kafka_read_when_shown_then_it_is_a_consume_with_the_read_it_named() {
        let read = serde_json::json!({ "topics": [{ "name": "orders" }], "start": "beginning" });
        let consumer = SentRequest::Kafka {
            brokers: vec!["localhost:9092".to_owned()],
            messages: Vec::new(),
            read: Some(read.clone()),
        };
        let producer = SentRequest::Kafka {
            brokers: vec!["localhost:9092".to_owned()],
            messages: vec![serde_json::json!({ "topic": "orders" })],
            read: None,
        };

        assert_eq!(sent_line(&consumer, None), ("CONSUME", "localhost:9092"));
        assert_eq!(sent_line(&producer, None), ("PRODUCE", "localhost:9092"));
        assert_eq!(sent_parts(&consumer).body, stringify_pretty(&read));
        assert_eq!(sent_command(&consumer, None), stringify_pretty(&read));
        assert_eq!(
            sent_parts(&producer).body,
            stringify_pretty(&serde_json::json!([{ "topic": "orders" }]))
        );
    }

    #[test]
    fn given_an_entry_when_shown_as_a_run_then_its_body_reads_what_was_stored() {
        let entry = HistoryEntry {
            row: row(5, 1000, None),
            root: "/ws".to_owned(),
            run_id: "run-1".to_owned(),
            iteration: 0,
            environment: None,
            sent: None,
            head: None,
            body: Some(HistoryBody {
                byte_length: 4096,
                stored: 1024,
                content_type: Some("application/json".to_owned()),
            }),
            frames: Vec::new(),
            response_failure: None,
            tests: Vec::new(),
            console: Vec::new(),
            return_code: None,
            agent: None,
            flow_run: None,
            flow_node: None,
        };
        let run = entry_run(&entry);
        let body = run.body.expect("a body");
        assert_eq!(body.handle, "history:5");
        assert_eq!(body.byte_length, 1024);
        assert!(body.truncated);
        assert_eq!(run.status, RequestStatus::Done);
        assert_eq!(run.finished_at, Some(1012.0));
        assert!(run.stream.is_none());
    }

    #[test]
    fn given_typed_limits_when_parsed_then_only_positive_numbers_are_taken() {
        assert_eq!(parse_megabytes("2"), Some(2 * BYTES_PER_MB));
        assert_eq!(parse_megabytes("0.5"), Some(BYTES_PER_MB / 2));
        assert_eq!(parse_megabytes("0"), None);
        assert_eq!(parse_megabytes("lots"), None);
        assert_eq!(parse_entries("1500"), Some(1500));
        assert_eq!(parse_entries("-1"), None);
        assert_eq!(megabytes(5 * BYTES_PER_MB), 5);
    }
}
