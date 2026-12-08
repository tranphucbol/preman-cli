//! A flow run as the window and the history see it: every event the scheduler writes, the packet
//! references they carry and why the run stopped. Pure data, built without the engine, so
//! `preman-protocol` can carry it to the page. A request's own events are the runner's
//! [`RunEvent`], wrapped with the node and the firing that sent it.

use std::collections::{HashSet, VecDeque};

use preman_runner::wire::{ExitCode, RunEvent, number};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A node's key in `flow.nodes`; inside a module, `<module>/<node>`.
pub type NodeId = String;
/// A port as the file writes it: `success`, `output|<id>`, `requestVariables|<id>`.
pub type PortId = String;
/// A packet's number, unique within a run.
pub type PacketId = u64;

/// How many bytes of a packet travel with its event; the rest is in the body store.
pub const PACKET_PREVIEW_BYTES: usize = 512;

const MS_PER_SECOND: f64 = 1000.0;
const SECONDS_PER_MINUTE: f64 = 60.0;
const CENTI: f64 = 100.0;

/// One event of one run, numbered and timed from the run's start.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlowEnvelope {
    pub run_id: String,
    pub seq: u64,
    #[serde(serialize_with = "number")]
    pub t_ms: f64,
    pub event: FlowEvent,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum FlowEvent {
    RunStart {
        flow: String,
        /// The flow's node id: its path from the workspace root, `postman/flows/<name>.flow`.
        file: String,
        scenario: Option<String>,
        environment: Option<String>,
        inputs: Value,
        graph_hash: String,
    },
    /// A packet reached a node that still lacks some inputs.
    Waiting { node: NodeId, missing: Vec<PortId> },
    FiringStart {
        node: NodeId,
        firing: u32,
        inputs: Vec<PacketRef>,
        /// The loop passes the firing belongs to, outermost first; empty outside any loop, and
        /// then not written, so a log of a flow without loops reads as it always did.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        frame: Frame,
    },
    Emit {
        node: NodeId,
        firing: u32,
        port: PortId,
        packet: PacketRef,
        /// The packets the firing consumed: the lineage walk follows these.
        parents: Vec<PacketId>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        frame: Frame,
    },
    /// A node did not run for a pass because a path into it was not taken: a branch went the
    /// other way, a request succeeded with its failure wired. Not a firing.
    Skipped {
        node: NodeId,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        frame: Frame,
        /// The router output whose branch was not taken; `None` when nothing upstream named one.
        because: Option<SkipCause>,
    },
    /// What the firing's list entries read from its inputs before it ran: a kind whose entries
    /// read a path from an input sends one a firing, so a reader sees the value and not the
    /// whole packet it came from.
    Resolved {
        node: NodeId,
        firing: u32,
        values: Vec<ResolvedInput>,
    },
    Request {
        node: NodeId,
        firing: u32,
        event: RunEvent,
    },
    /// An item a source or an await saw on a resource, and what the node made of it.
    Received {
        node: NodeId,
        resource: String,
        item: ItemPreview,
        verdict: Verdict,
    },
    Note {
        node: NodeId,
        firing: u32,
        level: Level,
        text: String,
        record: Option<Record>,
        /// What a request block's scripts set in the environment, saved or refused: the page
        /// draws it as a table, and `text` says it in one line (record 115).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        environment: Option<EnvWrite>,
    },
    FiringEnd {
        node: NodeId,
        firing: u32,
        status: FiringStatus,
        #[serde(serialize_with = "number")]
        ms: f64,
        error: Option<NodeErrorWire>,
    },
    Dropped {
        node: NodeId,
        what: DropKind,
        count: u64,
    },
    RunEnd {
        outcome: FlowOutcomeWire,
        exit_code: ExitCode,
        stop: StopReason,
    },
}

/// One loop pass: the node that opened it, that node's firing, and the item's place in it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameKey {
    pub node: NodeId,
    pub firing: u32,
    pub index: u32,
    /// How many passes that firing opened: what `3/10` counts to.
    pub total: u32,
}

/// The passes a packet belongs to, outermost first.
pub type Frame = Vec<FrameKey>;

/// The innermost loop's pass, counted from one: `3/10`; `None` outside any loop.
#[must_use]
pub fn pass(frame: &[FrameKey]) -> Option<String> {
    frame
        .last()
        .map(|key| format!("{}/{}", u64::from(key.index) + 1, key.total))
}

/// The output a skip started from: a router's port that its firing left without a packet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkipCause {
    pub node: NodeId,
    pub port: PortId,
}

