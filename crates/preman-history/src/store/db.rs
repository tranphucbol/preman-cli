//! The history file (record 095): one SQLite database in the profile, holding every workspace's
//! entries, their response bodies, the MCP server's activity, and the settings; flow runs
//! (`flow_db`) and mock captures (`mock_db`) beside them. The app and the
//! command line both write it; SQLite's own locking keeps two writers apart.
//!
//! A body is a BLOB read a window at a time with `substr`, so the viewer in front of a 10 MB body
//! holds what it shows, as it does for a body the engine holds.

use std::path::Path;
use std::time::Duration;

use preman_runner::wire::{
    BodyWindow, ConsoleLine, ExitCode, ResponseFailure, ResponseHead, SentRequest, SseFrame,
    Status, TestResult,
};
use rusqlite::{
    Connection, ErrorCode, OptionalExtension, Row, Transaction, TransactionBehavior, params,
};
use serde::{Deserialize, Serialize};

use crate::model::{
    HistoryAgent, HistoryBody, HistoryEntry, HistoryKind, HistoryOutcome, HistoryQuery, HistoryRow,
    HistorySettings, HistorySource, HistoryVia, McpActivity, McpOutcome, UNNAMED_AGENT,
};

/// Bumped with each change to the tables; `migrate` takes an older file forward.
const SCHEMA_VERSION: i64 = 4;
/// The version that added flow runs (record 105).
const FLOWS_VERSION: i64 = 2;
/// The version that added a mock listener's captured calls (record 122).
const MOCKS_VERSION: i64 = 3;
/// The version that added code mocks' state and which mock answered a call (record 126).
const STATE_VERSION: i64 = 4;
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
/// How long an open waits before trying a held file again.
const BUSY_RETRY: Duration = Duration::from_millis(10);
/// The MCP activity kept, across every workspace; the oldest go first.
const KEPT_ACTIVITY: i64 = 1000;
/// The most rows one list answers. Retention keeps a workspace well under it.
const LIST_LIMIT: i64 = 2000;
/// An agent's tool calls the timeline shows besides its runs: the ones that changed something.
/// Every other call shows only when it was refused, and all of them in Settings → MCP.
const TIMELINE_TOOLS: [&str; 4] = [
    "write_request",
    "import_request",
    "set_variable",
    "cancel_run",
];
/// The owner alone reads the file: it holds requests exactly as sent, secrets included.
#[cfg(unix)]
const FILE_MODE: u32 = 0o600;

pub(super) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS entries (
    id INTEGER PRIMARY KEY,
    root TEXT NOT NULL,
    at INTEGER NOT NULL,
    run_key TEXT NOT NULL,
    run_id TEXT NOT NULL,
    iteration INTEGER NOT NULL,
    node_id TEXT NOT NULL,
    name TEXT NOT NULL,
    method TEXT,
    target TEXT,
    status TEXT,
    exit_code INTEGER,
    failure TEXT,
    duration_ms REAL,
    size INTEGER,
    environment TEXT,
    agent_client TEXT,
    agent_tool TEXT,
    agent_purpose TEXT,
    via TEXT NOT NULL DEFAULT 'app',
    detail TEXT NOT NULL,
    bytes INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS entries_by_root ON entries (root, id DESC);
CREATE INDEX IF NOT EXISTS entries_by_node ON entries (root, node_id, id DESC);
CREATE INDEX IF NOT EXISTS entries_by_run ON entries (run_key);
CREATE TABLE IF NOT EXISTS bodies (
    entry INTEGER PRIMARY KEY REFERENCES entries (id) ON DELETE CASCADE,
    data BLOB NOT NULL
);
CREATE TABLE IF NOT EXISTS activity (
    id INTEGER PRIMARY KEY,
    at INTEGER NOT NULL,
    tool TEXT NOT NULL,
    outcome TEXT NOT NULL,
    duration_ms INTEGER NOT NULL,
    client TEXT,
    root TEXT,
    target TEXT
);
CREATE INDEX IF NOT EXISTS activity_by_root ON activity (root, id DESC);
CREATE TABLE IF NOT EXISTS settings (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    value TEXT NOT NULL
);
";

/// Everything of an entry the list does not need, kept as one JSON column.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Detail {
    pub sent: Option<SentRequest>,
    pub head: Option<ResponseHead>,
    pub body: Option<HistoryBody>,
    pub frames: Vec<SseFrame>,
    pub response_failure: Option<ResponseFailure>,
    pub tests: Vec<TestResult>,
    pub console: Vec<ConsoleLine>,
    pub return_code: Option<String>,
}

