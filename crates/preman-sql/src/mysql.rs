//! MySQL, MariaDB and TiDB through mysql_async, on rustls.

use std::time::Duration;

use mysql_async::consts::{ColumnFlags, ColumnType};
use mysql_async::prelude::{Protocol, Queryable};
use mysql_async::{
    ClientIdentity, Conn, Opts, OptsBuilder, Params, QueryResult, SslOpts, Value as MyValue,
};
use preman_errors::{Exit, PremanError, SourceLocation};
use serde_json::Value;

use crate::bind::Param;
use crate::probe::{CertCheck, TlsFacts, engine_label, host_of};
use crate::statement::changes_data;
use crate::tidb::{Kill, kill_for, server_label, tidb_version};
use crate::value::{self, Collector};
use crate::{
    Column, Decision, Dialect, Ending, Finish, Query, SqlResult, Stop, WriteMode, ending_for,
    refused_write, rejected, timed_out, unreachable,
};

const MYSQL_SCHEME: &str = "mysql";
/// The url parameter MySQL's own clients read; mysql_async refuses parameters it does not know.
const SSL_MODE_PARAMS: [&str; 2] = ["ssl-mode", "sslmode"];
/// MySQL's charset number for binary strings: such a column's bytes are not text.
const BINARY_CHARSET: u16 = 63;
/// The server ended the statement at `max_execution_time`, or a kill interrupted it.
const TIMEOUT_CODES: [u16; 2] = [3024, 1317];
/// How long a kill on a second connection may take before preman stops waiting for it.
const KILL_TIMEOUT: Duration = Duration::from_secs(2);
const ROW_LIMIT_PADDING: u64 = 1;
const TYPE_PREFIX: &str = "MYSQL_TYPE_";
/// The only statement a connection test runs.
const VERSION_PROBE: &str = "SELECT VERSION()";
/// The same, with the session's TLS version, when TLS is on.
const VERSION_AND_TLS_PROBE: &str = "SELECT VERSION(), (SELECT VARIABLE_VALUE FROM performance_schema.session_status WHERE VARIABLE_NAME = 'Ssl_version')";

/// How a url's `ssl-mode` asks for TLS.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SslMode {
    Disabled,
    /// Encrypt, trust any certificate (`REQUIRED`, MySQL's own meaning).
    Required,
    /// Encrypt, check the certificate chain but not the host name.
    VerifyCa,
    /// Encrypt and check both.
    VerifyIdentity,
}

/// The url mysql_async reads (scheme `mysql`, no `ssl-mode`), and the mode it named.
fn split_url(url: &str) -> Result<(String, SslMode), PremanError> {
    let mut parsed = url::Url::parse(url).map_err(|error| {
        PremanError::new(format!(
            "connection url \"{}\" does not parse",
            crate::mask_password(url)
        ))
        .with_details([error.to_string()])
    })?;
    let mut mode = SslMode::Disabled;
    let kept = parsed
        .query_pairs()
        .filter_map(|(key, value)| {
            if SSL_MODE_PARAMS.contains(&key.as_ref()) {
                mode = match value.to_ascii_uppercase().replace('-', "_").as_str() {
                    "REQUIRED" | "REQUIRE" | "PREFERRED" | "PREFER" => SslMode::Required,
                    "VERIFY_CA" => SslMode::VerifyCa,
                    "VERIFY_IDENTITY" | "VERIFY_FULL" => SslMode::VerifyIdentity,
                    _ => SslMode::Disabled,
                };
                None
            } else {
                Some((key.into_owned(), value.into_owned()))
            }
        })
        .collect::<Vec<_>>();
    if kept.is_empty() {
        parsed.set_query(None);
    } else {
        parsed.query_pairs_mut().clear().extend_pairs(kept);
    }
    let rest = parsed.as_str().split_once(':').map_or("", |(_, rest)| rest);
    Ok((format!("{MYSQL_SCHEME}:{rest}"), mode))
}

