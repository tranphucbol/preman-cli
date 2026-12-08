//! The dataflow scheduler (decisions 11 and 12): a node fires when every connected input holds
//! a packet of the same pass, one firing per node at a time, in the order nodes became ready. A
//! run ends when nothing is running and nothing can fire, when an Output fired under `--until
//! output`, at `--timeout`, on cancel, or when only sources are left and `--idle` passes.
//!
//! A branch that is not taken still sends something down its wires: a skip (plan 035, decision
//! 3). A node that gets a skip on any input for a pass does not fire for it and passes the skip
//! on, so whatever joins the branches back hears from both, and a node that waits on a branch
//! that went the other way is not left waiting.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt;
use futures::future::LocalBoxFuture;
use futures::stream::FuturesUnordered;
use indexmap::IndexMap;
use preman_errors::{Exit, PremanError};
use preman_runner::wire::{EXIT_CLI, ExitCode};
use preman_runner::{AbortSignal, EnvironmentChoice};
use serde_json::Value;
use tokio::sync::Notify;

use super::ctx::{Emitter, NodeCtx, RunShared};
use super::graph::Compiled;
use super::requests::RequestBridge;
use super::stop::{GraphReport, nearest_miss, stop_reason, waited};
use super::{FlowOutcome, FlowPorts, FlowRunArgs, Inputs, NodeError};
use crate::kind::{Behaviour, Concurrency, FireRule, Role};
use crate::wire::{
    DropKind, FiringStatus, FlowEvent, FlowOutcomeWire, Frame, Level, MissReason, NamedPacket,
    NodeErrorWire, NodeName, PacketId, PacketRef, SkipCause, Verdict,
};

/// How long firings get to notice a stop before they are dropped.
const STOP_GRACE: Duration = Duration::from_secs(2);
/// Packets one input port holds before the oldest is dropped: a fast source must not grow a
/// slow node's queue without bound.
const MAX_QUEUED_PACKETS: usize = 1_000;
/// The longest `--timeout` or `--idle` waits: a larger one is a run with no deadline in practice,
/// and an instant that far ahead would overflow the clock (`--timeout 18446744073709551615`).
const MAX_WAIT: Duration = Duration::from_secs(365 * 24 * 60 * 60);
const RUN_ID_PREFIX: &str = "flow-";
/// A node's firings count from one.
const FIRST_FIRING: u32 = 1;

/// What a loop's passes have sent a Collect so far.
#[derive(Debug, Default)]
struct Gather {
    /// The frame the loop's firing ran in: what the Collect fires in.
    parent: Frame,
    /// The packets of each pass, by index.
    items: BTreeMap<u32, Vec<(PacketRef, Value)>>,
    /// The passes that reported, with a packet or a skip.
    arrived: BTreeSet<u32>,
}

/// What travels on a wire: a packet, or word that the path it would have come down was not
/// taken this pass.
#[derive(Debug, Clone)]
pub(crate) enum Item {
    Data(PacketRef, Value),
    Skip(Option<SkipCause>),
}

#[derive(Debug, Clone)]
pub(crate) struct Token {
    pub(crate) frame: Frame,
    pub(crate) item: Item,
}

impl Token {
    pub(crate) fn is_data(&self) -> bool {
        matches!(self.item, Item::Data(..))
    }
}

/// One graph of a run: the flow itself, or a module's flow inside a firing.
pub(crate) struct GraphRun {
    /// `<module>/` for a nested graph, so its nodes' ids are unique in the run's log.
    prefix: String,
    ids: Vec<String>,
    type_ids: Vec<String>,
    known: Vec<bool>,
    behaviours: Vec<Option<Behaviour>>,
    fire_rules: Vec<FireRule>,
    concurrency: Vec<Concurrency>,
    roles: Vec<Role>,
    routes: HashMap<(usize, String), Vec<(usize, String)>>,
    /// Each node's outputs that something is connected to, in the file's connection order.
    routed: Vec<Vec<String>>,
    /// Wires that run inside a cycle: a skip never goes round one.
    cyclic: HashSet<(usize, String, usize, String)>,
    /// Each node's connected inputs, in its port order.
    connected: Vec<Vec<String>>,
    /// Per node and connected input: whether every pass reuses its packet (decision 8).
    held: Vec<Vec<bool>>,
    /// Per node: the loop a Collect closes.
    closes: Vec<Option<usize>>,
    /// Per loop opener: the Collects that close it.
    closers: HashMap<usize, Vec<usize>>,
    /// Per node: whether it runs on a cycle, where `--max-loop` counts its firings.
    looped: Vec<bool>,
    pub(crate) inputs: IndexMap<String, Value>,
    pub(crate) stop: AbortSignal,
    state: RefCell<GraphState>,
    notify: Notify,
}

#[derive(Debug)]
pub(crate) enum Failure {
    Node {
        node: usize,
        error: NodeError,
    },
    Unsupported {
        node: usize,
    },
    /// A node on a cycle would have run more than `--max-loop` times.
    LoopLimit {
        node: usize,
        count: u32,
    },
}

/// A pass of an any-input node: which firing took it, and how many of its inputs reported.
#[derive(Debug, Default)]
struct AnyPass {
    arrived: usize,
    taken: Option<u32>,
    cause: Option<SkipCause>,
}

#[derive(Debug)]
enum AnyEntry {
    Fire {
        port: String,
        token: Token,
        firing: u32,
    },
    Skip {
        frame: Frame,
        cause: Option<SkipCause>,
    },
    /// A Collect's loop is done: every pass's packets, in index order.
    Gathered {
        frame: Frame,
        items: Vec<(PacketRef, Value)>,
    },
}

#[derive(Debug, Default)]
struct AnyState {
    /// Per frame and input, how many tokens came: the n-th of each input make one pass.
    ordinals: HashMap<(Frame, String), u32>,
    passes: HashMap<(Frame, u32), AnyPass>,
    ready: VecDeque<AnyEntry>,
}

/// What one firing is doing: the pass it runs for and the outputs it sent on.
#[derive(Debug)]
struct FiringRecord {
    frame: Frame,
    emitted: Vec<String>,
}

/// What a firing of an overlapping node sent, held until every earlier firing's has gone.
#[derive(Debug, Default)]
struct Held {
    sends: Vec<(String, Value)>,
    parents: Vec<PacketId>,
    frame: Frame,
    done: bool,
}