/// A packet as an event carries it: its size and the start of its JSON. When the JSON is longer
/// than the preview and the run had a body store, the whole of it is there under `body_handle`:
/// a handle to read it by (`body-5`), never the value itself. The store keeps every packet of
/// its last few runs, up to a size a run, so a handle of an older run can be gone by the time it
/// is read; the run's history keeps the packet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PacketRef {
    pub id: PacketId,
    pub bytes: u64,
    pub preview: String,
    #[serde(default)]
    pub body_handle: Option<String>,
}

/// One input a firing read a value from: the entry's name, the path it read, and what the path
/// found there, or why it found nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedInput {
    pub port: PortId,
    pub name: String,
    /// The path read from the packet; none when the entry takes the whole packet.
    pub path: Option<String>,
    pub value: Option<PacketRef>,
    pub miss: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "verdict",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum Verdict {
    Matched { by: String },
    Missed { reason: MissReason },
    Buffered,
    Ignored,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "reason",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum MissReason {
    ValueDiffers {
        path: String,
        got: Value,
        want: Value,
    },
    PathAbsent {
        path: String,
    },
    NotJson,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    pub title: String,
    pub fields: Vec<(String, String)>,
    pub body: Option<PacketRef>,
}

/// What a request's scripts set with `pm.environment.set`, and whether it reached the file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvWrite {
    /// The environment file, from the workspace root; `None` when nothing was written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// Why nothing was written, as `scripts may not update the environment (from the flow)`;
    /// `None` when it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<String>,
    pub values: Vec<EnvValue>,
}

impl EnvWrite {
    /// `saved a=1 b=2 → postman/environments/QC.environment.yaml`, or `not saved a=1: why`: the
    /// note's text, and the line the command line prints under the firing.
    #[must_use]
    pub fn sentence(&self) -> String {
        let pairs = self
            .values
            .iter()
            .map(|value| format!("{}={}", value.key, value.value))
            .collect::<Vec<_>>()
            .join(" ");
        match (&self.refused, &self.file) {
            (Some(why), _) => format!("not saved {pairs}: {why}"),
            (None, Some(file)) => format!("saved {pairs} → {file}"),
            (None, None) => format!("saved {pairs}"),
        }
    }
}

/// One variable a script set: its new value, and the one the environment had, when known.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvValue {
    pub key: String,
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
}

