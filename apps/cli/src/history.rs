//! `preman run` writes what it sent into the app's history (record 095), the same file the
//! desktop app keeps in its profile, so a request an agent ran from a terminal shows in the app's
//! History beside the ones sent from the window or through MCP.
//!
//! Nothing here prints or changes an exit code: a file that cannot be opened or written leaves
//! the run exactly as it would have been, and says why only under `--verbose`.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use preman_errors::PremanError;
use preman_flow::wire::FlowEnvelope;
use preman_history::{History, HistoryAgent, HistoryVia, MockStateChange, Origin, Ports};
use preman_mock::CapturedCall;
use preman_mock_js::state::{KeptValue, StateChange, StateKeeper};
use preman_runner::wire::BodyWindow;
use preman_runner::{BodyStore, RunEvent, RunEventSink};

/// Set to `off` to keep one run, or a whole CI job, out of the history.
pub const HISTORY_ENV: &str = "PREMAN_HISTORY";
const HISTORY_OFF: &str = "off";
/// Names the agent running the command line, over what [`AGENT_MARKERS`] guess.
pub const AGENT_ENV: &str = "PREMAN_AGENT";
/// Why the agent ran it, shown with the entry as an MCP run's `purpose` is.
pub const PURPOSE_ENV: &str = "PREMAN_PURPOSE";
/// The variable several agents set to their own name for the commands they run.
const AI_AGENT_ENV: &str = "AI_AGENT";
/// Variables an agent sets in the shell it runs commands in, and the name it goes by.
const AGENT_MARKERS: [(&str, &str); 5] = [
    ("CLAUDECODE", "Claude Code"),
    ("OPENCODE", "OpenCode"),
    ("CURSOR_AGENT", "Cursor"),
    ("GEMINI_CLI", "Gemini CLI"),
    ("CODEX_SANDBOX", "Codex"),
];
/// `AI_AGENT`'s values, lower case, and the names they go by.
const AGENT_NAMES: [(&str, &str); 7] = [
    ("claude-code", "Claude Code"),
    ("claude_code", "Claude Code"),
    ("opencode", "OpenCode"),
    ("cursor", "Cursor"),
    ("gemini-cli", "Gemini CLI"),
    ("codex", "Codex"),
    ("copilot", "GitHub Copilot"),
];
/// The tool an agent's command-line run is recorded under.
const RUN_TOOL: &str = "run";
/// The tool an agent's `preman flow run` is recorded under.
const FLOW_RUN_TOOL: &str = "flow run";
/// The tool an agent's `preman mock` captures are recorded under.
const MOCK_TOOL: &str = "mock";
const RUN_ID_PREFIX: &str = "cli-";
const FLOW_RUN_ID_PREFIX: &str = "flow-cli-";
/// One listener start's session, as a run's id is one `preman run`'s.
const MOCK_SESSION_PREFIX: &str = "mock-cli-";