pub(crate) struct GraphState {
    pub(crate) queues: Vec<IndexMap<String, VecDeque<Token>>>,
    /// Per input, packets still owed to a drop on a sibling input (see [`enqueue`]).
    owed: Vec<IndexMap<String, usize>>,
    /// Firings in flight per node: at most one, but for a node whose firings overlap.
    busy: Vec<u32>,
    pub(crate) firings: Vec<u32>,
    /// Passes each node sat out because a path into it was not taken.
    pub(crate) skipped: Vec<u32>,
    pub(crate) emitted: Vec<Vec<String>>,
    /// Packets each node emitted, on any port.
    pub(crate) emits: Vec<u64>,
    pub(crate) seen: Vec<u64>,
    /// The nearest miss each node saw so far; the rest are not kept.
    pub(crate) nearest: Vec<Option<MissReason>>,
    /// The nodes still firing inside a module's firing when the run stopped, by the module.
    pub(crate) inside: HashMap<usize, Vec<NodeName>>,
    pub(crate) failure: Option<Failure>,
    pub(crate) outputs: IndexMap<String, Value>,
    any: Vec<AnyState>,
    records: HashMap<(usize, u32), FiringRecord>,
    held: HashMap<usize, BTreeMap<u32, Held>>,
    /// How many passes each loop firing opened, by the opener and its firing.
    frames: HashMap<(usize, u32), u32>,
    /// Per Collect: the loop firings it still waits on.
    gathers: Vec<HashMap<(usize, u32), Gather>>,
    ready: VecDeque<usize>,
    output_fired: bool,
    last_activity: tokio::time::Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EndCause {
    /// Nothing running and nothing able to fire.
    Finished,
    UntilOutput,
    Failed,
    Timeout,
    Idle,
    Cancelled,
    /// The firing that ran this nested graph was stopped.
    Interrupted,
}

/// What a ready node does next.
enum Step {
    Fire {
        firing: u32,
        frame: Frame,
        inputs: Inputs,
        refs: Vec<PacketRef>,
    },
    Skip {
        frame: Frame,
        cause: Option<SkipCause>,
    },
}

impl GraphRun {
    fn new(compiled: &Compiled, prefix: String, inputs: IndexMap<String, Value>) -> Self {
        let count = compiled.nodes.len();
        let mut routes: HashMap<(usize, String), Vec<(usize, String)>> = HashMap::new();
        let mut routed: Vec<Vec<String>> = vec![Vec::new(); count];
        for connection in &compiled.connections {
            routes
                .entry((connection.source, connection.source_port.clone()))
                .or_default()
                .push((connection.target, connection.target_port.clone()));
            if !routed[connection.source].contains(&connection.source_port) {
                routed[connection.source].push(connection.source_port.clone());
            }
        }
        let cyclic = compiled
            .cyclic_connections()
            .into_iter()
            .map(|c| {
                (
                    c.source,
                    c.source_port.clone(),
                    c.target,
                    c.target_port.clone(),
                )
            })
            .collect();
        let connected: Vec<Vec<String>> = compiled
            .nodes
            .iter()
            .enumerate()
            .map(|(at, node)| {
                let mut ports: Vec<String> = node
                    .ports
                    .inputs
                    .iter()
                    .filter(|port| {
                        compiled
                            .connections
                            .iter()
                            .any(|c| c.target == at && c.target_port == port.id)
                    })
                    .map(|port| port.id.clone())
                    .collect();
                // An unknown kind has no ports; what is connected to it is all it has.
                for c in compiled.connections.iter().filter(|c| c.target == at) {
                    if !ports.contains(&c.target_port) {
                        ports.push(c.target_port.clone());
                    }
                }
                ports
            })
            .collect();
        let queues = connected
            .iter()
            .map(|ports| {
                ports
                    .iter()
                    .map(|port| (port.clone(), VecDeque::new()))
                    .collect()
            })
            .collect();
        let owed = connected
            .iter()
            .map(|ports| ports.iter().map(|port| (port.clone(), 0)).collect())
            .collect();
        let kinds: Vec<_> = compiled.nodes.iter().map(|node| node.kind).collect();
        let held = connected
            .iter()
            .enumerate()
            .map(|(at, ports)| {
                ports
                    .iter()
                    .map(|port| compiled.loops.held.contains(&(at, port.clone())))
                    .collect()
            })
            .collect();
        let mut closers: HashMap<usize, Vec<usize>> = HashMap::new();
        for (at, open) in compiled.loops.closes.iter().enumerate() {
            if let Some(open) = open {
                closers.entry(*open).or_default().push(at);
            }
        }
        Self {
            prefix,
            ids: compiled.nodes.iter().map(|node| node.id.clone()).collect(),
            type_ids: compiled
                .nodes
                .iter()
                .map(|node| node.type_id.clone())
                .collect(),
            known: compiled
                .nodes
                .iter()
                .map(|node| node.node.is_some())
                .collect(),
            behaviours: compiled
                .nodes
                .iter()
                .map(super::graph::CompiledEntry::behaviour)
                .collect(),
            fire_rules: kinds
                .iter()
                .map(|kind| kind.map_or(FireRule::All, |kind| kind.fire))
                .collect(),
            concurrency: kinds
                .iter()
                .map(|kind| kind.map_or(Concurrency::Serial, |kind| kind.concurrency))
                .collect(),
            roles: kinds
                .iter()
                .map(|kind| kind.map_or(Role::Plain, |kind| kind.role))
                .collect(),
            routes,
            routed,
            cyclic,
            connected,
            held,
            closes: compiled.loops.closes.clone(),
            closers,
            looped: compiled.loops.looped.clone(),
            inputs,
            stop: AbortSignal::new(),
            state: RefCell::new(GraphState {
                queues,
                owed,
                busy: vec![0; count],
                firings: vec![0; count],
                skipped: vec![0; count],
                emitted: vec![Vec::new(); count],
                emits: vec![0; count],
                seen: vec![0; count],
                nearest: vec![None; count],
                inside: HashMap::new(),
                failure: None,
                outputs: IndexMap::new(),
                any: (0..count).map(|_| AnyState::default()).collect(),
                records: HashMap::new(),
                held: HashMap::new(),
                frames: HashMap::new(),
                gathers: (0..count).map(|_| HashMap::new()).collect(),
                ready: VecDeque::new(),
                output_fired: false,
                last_activity: tokio::time::Instant::now(),
            }),
            notify: Notify::new(),
        }
    }

