//! The mock server as the window sees it (record 122): what the user chose, what the workspace's
//! engine host made of it, the routes it answers with, and the calls it received. The host owns
//! the listener; the window starts it, stops it and reads it through `EngineCall::Mock*`, and
//! follows it through the `mock-state` and `mock-calls` pushes.

use serde::{Deserialize, Serialize};

pub use preman_mock::{
    AmbiguousCandidate, AnswerKind, BodyEncoding, CapturedCall, CapturedHeader, CapturedResponse, MockLogRecord,
    ScriptAnswer, ScriptEnd, ScriptNote,
};

/// The address the listener binds when the user has not chosen: this machine only.
pub const MOCK_DEFAULT_HOST: &str = "127.0.0.1";
/// The most of one body a call's detail carries to the window; the rest stays with the host
/// (record 013's preview).
pub const MOCK_PREVIEW_BYTES: usize = 256 * 1024;
/// The calls the host keeps for the window, and the most the window holds (decision 17).
pub const MOCK_CALLS_KEPT: usize = 1000;
/// The journal tests read, under the listener's address.
pub const MOCK_JOURNAL_PATH: &str = "/__preman/calls";

/// What the user chose for one workspace's listener; the shell remembers it in `state.json`
/// (decision 15), never in a workspace file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MockSettings {
    /// `None`: the OS picks a free port.
    pub port: Option<u16>,
    pub host: String,
    /// The environment the routes' variables resolve from; `None` is no environment.
    pub environment: Option<String>,
    /// Added before every answer the routes decide.
    pub delay_ms: u64,
    /// The status calls no example matches get instead of preman's `404`.
    pub unmatched_status: Option<u16>,
}

impl Default for MockSettings {
    fn default() -> Self {
        MockSettings {
            port: None,
            host: MOCK_DEFAULT_HOST.to_owned(),
            environment: None,
            delay_ms: 0,
            unmatched_status: None,
        }
    }
}

/// What Save as example keeps as the new example's answer (record 122).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "source", rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum ExampleSource {
    /// A call of the latest session: its request, and what an example answered it with, else a
    /// bare answer. `status` replaces the answer's status.
    MockCall {
        call_id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        status: Option<u16>,
    },
    /// A sent request's response: the request file's own request part, and this answer, its
    /// body read whole from the host's store under `body`.
    Response {
        status: u16,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        status_text: Option<String>,
        #[serde(default)]
        headers: Vec<(String, String)>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<String>,
    },
}

/// The example Save as example wrote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedExample {
    /// Its file, from the workspace root.
    pub file: String,
    pub name: String,
    /// The request it belongs to, as the tree names it (`admin/Login`).
    pub request: String,
}

/// Whether the listener is answering.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum MockState {
    #[default]
    Stopped,
    Listening {
        /// `127.0.0.1:53412`, without a scheme.
        address: String,
        /// One listener start; the calls' numbers count up from 1 within it.
        session: String,
        routes: usize,
        conflicts: usize,
        /// The remembered port, when it was busy and the OS picked another (decision 12).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        moved_from: Option<u16>,
    },
    Failed {
        message: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        details: Vec<String>,
        /// The port the user typed, when something else holds it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        busy_port: Option<u16>,
    },
}

impl MockState {
    pub fn address(&self) -> Option<&str> {
        match self {
            MockState::Listening { address, .. } => Some(address),
            _ => None,
        }
    }
}

/// `EngineCall::MockStatus`'s answer: the state and the calls of the latest session, oldest
/// first, their bodies left out.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MockStatus {
    pub state: MockState,
    pub calls: Vec<CapturedCall>,
}

/// `EngineCall::MockRoutes`'s answer: what `preman mock routes --json` prints, and how many of
/// the requests have no example.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MockRouteTable {
    pub routes: Vec<MockRoute>,
    pub conflicts: Vec<MockConflict>,
    pub warnings: Vec<MockWarning>,
    /// HTTP requests with no saved example: they add no route.
    #[serde(default)]
    pub without_examples: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MockRoute {
    pub method: String,
    /// The pattern as written, query included: `/users/{{id}}?tab=main`.
    pub path: String,
    /// The request's label.
    pub request: String,
    pub request_file: String,
    /// In the order they answer: the first is the default, the rest answer by name or code.
    pub examples: Vec<MockRouteExample>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MockRouteExample {
    pub name: String,
    pub status: u16,
    pub file: String,
}

/// Routes of different requests that answer the same calls; those calls get preman's `500`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MockConflict {
    pub method: String,
    pub path: String,
    pub candidates: Vec<AmbiguousCandidate>,
}

