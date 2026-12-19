//! `api/events.ts`: the run event stream. The types are this crate's `wire` module, which
//! `preman-protocol` re-exports: the desktop engine forwards these events to the window unchanged,
//! so there is one definition of their shape and the fixture
//! `crates/preman-protocol/fixtures/run-events.jsonl` checks it.

use crate::outcome::GrpcCallHeading;
use crate::wire;
use indexmap::IndexMap;
use preman_scripts::sandbox::{ConsoleLine, SideRequestRecord};
use preman_scripts::send::HeaderValue;
use preman_scripts::{ScriptLevel, ScriptOrigin, TestResult, TestStatus};

pub use crate::wire::{
    FailureStage, HeaderPairs, ResponseBody, ResponseFailure, ResponseHead, RunEvent, SentRequest,
    SseFrame, Status, Timings,
};

/// `RunEventSink`: where a run reports progress as it happens. `emit` is called from the run's
/// own thread, in order; an implementation that hands events to another thread does so itself.
pub trait RunEventSink: Send + Sync {
    fn run_id(&self) -> &str;
    fn emit(&self, event: RunEvent);

    /// Whether an HTTP response may reach this sink in parts, which lifts the exchange timeout
    /// once the head is read (record 052). A sink that only watches for gRPC messages says no, so
    /// a caller that had no sink before keeps its timeout as a hard ceiling.
    fn streams_http(&self) -> bool {
        true
    }

    /// A gRPC stream on `node_id` is about to open. A terminal names the call here, above the
    /// messages it prints as they arrive, rather than after them with the outcome.
    fn grpc_stream_opening(&self, _node_id: &str, _call: &GrpcCallHeading) {}
}

/// `flattenHeaders`: a header map as ordered pairs, a repeated header once per value.
pub fn flatten_headers(headers: &IndexMap<String, HeaderValue>) -> HeaderPairs {
    let mut pairs = Vec::new();
    for (key, value) in headers {
        match value {
            HeaderValue::One(value) => pairs.push((key.clone(), value.clone())),
            HeaderValue::Many(values) => {
                pairs.extend(values.iter().map(|value| (key.clone(), value.clone())));
            }
        }
    }
    pairs
}

/// `flattenHeaders` of gRPC metadata, which holds one value per key.
pub fn flatten_metadata(metadata: &IndexMap<String, String>) -> HeaderPairs {
    metadata
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

pub(crate) fn origin(origin: &ScriptOrigin) -> wire::ScriptOrigin {
    wire::ScriptOrigin {
        level: match origin.level {
            ScriptLevel::Collection => wire::ScriptLevel::Collection,
            ScriptLevel::Folder => wire::ScriptLevel::Folder,
            ScriptLevel::Request => wire::ScriptLevel::Request,
        },
        label: origin.label.clone(),
    }
}

pub(crate) fn console_line(line: &ConsoleLine) -> wire::ConsoleLine {
    wire::ConsoleLine {
        level: match line.level.as_str() {
            "info" => wire::ConsoleLevel::Info,
            "warn" => wire::ConsoleLevel::Warn,
            "error" => wire::ConsoleLevel::Error,
            "debug" => wire::ConsoleLevel::Debug,
            _ => wire::ConsoleLevel::Log,
        },
        text: line.text.clone(),
        origin: origin(&line.origin),
    }
}

pub(crate) fn test_result(result: &TestResult) -> wire::TestResult {
    wire::TestResult {
        name: result.name.clone(),
        status: match result.status {
            TestStatus::Passed => wire::TestStatus::Passed,
            TestStatus::Failed => wire::TestStatus::Failed,
            TestStatus::Skipped => wire::TestStatus::Skipped,
        },
        error: result.error.clone(),
        origin: origin(&result.origin),
    }
}

pub(crate) fn side_request(record: &SideRequestRecord) -> wire::SideRequestRecord {
    wire::SideRequestRecord {
        method: record.method.clone(),
        url: record.url.clone(),
        status_code: record.status_code,
        status_message: record.status_message.clone(),
        message: record.message.clone(),
        ok: record.ok,
        duration_ms: record.duration_ms as f64,
    }
}

pub(crate) fn sse_frame(frame: &preman_http::sse::SseFrame) -> wire::SseFrame {
    wire::SseFrame {
        seq: frame.seq,
        at: frame.at,
        event: frame.event.clone(),
        data: frame.data.clone(),
        id: frame.id.clone(),
    }
}