    pub(crate) fn node_id(&self, at: usize) -> String {
        format!("{}{}", self.prefix, self.ids[at])
    }

    pub(crate) fn has_route(&self, from: usize, port: &str) -> bool {
        self.routes.contains_key(&(from, port.to_owned()))
    }

    pub(crate) fn connected(&self, at: usize) -> &[String] {
        &self.connected[at]
    }

    pub(crate) fn state(&self) -> std::cell::Ref<'_, GraphState> {
        self.state.borrow()
    }

    fn missing(state: &GraphState, at: usize) -> Vec<String> {
        state.queues[at]
            .iter()
            .filter(|(_, queue)| queue.is_empty())
            .map(|(port, _)| port.clone())
            .collect()
    }

    /// The node may start another firing now: none is running, or its firings overlap.
    fn free(&self, state: &GraphState, at: usize) -> bool {
        state.busy[at] == 0 || self.concurrency[at] == Concurrency::Each
    }

    fn can_fire(&self, state: &GraphState, at: usize) -> bool {
        if self.connected[at].is_empty() || !self.free(state, at) {
            return false;
        }
        if self.roles[at] == Role::LoopClose {
            return !state.any[at].ready.is_empty();
        }
        match self.fire_rules[at] {
            FireRule::All => group(&state.queues[at], &self.held[at]).is_some(),
            FireRule::Any => !state.any[at].ready.is_empty(),
        }
    }

    pub(crate) fn is_held(&self, at: usize, port: &str) -> bool {
        self.connected[at]
            .iter()
            .zip(&self.held[at])
            .any(|(id, held)| *held && id == port)
    }

    fn touch(&self, state: &mut GraphState) {
        state.last_activity = tokio::time::Instant::now();
        self.notify.notify_one();
    }

    fn overlaps(&self, at: usize) -> bool {
        self.concurrency[at] == Concurrency::Each
    }

    /// Sends a firing's packet out of `port`: the event, then every connected input. A node
    /// whose firings overlap holds it until its earlier firings' packets have gone.
    pub(crate) fn send(&self, ctx: &NodeCtx, port: &str, value: Value) {
        if self.overlaps(ctx.node) {
            let mut state = self.state.borrow_mut();
            let held = state.held.entry(ctx.node).or_default();
            let slot = held.entry(ctx.firing).or_default();
            slot.sends.push((port.to_owned(), value));
            slot.parents.clone_from(&ctx.parents);
            slot.frame.clone_from(&ctx.frame);
            return;
        }
        self.send_now(
            &ctx.shared,
            ctx.node,
            ctx.firing,
            &ctx.frame,
            &ctx.parents,
            port,
            value,
        );
    }

    /// Sends one loop pass's packet: `frame` is the firing's own and the pass's key.
    pub(crate) fn send_framed(&self, ctx: &NodeCtx, frame: Frame, port: &str, value: Value) {
        self.send_now(
            &ctx.shared,
            ctx.node,
            ctx.firing,
            &frame,
            &ctx.parents,
            port,
            value,
        );
    }

    /// `ctx`'s firing opens `total` passes: the Collects that close them know how many to wait
    /// for, and close at once on none.
    pub(crate) fn open_frame(&self, ctx: &NodeCtx, total: u32) {
        let mut state = self.state.borrow_mut();
        state.frames.insert((ctx.node, ctx.firing), total);
        let closers = self.closers.get(&ctx.node).cloned().unwrap_or_default();
        for at in closers {
            let done = if total == 0 {
                Some(Gather {
                    parent: ctx.frame.clone(),
                    ..Gather::default()
                })
            } else {
                Self::closed(&mut state, at, (ctx.node, ctx.firing))
            };
            if let Some(gather) = done {
                self.gathered(&mut state, at, gather);
            }
        }
        self.touch(&mut state);
    }

    /// The gather of loop firing `key` at Collect `at`, taken out once every pass reported.
    fn closed(state: &mut GraphState, at: usize, key: (usize, u32)) -> Option<Gather> {
        let total = *state.frames.get(&key)?;
        let complete = state.gathers[at]
            .get(&key)
            .is_some_and(|gather| gather.arrived.len() >= total as usize);
        if complete {
            state.gathers[at].remove(&key)
        } else {
            None
        }
    }

    fn gathered(&self, state: &mut GraphState, at: usize, gather: Gather) {
        state.any[at].ready.push_back(AnyEntry::Gathered {
            frame: gather.parent,
            items: gather.items.into_values().flatten().collect(),
        });
        if self.can_fire(state, at) && !state.ready.contains(&at) {
            state.ready.push_back(at);
        }
    }

