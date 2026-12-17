//! The mock server tools (record 122): an agent reads what the workspace's mock server received
//! and starts or stops it, the same engine calls the Mock server pane makes. Reading is in the Read
//! group; starting and stopping are in the Run group, so they are off when running is.
//!
//! The same tools reach a code mock under `postman/mocks` when `mock` names one (record 126), and
//! `read_mock_state` and `clear_mock_state` its `pm.state`. No tool writes a mock's script: an
//! agent edits those files as it edits any other.
//!
//! A captured call is the caller's data: an answer masks secret-looking headers as `read_history`
//! does, and the activity record keeps the tool, its outcome and how long it took, never a value.

use axum::http::request::Parts;
use preman_mock_js::SHARED_SESSION;
use preman_mock_js::scenario::SCENARIO_HEADER;
use protocol::EngineCall;
use protocol::history::{MASK, is_secret};
use protocol::mock::{
    BodyEncoding, CapturedCall, CapturedHeader, CodeMock, CodeMockList, CodeMockState, CodeMockStatus,
    MOCK_JOURNAL_PATH, MockStateValue, MockStatus,
};
use rmcp::handler::server::common::Extension;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::schemars::JsonSchema;
use rmcp::{ErrorData, tool, tool_router};
use serde::Deserialize;
use serde_json::{Value, json};

use super::runs::{BODY_TEXT_BYTES, clip};
use super::tools::{Called, Refusal, Server, engine, workspace};

