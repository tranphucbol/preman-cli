//! The workspace's code mocks inside its engine host (record 125, decision 21): each one the
//! window starts gets its own listener and realm beside the example mock's, and its calls, the
//! lines it writes outside a call and its `pm.state` changes reach the shell in pushes.
//!
//! The host keeps no file: `pm.state` comes in with `code-mock-start` from the shell's history,
//! and each change goes back out as a `code-mock-state-changed` push for the shell to keep.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime};

use preman_api::PremanError;
use preman_api::code_mock_files::{add_scenario, code_mock_by_key, create_code_mock, read_scenario, write_scenario};
use preman_api::code_mocks::{MockSummary, report_of};
use preman_api::environments::read_environment;
use preman_mock::{CaptureSink, MOCK_DRAIN_MS};
use preman_mock_js::log::{LogRecord, LogRing};
use preman_mock_js::state::{KeptValue, StateChange, StateKeeper};
use preman_mock_js::{CodeMockHandle, CodeMockOptions, CodeMockServer, MockLog, MockPort};
use preman_workspace::discover::{Workspace, require_workspace};
use preman_workspace::mocks::CodeMock as Manifested;
use protocol::mock::{
    CapturedCall, CodeMock, CodeMockEndpoint, CodeMockList, CodeMockScenario, CodeMockSettings, CodeMockSource,
    CodeMockState, CodeMockStatus, MockStateChange, MockStateValue, MockWarning, ScriptNote, mock_preview,
    mock_summary,
};
use protocol::{EngineCall, EngineError, EnginePush};
use serde_json::Value;

use crate::diagnostics::{Level, tag_line};
use crate::live::engine_error;
use crate::mock::{Kept, MOCK_FLUSH, MOCK_FLUSH_MAX, NOT_KEPT_DETAIL, host_address, is_busy, now_ms, to_value};
use crate::runs::Post;
use crate::workspace::lock;

const SESSION_PREFIX: &str = "code-mock-app-";
const RELOADED: &str = "reloaded";

/// One workspace's code mocks, each stopped until the window starts it.
pub struct CodeMockHost {
    root: String,
    post: Post,
    mocks: Mutex<HashMap<String, Mock>>,
    /// The list as last pushed, so a watcher batch that changed no mock pushes nothing.
    listed: Mutex<Option<CodeMockList>>,
    sessions: AtomicU64,
}

/// What the host keeps of one mock between starts: its state, and its latest session's calls
/// and lines, which stay readable after it stops.
struct Mock {
    state: CodeMockState,
    kept: Arc<Mutex<Kept>>,
    logs: Arc<LogRing>,
    running: Option<Running>,
}

impl Default for Mock {
    fn default() -> Self {
        Mock {
            state: CodeMockState::Stopped,
            kept: Arc::new(Mutex::new(Kept::default())),
            logs: Arc::new(LogRing::new(None)),
            running: None,
        }
    }
}

struct Running {
    handle: CodeMockHandle,
    calls: Arc<Gather<CapturedCall>>,
    lines: Arc<Gather<LogRecord>>,
    pumps: Vec<JoinHandle<()>>,
    keeper: Arc<PushKeeper>,
    /// The manifest and the scripts' sizes and times as they were last loaded.
    fingerprint: Fingerprint,
}

#[derive(Clone, PartialEq)]
struct Fingerprint {
    mock: Manifested,
    files: Vec<(String, Option<(SystemTime, u64)>)>,
}

impl Fingerprint {
    fn of(mock: &Manifested) -> Self {
        let files = mock
            .scenarios
            .iter()
            .map(|scenario| {
                let stat = std::fs::metadata(&scenario.absolute)
                    .ok()
                    .and_then(|meta| Some((meta.modified().ok()?, meta.len())));
                (scenario.absolute.clone(), stat)
            })
            .collect();
        Fingerprint {
            mock: mock.clone(),
            files,
        }
    }
}

impl CodeMockHost {
    pub fn new(root: &str, post: Post) -> Arc<Self> {
        Arc::new(CodeMockHost {
            root: root.to_owned(),
            post,
            mocks: Mutex::new(HashMap::new()),
            listed: Mutex::new(None),
            sessions: AtomicU64::new(0),
        })
    }

