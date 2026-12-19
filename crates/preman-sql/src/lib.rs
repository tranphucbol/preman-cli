//! SQL requests (record 131): one statement against MySQL, TiDB, Postgres or SQLite, its
//! `{{tokens}}` placed by where they stand ([`bind`]), its rows capped, its time bounded, and its
//! writes refused, rolled back, committed or held open for the window to decide.
//!
//! The crate takes a resolved connection url and a bound statement; which file named them and
//! where the variables came from is the runner's business.

pub mod bind;
pub mod dialect;
pub mod format;
mod hold;
mod mysql;
mod postgres;
pub mod probe;
mod sqlite;
pub mod statement;
pub mod tidb;
mod value;

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::time::{Duration, Instant};

use preman_errors::{Exit, PremanError};
use preman_tls::certs::TlsCertOptions;
use serde_json::{Map, Value, json};

pub use bind::{Bound, Param, TokenKind, TokenUse};
pub use dialect::{Brand, Dialect, MASKED_PASSWORD, mask_password};
pub use hold::{HOLD_SECONDS, finish_hold, hold_is_open};
pub use probe::{CertCheck, Probe, ProbeOutcome, TlsFacts, probe};
pub use value::MAX_RESULT_BYTES;

/// Rows a request keeps when its settings name no limit; Postman's default too.
pub const DEFAULT_ROW_LIMIT: u64 = 1000;
/// How long a statement may run when its settings name no timeout.
pub const DEFAULT_TIMEOUT_MS: u64 = 30_000;
/// The media type of the body a SQL result publishes to the window and the history.
pub const CONTENT_TYPE: &str = "application/vnd.preman.sql+json";
/// How long the client waits past the server's own limit before it drops the connection: the
/// server's error says more, so it gets the first chance.
const CLIENT_GRACE_MS: u64 = 1000;

/// A request's `settings`, resolved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// 0 keeps every row up to [`MAX_RESULT_BYTES`].
    pub row_limit: u64,
    /// 0 sets no limit.
    pub timeout_ms: u64,
    /// Postgres only: the schema unqualified names resolve against.
    pub schema: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            row_limit: DEFAULT_ROW_LIMIT,
            timeout_ms: DEFAULT_TIMEOUT_MS,
            schema: None,
        }
    }
}

/// What happens to what the statement changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteMode {
    /// A statement that changes data is refused (the default: `mutationsEnabled` off).
    ReadOnly,
    /// The statement runs in a transaction that is rolled back (the CLI without `--commit`).
    Rollback,
    /// The statement runs in a transaction that is committed.
    Commit,
    /// The transaction stays open for [`finish_hold`], and rolls back after [`HOLD_SECONDS`].
    Hold,
}

/// One statement to run.
#[derive(Clone, Debug)]
pub struct Query {
    /// The connection url with its variables resolved.
    pub url: String,
    /// Where a relative SQLite path starts: the workspace root.
    pub base_dir: PathBuf,
    pub bound: Bound,
    pub settings: Settings,
    pub write: WriteMode,
    /// The run's `--ssl-*` layers, which a TLS connection trusts as HTTP and gRPC do.
    pub tls: TlsCertOptions,
}

/// One result column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    /// The server's name for the column's type, as it reports it.
    pub type_name: String,
}

/// What became of the transaction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    /// A read in a read-only transaction.
    ReadOnly,
    RolledBack,
    Committed,
    /// Still open: commit or roll back with [`finish_hold`] before `seconds` pass.
    Held {
        id: u64,
        seconds: u64,
    },
}

impl Ending {
    /// The name the wire, the history and the CLI carry.
    pub fn name(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::RolledBack => "rolled-back",
            Self::Committed => "committed",
            Self::Held { .. } => "open",
        }
    }
}

/// What a statement returned.
#[derive(Clone, Debug, PartialEq)]
pub struct SqlResult {
    pub dialect: Dialect,
    /// The server as the response line names it: `MySQL 8.4.3`, `TiDB v8.5.1`, `Postgres 16.4`.
    pub server: String,
    pub columns: Vec<Column>,
    pub rows: Vec<Vec<Value>>,
    /// Rows a statement without a result set changed.
    pub rows_affected: Option<u64>,
    /// Rows past the row limit or [`MAX_RESULT_BYTES`] were not kept.
    pub truncated: bool,
    pub ending: Ending,
    pub duration_ms: u64,
}

impl SqlResult {
    /// The body the window draws its grid from and the history keeps.
    pub fn body(&self) -> Value {
        let columns = self
            .columns
            .iter()
            .map(|column| json!({ "name": column.name, "type": column.type_name }))
            .collect::<Vec<_>>();
        let mut body = Map::new();
        body.insert("server".into(), Value::String(self.server.clone()));
        body.insert("columns".into(), Value::Array(columns));
        body.insert(
            "rows".into(),
            Value::Array(self.rows.iter().cloned().map(Value::Array).collect()),
        );
        body.insert(
            "rowsAffected".into(),
            self.rows_affected.map_or(Value::Null, Value::from),
        );
        body.insert("truncated".into(), Value::Bool(self.truncated));
        body.insert(
            "transaction".into(),
            Value::String(self.ending.name().into()),
        );
        if let Ending::Held { id, seconds } = self.ending {
            body.insert("holdId".into(), Value::from(id));
            body.insert("holdSeconds".into(), Value::from(seconds));
        }
        Value::Object(body)
    }

