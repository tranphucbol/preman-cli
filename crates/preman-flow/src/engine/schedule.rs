//! The dataflow scheduler (decisions 11 and 12): a node fires when every connected input holds
//! a packet, one firing per node at a time, in the order nodes became ready. A run ends when
//! nothing is running and nothing can fire, when an Output fired under `--until output`, at
//! `--timeout`, on cancel, or when only sources are left and `--idle` passes.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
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
use crate::kind::Behaviour;
use crate::wire::{
    DropKind, FiringStatus, FlowEvent, FlowOutcomeWire, MissReason, NamedPacket, NodeErrorWire,
    NodeName, PacketRef, Verdict,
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

/// One graph of a run: the flow itself, or a module's flow inside a firing.
pub(crate) struct GraphRun {
    /// `<module>/` for a nested graph, so its nodes' ids are unique in the run's log.
    prefix: String,
    ids: Vec<String>,
    type_ids: Vec<String>,
    known: Vec<bool>,
    behaviours: Vec<Option<Behaviour>>,
    routes: HashMap<(usize, String), Vec<(usize, String)>>,
    /// Each node's connected inputs, in its port order.
    connected: Vec<Vec<String>>,
    pub(crate) inputs: IndexMap<String, Value>,
    pub(crate) stop: AbortSignal,
    state: RefCell<GraphState>,
    notify: Notify,
}

#[derive(Debug)]
pub(crate) enum Failure {
    Node { node: usize, error: NodeError },
    Unsupported { node: usize },
}

pub(crate) struct GraphState {
    pub(crate) queues: Vec<IndexMap<String, VecDeque<(PacketRef, Value)>>>,
    /// Per input, packets still owed to a drop on a sibling input (see [`enqueue`]).
    owed: Vec<IndexMap<String, usize>>,
    pub(crate) busy: Vec<bool>,
    pub(crate) firings: Vec<u32>,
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

impl GraphRun {
    fn new(compiled: &Compiled, prefix: String, inputs: IndexMap<String, Value>) -> Self {
        let count = compiled.nodes.len();
        let mut routes: HashMap<(usize, String), Vec<(usize, String)>> = HashMap::new();
        for connection in &compiled.connections {
            routes
                .entry((connection.source, connection.source_port.clone()))
                .or_default()
                .push((connection.target, connection.target_port.clone()));
        }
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
            routes,
            connected,
            inputs,
            stop: AbortSignal::new(),
            state: RefCell::new(GraphState {
                queues,
                owed,
                busy: vec![false; count],
                firings: vec![0; count],
                emitted: vec![Vec::new(); count],
                emits: vec![0; count],
                seen: vec![0; count],
                nearest: vec![None; count],
                inside: HashMap::new(),
                failure: None,
                outputs: IndexMap::new(),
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

    fn can_fire(&self, state: &GraphState, at: usize) -> bool {
        !self.connected[at].is_empty() && !state.busy[at] && Self::missing(state, at).is_empty()
    }

    fn touch(&self, state: &mut GraphState) {
        state.last_activity = tokio::time::Instant::now();
        self.notify.notify_one();
    }

    /// Delivers a packet `from` emitted on `port` to every input connected to it.
    pub(crate) fn route(
        &self,
        shared: &RunShared,
        from: usize,
        port: &str,
        packet: PacketRef,
        value: Value,
    ) {
        let mut state = self.state.borrow_mut();
        if !state.emitted[from].iter().any(|done| done == port) {
            state.emitted[from].push(port.to_owned());
        }
        state.emits[from] += 1;
        if let Some(targets) = self.routes.get(&(from, port.to_owned())) {
            for (target, target_port) in targets {
                let target = *target;
                if !self.known[target] {
                    if state.failure.is_none() {
                        state.failure = Some(Failure::Unsupported { node: target });
                    }
                    continue;
                }
                let GraphState { queues, owed, .. } = &mut *state;
                let dropped = enqueue(
                    &mut queues[target],
                    &mut owed[target],
                    target_port,
                    (packet.clone(), value.clone()),
                    MAX_QUEUED_PACKETS,
                );
                if dropped > 0 {
                    shared.emitter.emit(FlowEvent::Dropped {
                        node: self.node_id(target),
                        what: DropKind::Packets,
                        count: dropped,
                    });
                }
                if self.can_fire(&state, target) {
                    if !state.ready.contains(&target) {
                        state.ready.push_back(target);
                    }
                } else if !state.busy[target] {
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
        let mut in_flight: HashMap<usize, u32> = HashMap::new();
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
                    .keys()
                    .all(|&at| matches!(graph.behaviours[at], Some(Behaviour::Source)));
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
        let mut busy_at_stop: Vec<usize> = in_flight.keys().copied().collect();
        busy_at_stop.sort_unstable();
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
    in_flight: &mut HashMap<usize, u32>,
) {
    loop {
        let (at, firing, inputs, refs) = {
            let mut state = graph.state.borrow_mut();
            if state.failure.is_some() {
                return;
            }
            let Some(at) = state.ready.pop_front() else {
                return;
            };
            if state.busy[at] {
                continue;
            }
            let mut inputs = Inputs::default();
            let mut refs = Vec::new();
            // A node queued at start has no inputs; one queued by a packet may have lost the
            // packet's sibling to a dropped queue entry since.
            if state.queues[at].values().any(VecDeque::is_empty) {
                continue;
            }
            for (port, queue) in &mut state.queues[at] {
                if let Some((packet, value)) = queue.pop_front() {
                    inputs.packets.insert(port.clone(), value);
                    refs.push(packet);
                }
            }
            state.busy[at] = true;
            state.firings[at] += 1;
            (at, state.firings[at], inputs, refs)
        };
        let Some(node) = compiled.nodes[at].node.as_deref() else {
            continue;
        };
        shared.emitter.emit(FlowEvent::FiringStart {
            node: graph.node_id(at),
            firing,
            inputs: refs.clone(),
        });
        in_flight.insert(at, firing);
        let ctx = NodeCtx {
            shared: Rc::clone(shared),
            graph: Rc::clone(graph),
            node: at,
            firing,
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

fn exit_byte(exit: Exit) -> ExitCode {
    ExitCode::try_from(exit.code()).unwrap_or(EXIT_CLI)
}

fn finish(
    shared: &RunShared,
    graph: &GraphRun,
    in_flight: &mut HashMap<usize, u32>,
    done: Done,
    stopping: bool,
) {
    in_flight.remove(&done.node);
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
    shared.emitter.emit(FlowEvent::FiringEnd {
        node: graph.node_id(done.node),
        firing: done.firing,
        status,
        ms: done.ms,
        error,
    });
    let mut state = graph.state.borrow_mut();
    state.busy[done.node] = false;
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
