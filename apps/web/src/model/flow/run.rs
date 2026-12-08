//! A flow run as the canvas and the run drawer read it (plan 034, "Run logs"): the events folded
//! into each node's state, the log's rows, the timeline's bars, the replay at any seq and the
//! lineage of a packet. Pure: the session feeds it pushes or a history record.

use std::collections::{HashMap, HashSet, VecDeque};

use protocol::Status;
use protocol::flow::log::{self, Digest, Firing, Reader, Row, Seen};
use protocol::flow::{
    FiringStatus, FlowEnvelope, FlowEvent, NodeId, PacketId, PacketRef, PortId, SkipCause, StopReason, lineage,
};
use protocol::history::FlowPacket;

/// How many events lie between two cached folds: a replay at any seq replays at most this many.
pub const CHECKPOINT_EVERY: usize = 1000;
/// How many runs of one flow the session keeps from this launch.
pub const KEPT_RUNS: usize = 20;
/// How many run ids the page holds before their run shows up: acknowledged, ended, or seen
/// only mid-run. Older ones are let go.
const KEPT_WAITING: usize = 32;
/// How many events of a run the page holds before it learns which flow the run is of.
const KEPT_EARLY_EVENTS: usize = 1000;

/// Where a node stands at one point of a run.
#[derive(Debug, Clone, PartialEq)]
pub enum Phase {
    /// Not fired yet: drawn faint while a run is shown.
    Idle,
    /// Some inputs arrived, `missing` have not, since `since` ms into the run.
    Waiting {
        since: f64,
        missing: Vec<PortId>,
    },
    Running {
        since: f64,
    },
    Done {
        status: FiringStatus,
    },
    /// Never fired because a branch upstream was not taken: `because` names the router and the
    /// port it did not send on.
    Skipped {
        because: Option<SkipCause>,
    },
}

/// One node's state: its phase and, once it fired, the index of its latest firing.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeState {
    pub phase: Phase,
    pub firings: u32,
    pub latest: Option<usize>,
}

impl Default for NodeState {
    fn default() -> Self {
        Self {
            phase: Phase::Idle,
            firings: 0,
            latest: None,
        }
    }
}

/// The events up to one seq, folded.
#[derive(Debug, Clone, Default)]
pub struct Fold {
    pub reader: Reader,
    pub nodes: HashMap<NodeId, NodeState>,
    /// Packets each output carried: the count an edge shows at its midpoint.
    pub carried: HashMap<(NodeId, PortId), u32>,
    /// The output that carried the latest packet: its edges are drawn ink-dim.
    pub last_emit: Option<(NodeId, PortId)>,
    /// The latest packet each output carried, as one line: what its handle's row previews.
    pub packets: HashMap<(NodeId, PortId), String>,
    /// The seq after the last event folded: `0` before any.
    pub next: u64,
    pub t_ms: f64,
    pub stop: Option<StopReason>,
    pub graph_hash: Option<String>,
    pub ticks: Vec<Tick>,
    /// The firings started and not yet ended, by index.
    open: Vec<usize>,
    /// A firing told what its inputs read: the run comes from an engine that says so, so a
    /// firing that ended without saying it never read them.
    resolves: bool,
}

/// What a replay keeps of one point of a run: the canvas's state there, and of the firings
/// only how many had started and the ones still running. The rest it reads from the run's end.
#[derive(Debug, Clone, Default)]
struct Checkpoint {
    nodes: HashMap<NodeId, NodeState>,
    carried: HashMap<(NodeId, PortId), u32>,
    last_emit: Option<(NodeId, PortId)>,
    packets: HashMap<(NodeId, PortId), String>,
    next: u64,
    t_ms: f64,
    stop: Option<StopReason>,
    graph_hash: Option<String>,
    resolves: bool,
    ticks: usize,
    firings: usize,
    open: Vec<(usize, Firing)>,
    seen: HashMap<NodeId, Seen>,
}

/// An item a source saw, drawn as a tick on its lane.
#[derive(Debug, Clone, PartialEq)]
pub struct Tick {
    pub node: NodeId,
    pub t_ms: f64,
    pub matched: bool,
}

impl Fold {
    /// Folds one event and answers the log row it makes, if any.
    pub fn push(&mut self, envelope: &FlowEnvelope) -> Option<Row> {
        self.next = envelope.seq + 1;
        self.t_ms = self.t_ms.max(envelope.t_ms);
        let at = envelope.t_ms;
        match &envelope.event {
            FlowEvent::RunStart { graph_hash, .. } => self.graph_hash = Some(graph_hash.clone()),
            FlowEvent::Waiting { node, missing } => {
                let state = self.nodes.entry(node.clone()).or_default();
                if !matches!(state.phase, Phase::Running { .. }) {
                    let since = match &state.phase {
                        Phase::Waiting { since, .. } => *since,
                        _ => at,
                    };
                    state.phase = Phase::Waiting {
                        since,
                        missing: missing.clone(),
                    };
                }
            }
            FlowEvent::FiringStart { node, .. } => {
                let state = self.nodes.entry(node.clone()).or_default();
                state.phase = Phase::Running { since: at };
                state.firings += 1;
            }
            FlowEvent::Emit { node, port, packet, .. } => {
                let key = (node.clone(), port.clone());
                *self.carried.entry(key.clone()).or_default() += 1;
                self.packets.insert(key.clone(), compact(&packet.preview));
                self.last_emit = Some(key);
            }
            FlowEvent::FiringEnd { node, status, .. } => {
                let state = self.nodes.entry(node.clone()).or_default();
                state.phase = Phase::Done { status: *status };
            }
            FlowEvent::Received { node, verdict, .. } => self.ticks.push(Tick {
                node: node.clone(),
                t_ms: at,
                matched: matches!(verdict, protocol::flow::Verdict::Matched { .. }),
            }),
            FlowEvent::RunEnd { stop, .. } => self.stop = Some(stop.clone()),
            FlowEvent::Resolved { .. } => self.resolves = true,
            // A node that fired on another pass keeps what that firing said.
            FlowEvent::Skipped { node, because, .. } => {
                let state = self.nodes.entry(node.clone()).or_default();
                if state.firings == 0 {
                    state.phase = Phase::Skipped {
                        because: because.clone(),
                    };
                }
            }
            _ => {}
        }
        let before = self.reader.digest.firings.len();
        let row = self.reader.push(envelope);
        match &envelope.event {
            FlowEvent::FiringStart { node, .. } if self.reader.digest.firings.len() > before => {
                self.nodes.entry(node.clone()).or_default().latest = Some(before);
                self.open.push(before);
            }
            FlowEvent::FiringEnd { node, firing, .. } => {
                let firings = &self.reader.digest.firings;
                self.open.retain(|&index| {
                    firings
                        .get(index)
                        .is_none_or(|open| open.node != *node || open.firing != *firing)
                });
            }
            _ => {}
        }
        row
    }

