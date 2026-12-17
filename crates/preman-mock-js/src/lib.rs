//! Postman's code mocks on preman's listener (record 126): the mock's script runs in preman's
//! QuickJS sandbox on its own thread, and the listener, its refusals, the journal and the captures
//! are `preman-mock`'s, as for the example mock.
//!
//! - `state`: `pm.state`, one copy per session.
//! - `scenario`: which scenario and session answer a call, and the scenario's conditions.
//! - `runner`: the thread the realm lives on.
//! - `log`: the lines a mock writes outside a call.

pub mod log;
pub mod scenario;
pub mod state;

mod runner;

use std::collections::{BTreeMap, HashMap};
use std::net::{IpAddr, SocketAddr};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use preman_errors::{Exit, PremanError};
use preman_mock::answer::ANSWER_SCRIPT;
use preman_mock::{
    Answer, AnswerKind, Answerer, Answering, CaptureSink, DEFAULT_HOST, MockCall, MockConfig,
    MockHandle, MockServer, RouteTable, SCENARIO_HEADER as ANSWERED_SCENARIO_HEADER, ScriptAnswer,
    ScriptEnd, ScriptNote, Stopped, UNKNOWN_SCENARIO_HEADER,
};
use preman_scripts::mock::{MOCK_CALL_TIMEOUT, MockEnd, MockNote, MockRealmOptions, MockRequest};
use preman_scripts::modules::mock_can_require;
use preman_workspace::mocks::{CodeMock, FIRST_AUTO_PORT};
use serde_json::json;
use tokio::sync::oneshot;

use crate::runner::{Job, Outcome, Runner};
use crate::scenario::{Conditions, Dice, RateWindow, SCENARIO_HEADER, header, inject, session_of};
use crate::state::{StateChange, StateKeeper, StateStore};

pub use preman_scripts::mock::SHARED_SESSION;

/// How many ports past [`FIRST_AUTO_PORT`] a mock without a port tries before the OS picks one.
const AUTO_PORT_TRIES: u16 = 100;
/// The notes one call keeps; past either limit they are counted, not kept.
pub const CALL_NOTES_MAX: usize = 200;
pub const CALL_NOTES_BYTES: usize = 64 * 1024;
const RUNNER_THREAD: &str = "preman-code-mock";
const RETRY_AFTER: &str = "retry-after";
const DROPPED_HANDLER_HEADERS: [&str; 3] = ["content-length", "transfer-encoding", "connection"];
const HANDLER_ERROR: &str = "Handler error";
const NO_ANSWER: &str = "Handler did not respond";
const MISSING_HANDLER: &str = "scenario_handler_missing";
const STOPPED_STATUS: u16 = 503;
const ERROR_STATUS: u16 = 500;
const NO_ANSWER_STATUS: u16 = 504;

/// Where a code mock's lines go when no call is running: what its file wrote as it loaded, its
/// timers, a reload.
pub trait MockLog: Send + Sync {
    fn note(&self, note: &ScriptNote);
}

/// A log that keeps nothing.
pub struct Quiet;

impl MockLog for Quiet {
    fn note(&self, _: &ScriptNote) {}
}

/// Which port a code mock listens on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MockPort {
    /// The manifest's `port`; without one the first free port from 4500, as Postman picks.
    #[default]
    Manifest,
    Fixed(u16),
    /// Whatever port the OS gives.
    Any,
}

#[derive(Clone)]
pub struct CodeMockOptions {
    pub host: IpAddr,
    pub port: MockPort,
    /// The scenario calls without `x-mock-scenario` get; the manifest's default when `None`.
    pub scenario: Option<String>,
    /// Seeds `chaos`, so a run fails the same calls again.
    pub seed: Option<u64>,
    pub environment: BTreeMap<String, String>,
    pub globals: BTreeMap<String, String>,
    /// How long the script may run without yielding.
    pub timeout: Duration,
    /// How long a call may wait on the handler's timers.
    pub call_timeout: Duration,
    pub log: Arc<dyn MockLog>,
    /// The store `pm.state` starts from; when `None`, what `keeper` kept, else an empty one.
    pub state: Option<Arc<Mutex<StateStore>>>,
    /// Keeps the state past the process: read at start, told each change.
    pub keeper: Option<Arc<dyn StateKeeper>>,
}