    /// A token reaches a Collect: a pass of its loop reported, or, for a token from outside
    /// that loop, a skip passes through and a packet is dropped.
    fn arrive_collect(&self, shared: &RunShared, state: &mut GraphState, at: usize, token: Token) {
        let Some(open) = self.closes[at] else {
            return;
        };
        let opener = self.node_id(open);
        let Some(place) = token.frame.iter().rposition(|key| key.node == opener) else {
            match token.item {
                Item::Skip(cause) => {
                    state.any[at].ready.push_back(AnyEntry::Skip {
                        frame: token.frame,
                        cause,
                    });
                    if self.can_fire(state, at) && !state.ready.contains(&at) {
                        state.ready.push_back(at);
                    }
                }
                Item::Data(..) => shared.emitter.emit(FlowEvent::Note {
                    node: self.node_id(at),
                    firing: state.firings[at],
                    level: Level::Warn,
                    text: format!(
                        "a packet came from outside the loop it closes ({opener}); it was dropped"
                    ),
                    record: None,
                    environment: None,
                }),
            }
            return;
        };
        let pass = &token.frame[place];
        let key = (open, pass.firing);
        let index = pass.index;
        let gather = state.gathers[at].entry(key).or_insert_with(|| Gather {
            parent: token.frame[..place].to_vec(),
            ..Gather::default()
        });
        gather.arrived.insert(index);
        if let Item::Data(packet, value) = token.item {
            gather.items.entry(index).or_default().push((packet, value));
        }
        if let Some(gather) = Self::closed(state, at, key) {
            self.gathered(state, at, gather);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn send_now(
        &self,
        shared: &RunShared,
        from: usize,
        firing: u32,
        frame: &Frame,
        parents: &[PacketId],
        port: &str,
        value: Value,
    ) {
        let packet = shared.packet(value.clone());
        shared.emitter.emit(FlowEvent::Emit {
            node: self.node_id(from),
            firing,
            port: port.to_owned(),
            packet: packet.clone(),
            parents: parents.to_vec(),
            frame: frame.clone(),
        });
        if let Some(record) = self.state.borrow_mut().records.get_mut(&(from, firing))
            && !record.emitted.iter().any(|done| done == port)
        {
            record.emitted.push(port.to_owned());
        }
        self.route(
            shared,
            from,
            port,
            Token {
                frame: frame.clone(),
                item: Item::Data(packet, value),
            },
        );
    }

    /// Delivers a token `from` sent on `port` to every input connected to it.
    pub(crate) fn route(&self, shared: &RunShared, from: usize, port: &str, token: Token) {
        let mut state = self.state.borrow_mut();
        let data = token.is_data();
        if data {
            if !state.emitted[from].iter().any(|done| done == port) {
                state.emitted[from].push(port.to_owned());
            }
            state.emits[from] += 1;
        }
        if let Some(targets) = self.routes.get(&(from, port.to_owned())) {
            for (target, target_port) in targets {
                let target = *target;
                if !self.known[target] {
                    if data && state.failure.is_none() {
                        state.failure = Some(Failure::Unsupported { node: target });
                    }
                    continue;
                }
                if !data
                    && self
                        .cyclic
                        .contains(&(from, port.to_owned(), target, target_port.clone()))
                {
                    continue;
                }
                if self.roles[target] == Role::LoopClose {
                    self.arrive_collect(shared, &mut state, target, token.clone());
                    continue;
                }
                if self.fire_rules[target] == FireRule::Any {
                    self.arrive_any(shared, &mut state, target, target_port, token.clone());
                } else if self.is_held(target, target_port) {
                    // One packet per pass is all a held input keeps: the latest of each.
                    if let Some(queue) = state.queues[target].get_mut(target_port.as_str()) {
                        queue.retain(|kept| kept.frame != token.frame);
                        queue.push_back(token.clone());
                    }
                } else {
                    let cap = if token.frame.is_empty() {
                        MAX_QUEUED_PACKETS
                    } else {
                        usize::MAX
                    };
                    let GraphState { queues, owed, .. } = &mut *state;
                    let dropped = enqueue(
                        &mut queues[target],
                        &mut owed[target],
                        target_port,
                        token.clone(),
                        cap,
                    );
                    if dropped > 0 {
                        shared.emitter.emit(FlowEvent::Dropped {
                            node: self.node_id(target),
                            what: DropKind::Packets,
                            count: dropped,
                        });
                    }
                }
                if self.can_fire(&state, target) {
                    if !state.ready.contains(&target) {
                        state.ready.push_back(target);
                    }
                } else if state.busy[target] == 0
                    && data
                    && self.fire_rules[target] == FireRule::All
                {
                    let missing = Self::missing(&state, target);
                    shared.emitter.emit(FlowEvent::Waiting {
                        node: self.node_id(target),
                        missing,
                    });
                }
            }
        }
        self.touch(&mut state);
    }

    /// A token reaches an any-input node: the pass's first packet fires it, a later one of the
    /// same pass is dropped, and a pass in which every input was skipped is skipped.
    fn arrive_any(
        &self,
        shared: &RunShared,
        state: &mut GraphState,
        at: usize,
        port: &str,
        token: Token,
    ) {
        let wired = self.connected[at].len();
        let ordinal = {
            let slot = state.any[at]
                .ordinals
                .entry((token.frame.clone(), port.to_owned()))
                .or_insert(0);
            *slot += 1;
            *slot
        };
        let key = (token.frame.clone(), ordinal);
        let taken = {
            let pass = state.any[at].passes.entry(key.clone()).or_default();
            pass.arrived += 1;
            if let Item::Skip(cause) = &token.item
                && pass.cause.is_none()
            {
                pass.cause.clone_from(cause);
            }
            pass.taken
        };
        if token.is_data() {
            match taken {
                None => {
                    state.firings[at] += 1;
                    let firing = state.firings[at];
                    if let Some(pass) = state.any[at].passes.get_mut(&key) {
                        pass.taken = Some(firing);
                    }
                    state.any[at].ready.push_back(AnyEntry::Fire {
                        port: port.to_owned(),
                        token,
                        firing,
                    });
                }
                Some(firing) => shared.emitter.emit(FlowEvent::Note {
                    node: self.node_id(at),
                    firing,
                    level: Level::Info,
                    text: format!(
                        "input \"{port}\" came after this pass had gone out; it was dropped"
                    ),
                    record: None,
                    environment: None,
                }),
            }
        }
        let complete = state.any[at]
            .passes
            .get(&key)
            .is_some_and(|pass| pass.arrived >= wired);
        if complete
            && let Some(pass) = state.any[at].passes.remove(&key)
            && pass.taken.is_none()
        {
            state.any[at].ready.push_back(AnyEntry::Skip {
                frame: key.0,
                cause: pass.cause,
            });
        }
    }

    /// What `at` does next, taken off its inputs: a firing or a skipped pass.
    fn next_step(&self, state: &mut GraphState, at: usize) -> Option<Step> {
        if !self.free(state, at) {
            return None;
        }
        if self.roles[at] == Role::LoopClose {
            return match state.any[at].ready.pop_front()? {
                AnyEntry::Gathered { frame, items } => {
                    state.firings[at] += 1;
                    let (refs, values): (Vec<PacketRef>, Vec<Value>) = items.into_iter().unzip();
                    let mut inputs = Inputs::default();
                    if let Some(port) = self.connected[at].first() {
                        inputs.packets.insert(port.clone(), Value::Array(values));
                    }
                    Some(Step::Fire {
                        firing: state.firings[at],
                        frame,
                        inputs,
                        refs,
                    })
                }
                AnyEntry::Skip { frame, cause } => Some(Step::Skip { frame, cause }),
                AnyEntry::Fire { .. } => None,
            };
        }
        match self.fire_rules[at] {
            FireRule::Any => match state.any[at].ready.pop_front()? {
                AnyEntry::Fire {
                    port,
                    token,
                    firing,
                } => {
                    let mut inputs = Inputs::default();
                    let mut refs = Vec::new();
                    if let Item::Data(packet, value) = token.item {
                        inputs.packets.insert(port, value);
                        refs.push(packet);
                    }
                    Some(Step::Fire {
                        firing,
                        frame: token.frame,
                        inputs,
                        refs,
                    })
                }
                AnyEntry::Skip { frame, cause } => Some(Step::Skip { frame, cause }),
                AnyEntry::Gathered { .. } => None,
            },
            FireRule::All => {
                if self.connected[at].is_empty() {
                    // A start node, queued once when the run began.
                    state.firings[at] += 1;
                    return Some(Step::Fire {
                        firing: state.firings[at],
                        frame: Frame::new(),
                        inputs: Inputs::default(),
                        refs: Vec::new(),
                    });
                }
                let picks = group(&state.queues[at], &self.held[at])?;
                let mut tokens = Vec::with_capacity(picks.len());
                for (((port, queue), pick), held) in
                    state.queues[at].iter_mut().zip(picks).zip(&self.held[at])
                {
                    let token = if *held {
                        queue.get(pick).cloned()
                    } else {
                        queue.remove(pick)
                    };
                    if let Some(token) = token {
                        tokens.push((port.clone(), token));
                    }
                }
                // The pass is the deepest frame: a held packet's is shorter.
                let frame = tokens
                    .iter()
                    .map(|(_, token)| &token.frame)
                    .max_by_key(|frame| frame.len())
                    .cloned()
                    .unwrap_or_default();
                if let Some(cause) = tokens.iter().find_map(|(_, token)| match &token.item {
                    Item::Skip(cause) => Some(cause.clone()),
                    Item::Data(..) => None,
                }) {
                    return Some(Step::Skip { frame, cause });
                }
                let mut inputs = Inputs::default();
                let mut refs = Vec::new();
                for (port, token) in tokens {
                    if let Item::Data(packet, value) = token.item {
                        inputs.packets.insert(port, value);
                        refs.push(packet);
                    }
                }
                state.firings[at] += 1;
                Some(Step::Fire {
                    firing: state.firings[at],
                    frame,
                    inputs,
                    refs,
                })
            }
        }
    }

    /// `at` sat a pass out: say so, and send the skip on down every wire out of it.
    fn skip(&self, shared: &RunShared, at: usize, frame: &Frame, cause: Option<SkipCause>) {
        self.state.borrow_mut().skipped[at] += 1;
        shared.emitter.emit(FlowEvent::Skipped {
            node: self.node_id(at),
            frame: frame.clone(),
            because: cause.clone(),
        });
        for port in &self.routed[at] {
            self.route(
                shared,
                at,
                port,
                Token {
                    frame: frame.clone(),
                    item: Item::Skip(cause.clone()),
                },
            );
        }
    }

    pub(crate) fn saw(&self, at: usize, verdict: &Verdict) {
        let mut state = self.state.borrow_mut();
        state.seen[at] += 1;
        if let Verdict::Missed { reason } = verdict {
            // Ranking two at a time picks what ranking them all would: each miss scores alone,
            // and the later of equals wins.
            state.nearest[at] = nearest_miss(state.nearest[at].iter().chain([reason]));
        }
        self.touch(&mut state);
    }

    pub(crate) fn set_output(&self, key: &str, value: Value) {
        let mut state = self.state.borrow_mut();
        state.output_fired = true;
        state.outputs.insert(key.to_owned(), value);
        self.touch(&mut state);
    }
}

/// The place in each of a node's input queues of the tokens it fires with next: the first token
/// of its first consumed input that every other input has a token of the same pass for, each the
/// first of that pass. A held input gives the packet of the nearest enclosing pass instead, the
/// latest of equals. Outside loops every frame is empty, so this is the head of every queue.
fn group(queues: &IndexMap<String, VecDeque<Token>>, held: &[bool]) -> Option<Vec<usize>> {
    if queues.values().any(VecDeque::is_empty) {
        return None;
    }
    let (lead, driver) = queues
        .values()
        .zip(held)
        .enumerate()
        .find(|(_, (_, held))| !**held)
        .map(|(lead, (queue, _))| (lead, queue))?;
    'candidates: for (first, token) in driver.iter().enumerate() {
        let mut picks = Vec::with_capacity(queues.len());
        for (place, (queue, held)) in queues.values().zip(held).enumerate() {
            let pick = if place == lead {
                Some(first)
            } else if *held {
                queue
                    .iter()
                    .enumerate()
                    .filter(|(_, other)| token.frame.starts_with(&other.frame))
                    .max_by_key(|(at, other)| (other.frame.len(), *at))
                    .map(|(at, _)| at)
            } else {
                queue.iter().position(|other| other.frame == token.frame)
            };
            match pick {
                Some(pick) => picks.push(pick),
                None => continue 'candidates,
            }
        }
        return Some(picks);
    }
    None
}

/// What a graph run ends with, besides the state it leaves.
pub(crate) struct GraphEnd {
    pub(crate) cause: EndCause,
    /// Nodes still firing when the run stopped.
    pub(crate) busy_at_stop: Vec<usize>,
}

/// `by` after `at`, a wait no longer than [`MAX_WAIT`].
fn later(at: tokio::time::Instant, by: Duration) -> tokio::time::Instant {
    at + by.min(MAX_WAIT)
}

/// Queues `item` on `port` and returns how many packets were dropped. A node pairs its inputs
/// by position, the n-th packet of each, so a drop on one input drops the packet in the same
/// place on every other: from its queue when it is there, or as a debt the next arrival pays.
fn enqueue<T>(
    queues: &mut IndexMap<String, VecDeque<T>>,
    owed: &mut IndexMap<String, usize>,
    port: &str,
    item: T,
    cap: usize,
) -> u64 {
    if let Some(debt) = owed.get_mut(port)
        && *debt > 0
    {
        *debt -= 1;
        return 1;
    }
    let Some(queue) = queues.get_mut(port) else {
        return 0;
    };
    queue.push_back(item);
    if queue.len() <= cap {
        return 0;
    }
    queue.pop_front();
    let mut dropped = 1;
    for (sibling, queue) in queues.iter_mut().filter(|(sibling, _)| *sibling != port) {
        if queue.pop_front().is_some() {
            dropped += 1;
        } else if let Some(debt) = owed.get_mut(sibling) {
            *debt += 1;
        }
    }
    dropped
}

/// The top graph's extra ends: the run's own deadline, cancel and `--until output`.
struct Top {
    external: Option<AbortSignal>,
    until_output: bool,
    idle: Duration,
}

struct Done {
    node: usize,
    firing: u32,
    result: Result<(), NodeError>,
    ms: f64,
}

/// Firings in flight, by node and firing.
type InFlight = HashSet<(usize, u32)>;

/// Runs one graph to its end. Boxed: a module's firing runs a graph inside a graph.
fn run_graph<'c>(
    shared: &'c Rc<RunShared>,
    graph: &'c Rc<GraphRun>,
    compiled: &'c Compiled,
    top: Option<Top>,
    parent: Option<AbortSignal>,
) -> LocalBoxFuture<'c, GraphEnd> {
    Box::pin(async move {
        {
            let mut state = graph.state.borrow_mut();
            for at in 0..compiled.nodes.len() {
                let starts = graph.known[at]
                    && graph.connected[at].is_empty()
                    && !matches!(graph.behaviours[at], Some(Behaviour::Sink));
                if starts {
                    state.ready.push_back(at);
                }
            }
        }
        let mut running: FuturesUnordered<LocalBoxFuture<'c, Done>> = FuturesUnordered::new();
        let mut in_flight = InFlight::new();
        let cause = loop {
            dispatch(shared, graph, compiled, &mut running, &mut in_flight);
            {
                let state = graph.state.borrow();
                if state.failure.is_some() {
                    break EndCause::Failed;
                }
                if top.as_ref().is_some_and(|top| top.until_output) && state.output_fired {
                    break EndCause::UntilOutput;
                }
                if running.is_empty() && state.ready.is_empty() {
                    break EndCause::Finished;
                }
            }
            let only_sources = !in_flight.is_empty()
                && in_flight
                    .iter()
                    .all(|&(at, _)| matches!(graph.behaviours[at], Some(Behaviour::Source)));
            let idle_at = top
                .as_ref()
                .map(|top| later(graph.state.borrow().last_activity, top.idle));
            let external = top.as_ref().and_then(|top| top.external.clone());
            tokio::select! {
                Some(done) = running.next() => finish(shared, graph, &mut in_flight, done, false),
                () = graph.notify.notified() => {}
                () = tokio::time::sleep_until(shared.deadline), if top.is_some() => break EndCause::Timeout,
                () = sleep_until_opt(idle_at), if only_sources && idle_at.is_some() => {
                    // Activity may have moved the line while this sleep was armed.
                    let state = graph.state.borrow();
                    if let Some(top) = &top && later(state.last_activity, top.idle) <= tokio::time::Instant::now() {
                        break EndCause::Idle;
                    }
                }
                () = cancelled_opt(external.as_ref()), if external.is_some() => break EndCause::Cancelled,
                () = cancelled_opt(parent.as_ref()), if parent.is_some() => break EndCause::Interrupted,
            }
        };
        let mut busy_at_stop: Vec<usize> = in_flight.iter().map(|&(at, _)| at).collect();
        busy_at_stop.sort_unstable();
        busy_at_stop.dedup();
        if !running.is_empty() {
            graph.stop.abort();
            let grace = tokio::time::sleep(STOP_GRACE);
            tokio::pin!(grace);
            loop {
                tokio::select! {
                    next = running.next() => match next {
                        Some(done) => finish(shared, graph, &mut in_flight, done, true),
                        None => break,
                    },
                    () = &mut grace => break,
                }
            }
            drop(running);
            let mut left: Vec<(usize, u32)> = in_flight.drain().collect();
            left.sort_unstable();
            for (node, firing) in left {
                shared.emitter.emit(FlowEvent::FiringEnd {
                    node: graph.node_id(node),
                    firing,
                    status: FiringStatus::Stopped,
                    ms: 0.0,
                    error: None,
                });
            }
        } else if cause != EndCause::Finished {
            graph.stop.abort();
        }
        GraphEnd {
            cause,
            busy_at_stop,
        }
    })
}

