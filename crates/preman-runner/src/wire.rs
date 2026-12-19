//! What a run reports while it is in flight: core's `RunEvent` (`packages/core/src/api/events.ts`)
//! and the shapes it carries, as the engine host posts them inside a `run-event` push, plus the
//! body handles a run's `BodyStore` hands out.
//!
//! The types live with the runner, so the engine depends on no front end; `preman-protocol`
//! re-exports them as `protocol::run`, and the window reads the same definitions. This module
//! needs only serde: without the default `engine` feature it is all the crate builds, which is how
//! the page (wasm) reads it.

use serde::{Deserialize, Serialize};

/// A header or metadata map as wire pairs: a repeated header is normal, so it is not a map.
pub type HeaderPairs = Vec<(String, String)>;

/// Core's `ExitCode`: 0 ok, 1 usage or config, 2 transport, 3 business `return_code`, 4 a failed
/// `pm.test`.
pub type ExitCode = u8;

pub const EXIT_OK: ExitCode = 0;
pub const EXIT_CLI: ExitCode = 1;
pub const EXIT_TRANSPORT: ExitCode = 2;
pub const EXIT_BUSINESS: ExitCode = 3;
pub const EXIT_TEST: ExitCode = 4;

/// How far a failed request got: `build` stopped before the wire, `transport` sent bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FailureStage {
    Build,
    Transport,
}

/// An HTTP status code, or a symbolic gRPC status such as `OK`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Status {
    Code(u16),
    Name(String),
}

impl std::fmt::Display for Status {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Code(code) => write!(f, "{code}"),
            Self::Name(name) => f.write_str(name),
        }
    }
}

/// `Record<string, number>`, in the order the engine wrote it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Timings(pub Vec<(String, f64)>);

impl Timings {
    pub fn get(&self, key: &str) -> Option<f64> {
        self.0
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| *value)
    }
}

impl Serialize for Timings {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        struct Number(f64);
        impl Serialize for Number {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                number(&self.0, serializer)
            }
        }
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (key, value) in &self.0 {
            map.serialize_entry(key, &Number(*value))?;
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for Timings {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = Timings;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a map of numbers")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut access: A,
            ) -> Result<Timings, A::Error> {
                let mut entries = Vec::new();
                while let Some((key, value)) = access.next_entry::<String, f64>()? {
                    entries.push((key, value));
                }
                Ok(Timings(entries))
            }
        }
        deserializer.deserialize_map(Visitor)
    }
}

/// What was actually sent, after scripts and interpolation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "protocol",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum SentRequest {
    Http {
        method: String,
        url: String,
        headers: HeaderPairs,
        /// Absent for a bodyless request.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<String>,
    },
    Grpc {
        method_path: String,
        metadata: HeaderPairs,
        message: serde_json::Value,
    },
    /// What a Kafka producer sent: the bootstrap servers, then each message with its key and
    /// value as the file gave them (record 124). A consumer sends no message and names its read
    /// instead: the topics, where it starts, its filter and when it stops.
    Kafka {
        brokers: Vec<String>,
        messages: Vec<serde_json::Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        read: Option<serde_json::Value>,
    },
    /// What a SQL request ran (record 131): the connection's name, its url with the password
    /// masked, the statement as the server received it and the parameters bound to it.
    Sql {
        connection: String,
        url: String,
        query: String,
        params: Vec<serde_json::Value>,
    },
}

/// `response-head` without its addressing and its `streaming` flag: what the pane keeps.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResponseHead {
    pub status: Status,
    pub headers: HeaderPairs,
    /// `durationMs` for a completed exchange, `headersMs` alone while a stream is open.
    pub timings: Timings,
}

/// `response-body` without its addressing. The body itself stays with the engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResponseBody {
    pub handle: String,
    pub byte_length: u64,
    pub content_type: Option<String>,
    pub preview: String,
    /// `preview` stops short of `byteLength`.
    pub truncated: bool,
}

/// `response-failure` without its addressing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResponseFailure {
    pub stage: FailureStage,
    /// Verbatim from the server, the socket or preman.
    pub message: String,
    pub details: Vec<String>,
    /// gRPC trailing metadata; empty for HTTP and for a build failure.
    pub trailers: HeaderPairs,
    /// The place in a source file the failure points at (a `.proto` that did not parse, the
    /// import that is missing), for a window to show as more than the message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<FailureLocation>,
    /// What was most likely meant (the file a missing import was probably after).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<String>,
}

/// A place in a file; `line` and `column` are 1-based and absent when unknown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailureLocation {
    pub file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<u32>,
    /// The text of `line` as it is on disk, when the sender read it: the method picker shows it
    /// with a caret under `column`. A run's failures leave it out, so recorded outputs keep.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub excerpt: Option<String>,
}