fn options(query: &Query) -> Result<Opts, PremanError> {
    let (url, mode) = split_url(&query.url)?;
    let opts = Opts::from_url(&url).map_err(|error| {
        PremanError::new(format!(
            "connection url \"{}\" does not parse",
            crate::mask_password(&query.url)
        ))
        .with_details([error.to_string()])
    })?;
    let ssl = match mode {
        SslMode::Disabled => None,
        _ => Some(ssl_options(query, mode)?),
    };
    Ok(OptsBuilder::from_opts(opts)
        .prefer_socket(false)
        .stmt_cache_size(0)
        .ssl_opts(ssl)
        .into())
}

/// The run's `--ssl-*` layers as mysql_async takes them: it builds its own rustls config, so the
/// layers are handed over one by one rather than as preman-tls's `ClientConfig`.
fn ssl_options(query: &Query, mode: SslMode) -> Result<SslOpts, PremanError> {
    let tls = &query.tls;
    let mut ssl = SslOpts::default();
    if let Some(pem) = &tls.extra_ca_certs {
        ssl = ssl.with_root_certs(vec![pem.clone().into()]);
    }
    if let (Some(cert), Some(key)) = (&tls.client_cert, &tls.client_key) {
        ssl = ssl.with_client_identity(Some(ClientIdentity::new(
            cert.clone().into(),
            key.clone().into(),
        )));
    }
    let insecure = tls.insecure || mode == SslMode::Required;
    Ok(ssl
        .with_danger_accept_invalid_certs(insecure)
        .with_danger_skip_domain_validation(insecure || mode == SslMode::VerifyCa))
}

pub(crate) async fn execute<F: Finish>(
    query: &Query,
    stop: &mut Stop<'_>,
    finish: &mut F,
) -> Result<SqlResult, PremanError> {
    let opts = options(query)?;
    let mut conn = stop
        .guard(async {
            Conn::new(opts.clone())
                .await
                .map_err(|error| unreachable(Dialect::Mysql, &query.url, error))
        })
        .await?;
    let timeout_ms = stop.timeout_ms();
    let (version, connection_id): (String, u64) = stop
        .guard(async {
            conn.query_first("SELECT VERSION(), CONNECTION_ID()")
                .await
                .map_err(|error| failure(&error, query, "", timeout_ms))
                .map(Option::unwrap_or_default)
        })
        .await?;
    let ran = stop
        .guard(statement(&mut conn, query, &version, timeout_ms))
        .await;
    let mut result = match ran {
        Ok(result) => result,
        Err(error) => {
            if stop.interrupted.is_some() {
                kill(&opts, &version, connection_id).await;
            } else {
                let _ = conn.query_drop("ROLLBACK").await;
                let _ = conn.disconnect().await;
            }
            return Err(error);
        }
    };
    result.duration_ms = stop.elapsed_ms();
    let decision = finish.decide(&result).await;
    let end = match decision {
        Decision::Commit => "COMMIT",
        Decision::Rollback => "ROLLBACK",
    };
    conn.query_drop(end)
        .await
        .map_err(|error| failure(&error, query, &result.server, 0))?;
    let _ = conn.disconnect().await;
    result.ending = ending_for(query.write, decision);
    Ok(result)
}