/// An entry as the recorder finished it, about to be written.
#[derive(Debug)]
pub struct NewEntry {
    pub root: String,
    pub at: u64,
    pub run_key: String,
    pub run_id: String,
    pub iteration: u64,
    pub node_id: String,
    pub name: String,
    pub method: Option<String>,
    pub target: Option<String>,
    pub status: Option<Status>,
    pub exit_code: ExitCode,
    pub failure: Option<String>,
    pub duration_ms: Option<f64>,
    pub size: Option<u64>,
    pub environment: Option<String>,
    pub agent: Option<HistoryAgent>,
    pub via: HistoryVia,
    pub detail: Detail,
    pub body: Option<Vec<u8>>,
    /// The flow run that sent it, by its key; the writer turns it into the run's number.
    pub flow_key: Option<String>,
    pub flow_node: Option<String>,
}

/// Opens (or makes) the file, readable by its owner alone, and brings its tables up to date.
pub fn open(file: &Path) -> rusqlite::Result<Connection> {
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    restrict(file);
    let connection = Connection::open(file)?;
    connection.busy_timeout(BUSY_TIMEOUT)?;
    // Before any table exists, or it has no effect: retention frees pages with
    // `incremental_vacuum` instead of rewriting the whole file.
    // A second process opening the file as it is made, or changing its journal, is told
    // "locked" at once rather than waited for; it waits here as for any write.
    patiently(|| connection.pragma_update(None, "auto_vacuum", "INCREMENTAL"))?;
    patiently(|| connection.pragma_update(None, "journal_mode", "WAL"))?;
    connection.pragma_update(None, "synchronous", "NORMAL")?;
    connection.pragma_update(None, "foreign_keys", "ON")?;
    patiently(|| migrate(&connection))?;
    Ok(connection)
}

#[cfg(unix)]
fn restrict(file: &Path) {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let _ = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(FILE_MODE)
        .open(file);
    let _ = std::fs::set_permissions(file, std::fs::Permissions::from_mode(FILE_MODE));
}

#[cfg(not(unix))]
fn restrict(_file: &Path) {}

pub(super) fn migrate(connection: &Connection) -> rusqlite::Result<()> {
    if user_version(connection)? >= SCHEMA_VERSION {
        return Ok(());
    }
    // Two processes may open an old file at once. The write lock is taken first and the
    // version read again under it, so only one of them adds the columns, which cannot be
    // added twice.
    let transaction = Transaction::new_unchecked(connection, TransactionBehavior::Immediate)?;
    let version = user_version(&transaction)?;
    if version >= SCHEMA_VERSION {
        return transaction.commit();
    }
    transaction.execute_batch(SCHEMA)?;
    if version < FLOWS_VERSION {
        transaction.execute_batch(super::flow_db::SCHEMA)?;
    }
    if version < MOCKS_VERSION {
        transaction.execute_batch(super::mock_db::SCHEMA)?;
    }
    if version < STATE_VERSION {
        transaction.execute_batch(super::mock_db::STATE_SCHEMA)?;
    }
    transaction.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    transaction.commit()
}

/// Runs `step` again while another connection holds the file, up to `BUSY_TIMEOUT`.
fn patiently<T>(mut step: impl FnMut() -> rusqlite::Result<T>) -> rusqlite::Result<T> {
    let started = std::time::Instant::now();
    loop {
        match step() {
            Err(rusqlite::Error::SqliteFailure(failure, _))
                if matches!(
                    failure.code,
                    ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked
                ) && started.elapsed() < BUSY_TIMEOUT =>
            {
                std::thread::sleep(BUSY_RETRY);
            }
            other => return other,
        }
    }
}

fn user_version(connection: &Connection) -> rusqlite::Result<i64> {
    connection.pragma_query_value(None, "user_version", |row| row.get(0))
}

pub(super) fn json<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

