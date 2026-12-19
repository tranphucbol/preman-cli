//! The messages between the engine and the window that the sidebar and the tab strip read, as
//! serde types whose JSON is byte for byte what `packages/desktop/src/engine/protocol.ts` and
//! `packages/core/src/api/catalog.ts` write: field names, field order, which optional fields are
//! left out rather than `null`, and numbers that print as the integers JavaScript prints.
//!
//! Mirrored: the catalog (`Catalog`, `CatalogNode`, `SnapshotEnvironment` and their enums), git
//! status, the mutations a sidebar plans (`MutateOp`, `MutateResult`), `EngineError`, a session's
//! tab (`SessionTab`) and the ordering constants; a run's events (`run`, re-exported from
//! `preman-runner`, which owns them so the engine depends on no front end), and the requests,
//! answers and pushes the editor and the response pane use (`engine`); the specs views, command
//! plans and report text (`specs`); an import plan and the Postman migration's answers (`import`);
//! the updater's phases (`update`); a flow's node kinds and run events (`flow`, re-exported from
//! `preman-flow`, which owns them for the same reason). Settings → Command line's view (`cli`) and
//! the mock server's settings, state, routes and calls (`mock`) are the Rust app's own. Not
//! mirrored: phases, which only the performance budgets read.

use preman_runner::wire::{number, optional};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub mod cli;
pub mod connection;
mod dialog;
pub mod engine;
pub mod flow;
mod grep;
pub mod history;
mod import;
mod intent;
pub mod mcp;
pub mod mock;
pub mod run;
#[cfg(feature = "sample")]
pub mod sample;
pub mod scratch;
pub mod session;
pub mod specs;
pub mod update;

pub use dialog::{DialogAnswer, DialogAsk};
pub use engine::{
    BODY_FORMAT_LIMIT_BYTES, BODY_WINDOW_BYTES, BodyHead, BodyMatch, BodyWindow, EngineCall, EnginePush, EngineRequest,
    EngineResponse, FieldEdit, FieldKind, FieldShape, MessageFields, MessageShape, MethodChoice, MethodChoices,
    MethodSource, NodeDocument, PathStep, ProblemSeverity, ProtoOrigin, ReflectionSource, RequestDraft,
    SchemaDescription, SchemaFailure, SchemaHealth, SqlConnection, SqlHop, SqlTarget, TextKind, TextPreview,
    TextProblem, VariableBinding, VariableLayer, VariableScope, VariableView, VariableWrite,
};
pub use grep::{FieldStep, GrepMatch, GrepResult, MatchPlace};
pub use import::{
    CloudWorkspace, CloudWorkspaceList, DroppedFlag, ImportPlan, MigrateOutcome, MigrateResult, MigrationProgress,
    SkippedItem,
};
pub use intent::Intent;
pub use run::{
    ConsoleLevel, ConsoleLine, ExitCode, FailureLocation, FailureStage, HeaderPairs, KafkaHeaderRow, KafkaMessageRow,
    KafkaPartitionCount, KafkaPreview, KafkaRows, KafkaTopic, ResponseBody, ResponseFailure, ResponseHead,
    RunAcknowledgement, RunArgs, RunEvent, ScriptLevel, ScriptOrigin, SentRequest, SideRequestRecord, SseFrame, Status,
    TestResult, TestStatus, Timings,
};
pub use specs::{
    CommandFormat, CommandPlan, DeclaredSpec, ImportRoot, IncludeDir, LinkAction, LinkOverride, LinkOverrides,
    LinkView, PlannedLink, PlannedSpec, ReportFormat, Revealed, RunReportText, SpecHealth, SpecPlan, SpecState,
    SpecUser, SpecsView, Unexpressed,
};

/// The gap left between neighbours, so a drop between two of them writes one file.
pub const ORDER_STEP: f64 = 1000.0;
/// What a node without an `order:` sorts as: JavaScript's `Number.MAX_SAFE_INTEGER`.
pub const ORDER_ABSENT: f64 = 9_007_199_254_740_991.0;
/// A group's own file, relative to its directory; git reports a group's change against it.
pub const GROUP_DEFINITION_SUFFIX: &str = "/.resources/definition.yaml";
/// The editor's sub-tabs, in the order the editor shows them.
pub const SUB_TABS: [&str; 8] = [
    "params",
    "auth",
    "headers",
    "body",
    "scripts",
    "settings",
    "variables",
    "yaml",
];
/// The sub-tab a request opens on.
pub const DEFAULT_SUB_TAB: &str = "body";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CatalogNodeKind {
    Collection,
    Folder,
    Request,
    /// A `.flow` file in `postman/flows` or one of its folders, never inside a collection.
    Flow,
    /// A plain directory in `postman/flows` holding flows and folders (decision 116).
    FlowFolder,
}