    /// The answer to a `CodeMock*` call, or `None` for any other call.
    pub fn answer(&self, call: &EngineCall) -> Option<Result<Value, EngineError>> {
        let value = match call {
            EngineCall::CodeMocks => self.list().and_then(|list| to_value(&list)),
            EngineCall::CodeMockStart {
                mock,
                settings,
                remembered,
                kept,
            } => to_value(&self.start(mock, settings, *remembered, kept)),
            EngineCall::CodeMockStop { mock } => to_value(&self.stop(mock)),
            EngineCall::CodeMockStatus { mock } => to_value(&self.status(mock)),
            EngineCall::CodeMockCall { mock, call_id } => self.call(mock, *call_id).and_then(|call| to_value(&call)),
            EngineCall::CodeMockClear { mock } => {
                if let Some(known) = lock(&self.mocks).get(mock) {
                    lock(&known.kept).clear();
                    known.logs.clear();
                }
                Ok(Value::Null)
            }
            EngineCall::CodeMockStateRead { mock, session } => to_value(&self.state_values(mock, session.as_deref())),
            EngineCall::CodeMockStateDelete { mock, session, key } => {
                to_value(&self.running(mock, |running| running.handle.delete_state(session, key)))
            }
            // How many values went, as history answers it when the mock does not run.
            EngineCall::CodeMockStateClear { mock, session } => to_value(&self.running(mock, |running| {
                let (sessions, values) = {
                    let store = running.handle.state();
                    let store = lock(&store);
                    let sessions = match session {
                        Some(session) => vec![session.clone()],
                        None => store.sessions(),
                    };
                    let values: usize = sessions
                        .iter()
                        .map(|session| store.values(session).map_or(0, |values| values.len()))
                        .sum();
                    (sessions, values)
                };
                for session in &sessions {
                    running.handle.clear_state(session);
                }
                values
            })),
            EngineCall::CodeMockSource { mock, scenario } => self.source(mock, scenario.as_deref()),
            EngineCall::CodeMockSave { mock, scenario, text } => self.save(mock, scenario.as_deref(), text),
            EngineCall::CodeMockCreate { name } => self.edited(create_code_mock(&self.root, name)),
            EngineCall::CodeMockAddScenario { mock, name } => {
                let added = self
                    .workspace()
                    .and_then(|ws| add_scenario(&ws, &code_mock_by_key(&ws, mock)?.mock, name));
                self.edited(added)
            }
            _ => return None,
        };
        Some(value)
    }

    fn workspace(&self) -> Result<Workspace, PremanError> {
        require_workspace(&self.root)
    }

    /// Every code mock with its state.
    pub fn list(&self) -> Result<CodeMockList, EngineError> {
        let ws = self.workspace().map_err(engine_error)?;
        let report = report_of(&ws).map_err(engine_error)?;
        let mocks = lock(&self.mocks);
        Ok(CodeMockList {
            mocks: report
                .mocks
                .iter()
                .map(|summary| {
                    view(
                        summary,
                        mocks
                            .get(&summary.mock.key)
                            .map(|mock| mock.state.clone())
                            .unwrap_or_default(),
                    )
                })
                .collect(),
            problems: report
                .problems
                .into_iter()
                .map(|problem| MockWarning {
                    file: problem.file,
                    message: problem.message,
                })
                .collect(),
        })
    }

    /// Starts `key` with `settings`; already listening, its state as it is.
    pub fn start(
        &self,
        key: &str,
        settings: &CodeMockSettings,
        remembered: bool,
        kept: &[MockStateValue],
    ) -> CodeMockState {
        let mut mocks = lock(&self.mocks);
        let known = mocks.entry(key.to_owned()).or_default();
        if known.running.is_some() {
            return known.state.clone();
        }
        let state = match self.listen(key, settings, remembered, kept) {
            Ok((running, logs, kept_calls, state)) => {
                known.running = Some(running);
                known.logs = logs;
                known.kept = kept_calls;
                state
            }
            Err(state) => state,
        };
        known.state = state.clone();
        drop(mocks);
        self.say(key, &state);
        self.publish(key, &state);
        state
    }

