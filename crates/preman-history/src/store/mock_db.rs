//! A mock listener's captured calls in the history file (record 122): one row per call, its
//! headers and answer as JSON, and the body as it was kept. A workspace keeps the newest
//! [`KEPT_MOCK_CALLS`] within [`MOCK_BYTES_PER_WORKSPACE`].

use preman_mock::{AnswerKind, CapturedCall, CapturedHeader, CapturedResponse, encode_body};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

use super::db::{json, signed, unsigned, vacuum, via, via_text};
use crate::model::{
    HistoryVia, KEPT_MOCK_CALLS, MOCK_BYTES_PER_WORKSPACE, MockCallQuery, MockCallRecord,
    MockCallRow,
};

/// The tables version 3 added.
pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS mock_calls (
    id INTEGER PRIMARY KEY,
    root TEXT NOT NULL,
    session TEXT NOT NULL,
    at INTEGER NOT NULL,
    method TEXT NOT NULL,
    path TEXT NOT NULL,
    query TEXT,
    status INTEGER NOT NULL,
    answer TEXT NOT NULL,
    request_file TEXT,
    example TEXT,
    duration_ms INTEGER NOT NULL,
    size INTEGER NOT NULL,
    clipped INTEGER NOT NULL,
    via TEXT NOT NULL,
    detail TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS mock_calls_root_at ON mock_calls (root, at);
CREATE TABLE IF NOT EXISTS mock_bodies (
    call INTEGER PRIMARY KEY REFERENCES mock_calls (id) ON DELETE CASCADE,
    data BLOB NOT NULL
);
";

/// Everything of a call the list does not need.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Detail {
    headers: Vec<CapturedHeader>,
    answer: Option<AnswerKind>,
    remote: String,
    /// The listener's own number for the call, the one its journal shows.
    call_id: u64,
    /// What the listener answered; absent in a call kept before it was captured.
    response: Option<CapturedResponse>,
}

/// The answer's kind as its JSON tags it.
fn kind(answer: &AnswerKind) -> &'static str {
    match answer {
        AnswerKind::Example { .. } => "example",
        AnswerKind::Ambiguous { .. } => "ambiguous",
        AnswerKind::NoMatch => "noMatch",
        AnswerKind::Unmatched => "unmatched",
        AnswerKind::Refused => "refused",
        AnswerKind::Preflight => "preflight",
        AnswerKind::Script(_) => "script",
    }
}

/// Writes one call and its body; answers its id.
pub fn insert(
    connection: &mut Connection,
    root: &str,
    session: &str,
    via: HistoryVia,
    call: &CapturedCall,
) -> rusqlite::Result<i64> {
    let (request_file, example) = match &call.answer {
        AnswerKind::Example {
            request_file, name, ..
        } => (Some(request_file.as_str()), Some(name.as_str())),
        _ => (None, None),
    };
    let detail = json(&Detail {
        headers: call.headers.clone(),
        answer: Some(call.answer.clone()),
        remote: call.remote.clone(),
        call_id: call.id,
        response: call.response.clone(),
    });
    let body = call.body_bytes();
    let transaction = connection.transaction()?;
    transaction.execute(
        "INSERT INTO mock_calls (root, session, at, method, path, query, status, answer, request_file,
            example, duration_ms, size, clipped, via, detail)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
        params![
            root,
            session,
            signed(call.at),
            call.method,
            call.path,
            call.query,
            call.status,
            kind(&call.answer),
            request_file,
            example,
            signed(call.duration_ms),
            signed(call.body_size),
            call.clipped,
            via_text(via),
            detail,
        ],
    )?;
    let id = transaction.last_insert_rowid();
    if !body.is_empty() {
        transaction.execute(
            "INSERT INTO mock_bodies (call, data) VALUES (?1, ?2)",
            params![id, body],
        )?;
    }
    transaction.commit()?;
    Ok(id)
}

