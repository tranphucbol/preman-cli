//! The outcome types of `runner.ts`: what one request, and one group, reported.

use core_errors_rs::{Exit, PremanError};
use core_grpc_rs::port::client::InvokeResult;
use core_grpc_rs::port::schema::SchemaSource;
use core_grpc_rs::port::target::GrpcTarget;
use core_http_rs::port::invoke::HttpInvokeResult;
use core_http_rs::port::target::HttpTarget;
use core_scripts_rs::TestResult;
use core_scripts_rs::sandbox::{ConsoleLine, SideRequestRecord};
use core_scripts_rs::send::HeaderValue;
use core_scripts_rs::tests::{TestSummary, count_tests};
use core_workspace_rs::port::collections::RequestEntry;
use indexmap::IndexMap;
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
    pub invoke: InvokeResult,
    /// `return_code` from the response, when the message has one.
    pub return_code: Option<String>,
}

/// `HttpRunOutcome`.
#[derive(Debug, Clone)]
pub struct HttpRunOutcome {
    pub report: RunReport,
    pub target: HttpTarget,
    pub invoke: HttpInvokeResult,
}

/// `RunOutcome`: discriminated on the protocol rather than flattened, because an HTTP run has
/// no `methodPath`, `schemaSource` or `return_code`.
#[derive(Debug, Clone)]
pub enum RunOutcome {
    Grpc(Box<GrpcRunOutcome>),
    Http(Box<HttpRunOutcome>),
}

impl RunOutcome {
    pub fn report(&self) -> &RunReport {
        match self {
            Self::Grpc(outcome) => &outcome.report,
            Self::Http(outcome) => &outcome.report,
        }
    }

    pub fn exit_code(&self) -> Exit {
        self.report().exit_code
    }

    /// `"grpc"` or `"http"`.
    pub fn protocol(&self) -> &'static str {
        match self {
            Self::Grpc(_) => "grpc",
            Self::Http(_) => "http",
        }
    }

    /// The business status a gRPC response carried.
    pub fn return_code(&self) -> Option<&str> {
        match self {
            Self::Grpc(outcome) => outcome.return_code.as_deref(),
            Self::Http(_) => None,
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
