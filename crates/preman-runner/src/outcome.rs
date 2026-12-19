//! The outcome types of `runner.ts`: what one request, and one group, reported.

use std::sync::Arc;

use indexmap::IndexMap;
use preman_errors::{Exit, PremanError};
use preman_grpc::client::InvokeResult;
use preman_grpc::schema::SchemaSource;
use preman_grpc::target::GrpcTarget;
use preman_http::invoke::HttpInvokeResult;
use preman_http::target::HttpTarget;
use preman_scripts::TestResult;
use preman_scripts::sandbox::{ConsoleLine, SideRequestRecord};
use preman_scripts::send::HeaderValue;
use preman_scripts::tests::{TestSummary, count_tests};
use preman_workspace::collections::RequestEntry;
use serde_json::Value;

/// `BaseRunOutcome`: what every request reports, whatever its protocol.
#[derive(Debug, Clone)]
pub struct RunReport {
    pub entry: RequestEntry,
    pub warnings: Vec<String>,
    pub console_lines: Vec<ConsoleLine>,
    /// `pm.test` results from the post-response scripts.
    pub tests: Vec<TestResult>,
    /// Calls the scripts made through `pm.sendRequest`.
    pub side_requests: Vec<SideRequestRecord>,
    pub saved_vars: IndexMap<String, String>,
    pub saved_to: Option<String>,
    /// What the scripts set in the environment and nothing wrote, because the run was not saving
    /// or had no environment file: a flow names what it dropped (record 115). In no report.
    pub unsaved_vars: IndexMap<String, String>,
    /// Where each resolved certificate option came from; shown under `--verbose`.
    pub tls_sources: Vec<(String, String)>,
    pub exit_code: Exit,
}

/// `GrpcRunOutcome`.
#[derive(Debug, Clone)]
pub struct GrpcRunOutcome {
    pub report: RunReport,
    pub method_path: String,
    pub target: GrpcTarget,
    pub schema_source: SchemaSource,
    /// The payload actually sent, after interpolation.
    pub sent_message: Value,
    pub metadata: IndexMap<String, HeaderValue>,
    /// A stream's `response` is `None`: its messages are in `stream`.
    pub invoke: InvokeResult,
    /// `return_code` from the response, when the message has one; a stream's last message.
    pub return_code: Option<String>,
    /// What a streaming method sent and received; `None` for a unary call.
    pub stream: Option<GrpcStreamOutcome>,
}

/// What a gRPC call is, as a terminal names it above a stream's messages.
#[derive(Debug, Clone)]
pub struct GrpcCallHeading {
    pub path: String,
    pub method_path: String,
    pub target: GrpcTarget,
    pub schema_source: SchemaSource,
}

/// A streaming call's messages (decision 5).
#[derive(Debug, Clone, PartialEq)]
pub struct GrpcStreamOutcome {
    pub sent: u64,
    pub received: u64,
    /// The newest received messages, what the response body holds.
    pub kept: Vec<Value>,
    /// Received messages older than `kept`, counted and dropped.
    pub left_out: u64,
    /// Ended by the client's cancel, which a stream reports as finished (decision 9).
    pub cancelled: bool,
}

/// `HttpRunOutcome`.
#[derive(Debug, Clone)]
pub struct HttpRunOutcome {
    pub report: RunReport,
    pub target: HttpTarget,
    pub invoke: HttpInvokeResult,
}

/// One record a Kafka producer wrote, with its key and value as the file gave them.
#[derive(Debug, Clone)]
pub struct KafkaWritten {
    pub topic: String,
    pub partition: i32,
    pub offset: i64,
    pub timestamp_ms: i64,
    /// Parsed JSON for a JSON key, protobuf or Avro; the text as written otherwise.
    pub key: Option<Value>,
    pub value: Option<Value>,
    pub headers: Vec<(String, String)>,
}

impl KafkaWritten {
    /// What scripts read as one record, and the window shows.
    pub fn to_json(&self) -> Value {
        serde_json::json!({
            "topic": self.topic,
            "partition": self.partition,
            "offset": self.offset,
            "timestamp": self.timestamp_ms,
            "key": self.key,
            "value": self.value,
            "headers": self
                .headers
                .iter()
                .map(|(key, value)| serde_json::json!({ "key": key, "value": value }))
                .collect::<Vec<_>>(),
        })
    }
}