pub(super) const MOCK_RUN_TOOLS: [&str; 3] = ["start_mock", "stop_mock", "clear_mock_state"];
const DEFAULT_CALLS_LIMIT: u64 = 50;
const MAX_CALLS_LIMIT: u64 = 1000;
/// A `pm.state` value an answer shows whole; a longer one is cut and says so.
const STATE_VALUE_SHOWN: usize = 4 * 1024;

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct MockWorkspace {
    /// The workspace's name or root. Defaults to the one open in the window.
    #[serde(default)]
    workspace: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct WhichMock {
    /// The workspace's name or root. Defaults to the one open in the window.
    #[serde(default)]
    workspace: Option<String>,
    /// A code mock under `postman/mocks`, by the name `list_mocks` gives. Absent, the example mock.
    #[serde(default)]
    mock: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct ListMockCalls {
    /// The workspace's name or root. Defaults to the one open in the window.
    #[serde(default)]
    workspace: Option<String>,
    /// A code mock under `postman/mocks`, by the name `list_mocks` gives. Absent, the example mock.
    #[serde(default)]
    mock: Option<String>,
    /// Only calls after this id, oldest first: what arrived since the last look.
    #[serde(default)]
    since: Option<u64>,
    /// At most this many calls; 50 when absent, 1000 at most.
    #[serde(default)]
    limit: Option<u64>,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct ReadMockCall {
    /// The workspace's name or root. Defaults to the one open in the window.
    #[serde(default)]
    workspace: Option<String>,
    /// A code mock under `postman/mocks`, by the name `list_mocks` gives. Absent, the example mock.
    #[serde(default)]
    mock: Option<String>,
    /// The call's id, as `list_mock_calls` gives it.
    id: u64,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct StartMock {
    /// The workspace's name or root. Defaults to the one open in the window.
    #[serde(default)]
    workspace: Option<String>,
    /// A code mock under `postman/mocks`, by the name `list_mocks` gives. Absent, the example mock.
    #[serde(default)]
    mock: Option<String>,
    /// The port to listen on. Absent, the one it listened on last (a code mock: its manifest's,
    /// else the first free one from 4500), else one the system picks.
    #[serde(default)]
    port: Option<u16>,
    /// The environment whose variables resolve the examples' URLs, or a code mock's
    /// `pm.environment` starts from. Defaults to the window's.
    #[serde(default)]
    environment: Option<String>,
    /// A code mock's scenario for calls without the `x-mock-scenario` header. Absent, the one
    /// last chosen, else the manifest's default.
    #[serde(default)]
    scenario: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct ReadMockState {
    /// The workspace's name or root. Defaults to the one open in the window.
    #[serde(default)]
    workspace: Option<String>,
    /// The code mock, by the name `list_mocks` gives.
    mock: String,
    /// One session's values, `shared` being calls without `x-mock-session`. Absent, every session.
    #[serde(default)]
    session: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct ClearMockState {
    /// The workspace's name or root. Defaults to the one open in the window.
    #[serde(default)]
    workspace: Option<String>,
    /// The code mock, by the name `list_mocks` gives.
    mock: String,
    /// The session to clear; with `key`, `shared` when absent. Without both, every session.
    #[serde(default)]
    session: Option<String>,
    /// Delete only this key.
    #[serde(default)]
    key: Option<String>,
}

#[tool_router(router = mock_router, vis = "pub(super)")]
impl Server {
    #[tool(
        name = "mock_status",
        description = "Whether the workspace's mock server listens, its address, the journal tests read calls from, its route and conflict counts, and how many calls it has received; `codeMocks` lists the code mocks under postman/mocks with their state and address.",
        annotations(read_only_hint = true)
    )]
    async fn mock_status(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<MockWorkspace>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), None);
        self.serve("mock_status", called, move |shared| {
            let root = workspace(shared, args.workspace.as_deref())?;
            let mut answer = described(&status(shared, &root)?);
            let listed = code_mocks(shared, &root)?;
            answer["codeMocks"] = Value::Array(
                listed
                    .mocks
                    .iter()
                    .map(|mock| {
                        let mut row = code_state(&mock.state);
                        row["mock"] = json!(mock.name);
                        row
                    })
                    .collect(),
            );
            Ok(answer)
        })
        .await
    }

    #[tool(
        name = "list_mocks",
        description = "The workspace's mocks: the example mock, which answers with the requests' saved examples, and each code mock under postman/mocks (Postman's Mocks): its name, scenarios with their conditions, the endpoints its `// @endpoint` comments list, whether it listens and where, and why preman cannot run it when it needs Node.",
        annotations(read_only_hint = true)
    )]
    async fn list_mocks(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<MockWorkspace>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), None);
        self.serve("list_mocks", called, move |shared| {
            let root = workspace(shared, args.workspace.as_deref())?;
            let example = described(&status(shared, &root)?);
            let listed = code_mocks(shared, &root)?;
            Ok(json!({
                "example": example,
                "codeMocks": listed.mocks.iter().map(code_mock_row).collect::<Vec<_>>(),
                "problems": listed.problems,
            }))
        })
        .await
    }

    #[tool(
        name = "list_mock_calls",
        description = "The calls a mock received since it last started, oldest first: each one's id, time, method, path, status and what answered it (the example, or the code mock's scenario). `read_mock_call` reads one whole. Name `mock` for a code mock; without it, the example mock.",
        annotations(read_only_hint = true)
    )]
    async fn list_mock_calls(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<ListMockCalls>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), args.mock.clone());
        self.serve("list_mock_calls", called, move |shared| {
            let root = workspace(shared, args.workspace.as_deref())?;
            let calls = match args.mock.as_deref() {
                Some(named) => {
                    let mock = code_mock(shared, &root, named)?.key;
                    code_status(shared, &root, &mock)?.calls
                }
                None => status(shared, &root)?.calls,
            };
            let limit = usize::try_from(args.limit.unwrap_or(DEFAULT_CALLS_LIMIT).clamp(1, MAX_CALLS_LIMIT))
                .unwrap_or(usize::MAX);
            Ok(json!({ "calls": listed(&calls, args.since, limit) }))
        })
        .await
    }

    #[tool(
        name = "read_mock_call",
        description = "One call a mock received, whole: its method, path, query, headers and body, and the answer it got with its headers and body; for a code mock also its scenario and the console, pm.state and pm.test lines the call wrote. Bodies are cut at 32 KiB; secret-looking headers are masked.",
        annotations(read_only_hint = true)
    )]
    async fn read_mock_call(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<ReadMockCall>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), Some(args.id.to_string()));
        self.serve("read_mock_call", called, move |shared| {
            let root = workspace(shared, args.workspace.as_deref())?;
            let call = match args.mock.as_deref() {
                Some(named) => {
                    let mock = code_mock(shared, &root, named)?.key;
                    engine(shared, &root, EngineCall::CodeMockCall { mock, call_id: args.id })?
                }
                None => engine(shared, &root, EngineCall::MockCall { call_id: args.id })?,
            };
            let call: CapturedCall = serde_json::from_value(call).map_err(unreadable)?;
            serde_json::to_value(shown(call)).map_err(unreadable)
        })
        .await
    }

    #[tool(
        name = "start_mock",
        description = "Starts a mock and keeps every call it receives. Without `mock`, the example mock, which answers calls with the requests' saved examples; with `mock`, that code mock under postman/mocks, whose script answers them. Answers its state: the address it listens on, or why it did not start.",
        annotations(read_only_hint = false)
    )]
    async fn start_mock(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<StartMock>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), args.mock.clone());
        self.serve("start_mock", called, move |shared| {
            let root = workspace(shared, args.workspace.as_deref())?;
            let environment = args.environment.or_else(|| shared.backend.environment(&root).flatten());
            if let Some(named) = args.mock.as_deref() {
                let mock = code_mock(shared, &root, named)?.key;
                let mut settings = shared.backend.code_mock_settings(&root, &mock).unwrap_or_default();
                if args.port.is_some() {
                    settings.port = args.port;
                }
                if args.scenario.is_some() {
                    settings.scenario = args.scenario;
                }
                settings.environment = environment;
                let remembered = args.port.is_none() && settings.port.is_some();
                let call = EngineCall::CodeMockStart {
                    mock: mock.clone(),
                    settings,
                    remembered,
                    kept: Vec::new(),
                };
                engine(shared, &root, call)?;
                return Ok(code_described(&code_status(shared, &root, &mock)?));
            }
            if args.scenario.is_some() {
                return Err(Refusal::new("`scenario` is for a code mock: name it in `mock`"));
            }
            let stored = shared.backend.mock_settings(&root);
            let remembered = args.port.is_none() && stored.as_ref().is_some_and(|stored| stored.port.is_some());
            let mut settings = stored.unwrap_or_default();
            if args.port.is_some() {
                settings.port = args.port;
            }
            settings.environment = environment;
            engine(shared, &root, EngineCall::MockStart { settings, remembered })?;
            Ok(described(&status(shared, &root)?))
        })
        .await
    }

    #[tool(
        name = "stop_mock",
        description = "Stops a mock, letting calls in flight finish: the example mock, or the code mock `mock` names. Its calls stay readable until it starts again; a code mock's pm.state is kept.",
        annotations(read_only_hint = false)
    )]
    async fn stop_mock(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<WhichMock>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), args.mock.clone());
        self.serve("stop_mock", called, move |shared| {
            let root = workspace(shared, args.workspace.as_deref())?;
            if let Some(named) = args.mock.as_deref() {
                let mock = code_mock(shared, &root, named)?.key;
                engine(shared, &root, EngineCall::CodeMockStop { mock: mock.clone() })?;
                return Ok(code_described(&code_status(shared, &root, &mock)?));
            }
            engine(shared, &root, EngineCall::MockStop)?;
            Ok(described(&status(shared, &root)?))
        })
        .await
    }

    #[tool(
        name = "read_mock_state",
        description = "A code mock's pm.state: each session's keys with their values, sizes, when they changed and the call that changed them. Kept between starts, whether the mock runs or not. Values past 4 KiB are cut.",
        annotations(read_only_hint = true)
    )]
    async fn read_mock_state(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<ReadMockState>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), Some(args.mock.clone()));
        self.serve("read_mock_state", called, move |shared| {
            let root = workspace(shared, args.workspace.as_deref())?;
            let mock = code_mock(shared, &root, &args.mock)?.key;
            let values = engine(
                shared,
                &root,
                EngineCall::CodeMockStateRead {
                    mock,
                    session: args.session,
                },
            )?;
            let values: Vec<MockStateValue> = serde_json::from_value(values).map_err(unreadable)?;
            Ok(json!({ "values": values.iter().map(state_row).collect::<Vec<_>>() }))
        })
        .await
    }

    #[tool(
        name = "clear_mock_state",
        description = "Deletes from a code mock's pm.state: one key (in `session`, `shared` when absent), one whole session, or every session. Answers how many values went.",
        annotations(read_only_hint = false, destructive_hint = true)
    )]
    async fn clear_mock_state(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<ClearMockState>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), Some(args.mock.clone()));
        self.serve("clear_mock_state", called, move |shared| {
            let root = workspace(shared, args.workspace.as_deref())?;
            let mock = code_mock(shared, &root, &args.mock)?.key;
            let deleted = match args.key {
                Some(key) => {
                    let session = args.session.unwrap_or_else(|| SHARED_SESSION.to_owned());
                    let gone = engine(shared, &root, EngineCall::CodeMockStateDelete { mock, session, key })?;
                    u64::from(gone.as_bool().unwrap_or(false))
                }
                None => engine(
                    shared,
                    &root,
                    EngineCall::CodeMockStateClear {
                        mock,
                        session: args.session,
                    },
                )?
                .as_u64()
                .unwrap_or(0),
            };
            Ok(json!({ "deleted": deleted }))
        })
        .await
    }
}