async fn sleep_until_opt(at: Option<tokio::time::Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

async fn cancelled_opt(signal: Option<&AbortSignal>) {
    match signal {
        Some(signal) => signal.cancelled().await,
        None => std::future::pending().await,
    }
}

fn dispatch<'c>(
    shared: &'c Rc<RunShared>,
    graph: &'c Rc<GraphRun>,
    compiled: &'c Compiled,
    running: &mut FuturesUnordered<LocalBoxFuture<'c, Done>>,
    in_flight: &mut InFlight,
) {
    loop {
        let (at, step) = {
            let mut state = graph.state.borrow_mut();
            if state.failure.is_some() {
                return;
            }
            let Some(at) = state.ready.pop_front() else {
                return;
            };
            // A node queued at start has no inputs; one queued by a packet may have lost the
            // packet's sibling to a dropped queue entry since.
            let Some(step) = graph.next_step(&mut state, at) else {
                continue;
            };
            (at, step)
        };
        match step {
            Step::Skip { frame, cause } => graph.skip(shared, at, &frame, cause),
            Step::Fire {
                firing,
                frame,
                inputs,
                refs,
            } => {
                let Some(node) = compiled.nodes[at].node.as_deref() else {
                    continue;
                };
                if graph.looped[at] && firing > shared.args.max_loop {
                    let mut state = graph.state.borrow_mut();
                    state.firings[at] = shared.args.max_loop;
                    state.failure.get_or_insert(Failure::LoopLimit {
                        node: at,
                        count: shared.args.max_loop,
                    });
                    return;
                }
                {
                    let mut state = graph.state.borrow_mut();
                    state.busy[at] += 1;
                    state.records.insert(
                        (at, firing),
                        FiringRecord {
                            frame: frame.clone(),
                            emitted: Vec::new(),
                        },
                    );
                }
                shared.emitter.emit(FlowEvent::FiringStart {
                    node: graph.node_id(at),
                    firing,
                    inputs: refs.clone(),
                    frame: frame.clone(),
                });
                in_flight.insert((at, firing));
                let ctx = NodeCtx {
                    shared: Rc::clone(shared),
                    graph: Rc::clone(graph),
                    node: at,
                    firing,
                    frame,
                    parents: refs.iter().map(|packet| packet.id).collect(),
                };
                running.push(Box::pin(async move {
                    let started = Instant::now();
                    let result = node.fire(&ctx, inputs).await;
                    Done {
                        node: at,
                        firing,
                        result,
                        ms: started.elapsed().as_secs_f64() * 1000.0,
                    }
                }));
            }
        }
        // A node with more passes waiting, or whose firings overlap, goes again.
        let mut state = graph.state.borrow_mut();
        if graph.can_fire(&state, at) && !state.ready.contains(&at) {
            state.ready.push_back(at);
        }
    }
}

