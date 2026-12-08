//! What a firing node may do: emit packets, leave notes, run a request or a nested flow, and ask
//! for a run's long-lived resources (decision 9).

use std::any::Any;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use futures::future::LocalBoxFuture;
use indexmap::IndexMap;
use preman_errors::PremanError;
use preman_runner::{AbortSignal, BodyStore, EnvironmentChoice, RunOutcome, RunSelectionResult};
use preman_workspace::discover::Workspace;
use preman_workspace::environments::{find_environment, list_environments};
use serde_json::Value;

use super::graph::Compiled;
use super::requests::{RequestBridge, RequestJob};
use super::schedule::{GraphRun, run_nested};
use super::scripts::Scripts;
use super::{FlowEventSink, FlowRunArgs, NodeError};
use crate::wire::{
    EnvValue, EnvWrite, FlowEnvelope, FlowEvent, Frame, FrameKey, ItemPreview, Level,
    PACKET_PREVIEW_BYTES, PacketId, PacketRef, Record, ResolvedInput, Verdict,
};

const PACKET_CONTENT_TYPE: &str = "application/json";
/// Why a script's environment write was dropped when every layer allowed it.
const NO_SAVE: &str = "the run was started with --no-save";
/// Events the run's own log keeps from its start, and from its end: a source left listening
/// for hours must not grow it without bound. The sink still sees every one.
const LOG_HEAD: usize = 50_000;
const LOG_TAIL: usize = 50_000;
/// Packet values a run keeps for its outcome, the latest ones; the events carry every preview.
const KEPT_PACKETS: usize = 10_000;

/// The run's log: its first events, its latest ones, and whether `RunEnd` has closed it.
struct Log {
    head: Vec<FlowEnvelope>,
    tail: VecDeque<FlowEnvelope>,
    next: u64,
    closed: bool,
}

/// Numbers and times every event of a run and hands it to the sink. Shared with the runner's
/// thread, which forwards a request's own events through it.
pub(crate) struct Emitter {
    run_id: String,
    start: Instant,
    log: Mutex<Log>,
    sink: Option<Arc<dyn FlowEventSink>>,
    head: usize,
    tail: usize,
}

impl Emitter {
    pub(crate) fn new(run_id: String, sink: Option<Arc<dyn FlowEventSink>>) -> Self {
        Self::bounded(run_id, sink, LOG_HEAD, LOG_TAIL)
    }

    fn bounded(
        run_id: String,
        sink: Option<Arc<dyn FlowEventSink>>,
        head: usize,
        tail: usize,
    ) -> Self {
        Self {
            run_id,
            start: Instant::now(),
            log: Mutex::new(Log {
                head: Vec::new(),
                tail: VecDeque::new(),
                next: 0,
                closed: false,
            }),
            sink,
            head,
            tail,
        }
    }

    pub(crate) fn run_id(&self) -> &str {
        &self.run_id
    }

    pub(crate) fn elapsed_ms(&self) -> f64 {
        self.start.elapsed().as_secs_f64() * 1000.0
    }

    /// Logs `event` and hands it to the sink. After `RunEnd` nothing more is: a request thread
    /// the run gave up on may still report, and `RunEnd` is always the last event.
    pub(crate) fn emit(&self, event: FlowEvent) {
        let mut log = self.log.lock().unwrap_or_else(PoisonError::into_inner);
        if log.closed {
            return;
        }
        log.closed = matches!(event, FlowEvent::RunEnd { .. });
        let envelope = FlowEnvelope {
            run_id: self.run_id.clone(),
            seq: log.next,
            t_ms: self.elapsed_ms(),
            event,
        };
        log.next += 1;
        // Under the lock, so the sink sees events in `seq` order even when the runner's thread
        // and the scheduler emit at once.
        if let Some(sink) = &self.sink {
            sink.emit(envelope.clone());
        }
        if log.head.len() < self.head {
            log.head.push(envelope);
        } else {
            log.tail.push_back(envelope);
            if log.tail.len() > self.tail {
                log.tail.pop_front();
            }
        }
    }

