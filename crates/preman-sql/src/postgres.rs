//! Postgres through tokio-postgres, on preman-tls's rustls config.

use std::error::Error as StdError;

use bytes::BytesMut;
use preman_errors::{Exit, PremanError, SourceLocation};
use serde_json::Value;
use tokio_postgres::config::SslMode;
use tokio_postgres::error::ErrorPosition;
use tokio_postgres::types::{Format, FromSql, IsNull, Kind, ToSql, Type, to_sql_checked};
use tokio_postgres::{Config, Row};
use tokio_postgres_rustls::MakeRustlsConnect;

use crate::bind::Param;
use crate::probe::{CertCheck, TlsFacts, host_of};
use crate::value::{self, Collector};
use crate::{
    Column, Decision, Dialect, Ending, Finish, Query, SqlResult, Stop, ending_for, rejected,
    timed_out, unreachable,
};

const SSL_MODE_PARAM: &str = "sslmode";
/// The schema a connection names for requests that name none (record 134).
const SCHEMA_PARAM: &str = preman_sql_url::SCHEMA_PARAM;
/// The only statement a connection test runs: the version, and the session's TLS version when
/// TLS is in use.
const VERSION_AND_TLS_PROBE: &str = "SELECT current_setting('server_version'), (SELECT version FROM pg_stat_ssl WHERE pid = pg_backend_pid() AND ssl)";
/// The server cancelled the statement: `statement_timeout`, or preman's cancel request.
const QUERY_CANCELED: &str = "57014";
/// Rows fetched from the portal per round trip, so the byte mark can stop a long result early.
const FETCH_ROWS: u64 = 500;
const ROW_LIMIT_PADDING: u64 = 1;
const SERVER_PREFIX: &str = "Postgres";
/// Days and microseconds from 1970-01-01 to 2000-01-01, Postgres's epoch for dates and times.
const PG_EPOCH_DAYS: i64 = 10_957;
const MICROS_PER_DAY: i64 = 86_400_000_000;
const NUMERIC_NEGATIVE: u16 = 0x4000;
const NUMERIC_NAN: u16 = 0xC000;
const NUMERIC_POSITIVE_INFINITY: u16 = 0xD000;
const NUMERIC_NEGATIVE_INFINITY: u16 = 0xF000;
const NUMERIC_DIGIT_WIDTH: usize = 4;
const ARRAY_NULL_LENGTH: i32 = -1;

/// How a url's `sslmode` asks for TLS, in libpq's words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tls {
    Disable,
    /// TLS when the server offers it, any certificate (libpq's default).
    Prefer,
    /// TLS, any certificate.
    Require,
    /// TLS, the certificate checked against the trust store and the host.
    Verify,
}