pub(super) fn signed(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

pub(super) fn unsigned(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

/// Writes one entry and its body; answers its id.
pub fn insert(connection: &mut Connection, entry: &NewEntry) -> rusqlite::Result<i64> {
    let detail = json(&entry.detail);
    let body_bytes = entry.body.as_ref().map_or(0, Vec::len);
    let bytes = detail.len() + body_bytes;
    let transaction = connection.transaction()?;
    transaction.execute(
        "INSERT INTO entries (root, at, run_key, run_id, iteration, node_id, name, method, target, status,
            exit_code, failure, duration_ms, size, environment, agent_client, agent_tool, agent_purpose, via, detail,
            bytes, flow_run, flow_node)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21,
            (SELECT id FROM flow_runs WHERE key = ?22), ?23)",
        params![
            entry.root,
            signed(entry.at),
            entry.run_key,
            entry.run_id,
            signed(entry.iteration),
            entry.node_id,
            entry.name,
            entry.method,
            entry.target,
            entry.status.as_ref().map(json),
            entry.exit_code,
            entry.failure,
            entry.duration_ms,
            entry.size.map(signed),
            entry.environment,
            entry.agent.as_ref().and_then(|agent| agent.client.clone()),
            entry.agent.as_ref().map(|agent| agent.tool.clone()),
            entry.agent.as_ref().and_then(|agent| agent.purpose.clone()),
            via_text(entry.via),
            detail,
            signed(bytes as u64),
            entry.flow_key,
            entry.flow_node,
        ],
    )?;
    let id = transaction.last_insert_rowid();
    if let Some(body) = &entry.body {
        transaction.execute(
            "INSERT INTO bodies (entry, data) VALUES (?1, ?2)",
            params![id, body],
        )?;
    }
    transaction.commit()?;
    Ok(id)
}

/// Marks a run's entries as an agent's, through MCP; answers how many changed.
pub fn attribute(
    connection: &Connection,
    run_key: &str,
    agent: &HistoryAgent,
) -> rusqlite::Result<usize> {
    connection.execute(
        "UPDATE entries SET agent_client = ?2, agent_tool = ?3, agent_purpose = ?4, via = ?5 WHERE run_key = ?1",
        params![run_key, agent.client, agent.tool, agent.purpose, via_text(HistoryVia::Mcp)],
    )
}

pub(super) fn via_text(via: HistoryVia) -> &'static str {
    match via {
        HistoryVia::App => "app",
        HistoryVia::Mcp => "mcp",
        HistoryVia::Cli => "cli",
    }
}

pub(super) fn via(text: &str) -> HistoryVia {
    match text {
        "mcp" => HistoryVia::Mcp,
        "cli" => HistoryVia::Cli,
        _ => HistoryVia::App,
    }
}

/// The settings Settings → History saved, or the defaults until it has.
pub fn settings(connection: &Connection) -> rusqlite::Result<HistorySettings> {
    let stored: Option<String> = connection
        .query_row("SELECT value FROM settings WHERE id = 1", [], |row| {
            row.get(0)
        })
        .optional()?;
    Ok(stored
        .and_then(|value| serde_json::from_str(&value).ok())
        .unwrap_or_default())
}

pub fn save_settings(connection: &Connection, settings: &HistorySettings) -> rusqlite::Result<()> {
    connection.execute(
        "INSERT INTO settings (id, value) VALUES (1, ?1) ON CONFLICT (id) DO UPDATE SET value = excluded.value",
        params![json(settings)],
    )?;
    Ok(())
}

/// Keeps the newest of a workspace's entries within both limits, and gives the freed pages back.
pub fn retain(
    connection: &Connection,
    root: &str,
    settings: &HistorySettings,
) -> rusqlite::Result<usize> {
    let mut removed = connection.execute(
        "DELETE FROM entries WHERE root = ?1 AND id NOT IN
            (SELECT id FROM entries WHERE root = ?1 ORDER BY id DESC LIMIT ?2)",
        params![root, i64::from(settings.max_entries)],
    )?;
    let oldest_kept: Option<i64> = {
        let mut statement =
            connection.prepare("SELECT id, bytes FROM entries WHERE root = ?1 ORDER BY id DESC")?;
        let mut rows = statement.query(params![root])?;
        let mut total: u64 = 0;
        let mut cut = None;
        while let Some(row) = rows.next()? {
            let (id, bytes): (i64, i64) = (row.get(0)?, row.get(1)?);
            total = total.saturating_add(unsigned(bytes));
            if total > settings.max_workspace_bytes {
                cut = Some(id);
                break;
            }
        }
        cut
    };
    if let Some(cut) = oldest_kept {
        removed += connection.execute(
            "DELETE FROM entries WHERE root = ?1 AND id <= ?2",
            params![root, cut],
        )?;
    }
    if removed > 0 {
        vacuum(connection)?;
    }
    Ok(removed)
}