/// An example the table skipped, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MockWarning {
    pub file: String,
    pub message: String,
}

/// What the user chose for one code mock (record 126); the shell remembers it in `state.json`,
/// never in the mock's `config.yaml`, which Postman owns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CodeMockSettings {
    /// `None`: the manifest's `port`, else the first free one from 4500.
    pub port: Option<u16>,
    pub host: String,
    /// The environment `pm.environment` starts from; `None` is no environment.
    pub environment: Option<String>,
    /// The scenario calls without `x-mock-scenario` get; `None` is the manifest's default.
    pub scenario: Option<String>,
}

impl Default for CodeMockSettings {
    fn default() -> Self {
        CodeMockSettings {
            port: None,
            host: MOCK_DEFAULT_HOST.to_owned(),
            environment: None,
            scenario: None,
        }
    }
}

/// Whether a code mock is answering.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum CodeMockState {
    #[default]
    Stopped,
    Listening {
        address: String,
        session: String,
        /// The scenario calls without `x-mock-scenario` get.
        scenario: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        moved_from: Option<u16>,
    },
    Failed {
        message: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        details: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        busy_port: Option<u16>,
    },
}

impl CodeMockState {
    pub fn address(&self) -> Option<&str> {
        match self {
            CodeMockState::Listening { address, .. } => Some(address),
            _ => None,
        }
    }
}

/// A code mock as the window lists it: what its folder says and whether it runs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeMock {
    /// What the calls about it name it by: the manifest's `id`, else its folder.
    pub key: String,
    /// The slug, else the folder's name.
    pub name: String,
    /// The manifest's `name`.
    pub title: String,
    /// From the workspace root.
    pub folder: String,
    /// The default scenario's script, from the workspace root.
    pub file: String,
    pub scenarios: Vec<CodeMockScenario>,
    pub endpoints: Vec<CodeMockEndpoint>,
    /// Why preman cannot run it: `require("fs") at postman/mocks/x/default.js:2`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs_node: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(default)]
    pub enable_session: bool,
    /// Under `postman/.dependencies/mocks`: read-only.
    #[serde(default)]
    pub dependency: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    #[serde(default)]
    pub state: CodeMockState,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeMockScenario {
    pub name: String,
    pub file: String,
    #[serde(default)]
    pub default: bool,
    /// Its script is not there.
    #[serde(default)]
    pub missing: bool,
    /// Its conditions as words: `latency 300 ms`, `error 503`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conditions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeMockEndpoint {
    pub method: String,
    pub path: String,
    pub line: u32,
}

/// `EngineCall::CodeMocks`'s answer and the `code-mocks` push.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeMockList {
    pub mocks: Vec<CodeMock>,
    /// Folders under `postman/mocks` preman could not read, and why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<MockWarning>,
}

/// `EngineCall::CodeMockStatus`'s answer: the state, the latest session's calls without bodies,
/// and the lines written outside a call.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeMockStatus {
    pub state: CodeMockState,
    pub calls: Vec<CapturedCall>,
    pub logs: Vec<MockLogRecord>,
}

/// One `pm.state` value as kept: the shell reads them from history and hands them to the host
/// when the mock starts, and the window lists them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MockStateValue {
    pub session: String,
    pub key: String,
    /// The value as JSON text.
    pub value: String,
    pub size: u64,
    /// Unix milliseconds.
    pub changed_at: u64,
    /// `POST /cart/items`: the call that wrote it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caused_by: Option<String>,
}

/// A change to a running mock's `pm.state`, for the shell to keep in history and the window to
/// show: a set has `key` and `value`, a delete only `key`, a cleared session neither.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MockStateChange {
    pub session: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    pub at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caused_by: Option<String>,
}

/// A code mock's script, read or written whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeMockSource {
    /// From the workspace root.
    pub file: String,
    pub text: String,
}

/// A call as the window lists it: everything but the bodies, which it reads one call at a time.
pub fn mock_summary(mut call: CapturedCall) -> CapturedCall {
    call.body = String::new();
    call.response = None;
    call
}

/// A call's detail as the window reads it: bodies past [`MOCK_PREVIEW_BYTES`] cut there and marked
/// clipped.
pub fn mock_preview(mut call: CapturedCall) -> CapturedCall {
    if call.body.len() > MOCK_PREVIEW_BYTES {
        call.body.truncate(floor_char_boundary(&call.body, MOCK_PREVIEW_BYTES));
        call.clipped = true;
    }
    if let Some(response) = call.response.as_mut()
        && response.body.len() > MOCK_PREVIEW_BYTES
    {
        response
            .body
            .truncate(floor_char_boundary(&response.body, MOCK_PREVIEW_BYTES));
        response.clipped = true;
    }
    call
}