/// How far a Kafka read got on one partition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KafkaPartitionRead {
    pub topic: String,
    pub partition: i32,
    /// The first offset the read asked for.
    pub start_offset: i64,
    /// The offset after the last record it saw.
    pub next_offset: i64,
    /// The partition's end when it last answered.
    pub high_watermark: i64,
    pub scanned: u64,
    pub matched: u64,
}

/// What a Kafka consumer read (record 124).
#[derive(Debug, Clone)]
pub struct KafkaRead {
    /// Where the read started: `earliest`, `latest`, `run-start` or a time.
    pub start: String,
    /// Why it stopped: `count`, `timeout`, `idle`, `end` or `cancelled`.
    pub reason: &'static str,
    /// Records read from the brokers, kept or not.
    pub scanned: u64,
    /// Records the filter kept.
    pub matched: u64,
    /// The response body scripts, reports, history and the window all see: a pretty JSON array of
    /// the newest kept records, oldest first, within `READ_BODY_MESSAGES` and `READ_BODY_BYTES`.
    pub body: Arc<str>,
    /// How many records `body` holds.
    pub in_body: u64,
    /// Kept records older than those in `body`: past its limits, or dropped from memory.
    pub left_out: u64,
    pub partitions: Vec<KafkaPartitionRead>,
}

impl KafkaRead {
    /// The records in `body`, parsed: for a front end that paints or reports them one by one.
    pub fn messages(&self) -> Vec<Value> {
        serde_json::from_str(&self.body).unwrap_or_default()
    }
}

/// A `kafka-request` run, a producer or a consumer (record 124).
#[derive(Debug, Clone)]
pub struct KafkaRunOutcome {
    pub report: RunReport,
    pub brokers: Vec<String>,
    /// The topics written to or read, each once, in the file's order.
    pub topics: Vec<String>,
    /// A consumer, whether or not its read began.
    pub consumer: bool,
    /// `settings.secureConnection`: whether the brokers were reached over TLS.
    pub tls: bool,
    /// What the broker acknowledged, in the file's order; short of the messages on a failure.
    pub written: Vec<KafkaWritten>,
    /// A consumer's read; `None` for a producer, or a consumer that never started reading.
    pub read: Option<KafkaRead>,
    /// Why the rest was not written or read: the broker could not be reached, refused the
    /// login, or refused a record; a read that kept nothing before its time ran out.
    pub failure: Option<PremanError>,
    pub duration_ms: f64,
}

/// A `sql-request` run (record 131).
#[derive(Debug, Clone)]
pub struct SqlRunOutcome {
    pub report: RunReport,
    /// The connection's name in `.postman/connections.yaml`.
    pub connection: String,
    /// Its url, resolved, with the password masked.
    pub url: String,
    pub dialect: preman_sql::Dialect,
    /// The statement as the server received it, its tokens placed.
    pub query: String,
    pub params: Vec<Value>,
    /// What the server returned; `None` when it refused the statement or was not reached.
    pub result: Option<preman_sql::SqlResult>,
    pub failure: Option<PremanError>,
    pub duration_ms: f64,
}

impl SqlRunOutcome {
    /// The status the response line shows: `OK`, `ROLLED BACK`, `COMMITTED`, `OPEN`, or
    /// `ERROR` when the statement did not run.
    pub fn status(&self) -> &'static str {
        self.result
            .as_ref()
            .map_or(crate::sql::ERROR_STATUS, |result| {
                crate::sql::status_of(result.ending)
            })
    }

    /// The rows as `pm.response.json()` gave them, one object each.
    pub fn records(&self) -> Value {
        self.result
            .as_ref()
            .map_or(Value::Array(Vec::new()), preman_sql::SqlResult::records)
    }
}

/// `RunOutcome`: discriminated on the protocol rather than flattened, because an HTTP run has
/// no `methodPath`, `schemaSource` or `return_code`.
#[derive(Debug, Clone)]
pub enum RunOutcome {
    Grpc(Box<GrpcRunOutcome>),
    Http(Box<HttpRunOutcome>),
    Kafka(Box<KafkaRunOutcome>),
    Sql(Box<SqlRunOutcome>),
}