/// A connection test (record 134): connect, read the version, and with TLS on the session's TLS
/// version in the same statement, then close. A server without `performance_schema` gets the
/// version alone.
pub(crate) async fn probe(
    query: &Query,
    stop: &mut Stop<'_>,
) -> Result<(String, Option<TlsFacts>), PremanError> {
    let (_, mode) = split_url(&query.url)?;
    let opts = options(query)?;
    let mut conn = stop
        .guard(async {
            Conn::new(opts)
                .await
                .map_err(|error| connect_failure(&error, query))
        })
        .await?;
    let (version, tls_version) = stop
        .guard(async {
            if mode == SslMode::Disabled {
                let version: Option<String> = conn
                    .query_first(VERSION_PROBE)
                    .await
                    .map_err(|error| connect_failure(&error, query))?;
                return Ok((version.unwrap_or_default(), None));
            }
            match conn
                .query_first::<(String, Option<String>), _>(VERSION_AND_TLS_PROBE)
                .await
            {
                Ok(row) => Ok(row.unwrap_or_default()),
                Err(_) => conn
                    .query_first::<String, _>(VERSION_PROBE)
                    .await
                    .map(|version| (version.unwrap_or_default(), None))
                    .map_err(|error| connect_failure(&error, query)),
            }
        })
        .await?;
    let _ = conn.disconnect().await;
    let tls = match mode {
        SslMode::Disabled => TlsFacts::Off,
        _ => TlsFacts::On {
            version: tls_version.filter(|v| !v.is_empty()),
            check: match mode {
                _ if query.tls.insecure => CertCheck::NotChecked,
                SslMode::VerifyIdentity => CertCheck::Host(host_of(&query.url)),
                SslMode::VerifyCa => CertCheck::Chain,
                _ => CertCheck::NotChecked,
            },
        },
    };
    Ok((server_label(&version), Some(tls)))
}

/// A refusal while connecting carries the server's own message and code, as a statement's does;
/// anything else could not reach the server.
fn connect_failure(error: &mysql_async::Error, query: &Query) -> PremanError {
    match error {
        mysql_async::Error::Server(server_error) => rejected(
            &server_error.message,
            vec![format!(
                "{} {}, SQLSTATE {}",
                engine_label(&query.url),
                server_error.code,
                server_error.state
            )],
        ),
        other => unreachable(Dialect::Mysql, &query.url, other),
    }
}

async fn statement(
    conn: &mut Conn,
    query: &Query,
    version: &str,
    timeout_ms: u64,
) -> Result<SqlResult, PremanError> {
    let fail = |error: mysql_async::Error, server: &str| failure(&error, query, server, timeout_ms);
    let server = server_label(version);
    let tidb = tidb_version(version).is_some();
    let sql = &query.bound.sql;
    if query.write == WriteMode::ReadOnly && changes_data(sql) {
        return Err(refused_write());
    }
    if timeout_ms > 0 {
        conn.query_drop(format!("SET SESSION max_execution_time = {timeout_ms}"))
            .await
            .map_err(|error| fail(error, &server))?;
    }
    if query.settings.row_limit > 0 {
        let cap = query.settings.row_limit + ROW_LIMIT_PADDING;
        conn.query_drop(format!("SET SESSION sql_select_limit = {cap}"))
            .await
            .map_err(|error| fail(error, &server))?;
    }
    // TiDB ignores (4.x) or refuses (5.x and later) READ ONLY; the classification above guards it.
    let begin = if query.write == WriteMode::ReadOnly && !tidb {
        "START TRANSACTION READ ONLY"
    } else {
        "START TRANSACTION"
    };
    conn.query_drop(begin)
        .await
        .map_err(|error| fail(error, &server))?;
    let collected = if query.bound.params.is_empty() {
        let result = conn
            .query_iter(sql.as_str())
            .await
            .map_err(|error| fail(error, &server))?;
        collect(result, query.settings.row_limit).await
    } else {
        let params = Params::Positional(query.bound.params.iter().map(param).collect());
        let result = conn
            .exec_iter(sql.as_str(), params)
            .await
            .map_err(|error| fail(error, &server))?;
        collect(result, query.settings.row_limit).await
    };
    let (columns, rows, rows_affected, truncated) =
        collected.map_err(|error| fail(error, &server))?;
    Ok(SqlResult {
        dialect: Dialect::Mysql,
        server,
        columns,
        rows,
        rows_affected,
        truncated,
        ending: Ending::ReadOnly,
        duration_ms: 0,
    })
}

fn param(param: &Param) -> MyValue {
    match param {
        Param::Text(text) => MyValue::Bytes(text.clone().into_bytes()),
        Param::Integer(number) => MyValue::Int(*number),
    }
}

type Collected = (Vec<Column>, Vec<Vec<Value>>, Option<u64>, bool);