    #[allow(clippy::type_complexity)]
    fn listen(
        &self,
        key: &str,
        settings: &CodeMockSettings,
        remembered: bool,
        kept: &[MockStateValue],
    ) -> Result<(Running, Arc<LogRing>, Arc<Mutex<Kept>>, CodeMockState), CodeMockState> {
        let ws = self.workspace().map_err(failed)?;
        let summary = code_mock_by_key(&ws, key).map_err(failed)?;
        let mock = summary.mock;
        let host = host_address(&settings.host).ok_or_else(|| CodeMockState::Failed {
            message: format!("address \"{}\" is not an IP address", settings.host),
            details: vec!["use 127.0.0.1 for this machine only, or 0.0.0.0 for the network".to_owned()],
            busy_port: None,
        })?;
        let environment: BTreeMap<String, String> = match &settings.environment {
            Some(name) => read_environment(&self.root, Some(name))
                .map_err(failed)?
                .values
                .into_iter()
                .collect(),
            None => Default::default(),
        };

        let calls = Arc::new(Gather::<CapturedCall>::default());
        let lines = Arc::new(Gather::<LogRecord>::default());
        let kept_calls = Arc::new(Mutex::new(Kept::default()));
        let logs = {
            let lines = Arc::clone(&lines);
            Arc::new(LogRing::new(Some(Arc::new(move |record: &LogRecord| {
                lines.push(record.clone());
            }))))
        };
        let keeper = Arc::new(PushKeeper::new(key, Arc::clone(&self.post), kept));
        let sink: Arc<dyn CaptureSink> = Arc::new(CallSink {
            kept: Arc::clone(&kept_calls),
            calls: Arc::clone(&calls),
        });
        let options = |port: MockPort| CodeMockOptions {
            host,
            port,
            scenario: settings.scenario.clone(),
            environment: environment.clone(),
            log: Arc::clone(&logs) as Arc<dyn MockLog>,
            keeper: Some(Arc::clone(&keeper) as Arc<dyn StateKeeper>),
            ..CodeMockOptions::default()
        };
        let port = settings.port.map_or(MockPort::Manifest, MockPort::Fixed);
        let mut moved_from = None;
        let handle = match CodeMockServer::start(&self.root, &mock, options(port), Arc::clone(&sink)) {
            Ok(handle) => handle,
            Err(error) if remembered && is_busy(&error, settings.port) => {
                moved_from = settings.port;
                CodeMockServer::start(&self.root, &mock, options(MockPort::Any), Arc::clone(&sink)).map_err(failed)?
            }
            Err(error) => {
                let busy_port = settings.port.filter(|_| is_busy(&error, settings.port));
                return Err(CodeMockState::Failed {
                    message: error.message,
                    details: error.details,
                    busy_port,
                });
            }
        };
        let session = format!(
            "{SESSION_PREFIX}{}-{}",
            now_ms(),
            self.sessions.fetch_add(1, Ordering::Relaxed) + 1
        );
        let pumps = vec![
            {
                let calls = Arc::clone(&calls);
                let post = Arc::clone(&self.post);
                let (mock, session) = (key.to_owned(), session.clone());
                std::thread::spawn(move || {
                    calls.pump(|chunk| {
                        post(EnginePush::CodeMockCalls {
                            mock: mock.clone(),
                            session: session.clone(),
                            calls: chunk,
                        });
                    });
                })
            },
            {
                let lines = Arc::clone(&lines);
                let post = Arc::clone(&self.post);
                let mock = key.to_owned();
                std::thread::spawn(move || {
                    lines.pump(|records| {
                        post(EnginePush::CodeMockLogs {
                            mock: mock.clone(),
                            records,
                        });
                    });
                })
            },
        ];
        let state = CodeMockState::Listening {
            address: handle.address().to_string(),
            session,
            scenario: handle.default_scenario().to_owned(),
            moved_from,
        };
        let running = Running {
            handle,
            calls,
            lines,
            pumps,
            keeper,
            fingerprint: Fingerprint::of(&mock),
        };
        Ok((running, logs, kept_calls, state))
    }

    /// Stops `key` after the calls in flight finish; their captures still arrive.
    pub fn stop(&self, key: &str) -> CodeMockState {
        let running = {
            let mut mocks = lock(&self.mocks);
            let Some(known) = mocks.get_mut(key) else {
                return CodeMockState::Stopped;
            };
            known.state = CodeMockState::Stopped;
            known.running.take()
        };
        if let Some(running) = running {
            finish(running);
            self.publish(key, &CodeMockState::Stopped);
        }
        CodeMockState::Stopped
    }

    /// Stops every running mock: the host is going.
    pub fn stop_all(&self) {
        let keys: Vec<String> = lock(&self.mocks)
            .iter()
            .filter(|(_, mock)| mock.running.is_some())
            .map(|(key, _)| key.clone())
            .collect();
        for key in keys {
            self.stop(&key);
        }
    }

    pub fn status(&self, key: &str) -> CodeMockStatus {
        let mocks = lock(&self.mocks);
        let Some(known) = mocks.get(key) else {
            return CodeMockStatus::default();
        };
        CodeMockStatus {
            state: known.state.clone(),
            calls: lock(&known.kept).calls.iter().cloned().map(mock_summary).collect(),
            logs: known.logs.after(None),
        }
    }

