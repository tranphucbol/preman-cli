//! The MCP server the app serves agents (record 092): off until the user turns it on in Settings,
//! on 127.0.0.1 only, and every request carries the token the MCP tab shows.
//!
//! The server is a front end like the window: a tool is an engine call to the same engine host
//! the window talks to, so an agent's edit is what the window's edit would be, and an agent's
//! run shows in the window. An agent that speaks only stdio starts the app's own binary with
//! [`MCP_BRIDGE_FLAG`](protocol::mcp::MCP_BRIDGE_FLAG), which forwards to this server.

mod bridge;
#[cfg(test)]
mod end_to_end;
mod flows;
pub mod live;
mod mock;
pub mod runs;
mod tools;
pub mod ui;
mod window;

use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use protocol::EnginePush;
use protocol::history::{
    FlowRunQuery, FlowRunRecord, FlowRunRow, HistoryAgent, HistoryEntry, HistoryQuery, HistoryRow,
};
use protocol::mcp::{
    MCP_CLIENT_HEADER, MCP_LIVE_EVENT, MCP_PATH, McpActivity, McpLive, McpOutcome, McpSettings, McpState, McpUiAnswer,
    McpUiRequest,
};
use protocol::mock::{CodeMockSettings, MockSettings};
use ring::rand::{SecureRandom, SystemRandom};
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use tauri::{AppHandle, Emitter, Manager};
use tokio_util::sync::CancellationToken;

use crate::Shell;
use crate::diagnostics::Level;
use crate::engine_host::HostCall;
use crate::hosts::Reply;
use crate::scratch::Scratch;
use preman_history::History;

pub use bridge::serve as serve_bridge;
use runs::Collector;

/// Random bytes in a token: as many as a session key, more than a guess can reach.
const TOKEN_BYTES: usize = 32;
const UNAUTHORIZED: &str = "preman: a bearer token is required; copy it from Settings → MCP";

/// What the server needs from the app. The app's is [`AppBackend`]; a test's runs the engine in
/// process.
pub trait Backend: Send + Sync + 'static {
    /// One engine call on `root`'s engine host; `None` when the host stopped.
    fn call(&self, root: &str, call: HostCall) -> Option<Reply>;
    /// The workspaces the user has opened in the app, the window's first. An agent reaches no
    /// other folder.
    fn workspaces(&self) -> Vec<Known>;
    /// The environment the window last chose for `root`.
    fn environment(&self, root: &str) -> Option<Option<String>>;
    fn note(&self, line: &str);
    /// The run an agent started is the agent's in the history (record 095).
    fn attribute(&self, _root: &str, _run_id: &str, _agent: HistoryAgent, _environment: Option<String>) {}
    /// One tool call, kept for Settings → MCP and the history's timeline.
    fn activity(&self, _activity: McpActivity) {}
    /// A workspace's history, newest first.
    fn history(&self, _query: &HistoryQuery) -> Result<Vec<HistoryRow>, String> {
        Ok(Vec::new())
    }
    fn history_entry(&self, _id: i64) -> Result<Option<HistoryEntry>, String> {
        Ok(None)
    }
    /// The start of an entry's kept body, up to `length` bytes.
    fn history_body(&self, _id: i64, _length: u64) -> Option<String> {
        None
    }
    /// A workspace's flow runs, newest first (record 105).
    fn flow_runs(&self, _query: &FlowRunQuery) -> Result<Vec<FlowRunRow>, String> {
        Ok(Vec::new())
    }
    fn flow_run(&self, _id: i64) -> Result<Option<FlowRunRecord>, String> {
        Ok(None)
    }
    /// The calls or the server's state changed: the window's chip and Agents section redraw.
    fn live_changed(&self) {}
    /// Asks the window to do `request`; `None` when there is no window or it did not answer in
    /// time.
    fn window(&self, _request: McpUiRequest) -> Option<McpUiAnswer> {
        None
    }
    /// Brings the window forward, when the user allowed agents to.
    fn raise(&self) {}
    /// Where agents' drafts are kept (record 100); `None` keeps none, and creating one is refused.
    fn scratch(&self) -> Option<Arc<Scratch>> {
        None
    }
    /// A workspace's drafts changed: the tree and the open tabs follow.
    fn scratch_changed(&self, _root: &str) {}
    /// The mock server settings the window keeps for `root`, which `start_mock` starts from.
    fn mock_settings(&self, _root: &str) -> Option<MockSettings> {
        None
    }
    /// The settings the window keeps for one code mock (record 125), which `start_mock` starts from.
    fn code_mock_settings(&self, _root: &str, _mock: &str) -> Option<CodeMockSettings> {
        None
    }
}