/// The url tokio-postgres reads, without the `sslmode` and `schema` it would refuse or read its own
/// way, the TLS mode, and the connection's default schema.
fn split_url(url: &str) -> Result<(String, Tls, Option<String>), PremanError> {
    let bad = |detail: String| {
        PremanError::new(format!(
            "connection url \"{}\" does not parse",
            crate::mask_password(url)
        ))
        .with_details([detail])
    };
    let mut parsed = url::Url::parse(url).map_err(|error| bad(error.to_string()))?;
    let mut tls = Tls::Prefer;
    let mut schema = None;
    let kept = parsed
        .query_pairs()
        .filter_map(|(key, value)| {
            if key == SCHEMA_PARAM {
                schema = Some(value.into_owned()).filter(|schema| !schema.is_empty());
                None
            } else if key == SSL_MODE_PARAM {
                tls = match value.as_ref() {
                    "disable" | "allow" => Tls::Disable,
                    "require" => Tls::Require,
                    "verify-ca" | "verify-full" => Tls::Verify,
                    _ => Tls::Prefer,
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
    Ok((parsed.into(), tls, schema))
}

fn connector(query: &Query, tls: Tls) -> Result<MakeRustlsConnect, PremanError> {
    let mut certs = query.tls.clone();
    certs.insecure = certs.insecure || tls != Tls::Verify;
    let config = preman_tls::config::client_config(&certs, &[]).map_err(|error| {
        PremanError::new("could not load the TLS material").with_details([error])
    })?;
    Ok(MakeRustlsConnect::new(config))
}

/// A parameter sent as text, so the server reads it as whatever type the statement wants:
/// a token's value is text, and the statement decides it is a number or a date.
#[derive(Debug)]
struct TextParam(String);

impl ToSql for TextParam {
    fn to_sql(
        &self,
        _ty: &Type,
        out: &mut BytesMut,
    ) -> Result<IsNull, Box<dyn StdError + Sync + Send>> {
        out.extend_from_slice(self.0.as_bytes());
        Ok(IsNull::No)
    }

    fn accepts(_ty: &Type) -> bool {
        true
    }

    fn encode_format(&self, _ty: &Type) -> Format {
        Format::Text
    }

    to_sql_checked!();
}

/// A cell's bytes as the server sent them, whatever its type.
struct Raw<'a>(&'a [u8]);

impl<'a> FromSql<'a> for Raw<'a> {
    fn from_sql(_ty: &Type, raw: &'a [u8]) -> Result<Self, Box<dyn StdError + Sync + Send>> {
        Ok(Raw(raw))
    }

    fn accepts(_ty: &Type) -> bool {
        true
    }
}

pub(crate) async fn execute<F: Finish>(
    query: &Query,
    stop: &mut Stop<'_>,
    finish: &mut F,
) -> Result<SqlResult, PremanError> {
    let (url, tls, schema) = split_url(&query.url)?;
    let defaulted;
    let query = match schema {
        Some(schema) if query.settings.schema.as_deref().is_none_or(str::is_empty) => {
            let mut with_schema = query.clone();
            with_schema.settings.schema = Some(schema);
            defaulted = with_schema;
            &defaulted
        }
        _ => query,
    };
    let (mut client, driver, make) = connect(query, &url, tls, stop, |error, query| {
        unreachable(Dialect::Postgres, &query.url, error)
    })
    .await?;
    let cancel = client.cancel_token();
    let timeout_ms = stop.timeout_ms();
    let ran = statement(&mut client, query, stop, finish, timeout_ms).await;
    if ran.is_err() && stop.interrupted.is_some() {
        let _ = cancel.cancel_query(make).await;
    }
    drop(client);
    driver.abort();
    ran
}

async fn connect(
    query: &Query,
    url: &str,
    tls: Tls,
    stop: &mut Stop<'_>,
    refused: fn(&tokio_postgres::Error, &Query) -> PremanError,
) -> Result<
    (
        tokio_postgres::Client,
        tokio::task::JoinHandle<()>,
        MakeRustlsConnect,
    ),
    PremanError,
> {
    let mut config = url.parse::<Config>().map_err(|error| {
        PremanError::new(format!(
            "connection url \"{}\" does not parse",
            crate::mask_password(&query.url)
        ))
        .with_details([error.to_string()])
    })?;
    config.ssl_mode(match tls {
        Tls::Disable => SslMode::Disable,
        Tls::Prefer => SslMode::Prefer,
        Tls::Require | Tls::Verify => SslMode::Require,
    });
    let make = connector(query, tls)?;
    let (client, connection) = stop
        .guard(async {
            config
                .connect(make.clone())
                .await
                .map_err(|error| refused(&error, query))
        })
        .await?;
    let driver = tokio::spawn(async move {
        let _ = connection.await;
    });
    Ok((client, driver, make))
}

/// A refusal while connecting carries the server's message and SQLSTATE, as a statement's does.
fn connect_failure(error: &tokio_postgres::Error, query: &Query) -> PremanError {
    match error.as_db_error() {
        Some(db) => rejected(
            db.message(),
            vec![format!("Postgres SQLSTATE {}", db.code().code())],
        ),
        None => unreachable(Dialect::Postgres, &query.url, error),
    }
}

/// A connection test (record 134): connect, read the version and the session's TLS version in one
/// statement, close.
pub(crate) async fn probe(
    query: &Query,
    stop: &mut Stop<'_>,
) -> Result<(String, Option<TlsFacts>), PremanError> {
    let (url, tls, _) = split_url(&query.url)?;
    let (client, driver, _) = connect(query, &url, tls, stop, connect_failure).await?;
    let row = stop
        .guard(async {
            client
                .simple_query(VERSION_AND_TLS_PROBE)
                .await
                .map_err(|error| connect_failure(&error, query))
        })
        .await;
    drop(client);
    driver.abort();
    let (version, tls_version) = row?
        .into_iter()
        .find_map(|message| match message {
            tokio_postgres::SimpleQueryMessage::Row(row) => Some((
                row.get(0).unwrap_or_default().to_owned(),
                row.get(1).map(str::to_owned),
            )),
            _ => None,
        })
        .unwrap_or_default();
    let version = version.split_whitespace().next().unwrap_or_default();
    let facts = match tls_version {
        None => TlsFacts::Off,
        Some(version) => TlsFacts::On {
            version: Some(version),
            check: if tls == Tls::Verify && !query.tls.insecure {
                CertCheck::Host(host_of(&query.url))
            } else {
                CertCheck::NotChecked
            },
        },
    };
    Ok((format!("{SERVER_PREFIX} {version}"), Some(facts)))
}

/// Runs the statement and finishes its transaction; the transaction borrows the client, so both
/// happen here. Only the statement runs under `stop`: a held transaction waits past the deadline.
async fn statement<F: Finish>(
    client: &mut tokio_postgres::Client,
    query: &Query,
    stop: &mut Stop<'_>,
    finish: &mut F,
    timeout_ms: u64,
) -> Result<SqlResult, PremanError> {
    let fail = |error: tokio_postgres::Error| failure(&error, query, timeout_ms);
    let (transaction, mut result) = stop.guard(run_statement(client, query, timeout_ms)).await?;
    result.duration_ms = stop.elapsed_ms();
    let decision = finish.decide(&result).await;
    match decision {
        Decision::Commit => transaction.commit().await.map_err(fail)?,
        Decision::Rollback => transaction.rollback().await.map_err(fail)?,
    }
    result.ending = ending_for(query.write, decision);
    Ok(result)
}

async fn run_statement<'c>(
    client: &'c mut tokio_postgres::Client,
    query: &Query,
    timeout_ms: u64,
) -> Result<(tokio_postgres::Transaction<'c>, SqlResult), PremanError> {
    let fail = |error: tokio_postgres::Error| failure(&error, query, timeout_ms);
    let server = client
        .simple_query("SHOW server_version")
        .await
        .map_err(fail)?
        .into_iter()
        .find_map(|message| match message {
            tokio_postgres::SimpleQueryMessage::Row(row) => row.get(0).map(str::to_owned),
            _ => None,
        })
        .map_or_else(
            || SERVER_PREFIX.to_owned(),
            |version| {
                let version = version
                    .split_whitespace()
                    .next()
                    .unwrap_or_default()
                    .to_owned();
                format!("{SERVER_PREFIX} {version}")
            },
        );
    let mut session = Vec::new();
    if timeout_ms > 0 {
        session.push(format!("SET statement_timeout = {timeout_ms}"));
    }
    if let Some(schema) = query
        .settings
        .schema
        .as_deref()
        .filter(|schema| !schema.is_empty())
    {
        session.push(format!(
            "SET search_path TO \"{}\"",
            schema.replace('"', "\"\"")
        ));
    }
    if !session.is_empty() {
        client
            .batch_execute(&session.join("; "))
            .await
            .map_err(fail)?;
    }
    let read_only = query.write == crate::WriteMode::ReadOnly;
    let transaction = client
        .build_transaction()
        .read_only(read_only)
        .start()
        .await
        .map_err(fail)?;
    let prepared = transaction.prepare(&query.bound.sql).await.map_err(fail)?;
    let params = query
        .bound
        .params
        .iter()
        .map(|param| match param {
            Param::Text(text) => TextParam(text.clone()),
            Param::Integer(number) => TextParam(number.to_string()),
        })
        .collect::<Vec<_>>();
    let refs = params
        .iter()
        .map(|param| param as &(dyn ToSql + Sync))
        .collect::<Vec<_>>();
    let columns = prepared
        .columns()
        .iter()
        .map(|column| Column {
            name: column.name().to_owned(),
            type_name: column.type_().name().to_owned(),
        })
        .collect::<Vec<_>>();
    let mut collector = Collector::new(query.settings.row_limit);
    let mut rows_affected = None;
    if columns.is_empty() {
        rows_affected = Some(transaction.execute(&prepared, &refs).await.map_err(fail)?);
    } else {
        let portal = transaction.bind(&prepared, &refs).await.map_err(fail)?;
        let limit = query.settings.row_limit;
        let mut fetched = 0u64;
        'fetch: loop {
            let want = if limit == 0 {
                FETCH_ROWS
            } else {
                FETCH_ROWS.min(limit + ROW_LIMIT_PADDING - fetched)
            };
            if want == 0 {
                break;
            }
            let batch = transaction
                .query_portal(&portal, i32::try_from(want).unwrap_or(i32::MAX))
                .await
                .map_err(fail)?;
            let done = (batch.len() as u64) < want;
            fetched += batch.len() as u64;
            for row in &batch {
                if !collector.push(cells(row)) {
                    break 'fetch;
                }
            }
            if done {
                break;
            }
        }
    }
    let result = SqlResult {
        dialect: Dialect::Postgres,
        server,
        columns,
        rows: std::mem::take(&mut collector.rows),
        rows_affected,
        truncated: collector.truncated,
        ending: Ending::ReadOnly,
        duration_ms: 0,
    };
    Ok((transaction, result))
}

