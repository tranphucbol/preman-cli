//! The run: compile a flow against the workspace, then schedule its nodes as packets arrive
//! (decisions 10 to 13). Nothing here knows a node type by its id; every kind is reached through
//! [`crate::kind::NodeKind`] and the descriptor it returns.

mod ctx;
mod graph;
mod loops;
mod requests;
mod schedule;
mod scripts;
mod stop;
mod view;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use indexmap::IndexMap;
use preman_errors::{Exit, PremanError};
use preman_runner::{AbortSignal, BodyStore, EnvironmentChoice};
use serde_json::Value;

pub use ctx::{FrameWriter, NodeCtx, Resource};
pub use graph::{Compiled, CompiledEntry, Connection, compile, compile_with, inspect};
pub use requests::RequestJob;
pub use schedule::run_flow;
pub use scripts::{ScriptJob, ScriptLanguage, ScriptOutcome};
pub use stop::nearest_miss;
pub use view::{Configuration, WorkspaceView, flow_defaults, scripts_write};

use crate::kind::PortRole;
use crate::wire::{Canceller, FailedTest, FlowEnvelope, PacketId, StopReason, Waited};

/// `--timeout`'s default: a flow that waits on callbacks needs longer than a request does.
pub const DEFAULT_TIMEOUT_MS: u64 = 300_000;
/// `--idle`'s default: how long open sources alone may keep a run going.
pub const DEFAULT_IDLE_MS: u64 = 30_000;
/// The CLI's own request and script timeouts, so a request in a flow behaves as it does alone.
pub const DEFAULT_REQUEST_TIMEOUT_MS: u64 = 600_000;
pub const DEFAULT_SCRIPT_TIMEOUT_MS: u64 = 5_000;
/// `--max-loop`'s default: how many times a node on a cycle may run in one run.
pub const DEFAULT_MAX_LOOP: u32 = 1_000;

/// A port as a compiled node has it.
#[derive(Debug, Clone, PartialEq)]
pub struct PortDef {
    pub id: String,
    pub label: String,
    pub role: PortRole,
    pub required: bool,
    /// What the port holds when nothing is connected to it.
    pub default: Option<Value>,
}

impl PortDef {
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        label: impl Into<String>,
        role: PortRole,
        required: bool,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            role,
            required,
            default: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ports {
    pub inputs: Vec<PortDef>,
    pub outputs: Vec<PortDef>,
}

impl Ports {
    /// The ports a descriptor declares, before any dynamic one.
    #[must_use]
    pub fn of(descriptor: &crate::kind::KindDescriptor) -> Self {
        let def = |spec: &crate::kind::PortSpec| {
            PortDef::new(
                spec.id.as_ref(),
                spec.label.as_ref(),
                spec.role,
                spec.required,
            )
        };
        Self {
            inputs: descriptor.inputs.iter().map(def).collect(),
            outputs: descriptor.outputs.iter().map(def).collect(),
        }
    }

    #[must_use]
    pub fn input(&self, id: &str) -> Option<&PortDef> {
        self.inputs.iter().find(|port| port.id == id)
    }

    #[must_use]
    pub fn output(&self, id: &str) -> Option<&PortDef> {
        self.outputs.iter().find(|port| port.id == id)
    }
}

/// The packets one firing consumed, by input port.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Inputs {
    pub packets: IndexMap<String, Value>,
}

impl Inputs {
    #[must_use]
    pub fn get(&self, port: &str) -> Option<&Value> {
        self.packets.get(port)
    }
}

/// How a firing went wrong.
#[derive(Debug, Clone)]
pub enum NodeError {
    Failed(PremanError),
    TestsFailed {
        failed: u32,
        total: u32,
        first: Option<FailedTest>,
    },
    /// An await's own deadline passed with nothing matched.
    TimedOut,
    /// The run is stopping; not a failure of the node.
    Stopped,
    /// A node inside a module's flow failed, and the module's firing with it. `at` names that
    /// node as a timeout would, so the stop reason can name it and not the module.
    Inside {
        at: Box<Waited>,
        error: Box<NodeError>,
    },
}