/// The agent running this process, when one says so or its marker is set; `None` for a person.
pub fn caller(var: impl Fn(&str) -> Option<String>) -> Option<HistoryAgent> {
    let set = |name: &str| {
        var(name)
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    };
    let client = set(AGENT_ENV)
        .or_else(|| {
            set(AI_AGENT_ENV).map(|name| {
                AGENT_NAMES
                    .iter()
                    .find(|(id, _)| name.eq_ignore_ascii_case(id))
                    .map_or(name, |(_, known)| (*known).to_owned())
            })
        })
        .or_else(|| {
            AGENT_MARKERS
                .iter()
                .find(|(marker, _)| set(marker).is_some())
                .map(|(_, name)| (*name).to_owned())
        })?;
    Some(HistoryAgent {
        client: Some(client),
        tool: RUN_TOOL.to_owned(),
        purpose: set(PURPOSE_ENV),
    })
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// What a command-line run lends history: its own bodies and the environment it was given.
struct CliPorts {
    bodies: Arc<Mutex<BodyStore>>,
    environment: Option<String>,
    verbose: bool,
}

impl Ports for CliPorts {
    fn body(&self, _root: &str, handle: &str, offset: u64, length: u64) -> Option<BodyWindow> {
        let mut bodies = self.bodies.lock().unwrap_or_else(PoisonError::into_inner);
        bodies.window(handle, offset, length).ok()
    }

    fn environment(&self, _root: &str) -> Option<String> {
        self.environment.clone()
    }

    fn changed(&self, _root: Option<&str>) {}

    fn note(&self, line: &str) {
        if self.verbose {
            eprintln!("{line}");
        }
    }
}

/// Takes a flow run's events into history, from whichever thread the run emits on.
pub type FlowObserver = Arc<dyn Fn(&[FlowEnvelope]) + Send + Sync>;

/// One `preman run`'s recording: the sink and the bodies it lends the run, and the file.
pub struct Recording {
    history: Arc<History>,
    root: String,
    run_id: String,
    pub bodies: Arc<Mutex<BodyStore>>,
}

struct Sink {
    history: Arc<History>,
    root: String,
    run_id: String,
}

impl RunEventSink for Sink {
    fn run_id(&self) -> &str {
        &self.run_id
    }

    fn emit(&self, event: RunEvent) {
        self.history.observe(&self.root, &event);
    }
}

impl Recording {
    /// The app's history, opened for a run in the workspace at `root`; `None` when it is turned
    /// off, here or in the app's Settings → History.
    pub fn open(root: &str, environment: Option<String>, verbose: bool) -> Option<Self> {
        Self::open_as(root, environment, verbose, RUN_TOOL, RUN_ID_PREFIX)
    }

    /// The same, for a `preman flow run`: its requests and its event log (record 105).
    pub fn open_flow(root: &str, environment: Option<String>, verbose: bool) -> Option<Self> {
        Self::open_as(
            root,
            environment,
            verbose,
            FLOW_RUN_TOOL,
            FLOW_RUN_ID_PREFIX,
        )
    }

    fn open_as(
        root: &str,
        environment: Option<String>,
        verbose: bool,
        tool: &str,
        prefix: &str,
    ) -> Option<Self> {
        let bodies = Arc::new(Mutex::new(BodyStore::new()));
        let history = writer(Arc::clone(&bodies), environment, verbose, tool)?;
        Some(Self {
            history: Arc::new(history),
            root: root.to_owned(),
            run_id: format!("{prefix}{}", now_ms()),
            bodies,
        })
    }

    pub fn sink(&self) -> Arc<dyn RunEventSink> {
        Arc::new(Sink {
            history: Arc::clone(&self.history),
            root: self.root.clone(),
            run_id: self.run_id.clone(),
        })
    }

    pub fn run_id(&self) -> &str {
        &self.run_id
    }

    /// What hands a flow run's events to the history, which keeps them as the run's log.
    pub fn flow_observer(&self) -> FlowObserver {
        let history = Arc::clone(&self.history);
        let root = self.root.clone();
        Arc::new(move |events: &[FlowEnvelope]| history.observe_flow(&root, events))
    }

    /// The flow run this recorded is over: one that failed before its `run-end` ends cut off.
    pub fn flow_done(&self, error: Option<&PremanError>) {
        let code = |error: &PremanError| u8::try_from(error.exit_code.code()).unwrap_or(u8::MAX);
        self.history.flow_done(
            &self.root,
            &self.run_id,
            error.map(|error| (error.message.as_str(), code(error))),
        );
    }

    /// Waits until every entry of the run is written, so the process can exit.
    pub fn finish(self) {
        self.history.run_done(&self.root, &self.run_id);
        self.history.close();
    }
}

/// The app's history, opened to write as `tool`; `None` when it is turned off, here or in the
/// app's Settings → History.
fn writer(
    bodies: Arc<Mutex<BodyStore>>,
    environment: Option<String>,
    verbose: bool,
    tool: &str,
) -> Option<History> {
    if env(HISTORY_ENV).is_some_and(|value| value.eq_ignore_ascii_case(HISTORY_OFF)) {
        return None;
    }
    let ports = CliPorts {
        bodies,
        environment,
        verbose,
    };
    let origin = Origin {
        via: HistoryVia::Cli,
        agent: caller(env).map(|agent| HistoryAgent {
            tool: tool.to_owned(),
            ..agent
        }),
    };
    let (profile, _) = preman_history::profile_dir();
    let history = History::open(&profile, origin, Arc::new(ports));
    if history.enabled() {
        Some(history)
    } else {
        history.close();
        None
    }
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis())
}

/// One `preman mock` listener's recording (record 122): every call it captures, kept in the
/// workspace's history under one session. Off, the calls live only in the listener's journal.
pub struct MockRecording {
    history: Arc<History>,
    root: String,
    session: String,
}

impl MockRecording {
    pub fn open(root: &str, verbose: bool) -> Option<Self> {
        let bodies = Arc::new(Mutex::new(BodyStore::new()));
        let history = writer(bodies, None, verbose, MOCK_TOOL)?;
        Some(Self {
            history: Arc::new(history),
            root: root.to_owned(),
            session: format!("{MOCK_SESSION_PREFIX}{}", now_ms()),
        })
    }