fn floor_char_boundary(text: &str, at: usize) -> usize {
    (0..=at).rev().find(|index| text.is_char_boundary(*index)).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_stored_settings_missing_keys_when_read_then_defaults_fill_them() {
        let settings: MockSettings = serde_json::from_str(r#"{"port":4010}"#).unwrap();
        assert_eq!(
            settings,
            MockSettings {
                port: Some(4010),
                ..MockSettings::default()
            }
        );
    }

    #[test]
    fn given_each_state_when_written_then_it_is_tagged_and_absent_parts_left_out() {
        let listening = MockState::Listening {
            address: "127.0.0.1:4010".into(),
            session: "mock-1".into(),
            routes: 5,
            conflicts: 1,
            moved_from: None,
        };
        assert_eq!(
            serde_json::to_string(&listening).unwrap(),
            r#"{"state":"listening","address":"127.0.0.1:4010","session":"mock-1","routes":5,"conflicts":1}"#
        );
        let failed = MockState::Failed {
            message: "port 4010 is in use".into(),
            details: Vec::new(),
            busy_port: Some(4010),
        };
        assert_eq!(
            serde_json::to_string(&failed).unwrap(),
            r#"{"state":"failed","message":"port 4010 is in use","busyPort":4010}"#
        );
        assert_eq!(
            serde_json::to_string(&MockState::Stopped).unwrap(),
            r#"{"state":"stopped"}"#
        );
        for state in [listening, failed, MockState::Stopped] {
            let back: MockState = serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
            assert_eq!(back, state);
        }
    }

    #[test]
    fn given_mock_calls_and_pushes_when_serialized_then_they_are_kebab_tagged_and_camel_cased() {
        use crate::{EngineCall, EnginePush};

        let start = EngineCall::MockStart {
            settings: MockSettings {
                port: Some(4010),
                ..MockSettings::default()
            },
            remembered: true,
        };
        let text = serde_json::to_string(&start).unwrap();
        assert_eq!(
            text,
            r#"{"kind":"mock-start","settings":{"port":4010,"host":"127.0.0.1","environment":null,"delayMs":0,"unmatchedStatus":null},"remembered":true}"#
        );
        assert_eq!(serde_json::from_str::<EngineCall>(&text).unwrap(), start);
        assert_eq!(
            serde_json::to_string(&EngineCall::MockCall { call_id: 7 }).unwrap(),
            r#"{"kind":"mock-call","callId":7}"#
        );
        // The request's own id sits beside the call's fields, so no call may name one `id`.
        let request = crate::EngineRequest {
            id: 3,
            call: EngineCall::MockCall { call_id: 7 },
        };
        let text = serde_json::to_string(&request).unwrap();
        assert_eq!(serde_json::from_str::<crate::EngineRequest>(&text).unwrap(), request);
        assert_eq!(
            serde_json::to_string(&EngineCall::MockRoutes { environment: None }).unwrap(),
            r#"{"kind":"mock-routes"}"#
        );
        let save = crate::EngineRequest {
            id: 4,
            call: EngineCall::SaveExample {
                node_id: "postman/collections/admin/Login.request.yaml".into(),
                name: "Created".into(),
                from: ExampleSource::MockCall {
                    call_id: 7,
                    status: Some(201),
                },
            },
        };
        let text = serde_json::to_string(&save).unwrap();
        assert_eq!(
            text,
            r#"{"id":4,"kind":"save-example","nodeId":"postman/collections/admin/Login.request.yaml","name":"Created","from":{"source":"mock-call","callId":7,"status":201}}"#
        );
        assert_eq!(serde_json::from_str::<crate::EngineRequest>(&text).unwrap(), save);
        let response = ExampleSource::Response {
            status: 200,
            status_text: None,
            headers: vec![("content-type".into(), "application/json".into())],
            body: Some("body-1".into()),
        };
        assert_eq!(
            serde_json::to_string(&response).unwrap(),
            r#"{"source":"response","status":200,"headers":[["content-type","application/json"]],"body":"body-1"}"#
        );

        let calls = EnginePush::MockCalls {
            session: "mock-1".into(),
            calls: vec![CapturedCall {
                id: 1,
                at: 2,
                method: "POST".into(),
                path: "/login".into(),
                query: String::new(),
                headers: Vec::new(),
                body: String::new(),
                body_encoding: BodyEncoding::Text,
                body_size: 0,
                clipped: false,
                remote: "127.0.0.1:1".into(),
                answer: AnswerKind::NoMatch,
                status: 404,
                duration_ms: 0,
                response: None,
            }],
        };
        let text = serde_json::to_string(&calls).unwrap();
        assert!(
            text.starts_with(r#"{"push":"mock-calls","session":"mock-1","calls":[{"id":1,"#),
            "{text}"
        );
        assert_eq!(serde_json::from_str::<EnginePush>(&text).unwrap(), calls);
        assert_eq!(
            serde_json::to_string(&EnginePush::MockState {
                state: MockState::Stopped
            })
            .unwrap(),
            r#"{"push":"mock-state","state":{"state":"stopped"}}"#
        );
    }

    #[test]
    fn given_a_body_past_the_preview_when_previewed_then_cut_on_a_char_and_clipped() {
        let call = CapturedCall {
            id: 1,
            at: 0,
            method: "POST".into(),
            path: "/".into(),
            query: String::new(),
            headers: Vec::new(),
            body: format!("{}é", "a".repeat(MOCK_PREVIEW_BYTES - 1)),
            body_encoding: BodyEncoding::Text,
            body_size: MOCK_PREVIEW_BYTES as u64 + 1,
            clipped: false,
            remote: String::new(),
            answer: AnswerKind::NoMatch,
            status: 404,
            duration_ms: 0,
            response: None,
        };
        let preview = mock_preview(call.clone());
        assert_eq!(preview.body.len(), MOCK_PREVIEW_BYTES - 1);
        assert!(preview.clipped);
        assert_eq!(mock_summary(call).body, "");
    }

    #[test]
    fn given_code_mock_calls_and_pushes_when_serialized_then_they_name_the_mock_and_skip_what_is_empty() {
        use crate::{EngineCall, EnginePush};

        let start = crate::EngineRequest {
            id: 5,
            call: EngineCall::CodeMockStart {
                mock: "0b6f2a8e".into(),
                settings: CodeMockSettings {
                    scenario: Some("slow".into()),
                    ..CodeMockSettings::default()
                },
                remembered: false,
                kept: Vec::new(),
            },
        };
        let text = serde_json::to_string(&start).unwrap();
        assert_eq!(
            text,
            r#"{"id":5,"kind":"code-mock-start","mock":"0b6f2a8e","settings":{"port":null,"host":"127.0.0.1","environment":null,"scenario":"slow"}}"#
        );
        assert_eq!(serde_json::from_str::<crate::EngineRequest>(&text).unwrap(), start);
        assert_eq!(
            serde_json::to_string(&EngineCall::CodeMockStateRead {
                mock: "cart-api".into(),
                session: None
            })
            .unwrap(),
            r#"{"kind":"code-mock-state-read","mock":"cart-api"}"#
        );
        let listening = CodeMockState::Listening {
            address: "127.0.0.1:4500".into(),
            session: "code-mock-app-1".into(),
            scenario: "default".into(),
            moved_from: None,
        };
        assert_eq!(
            serde_json::to_string(&EnginePush::CodeMockState {
                mock: "cart-api".into(),
                state: listening,
            })
            .unwrap(),
            r#"{"push":"code-mock-state","mock":"cart-api","state":{"state":"listening","address":"127.0.0.1:4500","session":"code-mock-app-1","scenario":"default"}}"#
        );
        let changed = EnginePush::CodeMockStateChanged {
            mock: "cart-api".into(),
            change: MockStateChange {
                session: "shared".into(),
                key: Some("cart".into()),
                value: Some("[]".into()),
                at: 9,
                caused_by: None,
            },
        };
        let text = serde_json::to_string(&changed).unwrap();
        assert_eq!(
            text,
            r#"{"push":"code-mock-state-changed","mock":"cart-api","change":{"session":"shared","key":"cart","value":"[]","at":9}}"#
        );
        assert_eq!(serde_json::from_str::<EnginePush>(&text).unwrap(), changed);
    }

    #[test]
    fn given_the_cli_routes_document_when_read_then_the_table_parses() {
        let document = r#"{"routes":[{"method":"GET","path":"/profile","request":"admin/Side Login (http-request)",
            "requestFile":"postman/collections/admin/Side Login.request.yaml",
            "examples":[{"name":"Side","status":200,"file":"x.example.yaml"}]}],
            "conflicts":[{"method":"GET","path":"/profile","candidates":[{"request":"a","example":"b"}]}],
            "warnings":[{"file":"y.example.yaml","message":"the example's request has no URL"}]}"#;
        let table: MockRouteTable = serde_json::from_str(document).unwrap();
        assert_eq!(table.routes[0].examples[0].status, 200);
        assert_eq!(table.conflicts[0].candidates[0].example, "b");
        assert_eq!(table.without_examples, 0);
    }
}