impl From<PremanError> for NodeError {
    fn from(error: PremanError) -> Self {
        Self::Failed(error)
    }
}

impl NodeError {
    #[must_use]
    pub fn exit(&self) -> Exit {
        match self {
            Self::Failed(error) => error.exit_code,
            Self::TestsFailed { .. } => Exit::Test,
            // Nothing came back in time, as when a transport gives up.
            Self::TimedOut | Self::Stopped => Exit::Transport,
            Self::Inside { error, .. } => error.exit(),
        }
    }

    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::Failed(error) => error.message.clone(),
            Self::TestsFailed { failed, total, .. } => format!("{failed} of {total} tests failed"),
            Self::TimedOut => "timed out".to_owned(),
            Self::Stopped => "stopped".to_owned(),
            Self::Inside { at, error } => format!("{}: {}", at.title, error.message()),
        }
    }
}

/// Where a run's events go, as they happen. Called from the scheduler's thread and, for a
/// request's own events, from the runner's.
pub trait FlowEventSink: Send + Sync {
    fn run_id(&self) -> &str;
    fn emit(&self, envelope: FlowEnvelope);
}

/// What `preman flow run` takes.
#[derive(Debug, Clone)]
pub struct FlowRunArgs {
    pub environment: EnvironmentChoice,
    /// `--input key=value`: over the scenario's value for the same Start input.
    pub inputs: IndexMap<String, Value>,
    /// `--scenario`: a row of `flow.scenarios`, by name or id.
    pub scenario: Option<String>,
    pub timeout_ms: u64,
    pub idle_ms: u64,
    /// `--until output`: stop once an Output node has fired.
    pub until_output: bool,
    /// `--var`: local scope for every request, under each request node's own variables.
    pub vars: IndexMap<String, String>,
    pub request_timeout_ms: u64,
    pub script_timeout_ms: u64,
    /// `--max-loop`: the most times a node on a cycle runs before the run stops.
    pub max_loop: u32,
    /// Off with `--no-save`: no request block writes the environment file, whatever its
    /// "Allow scripts to update environment variables" says (record 114).
    pub save: bool,
}

impl Default for FlowRunArgs {
    fn default() -> Self {
        Self {
            environment: EnvironmentChoice::default(),
            inputs: IndexMap::new(),
            scenario: None,
            timeout_ms: DEFAULT_TIMEOUT_MS,
            idle_ms: DEFAULT_IDLE_MS,
            until_output: false,
            vars: IndexMap::new(),
            request_timeout_ms: DEFAULT_REQUEST_TIMEOUT_MS,
            script_timeout_ms: DEFAULT_SCRIPT_TIMEOUT_MS,
            max_loop: DEFAULT_MAX_LOOP,
            save: true,
        }
    }
}

/// What a front end plugs into a flow run, as [`preman_runner::RunPorts`] does for a request.
#[derive(Clone, Default)]
pub struct FlowPorts {
    pub sink: Option<Arc<dyn FlowEventSink>>,
    /// Where packets too long for an event, and response bodies, are kept.
    pub bodies: Option<Arc<Mutex<BodyStore>>>,
    pub signal: Option<AbortSignal>,
    /// Who holds `signal`: the stop sentence names them.
    pub cancelled_by: Canceller,
}

#[derive(Debug, Clone)]
pub struct FlowOutcome {
    pub run_id: String,
    pub exit_code: Exit,
    pub stop: StopReason,
    pub sentence: String,
    /// What the Output nodes received, by output key.
    pub outputs: IndexMap<String, Value>,
    pub events: Vec<FlowEnvelope>,
    /// The run's latest packets, by id: the values the events only preview.
    pub packets: HashMap<PacketId, Value>,
    pub warnings: Vec<String>,
}
