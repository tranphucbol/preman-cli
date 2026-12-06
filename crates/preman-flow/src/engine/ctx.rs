//! What a firing node may do: emit packets, leave notes, run a request or a nested flow, and ask
//! for a run's long-lived resources (decision 9).

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use futures::future::LocalBoxFuture;
use indexmap::IndexMap;
use preman_errors::PremanError;
use preman_runner::{AbortSignal, BodyStore, RunSelectionResult};
use serde_json::Value;

use super::graph::Compiled;
use super::requests::{RequestBridge, RequestJob};
use super::schedule::{GraphRun, run_nested};
use super::{FlowEventSink, FlowRunArgs, NodeError};
use crate::wire::{
    FlowEnvelope, FlowEvent, ItemPreview, Level, PACKET_PREVIEW_BYTES, PacketId, PacketRef, Record,
    Verdict,
};

const PACKET_CONTENT_TYPE: &str = "application/json";

/// Numbers and times every event of a run and hands it to the sink. Shared with the runner's
/// thread, which forwards a request's own events through it.
pub(crate) struct Emitter {
    run_id: String,
    start: Instant,
    log: Mutex<Vec<FlowEnvelope>>,
    sink: Option<Arc<dyn FlowEventSink>>,
}

impl Emitter {
    pub(crate) fn new(run_id: String, sink: Option<Arc<dyn FlowEventSink>>) -> Self {
        Self {
            run_id,
            start: Instant::now(),
            log: Mutex::new(Vec::new()),
            sink,
        }
    }

    pub(crate) fn run_id(&self) -> &str {
        &self.run_id
    }

    pub(crate) fn elapsed_ms(&self) -> f64 {
        self.start.elapsed().as_secs_f64() * 1000.0
    }

    pub(crate) fn emit(&self, event: FlowEvent) {
        let mut log = self.log.lock().unwrap_or_else(PoisonError::into_inner);
        let envelope = FlowEnvelope {
            run_id: self.run_id.clone(),
            seq: log.len() as u64,
            t_ms: self.elapsed_ms(),
            event,
        };
        // Under the lock, so the sink sees events in `seq` order even when the runner's thread
        // and the scheduler emit at once.
        if let Some(sink) = &self.sink {
            sink.emit(envelope.clone());
        }
        log.push(envelope);
    }

    pub(crate) fn events(&self) -> Vec<FlowEnvelope> {
        self.log
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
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
    next_packet: Cell<PacketId>,
    packets: RefCell<HashMap<PacketId, Value>>,
}

impl RunShared {
    pub(crate) fn new(
        emitter: Arc<Emitter>,
        requests: RequestBridge,
        bodies: Option<Arc<Mutex<BodyStore>>>,
        args: FlowRunArgs,
        deadline: tokio::time::Instant,
    ) -> Self {
        Self {
            emitter,
            requests,
            bodies,
            resources: ResourceTable::default(),
            args,
            deadline,
            next_packet: Cell::new(1),
            packets: RefCell::new(HashMap::new()),
        }
    }

    /// Numbers `value` and keeps it; the event gets its size and preview, and the body store the
    /// whole of it when it does not fit the preview.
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
            Some(store) if text.len() > PACKET_PREVIEW_BYTES => Some(
                store
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .put(text.into_bytes(), Some(PACKET_CONTENT_TYPE.to_owned())),
            ),
            _ => None,
        };
        self.packets.borrow_mut().insert(id, value);
        PacketRef {
            id,
            bytes,
            preview,
            body_handle,
        }
    }

    pub(crate) fn take_packets(&self) -> HashMap<PacketId, Value> {
        std::mem::take(&mut self.packets.borrow_mut())
    }
}

/// One firing of one node: the handle its kind's `fire` gets.
pub struct NodeCtx {
    pub(crate) shared: Rc<RunShared>,
    pub(crate) graph: Rc<GraphRun>,
    pub(crate) node: usize,
    pub(crate) firing: u32,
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
        let packet = self.shared.packet(value.clone());
        self.shared.emitter.emit(FlowEvent::Emit {
            node: self.node_id(),
            firing: self.firing,
            port: port.to_owned(),
            packet: packet.clone(),
            parents: self.parents.clone(),
        });
        self.graph
            .route(&self.shared, self.node, port, packet, value);
    }

    pub fn note(&self, level: Level, text: impl Into<String>, record: Option<Record>) {
        self.shared.emitter.emit(FlowEvent::Note {
            node: self.node_id(),
            firing: self.firing,
            level,
            text: text.into(),
            record,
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

    /// Runs one request on the runner. Requests wait their turn: one at a time, in the order
    /// they were ready (decision 10).
    pub async fn run_request(&self, job: RequestJob) -> Result<RunSelectionResult, PremanError> {
        self.shared
            .requests
            .run(
                job,
                &self.shared,
                self.node_id(),
                self.firing,
                self.graph.stop.clone(),
            )
            .await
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