impl RunOutcome {
    pub fn report(&self) -> &RunReport {
        match self {
            Self::Grpc(outcome) => &outcome.report,
            Self::Http(outcome) => &outcome.report,
            Self::Kafka(outcome) => &outcome.report,
            Self::Sql(outcome) => &outcome.report,
        }
    }

    pub fn exit_code(&self) -> Exit {
        self.report().exit_code
    }

    /// `"grpc"`, `"http"`, `"kafka"` or `"sql"`.
    pub fn protocol(&self) -> &'static str {
        match self {
            Self::Grpc(_) => "grpc",
            Self::Http(_) => "http",
            Self::Kafka(_) => "kafka",
            Self::Sql(_) => "sql",
        }
    }

    /// The business status a gRPC response carried.
    pub fn return_code(&self) -> Option<&str> {
        match self {
            Self::Grpc(outcome) => outcome.return_code.as_deref(),
            Self::Http(_) | Self::Kafka(_) | Self::Sql(_) => None,
        }
    }
}

/// `ItemStatus`: `skipped` is a request preman cannot invoke at all; `error` is one that should
/// have run but failed before reaching the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemStatus {
    Ok,
    Business,
    Transport,
    Test,
    Error,
    Skipped,
}

impl ItemStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Business => "business",
            Self::Transport => "transport",
            Self::Test => "test",
            Self::Error => "error",
            Self::Skipped => "skipped",
        }
    }

    pub(crate) fn of(outcome: &RunOutcome) -> Self {
        match outcome.exit_code() {
            Exit::Transport => Self::Transport,
            Exit::Business => Self::Business,
            Exit::Test => Self::Test,
            _ => Self::Ok,
        }
    }
}

/// `{ message, details }` of an item that failed or was skipped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorInfo {
    pub message: String,
    pub details: Vec<String>,
}

impl ErrorInfo {
    pub(crate) fn of(error: &PremanError) -> Self {
        Self {
            message: error.message.clone(),
            details: error.details.clone(),
        }
    }
}

/// `GroupRunItem`.
#[derive(Debug, Clone)]
pub struct GroupRunItem {
    pub entry: RequestEntry,
    /// Zero-based collection iteration that produced this item.
    pub iteration: u32,
    pub status: ItemStatus,
    /// Present when the request reached the wire.
    pub outcome: Option<RunOutcome>,
    /// Present for `error` and `skipped`.
    pub error: Option<ErrorInfo>,
}

/// `BailReason`: why a group run stopped before its last request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BailReason {
    BailFlag,
    InheritedScript,
    Timeout,
    Cancelled,
}

impl BailReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::BailFlag => "bail-flag",
            Self::InheritedScript => "inherited-script",
            Self::Timeout => "timeout",
            Self::Cancelled => "cancelled",
        }
    }
}

/// `GroupRunOutcome`.
#[derive(Debug, Clone)]
pub struct GroupRunOutcome {
    pub group_path: String,
    pub items: Vec<GroupRunItem>,
    /// True when the run stopped short; `bail_reason` says who stopped it.
    pub bailed: bool,
    pub bail_reason: Option<BailReason>,
    /// Number of iterations entered before completion or an early stop.
    pub iterations: u32,
    pub saved_vars: IndexMap<String, String>,
    pub saved_to: Option<String>,
    pub duration_ms: f64,
    pub tests: TestSummary,
    pub exit_code: Exit,
}

/// `aggregateTests`: per-request tallies summed across a group.
pub fn aggregate_tests(items: &[GroupRunItem]) -> TestSummary {
    let mut total = TestSummary::default();
    for item in items {
        let Some(outcome) = &item.outcome else {
            continue;
        };
        let tests = count_tests(&outcome.report().tests);
        total.total += tests.total;
        total.passed += tests.passed;
        total.failed += tests.failed;
        total.skipped += tests.skipped;
    }
    total
}

/// `aggregateExit`: the worst outcome in the group wins, error > transport > business > test.
/// `skipped` never fails the run on its own.
pub(crate) fn aggregate_exit(items: &[GroupRunItem]) -> Exit {
    let any = |status: ItemStatus| items.iter().any(|item| item.status == status);
    if any(ItemStatus::Error) {
        Exit::Cli
    } else if any(ItemStatus::Transport) {
        Exit::Transport
    } else if any(ItemStatus::Business) {
        Exit::Business
    } else if any(ItemStatus::Test) {
        Exit::Test
    } else {
        Exit::Ok
    }
}