    /// What `pm.response.json()` returns: one object per row, keyed by column name. A later column
    /// of the same name wins, as it does in the Node drivers.
    pub fn records(&self) -> Value {
        Value::Array(
            self.rows
                .iter()
                .map(|row| {
                    let object = self
                        .columns
                        .iter()
                        .zip(row)
                        .map(|(column, cell)| (column.name.clone(), cell.clone()))
                        .collect::<Map<_, _>>();
                    Value::Object(object)
                })
                .collect(),
        )
    }
}

/// A future that resolves, with the error to return, when the run is cancelled.
pub type Cancel<'a> = Pin<Box<dyn Future<Output = PremanError> + 'a>>;

/// Runs `query`. `cancel` resolving stops it, as a server-side kill where the dialect has one.
pub async fn run(query: Query, cancel: Cancel<'_>) -> Result<SqlResult, PremanError> {
    let dialect = Dialect::of_url(&query.url)?;
    if query.write == WriteMode::Hold {
        return hold::run_held(query, dialect, cancel).await;
    }
    let decision = match query.write {
        WriteMode::Commit => Decision::Commit,
        _ => Decision::Rollback,
    };
    execute(&query, dialect, cancel, &mut Fixed(decision)).await
}

pub(crate) async fn execute<F: Finish>(
    query: &Query,
    dialect: Dialect,
    cancel: Cancel<'_>,
    finish: &mut F,
) -> Result<SqlResult, PremanError> {
    let mut stop = Stop::new(cancel, query.settings.timeout_ms);
    match dialect {
        Dialect::Mysql => mysql::execute(query, &mut stop, finish).await,
        Dialect::Postgres => postgres::execute(query, &mut stop, finish).await,
        Dialect::Sqlite => sqlite::execute(query, &mut stop, finish).await,
    }
}

/// Commit or roll back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Decision {
    Commit,
    Rollback,
}

/// Decides, once the result is in, what becomes of the transaction.
pub(crate) trait Finish {
    fn decide(&mut self, result: &SqlResult) -> impl Future<Output = Decision>;
}

struct Fixed(Decision);

impl Finish for Fixed {
    async fn decide(&mut self, _result: &SqlResult) -> Decision {
        self.0
    }
}

/// The ending a decision leaves, given the request's write mode.
pub(crate) fn ending_for(write: WriteMode, decision: Decision) -> Ending {
    match (write, decision) {
        (WriteMode::ReadOnly, _) => Ending::ReadOnly,
        (_, Decision::Commit) => Ending::Committed,
        (_, Decision::Rollback) => Ending::RolledBack,
    }
}

/// Why a guarded step stopped early.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Interrupt {
    Cancelled,
    TimedOut,
}

/// The cancel future and the deadline every step from connecting to the last row runs under.
pub(crate) struct Stop<'a> {
    cancel: Cancel<'a>,
    deadline: Option<tokio::time::Instant>,
    timeout_ms: u64,
    started: Instant,
    pub interrupted: Option<Interrupt>,
}

impl<'a> Stop<'a> {
    fn new(cancel: Cancel<'a>, timeout_ms: u64) -> Self {
        let deadline = (timeout_ms > 0).then(|| {
            tokio::time::Instant::now() + Duration::from_millis(timeout_ms + CLIENT_GRACE_MS)
        });
        Self {
            cancel,
            deadline,
            timeout_ms,
            started: Instant::now(),
            interrupted: None,
        }
    }

    /// Runs `work` until it ends, the run is cancelled or the deadline passes.
    pub async fn guard<T>(
        &mut self,
        work: impl Future<Output = Result<T, PremanError>>,
    ) -> Result<T, PremanError> {
        let deadline = async {
            match self.deadline {
                Some(at) => tokio::time::sleep_until(at).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            result = work => result,
            error = &mut self.cancel => {
                self.interrupted = Some(Interrupt::Cancelled);
                Err(error)
            }
            () = deadline => {
                self.interrupted = Some(Interrupt::TimedOut);
                Err(timed_out(self.timeout_ms))
            }
        }
    }

    pub fn elapsed_ms(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    pub fn timeout_ms(&self) -> u64 {
        self.timeout_ms
    }
}

/// The statement ran past `queryTimeoutMs`.
pub(crate) fn timed_out(timeout_ms: u64) -> PremanError {
    PremanError::new(format!(
        "the statement ran past its {timeout_ms} ms timeout"
    ))
    .with_exit_code(Exit::Transport)
    .with_details(["raise settings.queryTimeoutMs in the request, or narrow the query"])
}

/// The server could not be reached or refused the connection.
pub(crate) fn unreachable(
    dialect: Dialect,
    url: &str,
    cause: impl std::fmt::Display,
) -> PremanError {
    PremanError::new(format!(
        "could not connect to {} at {}",
        dialect.label(),
        mask_password(url)
    ))
    .with_exit_code(Exit::Transport)
    .with_details([cause.to_string()])
}

/// The server rejected the statement: exit 3, with the server's own words (decision 12).
pub(crate) fn rejected(message: &str, details: Vec<String>) -> PremanError {
    PremanError::new(message.trim().to_owned())
        .with_exit_code(Exit::Business)
        .with_details(details)
}

/// A write in a request whose `mutationsEnabled` is off, refused before it is sent.
pub(crate) fn refused_write() -> PremanError {
    rejected(
        "the statement changes data, and this request is read-only",
        vec!["set settings.mutationsEnabled to true to run it in a transaction".to_owned()],
    )
}