pub(super) fn vacuum(connection: &Connection) -> rusqlite::Result<()> {
    connection.execute_batch("PRAGMA incremental_vacuum;")
}

pub fn insert_activity(connection: &Connection, activity: &McpActivity) -> rusqlite::Result<()> {
    connection.execute(
        "INSERT INTO activity (at, tool, outcome, duration_ms, client, root, target) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            signed(activity.at),
            activity.tool,
            activity.outcome.as_str(),
            signed(activity.duration_ms),
            activity.client,
            activity.root,
            activity.target,
        ],
    )?;
    connection.execute(
        "DELETE FROM activity WHERE id <= (SELECT MAX(id) FROM activity) - ?1",
        params![KEPT_ACTIVITY],
    )?;
    Ok(())
}

/// Whether the timeline shows this call: what changed something, or what was refused.
pub fn on_timeline(activity: &McpActivity) -> bool {
    activity.outcome != McpOutcome::Ok || TIMELINE_TOOLS.contains(&activity.tool.as_str())
}

fn outcome(text: &str) -> McpOutcome {
    match text {
        "refused" => McpOutcome::Refused,
        "unauthorized" => McpOutcome::Unauthorized,
        _ => McpOutcome::Ok,
    }
}

/// The newest activity first, every workspace's.
pub fn activity(connection: &Connection, limit: i64) -> rusqlite::Result<Vec<McpActivity>> {
    let mut statement = connection.prepare(
        "SELECT at, tool, outcome, duration_ms, client, root, target FROM activity ORDER BY id DESC LIMIT ?1",
    )?;
    let rows = statement.query_map(params![limit], |row| {
        Ok(McpActivity {
            at: unsigned(row.get(0)?),
            tool: row.get(1)?,
            outcome: outcome(&row.get::<_, String>(2)?),
            duration_ms: unsigned(row.get(3)?),
            client: row.get(4)?,
            root: row.get(5)?,
            target: row.get(6)?,
        })
    })?;
    rows.collect()
}

const ROW_COLUMNS: &str = "id, at, name, node_id, method, target, status, exit_code, failure, duration_ms, size, agent_client, agent_tool, via";

fn entry_row(row: &Row<'_>) -> rusqlite::Result<HistoryRow> {
    let status: Option<String> = row.get(6)?;
    let tool: Option<String> = row.get(12)?;
    let client: Option<String> = row.get(11)?;
    Ok(HistoryRow {
        id: row.get(0)?,
        kind: HistoryKind::Request,
        at: unsigned(row.get(1)?),
        name: row.get(2)?,
        node_id: row.get(3)?,
        method: row.get(4)?,
        target: row.get(5)?,
        status: status.and_then(|status| serde_json::from_str(&status).ok()),
        exit_code: row.get(7)?,
        failure: row.get(8)?,
        duration_ms: row.get(9)?,
        size: row.get::<_, Option<i64>>(10)?.map(unsigned),
        agent: tool.map(|_| client.unwrap_or_else(|| UNNAMED_AGENT.to_owned())),
        outcome: None,
        via: via(&row.get::<_, String>(13)?),
    })
}

fn contains(haystack: &[Option<&str>], needle: &str) -> bool {
    haystack
        .iter()
        .flatten()
        .any(|field| field.to_lowercase().contains(needle))
}

