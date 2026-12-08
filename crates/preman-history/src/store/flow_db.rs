//! Flow runs in the history file (record 105): one row per run, its events in order, and the
//! packets they carried. The events are the record; the canvas replays them as it showed them
//! live.

use preman_flow::wire::{FlowEnvelope, FlowEvent, PacketId, StopReason};
use rusqlite::{Connection, OptionalExtension, Row, params};

use super::db::{json, signed, unsigned, vacuum, via, via_text};
use crate::model::{
    FlowPacket, FlowRunQuery, FlowRunRecord, FlowRunRow, HistoryAgent, HistorySettings, HistoryVia,
    KEPT_FLOW_RUNS, LAST_RUN, UNNAMED_AGENT,
};

/// The tables version 2 added, and the two columns that tie a request entry to the flow run
/// that sent it.
pub const SCHEMA: &str = "
ALTER TABLE entries ADD COLUMN flow_run INTEGER;
ALTER TABLE entries ADD COLUMN flow_node TEXT;
CREATE INDEX IF NOT EXISTS entries_by_flow_run ON entries (flow_run);
CREATE TABLE IF NOT EXISTS flow_runs (
    id INTEGER PRIMARY KEY,
    key TEXT NOT NULL UNIQUE,
    root TEXT NOT NULL,
    run_id TEXT NOT NULL,
    file TEXT NOT NULL,
    name TEXT NOT NULL,
    started INTEGER NOT NULL,
    duration_ms REAL,
    outcome TEXT,
    exit_code INTEGER,
    stop TEXT,
    stop_reason TEXT,
    scenario TEXT,
    environment TEXT,
    via TEXT NOT NULL DEFAULT 'app',
    agent_client TEXT,
    agent_tool TEXT,
    agent_purpose TEXT,
    graph_hash TEXT NOT NULL,
    bytes INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS flow_runs_by_root ON flow_runs (root, id DESC);
CREATE INDEX IF NOT EXISTS flow_runs_by_file ON flow_runs (root, file, id DESC);
CREATE TABLE IF NOT EXISTS flow_events (
    run INTEGER NOT NULL REFERENCES flow_runs (id) ON DELETE CASCADE,
    seq INTEGER NOT NULL,
    t_ms REAL NOT NULL,
    node TEXT,
    firing INTEGER,
    type TEXT NOT NULL,
    event TEXT NOT NULL,
    PRIMARY KEY (run, seq)
);
CREATE TABLE IF NOT EXISTS flow_packets (
    run INTEGER NOT NULL REFERENCES flow_runs (id) ON DELETE CASCADE,
    packet INTEGER NOT NULL,
    bytes INTEGER NOT NULL,
    cut INTEGER NOT NULL,
    data BLOB NOT NULL,
    PRIMARY KEY (run, packet)
);
";

const TYPE_KEY: &str = "type";
const REASON_KEY: &str = "reason";

/// A run as its first event started it.
#[derive(Debug)]
pub struct NewFlowRun {
    pub key: String,
    pub root: String,
    pub run_id: String,
    pub file: String,
    pub name: String,
    pub started: u64,
    pub scenario: Option<String>,
    pub environment: Option<String>,
    pub via: HistoryVia,
    pub agent: Option<HistoryAgent>,
    pub graph_hash: String,
}

/// How a run ended: from its last event, or `stop: None` when it was cut off before one and
/// `sentence` says how.
#[derive(Debug)]
pub struct FlowEnd {
    pub duration_ms: f64,
    pub exit_code: u8,
    pub stop: Option<StopReason>,
    pub sentence: String,
}

/// The outcome of a run that ended without its `run-end` event: the engine died or failed.
pub const CUT_OFF: &str = "cut-off";

/// A run with no end this young may still be running in another process, so retention leaves
/// it; an older one was cut off by a process that died and goes like an ended one.
pub const RUNNING_AT_MOST_MS: u64 = 24 * 60 * 60 * 1000;

pub fn start(connection: &Connection, run: &NewFlowRun) -> rusqlite::Result<()> {
    connection.execute(
        "INSERT OR IGNORE INTO flow_runs (key, root, run_id, file, name, started, scenario, environment, via,
            agent_client, agent_tool, agent_purpose, graph_hash)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![
            run.key,
            run.root,
            run.run_id,
            run.file,
            run.name,
            signed(run.started),
            run.scenario,
            run.environment,
            via_text(run.via),
            run.agent.as_ref().and_then(|agent| agent.client.clone()),
            run.agent.as_ref().map(|agent| agent.tool.clone()),
            run.agent.as_ref().and_then(|agent| agent.purpose.clone()),
            run.graph_hash,
        ],
    )?;
    Ok(())
}