impl Default for CodeMockOptions {
    fn default() -> Self {
        CodeMockOptions {
            host: DEFAULT_HOST,
            port: MockPort::Manifest,
            scenario: None,
            seed: None,
            environment: BTreeMap::new(),
            globals: BTreeMap::new(),
            timeout: Duration::from_millis(preman_scripts::DEFAULT_TIMEOUT_MS),
            call_timeout: MOCK_CALL_TIMEOUT,
            log: Arc::new(Quiet),
            state: None,
            keeper: None,
        }
    }
}

/// What the answerer needs of the mock, swapped whole on a reload.
struct Plan {
    name: String,
    key: String,
    scenarios: Vec<(String, Conditions)>,
    enable_session: bool,
}

impl Plan {
    fn of(mock: &CodeMock) -> Plan {
        Plan {
            name: mock.name.clone(),
            key: mock.key.clone(),
            scenarios: mock
                .scenarios
                .iter()
                .map(|s| (s.name.clone(), Conditions::of(&s.conditions)))
                .collect(),
            enable_session: mock.enable_session,
        }
    }

    fn conditions(&self, scenario: &str) -> Conditions {
        self.scenarios
            .iter()
            .find(|(name, _)| name == scenario)
            .map(|(_, conditions)| conditions.clone())
            .unwrap_or_default()
    }
}

struct ScriptAnswerer {
    plan: RwLock<Arc<Plan>>,
    default: String,
    jobs: Mutex<Sender<Job>>,
    windows: Mutex<HashMap<String, RateWindow>>,
    dice: Mutex<Dice>,
    call_timeout: Duration,
    script_timeout: Duration,
}

impl Answerer for ScriptAnswerer {
    fn answer(&self, call: MockCall) -> Answering {
        let plan = Arc::clone(&self.plan.read().unwrap_or_else(PoisonError::into_inner));
        let asked = header(&call.headers, SCENARIO_HEADER)
            .map(str::trim)
            .filter(|name| !name.is_empty());
        let known = |name: &str| plan.scenarios.iter().any(|(known, _)| known == name);
        let (scenario, unknown) = match asked {
            Some(name) if known(name) => (name.to_string(), None),
            Some(name) => (self.default.clone(), Some(name.to_string())),
            None => (self.default.clone(), None),
        };
        let session = session_of(&call.headers, plan.enable_session);
        let conditions = plan.conditions(&scenario);
        let injected = {
            let mut windows = self.windows.lock().unwrap_or_else(PoisonError::into_inner);
            let mut dice = self.dice.lock().unwrap_or_else(PoisonError::into_inner);
            let window = windows.entry(scenario.clone()).or_default();
            inject(&scenario, &conditions, window, &mut dice, Instant::now())
        };
        let mut told = ScriptAnswer {
            mock: plan.name.clone(),
            key: plan.key.clone(),
            scenario: scenario.clone(),
            unknown_scenario: unknown,
            session: session.clone(),
            delay_ms: conditions.latency.map(millis),
            ..ScriptAnswer::default()
        };
        let latency = conditions.latency;
        if let Some(injected) = injected {
            told.end = Some(match injected.retry_after {
                Some(_) => ScriptEnd::RateLimited {
                    requests_per_minute: conditions.rate_limit.unwrap_or_default(),
                },
                None => ScriptEnd::Injected {
                    condition: injected.condition.to_string(),
                    status: injected.status,
                },
            });
            let mut answer = Answer::json(injected.status, &injected.body, ANSWER_SCRIPT);
            if let Some(seconds) = injected.retry_after {
                answer
                    .headers
                    .push((RETRY_AFTER.to_string(), seconds.to_string()));
            }
            return Box::pin(async move {
                if let Some(delay) = latency {
                    tokio::time::sleep(delay).await;
                }
                finish(answer, told)
            });
        }

        let url = if call.query.is_empty() {
            call.path.clone()
        } else {
            format!("{}?{}", call.path, call.query)
        };
        let request = MockRequest {
            scenario,
            session,
            method: call.method,
            url,
            headers: call.headers,
            body: call.body.to_vec(),
            remote_address: call.remote.ip().to_string(),
            remote_port: call.remote.port(),
        };
        let (reply, outcome) = oneshot::channel();
        let sent = self
            .jobs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .send(Job::Call { request, reply });
        let limits = Limits {
            call_ms: millis(self.call_timeout),
            script_ms: millis(self.script_timeout),
        };
        Box::pin(async move {
            let answer = match (sent, outcome.await) {
                (Ok(()), Ok(outcome)) => answer_of(outcome, &mut told, limits),
                _ => Answer::json(
                    STOPPED_STATUS,
                    &json!({ "error": "The mock is stopping" }),
                    ANSWER_SCRIPT,
                ),
            };
            if let Some(delay) = latency {
                tokio::time::sleep(delay).await;
            }
            finish(answer, told)
        })
    }
}

