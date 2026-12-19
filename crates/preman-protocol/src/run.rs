//! A run as the window sees it: core's `RunEvent` and the shapes it carries are the runner's own
//! (`preman_runner::wire`), re-exported here so the engine depends on no front end; what the window
//! sends to start a run, and what it gets back, are this crate's.

use serde::{Deserialize, Serialize};

use crate::engine::RequestDraft;
use crate::optional;

pub use preman_runner::wire::{
    ConsoleLevel, ConsoleLine, EXIT_BUSINESS, EXIT_CLI, EXIT_OK, EXIT_TEST, EXIT_TRANSPORT, ExitCode, FailureLocation,
    FailureStage, HeaderPairs, KafkaHeaderRow, KafkaMessageRow, KafkaPartitionCount, KafkaPreview, KafkaRows,
    KafkaTopic, ResponseBody, ResponseFailure, ResponseHead, RunEvent, ScriptLevel, ScriptOrigin, SentRequest,
    SideRequestRecord, SseFrame, Status, TestResult, TestStatus, Timings,
};

/// What `run` takes. `environment` absent leaves the choice to the engine; `null` runs with none.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunArgs {
    pub node_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "double_option")]
    pub environment: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iteration_count: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iteration_data: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bail: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "optional")]
    pub delay_request_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "optional")]
    pub timeout_ms: Option<f64>,
    /// Run this instead of the request's file; the node may be a draft no file holds yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<RequestDraft>,
    /// A client or bidi stream stays open after the authored messages, for `stream-send` and
    /// `stream-close`. Only the request editor's Send sets it (plan 037, decision 13).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub interactive: bool,
    /// A SQL request with `mutationsEnabled` is refused its write instead of running it. Only an
    /// agent's run through MCP sets it (record 131).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_only: bool,
}

impl RunArgs {
    pub fn new(node_id: impl Into<String>) -> Self {
        Self {
            node_id: node_id.into(),
            environment: None,
            iteration_count: None,
            iteration_data: None,
            bail: None,
            delay_request_ms: None,
            timeout_ms: None,
            draft: None,
            interactive: false,
            read_only: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunAcknowledgement {
    pub run_id: String,
}

/// Absent and `null` are two answers: the outer `None` is absent, `Some(None)` is `null`.
pub(crate) mod double_option {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<T: Serialize, S: Serializer>(value: &Option<Option<T>>, serializer: S) -> Result<S::Ok, S::Error> {
        match value {
            Some(inner) => inner.serialize(serializer),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Option<T>>, D::Error> {
        Option::<T>::deserialize(deserializer).map(Some)
    }
}