fn exit_byte(exit: Exit) -> ExitCode {
    ExitCode::try_from(exit.code()).unwrap_or(EXIT_CLI)
}

fn finish(
    shared: &RunShared,
    graph: &GraphRun,
    in_flight: &mut InFlight,
    done: Done,
    stopping: bool,
) {
    in_flight.remove(&(done.node, done.firing));
    let (status, error) = match &done.result {
        Ok(()) => (FiringStatus::Ok, None),
        Err(NodeError::Stopped) if stopping || graph.stop.aborted() => {
            (FiringStatus::Stopped, None)
        }
        Err(error) => (
            FiringStatus::Failed,
            Some(NodeErrorWire {
                message: error.message(),
                exit_code: exit_byte(error.exit()),
            }),
        ),
    };
    if graph.overlaps(done.node) {
        release(
            shared,
            graph,
            done.node,
            done.firing,
            status == FiringStatus::Ok,
        );
    }
    shared.emitter.emit(FlowEvent::FiringEnd {
        node: graph.node_id(done.node),
        firing: done.firing,
        status,
        ms: done.ms,
        error,
    });
    let record = graph
        .state
        .borrow_mut()
        .records
        .remove(&(done.node, done.firing));
    if status == FiringStatus::Ok
        && !stopping
        && graph.roles[done.node] == Role::Router
        && let Some(record) = record
    {
        // The branches a router left: each ends its path with a skip, so what joins them back
        // hears from both.
        for port in &graph.routed[done.node] {
            if !record.emitted.contains(port) {
                graph.route(
                    shared,
                    done.node,
                    port,
                    Token {
                        frame: record.frame.clone(),
                        item: Item::Skip(Some(SkipCause {
                            node: graph.node_id(done.node),
                            port: port.clone(),
                        })),
                    },
                );
            }
        }
    }
    let mut state = graph.state.borrow_mut();
    state.busy[done.node] = state.busy[done.node].saturating_sub(1);
    if let Err(error) = done.result
        && status == FiringStatus::Failed
        && !stopping
        && state.failure.is_none()
    {
        state.failure = Some(Failure::Node {
            node: done.node,
            error,
        });
    }
    if !stopping && graph.can_fire(&state, done.node) && !state.ready.contains(&done.node) {
        state.ready.push_back(done.node);
    }
    graph.touch(&mut state);
}