#[derive(Clone, Copy)]
struct Limits {
    call_ms: u64,
    script_ms: u64,
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

fn answer_of(outcome: Outcome, told: &mut ScriptAnswer, limits: Limits) -> Answer {
    let (end, notes) = match outcome {
        Outcome::Ended(report) => (report.end, report.notes),
        Outcome::LoadFailed {
            message,
            missing,
            notes,
        } => {
            keep_notes(told, notes);
            let body = if missing {
                json!({ "error": MISSING_HANDLER, "scenario": told.scenario, "message": message })
            } else {
                json!({ "error": HANDLER_ERROR, "message": message })
            };
            told.end = Some(ScriptEnd::LoadFailed { message });
            return Answer::json(ERROR_STATUS, &body, ANSWER_SCRIPT);
        }
    };
    keep_notes(told, notes);
    let handler_error = |message: &str| {
        Answer::json(
            ERROR_STATUS,
            &json!({ "error": HANDLER_ERROR, "message": message }),
            ANSWER_SCRIPT,
        )
    };
    match end {
        MockEnd::Answered(response) => {
            let headers = response
                .headers
                .into_iter()
                .filter(|(key, _)| {
                    !DROPPED_HANDLER_HEADERS
                        .iter()
                        .any(|dropped| key.eq_ignore_ascii_case(dropped))
                })
                .collect();
            Answer::new(response.status, headers, response.body, ANSWER_SCRIPT)
        }
        MockEnd::Failed { message, stack } => {
            let answer = handler_error(&message);
            told.end = Some(ScriptEnd::HandlerError { message, stack });
            answer
        }
        MockEnd::NoAnswer => {
            told.end = Some(ScriptEnd::NoAnswer);
            Answer::json(
                NO_ANSWER_STATUS,
                &json!({ "error": NO_ANSWER }),
                ANSWER_SCRIPT,
            )
        }
        MockEnd::TimedOut => {
            told.end = Some(ScriptEnd::TimedOut { ms: limits.call_ms });
            Answer::json(
                NO_ANSWER_STATUS,
                &json!({ "error": NO_ANSWER, "timeoutMs": limits.call_ms }),
                ANSWER_SCRIPT,
            )
        }
        MockEnd::Interrupted => {
            told.end = Some(ScriptEnd::Interrupted {
                ms: limits.script_ms,
            });
            handler_error("the script ran past its time and was stopped")
        }
        MockEnd::OutOfMemory => {
            told.end = Some(ScriptEnd::OutOfMemory);
            handler_error("the script ran out of memory")
        }
    }
}

/// Keeps the call's notes up to [`CALL_NOTES_MAX`] and [`CALL_NOTES_BYTES`]; the rest are counted.
fn keep_notes(told: &mut ScriptAnswer, notes: Vec<MockNote>) {
    let mut bytes: usize = told
        .notes
        .iter()
        .map(|n| n.text.len() + n.detail.as_ref().map_or(0, String::len))
        .sum();
    for note in notes {
        let weight = note.text.len() + note.detail.as_ref().map_or(0, String::len);
        if told.notes.len() >= CALL_NOTES_MAX || bytes + weight > CALL_NOTES_BYTES {
            told.notes_dropped += 1;
            continue;
        }
        bytes += weight;
        told.notes.push(script_note(note));
    }
}

fn finish(mut answer: Answer, told: ScriptAnswer) -> (Answer, AnswerKind) {
    answer
        .headers
        .push((ANSWERED_SCENARIO_HEADER.to_string(), told.scenario.clone()));
    if let Some(asked) = &told.unknown_scenario {
        answer
            .headers
            .push((UNKNOWN_SCENARIO_HEADER.to_string(), asked.clone()));
    }
    (answer, AnswerKind::Script(Box::new(told)))
}

pub(crate) fn script_note(note: MockNote) -> ScriptNote {
    ScriptNote {
        kind: note.kind,
        text: note.text,
        detail: note.detail,
    }
}

/// A running code mock.
pub struct CodeMockHandle {
    listener: Option<MockHandle>,
    address: SocketAddr,
    jobs: Sender<Job>,
    runner: Option<JoinHandle<()>>,
    answerer: Arc<ScriptAnswerer>,
    state: Arc<Mutex<StateStore>>,
    keeper: Option<Arc<dyn StateKeeper>>,
    name: String,
}

pub struct CodeMockServer;

impl CodeMockServer {
    /// Binds the port, starts the mock's realm and loads its default scenario, then serves. A
    /// mock that needs Node, a busy port or a default scenario that does not load is this call's
    /// error. `root` is the workspace's root, absolute.
    pub fn start(
        root: &str,
        mock: &CodeMock,
        options: CodeMockOptions,
        sink: Arc<dyn CaptureSink>,
    ) -> Result<CodeMockHandle, PremanError> {
        if let Some(site) = mock
            .requires
            .iter()
            .find(|site| !mock_can_require(&site.module))
        {
            return Err(PremanError::new(format!(
                "mock \"{}\" needs Node: require(\"{}\") at {}:{}",
                mock.name, site.module, site.file, site.line
            ))
            .with_details([
                "preman runs code mocks in its own sandbox, which has no Node built-ins past http, url, events, crypto and the like",
                "run this mock in Postman, or answer the call without the module",
            ])
            .with_exit_code(Exit::Cli));
        }
        let default = match &options.scenario {
            Some(name) if mock.scenario(name).is_none() => {
                let known: Vec<&str> = mock.scenarios.iter().map(|s| s.name.as_str()).collect();
                return Err(PremanError::new(format!(
                    "mock \"{}\" has no scenario \"{name}\"",
                    mock.name
                ))
                .with_details([format!("scenarios: {}", known.join(", "))])
                .with_exit_code(Exit::Cli));
            }
            Some(name) => name.clone(),
            None => mock.default_scenario().name.clone(),
        };

        let bound = bind(mock, &options)?;
        let address = bound.address();
        let mut realm_options = MockRealmOptions::new(
            address.port(),
            preman_workspace::path::join(&[root, &mock.folder]),
        );
        realm_options.environment = options.environment.clone();
        realm_options.globals = options.globals.clone();
        realm_options.timeout = options.timeout;
        realm_options.call_timeout = options.call_timeout;

        let state = options.state.clone().unwrap_or_else(|| {
            let kept = options
                .keeper
                .as_ref()
                .map(|keeper| keeper.kept())
                .unwrap_or_default();
            Arc::new(Mutex::new(StateStore::from_kept(kept)))
        });
        let (jobs, queue) = channel::<Job>();
        let (ready, started) = channel::<Result<(), runner::Failed>>();
        let runner = {
            let mock = mock.clone();
            let state = Arc::clone(&state);
            let keeper = options.keeper.clone();
            let log = Arc::clone(&options.log);
            let default = default.clone();
            std::thread::Builder::new()
                .name(RUNNER_THREAD.into())
                .spawn(move || {
                    match Runner::start(mock, realm_options, default, state, keeper, log) {
                        Ok(runner) => {
                            let _ = ready.send(Ok(()));
                            runner.run(&queue);
                        }
                        Err(failed) => {
                            let _ = ready.send(Err(failed));
                        }
                    }
                })
                .map_err(|e| PremanError::new(format!("cannot start the mock: {e}")))?
        };
        match started.recv() {
            Ok(Ok(())) => {}
            Ok(Err(failed)) => {
                let _ = runner.join();
                for note in &failed.notes {
                    options.log.note(&script_note(note.clone()));
                }
                return Err(PremanError::new(format!(
                    "mock \"{}\" did not start: {}",
                    mock.name, failed.message
                ))
                .with_exit_code(Exit::Cli));
            }
            Err(_) => {
                let _ = runner.join();
                return Err(PremanError::new(format!(
                    "mock \"{}\" did not start",
                    mock.name
                )));
            }
        }

        let answerer = Arc::new(ScriptAnswerer {
            plan: RwLock::new(Arc::new(Plan::of(mock))),
            default,
            jobs: Mutex::new(jobs.clone()),
            windows: Mutex::new(HashMap::new()),
            dice: Mutex::new(Dice::new(options.seed.unwrap_or_else(clock_seed))),
            call_timeout: options.call_timeout,
            script_timeout: options.timeout,
        });
        let routes = Arc::new(RwLock::new(Arc::new(RouteTable::default())));
        let listener = bound.serve(
            routes,
            Some(Arc::clone(&answerer) as Arc<dyn Answerer>),
            sink,
        );
        let listener = match listener {
            Ok(listener) => listener,
            Err(error) => {
                let _ = jobs.send(Job::Stop);
                let _ = runner.join();
                return Err(error);
            }
        };
        Ok(CodeMockHandle {
            listener: Some(listener),
            address,
            jobs,
            runner: Some(runner),
            answerer,
            state,
            keeper: options.keeper,
            name: mock.name.clone(),
        })
    }
}

impl CodeMockHandle {
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// The scenario calls without `x-mock-scenario` get.
    pub fn default_scenario(&self) -> &str {
        &self.answerer.default
    }