fn code_mocks(shared: &super::Shared, root: &str) -> Result<CodeMockList, Refusal> {
    serde_json::from_value(engine(shared, root, EngineCall::CodeMocks)?).map_err(unreadable)
}

/// The code mock `named` means: its key, then its name, its folder's name, its title. More than
/// one is an error that lists them, never a guess.
fn code_mock(shared: &super::Shared, root: &str, named: &str) -> Result<CodeMock, Refusal> {
    let listed = code_mocks(shared, root)?;
    let named = named.trim();
    let folder_name = |mock: &CodeMock| mock.folder.rsplit('/').next().unwrap_or_default().to_owned();
    let steps: [&dyn Fn(&CodeMock) -> bool; 4] = [
        &|mock| mock.key == named,
        &|mock| mock.name == named,
        &|mock| folder_name(mock) == named,
        &|mock| mock.title == named,
    ];
    for step in steps {
        let found: Vec<&CodeMock> = listed.mocks.iter().filter(|mock| step(mock)).collect();
        match found.as_slice() {
            [] => continue,
            [only] => return Ok((*only).clone()),
            many => {
                return Err(Refusal::new(format!("mock \"{named}\" is ambiguous")).with_details(
                    std::iter::once("candidates:".to_owned())
                        .chain(many.iter().map(|mock| format!("  {}", mock.folder)))
                        .collect(),
                ));
            }
        }
    }
    let names: Vec<&str> = listed.mocks.iter().map(|mock| mock.name.as_str()).collect();
    let details = if names.is_empty() {
        vec!["this workspace has no code mocks under postman/mocks".to_owned()]
    } else {
        vec![format!("code mocks: {}", names.join(", "))]
    };
    Err(Refusal::new(format!("no code mock named \"{named}\"")).with_details(details))
}

