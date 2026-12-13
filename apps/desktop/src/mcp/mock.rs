//! The mock server tools (record 122): an agent reads what the workspace's mock server received
//! and starts or stops it, the same engine calls the Mock server pane makes. Reading is in the Read
//! group; starting and stopping are in the Run group, so they are off when running is.
//!
//! A captured call is the caller's data: an answer masks secret-looking headers as `read_history`
//! does, and the activity record keeps the tool, its outcome and how long it took, never a value.

use axum::http::request::Parts;
use protocol::EngineCall;
use protocol::history::{MASK, is_secret};
use protocol::mock::{BodyEncoding, CapturedCall, CapturedHeader, MOCK_JOURNAL_PATH, MockStatus};
use rmcp::handler::server::common::Extension;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::schemars::JsonSchema;
use rmcp::{ErrorData, tool, tool_router};
use serde::Deserialize;
use serde_json::{Value, json};

use super::runs::{BODY_TEXT_BYTES, clip};
use super::tools::{Called, Refusal, Server, engine, workspace};

pub(super) const MOCK_RUN_TOOLS: [&str; 2] = ["start_mock", "stop_mock"];
const DEFAULT_CALLS_LIMIT: u64 = 50;
const MAX_CALLS_LIMIT: u64 = 1000;

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct MockWorkspace {
    /// The workspace's name or root. Defaults to the one open in the window.
    #[serde(default)]
    workspace: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct ListMockCalls {
    /// The workspace's name or root. Defaults to the one open in the window.
    #[serde(default)]
    workspace: Option<String>,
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
    /// The call's id, as `list_mock_calls` gives it.
    id: u64,
}

#[derive(Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct StartMock {
    /// The workspace's name or root. Defaults to the one open in the window.
    #[serde(default)]
    workspace: Option<String>,
    /// The port to listen on. Absent, the one it listened on last, else one the system picks.
    #[serde(default)]
    port: Option<u16>,
    /// The environment whose variables resolve the examples' URLs. Defaults to the window's.
    #[serde(default)]
    environment: Option<String>,
}

#[tool_router(router = mock_router, vis = "pub(super)")]
impl Server {
    #[tool(
        name = "mock_status",
        description = "Whether the workspace's mock server listens, its address, the journal tests read calls from, its route and conflict counts, and how many calls it has received.",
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
            let status = status(shared, &root)?;
            Ok(described(&status))
        })
        .await
    }

    #[tool(
        name = "list_mock_calls",
        description = "The calls the mock server received since it last started, oldest first: each one's id, time, method, path, status and which example answered. `read_mock_call` reads one whole.",
        annotations(read_only_hint = true)
    )]
    async fn list_mock_calls(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<ListMockCalls>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), None);
        self.serve("list_mock_calls", called, move |shared| {
            let root = workspace(shared, args.workspace.as_deref())?;
            let status = status(shared, &root)?;
            let limit = usize::try_from(args.limit.unwrap_or(DEFAULT_CALLS_LIMIT).clamp(1, MAX_CALLS_LIMIT))
                .unwrap_or(usize::MAX);
            Ok(json!({ "calls": listed(&status.calls, args.since, limit) }))
        })
        .await
    }

    #[tool(
        name = "read_mock_call",
        description = "One call the mock server received, whole: its method, path, query, headers and body, and the answer it got with its headers and body. Bodies are cut at 32 KiB; secret-looking headers are masked.",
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
            let call = engine(shared, &root, EngineCall::MockCall { call_id: args.id })?;
            let call: CapturedCall = serde_json::from_value(call).map_err(unreadable)?;
            serde_json::to_value(shown(call)).map_err(unreadable)
        })
        .await
    }

    #[tool(
        name = "start_mock",
        description = "Starts the workspace's mock server, which answers calls with the requests' saved examples and keeps every call it receives. Answers its state: the address it listens on, or why it did not start.",
        annotations(read_only_hint = false)
    )]
    async fn start_mock(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<StartMock>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), None);
        self.serve("start_mock", called, move |shared| {
            let root = workspace(shared, args.workspace.as_deref())?;
            let stored = shared.backend.mock_settings(&root);
            let remembered = args.port.is_none() && stored.as_ref().is_some_and(|stored| stored.port.is_some());
            let mut settings = stored.unwrap_or_default();
            if args.port.is_some() {
                settings.port = args.port;
            }
            settings.environment = args.environment.or_else(|| shared.backend.environment(&root).flatten());
            engine(shared, &root, EngineCall::MockStart { settings, remembered })?;
            Ok(described(&status(shared, &root)?))
        })
        .await
    }

    #[tool(
        name = "stop_mock",
        description = "Stops the workspace's mock server, letting calls in flight finish. Its calls stay readable until it starts again.",
        annotations(read_only_hint = false)
    )]
    async fn stop_mock(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<MockWorkspace>,
    ) -> Result<CallToolResult, ErrorData> {
        let called = Called::new(&self.shared, &parts, args.workspace.clone(), None);
        self.serve("stop_mock", called, move |shared| {
            let root = workspace(shared, args.workspace.as_deref())?;
            engine(shared, &root, EngineCall::MockStop)?;
            Ok(described(&status(shared, &root)?))
        })
        .await
    }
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