/// A record's key, value or header as a Kafka read keeps it in memory: at most
/// `RECORD_PREVIEW_CHARS` of its text (record 124).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KafkaPreview {
    pub text: String,
    /// How it was read back: `text`, `json`, `hex`, `base64`, `protobuf` or `avro`.
    pub format: String,
    /// `text` is the start of a longer value.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
    /// The value's size on the wire.
    pub byte_length: u64,
    /// Why it was not read back as its format asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KafkaHeaderRow {
    pub key: String,
    pub value: KafkaPreview,
}

/// One record a Kafka read kept.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KafkaMessageRow {
    /// 1-based, in the order the read kept them.
    pub seq: u64,
    pub topic: String,
    pub partition: i32,
    pub offset: i64,
    pub timestamp_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<KafkaPreview>,
    /// Absent for a tombstone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<KafkaPreview>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<KafkaHeaderRow>,
}

/// One partition of a Kafka read: records read on it so far, and records kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KafkaPartitionCount {
    pub topic: String,
    pub partition: i32,
    pub scanned: u64,
    pub matched: u64,
}

/// A topic the cluster lists, for a topic picker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KafkaTopic {
    pub name: String,
    pub partitions: i32,
}

/// Kept records of a Kafka read older than the ones the window holds, newest first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KafkaRows {
    pub messages: Vec<KafkaMessageRow>,
    /// Kept records still in memory that are older than these.
    pub older: u64,
    /// Kept records that dropped out of memory ahead of every one still held.
    pub dropped: u64,
}

/// One dispatched `text/event-stream` event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SseFrame {
    /// 1-based, in dispatch order.
    pub seq: u64,
    /// Wall clock, epoch milliseconds.
    #[serde(serialize_with = "number")]
    pub at: f64,
    pub event: String,
    pub data: String,
    pub id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ScriptLevel {
    Collection,
    Folder,
    Request,
}