    /// The log as kept: every event of a short run, the first and the latest of a long one.
    pub(crate) fn events(&self) -> Vec<FlowEnvelope> {
        let log = self.log.lock().unwrap_or_else(PoisonError::into_inner);
        log.head.iter().chain(log.tail.iter()).cloned().collect()
    }
}

/// A long-lived thing a run owns: a consumer, a callback listener. Opened by the first node that
/// asks for its key, shared by every node that asks after, closed when the run ends.
pub trait Resource: 'static {
    fn close(&self) -> LocalBoxFuture<'_, ()> {
        Box::pin(async {})
    }
}

struct Opened {
    any: Rc<dyn Any>,
    resource: Rc<dyn Resource>,
}

type Slot = Rc<tokio::sync::OnceCell<Opened>>;

#[derive(Default)]
pub(crate) struct ResourceTable {
    slots: RefCell<Vec<(String, Slot)>>,
}

impl ResourceTable {
    fn slot(&self, key: &str) -> Slot {
        let mut slots = self.slots.borrow_mut();
        if let Some((_, slot)) = slots.iter().find(|(held, _)| held == key) {
            return Rc::clone(slot);
        }
        let slot: Slot = Rc::default();
        slots.push((key.to_owned(), Rc::clone(&slot)));
        slot
    }

    /// Closes every opened resource, the last opened first.
    pub(crate) async fn close_all(&self) {
        let slots = std::mem::take(&mut *self.slots.borrow_mut());
        for (_, slot) in slots.iter().rev() {
            if let Some(opened) = slot.get() {
                opened.resource.close().await;
            }
        }
    }
}

/// What every graph of one run shares, the nested ones included.
pub(crate) struct RunShared {
    pub(crate) emitter: Arc<Emitter>,
    pub(crate) requests: RequestBridge,
    pub(crate) bodies: Option<Arc<Mutex<BodyStore>>>,
    pub(crate) resources: ResourceTable,
    pub(crate) args: FlowRunArgs,
    pub(crate) deadline: tokio::time::Instant,
    pub(crate) scripts: Scripts,
    workspace: Workspace,
    /// The run's environment values, read the first time a node asks, then kept up with what
    /// request blocks write to it (record 114).
    environment: OnceCell<Result<RefCell<IndexMap<String, String>>, PremanError>>,
    next_packet: Cell<PacketId>,
    /// The latest [`KEPT_PACKETS`] values, oldest first.
    packets: RefCell<VecDeque<(PacketId, Value)>>,
}

impl RunShared {
    pub(crate) fn new(
        emitter: Arc<Emitter>,
        requests: RequestBridge,
        bodies: Option<Arc<Mutex<BodyStore>>>,
        args: FlowRunArgs,
        deadline: tokio::time::Instant,
        workspace: Workspace,
    ) -> Self {
        Self {
            emitter,
            requests,
            bodies,
            resources: ResourceTable::default(),
            args,
            deadline,
            scripts: Scripts::default(),
            workspace,
            environment: OnceCell::new(),
            next_packet: Cell::new(1),
            packets: RefCell::new(VecDeque::new()),
        }
    }