    /// The mock's `pm.state`; it outlives a reload and a spoiled realm.
    pub fn state(&self) -> Arc<Mutex<StateStore>> {
        Arc::clone(&self.state)
    }

    /// Removes one key of a session, as the person asked; answers whether it was there.
    pub fn delete_state(&self, session: &str, key: &str) -> bool {
        let gone = self
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .delete(session, key);
        if gone {
            self.keep(session, "delete", Some(key));
        }
        gone
    }

    /// Empties a session, as the person asked.
    pub fn clear_state(&self, session: &str) {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear(session);
        self.keep(session, "clear", None);
    }

    fn keep(&self, session: &str, action: &str, key: Option<&str>) {
        if let Some(keeper) = &self.keeper {
            keeper.changed(&StateChange {
                session: session.to_string(),
                action: action.to_string(),
                key: key.map(str::to_string),
                value: None,
                caused_by: None,
            });
        }
    }

    /// Makes a new realm from the mock as now saved and swaps it in between calls; on an error
    /// the running one stays (decision 19).
    pub fn reload(&self, mock: &CodeMock) -> Result<(), PremanError> {
        let (reply, answered) = channel();
        self.jobs
            .send(Job::Reload {
                mock: Box::new(mock.clone()),
                reply,
            })
            .map_err(|_| PremanError::new(format!("mock \"{}\" is not running", self.name)))?;
        let reloaded = answered
            .recv()
            .map_err(|_| PremanError::new(format!("mock \"{}\" is not running", self.name)))?;
        reloaded.map_err(|message| {
            PremanError::new(format!(
                "mock \"{}\" kept running as it was: {message}",
                self.name
            ))
        })?;
        *self
            .answerer
            .plan
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Arc::new(Plan::of(mock));
        Ok(())
    }