fn header_value(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.chars().take(CLIENT_NAME_CHARS).collect())
}

/// The session id an `initialize` is answered with carries the client's name, so every later
/// call names its agent: the server stays stateless (record 099), rmcp ignores the id, and a
/// client keeps sending it through an app restart. The random part keeps two connections apart.
fn session_id(name: &str) -> Option<String> {
    let mut nonce = [0u8; SESSION_NONCE_BYTES];
    SystemRandom::new().fill(&mut nonce).ok()?;
    Some(format!(
        "{SESSION_PREFIX}{}{SESSION_SEPARATOR}{}",
        URL_SAFE_NO_PAD.encode(name.as_bytes()),
        URL_SAFE_NO_PAD.encode(nonce)
    ))
}

fn session_name(headers: &HeaderMap) -> Option<String> {
    let id = headers.get(SESSION_HEADER)?.to_str().ok()?;
    let encoded = id.strip_prefix(SESSION_PREFIX)?.split(SESSION_SEPARATOR).next()?;
    let name = String::from_utf8(URL_SAFE_NO_PAD.decode(encoded).ok()?).ok()?;
    let name = name.trim();
    (!name.is_empty()).then(|| name.chars().take(CLIENT_NAME_CHARS).collect())
}

/// The name in an `initialize` request's `clientInfo`.
fn introduced(body: &[u8]) -> Option<String> {
    let message: serde_json::Value = serde_json::from_slice(body).ok()?;
    if message.get("method")?.as_str()? != INITIALIZE {
        return None;
    }
    let name = message.pointer("/params/clientInfo/name")?.as_str()?.trim();
    (!name.is_empty()).then(|| name.chars().take(CLIENT_NAME_CHARS).collect())
}

const SESSION_HEADER: &str = "mcp-session-id";
const SESSION_PREFIX: &str = "preman-agent.";
const SESSION_SEPARATOR: char = '.';
const SESSION_NONCE_BYTES: usize = 9;
const INITIALIZE: &str = "initialize";
/// rmcp's own limit on a request body; one past it is refused here as it would be there.
const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;
/// A client name longer than this is cut: it is shown in a list row.
const CLIENT_NAME_CHARS: usize = 80;
/// What a refused request is listed as: without the token its body is not read.
const UNAUTHORIZED_TOOL: &str = "request";

/// A workspace an agent may name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Known {
    pub root: String,
    pub name: String,
    /// Open in the window now.
    pub open: bool,
}

/// What every request reads: changing permissions or the token needs no restart, because a
/// request builds its tools from here.
pub struct Shared {
    settings: RwLock<McpSettings>,
    token: RwLock<String>,
    pub runs: Collector,
    pub live: live::Live,
    pub backend: Box<dyn Backend>,
}

impl Shared {
    /// Who is calling: the name the stdio bridge passes on; else the name an HTTP client gave
    /// at `initialize`, which comes back in the session id it was answered with; else its
    /// `User-Agent`. OpenCode, for one, introduces itself as `opencode` and then calls with a
    /// runtime's `User-Agent` (`node`).
    pub fn client(&self, headers: &HeaderMap) -> Option<String> {
        header_value(headers, MCP_CLIENT_HEADER)
            .or_else(|| session_name(headers))
            .or_else(|| header_value(headers, header::USER_AGENT.as_str()))
    }