    /// The values of the run's environment: the one named, else the workspace's only one, as the
    /// runner adopts it; none when the run said none or there are several to choose from.
    fn environment(&self) -> Result<&RefCell<IndexMap<String, String>>, PremanError> {
        self.environment
            .get_or_init(|| {
                let entry = match &self.args.environment {
                    EnvironmentChoice::Named(name) => find_environment(&self.workspace, name)?
                        .ok_or_else(|| {
                            PremanError::new(format!("environment \"{name}\" was not found"))
                        })?,
                    EnvironmentChoice::Unchosen => {
                        let mut all = list_environments(&self.workspace)?;
                        if all.len() != 1 {
                            return Ok(RefCell::default());
                        }
                        all.remove(0)
                    }
                    EnvironmentChoice::NoEnvironment => return Ok(RefCell::default()),
                };
                Ok(RefCell::new(entry.values))
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    /// What a request block wrote to the run's environment file, so a later read in this run
    /// sees it as the next request does. Nothing read yet, the file has it.
    fn saved(&self, values: &IndexMap<String, String>) {
        if let Some(Ok(cached)) = self.environment.get() {
            cached.borrow_mut().extend(
                values
                    .iter()
                    .map(|(key, value)| (key.clone(), value.clone())),
            );
        }
    }

    /// Numbers `value` and keeps it; the event gets its size and preview, and the body store the
    /// whole of it, kept with the run's other packets, when it does not fit the preview.
    pub(crate) fn packet(&self, value: Value) -> PacketRef {
        let id = self.next_packet.get();
        self.next_packet.set(id + 1);
        let text = value.to_string();
        let bytes = text.len() as u64;
        let mut cut = text.len().min(PACKET_PREVIEW_BYTES);
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        let preview = text[..cut].to_owned();
        let body_handle = match &self.bodies {
            Some(store) if text.len() > PACKET_PREVIEW_BYTES => {
                store.lock().unwrap_or_else(PoisonError::into_inner).keep(
                    self.emitter.run_id(),
                    text.into_bytes(),
                    Some(PACKET_CONTENT_TYPE.to_owned()),
                )
            }
            _ => None,
        };
        let mut packets = self.packets.borrow_mut();
        packets.push_back((id, value));
        if packets.len() > KEPT_PACKETS {
            packets.pop_front();
        }
        PacketRef {
            id,
            bytes,
            preview,
            body_handle,
        }
    }

    pub(crate) fn take_packets(&self) -> HashMap<PacketId, Value> {
        std::mem::take(&mut *self.packets.borrow_mut())
            .into_iter()
            .collect()
    }
}

/// The passes one firing of a For or a Repeat opened.
pub struct FrameWriter<'c> {
    ctx: &'c NodeCtx,
    total: u32,
}

impl FrameWriter<'_> {
    /// Sends `value` out of `port` as pass `index`: the firing's frame and one more key.
    pub fn item(&self, index: u32, port: &str, value: Value) {
        let mut frame = self.ctx.frame.clone();
        frame.push(FrameKey {
            node: self.ctx.node_id(),
            firing: self.ctx.firing,
            index,
            total: self.total,
        });
        self.ctx.graph.send_framed(self.ctx, frame, port, value);
    }
}

/// One firing of one node: the handle its kind's `fire` gets.
pub struct NodeCtx {
    pub(crate) shared: Rc<RunShared>,
    pub(crate) graph: Rc<GraphRun>,
    pub(crate) node: usize,
    pub(crate) firing: u32,
    /// The loop passes the firing runs for, outermost first; empty outside any loop.
    pub(crate) frame: Frame,
    /// The packets this firing consumed; every packet it emits names them as parents.
    pub(crate) parents: Vec<PacketId>,
}

impl NodeCtx {
    /// The node's id as events name it: `<module>/<node>` inside a module.
    #[must_use]
    pub fn node_id(&self) -> String {
        self.graph.node_id(self.node)
    }

    #[must_use]
    pub fn firing(&self) -> u32 {
        self.firing
    }

    /// Sends `value` out of `port` to every connected input.
    pub fn emit(&self, port: &str, value: Value) {
        self.graph.send(self, port, value);
    }

    /// Opens `total` loop passes, one per item this firing sends through the writer. The
    /// Collect that closes the loop waits for exactly that many; none closes it at once.
    #[must_use]
    pub fn open_frame(&self, total: usize) -> FrameWriter<'_> {
        let total = u32::try_from(total).unwrap_or(u32::MAX);
        self.graph.open_frame(self, total);
        FrameWriter { ctx: self, total }
    }