    fn checkpoint(&self) -> Checkpoint {
        let firings = &self.reader.digest.firings;
        Checkpoint {
            nodes: self.nodes.clone(),
            carried: self.carried.clone(),
            last_emit: self.last_emit.clone(),
            packets: self.packets.clone(),
            next: self.next,
            t_ms: self.t_ms,
            stop: self.stop.clone(),
            graph_hash: self.graph_hash.clone(),
            resolves: self.resolves,
            ticks: self.ticks.len(),
            firings: firings.len(),
            open: self
                .open
                .iter()
                .filter_map(|&index| Some((index, firings.get(index)?.clone())))
                .collect(),
            seen: self.reader.digest.seen.clone(),
        }
    }

    /// The fold at `mark`, rebuilt from `ended`, a fold of the same run at or past it.
    fn resume(ended: &Self, mark: &Checkpoint) -> Self {
        let digest = Digest::rewound(
            &ended.reader.digest.firings,
            mark.firings,
            &mark.open,
            mark.seen.clone(),
        );
        Self {
            reader: Reader { digest },
            nodes: mark.nodes.clone(),
            carried: mark.carried.clone(),
            last_emit: mark.last_emit.clone(),
            packets: mark.packets.clone(),
            next: mark.next,
            t_ms: mark.t_ms,
            stop: mark.stop.clone(),
            graph_hash: mark.graph_hash.clone(),
            resolves: mark.resolves,
            ticks: ended.ticks[..mark.ticks.min(ended.ticks.len())].to_vec(),
            open: mark.open.iter().map(|(index, _)| *index).collect(),
        }
    }

    pub fn state(&self, node: &str) -> Option<&NodeState> {
        self.nodes.get(node)
    }

    pub fn firing(&self, index: usize) -> Option<&Firing> {
        self.reader.digest.firings.get(index)
    }

    /// The node's latest firing.
    pub fn latest(&self, node: &str) -> Option<&Firing> {
        self.state(node)?.latest.and_then(|index| self.firing(index))
    }

    /// The node's firing numbered `firing`.
    pub fn numbered(&self, node: &str, firing: u32) -> Option<&Firing> {
        self.reader.digest.numbered(node, firing)
    }

    /// The node's firings in the order they started.
    pub fn firings_of<'a>(&'a self, node: &'a str) -> impl Iterator<Item = &'a Firing> + 'a {
        self.reader
            .digest
            .firings
            .iter()
            .filter(move |firing| firing.node == node)
    }

    /// Which input port each packet a firing took arrived on. A firing names its packets, not
    /// its ports, so each `(port, source, source port)` wire into the node is matched to the
    /// packet its source emitted on it among those the firing took.
    pub fn inputs_of(&self, firing: &Firing, feeds: &[(&str, &str, &str)]) -> Vec<(PortId, PacketRef)> {
        feeds
            .iter()
            .filter_map(|(port, source, source_port)| {
                let packet = self
                    .firings_of(source)
                    .flat_map(|fired| fired.emitted.iter())
                    .filter(|(emitted_on, packet)| {
                        emitted_on == source_port && firing.inputs.iter().any(|taken| taken.id == packet.id)
                    })
                    .map(|(_, packet)| packet.clone())
                    .last()?;
                Some(((*port).to_owned(), packet))
            })
            .collect()
    }

    /// Every packet `firing` took, as the Input tab and the inspector's Last run show it: each
    /// wired port with what it read (when `reads_paths`, a kind whose entries read a path) and
    /// the path it read at, then any packet no wire on the canvas explains any more.
    pub fn taken(&self, firing: &Firing, feeds: &[(&str, &str, &str)], reads_paths: bool) -> Vec<Taken> {
        let mut taken = self
            .inputs_of(firing, feeds)
            .into_iter()
            .map(|(port, packet)| {
                let read = self.read(firing, &port).filter(|_| reads_paths);
                let path = firing
                    .resolved
                    .iter()
                    .find(|input| input.port == port)
                    .and_then(|input| input.path.clone());
                Taken {
                    port: Some(port),
                    packet,
                    read,
                    path,
                }
            })
            .collect::<Vec<_>>();
        let unexplained = firing
            .inputs
            .iter()
            .filter(|packet| !taken.iter().any(|known| known.packet.id == packet.id))
            .cloned()
            .collect::<Vec<_>>();
        taken.extend(unexplained.into_iter().map(|packet| Taken {
            port: None,
            packet,
            read: None,
            path: None,
        }));
        taken
    }

    /// What `firing` read on its input `port`: the value its path found, the miss, or that it
    /// ended before reading. `None` while it is still reading, and for a run recorded before
    /// firings told what they read: the whole packet the wire carried is all there is.
    pub fn read(&self, firing: &Firing, port: &str) -> Option<Read> {
        match firing.resolved.iter().find(|input| input.port == port) {
            Some(input) => Some(match (&input.value, &input.miss) {
                (_, Some(miss)) => Read::Miss(miss.clone()),
                (Some(value), None) => Read::Value(value.clone()),
                (None, None) => Read::Unresolved,
            }),
            None => (self.resolves && firing.status.is_some()).then_some(Read::Unresolved),
        }
    }

    /// The nodes the run knew: every node an event named.
    pub fn known(&self) -> impl Iterator<Item = &NodeId> {
        self.nodes.keys()
    }

    /// What the canvas draws of this point of the run.
    pub fn look(&self) -> Look {
        let nodes = self
            .nodes
            .iter()
            .map(|(id, state)| {
                let latest = self.latest(id);
                let look = NodeLook {
                    phase: state.phase.clone(),
                    summary: latest.and_then(summary),
                    pass: latest.and_then(|firing| protocol::flow::pass(&firing.frame)),
                };
                (id.clone(), look)
            })
            .collect();
        Look {
            nodes,
            carried: self.carried.clone(),
            last_emit: self.last_emit.clone(),
            packets: self.packets.clone(),
            taken: self
                .nodes
                .keys()
                .filter_map(|id| {
                    let latest = self.latest(id)?;
                    (!latest.inputs.is_empty()).then(|| (id.clone(), latest.inputs.clone()))
                })
                .collect(),
            reads: self
                .nodes
                .keys()
                .filter_map(|id| {
                    let latest = self.latest(id)?;
                    let ports: HashMap<PortId, Read> = latest
                        .resolved
                        .iter()
                        .filter_map(|input| Some((input.port.clone(), self.read(latest, &input.port)?)))
                        .collect();
                    let unresolved = ports.is_empty() && self.resolves && latest.status.is_some();
                    (!ports.is_empty() || unresolved).then(|| (id.clone(), Reads { ports, unresolved }))
                })
                .collect(),
            t_ms: self.t_ms,
        }
    }
}