    pub fn settings(&self) -> McpSettings {
        self.settings.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn token(&self) -> String {
        self.token.read().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

pub struct Mcp {
    shared: Arc<Shared>,
    server: Mutex<Server>,
}

struct Server {
    state: McpState,
    running: Option<Running>,
}

struct Running {
    /// The port the settings asked for; 0 lets the OS pick, so it is not always `bound`.
    requested: u16,
    bound: u16,
    stop: CancellationToken,
}

impl Mcp {
    pub fn new(backend: Box<dyn Backend>, token: String) -> Self {
        Self {
            shared: Arc::new(Shared {
                settings: RwLock::new(McpSettings::default()),
                token: RwLock::new(token),
                runs: Collector::default(),
                live: live::Live::default(),
                backend,
            }),
            server: Mutex::new(Server {
                state: McpState::Off,
                running: None,
            }),
        }
    }

    /// Takes `settings`, listening or stopping as they say. Only turning it on or off and the port
    /// restart the listener; an agent mid-call keeps its answer when only a permission changed.
    pub fn apply(&self, settings: McpSettings) {
        self.listen_as(settings);
        self.shared.backend.live_changed();
    }

    fn listen_as(&self, settings: McpSettings) {
        *self.shared.settings.write().unwrap_or_else(PoisonError::into_inner) = settings.clone();
        let mut server = self.server.lock().unwrap_or_else(PoisonError::into_inner);
        let same = server
            .running
            .as_ref()
            .is_some_and(|running| settings.enabled && running.requested == settings.port);
        if same {
            return;
        }
        if let Some(running) = server.running.take() {
            running.stop.cancel();
        }
        server.state = McpState::Off;
        if !settings.enabled {
            return;
        }
        match listen(&self.shared, settings.port) {
            Ok(running) => {
                server.state = McpState::Listening {
                    url: url(running.bound),
                };
                self.shared
                    .backend
                    .note(&format!("mcp: listening on {}", url(running.bound)));
                server.running = Some(running);
            }
            Err(message) => {
                self.shared.backend.note(&format!("mcp: {message}"));
                server.state = McpState::Failed { message };
            }
        }
    }

    pub fn state(&self) -> McpState {
        self.server.lock().unwrap_or_else(PoisonError::into_inner).state.clone()
    }

    pub fn settings(&self) -> McpSettings {
        self.shared.settings()
    }

    /// What the window's chip and Agents section show.
    pub fn live(&self) -> McpLive {
        McpLive {
            state: self.state(),
            calls: self.shared.live.calls(),
        }
    }

    pub fn token(&self) -> String {
        self.shared.token()
    }

    /// Every agent configured with the old token is refused from the next request on.
    pub fn set_token(&self, token: String) {
        *self.shared.token.write().unwrap_or_else(PoisonError::into_inner) = token;
    }

    pub fn observe(&self, root: &str, push: &EnginePush) {
        self.shared.runs.observe(root, push);
    }

    pub fn stop(&self) {
        let mut server = self.server.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(running) = server.running.take() {
            running.stop.cancel();
        }
        server.state = McpState::Off;
    }
}

pub fn url(port: u16) -> String {
    format!("http://{}:{port}{MCP_PATH}", Ipv4Addr::LOCALHOST)
}

/// A fresh bearer token: random bytes, URL-safe so it pastes into any config unquoted.
pub fn new_token() -> String {
    let mut bytes = [0u8; TOKEN_BYTES];
    // SystemRandom fails only when the OS has no randomness to give; a uuid is the fallback so
    // the tab still offers a token rather than none.
    if SystemRandom::new().fill(&mut bytes).is_err() {
        return uuid::Uuid::new_v4().simple().to_string();
    }
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Binds before answering, so a port someone else holds is the tab's error rather than a log
/// line; serves on the app's runtime after.
fn listen(shared: &Arc<Shared>, port: u16) -> Result<Running, String> {
    let address = (Ipv4Addr::LOCALHOST, port);
    let listener = std::net::TcpListener::bind(address)
        .map_err(|error| format!("127.0.0.1:{port} could not be opened: {error}"))?;
    listener
        .set_nonblocking(true)
        .map_err(|error| format!("127.0.0.1:{port} could not be opened: {error}"))?;
    let bound = listener.local_addr().map_or(port, |address| address.port());
    let stop = CancellationToken::new();
    let factory = {
        let shared = Arc::clone(shared);
        move || Ok(tools::Server::new(Arc::clone(&shared)))
    };
    // Stateless: each request is served on its own, so the app keeps no session an agent must
    // re-establish after a restart. A browser always sends an Origin; an agent does not, so any
    // Origin at all is refused, which closes the server to web pages.
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .with_sse_keep_alive(None)
        .with_cancellation_token(stop.child_token())
        .enforce_origin_validation();
    let service = StreamableHttpService::new(factory, Arc::new(NeverSessionManager::default()), config);
    let router = axum::Router::new()
        .route_service(MCP_PATH, service)
        .layer(axum::middleware::from_fn_with_state(Arc::clone(shared), authorize));
    let shutdown = stop.clone();
    let noted = Arc::clone(shared);
    tauri::async_runtime::spawn(async move {
        let served = match tokio::net::TcpListener::from_std(listener) {
            Ok(listener) => {
                axum::serve(listener, router)
                    .with_graceful_shutdown(shutdown.cancelled_owned())
                    .await
            }
            Err(error) => Err(error),
        };
        if let Err(error) = served {
            noted.backend.note(&format!("mcp: the server stopped: {error}"));
        }
    });
    Ok(Running {
        requested: port,
        bound,
        stop,
    })
}

async fn authorize(State(shared): State<Arc<Shared>>, request: Request, next: Next) -> Response {
    let presented = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));
    let token = shared.token();
    if presented.is_some_and(|presented| same(presented.as_bytes(), token.as_bytes())) {
        return named(request, next).await;
    }
    shared.backend.activity(McpActivity {
        at: crate::store::now_ms() as u64,
        tool: UNAUTHORIZED_TOOL.to_owned(),
        outcome: McpOutcome::Unauthorized,
        duration_ms: 0,
        client: shared.client(request.headers()),
        root: None,
        target: None,
    });
    (StatusCode::UNAUTHORIZED, UNAUTHORIZED).into_response()
}

/// Serves an authorized request, answering an `initialize` from a client with no session yet
/// with a session id that carries the name it gave.
async fn named(request: Request, next: Next) -> Response {
    if request.method() != Method::POST || request.headers().contains_key(SESSION_HEADER) {
        return next.run(request).await;
    }
    let (parts, body) = request.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, MAX_BODY_BYTES).await else {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    };
    let name = introduced(&bytes);
    let mut response = next.run(Request::from_parts(parts, Body::from(bytes))).await;
    let id = name
        .as_deref()
        .and_then(session_id)
        .and_then(|id| HeaderValue::from_str(&id).ok());
    if let Some(id) = id
        && response.status().is_success()
        && !response.headers().contains_key(SESSION_HEADER)
    {
        response.headers_mut().insert(SESSION_HEADER, id);
    }
    response
}

/// Compares in time that does not depend on where the first difference is.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |diff, (x, y)| diff | (x ^ y)) == 0
}