    pub fn call(&self, key: &str, id: u64) -> Result<CapturedCall, EngineError> {
        lock(&self.mocks)
            .get(key)
            .and_then(|known| lock(&known.kept).calls.iter().find(|call| call.id == id).cloned())
            .map(mock_preview)
            .ok_or_else(|| EngineError {
                message: format!("mock call {id} is not kept"),
                details: vec![NOT_KEPT_DETAIL.to_owned()],
                exit_code: 1,
            })
    }

    /// `f` of the running mock, or `None` when it does not run and the shell answers from history.
    fn running<T>(&self, key: &str, f: impl FnOnce(&Running) -> T) -> Option<T> {
        lock(&self.mocks)
            .get(key)
            .and_then(|known| known.running.as_ref())
            .map(f)
    }

    /// The running mock's values, the shared session's first; `None` when it does not run.
    fn state_values(&self, key: &str, session: Option<&str>) -> Option<Vec<MockStateValue>> {
        self.running(key, |running| {
            let store = running.handle.state();
            let store = lock(&store);
            let sessions = match session {
                Some(session) => vec![session.to_owned()],
                None => store.sessions(),
            };
            sessions
                .iter()
                .flat_map(|session| {
                    store.values(session).into_iter().flat_map(move |values| {
                        values.iter().map(move |(key, value)| {
                            let text = value.to_string();
                            let (changed_at, caused_by) = running.keeper.meta(session, key);
                            MockStateValue {
                                session: session.clone(),
                                key: key.clone(),
                                size: text.len() as u64,
                                value: text,
                                changed_at,
                                caused_by,
                            }
                        })
                    })
                })
                .collect()
        })
    }

    fn source(&self, key: &str, scenario: Option<&str>) -> Result<Value, EngineError> {
        let ws = self.workspace().map_err(engine_error)?;
        let summary = code_mock_by_key(&ws, key).map_err(engine_error)?;
        let (file, text) = read_scenario(&summary.mock, scenario).map_err(engine_error)?;
        to_value(&CodeMockSource { file, text })
    }

    /// Writes the script, then reloads a running mock at once rather than when the watcher
    /// notices, so the answer comes after the new handler is in.
    fn save(&self, key: &str, scenario: Option<&str>, text: &str) -> Result<Value, EngineError> {
        let ws = self.workspace().map_err(engine_error)?;
        let summary = code_mock_by_key(&ws, key).map_err(engine_error)?;
        let file = write_scenario(&summary.mock, scenario, text).map_err(engine_error)?;
        self.reload();
        to_value(&CodeMockSource {
            file,
            text: text.to_owned(),
        })
    }

    fn edited(&self, written: Result<MockSummary, PremanError>) -> Result<Value, EngineError> {
        let summary = written.map_err(engine_error)?;
        self.reload();
        let state = lock(&self.mocks)
            .get(&summary.mock.key)
            .map(|mock| mock.state.clone())
            .unwrap_or_default();
        to_value(&view(&summary, state))
    }

    /// The workspace changed: the list goes out when a mock changed, and a running mock whose
    /// manifest or scripts changed loads them again, keeping the old realm when they fail
    /// (decision 19). A mock whose folder went stops.
    pub fn reload(&self) {
        let Ok(list) = self.list() else {
            return;
        };
        let changed = {
            let mut listed = lock(&self.listed);
            let changed = listed.as_ref() != Some(&list);
            *listed = Some(list.clone());
            changed
        };
        if changed {
            (self.post)(EnginePush::CodeMocks { list });
        }
        let Ok(report) = self.workspace().and_then(|ws| report_of(&ws)) else {
            return;
        };
        let keys: Vec<String> = lock(&self.mocks)
            .iter()
            .filter(|(_, mock)| mock.running.is_some())
            .map(|(key, _)| key.clone())
            .collect();
        for key in keys {
            let Some(summary) = report.mocks.iter().find(|summary| summary.mock.key == key) else {
                self.stop(&key);
                continue;
            };
            let fresh = Fingerprint::of(&summary.mock);
            let mut mocks = lock(&self.mocks);
            let Some(known) = mocks.get_mut(&key) else {
                continue;
            };
            let Some(running) = known.running.as_mut() else {
                continue;
            };
            if running.fingerprint == fresh {
                continue;
            }
            running.fingerprint = fresh;
            let reloaded = running.handle.reload(&summary.mock);
            let logs = Arc::clone(&known.logs);
            drop(mocks);
            let note = match reloaded {
                Ok(()) => ScriptNote {
                    kind: "info".to_owned(),
                    text: RELOADED.to_owned(),
                    detail: None,
                },
                Err(error) => ScriptNote {
                    kind: "error".to_owned(),
                    text: error.message,
                    detail: None,
                },
            };
            logs.note(&note);
        }
    }