fn run_number(connection: &Connection, key: &str) -> rusqlite::Result<Option<i64>> {
    connection
        .query_row(
            "SELECT id FROM flow_runs WHERE key = ?1",
            params![key],
            |row| row.get(0),
        )
        .optional()
}

/// The node and firing an event belongs to, for `--node` and the drawer's filters.
fn place(event: &FlowEvent) -> (Option<&str>, Option<u32>) {
    match event {
        FlowEvent::Waiting { node, .. }
        | FlowEvent::Received { node, .. }
        | FlowEvent::Skipped { node, .. }
        | FlowEvent::Dropped { node, .. } => (Some(node), None),
        FlowEvent::FiringStart { node, firing, .. }
        | FlowEvent::Emit { node, firing, .. }
        | FlowEvent::Resolved { node, firing, .. }
        | FlowEvent::Request { node, firing, .. }
        | FlowEvent::Note { node, firing, .. }
        | FlowEvent::FiringEnd { node, firing, .. } => (Some(node), Some(*firing)),
        FlowEvent::RunStart { .. } | FlowEvent::RunEnd { .. } => (None, None),
    }
}

fn type_of(value: &serde_json::Value) -> String {
    value
        .get(TYPE_KEY)
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

pub fn events(
    connection: &mut Connection,
    key: &str,
    events: &[FlowEnvelope],
) -> rusqlite::Result<bool> {
    let Some(run) = run_number(connection, key)? else {
        return Ok(false);
    };
    let transaction = connection.transaction()?;
    {
        let mut insert = transaction.prepare(
            "INSERT OR REPLACE INTO flow_events (run, seq, t_ms, node, firing, type, event)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?;
        for envelope in events {
            let (node, firing) = place(&envelope.event);
            let kind = serde_json::to_value(&envelope.event)
                .map(|value| type_of(&value))
                .unwrap_or_default();
            insert.execute(params![
                run,
                signed(envelope.seq),
                envelope.t_ms,
                node,
                firing,
                kind,
                json(envelope),
            ])?;
        }
    }
    transaction.commit()?;
    Ok(true)
}

pub fn packet(
    connection: &Connection,
    key: &str,
    id: PacketId,
    bytes: u64,
    data: &[u8],
) -> rusqlite::Result<()> {
    let Some(run) = run_number(connection, key)? else {
        return Ok(());
    };
    let cut = (data.len() as u64) < bytes;
    connection.execute(
        "INSERT OR IGNORE INTO flow_packets (run, packet, bytes, cut, data) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![run, signed(id), signed(bytes), cut, data],
    )?;
    Ok(())
}

fn outcome(stop: &StopReason) -> String {
    serde_json::to_value(stop)
        .ok()
        .and_then(|value| {
            value
                .get(REASON_KEY)
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_default()
}

/// Writes how the run ended and what it takes, then keeps the workspace's newest runs within
/// both limits.
pub fn end(
    connection: &Connection,
    root: &str,
    key: &str,
    end: &FlowEnd,
    settings: &HistorySettings,
    now: u64,
) -> rusqlite::Result<()> {
    connection.execute(
        "UPDATE flow_runs SET duration_ms = ?2, outcome = ?3, exit_code = ?4, stop = ?5, stop_reason = ?6,
            bytes = (SELECT COALESCE(SUM(length(CAST(event AS BLOB))), 0) FROM flow_events WHERE run = flow_runs.id)
                + (SELECT COALESCE(SUM(length(data)), 0) FROM flow_packets WHERE run = flow_runs.id)
         WHERE key = ?1",
        params![
            key,
            end.duration_ms,
            end.stop.as_ref().map_or_else(|| CUT_OFF.to_owned(), outcome),
            end.exit_code,
            end.sentence,
            end.stop.as_ref().map(json),
        ],
    )?;
    retain(connection, root, settings, now)
}

/// The newest [`KEPT_FLOW_RUNS`] of a workspace, and fewer when they and its entries together
/// pass its byte limit: flow runs go oldest first, the newest always stays, and a run that may
/// still be going never goes.
pub fn retain(
    connection: &Connection,
    root: &str,
    settings: &HistorySettings,
    now: u64,
) -> rusqlite::Result<()> {
    let going = signed(now.saturating_sub(RUNNING_AT_MOST_MS));
    let mut removed = connection.execute(
        "DELETE FROM flow_runs WHERE root = ?1 AND (exit_code IS NOT NULL OR started < ?3) AND id NOT IN
            (SELECT id FROM flow_runs WHERE root = ?1 ORDER BY id DESC LIMIT ?2)",
        params![root, i64::from(KEPT_FLOW_RUNS), going],
    )?;
    let entries: i64 = connection.query_row(
        "SELECT COALESCE(SUM(bytes), 0) FROM entries WHERE root = ?1",
        params![root],
        |row| row.get(0),
    )?;
    let runs: Vec<(i64, i64)> = {
        let mut statement = connection.prepare(
            "SELECT id, bytes FROM flow_runs WHERE root = ?1 AND (exit_code IS NOT NULL OR started < ?2)
             ORDER BY id",
        )?;
        statement
            .query_map(params![root, going], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    let mut total = unsigned(entries)
        .saturating_add(runs.iter().map(|(_, bytes)| unsigned(*bytes)).sum::<u64>());
    for (id, bytes) in runs.iter().take(runs.len().saturating_sub(1)) {
        if total <= settings.max_workspace_bytes {
            break;
        }
        removed += connection.execute("DELETE FROM flow_runs WHERE id = ?1", params![id])?;
        total = total.saturating_sub(unsigned(*bytes));
    }
    if removed > 0 {
        unlink(connection)?;
        vacuum(connection)?;
    }
    Ok(())
}

/// Requests sent by flow runs that are gone point at no run: a run's number is free again once
/// the newest is deleted, and the next run must not take its requests.
fn unlink(connection: &Connection) -> rusqlite::Result<usize> {
    connection.execute(
        "UPDATE entries SET flow_run = NULL, flow_node = NULL
         WHERE flow_run IS NOT NULL AND flow_run NOT IN (SELECT id FROM flow_runs)",
        [],
    )
}

/// An agent's claim on a run: the run and the requests it sent are marked as the agent's.
pub fn attribute(
    connection: &Connection,
    key: &str,
    agent: &HistoryAgent,
) -> rusqlite::Result<usize> {
    let changed = connection.execute(
        "UPDATE flow_runs SET agent_client = ?2, agent_tool = ?3, agent_purpose = ?4, via = ?5 WHERE key = ?1",
        params![key, agent.client, agent.tool, agent.purpose, via_text(HistoryVia::Mcp)],
    )?;
    connection.execute(
        "UPDATE entries SET agent_client = ?2, agent_tool = ?3, agent_purpose = ?4, via = ?5
         WHERE flow_run = (SELECT id FROM flow_runs WHERE key = ?1)",
        params![
            key,
            agent.client,
            agent.tool,
            agent.purpose,
            via_text(HistoryVia::Mcp)
        ],
    )?;
    Ok(changed)
}

const RUN_COLUMNS: &str = "id, run_id, file, name, started, duration_ms, outcome, exit_code, stop, scenario, environment, via, agent_client, agent_tool, graph_hash";

fn run_row(row: &Row<'_>) -> rusqlite::Result<FlowRunRow> {
    let client: Option<String> = row.get(12)?;
    let tool: Option<String> = row.get(13)?;
    Ok(FlowRunRow {
        id: row.get(0)?,
        run_id: row.get(1)?,
        file: row.get(2)?,
        name: row.get(3)?,
        started: unsigned(row.get(4)?),
        duration_ms: row.get(5)?,
        outcome: row.get(6)?,
        exit_code: row.get(7)?,
        stop: row.get(8)?,
        scenario: row.get(9)?,
        environment: row.get(10)?,
        via: via(&row.get::<_, String>(11)?),
        agent: tool.map(|_| client.unwrap_or_else(|| UNNAMED_AGENT.to_owned())),
        graph_hash: row.get(14)?,
    })
}

/// A workspace's flow runs, newest first.
pub fn list(connection: &Connection, query: &FlowRunQuery) -> rusqlite::Result<Vec<FlowRunRow>> {
    let limit = query.limit.map_or(-1, i64::from);
    let mut sql = format!("SELECT {RUN_COLUMNS} FROM flow_runs WHERE root = ?1");
    if query.file.is_some() {
        sql.push_str(" AND file = ?3");
    }
    sql.push_str(" ORDER BY id DESC LIMIT ?2");
    let mut statement = connection.prepare(&sql)?;
    let rows = match &query.file {
        Some(file) => statement.query_map(params![query.root, limit, file], run_row)?,
        None => statement.query_map(params![query.root, limit], run_row)?,
    };
    rows.collect()
}

pub fn row(connection: &Connection, id: i64) -> rusqlite::Result<Option<FlowRunRow>> {
    connection
        .query_row(
            &format!("SELECT {RUN_COLUMNS} FROM flow_runs WHERE id = ?1"),
            params![id],
            run_row,
        )
        .optional()
}

/// The run `reference` names in `root`: `last`, its history number, or its engine id (the
/// newest run with it).
pub fn find(connection: &Connection, root: &str, reference: &str) -> rusqlite::Result<Option<i64>> {
    if reference == LAST_RUN {
        return connection
            .query_row(
                "SELECT MAX(id) FROM flow_runs WHERE root = ?1",
                params![root],
                |row| row.get(0),
            )
            .optional()
            .map(Option::flatten);
    }
    if let Ok(id) = reference.parse::<i64>() {
        let found: Option<i64> = connection
            .query_row(
                "SELECT id FROM flow_runs WHERE root = ?1 AND id = ?2",
                params![root, id],
                |row| row.get(0),
            )
            .optional()?;
        if found.is_some() {
            return Ok(found);
        }
    }
    connection
        .query_row(
            "SELECT MAX(id) FROM flow_runs WHERE root = ?1 AND run_id = ?2",
            params![root, reference],
            |row| row.get(0),
        )
        .optional()
        .map(Option::flatten)
}

/// A run's kept events in order, those after `after` when it is given. An event this preman
/// cannot read (a newer one's kind, a damaged row) is an error naming it, never a silent gap in
/// the run.
pub fn events_of(
    connection: &Connection,
    run: i64,
    after: Option<u64>,
) -> rusqlite::Result<Vec<FlowEnvelope>> {
    let mut statement = connection
        .prepare("SELECT event FROM flow_events WHERE run = ?1 AND seq > ?2 ORDER BY seq")?;
    let after = after.map_or(-1, signed);
    let rows = statement.query_map(params![run, after], |row| {
        let text = row.get::<_, String>(0)?;
        serde_json::from_str(&text).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                0,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })
    })?;
    rows.collect()
}

pub fn packets(connection: &Connection, run: i64) -> rusqlite::Result<Vec<FlowPacket>> {
    let mut statement = connection.prepare(
        "SELECT packet, bytes, cut, data FROM flow_packets WHERE run = ?1 ORDER BY packet",
    )?;
    let rows = statement.query_map(params![run], kept_packet)?;
    rows.collect()
}

/// One kept packet of a run, read alone: what a canvas asks for when the body store no longer
/// holds it.
pub fn kept(
    connection: &Connection,
    run: i64,
    packet: PacketId,
) -> rusqlite::Result<Option<FlowPacket>> {
    connection
        .query_row(
            "SELECT packet, bytes, cut, data FROM flow_packets WHERE run = ?1 AND packet = ?2",
            params![run, signed(packet)],
            kept_packet,
        )
        .optional()
}

fn kept_packet(row: &Row<'_>) -> rusqlite::Result<FlowPacket> {
    let data: Vec<u8> = row.get(3)?;
    Ok(FlowPacket {
        id: unsigned(row.get(0)?),
        bytes: unsigned(row.get(1)?),
        cut: row.get(2)?,
        data: String::from_utf8_lossy(&data).into_owned(),
    })
}

pub fn record(connection: &Connection, id: i64) -> rusqlite::Result<Option<FlowRunRecord>> {
    let Some(row) = row(connection, id)? else {
        return Ok(None);
    };
    let (root, stop_reason): (String, Option<String>) = connection.query_row(
        "SELECT root, stop_reason FROM flow_runs WHERE id = ?1",
        params![id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    Ok(Some(FlowRunRecord {
        row,
        root,
        stop_reason: stop_reason.and_then(|text| serde_json::from_str(&text).ok()),
        events: events_of(connection, id, None)?,
        packets: packets(connection, id)?,
    }))
}

/// Gives the runs of each moved flow file its new path, so its history follows a rename or a
/// move into a folder (decision 116). Answers how many runs changed.
pub fn move_files(
    connection: &mut Connection,
    root: &str,
    moves: &[(String, String)],
) -> rusqlite::Result<usize> {
    let transaction = connection.transaction()?;
    let mut changed = 0;
    for (from, to) in moves {
        changed += transaction.execute(
            "UPDATE flow_runs SET file = ?3 WHERE root = ?1 AND file = ?2",
            params![root, from, to],
        )?;
    }
    transaction.commit()?;
    Ok(changed)
}

pub fn delete(connection: &Connection, id: i64) -> rusqlite::Result<Option<String>> {
    let root: Option<String> = connection
        .query_row(
            "SELECT root FROM flow_runs WHERE id = ?1",
            params![id],
            |row| row.get(0),
        )
        .optional()?;
    if connection.execute("DELETE FROM flow_runs WHERE id = ?1", params![id])? > 0 {
        unlink(connection)?;
        vacuum(connection)?;
    }
    Ok(root)
}