    pub fn note(&self, level: Level, text: impl Into<String>, record: Option<Record>) {
        self.shared.emitter.emit(FlowEvent::Note {
            node: self.node_id(),
            firing: self.firing,
            level,
            text: text.into(),
            record,
            environment: None,
        });
    }

    /// What the firing's list entries read from its inputs before it ran.
    pub fn resolved(&self, values: Vec<ResolvedInput>) {
        self.shared.emitter.emit(FlowEvent::Resolved {
            node: self.node_id(),
            firing: self.firing,
            values,
        });
    }

    /// Whether anything is connected to the output `port`: a kind may send a failure there
    /// instead of failing the run.
    #[must_use]
    pub fn is_connected(&self, port: &str) -> bool {
        self.graph.has_route(self.node, port)
    }

    /// An item a source or an await saw on `resource`, and what the node made of it.
    pub fn received(&self, resource: &str, item: ItemPreview, verdict: Verdict) {
        self.graph.saw(self.node, &verdict);
        self.shared.emitter.emit(FlowEvent::Received {
            node: self.node_id(),
            resource: resource.to_owned(),
            item,
            verdict,
        });
    }

    /// A value as an event carries it, kept with the run's packets.
    pub fn packet_ref(&self, value: Value) -> PacketRef {
        self.shared.packet(value)
    }

    /// What an Output node received, under its key.
    pub fn set_output(&self, key: &str, value: Value) {
        self.graph.set_output(key, value);
    }

    /// The flow's inputs: the scenario's row with `--input` over it, or a module's ports.
    #[must_use]
    pub fn run_inputs(&self) -> &IndexMap<String, Value> {
        &self.graph.inputs
    }

    /// `--var`: the run's local scope, under each request's own variables.
    #[must_use]
    pub fn vars(&self) -> &IndexMap<String, String> {
        &self.shared.args.vars
    }

    /// A variable as a request would read it outside its own variables: `--var`, then the run's
    /// environment.
    pub fn variable(&self, name: &str) -> Result<Option<String>, PremanError> {
        if let Some(value) = self.shared.args.vars.get(name) {
            return Ok(Some(value.clone()));
        }
        Ok(self.shared.environment()?.borrow().get(name).cloned())
    }

    /// Runs one request on the runner. Requests wait their turn: one at a time, in the order
    /// they were ready (decision 10).
    pub async fn run_request(&self, job: RequestJob) -> Result<RunSelectionResult, PremanError> {
        let refused = match (job.save, self.shared.args.save) {
            (false, _) => Some(format!(
                "scripts may not update the environment (from {})",
                job.save_from.from_where()
            )),
            (true, false) => Some(NO_SAVE.to_owned()),
            (true, true) => None,
        };
        // Read before the request writes, so what the environment had is known after.
        let before: IndexMap<String, String> = self
            .shared
            .environment()
            .map(|values| values.borrow().clone())
            .unwrap_or_default();
        let result = self
            .shared
            .requests
            .run(
                job,
                &self.shared,
                self.node_id(),
                self.firing,
                self.graph.stop.clone(),
            )
            .await?;
        let Some(report) = result.outcome.as_ref().map(RunOutcome::report) else {
            return Ok(result);
        };
        let values = |set: &IndexMap<String, String>| -> Vec<EnvValue> {
            set.iter()
                .map(|(key, value)| EnvValue {
                    key: key.clone(),
                    value: value.clone(),
                    before: before.get(key).cloned(),
                })
                .collect()
        };
        if let Some(to) = report.saved_to.as_deref()
            && !report.saved_vars.is_empty()
        {
            self.shared.saved(&report.saved_vars);
            let to = Path::new(to)
                .strip_prefix(&self.shared.workspace.root)
                .map_or_else(|_| to.to_owned(), |file| file.display().to_string());
            self.environment_note(
                Level::Info,
                EnvWrite {
                    file: Some(to),
                    refused: None,
                    values: values(&report.saved_vars),
                },
            );
        } else if let Some(why) = refused
            && !report.unsaved_vars.is_empty()
        {
            self.environment_note(
                Level::Warn,
                EnvWrite {
                    file: None,
                    refused: Some(why),
                    values: values(&report.unsaved_vars),
                },
            );
        }
        Ok(result)
    }