/// The app as the server sees it.
pub struct AppBackend(pub AppHandle);

impl Backend for AppBackend {
    fn call(&self, root: &str, call: HostCall) -> Option<Reply> {
        let shell = self.0.try_state::<Shell>()?;
        shell.hosts.lend(root);
        match call {
            // An agent's code mock calls get what the window's get: settings kept, state from history.
            HostCall::Engine { request } => {
                let history = self.0.try_state::<Arc<History>>();
                crate::code_mock_call(&shell, history.as_deref().map(|history| &**history), root, request)
            }
            call => shell.hosts.call(root, call),
        }
    }

    fn workspaces(&self) -> Vec<Known> {
        let Some(shell) = self.0.try_state::<Shell>() else {
            return Vec::new();
        };
        let attached = shell.attached();
        let mut known: Vec<Known> = shell
            .store
            .handles()
            .into_iter()
            .map(|handle| Known {
                open: attached.as_deref() == Some(handle.root.as_str()),
                root: handle.root,
                name: handle.name,
            })
            .collect();
        known.sort_by_key(|known| !known.open);
        known
    }

    fn environment(&self, root: &str) -> Option<Option<String>> {
        self.0.try_state::<Shell>()?.store.active_environment(root)
    }

    fn note(&self, line: &str) {
        if let Some(shell) = self.0.try_state::<Shell>() {
            shell.note(Level::Info, line);
        }
    }

