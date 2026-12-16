//! What history holds, as a front end reads it: entries, the lists of them, the settings, the
//! MCP server's activity, and the calls a mock listener captured.

use serde::{Deserialize, Serialize};

use preman_flow::wire::{FlowEnvelope, PacketId, StopReason};
use preman_mock::CapturedCall;
use preman_runner::wire::{
    ConsoleLine, ExitCode, ResponseFailure, ResponseHead, SentRequest, SseFrame, Status, TestResult,
};

/// What an agent is called when its client did not say.
pub const UNNAMED_AGENT: &str = "Agent";

const DEFAULT_MAX_ENTRIES: u32 = 500;
const DEFAULT_MAX_BODY_BYTES: u64 = 10 * 1024 * 1024;
const DEFAULT_MAX_WORKSPACE_BYTES: u64 = 256 * 1024 * 1024;

/// What the user chose in Settings → History. Recording is on until they turn it off.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HistorySettings {
    pub enabled: bool,
    /// Entries kept per workspace; the oldest go first.
    pub max_entries: u32,
    /// A response body longer than this is kept cut, and marked so.
    pub max_body_bytes: u64,
    /// Everything one workspace keeps, bodies included.
    pub max_workspace_bytes: u64,
}

impl Default for HistorySettings {
    fn default() -> Self {
        Self {
            enabled: true,
            max_entries: DEFAULT_MAX_ENTRIES,
            max_body_bytes: DEFAULT_MAX_BODY_BYTES,
            max_workspace_bytes: DEFAULT_MAX_WORKSPACE_BYTES,
        }
    }
}

/// Who a list shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HistorySource {
    #[default]
    All,
    You,
    Agents,
}

/// Which outcomes a list shows: `Failed` is anything that did not end with exit code 0.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HistoryOutcome {
    #[default]
    Any,
    Ok,
    Failed,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HistoryQuery {
    pub root: String,
    /// Matched, ignoring case, against the name, URL, status and agent.
    pub text: String,
    pub source: HistorySource,
    pub outcome: HistoryOutcome,
    /// Only this request's entries, newest first: the response pane's earlier responses.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
    /// Requests only, without the agents' other tool calls.
    pub requests_only: bool,
}

/// A row of the list: a request sent, or another tool an agent called.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HistoryKind {
    Request,
    Tool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryRow {
    pub id: i64,
    pub kind: HistoryKind,
    /// When it was sent or called, in Unix milliseconds.
    pub at: u64,
    /// The request's name, or the tool's.
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
    /// `GET`, `POST`, … or `gRPC`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    /// The URL or gRPC method sent to, or what a tool was called on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<Status>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<ExitCode>,
    /// Why it got no response, when it did not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<f64>,
    /// The response body's whole length.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// The agent's client, as it named itself; `None` when the user sent it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// A tool call's outcome: `ok`, `refused` or `unauthorized`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
    /// What it came through: the window, an agent's MCP call, or the command line.
    #[serde(default)]
    pub via: HistoryVia,
}

/// The way into the history an entry took.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HistoryVia {
    #[default]
    App,
    Mcp,
    Cli,
}

/// An agent's part in an entry: which client, through which tool, and why, when it said.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryAgent {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client: Option<String>,
    pub tool: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purpose: Option<String>,
}

/// A kept response body: `stored` bytes of `byte_length`; fewer when it was cut.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryBody {
    pub byte_length: u64,
    pub stored: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
}

/// One request as it was sent and what came back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    #[serde(flatten)]
    pub row: HistoryRow,
    pub root: String,
    pub run_id: String,
    pub iteration: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent: Option<SentRequest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<ResponseHead>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<HistoryBody>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frames: Vec<SseFrame>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_failure: Option<ResponseFailure>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tests: Vec<TestResult>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub console: Vec<ConsoleLine>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub return_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<HistoryAgent>,
    /// The flow run that sent it, when a flow's request node did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow_run: Option<i64>,
    /// The node of that flow that sent it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow_node: Option<String>,
}