fn code_status(shared: &super::Shared, root: &str, mock: &str) -> Result<CodeMockStatus, Refusal> {
    let status = engine(shared, root, EngineCall::CodeMockStatus { mock: mock.to_owned() })?;
    serde_json::from_value(status).map_err(unreadable)
}

/// A code mock's state as an agent acts on it: where to send calls.
fn code_state(state: &CodeMockState) -> Value {
    let mut answer = serde_json::to_value(state).unwrap_or_default();
    if let Some(address) = state.address() {
        answer["url"] = json!(format!("http://{address}"));
    }
    answer
}

fn code_described(status: &CodeMockStatus) -> Value {
    let mut answer = code_state(&status.state);
    answer["calls"] = json!(status.calls.len());
    if let Some(address) = status.state.address() {
        answer["scenarioHeader"] = json!(SCENARIO_HEADER);
        answer["journal"] = json!(format!("http://{address}{MOCK_JOURNAL_PATH}"));
    }
    answer
}

fn code_mock_row(mock: &CodeMock) -> Value {
    let mut row = json!({
        "mock": mock.name,
        "title": mock.title,
        "folder": mock.folder,
        "file": mock.file,
        "scenarios": mock.scenarios,
        "endpoints": mock.endpoints,
        "sessions": mock.enable_session,
    });
    let state = code_state(&mock.state);
    row["state"] = state["state"].clone();
    if let Some(url) = state.get("url") {
        row["url"] = url.clone();
    }
    if let Some(needs_node) = &mock.needs_node {
        row["needsNode"] = json!(needs_node);
    }
    if mock.dependency {
        row["dependency"] = json!(true);
    }
    if !mock.warnings.is_empty() {
        row["warnings"] = json!(mock.warnings);
    }
    row
}

/// One kept value, its JSON parsed back so an agent reads a value and not a string of one.
fn state_row(value: &MockStateValue) -> Value {
    let shown = if value.value.len() > STATE_VALUE_SHOWN {
        json!({ "cut": true, "text": clip(&value.value, STATE_VALUE_SHOWN).0 })
    } else {
        serde_json::from_str(&value.value).unwrap_or_else(|_| json!(value.value))
    };
    let mut row = json!({
        "session": value.session,
        "key": value.key,
        "value": shown,
        "size": value.size,
        "changedAt": value.changed_at,
    });
    if let Some(caused_by) = &value.caused_by {
        row["causedBy"] = json!(caused_by);
    }
    row
}

fn status(shared: &super::Shared, root: &str) -> Result<MockStatus, Refusal> {
    serde_json::from_value(engine(shared, root, EngineCall::MockStatus)?).map_err(unreadable)
}

fn unreadable(error: serde_json::Error) -> Refusal {
    Refusal::new(format!("the engine's answer could not be read: {error}"))
}

/// The state as an agent acts on it: where to send calls and where tests read them.
fn described(status: &MockStatus) -> Value {
    let mut answer = serde_json::to_value(&status.state).unwrap_or_default();
    if let Some(address) = status.state.address() {
        answer["url"] = json!(format!("http://{address}"));
        answer["journal"] = json!(format!("http://{address}{MOCK_JOURNAL_PATH}"));
    }
    answer["calls"] = json!(status.calls.len());
    answer
}