/// Sends what an overlapping node's firings held, in firing order, as far as every earlier
/// firing has finished: a firing that failed or stopped sends nothing.
fn release(shared: &RunShared, graph: &GraphRun, at: usize, firing: u32, ok: bool) {
    {
        let mut state = graph.state.borrow_mut();
        let held = state.held.entry(at).or_default();
        let slot = held.entry(firing).or_default();
        slot.done = true;
        if !ok {
            slot.sends.clear();
        }
    }
    loop {
        let next = {
            let mut state = graph.state.borrow_mut();
            let busy: Vec<u32> = state
                .records
                .keys()
                .filter(|(node, _)| *node == at)
                .map(|&(_, firing)| firing)
                .filter(|&running| running != firing)
                .collect();
            let held = state.held.entry(at).or_default();
            let Some((&first, slot)) = held.iter().next() else {
                return;
            };
            // A firing still running before this one holds the line.
            if !slot.done || busy.iter().any(|&running| running < first) {
                return;
            }
            held.remove(&first).map(|slot| (first, slot))
        };
        let Some((first, slot)) = next else {
            return;
        };
        for (port, value) in slot.sends {
            graph.send_now(shared, at, first, &slot.frame, &slot.parents, &port, value);
        }
    }
}

/// Runs a module's flow inside the firing `ctx`; its Output keys come back.
pub(crate) async fn run_nested(
    ctx: &NodeCtx,
    flow: &Compiled,
    inputs: IndexMap<String, Value>,
) -> Result<IndexMap<String, Value>, NodeError> {
    // A later firing names its graph `<module>#<firing>/`: the inner counters restart with
    // each graph, so without it two firings would log their nodes under the same ids.
    let prefix = match ctx.firing() {
        FIRST_FIRING => format!("{}/", ctx.node_id()),
        firing => format!("{}#{firing}/", ctx.node_id()),
    };
    let graph = Rc::new(GraphRun::new(flow, prefix, inputs));
    let end = run_graph(
        &ctx.shared,
        &graph,
        flow,
        None,
        Some(ctx.graph.stop.clone()),
    )
    .await;
    let mut state = graph.state.borrow_mut();
    if end.cause != EndCause::Failed && !end.busy_at_stop.is_empty() {
        let inside: Vec<NodeName> = end
            .busy_at_stop
            .iter()
            .flat_map(|at| {
                state.inside.get(at).cloned().unwrap_or_else(|| {
                    vec![NodeName {
                        node: graph.node_id(*at),
                        title: flow.nodes[*at].title.clone(),
                    }]
                })
            })
            .collect();
        ctx.graph.state.borrow_mut().inside.insert(ctx.node, inside);
    }
    match end.cause {
        EndCause::Finished | EndCause::UntilOutput => Ok(state.outputs.clone()),
        EndCause::Failed => match state.failure.take() {
            Some(Failure::Node { node, error }) => Err(NodeError::Inside {
                at: Box::new(waited(flow, &graph, &state, node)),
                error: Box::new(error),
            }),
            Some(Failure::Unsupported { node }) => {
                Err(NodeError::Failed(unsupported(&graph, node)))
            }
            Some(Failure::LoopLimit { node, count }) => {
                Err(NodeError::Failed(PremanError::new(format!(
                    "{} ran {count} times, the loop limit; raise it with --max-loop",
                    flow.nodes[node].title
                ))))
            }
            None => Err(NodeError::Stopped),
        },
        EndCause::Timeout | EndCause::Idle | EndCause::Cancelled | EndCause::Interrupted => {
            Err(NodeError::Stopped)
        }
    }
}

pub(crate) fn unsupported(graph: &GraphRun, node: usize) -> PremanError {
    PremanError::new(format!(
        "unsupported node type \"{}\" (node {})",
        graph.type_ids[node],
        graph.node_id(node)
    ))
}