/// The reference `preman flow log` and `read_flow_run` take for the newest run.
pub const LAST_RUN: &str = "last";
/// Flow runs kept per workspace; the oldest go first (plan 034, record 105).
pub const KEPT_FLOW_RUNS: u32 = 100;
/// A source's missed items kept from the start of a run, and as many from its end; the ones
/// between are counted by one `dropped` event.
pub const KEPT_MISSED_ITEMS: usize = 200;

/// Which flow runs a list wants: one workspace's, one flow's when `file` names it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FlowRunQuery {
    pub root: String,
    /// The flow's node id, `postman/flows/<name>.flow`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// At most this many, newest first; every kept one when absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// One flow run as a list shows it. A run still going has no `exitCode`, `stop` or
/// `durationMs` yet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlowRunRow {
    /// The history's number for it: `preman flow log <id>`.
    pub id: i64,
    /// The engine's id, the one its events carry.
    pub run_id: String,
    /// The flow's node id, `postman/flows/<name>.flow`.
    pub file: String,
    /// The flow's name when it ran.
    pub name: String,
    /// Unix milliseconds.
    pub started: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<f64>,
    /// The stop reason's tag: `completed`, `node-failed`, `timeout`, …
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<ExitCode>,
    /// The stop explanation, the sentence the log ends with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scenario: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
    #[serde(default)]
    pub via: HistoryVia,
    /// The agent's client, when an agent ran it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    pub graph_hash: String,
}

/// A kept packet: `stored` bytes of its JSON, all of it unless `cut`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlowPacket {
    pub id: PacketId,
    /// The whole packet's length.
    pub bytes: u64,
    /// Cut at Settings → History's body limit, or only the preview the event carried when the
    /// body was no longer held.
    pub cut: bool,
    pub data: String,
}

/// One flow run whole: its row, every kept event in order, and its packets. Replaying the
/// events gives the canvas the states the live run showed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlowRunRecord {
    #[serde(flatten)]
    pub row: FlowRunRow,
    pub root: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_reason: Option<StopReason>,
    pub events: Vec<FlowEnvelope>,
    pub packets: Vec<FlowPacket>,
}

/// A header value replaced on recording and on reading by an agent.
pub const MASK: &str = "••••••";
/// Words that make a header, variable or field a credential.
const SECRET_KEYS: [&str; 9] = [
    "token",
    "secret",
    "password",
    "passwd",
    "apikey",
    "api_key",
    "authorization",
    "credential",
    "private",
];
/// Headers that carry a session without naming a credential.
const SECRET_HEADERS: [&str; 3] = ["cookie", "set-cookie", "x-api-key"];

/// Whether `key` names a credential.
#[must_use]
pub fn is_secret(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    SECRET_HEADERS.contains(&key.as_str()) || SECRET_KEYS.iter().any(|word| key.contains(word))
}

/// One workspace's share of the file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryUsage {
    pub root: String,
    pub name: String,
    pub entries: u64,
    pub by_agents: u64,
    pub bytes: u64,
}

/// The History tab's whole view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryStatus {
    pub settings: HistorySettings,
    /// The SQLite file everything is kept in.
    pub file: String,
    pub workspaces: Vec<HistoryUsage>,
    /// Why the file could not be opened, when it could not; nothing is recorded then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// How an MCP tool call ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum McpOutcome {
    Ok,
    /// The tool answered with an error: a name that resolved to nothing, a file that would not load.
    Refused,
    /// The request carried no token, or the wrong one; it reached no tool.
    Unauthorized,
}

impl McpOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Refused => "refused",
            Self::Unauthorized => "unauthorized",
        }
    }
}

/// One call an agent made: what, on what, and how it ended. Never its arguments or its answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpActivity {
    /// Unix milliseconds.
    pub at: u64,
    pub tool: String,
    pub outcome: McpOutcome,
    pub duration_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
    /// The request, folder or variable the call named.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}