/// Keeps the newest of a workspace's calls within both limits, and gives the freed pages back.
pub fn retain(connection: &Connection, root: &str) -> rusqlite::Result<usize> {
    let mut removed = connection.execute(
        "DELETE FROM mock_calls WHERE root = ?1 AND id NOT IN
            (SELECT id FROM mock_calls WHERE root = ?1 ORDER BY id DESC LIMIT ?2)",
        params![root, signed(KEPT_MOCK_CALLS as u64)],
    )?;
    let cut: Option<i64> = {
        let mut statement = connection.prepare(
            "SELECT c.id, length(c.detail) + IFNULL(length(b.data), 0)
             FROM mock_calls c LEFT JOIN mock_bodies b ON b.call = c.id
             WHERE c.root = ?1 ORDER BY c.id DESC",
        )?;
        let mut rows = statement.query(params![root])?;
        let mut total: u64 = 0;
        let mut cut = None;
        while let Some(row) = rows.next()? {
            let (id, bytes): (i64, i64) = (row.get(0)?, row.get(1)?);
            total = total.saturating_add(unsigned(bytes));
            if total > MOCK_BYTES_PER_WORKSPACE {
                cut = Some(id);
                break;
            }
        }
        cut
    };
    if let Some(cut) = cut {
        removed += connection.execute(
            "DELETE FROM mock_calls WHERE root = ?1 AND id <= ?2",
            params![root, cut],
        )?;
    }
    if removed > 0 {
        vacuum(connection)?;
    }
    Ok(removed)
}

const ROW_COLUMNS: &str = "id, session, at, method, path, query, status, answer, request_file, example, duration_ms, size, clipped, via";

fn call_row(row: &Row<'_>) -> rusqlite::Result<MockCallRow> {
    Ok(MockCallRow {
        id: row.get(0)?,
        session: row.get(1)?,
        at: unsigned(row.get(2)?),
        method: row.get(3)?,
        path: row.get(4)?,
        query: row.get::<_, Option<String>>(5)?.unwrap_or_default(),
        status: row.get(6)?,
        answer: row.get(7)?,
        request_file: row.get(8)?,
        example: row.get(9)?,
        duration_ms: unsigned(row.get(10)?),
        size: unsigned(row.get(11)?),
        clipped: row.get(12)?,
        via: via(&row.get::<_, String>(13)?),
    })
}

/// A workspace's kept calls, oldest first.
pub fn list(connection: &Connection, query: &MockCallQuery) -> rusqlite::Result<Vec<MockCallRow>> {
    // With `after`, the first ones past it; without, the newest, turned back to oldest first.
    let order = if query.after.is_some() { "ASC" } else { "DESC" };
    let mut statement = connection.prepare(&format!(
        "SELECT {ROW_COLUMNS} FROM mock_calls
         WHERE root = ?1 AND (?3 IS NULL OR session = ?3) AND (?4 IS NULL OR id > ?4)
         ORDER BY id {order} LIMIT ?2"
    ))?;
    let mapped = statement.query_map(
        params![
            query.root,
            query.limit.map_or(-1, i64::from),
            query.session,
            query.after
        ],
        call_row,
    )?;
    let mut rows = mapped.collect::<rusqlite::Result<Vec<_>>>()?;
    if query.after.is_none() {
        rows.reverse();
    }
    Ok(rows)
}

/// One kept call whole.
pub fn record(connection: &Connection, id: i64) -> rusqlite::Result<Option<MockCallRecord>> {
    let found = connection
        .query_row(
            &format!("SELECT {ROW_COLUMNS}, root, detail FROM mock_calls WHERE id = ?1"),
            params![id],
            |row| {
                Ok((
                    call_row(row)?,
                    row.get::<_, String>(14)?,
                    row.get::<_, String>(15)?,
                ))
            },
        )
        .optional()?;
    let Some((row, root, detail)) = found else {
        return Ok(None);
    };
    let detail: Detail = serde_json::from_str(&detail).unwrap_or_default();
    let body: Vec<u8> = connection
        .query_row(
            "SELECT data FROM mock_bodies WHERE call = ?1",
            params![id],
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or_default();
    let (body, body_encoding) = encode_body(&body);
    let call = CapturedCall {
        id: detail.call_id,
        at: row.at,
        method: row.method.clone(),
        path: row.path.clone(),
        query: row.query.clone(),
        headers: detail.headers,
        body,
        body_encoding,
        body_size: row.size,
        clipped: row.clipped,
        remote: detail.remote,
        answer: detail.answer.unwrap_or(AnswerKind::NoMatch),
        status: row.status,
        duration_ms: row.duration_ms,
        response: detail.response,
    };
    Ok(Some(MockCallRecord { row, root, call }))
}

/// One workspace's calls, or every workspace's when `root` is `None`.
pub fn clear(connection: &Connection, root: Option<&str>) -> rusqlite::Result<usize> {
    let removed = match root {
        Some(root) => {
            connection.execute("DELETE FROM mock_calls WHERE root = ?1", params![root])?
        }
        None => connection.execute("DELETE FROM mock_calls", [])?,
    };
    if removed > 0 {
        vacuum(connection)?;
    }
    Ok(removed)
}