/// What a firing's input read.
#[derive(Debug, Clone, PartialEq)]
pub enum Read {
    /// The value at the input's path, or the whole packet when it reads no path.
    Value(PacketRef),
    /// The path found nothing in the packet: the firing failed on it.
    Miss(String),
    /// The firing ended before it read its inputs.
    Unresolved,
}

/// A packet a firing took.
#[derive(Debug, Clone, PartialEq)]
pub struct Taken {
    /// The input it arrived on; `None` when no wire on the canvas feeds the firing it any more.
    pub port: Option<PortId>,
    /// The whole packet the wire carried.
    pub packet: PacketRef,
    /// What the input read of it, for a kind that says so.
    pub read: Option<Read>,
    /// The path it read at; `None` when it took the whole packet.
    pub path: Option<String>,
}

/// What a node's latest firing read on each input, for its card.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Reads {
    pub ports: HashMap<PortId, Read>,
    /// The firing ended without reading any input.
    pub unresolved: bool,
}

impl Reads {
    /// What the input `port` read, `None` when the firing says nothing of it.
    pub fn of(&self, port: &str) -> Option<Read> {
        self.ports
            .get(port)
            .cloned()
            .or_else(|| self.unresolved.then_some(Read::Unresolved))
    }
}

/// A packet's preview on one line with its whitespace folded: what a card shows of a value,
/// cut by the card's width rather than by length.
pub fn one_line(preview: &str) -> String {
    preview.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A run at one point as the canvas paints it: small, so a memo can compare it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Look {
    pub nodes: HashMap<NodeId, NodeLook>,
    pub carried: HashMap<(NodeId, PortId), u32>,
    pub last_emit: Option<(NodeId, PortId)>,
    pub packets: HashMap<(NodeId, PortId), String>,
    /// What each node's latest firing took, in the order it took it: a sink's card shows it.
    pub taken: HashMap<NodeId, Vec<PacketRef>>,
    /// What each node's latest firing read on its inputs.
    pub reads: HashMap<NodeId, Reads>,
    pub t_ms: f64,
}

impl Look {
    /// The card the run is about: the node that started running last, else the first, by id, of
    /// those that failed. `None` for a run that passed, which the whole flow shows.
    pub fn focus(&self) -> Option<&NodeId> {
        let running = self
            .nodes
            .iter()
            .filter_map(|(id, look)| match look.phase {
                Phase::Running { since } => Some((id, since)),
                _ => None,
            })
            .max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(a.0)));
        if let Some((id, _)) = running {
            return Some(id);
        }
        self.nodes
            .iter()
            .filter(|(_, look)| look.summary.as_ref().is_some_and(|summary| summary.failed))
            .map(|(id, _)| id)
            .min()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct NodeLook {
    pub phase: Phase,
    /// The latest finished firing's header text.
    pub summary: Option<Summary>,
    /// The loop pass the latest firing ran for, `3/10`; `None` outside any loop.
    pub pass: Option<String>,
}

/// What a node's header says of its latest firing: `200 · 182 ms`, `done · 2 ms` or
/// `failed · 7 ms`, and the error a failed one ended with.
#[derive(Debug, Clone, PartialEq)]
pub struct Summary {
    pub status: Option<Status>,
    /// The verdict before the time: the status code, `done`, `stopped` or `failed`.
    pub verdict: String,
    pub took: String,
    pub failed: bool,
    pub error: Option<String>,
}

const DONE: &str = "done";
const STOPPED: &str = "stopped";
const FAILED: &str = "failed";

/// The header's account of one finished firing: its HTTP status when it sent a request.
pub fn summary(firing: &Firing) -> Option<Summary> {
    let status = firing.status?;
    let failed = status == FiringStatus::Failed || firing.requests.iter().any(|request| request.failed > 0);
    let request = firing.requests.last();
    let code = request.and_then(|request| request.status.clone());
    let took = request
        .and_then(|request| request.duration_ms)
        .filter(|_| code.is_some())
        .map_or_else(|| protocol::flow::duration(firing.ms), protocol::flow::duration);
    let error = failed.then(|| {
        firing
            .error
            .clone()
            .or_else(|| firing.requests.iter().find_map(|request| request.failure.clone()))
            .unwrap_or_else(|| firing.outcome().0)
    });
    let (verdict, status) = match code {
        _ if failed => (FAILED.to_owned(), None),
        Some(code) => {
            let parsed = code
                .parse::<u16>()
                .map_or_else(|_| Status::Name(code.clone()), Status::Code);
            (code, Some(parsed))
        }
        None if status == FiringStatus::Stopped => (STOPPED.to_owned(), None),
        None => (DONE.to_owned(), None),
    };
    Some(Summary {
        status,
        verdict,
        took,
        failed,
        error,
    })
}

/// How long one preview value may run before it is cut.
const PREVIEW_TEXT: usize = 10;
const ELLIPSIS: char = '…';

/// A packet's preview on one line, the way a port row shows it: `{ token: "eyJhbGciOi…" }`,
/// `"admin"`. A preview the engine cut mid-value is not JSON, so it keeps its own text with its
/// whitespace folded.
pub fn compact(preview: &str) -> String {
    match serde_json::from_str::<serde_json::Value>(preview) {
        Ok(value) => brief(&value, true),
        Err(_) => preview.split_whitespace().collect::<Vec<_>>().join(" "),
    }
}

fn brief(value: &serde_json::Value, top: bool) -> String {
    use serde_json::Value;
    match value {
        Value::String(text) => {
            let cut: String = text.chars().take(PREVIEW_TEXT).collect();
            if cut.len() < text.len() {
                format!("\"{cut}{ELLIPSIS}\"")
            } else {
                format!("\"{text}\"")
            }
        }
        Value::Object(fields) if top && !fields.is_empty() => {
            let inner: Vec<String> = fields
                .iter()
                .map(|(key, value)| format!("{key}: {}", brief(value, false)))
                .collect();
            format!("{{ {} }}", inner.join(", "))
        }
        Value::Object(fields) if fields.is_empty() => "{}".to_owned(),
        Value::Object(_) => format!("{{{ELLIPSIS}}}"),
        Value::Array(items) => format!("[{}]", items.len()),
        other => other.to_string(),
    }
}

/// One run of a flow: its events, its rows, and the folds a replay starts from.
#[derive(Debug, Clone)]
pub struct Run {
    pub id: String,
    /// The flow's node id.
    pub file: String,
    /// Wall clock of the run's start in unix ms, for the run picker.
    pub started: f64,
    pub events: Vec<FlowEnvelope>,
    pub rows: Vec<Row>,
    pub fold: Fold,
    checkpoints: Vec<Checkpoint>,
    /// Still streaming: no `flow-done` yet.
    pub live: bool,
    /// The engine's error when the run ended without a `run-end`.
    pub error: Option<String>,
    /// The history row this was read from; `None` for a run of this launch.
    pub history: Option<i64>,
    /// The packets the history kept of a run read from it: the body handles its events name
    /// were the store's of a launch long gone.
    pub kept: HashMap<PacketId, FlowPacket>,
}

impl Run {
    pub fn new(id: String, file: String, started: f64) -> Self {
        Self {
            id,
            file,
            started,
            events: Vec::new(),
            rows: Vec::new(),
            fold: Fold::default(),
            checkpoints: vec![Checkpoint::default()],
            live: true,
            error: None,
            history: None,
            kept: HashMap::new(),
        }
    }

    /// A finished run read back from history.
    pub fn recorded(id: String, file: String, started: f64, history: i64, events: &[FlowEnvelope]) -> Self {
        let mut run = Self::new(id, file, started);
        run.history = Some(history);
        run.extend(events);
        run.live = false;
        run
    }

    /// The packets the history kept of it, to read instead of the handles its events name.
    #[must_use]
    pub fn with_kept(mut self, packets: Vec<FlowPacket>) -> Self {
        self.kept = packets.into_iter().map(|packet| (packet.id, packet)).collect();
        self
    }

    pub fn extend(&mut self, events: &[FlowEnvelope]) {
        for envelope in events {
            // The engine numbers a run's events in order: one at or before the last folded is a
            // repeat, and folding it would move the run backwards.
            if !self.events.is_empty() && envelope.seq < self.fold.next {
                continue;
            }
            if let Some(row) = self.fold.push(envelope) {
                self.rows.push(row);
            }
            self.events.push(envelope.clone());
            if self.events.len().is_multiple_of(CHECKPOINT_EVERY) {
                self.checkpoints.push(self.fold.checkpoint());
            }
        }
    }

    pub fn finish(&mut self, error: Option<String>) {
        self.live = false;
        self.error = error;
    }

    /// The run as it stood after the event at `seq`: the cached fold before it, plus the rest.
    pub fn at(&self, seq: u64) -> Fold {
        let count = self.events.partition_point(|envelope| envelope.seq <= seq);
        if count == self.events.len() {
            return self.fold.clone();
        }
        let checkpoint = (count / CHECKPOINT_EVERY).min(self.checkpoints.len() - 1);
        let mut fold = Fold::resume(&self.fold, &self.checkpoints[checkpoint]);
        for envelope in &self.events[checkpoint * CHECKPOINT_EVERY..count] {
            fold.push(envelope);
        }
        fold
    }

    /// Where a replay stops to show `node`'s firing number `firing`: the event that ended it,
    /// or the one that started it while it still runs.
    pub fn seq_of_firing(&self, node: &str, firing: u32) -> Option<u64> {
        let mut started = None;
        for envelope in &self.events {
            match &envelope.event {
                FlowEvent::FiringStart {
                    node: at,
                    firing: number,
                    ..
                } if at == node && *number == firing => {
                    started = Some(envelope.seq);
                }
                FlowEvent::FiringEnd {
                    node: at,
                    firing: number,
                    ..
                } if at == node && *number == firing => {
                    return Some(envelope.seq);
                }
                _ => {}
            }
        }
        started
    }

    /// The seq of the last event at or before `t_ms`: where a drag on the timeline lands.
    pub fn seq_at(&self, t_ms: f64) -> Option<u64> {
        let count = self.events.partition_point(|envelope| envelope.t_ms <= t_ms);
        count.checked_sub(1).map(|index| self.events[index].seq)
    }

    /// How long the run took, or has taken so far by its events.
    pub fn span_ms(&self) -> f64 {
        match &self.fold.stop {
            Some(StopReason::Completed { ms, .. }) => ms.max(self.fold.t_ms),
            _ => self.fold.t_ms,
        }
    }

    /// The one line under the run picker: why the run stopped, or that it still runs.
    pub fn sentence(&self) -> String {
        if let Some(stop) = &self.fold.stop {
            return stop.sentence();
        }
        if let Some(error) = &self.error {
            return error.clone();
        }
        if self.live {
            return "Running.".to_owned();
        }
        "The run ended without a stop reason.".to_owned()
    }

    /// `passed`, `failed`, `cancelled` or `running`: the picker's word for the run.
    pub fn verdict(&self) -> &'static str {
        if self.live {
            return "running";
        }
        match &self.fold.stop {
            Some(StopReason::Completed { .. }) if self.error.is_none() => "passed",
            Some(StopReason::Cancelled { .. }) => "cancelled",
            _ => "failed",
        }
    }

    /// The graph hash the run was compiled from.
    pub fn graph_hash(&self) -> Option<&str> {
        self.fold.graph_hash.as_deref()
    }

    /// The nodes an event of the run named that the flow no longer has: drawn as ghosts.
    pub fn ghosts(&self, present: &HashSet<&str>) -> Vec<NodeId> {
        let mut ghosts: Vec<NodeId> = self
            .fold
            .known()
            .filter(|node| !present.contains(node.as_str()))
            .cloned()
            .collect();
        ghosts.sort();
        ghosts
    }
}