impl CatalogNodeKind {
    /// A collection or a folder: something that holds other nodes.
    pub fn is_group(self) -> bool {
        matches!(self, Self::Collection | Self::Folder)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CatalogProtocol {
    Http,
    Grpc,
    Kafka,
    Sql,
    /// A request kind preman does not run, such as a websocket; listed so the tree is complete.
    Unsupported,
}

/// One row of the tree: a collection, a folder or a request, in the order the tree shows them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogNode {
    /// The file or directory relative to the workspace root, with `/` separators.
    pub id: String,
    pub kind: CatalogNodeKind,
    pub name: String,
    /// Absolute.
    pub file: String,
    pub parent_id: Option<String>,
    pub depth: u32,
    /// `ORDER_ABSENT` when the file names none.
    #[serde(serialize_with = "number")]
    pub order: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<CatalogProtocol>,
    /// The HTTP method, the gRPC method's last segment, a Kafka request's `PRODUCE` or
    /// `CONSUME`, or `SQL`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// The declared `auth.type`, trimmed and lowercased; absent when the file declares none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotEnvironment {
    pub id: String,
    pub name: String,
    pub file: String,
    pub keys: Vec<String>,
    pub personal: bool,
}

/// Everything the sidebar shows, sent whole on open and after every change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Catalog {
    pub root: String,
    pub revision: u64,
    pub workspace_id: Option<String>,
    pub environments: Vec<SnapshotEnvironment>,
    pub specs: Vec<String>,
    pub nodes: Vec<CatalogNode>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GitFileStatus {
    Modified,
    Added,
    Deleted,
    Renamed,
    Untracked,
    Conflicted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitStatus {
    pub repository: bool,
    pub branch: Option<String>,
    /// Workspace-relative path to its status; a BTreeMap so the JSON is stable.
    pub files: BTreeMap<String, GitFileStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RequestKind {
    HttpRequest,
    GrpcRequest,
    KafkaProducer,
    KafkaConsumer,
    SqlRequest,
}

/// What a tab holds: a catalog node or an environment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DocumentKind {
    Collection,
    Folder,
    Request,
    Environment,
    /// A flow: `data` is a [`flow::FlowDocument`].
    Flow,
    /// One entry of `.postman/connections.yaml` (record 134): `data` holds its `name`, `label`
    /// and `url`. The page reads and writes it through the `sql-connection-*` calls, not as a node.
    Connection,
}

impl From<CatalogNodeKind> for DocumentKind {
    fn from(kind: CatalogNodeKind) -> Self {
        match kind {
            CatalogNodeKind::Collection => Self::Collection,
            CatalogNodeKind::Folder | CatalogNodeKind::FlowFolder => Self::Folder,
            CatalogNodeKind::Request => Self::Request,
            CatalogNodeKind::Flow => Self::Flow,
        }
    }
}

/// A change to the workspace's files the engine makes on the window's behalf.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum MutateOp {
    CreateRequest {
        parent_id: String,
        name: String,
        kind: RequestKind,
        #[serde(default, skip_serializing_if = "Option::is_none", with = "optional")]
        order: Option<f64>,
    },
    CreateFolder {
        parent_id: String,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none", with = "optional")]
        order: Option<f64>,
    },
    CreateCollection {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none", with = "optional")]
        order: Option<f64>,
    },
    /// `personal` keeps the file in the user's config directory, outside the checkout.
    CreateEnvironment {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        personal: Option<bool>,
    },
    /// An empty flow in `postman/flows`, or in the folder of flows `parent_id` names, in the
    /// shape Postman writes one.
    CreateFlow {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent_id: Option<String>,
    },
    DuplicateEnvironment {
        target_id: String,
        name: String,
        personal: bool,
    },
    Duplicate {
        target_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none", with = "optional")]
        order: Option<f64>,
    },
    Rename {
        target_id: String,
        name: String,
    },
    Move {
        target_id: String,
        parent_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none", with = "optional")]
        order: Option<f64>,
    },
    Delete {
        target_id: String,
    },
    /// Writes the plan `plan-import` answered; `name` only when the user changed it.
    ImportRequest {
        parent_id: String,
        plan: Box<ImportPlan>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// New `order:` values, written in one pass; a BTreeMap so the JSON is stable.
    Reorder {
        #[serde(with = "orders")]
        order_by_id: BTreeMap<String, f64>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MutateResult {
    pub node_id: Option<String>,
    pub revision: u64,
    /// Every flow and folder of flows whose id the change gave a new one, so tabs follow them
    /// (decision 116).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub moved: Vec<Moved>,
}

/// A node's id before and after a rename or a move.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Moved {
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineError {
    pub message: String,
    pub details: Vec<String>,
    pub exit_code: i32,
}

/// A tab as the session file stores it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionTab {
    pub node_id: String,
    pub sub_tab: Option<String>,
}

mod orders {
    use serde::ser::SerializeMap;
    use serde::{Deserialize, Deserializer, Serializer};
    use std::collections::BTreeMap;

    struct Number(f64);

    impl serde::Serialize for Number {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            super::number(&self.0, serializer)
        }
    }

    pub fn serialize<S: Serializer>(value: &BTreeMap<String, f64>, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(value.len()))?;
        for (id, order) in value {
            map.serialize_entry(id, &Number(*order))?;
        }
        map.end()
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<BTreeMap<String, f64>, D::Error> {
        BTreeMap::deserialize(deserializer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUN_EVENTS: &str = include_str!("../fixtures/run-events.jsonl");
    const DOCUMENTS: [&str; 2] = [
        include_str!("../fixtures/ws.documents.jsonl"),
        include_str!("../fixtures/http-ws.documents.jsonl"),
    ];
    const FIXTURES: [&str; 3] = [
        include_str!("../fixtures/ws.catalog.json"),
        include_str!("../fixtures/http-ws.catalog.json"),
        include_str!("../fixtures/big.catalog.json"),
    ];

    #[test]
    fn given_build_catalog_output_when_round_tripped_then_bytes_are_identical() {
        for text in FIXTURES {
            let catalog: Catalog = serde_json::from_str(text).unwrap();
            assert_eq!(serde_json::to_string(&catalog).unwrap(), text.trim_end());
        }
    }

    #[test]
    fn given_the_fixture_workspace_when_read_then_optional_fields_land() {
        let catalog: Catalog = serde_json::from_str(FIXTURES[0]).unwrap();
        let legacy = catalog.nodes.iter().find(|node| node.name == "Legacy Http").unwrap();
        assert_eq!(legacy.protocol, Some(CatalogProtocol::Unsupported));
        assert_eq!(legacy.label, None);
        assert_eq!(catalog.nodes[0].order, ORDER_ABSENT);
        assert_eq!(catalog.nodes[0].parent_id, None);
        let http: Catalog = serde_json::from_str(FIXTURES[1]).unwrap();
        assert!(http.nodes.iter().any(|node| node.auth.as_deref() == Some("bearer")));
    }

    #[test]
    fn given_mutations_when_serialized_then_they_match_the_typescript_shape() {
        let reorder = MutateOp::Reorder {
            order_by_id: BTreeMap::from([("a".to_owned(), 1500.0), ("b".to_owned(), 2.5)]),
        };
        assert_eq!(
            serde_json::to_string(&reorder).unwrap(),
            r#"{"op":"reorder","orderById":{"a":1500,"b":2.5}}"#
        );
        let moved = MutateOp::Move {
            target_id: "x".to_owned(),
            parent_id: "y".to_owned(),
            order: None,
        };
        assert_eq!(
            serde_json::to_string(&moved).unwrap(),
            r#"{"op":"move","targetId":"x","parentId":"y"}"#
        );
        let created = MutateOp::CreateRequest {
            parent_id: "p".to_owned(),
            name: "New".to_owned(),
            kind: RequestKind::GrpcRequest,
            order: Some(3000.0),
        };
        let text = serde_json::to_string(&created).unwrap();
        assert_eq!(
            text,
            r#"{"op":"create-request","parentId":"p","name":"New","kind":"grpc-request","order":3000}"#
        );
        assert_eq!(serde_json::from_str::<MutateOp>(&text).unwrap(), created);
    }

    #[test]
    fn given_dynamic_variables_call_when_serialised_then_it_has_the_wire_shape() {
        let text = serde_json::to_string(&EngineCall::DynamicVariables).unwrap();
        assert_eq!(text, r#"{"kind":"dynamic-variables"}"#);
        assert_eq!(
            serde_json::from_str::<EngineCall>(&text).unwrap(),
            EngineCall::DynamicVariables
        );
    }

    #[test]
    fn given_a_message_shape_call_when_serialised_then_it_has_the_wire_shape() {
        let call = EngineCall::MessageShape {
            node_id: "payment/Echo".to_owned(),
            draft: None,
            environment: None,
        };
        let text = serde_json::to_string(&call).unwrap();
        assert_eq!(text, r#"{"kind":"message-shape","nodeId":"payment/Echo"}"#);
        assert_eq!(serde_json::from_str::<EngineCall>(&text).unwrap(), call);
    }

    #[test]
    fn given_a_reflect_methods_call_when_serialised_then_it_has_the_wire_shape() {
        let mut args = RunArgs::new("payment/Echo");
        args.environment = Some(Some("dev".to_owned()));
        let call = EngineCall::ReflectMethods { args, fresh: true };
        let text = serde_json::to_string(&call).unwrap();
        assert_eq!(
            text,
            r#"{"kind":"reflect-methods","args":{"nodeId":"payment/Echo","environment":"dev"},"fresh":true}"#
        );
        assert_eq!(serde_json::from_str::<EngineCall>(&text).unwrap(), call);
        let cached = r#"{"kind":"reflect-methods","args":{"nodeId":"payment/Echo"}}"#;
        assert_eq!(
            serde_json::from_str::<EngineCall>(cached).unwrap(),
            EngineCall::ReflectMethods {
                args: RunArgs::new("payment/Echo"),
                fresh: false
            }
        );
    }

    #[test]
    fn given_reflected_choices_when_serialised_then_the_reflection_rides_with_them() {
        let choices = MethodChoices {
            methods: Vec::new(),
            warnings: Vec::new(),
            protos: Vec::new(),
            reflection: Some(ReflectionSource {
                authority: "127.0.0.1:50051".to_owned(),
                failure: Some(SchemaFailure {
                    message: "server reflection failed: 12 UNIMPLEMENTED".to_owned(),
                    details: vec!["the server may not serve reflection; declare a .proto instead".to_owned()],
                    location: None,
                    suggestion: None,
                }),
            }),
        };
        let text = serde_json::to_string(&choices).unwrap();
        assert_eq!(
            text,
            r#"{"methods":[],"warnings":[],"reflection":{"authority":"127.0.0.1:50051","failure":{"message":"server reflection failed: 12 UNIMPLEMENTED","details":["the server may not serve reflection; declare a .proto instead"]}}}"#
        );
        assert_eq!(serde_json::from_str::<MethodChoices>(&text).unwrap(), choices);
        let declared = r#"{"methods":[],"warnings":[]}"#;
        assert_eq!(
            serde_json::from_str::<MethodChoices>(declared).unwrap().reflection,
            None
        );
    }

    #[test]
    fn given_check_text_when_serialized_then_it_has_the_wire_shape() {
        let call = EngineCall::CheckText {
            check: TextKind::HttpJsonBody,
            text: "{}".to_owned(),
        };
        let text = serde_json::to_string(&call).unwrap();
        assert_eq!(text, r#"{"kind":"check-text","check":"http-json-body","text":"{}"}"#);
        assert_eq!(serde_json::from_str::<EngineCall>(&text).unwrap(), call);
        let problem = TextProblem {
            severity: ProblemSeverity::Warning,
            message: "m".to_owned(),
            remedy: "r".to_owned(),
            from: 1,
            to: 2,
        };
        let text = serde_json::to_string(&problem).unwrap();
        assert_eq!(
            text,
            r#"{"severity":"warning","message":"m","remedy":"r","from":1,"to":2}"#
        );
        assert_eq!(serde_json::from_str::<TextProblem>(&text).unwrap(), problem);
    }

    #[test]
    fn given_a_field_shape_when_serialised_then_empty_parts_are_left_out() {
        let field = FieldShape {
            key: "mode".to_owned(),
            kind: FieldKind::Enum,
            repeated: false,
            map: false,
            message: None,
            values: vec!["SUCCEED".to_owned()],
            oneof: None,
        };
        let text = serde_json::to_string(&field).unwrap();
        assert_eq!(
            text,
            r#"{"key":"mode","kind":"enum","repeated":false,"map":false,"values":["SUCCEED"]}"#
        );
        assert_eq!(serde_json::from_str::<FieldShape>(&text).unwrap(), field);
    }

    #[test]
    fn given_git_status_when_read_then_statuses_parse() {
        let text = r#"{"repository":true,"branch":"main","files":{"a.request.yaml":"modified","b":"untracked"}}"#;
        let status: GitStatus = serde_json::from_str(text).unwrap();
        assert_eq!(status.files["a.request.yaml"], GitFileStatus::Modified);
        assert_eq!(serde_json::to_string(&status).unwrap(), text);
    }

    #[test]
    fn given_real_run_pushes_when_round_tripped_then_bytes_are_identical() {
        let mut kinds = std::collections::BTreeSet::new();
        for line in RUN_EVENTS.lines() {
            let push: EnginePush = serde_json::from_str(line).unwrap();
            if let EnginePush::RunEvent { event } = &push {
                kinds.insert(
                    serde_json::to_value(event).unwrap()["type"]
                        .as_str()
                        .unwrap()
                        .to_owned(),
                );
            }
            assert_eq!(serde_json::to_string(&push).unwrap(), line);
        }
        // Every event a single request can raise, from a real HTTP run, a gRPC call nobody
        // answers, a build failure and an event stream.
        for kind in [
            "run-start",
            "request-start",
            "request-sent",
            "response-head",
            "response-frames",
            "stream-end",
            "response-body",
            "response-failure",
            "console",
            "test",
            "side-request",
            "request-end",
            "run-end",
        ] {
            assert!(kinds.contains(kind), "{kind} missing from the fixture");
        }
    }

    #[test]
    fn given_read_node_answers_when_round_tripped_then_bytes_are_identical() {
        for text in DOCUMENTS {
            for line in text.lines() {
                let document: NodeDocument = serde_json::from_str(line).unwrap();
                assert_eq!(document.kind, DocumentKind::Request);
                assert_eq!(serde_json::to_string(&document).unwrap(), line);
            }
        }
    }

    #[test]
    fn given_engine_requests_when_serialized_then_they_match_the_typescript_shape() {
        let read = EngineRequest {
            id: 7,
            call: EngineCall::ReadNode {
                node_id: "a".to_owned(),
            },
        };
        assert_eq!(
            serde_json::to_string(&read).unwrap(),
            r#"{"id":7,"kind":"read-node","nodeId":"a"}"#
        );
        let write = EngineRequest {
            id: 8,
            call: EngineCall::WriteNode {
                node_id: "a".to_owned(),
                edits: vec![
                    FieldEdit {
                        path: vec!["headers".into(), 0.into(), "value".into()],
                        value: Some(serde_json::json!("x")),
                    },
                    FieldEdit {
                        path: vec!["auth".into()],
                        value: None,
                    },
                    FieldEdit {
                        path: vec!["body".into()],
                        value: Some(serde_json::Value::Null),
                    },
                ],
            },
        };
        let text = serde_json::to_string(&write).unwrap();
        assert_eq!(
            text,
            r#"{"id":8,"kind":"write-node","nodeId":"a","edits":[{"path":["headers",0,"value"],"value":"x"},{"path":["auth"]},{"path":["body"],"value":null}]}"#
        );
        assert_eq!(serde_json::from_str::<EngineRequest>(&text).unwrap(), write);
        let window = EngineRequest {
            id: 9,
            call: EngineCall::BodyWindow {
                handle: "body-1".to_owned(),
                offset: 65536,
                length: None,
            },
        };
        assert_eq!(
            serde_json::to_string(&window).unwrap(),
            r#"{"id":9,"kind":"body-window","handle":"body-1","offset":65536}"#
        );
        let mut args = RunArgs::new("n");
        assert_eq!(serde_json::to_string(&args).unwrap(), r#"{"nodeId":"n"}"#);
        args.environment = Some(None);
        let text = serde_json::to_string(&args).unwrap();
        assert_eq!(text, r#"{"nodeId":"n","environment":null}"#);
        assert_eq!(serde_json::from_str::<RunArgs>(&text).unwrap(), args);
        args.environment = Some(Some("QC".to_owned()));
        assert_eq!(
            serde_json::to_string(&args).unwrap(),
            r#"{"nodeId":"n","environment":"QC"}"#
        );
    }

    #[test]
    fn given_engine_answers_when_read_then_ok_and_errors_are_told_apart() {
        let ok = r#"{"id":3,"ok":true,"data":{"text":"ab","offset":0,"nextOffset":2,"byteLength":2,"eof":true}}"#;
        let answer: EngineResponse = serde_json::from_str(ok).unwrap();
        assert_eq!(serde_json::to_string(&answer).unwrap(), ok);
        let window: BodyWindow = answer.into_result().unwrap();
        assert!(window.eof);
        let failed = r#"{"id":4,"ok":false,"error":{"message":"gone","details":["d"],"exitCode":1}}"#;
        let answer: EngineResponse = serde_json::from_str(failed).unwrap();
        assert_eq!(serde_json::to_string(&answer).unwrap(), failed);
        assert_eq!(answer.into_result::<BodyWindow>().unwrap_err().message, "gone");
        assert!(
            serde_json::from_str::<EngineResponse>(
                r#"{"id":4,"ok":true,"error":{"message":"x","details":[],"exitCode":1}}"#
            )
            .is_err()
        );
    }

    #[test]
    fn given_an_open_stream_when_a_message_is_sent_or_the_stream_closed_then_the_calls_name_the_run() {
        let send = EngineCall::StreamSend {
            run_id: "run-3".to_owned(),
            message: "{}".to_owned(),
        };
        assert_eq!(
            serde_json::to_string(&send).unwrap(),
            r#"{"kind":"stream-send","runId":"run-3","message":"{}"}"#
        );
        let close = EngineCall::StreamClose {
            run_id: "run-3".to_owned(),
        };
        assert_eq!(
            serde_json::to_string(&close).unwrap(),
            r#"{"kind":"stream-close","runId":"run-3"}"#
        );
        let mut args = RunArgs::new("a");
        assert_eq!(serde_json::to_string(&args).unwrap(), r#"{"nodeId":"a"}"#);
        args.interactive = true;
        assert_eq!(
            serde_json::to_string(&args).unwrap(),
            r#"{"nodeId":"a","interactive":true}"#
        );
    }

    #[test]
    fn given_a_schema_description_when_round_tripped_then_absent_parts_stay_out() {
        let call = EngineRequest {
            id: 5,
            call: EngineCall::DescribeSchema {
                node_id: "a".to_owned(),
                draft: None,
                proto: Some("/w/echo.proto".to_owned()),
            },
        };
        assert_eq!(
            serde_json::to_string(&call).unwrap(),
            r#"{"id":5,"kind":"describe-schema","nodeId":"a","proto":"/w/echo.proto"}"#
        );
        let broken = SchemaDescription {
            health: SchemaHealth::Broken,
            location: Some("../echo.proto".to_owned()),
            file: Some("/w/echo.proto".to_owned()),
            label: Some("echo.proto".to_owned()),
            declared: true,
            fallback: false,
            methods: Vec::new(),
            request_streams: Vec::new(),
            failure: Some(SchemaFailure {
                message: "failed to load /w/echo.proto: 4:9: expected a name".to_owned(),
                details: Vec::new(),
                location: Some(FailureLocation {
                    file: "/w/echo.proto".to_owned(),
                    line: Some(4),
                    column: Some(9),
                    excerpt: None,
                }),
                suggestion: None,
            }),
        };
        let text = serde_json::to_string(&broken).unwrap();
        assert_eq!(
            text,
            r#"{"health":"broken","location":"../echo.proto","file":"/w/echo.proto","label":"echo.proto","declared":true,"methods":[],"failure":{"message":"failed to load /w/echo.proto: 4:9: expected a name","details":[],"location":{"file":"/w/echo.proto","line":4,"column":9}}}"#
        );
        assert_eq!(serde_json::from_str::<SchemaDescription>(&text).unwrap(), broken);
        let none: SchemaDescription = serde_json::from_str(r#"{"health":"none","methods":[]}"#).unwrap();
        assert_eq!(none.health, SchemaHealth::None);
        assert!(!none.declared && none.file.is_none());
    }

    #[test]
    fn given_environment_mutations_when_serialized_then_they_match_the_typescript_shape() {
        let created = MutateOp::CreateEnvironment {
            name: "QC".to_owned(),
            personal: Some(true),
        };
        assert_eq!(
            serde_json::to_string(&created).unwrap(),
            r#"{"op":"create-environment","name":"QC","personal":true}"#
        );
        let copied = MutateOp::DuplicateEnvironment {
            target_id: "e".to_owned(),
            name: "QC 2".to_owned(),
            personal: false,
        };
        assert_eq!(
            serde_json::to_string(&copied).unwrap(),
            r#"{"op":"duplicate-environment","targetId":"e","name":"QC 2","personal":false}"#
        );
    }
}