/// The calls after `since` oldest first, at most `limit`; without `since`, the newest `limit`.
fn listed(calls: &[CapturedCall], since: Option<u64>, limit: usize) -> Vec<Value> {
    let after: Vec<&CapturedCall> = calls
        .iter()
        .filter(|call| since.is_none_or(|since| call.id > since))
        .collect();
    let kept = match since {
        Some(_) => &after[..after.len().min(limit)],
        None => &after[after.len().saturating_sub(limit)..],
    };
    kept.iter()
        .map(|call| {
            json!({
                "id": call.id,
                "at": call.at,
                "method": call.method,
                "path": call.path,
                "query": call.query,
                "status": call.status,
                "answer": call.answer,
                "durationMs": call.duration_ms,
                "bodySize": call.body_size,
            })
        })
        .collect()
}

/// The call with its secrets masked and its bodies cut to what an answer carries.
fn shown(mut call: CapturedCall) -> CapturedCall {
    mask(&mut call.headers);
    cut(&mut call.body, call.body_encoding, &mut call.clipped);
    if let Some(response) = call.response.as_mut() {
        mask(&mut response.headers);
        cut(&mut response.body, response.body_encoding, &mut response.clipped);
    }
    call
}

fn mask(headers: &mut [CapturedHeader]) {
    for header in headers.iter_mut().filter(|header| is_secret(&header.key)) {
        header.value = MASK.to_owned();
    }
}

fn cut(body: &mut String, encoding: BodyEncoding, clipped: &mut bool) {
    // Base64 is cut on its own alphabet, so a cut binary body still decodes to a prefix.
    let limit = match encoding {
        BodyEncoding::Text => BODY_TEXT_BYTES,
        BodyEncoding::Base64 => BODY_TEXT_BYTES / 4 * 4,
    };
    let (kept, was_cut) = clip(body, limit);
    if was_cut {
        *body = kept.to_owned();
        *clipped = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::mock::AnswerKind;

    fn call(id: u64) -> CapturedCall {
        CapturedCall {
            id,
            at: 1_765_634_551_204,
            method: "POST".to_owned(),
            path: "/login".to_owned(),
            query: String::new(),
            headers: vec![
                CapturedHeader {
                    key: "authorization".to_owned(),
                    value: "Bearer t-1".to_owned(),
                },
                CapturedHeader {
                    key: "content-type".to_owned(),
                    value: "application/json".to_owned(),
                },
            ],
            body: "x".repeat(BODY_TEXT_BYTES + 10),
            body_encoding: BodyEncoding::Text,
            body_size: (BODY_TEXT_BYTES + 10) as u64,
            clipped: false,
            remote: "127.0.0.1:61000".to_owned(),
            answer: AnswerKind::NoMatch,
            status: 404,
            duration_ms: 0,
            response: None,
        }
    }

    #[test]
    fn given_calls_when_listed_since_an_id_then_only_later_ones_oldest_first() {
        let calls: Vec<CapturedCall> = (1..=5).map(call).collect();

        let since: Vec<u64> = listed(&calls, Some(2), 2)
            .iter()
            .map(|row| row["id"].as_u64().unwrap())
            .collect();
        let newest: Vec<u64> = listed(&calls, None, 2)
            .iter()
            .map(|row| row["id"].as_u64().unwrap())
            .collect();

        assert_eq!(since, [3, 4]);
        assert_eq!(newest, [4, 5]);
    }

    #[test]
    fn given_a_call_with_a_secret_and_a_long_body_when_shown_then_masked_and_cut() {
        let shown = shown(call(1));

        assert_eq!(shown.headers[0].value, MASK);
        assert_eq!(shown.headers[1].value, "application/json");
        assert_eq!(shown.body.len(), BODY_TEXT_BYTES);
        assert!(shown.clipped);
    }

    #[test]
    fn given_a_listening_mock_when_described_then_the_url_and_journal_are_named() {
        let status = MockStatus {
            state: protocol::mock::MockState::Listening {
                address: "127.0.0.1:53412".to_owned(),
                session: "mock-app-1".to_owned(),
                routes: 3,
                conflicts: 1,
                moved_from: None,
            },
            calls: vec![call(1)],
        };

        let described = described(&status);

        assert_eq!(described["state"], "listening");
        assert_eq!(described["url"], "http://127.0.0.1:53412");
        assert_eq!(described["journal"], "http://127.0.0.1:53412/__preman/calls");
        assert_eq!(described["calls"], 1);
    }
}