    fn publish(&self, key: &str, state: &CodeMockState) {
        (self.post)(EnginePush::CodeMockState {
            mock: key.to_owned(),
            state: state.clone(),
        });
    }

    fn say(&self, key: &str, state: &CodeMockState) {
        let line = match state {
            CodeMockState::Listening {
                address,
                scenario,
                moved_from,
                ..
            } => {
                let moved = moved_from.map_or_else(String::new, |port| format!(", port {port} was busy"));
                (
                    Level::Info,
                    format!("code mock {key} listens on {address} (scenario {scenario}{moved})"),
                )
            }
            CodeMockState::Failed { message, .. } => (Level::Warn, format!("code mock {key} did not start: {message}")),
            CodeMockState::Stopped => return,
        };
        eprintln!("{}", tag_line(line.0, &line.1));
    }
}

impl Drop for CodeMockHost {
    fn drop(&mut self) {
        let running: Vec<Running> = self
            .mocks
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .values_mut()
            .filter_map(|mock| mock.running.take())
            .collect();
        running.into_iter().for_each(finish);
    }
}

fn finish(running: Running) {
    let stopped = running.handle.stop(Duration::from_millis(MOCK_DRAIN_MS));
    running.calls.finish();
    running.lines.finish();
    for pump in running.pumps {
        let _ = pump.join();
    }
    if stopped.dropped_captures > 0 {
        eprintln!(
            "{}",
            tag_line(
                Level::Info,
                &format!("a code mock stopped with {} calls not shown", stopped.dropped_captures)
            )
        );
    }
}

fn failed(error: PremanError) -> CodeMockState {
    CodeMockState::Failed {
        message: error.message,
        details: error.details,
        busy_port: None,
    }
}

/// The mock as the window lists it.
fn view(summary: &MockSummary, state: CodeMockState) -> CodeMock {
    let mock = &summary.mock;
    let needs_node = summary
        .needs_node
        .first()
        .map(|site| format!("require(\"{}\") at {}:{}", site.module, site.file, site.line));
    let mut warnings = mock.warnings.clone();
    warnings.extend(
        mock.ignored
            .iter()
            .map(|key| format!("{key} is Postman's: preman does not run it")),
    );
    warnings.extend(
        summary
            .unknown_conditions
            .iter()
            .map(|condition| format!("condition {condition} is not one preman applies")),
    );
    CodeMock {
        key: mock.key.clone(),
        name: mock.name.clone(),
        title: mock.title.clone(),
        folder: mock.folder.clone(),
        file: mock.default_scenario().file.clone(),
        scenarios: mock
            .scenarios
            .iter()
            .map(|scenario| CodeMockScenario {
                name: scenario.name.clone(),
                file: scenario.file.clone(),
                default: scenario.default,
                missing: scenario.missing,
                conditions: conditions(&scenario.conditions),
            })
            .collect(),
        endpoints: mock
            .endpoints
            .iter()
            .map(|endpoint| CodeMockEndpoint {
                method: endpoint.method.clone(),
                path: endpoint.path.clone(),
                line: endpoint.line,
            })
            .collect(),
        needs_node,
        port: mock.port,
        enable_session: mock.enable_session,
        dependency: mock.dependency,
        warnings,
        state,
    }
}

/// A scenario's conditions in a few words each: `latency 300 ms`, `error 503`.
fn conditions(value: &Value) -> Vec<String> {
    let Some(map) = value.as_object() else {
        return Vec::new();
    };
    map.iter()
        .map(|(name, condition)| {
            let number = |key: &str| condition.get(key).and_then(Value::as_f64);
            match name.as_str() {
                "latency" => number("delay_ms").map_or_else(|| name.clone(), |ms| format!("latency {ms} ms")),
                "rate_limit" => {
                    number("requests_per_minute").map_or_else(|| name.clone(), |rate| format!("rate limit {rate}/min"))
                }
                "chaos" => number("failure_rate").map_or_else(|| name.clone(), |rate| format!("chaos {rate}%")),
                "error" => number("status_code").map_or_else(|| name.clone(), |status| format!("error {status}")),
                _ => name.clone(),
            }
        })
        .collect()
}

/// Keeps a call for the window and hands it to the pump.
struct CallSink {
    kept: Arc<Mutex<Kept>>,
    calls: Arc<Gather<CapturedCall>>,
}

impl CaptureSink for CallSink {
    fn captured(&self, call: CapturedCall) {
        lock(&self.kept).push(call.clone());
        self.calls.push(call);
    }
}