/// A workspace's timeline, newest first: its entries and, unless asked for requests only, the
/// agents' other calls on it worth seeing.
pub fn list(connection: &Connection, query: &HistoryQuery) -> rusqlite::Result<Vec<HistoryRow>> {
    let needle = query.text.trim().to_lowercase();
    let mut sql = format!("SELECT {ROW_COLUMNS} FROM entries WHERE root = ?1");
    match query.source {
        HistorySource::All => {}
        HistorySource::You => sql.push_str(" AND agent_tool IS NULL"),
        HistorySource::Agents => sql.push_str(" AND agent_tool IS NOT NULL"),
    }
    match query.outcome {
        HistoryOutcome::Any => {}
        HistoryOutcome::Ok => sql.push_str(" AND exit_code = 0"),
        HistoryOutcome::Failed => sql.push_str(" AND (exit_code IS NULL OR exit_code != 0)"),
    }
    if query.node_id.is_some() {
        sql.push_str(" AND node_id = ?3");
    }
    sql.push_str(" ORDER BY id DESC LIMIT ?2");
    let mut statement = connection.prepare(&sql)?;
    let mapped = match &query.node_id {
        Some(node_id) => {
            statement.query_map(params![query.root, LIST_LIMIT, node_id], entry_row)?
        }
        None => statement.query_map(params![query.root, LIST_LIMIT], entry_row)?,
    };
    let mut rows = Vec::new();
    for row in mapped {
        let row = row?;
        let status = row.status.as_ref().map(ToString::to_string);
        if needle.is_empty()
            || contains(
                &[
                    Some(&row.name),
                    row.target.as_deref(),
                    status.as_deref(),
                    row.agent.as_deref(),
                    row.method.as_deref(),
                ],
                &needle,
            )
        {
            rows.push(row);
        }
    }
    if query.requests_only || query.node_id.is_some() || query.source == HistorySource::You {
        return Ok(rows);
    }
    let mut statement = connection.prepare(
        "SELECT id, at, tool, outcome, duration_ms, client, target FROM activity WHERE root = ?1 ORDER BY id DESC LIMIT ?2",
    )?;
    let calls = statement.query_map(params![query.root, LIST_LIMIT], |row| {
        let activity = McpActivity {
            at: unsigned(row.get(1)?),
            tool: row.get(2)?,
            outcome: outcome(&row.get::<_, String>(3)?),
            duration_ms: unsigned(row.get(4)?),
            client: row.get(5)?,
            root: Some(query.root.clone()),
            target: row.get(6)?,
        };
        Ok((row.get::<_, i64>(0)?, activity))
    })?;
    for call in calls {
        let (id, activity) = call?;
        if !on_timeline(&activity) {
            continue;
        }
        let ok = activity.outcome == McpOutcome::Ok;
        let wanted = match query.outcome {
            HistoryOutcome::Any => true,
            HistoryOutcome::Ok => ok,
            HistoryOutcome::Failed => !ok,
        };
        let agent = activity
            .client
            .clone()
            .unwrap_or_else(|| UNNAMED_AGENT.to_owned());
        if !wanted
            || !(needle.is_empty()
                || contains(
                    &[
                        Some(&activity.tool),
                        activity.target.as_deref(),
                        Some(&agent),
                        Some(activity.outcome.as_str()),
                    ],
                    &needle,
                ))
        {
            continue;
        }
        rows.push(HistoryRow {
            // Negative, so a tool call never shares a key with an entry.
            id: -id,
            kind: HistoryKind::Tool,
            at: activity.at,
            name: activity.tool,
            node_id: None,
            method: None,
            target: activity.target,
            status: None,
            exit_code: None,
            failure: None,
            duration_ms: Some(activity.duration_ms as f64),
            size: None,
            agent: Some(agent),
            outcome: Some(activity.outcome.as_str().to_owned()),
            via: HistoryVia::Mcp,
        });
    }
    rows.sort_by(|a, b| b.at.cmp(&a.at).then(b.id.abs().cmp(&a.id.abs())));
    Ok(rows)
}

pub fn entry(connection: &Connection, id: i64) -> rusqlite::Result<Option<HistoryEntry>> {
    connection
        .query_row(
            &format!(
                "SELECT {ROW_COLUMNS}, root, run_id, iteration, environment, agent_purpose, detail, flow_run, flow_node FROM entries WHERE id = ?1"
            ),
            params![id],
            |row| {
                let base = entry_row(row)?;
                let tool: Option<String> = row.get(12)?;
                let client: Option<String> = row.get(11)?;
                let detail: Detail = serde_json::from_str(&row.get::<_, String>(19)?).unwrap_or_default();
                Ok(HistoryEntry {
                    root: row.get(14)?,
                    run_id: row.get(15)?,
                    iteration: unsigned(row.get(16)?),
                    environment: row.get(17)?,
                    agent: tool.map(|tool| HistoryAgent {
                        client,
                        tool,
                        purpose: row.get(18).ok().flatten(),
                    }),
                    row: base,
                    sent: detail.sent,
                    head: detail.head,
                    body: detail.body,
                    frames: detail.frames,
                    response_failure: detail.response_failure,
                    tests: detail.tests,
                    console: detail.console,
                    return_code: detail.return_code,
                    flow_run: row.get(20)?,
                    flow_node: row.get(21)?,
                })
            },
        )
        .optional()
}

