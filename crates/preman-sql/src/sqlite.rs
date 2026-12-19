//! SQLite through rusqlite, on the blocking pool: the file is opened, never created.

use std::path::{Path, PathBuf};
use std::time::Duration;

use preman_errors::{Exit, PremanError, SourceLocation};
use rusqlite::types::{Value as SqliteValue, ValueRef};
use rusqlite::{Connection, OpenFlags, params_from_iter};
use serde_json::Value;

use crate::bind::Param;
use crate::value::{self, Collector};
use crate::{
    Column, Decision, Dialect, Ending, Finish, Interrupt, Query, SqlResult, Stop, WriteMode,
    ending_for, refused_write, rejected, timed_out,
};

const SCHEME: &str = "sqlite:";
const AUTHORITY: &str = "//";
const MEMORY: &str = ":memory:";
const SERVER_PREFIX: &str = "SQLite";

/// The file a `sqlite:` url names, relative paths from `base_dir`.
fn path_of(url: &str, base_dir: &Path) -> PathBuf {
    let rest = &url[SCHEME.len()..];
    let rest = rest.strip_prefix(AUTHORITY).unwrap_or(rest);
    let rest = rest.split('?').next().unwrap_or(rest);
    let path = Path::new(rest);
    if path.is_absolute() || rest == MEMORY {
        path.to_path_buf()
    } else {
        base_dir.join(path)
    }
}

/// A connection test (record 134): the file opens as a database, nothing runs in it.
pub(crate) fn probe(query: &Query) -> Result<String, PremanError> {
    let path = path_of(&query.url, &query.base_dir);
    if path.as_os_str() != MEMORY && !path.is_file() {
        return Err(
            PremanError::new(format!("no SQLite file at {}", path.display()))
                .with_details(["preman opens a database file and never creates one"]),
        );
    }
    Connection::open_with_flags(
        &path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|error| crate::unreachable(Dialect::Sqlite, &query.url, error))?;
    Ok(format!("{SERVER_PREFIX} {}", rusqlite::version()))
}

pub(crate) async fn execute<F: Finish>(
    query: &Query,
    stop: &mut Stop<'_>,
    finish: &mut F,
) -> Result<SqlResult, PremanError> {
    let path = path_of(&query.url, &query.base_dir);
    if path.as_os_str() != MEMORY && !path.is_file() {
        return Err(
            PremanError::new(format!("no SQLite file at {}", path.display()))
                .with_details(["preman opens a database file and never creates one"]),
        );
    }
    let connection = Connection::open_with_flags(
        &path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|error| crate::unreachable(Dialect::Sqlite, &query.url, error))?;
    let interrupt = connection.get_interrupt_handle();
    let sql = query.bound.sql.clone();
    let params = query.bound.params.clone();
    let row_limit = query.settings.row_limit;
    let timeout_ms = query.settings.timeout_ms;
    let read_only = query.write == WriteMode::ReadOnly;
    let task = tokio::task::spawn_blocking(move || {
        let outcome = statement(&connection, &sql, &params, row_limit, timeout_ms, read_only);
        (connection, outcome)
    });
    let ran = stop
        .guard(async {
            task.await
                .map_err(|error| PremanError::new(format!("the SQLite worker stopped: {error}")))
        })
        .await;
    let (connection, outcome) = match ran {
        Ok(done) => done,
        Err(error) => {
            // The worker owns the connection; interrupting it ends the statement, and the
            // connection closes, rolling the transaction back, when the worker returns.
            interrupt.interrupt();
            return Err(error);
        }
    };
    let (columns, rows, rows_affected, truncated) = match outcome {
        Ok(done) => done,
        Err(error) => {
            let _ = connection.execute_batch("ROLLBACK");
            return Err(error);
        }
    };
    let mut result = SqlResult {
        dialect: Dialect::Sqlite,
        server: format!("{SERVER_PREFIX} {}", rusqlite::version()),
        columns,
        rows,
        rows_affected,
        truncated,
        ending: Ending::ReadOnly,
        duration_ms: stop.elapsed_ms(),
    };
    let decision = finish.decide(&result).await;
    let end = match decision {
        Decision::Commit => "COMMIT",
        Decision::Rollback => "ROLLBACK",
    };
    tokio::task::spawn_blocking(move || connection.execute_batch(end))
        .await
        .map_err(|error| PremanError::new(format!("the SQLite worker stopped: {error}")))?
        .map_err(|error| failure(&error, None, 0, false))?;
    result.ending = ending_for(query.write, decision);
    Ok(result)
}