/// The runs of this launch, newest first, and the run ids the engine acknowledged that have not
/// started yet.
#[derive(Debug, Clone, Default)]
pub struct Runs {
    pub runs: Vec<Run>,
    /// Acknowledged, not started: the run's flow and when it was asked for.
    pending: Waiting<(String, f64)>,
    /// Done before the page knew the run.
    ended: Waiting<Option<String>>,
    /// Events of a run whose start the page did not see, until it learns the run's flow.
    early: Waiting<Vec<FlowEnvelope>>,
}

/// Run ids waiting for their run, oldest first, at most `KEPT_WAITING` of them.
#[derive(Debug, Clone)]
struct Waiting<T>(VecDeque<(String, T)>);

impl<T> Default for Waiting<T> {
    fn default() -> Self {
        Self(VecDeque::new())
    }
}

impl<T> Waiting<T> {
    fn insert(&mut self, id: &str, value: T) {
        self.remove(id);
        if self.0.len() == KEPT_WAITING {
            self.0.pop_front();
        }
        self.0.push_back((id.to_owned(), value));
    }

    fn remove(&mut self, id: &str) -> Option<T> {
        let at = self.0.iter().position(|(held, _)| held == id)?;
        self.0.remove(at).map(|(_, value)| value)
    }

    fn get_mut(&mut self, id: &str) -> Option<&mut T> {
        self.0.iter_mut().find(|(held, _)| held == id).map(|(_, value)| value)
    }
}