    /// Stops accepting, lets the calls in flight finish within `drain`, then stops the realm.
    pub fn stop(mut self, drain: Duration) -> Stopped {
        let stopped = self
            .listener
            .take()
            .map(|listener| listener.stop(drain))
            .unwrap_or_default();
        self.shutdown();
        stopped
    }

    fn shutdown(&mut self) {
        drop(self.listener.take());
        let _ = self.jobs.send(Job::Stop);
        if let Some(runner) = self.runner.take() {
            let _ = runner.join();
        }
    }
}

impl Drop for CodeMockHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn bind(
    mock: &CodeMock,
    options: &CodeMockOptions,
) -> Result<preman_mock::BoundListener, PremanError> {
    let config = |port: Option<u16>| MockConfig {
        host: options.host,
        port,
        ..MockConfig::default()
    };
    match (options.port, mock.port) {
        (MockPort::Fixed(port), _) | (MockPort::Manifest, Some(port)) => {
            MockServer::bind(config(Some(port)))
        }
        (MockPort::Any, _) => MockServer::bind(config(None)),
        (MockPort::Manifest, None) => (0..AUTO_PORT_TRIES)
            .filter_map(|step| FIRST_AUTO_PORT.checked_add(step))
            .find_map(|port| MockServer::bind(config(Some(port))).ok())
            .map_or_else(|| MockServer::bind(config(None)), Ok),
    }
}

fn clock_seed() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos() as u64)
}