/// The root an entry belongs to, so a change can be announced to its workspace.
pub fn root_of(connection: &Connection, id: i64) -> rusqlite::Result<Option<String>> {
    connection
        .query_row(
            "SELECT root FROM entries WHERE id = ?1",
            params![id],
            |row| row.get(0),
        )
        .optional()
}

/// The whole of an entry's stored body; `None` when it kept none.
pub fn body(connection: &Connection, id: i64) -> rusqlite::Result<Option<Vec<u8>>> {
    connection
        .query_row(
            "SELECT data FROM bodies WHERE entry = ?1",
            params![id],
            |row| row.get(0),
        )
        .optional()
}

/// A UTF-8 continuation byte is `10xxxxxx`; a window never starts or ends inside a codepoint.
fn is_continuation(byte: u8) -> bool {
    byte & 0b1100_0000 == 0b1000_0000
}

/// `length` bytes of an entry's body from `offset`, on codepoint boundaries, as the engine
/// answers a window of a body it holds.
pub fn window(
    connection: &Connection,
    id: i64,
    offset: u64,
    length: u64,
) -> rusqlite::Result<Option<BodyWindow>> {
    // One byte past the window, so its end can be moved off a partial codepoint.
    let found: Option<(i64, Vec<u8>)> = connection
        .query_row(
            "SELECT length(data), substr(data, ?2, ?3) FROM bodies WHERE entry = ?1",
            params![
                id,
                signed(offset).saturating_add(1),
                signed(length).saturating_add(1)
            ],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((total, chunk)) = found else {
        return Ok(None);
    };
    let total = unsigned(total);
    let mut start = 0;
    while start < chunk.len() && is_continuation(chunk[start]) {
        start += 1;
    }
    let mut end = usize::try_from(length)
        .unwrap_or(usize::MAX)
        .min(chunk.len());
    if end < chunk.len() {
        while end > start && is_continuation(chunk[end]) {
            end -= 1;
        }
    }
    let end = end.max(start);
    let next_offset = offset + end as u64;
    Ok(Some(BodyWindow {
        text: String::from_utf8_lossy(&chunk[start..end]).into_owned(),
        offset: offset + start as u64,
        next_offset,
        byte_length: total,
        eof: next_offset >= total,
    }))
}

pub fn delete(connection: &Connection, id: i64) -> rusqlite::Result<usize> {
    let removed = connection.execute("DELETE FROM entries WHERE id = ?1", params![id])?;
    if removed > 0 {
        vacuum(connection)?;
    }
    Ok(removed)
}

/// One workspace's entries, activity, flow runs and mock calls, or everything when `root` is
/// `None`.
pub fn clear(connection: &Connection, root: Option<&str>) -> rusqlite::Result<()> {
    match root {
        Some(root) => {
            connection.execute("DELETE FROM entries WHERE root = ?1", params![root])?;
            connection.execute("DELETE FROM activity WHERE root = ?1", params![root])?;
            connection.execute("DELETE FROM flow_runs WHERE root = ?1", params![root])?;
            connection.execute("DELETE FROM mock_calls WHERE root = ?1", params![root])?;
        }
        None => {
            connection.execute("DELETE FROM entries", [])?;
            connection.execute("DELETE FROM activity", [])?;
            connection.execute("DELETE FROM flow_runs", [])?;
            connection.execute("DELETE FROM mock_calls", [])?;
        }
    }
    vacuum(connection)
}

/// Per workspace: entries, how many an agent sent, and the bytes they and its flow runs take.
/// A workspace with flow runs alone is listed too, after the ones with entries.
pub fn usage(connection: &Connection) -> rusqlite::Result<Vec<(String, u64, u64, u64)>> {
    let mut statement = connection.prepare(
        "SELECT root, SUM(entry), SUM(agent), SUM(bytes) FROM (
            SELECT root, 1 AS entry, agent_tool IS NOT NULL AS agent, bytes, id AS newest, 0 AS run
                FROM entries
            UNION ALL
            SELECT root, 0, 0, bytes, 0, id FROM flow_runs
         ) GROUP BY root ORDER BY MAX(newest) DESC, MAX(run) DESC",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get(0)?,
            unsigned(row.get(1)?),
            unsigned(row.get(2)?),
            unsigned(row.get(3)?),
        ))
    })?;
    rows.collect()
}