impl Runs {
    /// The engine acknowledged `run_id` for `file`: a `flow-done` that beats `run-start` (a flow
    /// that does not compile) still lands on the right flow.
    pub fn acknowledged(&mut self, run_id: &str, file: &str, now: f64) {
        if self.find(run_id).is_some() {
            return;
        }
        let early = self.early.remove(run_id);
        let ended = self.ended.remove(run_id);
        if early.is_none() && ended.is_none() {
            self.pending.insert(run_id, (file.to_owned(), now));
            return;
        }
        let mut run = Run::new(run_id.to_owned(), file.to_owned(), now);
        run.extend(&early.unwrap_or_default());
        if let Some(error) = ended {
            run.finish(error);
        }
        self.insert(run);
    }

    pub fn events(&mut self, events: &[FlowEnvelope], now: f64) {
        let mut start = 0;
        while start < events.len() {
            let id = &events[start].run_id;
            let end = events[start..]
                .iter()
                .position(|envelope| &envelope.run_id != id)
                .map_or(events.len(), |offset| start + offset);
            self.batch(&events[start..end], now);
            start = end;
        }
    }

    fn batch(&mut self, events: &[FlowEnvelope], now: f64) {
        let id = events[0].run_id.clone();
        if self.find(&id).is_none() {
            let FlowEvent::RunStart { file, .. } = &events[0].event else {
                let Some((file, started)) = self.pending.remove(&id) else {
                    self.hold(&id, events);
                    return;
                };
                self.insert(Run::new(id.clone(), file, started));
                return self.batch(events, now);
            };
            let started = self.pending.remove(&id).map_or(now, |(_, at)| at);
            self.insert(Run::new(id.clone(), file.clone(), started));
        }
        if let Some(run) = self.find_mut(&id) {
            run.extend(events);
        }
    }

    /// Keeps the events of a run the page cannot place yet, for when its acknowledgement comes.
    fn hold(&mut self, id: &str, events: &[FlowEnvelope]) {
        if self.early.get_mut(id).is_none() {
            self.early.insert(id, Vec::new());
        }
        if let Some(held) = self.early.get_mut(id) {
            let room = KEPT_EARLY_EVENTS.saturating_sub(held.len());
            held.extend(events.iter().take(room).cloned());
        }
    }

    pub fn done(&mut self, run_id: &str, error: Option<String>) {
        if let Some(run) = self.find_mut(run_id) {
            run.finish(error);
            return;
        }
        if let Some((file, started)) = self.pending.remove(run_id) {
            let mut run = Run::new(run_id.to_owned(), file, started);
            run.finish(error);
            self.insert(run);
            return;
        }
        self.ended.insert(run_id, error);
    }

    fn insert(&mut self, run: Run) {
        self.runs.insert(0, run);
        let file = self.runs[0].file.clone();
        let mut kept = 0;
        self.runs.retain(|run| {
            if run.file != file {
                return true;
            }
            kept += 1;
            kept <= KEPT_RUNS
        });
    }

    pub fn find(&self, run_id: &str) -> Option<&Run> {
        self.runs.iter().find(|run| run.id == run_id)
    }

    fn find_mut(&mut self, run_id: &str) -> Option<&mut Run> {
        self.runs.iter_mut().find(|run| run.id == run_id)
    }

    /// The runs of one flow, newest first.
    pub fn of<'a>(&'a self, file: &'a str) -> impl Iterator<Item = &'a Run> + 'a {
        self.runs.iter().filter(move |run| run.file == file)
    }

    /// The flow's run still streaming, if any.
    pub fn live(&self, file: &str) -> Option<&Run> {
        self.runs.iter().find(|run| run.live && run.file == file)
    }
}

/// One step of "Where this came from": the packet, the node and the output that emitted it.
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub node: NodeId,
    pub port: PortId,
    pub packet: PacketRef,
}

/// A firing's inputs walked back to the run's start, oldest first, and the path to light.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Lineage {
    pub chain: Vec<Link>,
    pub nodes: HashSet<NodeId>,
    pub outputs: HashSet<(NodeId, PortId)>,
}

impl Lineage {
    /// Lights an edge when its source carried a packet of the chain into a node of it.
    pub fn lights(&self, source: &str, port: &str, target: &str) -> bool {
        self.nodes.contains(target) && self.outputs.contains(&(source.to_owned(), port.to_owned()))
    }
}

/// The lineage of the packets `firing` consumed, the firing's own node included.
pub fn lineage_of(events: &[FlowEnvelope], firing: &Firing) -> Lineage {
    let mut emitters: HashMap<PacketId, (&NodeId, &PortId, &PacketRef)> = HashMap::new();
    for envelope in events {
        if let FlowEvent::Emit { node, port, packet, .. } = &envelope.event {
            emitters.insert(packet.id, (node, port, packet));
        }
    }
    let mut packets: Vec<PacketId> = Vec::new();
    for input in &firing.inputs {
        for id in lineage(events, input.id) {
            if !packets.contains(&id) {
                packets.push(id);
            }
        }
    }
    packets.sort_unstable();
    let mut found = Lineage::default();
    found.nodes.insert(firing.node.clone());
    for id in packets {
        let Some((node, port, packet)) = emitters.get(&id) else {
            continue;
        };
        found.nodes.insert((*node).clone());
        found.outputs.insert(((*node).clone(), (*port).clone()));
        found.chain.push(Link {
            node: (*node).clone(),
            port: (*port).clone(),
            packet: (*packet).clone(),
        });
    }
    found
}

/// The log as text, the way the CLI prints it: what "Copy log" puts on the clipboard.
pub fn log_text(run: &Run, names: &impl log::Names) -> String {
    let mut text = String::new();
    for row in &run.rows {
        text.push_str(&format!(
            "{}  {}  {}  {}\n",
            log::offset(row.t_ms),
            names.node(&row.node),
            row.detail,
            row.outcome
        ));
    }
    text.push_str(&run.sentence());
    text.push('\n');
    text
}

/// A pass of an outermost loop: the loop node, its firing and the pass's index.
pub type PassKey = (NodeId, u32, u32);