async fn collect<P: Protocol>(
    mut result: QueryResult<'_, 'static, P>,
    row_limit: u64,
) -> Result<Collected, mysql_async::Error> {
    let raw_columns = result
        .columns()
        .map(|columns| columns.to_vec())
        .unwrap_or_default();
    let columns = raw_columns
        .iter()
        .map(|column| Column {
            name: column.name_str().into_owned(),
            type_name: type_name(column.column_type()),
        })
        .collect::<Vec<_>>();
    let mut collector = Collector::new(row_limit);
    while let Some(row) = result.next().await? {
        let cells = row
            .unwrap()
            .into_iter()
            .zip(&raw_columns)
            .map(|(cell, column)| convert(cell, column))
            .collect();
        if !collector.push(cells) {
            break;
        }
    }
    let rows_affected = columns.is_empty().then(|| result.affected_rows());
    result.drop_result().await?;
    Ok((columns, collector.rows, rows_affected, collector.truncated))
}

fn type_name(column_type: ColumnType) -> String {
    let debug = format!("{column_type:?}");
    debug.strip_prefix(TYPE_PREFIX).unwrap_or(&debug).to_owned()
}

/// A cell as JSON. The text protocol sends every value as its text, so the column type decides
/// what the text is.
fn convert(cell: MyValue, column: &mysql_async::Column) -> Value {
    let column_type = column.column_type();
    let unsigned = column.flags().contains(ColumnFlags::UNSIGNED_FLAG);
    match cell {
        MyValue::NULL => Value::Null,
        MyValue::Int(number) => value::integer(number),
        MyValue::UInt(number) => value::unsigned(number),
        MyValue::Float(number) => value::float(f64::from(number)),
        MyValue::Double(number) => value::float(number),
        MyValue::Date(year, month, day, hour, minute, second, micros) => {
            let date = value::format_date(i64::from(year), month.into(), day.into());
            if column_type == ColumnType::MYSQL_TYPE_DATE {
                Value::String(date)
            } else {
                let time = value::format_time(hour.into(), minute.into(), second.into(), micros);
                Value::String(format!("{date} {time}"))
            }
        }
        MyValue::Time(negative, days, hours, minutes, seconds, micros) => {
            let hours = u64::from(days) * 24 + u64::from(hours);
            let sign = if negative { "-" } else { "" };
            Value::String(format!(
                "{sign}{}",
                value::format_time(hours, minutes.into(), seconds.into(), micros)
            ))
        }
        MyValue::Bytes(bytes) => text_cell(&bytes, column_type, unsigned, column.character_set()),
    }
}

fn text_cell(bytes: &[u8], column_type: ColumnType, unsigned: bool, charset: u16) -> Value {
    let text = std::str::from_utf8(bytes).ok();
    match (column_type, text) {
        (
            ColumnType::MYSQL_TYPE_TINY
            | ColumnType::MYSQL_TYPE_SHORT
            | ColumnType::MYSQL_TYPE_INT24
            | ColumnType::MYSQL_TYPE_LONG
            | ColumnType::MYSQL_TYPE_LONGLONG
            | ColumnType::MYSQL_TYPE_YEAR,
            Some(text),
        ) => {
            let parsed = if unsigned {
                text.parse::<u64>().ok().map(value::unsigned)
            } else {
                text.parse::<i64>().ok().map(value::integer)
            };
            parsed.unwrap_or_else(|| Value::String(text.to_owned()))
        }
        (ColumnType::MYSQL_TYPE_FLOAT | ColumnType::MYSQL_TYPE_DOUBLE, Some(text)) => text
            .parse::<f64>()
            .map_or_else(|_| Value::String(text.to_owned()), value::float),
        (ColumnType::MYSQL_TYPE_JSON, Some(text)) => value::json_text(text),
        // DECIMAL, dates and times arrive as text with the binary charset; they are still text.
        (
            ColumnType::MYSQL_TYPE_DECIMAL
            | ColumnType::MYSQL_TYPE_NEWDECIMAL
            | ColumnType::MYSQL_TYPE_DATE
            | ColumnType::MYSQL_TYPE_NEWDATE
            | ColumnType::MYSQL_TYPE_TIME
            | ColumnType::MYSQL_TYPE_TIME2
            | ColumnType::MYSQL_TYPE_DATETIME
            | ColumnType::MYSQL_TYPE_DATETIME2
            | ColumnType::MYSQL_TYPE_TIMESTAMP
            | ColumnType::MYSQL_TYPE_TIMESTAMP2,
            Some(text),
        ) => Value::String(text.to_owned()),
        (ColumnType::MYSQL_TYPE_BIT, _) => value::blob(bytes),
        (_, Some(text)) if charset != BINARY_CHARSET => Value::String(text.to_owned()),
        _ => value::blob(bytes),
    }
}