    fn environment_note(&self, level: Level, write: EnvWrite) {
        self.shared.emitter.emit(FlowEvent::Note {
            node: self.node_id(),
            firing: self.firing,
            level,
            text: write.sentence(),
            record: None,
            environment: Some(write),
        });
    }

    /// Runs `flow` inside this firing, with `inputs` as its Start values; its Output keys come
    /// back.
    pub async fn run_flow(
        &self,
        flow: &Compiled,
        inputs: IndexMap<String, Value>,
    ) -> Result<IndexMap<String, Value>, NodeError> {
        run_nested(self, flow, inputs).await
    }

    /// The resource under `key`, opened with `open` by whoever asks first.
    pub async fn resource<R, F>(&self, key: &str, open: F) -> Result<Rc<R>, PremanError>
    where
        R: Resource,
        F: FnOnce() -> LocalBoxFuture<'static, Result<R, PremanError>>,
    {
        let slot = self.shared.resources.slot(key);
        let opened = slot
            .get_or_try_init(|| async {
                let resource = Rc::new(open().await?);
                Ok::<_, PremanError>(Opened {
                    any: Rc::clone(&resource) as Rc<dyn Any>,
                    resource,
                })
            })
            .await?;
        Rc::clone(&opened.any).downcast::<R>().map_err(|_| {
            PremanError::new(format!(
                "resource \"{key}\" is already open as another kind"
            ))
        })
    }

    /// True once the run is stopping: a source or an await returns soon after.
    #[must_use]
    pub fn stopped(&self) -> bool {
        self.graph.stop.aborted()
    }

    /// Resolves once the run is stopping.
    pub async fn until_stopped(&self) {
        self.graph.stop.cancelled().await;
    }

    /// The signal the run stops with, for work that takes one, as a request does.
    #[must_use]
    pub fn signal(&self) -> AbortSignal {
        self.graph.stop.clone()
    }

    /// When `--timeout` ends the run.
    #[must_use]
    pub fn deadline(&self) -> tokio::time::Instant {
        self.shared.deadline
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::{FlowOutcomeWire, StopReason};

    fn note(text: &str) -> FlowEvent {
        FlowEvent::Note {
            node: "n".to_owned(),
            firing: 1,
            level: Level::Info,
            text: text.to_owned(),
            record: None,
            environment: None,
        }
    }

    fn run_end() -> FlowEvent {
        FlowEvent::RunEnd {
            outcome: FlowOutcomeWire {
                outputs: Vec::new(),
                nodes: 0,
                firings: 0,
            },
            exit_code: 0,
            stop: StopReason::Completed {
                ms: 1.0,
                nodes: 0,
                firings: 0,
            },
        }
    }

    #[test]
    fn given_a_run_that_ended_when_a_request_thread_reports_late_then_nothing_follows_run_end() {
        let emitter = Emitter::new("flow-1".to_owned(), None);
        emitter.emit(note("before"));
        emitter.emit(run_end());
        emitter.emit(note("late"));
        let events = emitter.events();
        assert_eq!(events.len(), 2);
        assert!(matches!(events[1].event, FlowEvent::RunEnd { .. }));
    }

    #[test]
    fn given_a_long_run_when_logged_then_its_first_and_latest_events_are_kept_in_order() {
        let emitter = Emitter::bounded("flow-1".to_owned(), None, 2, 3);
        for at in 0..10 {
            emitter.emit(note(&at.to_string()));
        }
        let seqs: Vec<u64> = emitter.events().iter().map(|event| event.seq).collect();
        assert_eq!(seqs, vec![0, 1, 7, 8, 9]);
    }
}
