//! A flow as the window sees it: the node kinds the palette and the inspector draw, and a run's
//! events, are `preman-flow`'s own (`kind` and `wire`), re-exported here so the engine depends on
//! no front end.

pub use preman_flow::kind::{
    Behaviour, Concurrency, DynamicPorts, EntryModes, FieldKind, FieldSpec, FireRule, Glyph, KindDescriptor,
    PaletteGroup, PortRole, PortSide, PortSource, PortSpec, Role, ValueShape,
};
/// The run log's rows and stop sentences, so the CLI and the window print the same words.
pub use preman_flow::log;
pub use preman_flow::wire::{
    Canceller, DropKind, EnvValue, EnvWrite, FailedTest, FiringStatus, FlowDefaults, FlowDocument, FlowEditOp,
    FlowEditResult, FlowEnvelope, FlowEvent, FlowOutcomeWire, FlowView, Frame, FrameKey, ItemPreview, Level, Listening,
    MissReason, NamedPacket, NodeErrorWire, NodeId, NodeName, NodeView, PacketId, PacketRef, PortId, PortView,
    Position, Record, ResolvedInput, ScenarioView, ScriptsWrite, SettingLayer, SkipCause, StopReason, StuckCause,
    Verdict, Waited, duration, emitted, lineage, pass,
};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::engine::NodeDocument;
use crate::run::double_option;

/// `flow-run`'s arguments: the flow by its node id, and the run dialog's choices. Absent numbers
/// take the engine's defaults (300 s overall, 30 s idle).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlowRunRequest {
    pub node_id: String,
    /// The picker's choice: absent for the workspace's default, `null` for none.
    #[serde(default, skip_serializing_if = "Option::is_none", with = "double_option")]
    pub environment: Option<Option<String>>,
    /// The start node's inputs by key; a scenario's row fills the rest.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub inputs: Map<String, Value>,
    /// A scenario by id or name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scenario: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_ms: Option<u64>,
    /// Stop at the first packet an output node receives.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub until_output: bool,
}

impl FlowRunRequest {
    pub fn new(node_id: impl Into<String>) -> Self {
        Self {
            node_id: node_id.into(),
            environment: None,
            inputs: Map::new(),
            scenario: None,
            timeout_ms: None,
            idle_ms: None,
            until_output: false,
        }
    }
}

/// The answer to a `flow-edit` intent: the flow as it reads now, and the ids the engine chose
/// for the nodes and connections the edits added.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlowEdited {
    pub document: NodeDocument,
    pub created: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_a_flow_run_request_when_serialized_then_absent_parts_are_left_out() {
        let mut request = FlowRunRequest::new("postman/flows/a.flow");
        assert_eq!(
            serde_json::to_string(&request).unwrap(),
            r#"{"nodeId":"postman/flows/a.flow"}"#
        );
        request.environment = Some(None);
        request.inputs.insert("user".to_owned(), Value::from("ann"));
        request.until_output = true;
        let text = serde_json::to_string(&request).unwrap();
        assert_eq!(
            text,
            r#"{"nodeId":"postman/flows/a.flow","environment":null,"inputs":{"user":"ann"},"untilOutput":true}"#
        );
        assert_eq!(serde_json::from_str::<FlowRunRequest>(&text).unwrap(), request);
    }
}