    /// Where the code mock keyed `mock` keeps its `pm.state` (record 125): read as it starts,
    /// written behind each change.
    pub fn keeper(&self, mock: &str) -> Arc<dyn StateKeeper> {
        Arc::new(StateKeeping {
            history: Arc::clone(&self.history),
            root: self.root.clone(),
            mock: mock.to_owned(),
        })
    }

    pub fn keep(&self, call: &CapturedCall) {
        self.history.observe_mock(&self.root, &self.session, call);
    }

    /// Waits until every call is written, so the process can exit.
    pub fn finish(&self) {
        self.history.close();
    }
}

/// A code mock's state in the history file.
struct StateKeeping {
    history: Arc<History>,
    root: String,
    mock: String,
}

impl StateKeeper for StateKeeping {
    fn kept(&self) -> Vec<KeptValue> {
        self.history
            .mock_state(&self.root, &self.mock, None)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|row| {
                let value = serde_json::from_str(&row.value).ok()?;
                Some(KeptValue {
                    session: row.session,
                    key: row.key,
                    value,
                })
            })
            .collect()
    }

    fn changed(&self, change: &StateChange) {
        self.history.observe_mock_state(
            &self.root,
            &MockStateChange {
                mock: self.mock.clone(),
                session: change.session.clone(),
                key: change.key.clone(),
                value: change.value.as_ref().map(ToString::to_string),
                at: u64::try_from(now_ms()).unwrap_or(u64::MAX),
                caused_by: change.caused_by.clone(),
            },
        );
    }
}

/// What a person sees when the history a command reads is turned off.
const FLOW_RUNS_KEPT: &str = "turn it on in the app's Settings → History; flow runs are kept there";

/// The app's history, opened to read: what `preman flow runs` and `preman flow log` print.
/// Reading ignores `PREMAN_HISTORY`, which only keeps a run from being written.
pub fn reader(verbose: bool) -> Result<History, PremanError> {
    reader_for(verbose, FLOW_RUNS_KEPT)
}

/// The same, saying in `detail` what the reader looks for there.
pub fn reader_for(verbose: bool, detail: &str) -> Result<History, PremanError> {
    let ports = CliPorts {
        bodies: Arc::new(Mutex::new(BodyStore::new())),
        environment: None,
        verbose,
    };
    let origin = Origin {
        via: HistoryVia::Cli,
        agent: None,
    };
    let (profile, _) = preman_history::profile_dir();
    let history = History::open(&profile, origin, Arc::new(ports));
    if !history.enabled() {
        history.close();
        return Err(PremanError::new("history is turned off").with_details([detail]));
    }
    Ok(history)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn caller_of(vars: &[(&str, &str)]) -> Option<HistoryAgent> {
        let vars: HashMap<String, String> = vars
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect();
        caller(|name| vars.get(name).cloned())
    }

    #[test]
    fn given_no_agent_variable_when_run_then_the_person_ran_it() {
        assert_eq!(caller_of(&[("HOME", "/home/me")]), None);
        assert_eq!(caller_of(&[(PURPOSE_ENV, "why")]), None);
    }

    #[test]
    fn given_an_agent_marker_when_run_then_the_agent_is_named_by_it() {
        let agent = caller_of(&[("CLAUDECODE", "1"), (PURPOSE_ENV, " check login ")]).unwrap();
        assert_eq!(agent.client.as_deref(), Some("Claude Code"));
        assert_eq!(agent.tool, RUN_TOOL);
        assert_eq!(agent.purpose.as_deref(), Some("check login"));
    }

    #[test]
    fn given_ai_agent_when_run_then_a_known_name_is_spelled_as_the_agent_spells_it() {
        let agent = caller_of(&[("AI_AGENT", "opencode"), ("CLAUDECODE", "1")]).unwrap();
        assert_eq!(agent.client.as_deref(), Some("OpenCode"));
        let unknown = caller_of(&[("AI_AGENT", "my-bot")]).unwrap();
        assert_eq!(unknown.client.as_deref(), Some("my-bot"));
    }

    #[test]
    fn given_preman_agent_when_run_then_it_wins_over_every_guess() {
        let agent = caller_of(&[(AGENT_ENV, "Nightly checks"), ("OPENCODE", "1")]).unwrap();
        assert_eq!(agent.client.as_deref(), Some("Nightly checks"));
    }
}