/// One line of the drawer's log: a row, or the folded header of a loop pass whose rows follow
/// it when it is open.
#[derive(Debug, Clone, PartialEq)]
pub enum LogLine {
    /// The row at this index of the rows given.
    Row(usize),
    Pass {
        key: PassKey,
        /// `3/10`.
        pass: String,
        rows: usize,
        open: bool,
    },
}

/// The log's rows with each pass of a loop folded under one line where its first row stood, so
/// a loop of a thousand passes reads as a thousand lines and not as every firing in them. A pass
/// is open when `open` holds it or when it holds the `picked` row.
pub fn log_lines(rows: &[Row], fold: &Fold, open: &HashSet<PassKey>, picked: Option<u64>) -> Vec<LogLine> {
    let passes: Vec<Option<(PassKey, u32)>> = rows
        .iter()
        .map(|row| {
            let firing = fold.numbered(&row.node, row.firing?)?;
            let outer = firing.frame.first()?;
            Some(((outer.node.clone(), outer.firing, outer.index), outer.total))
        })
        .collect();
    let mut members: HashMap<&PassKey, Vec<usize>> = HashMap::new();
    for (index, pass) in passes.iter().enumerate() {
        if let Some((key, _)) = pass {
            members.entry(key).or_default().push(index);
        }
    }
    let mut lines = Vec::with_capacity(rows.len());
    for (index, pass) in passes.iter().enumerate() {
        let Some((key, total)) = pass else {
            lines.push(LogLine::Row(index));
            continue;
        };
        let Some(inside) = members.get(key) else {
            continue;
        };
        if inside.first() != Some(&index) {
            continue;
        }
        let shown = open.contains(key) || inside.iter().any(|at| Some(rows[*at].seq) == picked);
        lines.push(LogLine::Pass {
            key: key.clone(),
            pass: format!("{}/{total}", key.2 + 1),
            rows: inside.len(),
            open: shown,
        });
        if shown {
            lines.extend(inside.iter().map(|at| LogLine::Row(*at)));
        }
    }
    lines
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use protocol::sample::{SAMPLE_FLOW_ID, recorded_flow_run};

    const RUN: &str = "flow-1";

    fn recorded() -> Run {
        let events = recorded_flow_run(RUN);
        let mut run = Run::new(RUN.to_owned(), SAMPLE_FLOW_ID.to_owned(), 0.0);
        run.extend(&events);
        run.finish(None);
        run
    }

    #[test]
    fn given_a_shown_run_when_asked_its_focus_then_the_latest_running_node_wins_over_a_failed_one() {
        let node = |phase: Phase, failed: bool| NodeLook {
            phase,
            summary: failed.then(|| Summary {
                status: None,
                verdict: FAILED.to_owned(),
                took: "7 ms".to_owned(),
                failed: true,
                error: None,
            }),
            pass: None,
        };
        let done = || Phase::Done {
            status: FiringStatus::Ok,
        };
        let mut look = Look::default();
        look.nodes.insert("a".into(), node(done(), false));
        assert_eq!(look.focus(), None, "a run that passed has no one card");

        look.nodes.insert(
            "z".into(),
            node(
                Phase::Done {
                    status: FiringStatus::Failed,
                },
                true,
            ),
        );
        look.nodes.insert("b".into(), node(done(), true));
        assert_eq!(look.focus().map(String::as_str), Some("b"));

        look.nodes
            .insert("c".into(), node(Phase::Running { since: 10.0 }, false));
        look.nodes
            .insert("d".into(), node(Phase::Running { since: 40.0 }, false));
        assert_eq!(look.focus().map(String::as_str), Some("d"));
    }

    #[test]
    fn given_the_recorded_run_when_folded_then_every_node_is_done_and_the_run_passed() {
        let run = recorded();
        for node in ["st4rt001", "l0gin001", "pr0f1le1", "0utput01", "v1ewer01"] {
            let state = run.fold.state(node).unwrap_or_else(|| unreachable!());
            assert_eq!(
                state.phase,
                Phase::Done {
                    status: FiringStatus::Ok
                }
            );
            assert_eq!(state.firings, 1);
        }
        assert_eq!(run.verdict(), "passed");
        assert!(run.sentence().starts_with("Completed"), "{}", run.sentence());
    }

    #[test]
    fn given_a_request_firing_when_summarised_then_it_reads_status_and_time() {
        let run = recorded();
        let firing = run.fold.latest("l0gin001").unwrap_or_else(|| unreachable!());
        let summary = summary(firing).unwrap_or_else(|| unreachable!());
        assert_eq!(summary.status, Some(Status::Code(200)));
        assert_eq!(summary.verdict, "200");
        assert!(summary.took.ends_with("ms"), "{}", summary.took);
        assert!(!summary.failed && summary.error.is_none());
        let start = run.fold.latest("st4rt001").and_then(super::summary);
        assert_eq!(start.map(|summary| summary.verdict), Some(DONE.to_owned()));
    }

    #[test]
    fn given_a_packet_when_previewed_then_it_reads_on_one_line_with_long_text_cut() {
        assert_eq!(
            compact("{\n  \"token\": \"eyJhbGciOiJIUzI1NiJ9\",\n  \"n\": 2\n}"),
            "{ token: \"eyJhbGciOi…\", n: 2 }"
        );
        assert_eq!(compact("\"admin\""), "\"admin\"");
        assert_eq!(compact("{\"a\": {\"b\": 1}, \"c\": [1, 2]}"), "{ a: {…}, c: [2] }");
        assert_eq!(compact("{\"cut\":  \"mid"), "{\"cut\": \"mid");
    }

    #[test]
    fn given_a_variable_reading_a_path_when_its_firing_is_folded_then_the_value_it_read_shows_not_the_packet() {
        let run = recorded();
        let look = run.fold.look();
        let reads = look.reads.get("pr0f1le1").unwrap_or_else(|| unreachable!());

        let Some(Read::Value(token)) = reads.of("requestVariables|v0tok001") else {
            unreachable!("the token variable read a value")
        };
        assert_eq!(one_line(&token.preview), "\"jwt-123\"");
        assert!(matches!(reads.of("requestVariables|v0url002"), Some(Read::Value(_))));
        assert_eq!(reads.of("@"), None);
    }

    #[test]
    fn given_a_firing_when_what_it_took_is_listed_then_each_wire_says_what_it_read_and_an_unwired_packet_stays() {
        let run = recorded();
        let profile = run.fold.latest("pr0f1le1").unwrap_or_else(|| unreachable!());
        // Only the token's wire is still on the canvas: the url packet is no wire's any more.
        let feeds = [("requestVariables|v0tok001", "l0gin001", "success")];

        let taken = run.fold.taken(profile, &feeds, true);

        assert_eq!(taken.len(), profile.inputs.len());
        let token = &taken[0];
        assert_eq!(token.port.as_deref(), Some("requestVariables|v0tok001"));
        assert_eq!(token.path.as_deref(), Some("body.data.token"));
        assert!(matches!(&token.read, Some(Read::Value(value)) if one_line(&value.preview) == "\"jwt-123\""));
        assert!(
            taken[1..]
                .iter()
                .all(|other| other.port.is_none() && other.read.is_none())
        );
        let whole = run.fold.taken(profile, &feeds, false);
        assert_eq!(whole[0].read, None, "a kind that reads no path took the packet whole");
    }

    #[test]
    fn given_a_run_recorded_before_firings_told_what_they_read_when_folded_then_nothing_is_said() {
        let events: Vec<FlowEnvelope> = recorded_flow_run(RUN)
            .into_iter()
            .filter(|envelope| !matches!(envelope.event, FlowEvent::Resolved { .. }))
            .collect();
        let mut run = Run::new(RUN.to_owned(), SAMPLE_FLOW_ID.to_owned(), 0.0);
        run.extend(&events);
        let profile = run.fold.latest("pr0f1le1").unwrap_or_else(|| unreachable!()).clone();

        assert_eq!(run.fold.read(&profile, "requestVariables|v0tok001"), None);
        assert!(run.fold.look().reads.is_empty());
    }

    #[test]
    fn given_a_firing_that_ended_before_reading_when_folded_then_its_inputs_are_not_resolved() {
        let mut events: Vec<FlowEnvelope> = recorded_flow_run(RUN)
            .into_iter()
            .filter(|envelope| !matches!(&envelope.event, FlowEvent::Resolved { node, .. } if node == "pr0f1le1"))
            .collect();
        for (seq, envelope) in events.iter_mut().enumerate() {
            envelope.seq = seq as u64;
        }
        let mut run = Run::new(RUN.to_owned(), SAMPLE_FLOW_ID.to_owned(), 0.0);
        run.extend(&events);
        let reads = run
            .fold
            .look()
            .reads
            .remove("pr0f1le1")
            .unwrap_or_else(|| unreachable!());

        assert_eq!(reads.of("requestVariables|v0tok001"), Some(Read::Unresolved));
    }

    #[test]
    fn given_the_recorded_run_when_folded_then_each_output_keeps_its_latest_packet() {
        let run = recorded();
        let look = run.fold.look();

        assert!(
            look.packets
                .contains_key(&("l0gin001".to_owned(), "success".to_owned()))
        );
        assert!(look.packets.values().all(|preview| !preview.contains('\n')));
    }

    #[test]
    fn given_a_firing_when_its_inputs_are_matched_to_wires_then_each_port_gets_the_packet_it_took() {
        let run = recorded();
        let firing = run.fold.latest("pr0f1le1").unwrap_or_else(|| unreachable!());
        let feeds = [
            ("requestVariables|v0url002", "st4rt001", "output|in0url01"),
            ("requestVariables|v0tok001", "l0gin001", "success"),
            ("@", "st4rt001", "output|in0usr01"),
        ];

        let inputs = run.fold.inputs_of(firing, &feeds);

        let ports: Vec<(&str, u64)> = inputs.iter().map(|(port, packet)| (port.as_str(), packet.id)).collect();
        assert_eq!(
            ports,
            [("requestVariables|v0url002", 1), ("requestVariables|v0tok001", 4)]
        );
    }

    #[test]
    fn given_a_seq_before_a_firing_when_replayed_then_the_node_waits_and_later_ones_are_idle() {
        let run = recorded();
        let fold = run.at(5);
        assert!(matches!(
            fold.state("pr0f1le1").map(|state| &state.phase),
            Some(Phase::Waiting { .. })
        ));
        assert!(fold.state("v1ewer01").is_none());
        assert_eq!(
            fold.last_emit,
            Some(("st4rt001".to_owned(), "output|in0usr01".to_owned()))
        );
    }

    #[test]
    fn given_a_run_when_replayed_from_history_then_the_node_states_equal_the_live_ones() {
        let live = recorded();
        let replayed = Run::recorded(
            RUN.to_owned(),
            SAMPLE_FLOW_ID.to_owned(),
            0.0,
            1,
            &recorded_flow_run(RUN),
        );
        assert_eq!(live.fold.nodes, replayed.fold.nodes);
        assert_eq!(live.rows, replayed.rows);
        assert_eq!(live.sentence(), replayed.sentence());
    }

    #[test]
    fn given_many_events_when_replayed_at_a_seq_then_the_checkpoint_fold_equals_a_full_fold() {
        let events = synthetic(2500);
        let mut run = Run::new(RUN.to_owned(), SAMPLE_FLOW_ID.to_owned(), 0.0);
        run.extend(&events);
        let at = 2100;
        let mut direct = Fold::default();
        for envelope in events.iter().filter(|envelope| envelope.seq <= at) {
            direct.push(envelope);
        }
        let replayed = run.at(at);
        assert_eq!(replayed.nodes, direct.nodes);
        assert_eq!(replayed.carried, direct.carried);
        assert_eq!(replayed.next, at + 1);
        assert_eq!(replayed.reader.digest.firings, direct.reader.digest.firings);
        assert_eq!(replayed.look(), direct.look());
        assert_eq!(
            replayed.open, direct.open,
            "the firing open at the checkpoint is open again"
        );
    }

    #[test]
    fn given_an_emitted_packet_when_lineage_is_walked_then_it_reaches_the_start_input() {
        let run = recorded();
        let firing = run.fold.latest("v1ewer01").unwrap_or_else(|| unreachable!());
        let found = lineage_of(&run.events, firing);
        let chain: Vec<&str> = found.chain.iter().map(|link| link.node.as_str()).collect();
        assert_eq!(chain, ["st4rt001", "l0gin001", "pr0f1le1"]);
        assert!(found.lights("l0gin001", "success", "pr0f1le1"));
        assert!(!found.lights("pr0f1le1", "success", "0utput01"));
    }

    #[test]
    fn given_a_changed_graph_when_an_old_run_is_replayed_then_missing_nodes_are_ghosts() {
        let run = recorded();
        let present: HashSet<&str> = ["st4rt001", "l0gin001", "0utput01"].into();
        assert_eq!(run.ghosts(&present), ["pr0f1le1", "v1ewer01"]);
    }

    #[test]
    fn given_a_done_before_the_acknowledgement_when_acknowledged_then_the_flow_shows_the_failed_run() {
        let mut runs = Runs::default();
        runs.done("flow-9", Some("The flow does not compile.".to_owned()));
        assert!(runs.of(SAMPLE_FLOW_ID).next().is_none());
        runs.acknowledged("flow-9", SAMPLE_FLOW_ID, 5.0);
        let run = runs.of(SAMPLE_FLOW_ID).next().unwrap_or_else(|| unreachable!());
        assert_eq!(run.verdict(), "failed");
        assert_eq!(run.sentence(), "The flow does not compile.");
    }

    #[test]
    fn given_batched_events_when_received_then_the_run_streams_until_done() {
        let mut runs = Runs::default();
        runs.acknowledged(RUN, SAMPLE_FLOW_ID, 7.0);
        let events = recorded_flow_run(RUN);
        runs.events(&events[..10], 9.0);
        let live = runs.live(SAMPLE_FLOW_ID).unwrap_or_else(|| unreachable!());
        assert_eq!(live.started, 7.0);
        assert_eq!(live.events.len(), 10);
        runs.events(&events[10..], 9.0);
        runs.done(RUN, None);
        assert!(runs.live(SAMPLE_FLOW_ID).is_none());
        assert_eq!(runs.find(RUN).map(Run::verdict), Some("passed"));
    }

    #[test]
    fn given_a_repeated_batch_when_received_then_the_run_does_not_move_backwards() {
        let mut runs = Runs::default();
        let events = recorded_flow_run(RUN);
        runs.events(&events[..20], 1.0);
        runs.events(&events[10..20], 1.0);
        let run = runs.find(RUN).unwrap_or_else(|| unreachable!());
        assert_eq!(run.events.len(), 20);
        assert_eq!(run.fold.next, 20);
    }

    #[test]
    fn given_events_before_the_page_knows_the_run_when_acknowledged_then_they_are_its() {
        let mut runs = Runs::default();
        let events = recorded_flow_run(RUN);
        runs.events(&events[1..5], 1.0);
        assert!(runs.find(RUN).is_none());
        runs.acknowledged(RUN, SAMPLE_FLOW_ID, 2.0);
        runs.events(&events[5..], 3.0);
        assert_eq!(runs.find(RUN).map(|run| run.events.len()), Some(events.len() - 1));
    }

    #[test]
    fn given_many_runs_never_seen_when_they_end_then_the_page_holds_only_the_latest() {
        let mut runs = Runs::default();
        for number in 0..KEPT_WAITING * 3 {
            runs.done(&format!("flow-{number}"), None);
        }
        assert_eq!(runs.ended.0.len(), KEPT_WAITING);
        assert!(
            runs.ended
                .0
                .iter()
                .any(|(id, _)| id == &format!("flow-{}", KEPT_WAITING * 3 - 1))
        );
    }

    #[test]
    fn given_a_time_on_the_axis_when_scrubbed_then_it_lands_on_the_last_event_before_it() {
        let run = recorded();
        assert_eq!(run.seq_at(0.1), None);
        assert_eq!(run.seq_at(1.0), Some(6));
        assert_eq!(run.seq_at(1_000.0), Some(38));
    }

    #[test]
    fn given_a_loop_of_two_passes_when_the_log_is_lined_then_each_pass_folds_under_one_line() {
        let mut events = Vec::new();
        let mut fire = |node: &str, firing: u32, frame: serde_json::Value| {
            for event in [
                serde_json::json!({"type": "firing-start", "node": node, "firing": firing, "inputs": [], "frame": frame}),
                serde_json::json!({"type": "firing-end", "node": node, "firing": firing,
                    "status": "ok", "ms": 1.0, "error": null}),
            ] {
                let seq = events.len();
                let envelope = serde_json::json!({"runId": RUN, "seq": seq, "tMs": seq, "event": event});
                events.push(serde_json::from_value::<FlowEnvelope>(envelope).unwrap_or_else(|_| unreachable!()));
            }
        };
        let pass = |index: u32| serde_json::json!([{"node": "f0r00001", "firing": 1, "index": index, "total": 2}]);
        fire("f0r00001", 1, serde_json::json!([]));
        fire("3val0001", 1, pass(0));
        fire("3val0001", 2, pass(1));
        fire("r3q00001", 1, pass(0));
        fire("c0llect1", 1, serde_json::json!([]));
        let mut run = Run::new(RUN.to_owned(), SAMPLE_FLOW_ID.to_owned(), 0.0);
        run.extend(&events);

        let first: PassKey = ("f0r00001".to_owned(), 1, 0);
        let folded = log_lines(&run.rows, &run.fold, &HashSet::new(), None);
        let header = |index: u32, rows: usize, open: bool| LogLine::Pass {
            key: ("f0r00001".to_owned(), 1, index),
            pass: format!("{}/2", index + 1),
            rows,
            open,
        };
        assert_eq!(
            folded,
            [
                LogLine::Row(0),
                header(0, 2, false),
                header(1, 1, false),
                LogLine::Row(4)
            ]
        );

        let opened = log_lines(&run.rows, &run.fold, &HashSet::from([first]), None);
        assert_eq!(
            opened,
            [
                LogLine::Row(0),
                header(0, 2, true),
                LogLine::Row(1),
                LogLine::Row(3),
                header(1, 1, false),
                LogLine::Row(4)
            ]
        );

        let picked = log_lines(&run.rows, &run.fold, &HashSet::new(), Some(run.rows[2].seq));
        assert_eq!(picked[2], header(1, 1, true));
        assert_eq!(picked[3], LogLine::Row(2));
    }

    /// `count` events of a run whose firings each start, emit and end on one of 200 nodes.
    pub(crate) fn synthetic(count: usize) -> Vec<FlowEnvelope> {
        let mut events = Vec::with_capacity(count);
        let mut seq = 0_u64;
        let mut firing = 0_u32;
        while events.len() < count {
            firing += 1;
            let node = format!("n{:07}", firing % 200);
            let at = seq as f64;
            for event in [
                serde_json::json!({"type": "firing-start", "node": node, "firing": firing, "inputs": []}),
                serde_json::json!({"type": "emit", "node": node, "firing": firing, "port": "out",
                    "packet": {"id": seq, "bytes": 2, "preview": "{}", "body": null}, "parents": []}),
                serde_json::json!({"type": "firing-end", "node": node, "firing": firing,
                    "status": "ok", "ms": 1.0, "error": null}),
            ] {
                let envelope = serde_json::json!({"runId": RUN, "seq": seq, "tMs": at, "event": event});
                events.push(serde_json::from_value(envelope).unwrap_or_else(|_| unreachable!()));
                seq += 1;
            }
        }
        events.truncate(count);
        events
    }
}