/// Stops the statement on the server, best effort, then lets the connection go.
async fn kill(opts: &Opts, server_version: &str, connection_id: u64) {
    if connection_id == 0 {
        return;
    }
    let Kill::Statement(sql) = kill_for(server_version, connection_id) else {
        return;
    };
    let attempt = async {
        if let Ok(mut killer) = Conn::new(opts.clone()).await {
            let _ = killer.query_drop(sql).await;
            let _ = killer.disconnect().await;
        }
    };
    let _ = tokio::time::timeout(KILL_TIMEOUT, attempt).await;
}

fn failure(
    error: &mysql_async::Error,
    query: &Query,
    server: &str,
    timeout_ms: u64,
) -> PremanError {
    match error {
        mysql_async::Error::Server(server_error) => {
            if TIMEOUT_CODES.contains(&server_error.code) && timeout_ms > 0 {
                return timed_out(timeout_ms);
            }
            let engine = server.split(' ').next().unwrap_or("MySQL");
            let mut error = rejected(
                &server_error.message,
                vec![format!(
                    "{engine} {}, SQLSTATE {}",
                    server_error.code, server_error.state
                )],
            );
            if let Some((line, column)) = error_position(&server_error.message) {
                error = error.with_location(Some(SourceLocation {
                    file: String::new(),
                    line: u32::try_from(line).ok(),
                    column: u32::try_from(column).ok().filter(|column| *column > 0),
                }));
            }
            error
        }
        other => PremanError::new(format!("{} stopped answering", server_or(server)))
            .with_exit_code(Exit::Transport)
            .with_details([other.to_string(), crate::mask_password(&query.url)]),
    }
}

fn server_or(server: &str) -> &str {
    if server.is_empty() { "MySQL" } else { server }
}

/// The line (and column, on TiDB) a syntax error names: MySQL's `... at line 3`, TiDB's
/// `line 3 column 14 near ...`.
fn error_position(message: &str) -> Option<(usize, usize)> {
    let number_after = |marker: &str| -> Option<usize> {
        let start = message.find(marker)? + marker.len();
        let digits = message[start..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>();
        digits.parse().ok()
    };
    if let Some(line) = number_after("line ") {
        let column = number_after(" column ").unwrap_or(0);
        return Some((line, column));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_ssl_mode_param_when_split_then_mysql_async_gets_a_url_it_reads() {
        let (url, mode) =
            split_url("tidb://root:pw@gw.tidbcloud.com:4000/shop?ssl-mode=VERIFY_IDENTITY")
                .unwrap();
        assert_eq!(url, "mysql://root:pw@gw.tidbcloud.com:4000/shop");
        assert_eq!(mode, SslMode::VerifyIdentity);
        let (url, mode) = split_url("mysql://a@h/db?pool_max=1").unwrap();
        assert_eq!(url, "mysql://a@h/db?pool_max=1");
        assert_eq!(mode, SslMode::Disabled);
    }

    #[test]
    fn given_server_messages_when_read_then_line_and_column_follow() {
        assert_eq!(
            error_position("You have an error in your SQL syntax; ... near 'FORM' at line 3"),
            Some((3, 0))
        );
        assert_eq!(
            error_position("[parser:1064]You have an error ... line 2 column 14 near \"FORM t\""),
            Some((2, 14))
        );
        assert_eq!(error_position("Unknown column 'x' in 'field list'"), None);
    }
}