fn cells(row: &Row) -> Vec<Value> {
    row.columns()
        .iter()
        .enumerate()
        .map(
            |(index, column)| match row.try_get::<_, Option<Raw<'_>>>(index) {
                Ok(Some(Raw(bytes))) => decode(column.type_(), bytes),
                Ok(None) | Err(_) => Value::Null,
            },
        )
        .collect()
}

fn be_i16(bytes: &[u8]) -> Option<i16> {
    Some(i16::from_be_bytes(bytes.get(..2)?.try_into().ok()?))
}

fn be_i32(bytes: &[u8]) -> Option<i32> {
    Some(i32::from_be_bytes(bytes.get(..4)?.try_into().ok()?))
}

fn be_i64(bytes: &[u8]) -> Option<i64> {
    Some(i64::from_be_bytes(bytes.get(..8)?.try_into().ok()?))
}

/// A binary cell as JSON: numbers as numbers (NUMERIC as its exact digits), JSON parsed, dates
/// and times as ISO text, bytea as base64; a type preman does not read is its text, or base64.
fn decode(ty: &Type, bytes: &[u8]) -> Value {
    decode_known(ty, bytes).unwrap_or_else(|| value::text_or_blob(bytes))
}

fn decode_known(ty: &Type, bytes: &[u8]) -> Option<Value> {
    if let Kind::Array(member) = ty.kind() {
        return decode_array(member, bytes);
    }
    let decoded = match *ty {
        Type::BOOL => Value::Bool(*bytes.first()? != 0),
        Type::INT2 => value::integer(be_i16(bytes)?.into()),
        Type::INT4 => value::integer(be_i32(bytes)?.into()),
        Type::INT8 => value::integer(be_i64(bytes)?),
        Type::OID => value::unsigned(u32::from_be_bytes(bytes.get(..4)?.try_into().ok()?).into()),
        Type::FLOAT4 => value::float(f32::from_be_bytes(bytes.get(..4)?.try_into().ok()?).into()),
        Type::FLOAT8 => value::float(f64::from_be_bytes(bytes.get(..8)?.try_into().ok()?)),
        Type::NUMERIC => Value::String(numeric(bytes)?),
        Type::JSON => value::json_text(std::str::from_utf8(bytes).ok()?),
        Type::JSONB => value::json_text(std::str::from_utf8(bytes.get(1..)?).ok()?),
        Type::BYTEA => value::blob(bytes),
        Type::UUID => Value::String(uuid(bytes)?),
        Type::DATE => Value::String(date(be_i32(bytes)?.into())),
        Type::TIME => Value::String(value::format_micros_of_day(be_i64(bytes)?)),
        Type::TIMESTAMP => Value::String(timestamp(be_i64(bytes)?)),
        Type::TIMESTAMPTZ => Value::String(format!("{}+00", timestamp(be_i64(bytes)?))),
        _ => return None,
    };
    Some(decoded)
}