/// Runs `compiled` to its end on a runtime of its own; blocks until then.
pub fn run_flow(
    compiled: &Compiled,
    args: &FlowRunArgs,
    ports: FlowPorts,
) -> Result<FlowOutcome, PremanError> {
    let inputs = resolve_inputs(compiled, args)?;
    let run_id = ports
        .sink
        .as_ref()
        .map_or_else(new_run_id, |sink| sink.run_id().to_owned());
    let emitter = Arc::new(Emitter::new(run_id.clone(), ports.sink.clone()));
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| PremanError::new(format!("could not start the flow runtime: {error}")))?;
    let local = tokio::task::LocalSet::new();
    let started = Instant::now();
    local.block_on(&runtime, async {
        let deadline = later(
            tokio::time::Instant::now(),
            Duration::from_millis(args.timeout_ms),
        );
        let shared = Rc::new(RunShared::new(
            Arc::clone(&emitter),
            RequestBridge::new(&compiled.workspace.root, args),
            ports.bodies.clone(),
            args.clone(),
            deadline,
            compiled.workspace.clone(),
        ));
        emitter.emit(FlowEvent::RunStart {
            flow: compiled.name.clone(),
            file: preman_workspace::paths::node_id_for(
                &compiled.workspace.root,
                &compiled.path.to_string_lossy(),
            ),
            scenario: args.scenario.clone(),
            environment: match &args.environment {
                EnvironmentChoice::Named(name) => Some(name.clone()),
                _ => None,
            },
            inputs: Value::Object(inputs.clone().into_iter().collect()),
            graph_hash: compiled.graph_hash.clone(),
        });
        let graph = Rc::new(GraphRun::new(compiled, String::new(), inputs));
        let top = Top {
            external: ports.signal.clone(),
            until_output: args.until_output,
            idle: Duration::from_millis(args.idle_ms),
        };
        let end = run_graph(&shared, &graph, compiled, Some(top), None).await;
        shared.resources.close_all().await;
        let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
        let state = graph.state();
        let report = GraphReport {
            compiled,
            graph: &graph,
            state: &state,
            end: &end,
            elapsed_ms,
            timeout_ms: args.timeout_ms,
            idle_ms: args.idle_ms,
            cancelled_by: ports.cancelled_by.clone(),
        };
        let (stop, exit) = stop_reason(&report);
        let outputs = state.outputs.clone();
        let named: Vec<NamedPacket> = outputs
            .iter()
            .map(|(key, value)| NamedPacket {
                key: key.clone(),
                packet: shared.packet(value.clone()),
            })
            .collect();
        let firings: u32 = state.firings.iter().sum();
        let nodes = u32::try_from(state.firings.iter().filter(|&&count| count > 0).count())
            .unwrap_or(u32::MAX);
        drop(state);
        emitter.emit(FlowEvent::RunEnd {
            outcome: FlowOutcomeWire {
                outputs: named,
                nodes,
                firings,
            },
            exit_code: exit_byte(exit),
            stop: stop.clone(),
        });
        let mut warnings = compiled.warnings.clone();
        warnings.dedup();
        Ok(FlowOutcome {
            run_id,
            exit_code: exit,
            sentence: stop.sentence(),
            stop,
            outputs,
            events: emitter.events(),
            packets: shared.take_packets(),
            warnings,
        })
    })
}

fn new_run_id() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    format!("{RUN_ID_PREFIX}{nanos:x}")
}

/// The Start values: the scenario's row, then `--input` over it (decision 17).
fn resolve_inputs(
    compiled: &Compiled,
    args: &FlowRunArgs,
) -> Result<IndexMap<String, Value>, PremanError> {
    let mut inputs = IndexMap::new();
    if let Some(wanted) = &args.scenario {
        let named: Vec<_> = compiled
            .scenarios
            .iter()
            .filter(|scenario| &scenario.name == wanted)
            .collect();
        let by_id = compiled
            .scenarios
            .iter()
            .find(|scenario| &scenario.id == wanted);
        if by_id.is_none() && named.len() > 1 {
            return Err(PremanError::new(format!(
                "flow \"{}\" has {} scenarios named \"{wanted}\"; name one by its id",
                compiled.name,
                named.len()
            ))
            .with_details(named.iter().map(|scenario| scenario.id.clone())));
        }
        let Some(scenario) = by_id.or_else(|| named.first().copied()) else {
            let names: Vec<String> = compiled
                .scenarios
                .iter()
                .map(|scenario| scenario.name.clone())
                .collect();
            let message = format!("flow \"{}\" has no scenario \"{wanted}\"", compiled.name);
            return Err(if names.is_empty() {
                PremanError::new(message).with_details(["the flow has no scenarios"])
            } else {
                PremanError::new(message).with_details(names)
            });
        };
        inputs.extend(scenario.data.clone());
    }
    inputs.extend(args.inputs.clone());
    Ok(inputs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn queues(ports: &[&str]) -> (IndexMap<String, VecDeque<u32>>, IndexMap<String, usize>) {
        (
            ports
                .iter()
                .map(|port| ((*port).to_owned(), VecDeque::new()))
                .collect(),
            ports.iter().map(|port| ((*port).to_owned(), 0)).collect(),
        )
    }

    #[test]
    fn given_a_full_input_when_it_overflows_then_its_siblings_drop_the_packet_it_would_pair_with() {
        let (mut queues, mut owed) = queues(&["a", "b"]);
        for item in 0..3 {
            assert_eq!(enqueue(&mut queues, &mut owed, "a", item, 3), 0);
        }
        assert_eq!(enqueue(&mut queues, &mut owed, "b", 10, 3), 0);
        // `a` overflows: its oldest goes, and so does `b`'s, which only it could pair with.
        assert_eq!(enqueue(&mut queues, &mut owed, "a", 3, 3), 2);
        assert_eq!(queues["a"], [1, 2, 3]);
        assert!(queues["b"].is_empty());
        // `b` had nothing more to give up, so it owes one: its next packet pairs with nothing.
        assert_eq!(enqueue(&mut queues, &mut owed, "a", 4, 3), 1);
        assert_eq!(owed["b"], 1);
        assert_eq!(enqueue(&mut queues, &mut owed, "b", 11, 3), 1);
        assert!(queues["b"].is_empty());
        assert_eq!(enqueue(&mut queues, &mut owed, "b", 12, 3), 0);
        assert_eq!(queues["a"].front(), Some(&2));
        assert_eq!(queues["b"].front(), Some(&12));
    }
}