/// The state the shell handed over at start, and each change pushed back for it to keep; it also
/// remembers when each value changed and which call changed it, which the store does not.
struct PushKeeper {
    mock: String,
    post: Post,
    kept: Vec<KeptValue>,
    meta: Mutex<HashMap<(String, String), Changed>>,
}

/// When a session's key last changed, and the call that changed it.
type Changed = (u64, Option<String>);

impl PushKeeper {
    fn new(mock: &str, post: Post, kept: &[MockStateValue]) -> Self {
        let meta = kept
            .iter()
            .map(|value| {
                (
                    (value.session.clone(), value.key.clone()),
                    (value.changed_at, value.caused_by.clone()),
                )
            })
            .collect();
        let kept = kept
            .iter()
            .filter_map(|value| {
                Some(KeptValue {
                    session: value.session.clone(),
                    key: value.key.clone(),
                    value: serde_json::from_str(&value.value).ok()?,
                })
            })
            .collect();
        PushKeeper {
            mock: mock.to_owned(),
            post,
            kept,
            meta: Mutex::new(meta),
        }
    }

    fn meta(&self, session: &str, key: &str) -> (u64, Option<String>) {
        lock(&self.meta)
            .get(&(session.to_owned(), key.to_owned()))
            .cloned()
            .unwrap_or_default()
    }
}

impl StateKeeper for PushKeeper {
    fn kept(&self) -> Vec<KeptValue> {
        self.kept.clone()
    }

    fn changed(&self, change: &StateChange) {
        let at = now_ms();
        {
            let mut meta = lock(&self.meta);
            match (&change.key, &change.value) {
                (Some(key), Some(_)) => {
                    meta.insert((change.session.clone(), key.clone()), (at, change.caused_by.clone()));
                }
                (Some(key), None) => {
                    meta.remove(&(change.session.clone(), key.clone()));
                }
                (None, _) => meta.retain(|(session, _), _| session != &change.session),
            }
        }
        (self.post)(EnginePush::CodeMockStateChanged {
            mock: self.mock.clone(),
            change: MockStateChange {
                session: change.session.clone(),
                key: change.key.clone(),
                value: change.value.as_ref().map(Value::to_string),
                at,
                caused_by: change.caused_by.clone(),
            },
        });
    }
}

/// Items gathered into pushes of at most [`MOCK_FLUSH_MAX`], one per [`MOCK_FLUSH`] (record 052).
struct Gather<T> {
    batch: Mutex<(Vec<T>, bool)>,
    wake: Condvar,
}

impl<T> Default for Gather<T> {
    fn default() -> Self {
        Gather {
            batch: Mutex::new((Vec::new(), false)),
            wake: Condvar::new(),
        }
    }
}

impl<T: Clone> Gather<T> {
    fn push(&self, item: T) {
        lock(&self.batch).0.push(item);
        self.wake.notify_one();
    }

    fn finish(&self) {
        lock(&self.batch).1 = true;
        self.wake.notify_one();
    }