fn date(days: i64) -> String {
    let (year, month, day) = value::civil_from_days(days + PG_EPOCH_DAYS);
    value::format_date(year, month, day)
}

fn timestamp(micros: i64) -> String {
    let days = micros.div_euclid(MICROS_PER_DAY);
    let of_day = micros.rem_euclid(MICROS_PER_DAY);
    format!("{} {}", date(days), value::format_micros_of_day(of_day))
}

fn uuid(bytes: &[u8]) -> Option<String> {
    let bytes = bytes.get(..16)?;
    let hex = bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    Some(format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}

/// NUMERIC's binary form (base-10000 digits, a weight, a sign and a display scale) as its exact
/// decimal text.
fn numeric(bytes: &[u8]) -> Option<String> {
    let count = usize::try_from(be_i16(bytes)?).ok()?;
    let weight = i64::from(be_i16(bytes.get(2..)?)?);
    let sign = u16::from_be_bytes(bytes.get(4..6)?.try_into().ok()?);
    let scale = usize::from(u16::from_be_bytes(bytes.get(6..8)?.try_into().ok()?));
    match sign {
        NUMERIC_NAN => return Some("NaN".to_owned()),
        NUMERIC_POSITIVE_INFINITY => return Some("Infinity".to_owned()),
        NUMERIC_NEGATIVE_INFINITY => return Some("-Infinity".to_owned()),
        _ => {}
    }
    let digits = (0..count)
        .map(|index| be_i16(bytes.get(8 + index * 2..)?))
        .collect::<Option<Vec<_>>>()?;
    let digit = |index: i64| -> i16 {
        usize::try_from(index)
            .ok()
            .and_then(|index| digits.get(index).copied())
            .unwrap_or(0)
    };
    let mut text = String::new();
    if sign == NUMERIC_NEGATIVE {
        text.push('-');
    }
    if weight < 0 {
        text.push('0');
    } else {
        for index in 0..=weight {
            if index == 0 {
                text.push_str(&digit(index).to_string());
            } else {
                text.push_str(&format!("{:04}", digit(index)));
            }
        }
    }
    if scale > 0 {
        let mut fraction = String::with_capacity(scale + NUMERIC_DIGIT_WIDTH);
        let mut index = weight + 1;
        while fraction.len() < scale {
            fraction.push_str(&format!("{:04}", digit(index)));
            index += 1;
        }
        fraction.truncate(scale);
        text.push('.');
        text.push_str(&fraction);
    }
    Some(text)
}

/// An array as nested JSON arrays, one level per dimension.
fn decode_array(member: &Type, bytes: &[u8]) -> Option<Value> {
    let dimensions = usize::try_from(be_i32(bytes)?).ok()?;
    let mut lengths = Vec::with_capacity(dimensions);
    for index in 0..dimensions {
        lengths.push(usize::try_from(be_i32(bytes.get(12 + index * 8..)?)?).ok()?);
    }
    let mut at = 12 + dimensions * 8;
    let total = lengths.iter().product::<usize>();
    let mut flat = Vec::with_capacity(if dimensions == 0 { 0 } else { total });
    for _ in 0..(if dimensions == 0 { 0 } else { total }) {
        let length = be_i32(bytes.get(at..)?)?;
        at += 4;
        if length == ARRAY_NULL_LENGTH {
            flat.push(Value::Null);
        } else {
            let length = usize::try_from(length).ok()?;
            flat.push(decode(member, bytes.get(at..at + length)?));
            at += length;
        }
    }
    Some(nest(&mut flat.into_iter(), &lengths))
}

fn nest(values: &mut impl Iterator<Item = Value>, lengths: &[usize]) -> Value {
    match lengths.split_first() {
        None => Value::Array(Vec::new()),
        Some((&length, [])) => Value::Array(values.take(length).collect()),
        Some((&length, rest)) => Value::Array((0..length).map(|_| nest(values, rest)).collect()),
    }
}

fn failure(error: &tokio_postgres::Error, query: &Query, timeout_ms: u64) -> PremanError {
    let Some(db) = error.as_db_error() else {
        return PremanError::new("Postgres stopped answering")
            .with_exit_code(Exit::Transport)
            .with_details([error.to_string(), crate::mask_password(&query.url)]);
    };
    if db.code().code() == QUERY_CANCELED && timeout_ms > 0 {
        return timed_out(timeout_ms);
    }
    let mut details = vec![format!("Postgres SQLSTATE {}", db.code().code())];
    details.extend(db.detail().map(str::to_owned));
    details.extend(db.hint().map(|hint| format!("hint: {hint}")));
    let mut failure = rejected(db.message(), details);
    if let Some(ErrorPosition::Original(position)) = db.position() {
        let (line, column) = line_column(&query.bound.sql, *position as usize);
        failure = failure.with_location(Some(SourceLocation {
            file: String::new(),
            line: u32::try_from(line).ok(),
            column: u32::try_from(column).ok(),
        }));
    }
    failure
}

/// Postgres counts a position in characters from 1.
fn line_column(sql: &str, position: usize) -> (usize, usize) {
    let before = sql
        .chars()
        .take(position.saturating_sub(1))
        .collect::<String>();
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
    fn given_numeric_binary_when_decoded_then_text_keeps_every_digit() {
        // 12345.6789 -> digits [1, 2345, 6789], weight 1, scale 4
        let bytes = [0, 3, 0, 1, 0, 0, 0, 4, 0, 1, 0x09, 0x29, 0x1a, 0x85];
        assert_eq!(numeric(&bytes).as_deref(), Some("12345.6789"));
        // -0.05 -> digits [500], weight -1, scale 2
        let small = [0, 1, 0xff, 0xff, 0x40, 0, 0, 2, 0x01, 0xf4];
        assert_eq!(numeric(&small).as_deref(), Some("-0.05"));
    }

    #[test]
    fn given_sslmode_when_split_then_it_leaves_the_url() {
        let (url, tls, schema) = split_url(
            "postgres://u:p@h:5432/shop?sslmode=verify-full&schema=sales&application_name=x",
        )
        .unwrap();
        assert_eq!(url, "postgres://u:p@h:5432/shop?application_name=x");
        assert_eq!(tls, Tls::Verify);
        assert_eq!(schema.as_deref(), Some("sales"));
        assert_eq!(split_url("postgres://h/db").unwrap().1, Tls::Prefer);
    }

    #[test]
    fn given_position_when_read_then_line_and_column_follow() {
        assert_eq!(line_column("SELECT\n  nope", 10), (2, 3));
    }
}