type Outcome = (Vec<Column>, Vec<Vec<Value>>, Option<u64>, bool);

fn statement(
    connection: &Connection,
    sql: &str,
    params: &[Param],
    row_limit: u64,
    timeout_ms: u64,
    read_only: bool,
) -> Result<Outcome, PremanError> {
    let fail = |error: rusqlite::Error| failure(&error, None, timeout_ms, read_only);
    if timeout_ms > 0 {
        connection
            .busy_timeout(Duration::from_millis(timeout_ms))
            .map_err(fail)?;
    }
    if read_only {
        connection
            .execute_batch("PRAGMA query_only = ON")
            .map_err(fail)?;
    }
    connection.execute_batch("BEGIN").map_err(fail)?;
    let mut prepared = connection.prepare(sql).map_err(fail)?;
    // SQLite types belong to values, not columns; a declared type needs rusqlite's
    // column_decltype feature, which would change preman-history's build too.
    let columns = prepared
        .column_names()
        .map(|name| Column {
            name: name.to_owned(),
            type_name: String::new(),
        })
        .collect::<Vec<_>>();
    let values = params.iter().map(|param| match param {
        Param::Text(text) => SqliteValue::Text(text.clone()),
        Param::Integer(number) => SqliteValue::Integer(*number),
    });
    let mut rows = prepared.query(params_from_iter(values)).map_err(fail)?;
    let mut collector = Collector::new(row_limit);
    while let Some(row) = rows.next().map_err(fail)? {
        let mut cells = Vec::with_capacity(columns.len());
        for index in 0..columns.len() {
            cells.push(cell(row.get_ref(index).map_err(fail)?));
        }
        if !collector.push(cells) {
            break;
        }
    }
    drop(rows);
    drop(prepared);
    let rows_affected = columns.is_empty().then(|| connection.changes());
    Ok((columns, collector.rows, rows_affected, collector.truncated))
}

fn cell(value: ValueRef<'_>) -> Value {
    match value {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(number) => value::integer(number),
        ValueRef::Real(number) => value::float(number),
        ValueRef::Text(bytes) => value::text_or_blob(bytes),
        ValueRef::Blob(bytes) => value::blob(bytes),
    }
}

fn failure(
    error: &rusqlite::Error,
    interrupt: Option<Interrupt>,
    timeout_ms: u64,
    read_only: bool,
) -> PremanError {
    match error {
        rusqlite::Error::SqliteFailure(code, message) => {
            if code.code == rusqlite::ErrorCode::OperationInterrupted {
                return match interrupt {
                    Some(Interrupt::Cancelled) => PremanError::new("the statement was cancelled")
                        .with_exit_code(Exit::Transport),
                    _ => timed_out(timeout_ms),
                };
            }
            // query_only refuses a write as a read-only database; say it the way the other
            // dialects do, since the file itself is writable.
            if read_only && code.code == rusqlite::ErrorCode::ReadOnly {
                return refused_write();
            }
            let text = message.clone().unwrap_or_else(|| code.to_string());
            rejected(&text, vec![format!("SQLite error {}", code.extended_code)])
        }
        rusqlite::Error::SqlInputError {
            error,
            msg,
            sql,
            offset,
        } => {
            let (line, column) = line_column(sql, usize::try_from(*offset).unwrap_or(0));
            rejected(msg, vec![format!("SQLite error {}", error.extended_code)]).with_location(
                Some(SourceLocation {
                    file: String::new(),
                    line: u32::try_from(line).ok(),
                    column: u32::try_from(column).ok(),
                }),
            )
        }
        other => rejected(&other.to_string(), Vec::new()),
    }
}

/// SQLite counts an offset in bytes from 0.
fn line_column(sql: &str, offset: usize) -> (usize, usize) {
    let before = sql.get(..offset).unwrap_or(sql);
    let line = before.matches('\n').count() + 1;
    let column = before
        .rsplit('\n')
        .next()
        .map_or(0, |tail| tail.chars().count())
        + 1;
    (line, column)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_sqlite_urls_when_read_then_relative_paths_start_at_the_workspace() {
        let base = Path::new("/ws");
        assert_eq!(
            path_of("sqlite:./shop.db", base),
            Path::new("/ws/./shop.db")
        );
        assert_eq!(path_of("sqlite:///tmp/a.db", base), Path::new("/tmp/a.db"));
        assert_eq!(
            path_of("sqlite://data/a.db?mode=ro", base),
            Path::new("/ws/data/a.db")
        );
        assert_eq!(path_of("sqlite::memory:", base), Path::new(":memory:"));
    }
}
