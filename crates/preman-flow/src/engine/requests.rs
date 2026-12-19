//! A request node's request, run by the runner every other front end uses (decision 10): the
//! same resolution, scripts, tests and transport as `preman run`, with the runner's events
//! forwarded into the flow's log under the node that sent them.

use std::sync::{Arc, Mutex};

use indexmap::IndexMap;
use preman_errors::PremanError;
use preman_runner::{
    AbortSignal, BodyStore, RunEvent, RunEventSink, RunPorts, RunSelectionArgs, RunSelectionResult,
    RunThread,
};

use super::FlowRunArgs;
use super::ctx::{Emitter, RunShared};
use crate::wire::{FlowEvent, NodeId, SettingLayer};

/// One request to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestJob {
    /// The request file, workspace-relative, as [`preman_workspace::collections::RequestEntry::file`]
    /// has it: a selector that resolves to exactly that request.
    pub file: String,
    /// The node's request variables: local scope, over `--var`.
    pub vars: IndexMap<String, String>,
    /// Postman's "Allow scripts to update environment variables": what the request's scripts set
    /// with `pm.environment.set` is written to the run's environment file (records 114, 115).
    pub save: bool,
    /// Which layer said `save`: the block, the flow, the workspace or Postman's default.
    pub save_from: SettingLayer,
}

pub(crate) struct RequestBridge {
    thread: Arc<RunThread>,
    /// Fair, so requests run in the order their nodes asked: readiness order.
    turn: tokio::sync::Mutex<()>,
    base: RunSelectionArgs,
}

impl RequestBridge {
    pub(crate) fn new(root: &str, args: &FlowRunArgs) -> Self {
        let base = RunSelectionArgs {
            dir: root.to_owned(),
            env: args.environment.clone(),
            cert_base_dir: root.to_owned(),
            timeout_ms: args.request_timeout_ms,
            script_timeout_ms: args.script_timeout_ms,
            vars: args.vars.clone(),
            save: args.save,
            ..RunSelectionArgs::default()
        };
        Self {
            thread: Arc::new(RunThread::new()),
            turn: tokio::sync::Mutex::new(()),
            base,
        }
    }

    pub(crate) async fn run(
        &self,
        job: RequestJob,
        shared: &RunShared,
        node: NodeId,
        firing: u32,
        signal: AbortSignal,
    ) -> Result<RunSelectionResult, PremanError> {
        let _turn = self.turn.lock().await;
        if signal.aborted() {
            return Err(stopped());
        }
        let mut args = self.base.clone();
        args.selector = Some(job.file);
        args.vars.extend(job.vars);
        // `--no-save` holds for the whole run; the runner writes only the environment scope, so
        // request variables and `--var`, both local, never reach the file.
        args.save = job.save && self.base.save;
        let sink: Arc<dyn RunEventSink> = Arc::new(NodeSink {
            emitter: Arc::clone(&shared.emitter),
            node,
            firing,
        });
        let bodies: Option<Arc<Mutex<BodyStore>>> = shared.bodies.clone();
        let thread = Arc::clone(&self.thread);
        let (reply, answer) = tokio::sync::oneshot::channel();
        // The runner blocks its caller; a plain thread keeps the scheduler's runtime free to
        // hear a cancel while the request is on the wire, and the signal reaches the socket.
        std::thread::Builder::new()
            .name("preman-flow-request".to_owned())
            .spawn(move || {
                let ports = RunPorts {
                    select: None,
                    sink: Some(sink),
                    bodies,
                    signal: Some(signal),
                    // A flow's step sends what it was given and half-closes (decision 13).
                    streams: None,
                    reflections: None,
                };
                let _ = reply.send(thread.run_selection(&args, ports));
            })
            .map_err(|error| {
                PremanError::new(format!("could not start a request thread: {error}"))
            })?;
        answer.await.map_err(|_| stopped())?
    }
}

fn stopped() -> PremanError {
    PremanError::new("the request runner stopped before the request ended")
}

/// The runner's events for one firing, into the flow's log.
struct NodeSink {
    emitter: Arc<Emitter>,
    node: NodeId,
    firing: u32,
}

impl RunEventSink for NodeSink {
    fn run_id(&self) -> &str {
        self.emitter.run_id()
    }

    fn emit(&self, event: RunEvent) {
        self.emitter.emit(FlowEvent::Request {
            node: self.node.clone(),
            firing: self.firing,
            event,
        });
    }
}