    fn pump(&self, flush: impl Fn(Vec<T>)) {
        loop {
            let batch = lock(&self.batch);
            let batch = self
                .wake
                .wait_while(batch, |(items, finished)| items.is_empty() && !*finished)
                .unwrap_or_else(PoisonError::into_inner);
            let finished = batch.1;
            drop(batch);
            if !finished {
                // A burst lands in one push rather than one per item.
                std::thread::sleep(MOCK_FLUSH);
            }
            let items = std::mem::take(&mut lock(&self.batch).0);
            for chunk in items.chunks(MOCK_FLUSH_MAX) {
                flush(chunk.to_vec());
            }
            if finished && lock(&self.batch).0.is_empty() {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_conditions_when_described_then_each_is_a_few_words() {
        let value = serde_json::json!({
            "latency": { "delay_ms": 300 },
            "error": { "status_code": 503 },
            "chaos": { "failure_rate": 20 },
            "rate_limit": { "requests_per_minute": 5 },
            "custom": {}
        });
        assert_eq!(
            conditions(&value),
            ["latency 300 ms", "error 503", "chaos 20%", "rate limit 5/min", "custom"]
        );
    }

    #[test]
    fn given_a_burst_when_gathered_then_pushes_carry_at_most_the_flush_max() {
        let gather = Gather::<u32>::default();
        for n in 0..=(MOCK_FLUSH_MAX as u32) {
            gather.push(n);
        }
        gather.finish();
        let sizes = Mutex::new(Vec::new());
        gather.pump(|chunk| lock(&sizes).push(chunk.len()));
        assert_eq!(*lock(&sizes), [MOCK_FLUSH_MAX, 1]);
    }

    mod host {
        use std::io::{Read, Write};
        use std::net::TcpStream;
        use std::path::Path;
        use std::sync::mpsc;
        use std::time::Instant;

        use protocol::{EngineRequest, EngineResponse};

        use super::*;
        use crate::engine_host::{HostCall, InProcess};
        use crate::hosts::Reply;
        use crate::live::tests::copy;

        const WAIT: Duration = Duration::from_secs(20);
        const CART: &str = "0b6f2a8e-5d3c-4f7a-9a51-2e8c1d4b7f60";

        fn workspace() -> (tempfile::TempDir, String) {
            let dir = tempfile::tempdir().unwrap();
            let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/http-ws");
            copy(&source, dir.path());
            let root = dir.path().canonicalize().unwrap().to_string_lossy().into_owned();
            (dir, root)
        }

        fn host(root: &str) -> (InProcess, mpsc::Receiver<EnginePush>) {
            let (sender, receiver) = mpsc::channel();
            let sender = Mutex::new(sender);
            let post: Post = Arc::new(move |push| {
                let _ = lock(&sender).send(push);
            });
            (InProcess::new(root, post).unwrap(), receiver)
        }

        fn engine<T: serde::de::DeserializeOwned>(host: &InProcess, call: EngineCall) -> Result<T, EngineError> {
            match host.call(HostCall::Engine {
                request: EngineRequest { id: 1, call },
            }) {
                Some(Reply::Json(text)) => serde_json::from_str::<EngineResponse>(&text).unwrap().into_result(),
                _ => panic!("no answer"),
            }
        }

        fn start(host: &InProcess, kept: Vec<MockStateValue>) -> String {
            let state: CodeMockState = engine(
                host,
                EngineCall::CodeMockStart {
                    mock: CART.to_owned(),
                    settings: CodeMockSettings {
                        port: Some(0),
                        ..CodeMockSettings::default()
                    },
                    remembered: false,
                    kept,
                },
            )
            .unwrap();
            state.address().unwrap_or_else(|| panic!("{state:?}")).to_owned()
        }

        /// The raw answer to one call: its status line, headers and body.
        fn send(address: &str, method: &str, path: &str, body: &str) -> String {
            let mut stream = TcpStream::connect(address).unwrap();
            write!(
                stream,
                "{method} {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            let mut answer = String::new();
            stream.read_to_string(&mut answer).unwrap();
            answer
        }

        /// The pushes until `done` accepts the ones seen so far, each kept for the test to look at.
        fn until(receiver: &mpsc::Receiver<EnginePush>, done: impl Fn(&[EnginePush]) -> bool) -> Vec<EnginePush> {
            let deadline = Instant::now() + WAIT;
            let mut seen = Vec::new();
            while let Some(left) = deadline.checked_duration_since(Instant::now()) {
                let Ok(push) = receiver.recv_timeout(left) else { break };
                seen.push(push);
                if done(&seen) {
                    return seen;
                }
            }
            panic!("the push never came: {seen:?}");
        }

        #[test]
        fn given_cart_mock_when_started_and_called_then_calls_state_and_lines_are_pushed() {
            let (_dir, root) = workspace();
            let (host, receiver) = host(&root);

            let listed: CodeMockList = engine(&host, EngineCall::CodeMocks).unwrap();
            assert_eq!(listed.mocks[0].name, "cart-api");
            assert_eq!(listed.mocks[0].state, CodeMockState::Stopped);
            let address = start(&host, Vec::new());
            let answer = send(&address, "POST", "/cart/items", r#"{"sku":"a1"}"#);
            assert!(answer.starts_with("HTTP/1.1 201"), "{answer}");

            // The call's capture and the listen line travel on their own 32 ms ticks, in either
            // order; a line written during a call goes with the call (decision 17).
            let port = address.rsplit(':').next().unwrap().to_owned();
            let captured = |push: &EnginePush| match push {
                EnginePush::CodeMockCalls { calls, .. } => calls.iter().any(|call| {
                    matches!(&call.answer, protocol::mock::AnswerKind::Script(told)
                        if told.notes.iter().any(|note| note.text == "added a1"))
                }),
                _ => false,
            };
            let logged = |push: &EnginePush| match push {
                EnginePush::CodeMockLogs { records, .. } => records
                    .iter()
                    .any(|record| record.note.text == format!("cart-api on {port}")),
                _ => false,
            };
            let pushes = until(&receiver, |seen| seen.iter().any(captured) && seen.iter().any(logged));
            let changed = pushes.iter().find_map(|push| match push {
                EnginePush::CodeMockStateChanged { mock, change } => Some((mock, change)),
                _ => None,
            });
            let (mock, change) = changed.expect("the state change was pushed");
            assert_eq!(mock, CART);
            assert_eq!(change.key.as_deref(), Some("cart"));
            assert_eq!(change.value.as_deref(), Some(r#"[{"sku":"a1","qty":1}]"#));
            assert_eq!(change.caused_by.as_deref(), Some("POST /cart/items"));
            let status: CodeMockStatus = engine(&host, EngineCall::CodeMockStatus { mock: CART.to_owned() }).unwrap();
            assert_eq!(status.calls.len(), 1);
            let call: CapturedCall = engine(
                &host,
                EngineCall::CodeMockCall {
                    mock: CART.to_owned(),
                    call_id: status.calls[0].id,
                },
            )
            .unwrap();
            assert_eq!(call.body, r#"{"sku":"a1"}"#);
            let values: Option<Vec<MockStateValue>> = engine(
                &host,
                EngineCall::CodeMockStateRead {
                    mock: CART.to_owned(),
                    session: None,
                },
            )
            .unwrap();
            assert_eq!(values.unwrap()[0].key, "cart");
            let cleared: usize = engine(
                &host,
                EngineCall::CodeMockStateClear {
                    mock: CART.to_owned(),
                    session: None,
                },
            )
            .unwrap();
            assert_eq!(cleared, 1);
            let stopped: CodeMockState = engine(&host, EngineCall::CodeMockStop { mock: CART.to_owned() }).unwrap();
            assert_eq!(stopped, CodeMockState::Stopped);
            let after: Option<Vec<MockStateValue>> = engine(
                &host,
                EngineCall::CodeMockStateRead {
                    mock: CART.to_owned(),
                    session: None,
                },
            )
            .unwrap();
            assert_eq!(after, None, "a stopped mock leaves its state to the shell's history");
            assert!(TcpStream::connect(&address).is_err(), "the port is free again");
        }

        #[test]
        fn given_kept_values_when_started_then_the_script_reads_them() {
            let (_dir, root) = workspace();
            let (host, _receiver) = host(&root);
            let kept = vec![MockStateValue {
                session: "shared".to_owned(),
                key: "cart".to_owned(),
                value: r#"[{"sku":"k9","qty":2}]"#.to_owned(),
                size: 22,
                changed_at: 1,
                caused_by: None,
            }];

            let address = start(&host, kept);
            let answer = send(&address, "GET", "/cart", "");

            assert!(answer.ends_with(r#"{"items":[{"sku":"k9","qty":2}]}"#), "{answer}");
        }

        #[test]
        fn given_a_running_mock_when_its_script_is_saved_then_the_next_call_gets_the_new_handler() {
            let (_dir, root) = workspace();
            let (host, _receiver) = host(&root);
            let address = start(&host, Vec::new());
            let script = "require('http').createServer((req, res) => res.end('v2')).listen(process.env.PORT);\n";

            let saved: CodeMockSource = engine(
                &host,
                EngineCall::CodeMockSave {
                    mock: CART.to_owned(),
                    scenario: None,
                    text: script.to_owned(),
                },
            )
            .unwrap();
            let answer = send(&address, "GET", "/cart", "");

            assert_eq!(saved.file, "postman/mocks/cart-api/default.js");
            assert!(answer.ends_with("\r\n\r\nv2"), "{answer}");
            let source: CodeMockSource = engine(
                &host,
                EngineCall::CodeMockSource {
                    mock: CART.to_owned(),
                    scenario: None,
                },
            )
            .unwrap();
            assert_eq!(source.text, script);
        }

        #[test]
        fn given_new_mock_and_scenario_when_made_then_the_list_push_names_them() {
            let (_dir, root) = workspace();
            let (host, receiver) = host(&root);
            let _: CodeMockList = engine(&host, EngineCall::CodeMocks).unwrap();

            let made: CodeMock = engine(
                &host,
                EngineCall::CodeMockCreate {
                    name: "Orders API".to_owned(),
                },
            )
            .unwrap();
            let added: CodeMock = engine(
                &host,
                EngineCall::CodeMockAddScenario {
                    mock: made.key.clone(),
                    name: "slow".to_owned(),
                },
            )
            .unwrap();

            assert_eq!(made.name, "orders-api");
            let names: Vec<&str> = added.scenarios.iter().map(|scenario| scenario.name.as_str()).collect();
            assert_eq!(names, ["default", "slow"]);
            until(&receiver, |seen| {
                seen.iter().any(|push| match push {
                    EnginePush::CodeMocks { list } => list
                        .mocks
                        .iter()
                        .any(|mock| mock.name == "orders-api" && mock.scenarios.len() == 2),
                    _ => false,
                })
            });
        }
    }
}