/// An item from a resource: `offset 1042 · p3`, its key, its headers and its body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemPreview {
    pub title: String,
    pub key: Option<String>,
    pub headers: Vec<(String, String)>,
    pub body: Option<PacketRef>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Level {
    Info,
    Warn,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FiringStatus {
    Ok,
    Failed,
    /// The run stopped while the node was firing.
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeErrorWire {
    pub message: String,
    pub exit_code: ExitCode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DropKind {
    /// A source's buffer was full.
    Items,
    /// A port's queue was full.
    Packets,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlowOutcomeWire {
    /// What the flow's Output nodes received, by output key.
    pub outputs: Vec<NamedPacket>,
    pub nodes: u32,
    pub firings: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NamedPacket {
    pub key: String,
    pub packet: PacketRef,
}

/// Who stopped a run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "by", rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum Canceller {
    #[default]
    User,
    Agent {
        name: String,
    },
}

/// Why a run stopped. [`StopReason::sentence`] says it in one line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "reason",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum StopReason {
    Completed {
        #[serde(serialize_with = "number")]
        ms: f64,
        nodes: u32,
        firings: u32,
    },
    NodeFailed {
        node: NodeId,
        title: String,
        error: String,
    },
    TestsFailed {
        node: NodeId,
        title: String,
        failed: u32,
        total: u32,
        first: Option<FailedTest>,
    },
    Timeout {
        #[serde(serialize_with = "number")]
        after_ms: f64,
        waiting: Vec<Waited>,
        running: Vec<NodeName>,
    },
    Idle {
        #[serde(serialize_with = "number")]
        idle_ms: f64,
        sources: Vec<Listening>,
    },
    Stuck {
        node: NodeId,
        title: String,
        port: PortId,
        port_label: String,
        cause: Option<StuckCause>,
    },
    Cancelled {
        by: Canceller,
        #[serde(serialize_with = "number")]
        at_ms: f64,
    },
    /// A node on a cycle was about to run more than `--max-loop` times.
    LoopLimit {
        node: NodeId,
        title: String,
        count: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeName {
    pub node: NodeId,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FailedTest {
    pub name: String,
    pub error: String,
}

/// An await the run was still waiting on, with the miss that came closest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Waited {
    pub node: NodeId,
    pub title: String,
    pub noun: String,
    pub seen: u64,
    pub nearest: Option<MissReason>,
}

/// A source still open when the run went idle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Listening {
    pub node: NodeId,
    pub title: String,
    pub noun: String,
    pub seen: u64,
}

/// The node upstream of a stuck one that is to blame: it never fired, or fired without
/// emitting on the port the stuck node waits on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StuckCause {
    pub node: NodeId,
    pub title: String,
    pub fired: bool,
    pub port: PortId,
    /// The port as the canvas labels it, for the sentence.
    pub port_label: String,
}

impl StopReason {
    /// The one line a person reads first: "Completed in 2.73 s. 6 nodes, 7 firings."
    #[must_use]
    pub fn sentence(&self) -> String {
        match self {
            Self::Completed { ms, nodes, firings } => format!(
                "Completed in {}. {}, {}.",
                duration(*ms),
                counted(u64::from(*nodes), "node"),
                counted(u64::from(*firings), "firing")
            ),
            Self::NodeFailed { title, error, .. } => {
                format!("{title} failed: {}.", error.trim_end_matches('.'))
            }
            Self::TestsFailed {
                title,
                failed,
                total,
                first,
                ..
            } => {
                let mut line = format!(
                    "{title} failed {failed} of {}.",
                    counted(u64::from(*total), "test")
                );
                if let Some(first) = first {
                    line.push_str(&format!(
                        " \"{}\": {}.",
                        first.name,
                        first.error.trim_end_matches('.')
                    ));
                }
                line
            }
            Self::Timeout {
                after_ms,
                waiting,
                running,
            } => timeout_sentence(*after_ms, waiting, running),
            Self::Idle { idle_ms, sources } => {
                let mut line = format!("Nothing left to run after {} idle.", duration(*idle_ms));
                for source in sources {
                    line.push_str(&format!(
                        " {} was still listening ({} seen).",
                        source.title,
                        counted(source.seen, &source.noun)
                    ));
                }
                line
            }
            Self::Stuck {
                title,
                port_label,
                cause,
                ..
            } => {
                let mut line =
                    format!("{title} never ran. Its input \"{port_label}\" got no packet");
                match cause {
                    Some(StuckCause {
                        title,
                        fired: false,
                        ..
                    }) => line.push_str(&format!(" because {title} never fired.")),
                    Some(StuckCause {
                        title,
                        fired: true,
                        port_label,
                        ..
                    }) => {
                        line.push_str(&format!(" because {title} never emitted \"{port_label}\"."))
                    }
                    None => line.push('.'),
                }
                line
            }
            Self::Cancelled { by, at_ms } => match by {
                Canceller::User => format!("Cancelled by you at {}.", duration(*at_ms)),
                Canceller::Agent { name } => {
                    format!("Cancelled by an agent ({name}) at {}.", duration(*at_ms))
                }
            },
            Self::LoopLimit { title, count, .. } => format!(
                "Stop after {title} ran {}, the loop limit. Raise it with --max-loop.",
                counted(u64::from(*count), "time")
            ),
        }
    }
}

fn timeout_sentence(after_ms: f64, waiting: &[Waited], running: &[NodeName]) -> String {
    if let Some(waited) = waiting.first() {
        let mut line = format!(
            "{} timed out after {}.",
            waited.title,
            counted(waited.seen, &waited.noun)
        );
        match &waited.nearest {
            Some(MissReason::ValueDiffers { path, got, want }) => {
                line.push_str(&format!(" None had {path} {want}; the nearest had {got}."));
            }
            Some(MissReason::PathAbsent { path }) => line.push_str(&format!(" None had {path}.")),
            Some(MissReason::NotJson) => line.push_str(" None was JSON."),
            None => {}
        }
        return line;
    }
    match running.first() {
        Some(node) => format!(
            "Timed out after {} while {} was running.",
            duration(after_ms),
            node.title
        ),
        None => format!("Timed out after {}.", duration(after_ms)),
    }
}

fn counted(count: u64, noun: &str) -> String {
    if count == 1 {
        format!("1 {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

/// A flow as the canvas draws it: what the file says (`doc`, the parsed JSON) and what compiling
/// it found (`view`). The `data` of a flow's `NodeDocument`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlowDocument {
    /// `null` when the file is not JSON or not a flow; `error` then says why.
    pub doc: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<FlowView>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Every node with the ports it resolved to and its problems; the flow's problems are every
/// node's, then the ones no node owns (a dangling connection, a cycle), the order `flow lint`
/// prints them in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlowView {
    pub name: String,
    pub graph_hash: String,
    pub nodes: Vec<NodeView>,
    pub problems: Vec<String>,
    pub warnings: Vec<String>,
    pub scenarios: Vec<ScenarioView>,
    /// What a request block with no setting of its own takes for "Allow scripts to update
    /// environment variables" (record 115).
    #[serde(default, skip_serializing_if = "ScriptsWrite::is_unset")]
    pub scripts_write: ScriptsWrite,
}

/// Where a request block's "Allow scripts to update environment variables" came from: its own
/// value, the flow's, the workspace's, or Postman's default, which is on (record 115).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SettingLayer {
    Block,
    Flow,
    Workspace,
    #[default]
    Default,
}

impl SettingLayer {
    /// How a note or the side panel says where a value came from.
    #[must_use]
    pub fn from_where(self) -> &'static str {
        match self {
            Self::Block => "this block",
            Self::Flow => "the flow",
            Self::Workspace => "the workspace",
            Self::Default => "Postman's default",
        }
    }
}

/// What the flow and the workspace say about request blocks' scripts updating the environment,
/// as `.postman/preman.yaml` keeps it; `None` is unsaid (record 115).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptsWrite {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<bool>,
}

impl ScriptsWrite {
    /// Postman's default for a new request block: scripts may update the environment.
    pub const DEFAULT: bool = true;

    #[must_use]
    pub fn is_unset(&self) -> bool {
        self.flow.is_none() && self.workspace.is_none()
    }

    /// What a block whose own value is `own` does, and which layer said so: the block's own
    /// value, else the flow's, else the workspace's, else on.
    #[must_use]
    pub fn of(&self, own: Option<bool>) -> (bool, SettingLayer) {
        [
            (own, SettingLayer::Block),
            (self.flow, SettingLayer::Flow),
            (self.workspace, SettingLayer::Workspace),
        ]
        .into_iter()
        .find_map(|(value, layer)| value.map(|on| (on, layer)))
        .unwrap_or((Self::DEFAULT, SettingLayer::Default))
    }

    /// What a block with no value of its own takes.
    #[must_use]
    pub fn inherited(&self) -> (bool, SettingLayer) {
        self.of(None)
    }
}

/// What `.postman/preman.yaml` says for every flow of the workspace, as Settings > Flows edits it.
/// Only what a workspace keeps: the other run defaults are options of a run, not settings.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlowDefaults {
    /// Whether request blocks' scripts may update the environment, for a flow and a block that
    /// say nothing (record 115). `None` is unsaid: Postman's default, on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scripts_write: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeView {
    pub id: NodeId,
    pub type_id: String,
    pub title: String,
    /// `false` for a type no kind claims: drawn, kept, never run.
    pub known: bool,
    pub inputs: Vec<PortView>,
    pub outputs: Vec<PortView>,
    pub problems: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortView {
    pub id: PortId,
    pub label: String,
    pub role: crate::kind::PortRole,
    pub required: bool,
    pub has_default: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScenarioView {
    pub id: String,
    pub name: String,
}

/// Where a node sits on the canvas, as the file writes it in `pos`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Position {
    #[serde(serialize_with = "number")]
    pub x: f64,
    #[serde(serialize_with = "number")]
    pub y: f64,
}

/// One change the canvas makes to a `.flow` file. The engine writes each as a splice: only the
/// bytes of the value it changes move (decision 4).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum FlowEditOp {
    /// Rewrites the node's `pos`.
    MoveNode { node: NodeId, pos: Position },
    /// Adds a connection; `id` is chosen by the engine when absent.
    Connect {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        source: NodeId,
        source_port: PortId,
        target: NodeId,
        target_port: PortId,
    },
    /// Removes one connection.
    Disconnect { connection: String },
    /// Adds a node of `type_id`; `id` is chosen by the engine when absent, `config` defaults to
    /// an empty object.
    AddNode {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        type_id: String,
        pos: Position,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        config: Option<Value>,
    },
    /// Removes a node and every connection that touches it.
    DeleteNode { node: NodeId },
    /// Sets one value under the node's `config`, `path` being its keys (array indexes as
    /// numbers in text). A missing last key is added to its object.
    SetField {
        node: NodeId,
        path: Vec<String>,
        value: Value,
    },
    /// Sets one of the flow's configurations where Postman keeps it: `definition` under
    /// `flow.config.definitions`, and `value` beside a copy of its `def` in the top-level
    /// `lockbox`. A null definition removes both.
    SetConfiguration {
        id: String,
        definition: Value,
        value: Value,
    },
}

/// What a batch of edits did: the ids the engine chose for added nodes and connections, in the
/// order of the ops that added them.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlowEditResult {
    pub created: Vec<String>,
}