    fn attribute(&self, root: &str, run_id: &str, agent: HistoryAgent, environment: Option<String>) {
        if let Some(history) = self.0.try_state::<Arc<History>>() {
            history.attribute(root, run_id, agent, environment);
        }
    }

    fn activity(&self, activity: McpActivity) {
        if let Some(history) = self.0.try_state::<Arc<History>>() {
            history.activity(activity);
        }
    }

    fn history(&self, query: &HistoryQuery) -> Result<Vec<HistoryRow>, String> {
        self.0
            .try_state::<Arc<History>>()
            .map_or_else(|| Ok(Vec::new()), |history| history.list(query))
    }

    fn history_entry(&self, id: i64) -> Result<Option<HistoryEntry>, String> {
        self.0
            .try_state::<Arc<History>>()
            .map_or(Ok(None), |history| history.entry(id))
    }

    fn history_body(&self, id: i64, length: u64) -> Option<String> {
        let history = self.0.try_state::<Arc<History>>()?;
        history.window(id, 0, length).ok().map(|window| window.text)
    }

    fn flow_runs(&self, query: &FlowRunQuery) -> Result<Vec<FlowRunRow>, String> {
        self.0
            .try_state::<Arc<History>>()
            .map_or_else(|| Ok(Vec::new()), |history| history.flow_runs(query))
    }

    fn flow_run(&self, id: i64) -> Result<Option<FlowRunRecord>, String> {
        self.0
            .try_state::<Arc<History>>()
            .map_or(Ok(None), |history| history.flow_run(id))
    }

    fn live_changed(&self) {
        if let Some(mcp) = self.0.try_state::<Mcp>() {
            let _ = self.0.emit(MCP_LIVE_EVENT, mcp.live());
        }
    }

    fn window(&self, request: McpUiRequest) -> Option<McpUiAnswer> {
        let replies = self.0.try_state::<Arc<ui::UiReplies>>()?;
        replies.ask(&self.0, request)
    }

    fn raise(&self) {
        if let Some(window) = self.0.get_webview_window(crate::window::MAIN_LABEL) {
            let _ = window.unminimize();
            let _ = window.show();
            let _ = window.set_focus();
        }
    }

    fn scratch(&self) -> Option<Arc<Scratch>> {
        self.0.try_state::<Arc<Scratch>>().map(|scratch| Arc::clone(&scratch))
    }

    fn scratch_changed(&self, root: &str) {
        crate::scratch::changed(&self.0, root);
    }

    fn mock_settings(&self, root: &str) -> Option<MockSettings> {
        self.0.try_state::<Shell>()?.store.mock_settings(root)
    }

    fn code_mock_settings(&self, root: &str, mock: &str) -> Option<CodeMockSettings> {
        self.0.try_state::<Shell>()?.store.code_mock_settings(root, mock)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_two_tokens_when_compared_then_only_equal_ones_match() {
        assert!(same(b"abc", b"abc"));
        assert!(!same(b"abc", b"abd"));
        assert!(!same(b"abc", b"abcd"));
    }

    #[test]
    fn given_a_new_token_when_made_then_it_is_url_safe_and_long() {
        let token = new_token();
        assert!(token.len() >= 43);
        assert!(token.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
        assert_ne!(token, new_token());
    }
}