/// Which collection, folder or request declared the script.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptOrigin {
    pub level: ScriptLevel,
    pub label: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ConsoleLevel {
    Log,
    Info,
    Warn,
    Error,
    Debug,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConsoleLine {
    pub level: ConsoleLevel,
    pub text: String,
    pub origin: ScriptOrigin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TestStatus {
    Passed,
    Failed,
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestResult {
    pub name: String,
    pub status: TestStatus,
    /// The assertion message of a failed test.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub origin: ScriptOrigin,
}

/// A `pm.sendRequest` a script made.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SideRequestRecord {
    pub method: String,
    pub url: String,
    /// 0 when no response arrived.
    pub status_code: u16,
    pub status_message: String,
    pub message: String,
    pub ok: bool,
    #[serde(serialize_with = "number")]
    pub duration_ms: f64,
}

/// What the engine reports while a run is in flight, in arrival order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum RunEvent {
    RunStart {
        run_id: String,
        total: u64,
    },
    RequestStart {
        run_id: String,
        node_id: String,
        name: String,
        iteration: u64,
    },
    RequestSent {
        run_id: String,
        node_id: String,
        target: String,
        sent: SentRequest,
    },
    ResponseHead {
        run_id: String,
        node_id: String,
        #[serde(flatten)]
        head: ResponseHead,
        /// This head opens a stream: `response-frames` and `stream-end` follow.
        streaming: bool,
    },
    ResponseFrames {
        run_id: String,
        node_id: String,
        frames: Vec<SseFrame>,
        /// Frames discarded ahead of these to keep a flush bounded.
        dropped: u64,
        byte_length: u64,
    },
    /// Records a Kafka read kept since the last batch: one every 32 ms at most, of at most 500
    /// records or 1 MiB of previews (record 124).
    KafkaMessages {
        run_id: String,
        node_id: String,
        messages: Vec<KafkaMessageRow>,
        /// Kept records left out ahead of these to keep a batch bounded.
        skipped: u64,
        /// Records read so far, kept or not, and records kept so far.
        scanned: u64,
        matched: u64,
        /// The partitions whose counts moved since the last batch.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        partitions: Vec<KafkaPartitionCount>,
    },
    /// A Kafka read opened its partitions and starts reading.
    KafkaReadStart {
        run_id: String,
        node_id: String,
        /// Where the window pages through older kept records and reads whole ones back, while
        /// the engine holds the read.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        handle: Option<String>,
        partitions: Vec<KafkaPartitionCount>,
    },
    /// A Kafka read stopped: `count`, `timeout`, `idle`, `end` or `cancelled`.
    KafkaReadEnd {
        run_id: String,
        node_id: String,
        reason: String,
        scanned: u64,
        matched: u64,
    },
    StreamEnd {
        run_id: String,
        node_id: String,
        total: u64,
        #[serde(serialize_with = "number")]
        duration_ms: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cut_short: Option<String>,
    },
    ResponseBody {
        run_id: String,
        node_id: String,
        #[serde(flatten)]
        body: ResponseBody,
    },
    ResponseFailure {
        run_id: String,
        node_id: String,
        #[serde(flatten)]
        failure: ResponseFailure,
    },
    Console {
        run_id: String,
        node_id: String,
        line: ConsoleLine,
    },
    Test {
        run_id: String,
        node_id: String,
        result: TestResult,
    },
    SideRequest {
        run_id: String,
        node_id: String,
        summary: SideRequestRecord,
    },
    RequestEnd {
        run_id: String,
        node_id: String,
        exit_code: ExitCode,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        return_code: Option<String>,
    },
    RunEnd {
        run_id: String,
        exit_code: ExitCode,
    },
}

impl RunEvent {
    pub fn run_id(&self) -> &str {
        match self {
            Self::RunStart { run_id, .. }
            | Self::RequestStart { run_id, .. }
            | Self::RequestSent { run_id, .. }
            | Self::ResponseHead { run_id, .. }
            | Self::ResponseFrames { run_id, .. }
            | Self::KafkaMessages { run_id, .. }
            | Self::KafkaReadStart { run_id, .. }
            | Self::KafkaReadEnd { run_id, .. }
            | Self::StreamEnd { run_id, .. }
            | Self::ResponseBody { run_id, .. }
            | Self::ResponseFailure { run_id, .. }
            | Self::Console { run_id, .. }
            | Self::Test { run_id, .. }
            | Self::SideRequest { run_id, .. }
            | Self::RequestEnd { run_id, .. }
            | Self::RunEnd { run_id, .. } => run_id,
        }
    }

    /// The request this event is about; `None` for the run's own start and end.
    pub fn node_id(&self) -> Option<&str> {
        match self {
            Self::RunStart { .. } | Self::RunEnd { .. } => None,
            Self::RequestStart { node_id, .. }
            | Self::RequestSent { node_id, .. }
            | Self::ResponseHead { node_id, .. }
            | Self::ResponseFrames { node_id, .. }
            | Self::KafkaMessages { node_id, .. }
            | Self::KafkaReadStart { node_id, .. }
            | Self::KafkaReadEnd { node_id, .. }
            | Self::StreamEnd { node_id, .. }
            | Self::ResponseBody { node_id, .. }
            | Self::ResponseFailure { node_id, .. }
            | Self::Console { node_id, .. }
            | Self::Test { node_id, .. }
            | Self::SideRequest { node_id, .. }
            | Self::RequestEnd { node_id, .. } => Some(node_id),
        }
    }
}

/// A held body's size and type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BodyHead {
    pub byte_length: u64,
    pub content_type: Option<String>,
}

/// A slice of a held body, both ends on a codepoint boundary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BodyWindow {
    pub text: String,
    /// Where the window starts after alignment.
    pub offset: u64,
    /// Where to ask next; `byteLength` at the end.
    pub next_offset: u64,
    /// The whole body's size.
    pub byte_length: u64,
    pub eof: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BodyMatch {
    /// Byte offset, in the same space as `BodyWindow::offset`.
    pub offset: u64,
    pub line: u64,
    pub preview: String,
}

/// Above this the engine refuses to pretty-print, so the toggle is not offered.
pub const BODY_FORMAT_LIMIT_BYTES: u64 = 2 * 1024 * 1024;

/// JavaScript's `Number.MAX_SAFE_INTEGER`: the largest integer an `f64` holds exactly.
const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

/// JavaScript has one number type and prints `1000`, where serde_json prints an `f64` as
/// `1000.0`; an integral value goes out as an integer so the JSON matches.
pub fn number<S: serde::Serializer>(value: &f64, serializer: S) -> Result<S::Ok, S::Error> {
    if value.fract() == 0.0 && value.abs() <= MAX_SAFE_INTEGER {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "integral and within ±2^53, so exact"
        )]
        serializer.serialize_i64(*value as i64)
    } else {
        serializer.serialize_f64(*value)
    }
}

/// [`number`] for an optional field: `#[serde(with = "optional")]`.
pub mod optional {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(value: &Option<f64>, serializer: S) -> Result<S::Ok, S::Error> {
        match value {
            Some(value) => super::number(value, serializer),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<f64>, D::Error> {
        Option::<f64>::deserialize(deserializer)
    }
}