/// `850 ms`, `2.73 s`, `4.1 s`, `30 s`, `5 min`, `1 min 30 s`.
#[must_use]
pub fn duration(ms: f64) -> String {
    if ms < MS_PER_SECOND {
        return format!("{} ms", ms.round());
    }
    let seconds = (ms / MS_PER_SECOND * CENTI).round() / CENTI;
    if seconds < SECONDS_PER_MINUTE {
        return format!("{seconds} s");
    }
    let minutes = (seconds / SECONDS_PER_MINUTE).floor();
    let rest = (seconds - minutes * SECONDS_PER_MINUTE).round();
    if rest == 0.0 {
        format!("{minutes} min")
    } else {
        format!("{minutes} min {rest} s")
    }
}

/// Every packet `packet` came from, nearest first, itself included: follows each [`FlowEvent::Emit`]'s
/// parents back to packets nothing produced from another (a Start input, a source's item).
#[must_use]
pub fn lineage(events: &[FlowEnvelope], packet: PacketId) -> Vec<PacketId> {
    let mut seen = HashSet::new();
    let mut order = Vec::new();
    let mut queue = VecDeque::from([packet]);
    while let Some(id) = queue.pop_front() {
        if !seen.insert(id) {
            continue;
        }
        order.push(id);
        if let Some((_, _, parents)) = emitted(events, id) {
            queue.extend(parents.iter().copied());
        }
    }
    order
}