/// A mock listener's captures kept per workspace; the oldest go first (record 122).
pub const KEPT_MOCK_CALLS: usize = 1000;
/// Everything one workspace's captures keep, bodies included; past it the oldest go first.
pub const MOCK_BYTES_PER_WORKSPACE: u64 = 64 * 1024 * 1024;

/// Which kept mock calls a list wants: one workspace's, one listener run's when `session` names
/// it. Oldest first either way.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MockCallQuery {
    pub root: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// Only calls kept after this one: what a follower has not read yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<i64>,
    /// With `after`, the first this many after it; without, the newest this many. Every kept
    /// one when absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    /// Only one code mock's calls, by its key; the example mock's calls have none (record 125).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mock: Option<String>,
}

/// One `pm.state` value a code mock keeps (record 125): per workspace, mock and session, never in
/// the workspace's files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MockStateRow {
    pub session: String,
    pub key: String,
    /// JSON.
    pub value: String,
    /// The value's length as JSON.
    pub size: u64,
    /// Unix milliseconds.
    pub changed_at: u64,
    /// The call that wrote it last: `POST /cart/items`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caused_by: Option<String>,
}

/// One change a running code mock made to its state, written behind the call that made it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MockStateChange {
    /// The mock's key: its `id`, else its folder.
    pub mock: String,
    pub session: String,
    /// `None` empties the session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// The value after the change, as JSON; `None` when the key is gone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    pub at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caused_by: Option<String>,
}

/// One kept mock call as a list shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MockCallRow {
    /// The history's number for it: `preman mock calls <id>`.
    pub id: i64,
    /// The listener run that received it.
    pub session: String,
    /// Unix milliseconds.
    pub at: u64,
    pub method: String,
    /// Raw, before percent-decoding.
    pub path: String,
    /// Raw, without the `?`; empty when the call had none.
    pub query: String,
    pub status: u16,
    /// Who answered: `example`, `ambiguous`, `noMatch`, `unmatched`, `refused`, `preflight` or
    /// `script`.
    pub answer: String,
    /// The code mock that answered, by its key; `None` for the example mock.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mock: Option<String>,
    /// The request whose example answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_file: Option<String>,
    /// That example's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub example: Option<String>,
    pub duration_ms: u64,
    /// The body's whole size, also when it was clipped or not read.
    pub size: u64,
    pub clipped: bool,
    pub via: HistoryVia,
}

/// One kept mock call whole: its row, and the call as the listener captured it with the body
/// as kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MockCallRecord {
    pub row: MockCallRow,
    pub root: String,
    pub call: CapturedCall,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_a_stored_object_missing_keys_when_read_then_the_defaults_fill_them() {
        let settings: HistorySettings = serde_json::from_str(r#"{"maxEntries":20}"#).unwrap();
        assert_eq!(
            settings,
            HistorySettings {
                max_entries: 20,
                ..HistorySettings::default()
            }
        );
        assert!(settings.enabled);
    }

    #[test]
    fn given_an_empty_query_when_read_then_it_lists_everything() {
        let query: HistoryQuery = serde_json::from_str(r#"{"root":"/ws"}"#).unwrap();
        assert_eq!(query.source, HistorySource::All);
        assert_eq!(query.outcome, HistoryOutcome::Any);
        assert!(query.node_id.is_none());
    }

    #[test]
    fn given_a_request_row_when_written_then_the_entry_flattens_it() {
        let row = HistoryRow {
            id: 3,
            kind: HistoryKind::Request,
            at: 1,
            name: "Login".to_owned(),
            node_id: None,
            method: Some("POST".to_owned()),
            target: None,
            status: Some(Status::Code(200)),
            exit_code: Some(0),
            failure: None,
            duration_ms: Some(12.0),
            size: None,
            agent: None,
            outcome: None,
            via: HistoryVia::App,
        };
        let json = serde_json::to_value(&row).unwrap();
        assert_eq!(json["kind"], "request");
        assert_eq!(json["status"], 200);
        assert!(json.get("agent").is_none());
    }
}