/// The node, port and parents of the event that emitted `packet`.
#[must_use]
pub fn emitted(
    events: &[FlowEnvelope],
    packet: PacketId,
) -> Option<(&NodeId, &PortId, &[PacketId])> {
    events.iter().find_map(|envelope| match &envelope.event {
        FlowEvent::Emit {
            node,
            port,
            packet: emitted,
            parents,
            ..
        } if emitted.id == packet => Some((node, port, parents.as_slice())),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_durations_when_written_then_they_read_as_the_stop_sentences_do() {
        assert_eq!(duration(2730.0), "2.73 s");
        assert_eq!(duration(4100.0), "4.1 s");
        assert_eq!(duration(30_000.0), "30 s");
        assert_eq!(duration(300_000.0), "5 min");
        assert_eq!(duration(90_000.0), "1 min 30 s");
        assert_eq!(duration(12.0), "12 ms");
    }

    #[test]
    fn given_each_stop_reason_when_said_then_it_is_the_plan_s_sentence() {
        let completed = StopReason::Completed {
            ms: 2730.0,
            nodes: 6,
            firings: 7,
        };
        assert_eq!(
            completed.sentence(),
            "Completed in 2.73 s. 6 nodes, 7 firings."
        );
        let stuck = StopReason::Stuck {
            node: "n2".into(),
            title: "Get order".into(),
            port: "after".into(),
            port_label: "after".into(),
            cause: Some(StuckCause {
                node: "n1".into(),
                title: "Wait for IPN".into(),
                fired: false,
                port: "success".into(),
                port_label: "Response".into(),
            }),
        };
        assert_eq!(
            stuck.sentence(),
            "Get order never ran. Its input \"after\" got no packet because Wait for IPN never fired."
        );
        let timeout = StopReason::Timeout {
            after_ms: 1.0,
            waiting: vec![Waited {
                node: "n1".into(),
                title: "Wait for IPN".into(),
                noun: "callback".into(),
                seen: 3,
                nearest: Some(MissReason::ValueDiffers {
                    path: "body.order_no".into(),
                    got: Value::from("A12"),
                    want: Value::from("A13"),
                }),
            }],
            running: vec![],
        };
        assert_eq!(
            timeout.sentence(),
            "Wait for IPN timed out after 3 callbacks. None had body.order_no \"A13\"; the nearest had \"A12\"."
        );
        let idle = StopReason::Idle {
            idle_ms: 30_000.0,
            sources: vec![Listening {
                node: "n1".into(),
                title: "Order events".into(),
                noun: "record".into(),
                seen: 412,
            }],
        };
        assert_eq!(
            idle.sentence(),
            "Nothing left to run after 30 s idle. Order events was still listening (412 records seen)."
        );
        let cancelled = StopReason::Cancelled {
            by: Canceller::Agent {
                name: "opencode".into(),
            },
            at_ms: 4100.0,
        };
        assert_eq!(
            cancelled.sentence(),
            "Cancelled by an agent (opencode) at 4.1 s."
        );
        let failed = StopReason::NodeFailed {
            node: "n1".into(),
            title: "Create order".into(),
            error: "connection refused to qc-api:8080".into(),
        };
        assert_eq!(
            failed.sentence(),
            "Create order failed: connection refused to qc-api:8080."
        );
    }
}
