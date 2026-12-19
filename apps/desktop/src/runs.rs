//! The run seam: what the shell does around a run, apart from running it.
//!
//! Electron's `host.ts` `startRun`/`cancelRun` and `frames.ts`. The shell names the run, keeps its
//! bodies, batches its stream frames, silences it once cancelled, reports a run that failed before
//! it started, and posts its one `run-done`. What actually runs a selection is a [`Runner`]: the
//! stub engine for the sample workspaces, `preman-runner` for a real one (`run_live.rs`), picked
//! in one line of `main.rs`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use preman_api::PremanError;
use preman_runner::{AbortSignal, BodyStore, RunEventSink, StreamMessage, StreamPort};
use protocol::run::{FailureStage, ResponseFailure};
use protocol::{CatalogNode, CatalogNodeKind, EngineError, EnginePush, RunArgs, RunEvent, SseFrame};
use tokio::sync::mpsc::UnboundedSender;

use crate::live::engine_error;
use crate::workspace::lock;

const RUN_ID_PREFIX: &str = "run-";
/// How long frames may wait for company: two frames of a 60 Hz display (`FRAME_FLUSH_MS`).
pub const FRAME_FLUSH: Duration = Duration::from_millis(32);
/// The most frames one batch carries; older ones are dropped and counted (`FRAME_BATCH_MAX`).
pub const FRAME_BATCH_MAX: usize = 500;
/// A run that failed before it started holds the one request asked for.
const UNSTARTED_TOTAL: u64 = 1;
const FIRST_ITERATION: u64 = 0;
/// How long a message sent by hand waits for its run to open the stream.
const STREAM_OPEN_WAIT: Duration = Duration::from_secs(10);

/// Runs a selection. Everything it reports goes through `run`; it returns the run's warnings, or
/// the error that ended it — which the shell reports as `run-done`'s error, after synthesising the
/// request's failure when nothing had been emitted yet.
pub trait Runner: Send + Sync {
    fn run(&self, run: &Run) -> Result<Vec<String>, EngineError>;
}

/// Where everything a run says leaves the shell, in the order it was said.
pub type Post = Arc<dyn Fn(EnginePush) + Send + Sync>;

/// A `response-frames` event waiting for company.
struct Pending {
    node_id: String,
    frames: Vec<SseFrame>,
    dropped: u64,
    byte_length: u64,
}

#[derive(Default)]
struct Gate {
    cancelled: bool,
    started: bool,
    pending: Option<Pending>,
    /// Bumped by every flush and discard, so a timer armed for an earlier batch does nothing.
    generation: u64,
}

/// One run in flight, shared by its thread, its frame timers and `cancel`.
struct State {
    run_id: String,
    gate: Mutex<Gate>,
    /// The open stream of an interactive run, from when the runner opens it until End streaming,
    /// a cancel, or the run's end.
    inbox: Mutex<Inbox>,
    /// Woken when `inbox` leaves `Waiting`.
    inbox_moved: Condvar,
    /// What a cancel aborts: a real run's in-flight request, its waits and its scripts.
    signal: AbortSignal,
    wake: Condvar,
    post: Post,
}

impl State {
    fn post_event(&self, event: RunEvent) {
        (self.post)(EnginePush::RunEvent { event });
    }

    /// Hands over whatever frames wait. Called holding the gate, so nothing overtakes them.
    fn flush(&self, gate: &mut Gate) {
        gate.generation += 1;
        if let Some(pending) = gate.pending.take() {
            self.post_event(RunEvent::ResponseFrames {
                run_id: self.run_id.clone(),
                node_id: pending.node_id,
                frames: pending.frames,
                dropped: pending.dropped,
                byte_length: pending.byte_length,
            });
        }
    }

    fn emit(self: &Arc<Self>, event: RunEvent) {
        let mut gate = lock(&self.gate);
        if gate.cancelled {
            return;
        }
        if matches!(event, RunEvent::RunStart { .. }) {
            gate.started = true;
        }
        let RunEvent::ResponseFrames {
            node_id,
            frames,
            dropped,
            byte_length,
            ..
        } = event
        else {
            // Every other event is a statement about a stream these frames belong to, so they
            // leave first: a `stream-end` must not overtake the frames it closes.
            self.flush(&mut gate);
            self.post_event(event);
            return;
        };
        if gate.pending.as_ref().is_some_and(|pending| pending.node_id != node_id) {
            self.flush(&mut gate);
        }
        let arm = gate.pending.is_none();
        let pending = gate.pending.get_or_insert_with(|| Pending {
            node_id,
            frames: Vec::new(),
            dropped: 0,
            byte_length: 0,
        });
        pending.frames.extend(frames);
        pending.dropped += dropped;
        pending.byte_length = byte_length;
        let excess = pending.frames.len().saturating_sub(FRAME_BATCH_MAX);
        if excess > 0 {
            pending.frames.drain(..excess);
            pending.dropped += u64::try_from(excess).unwrap_or(u64::MAX);
        }
        if arm {
            let generation = gate.generation;
            let state = Arc::clone(self);
            std::thread::spawn(move || {
                std::thread::sleep(FRAME_FLUSH);
                let mut gate = lock(&state.gate);
                if !gate.cancelled && gate.generation == generation {
                    state.flush(&mut gate);
                }
            });
        }
    }

    /// The run's one `run-done`, unless a cancel already posted it.
    fn finish(&self, node: Option<&CatalogNode>, node_id: &str, result: Result<Vec<String>, EngineError>) {
        let mut gate = lock(&self.gate);
        if gate.cancelled {
            return;
        }
        let (warnings, error) = match result {
            Ok(warnings) => (warnings, None),
            Err(error) => {
                if gate.started {
                    self.flush(&mut gate);
                } else {
                    self.report_unstarted(node, node_id, &error);
                }
                (Vec::new(), Some(error))
            }
        };
        self.flush(&mut gate);
        (self.post)(EnginePush::RunDone {
            run_id: self.run_id.clone(),
            warnings,
            cancelled: false,
            error,
        });
    }

    /// `reportUnstarted`: a run that failed before anything was emitted still gets a run row, and
    /// a request its failure at the `build` stage, so the send does not look like it never happened.
    /// A group gets the run boundary alone.
    fn report_unstarted(&self, node: Option<&CatalogNode>, node_id: &str, error: &EngineError) {
        let run_id = || self.run_id.clone();
        let exit_code = u8::try_from(error.exit_code).unwrap_or(u8::MAX);
        self.post_event(RunEvent::RunStart {
            run_id: run_id(),
            total: UNSTARTED_TOTAL,
        });
        if let Some(node) = node.filter(|node| node.kind == CatalogNodeKind::Request) {
            self.post_event(RunEvent::RequestStart {
                run_id: run_id(),
                node_id: node_id.to_owned(),
                name: node.name.clone(),
                iteration: FIRST_ITERATION,
            });
            self.post_event(RunEvent::ResponseFailure {
                run_id: run_id(),
                node_id: node_id.to_owned(),
                failure: ResponseFailure {
                    stage: FailureStage::Build,
                    message: error.message.clone(),
                    details: error.details.clone(),
                    trailers: Vec::new(),
                    location: None,
                    suggestion: None,
                },
            });
            self.post_event(RunEvent::RequestEnd {
                run_id: run_id(),
                node_id: node_id.to_owned(),
                exit_code,
                return_code: None,
            });
        }
        self.post_event(RunEvent::RunEnd {
            run_id: run_id(),
            exit_code,
        });
    }
}

/// The run seam as `preman-runner` reports to it: the same gate [`Run::emit`] goes through.
struct Sink(Arc<State>);

impl RunEventSink for Sink {
    fn run_id(&self) -> &str {
        &self.0.run_id
    }

    fn emit(&self, event: RunEvent) {
        self.0.emit(event);
    }
}

/// An interactive run's stream as a send finds it. A send can follow the click on Send by less
/// than it takes the runner to resolve the method, so it waits out `Waiting`.
enum Inbox {
    Waiting,
    Open(UnboundedSender<StreamMessage>),
    Closed,
}

impl State {
    /// No more messages: End streaming, a cancel or the run's end. Dropping an open inbox
    /// half-closes the stream.
    fn close_inbox(&self) -> bool {
        let was_open = matches!(
            std::mem::replace(&mut *lock(&self.inbox), Inbox::Closed),
            Inbox::Open(_)
        );
        self.inbox_moved.notify_all();
        was_open
    }
}

/// Where the runner hands an interactive run's open stream: beside the run's cancel signal.
struct Port(Arc<State>);

impl StreamPort for Port {
    fn opened(&self, inbox: UnboundedSender<StreamMessage>) {
        let mut held = lock(&self.0.inbox);
        // Ended before the stream opened: the sender is dropped here, which half-closes it.
        if matches!(*held, Inbox::Waiting) {
            *held = Inbox::Open(inbox);
        }
        self.0.inbox_moved.notify_all();
    }
}

/// What a [`Runner`] gets for one run: its arguments, and the one way to say anything.
pub struct Run {
    args: RunArgs,
    node: Option<CatalogNode>,
    state: Arc<State>,
    bodies: Arc<Mutex<BodyStore>>,
}

impl Run {
    pub fn run_id(&self) -> &str {
        &self.state.run_id
    }

    pub fn args(&self) -> &RunArgs {
        &self.args
    }

    /// The catalog node `args.node_id` names, when the shell knows it.
    pub fn node(&self) -> Option<&CatalogNode> {
        self.node.as_ref()
    }

    /// Posts `event`, batching stream frames; silent once the run is cancelled.
    pub fn emit(&self, event: RunEvent) {
        self.state.emit(event);
    }

    /// [`Run::emit`] as `preman-runner` takes it.
    pub fn sink(&self) -> Arc<dyn RunEventSink> {
        Arc::new(Sink(Arc::clone(&self.state)))
    }

    /// The store a response body is published into for the page to read in windows.
    pub fn bodies(&self) -> Arc<Mutex<BodyStore>> {
        Arc::clone(&self.bodies)
    }

    /// Aborted by [`Runs::cancel`].
    pub fn signal(&self) -> AbortSignal {
        self.state.signal.clone()
    }

    /// Where a client or bidi stream stays open for [`Runs::send`], when the page asked for it.
    pub fn streams(&self) -> Option<Arc<dyn StreamPort>> {
        self.args
            .interactive
            .then(|| Arc::new(Port(Arc::clone(&self.state))) as Arc<dyn StreamPort>)
    }

    #[cfg(test)]
    pub fn is_cancelled(&self) -> bool {
        self.state.signal.aborted()
    }

    /// Waits up to `delay`; `false` when the run was cancelled meanwhile, which ends the wait early.
    pub fn wait(&self, delay: Duration) -> bool {
        let gate = lock(&self.state.gate);
        let (gate, _) = self
            .state
            .wake
            .wait_timeout_while(gate, delay, |gate| !gate.cancelled)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        !gate.cancelled
    }
}

/// Every run in flight, and the runner that does them.
pub struct Runs {
    runner: Arc<dyn Runner>,
    bodies: Arc<Mutex<BodyStore>>,
    post: Post,
    next: AtomicU64,
    active: Mutex<HashMap<String, Arc<State>>>,
}

impl Runs {
    pub fn new(runner: Arc<dyn Runner>, bodies: Arc<Mutex<BodyStore>>, post: Post) -> Self {
        Self {
            runner,
            bodies,
            post,
            next: AtomicU64::new(1),
            active: Mutex::new(HashMap::new()),
        }
    }

    /// Starts `args` on its own thread and answers its id before the first event leaves.
    pub fn start(self: &Arc<Self>, args: RunArgs, node: Option<CatalogNode>) -> String {
        let run_id = format!("{RUN_ID_PREFIX}{}", self.next.fetch_add(1, Ordering::SeqCst));
        let state = Arc::new(State {
            run_id: run_id.clone(),
            gate: Mutex::new(Gate::default()),
            inbox: Mutex::new(if args.interactive {
                Inbox::Waiting
            } else {
                Inbox::Closed
            }),
            inbox_moved: Condvar::new(),
            signal: AbortSignal::new(),
            wake: Condvar::new(),
            post: Arc::clone(&self.post),
        });
        lock(&self.active).insert(run_id.clone(), Arc::clone(&state));
        let runs = Arc::clone(self);
        std::thread::spawn(move || {
            let run = Run {
                args,
                node,
                state: Arc::clone(&state),
                bodies: Arc::clone(&runs.bodies),
            };
            let result = runs.runner.run(&run);
            state.close_inbox();
            state.finish(run.node.as_ref(), &run.args.node_id, result);
            lock(&runs.active).remove(&state.run_id);
        });
        run_id
    }

    /// Stops reporting `run_id` at once: waiting frames are dropped, a cancelled `run-done` is
    /// posted, and whatever the runner still emits while it unwinds goes nowhere.
    pub fn cancel(&self, run_id: &str) {
        let Some(state) = lock(&self.active).get(run_id).cloned() else {
            return;
        };
        let mut gate = lock(&state.gate);
        if gate.cancelled {
            return;
        }
        gate.cancelled = true;
        gate.pending = None;
        gate.generation += 1;
        state.close_inbox();
        state.signal.abort();
        (state.post)(EnginePush::RunDone {
            run_id: run_id.to_owned(),
            warnings: Vec::new(),
            cancelled: true,
            error: None,
        });
        state.wake.notify_all();
    }
}

impl Runs {
    /// Sends `message` into `run_id`'s open stream and waits for the runner to check and queue
    /// it: a message that does not parse or encode fails here and the stream stays open.
    pub fn send(&self, run_id: &str, message: String) -> Result<(), EngineError> {
        let (done, answer) = std::sync::mpsc::channel();
        let sent = self
            .inbox(run_id)
            .is_some_and(|inbox| inbox.send(StreamMessage { text: message, done }).is_ok());
        if !sent {
            return Err(no_open_stream(run_id));
        }
        // The stream ended before it read the message: the sender went with it.
        match answer.recv() {
            Ok(result) => result.map_err(engine_error),
            Err(_) => Err(no_open_stream(run_id)),
        }
    }

    /// Half-closes `run_id`'s open stream: what is queued still goes, then the request ends.
    pub fn close(&self, run_id: &str) -> Result<(), EngineError> {
        let state = lock(&self.active).get(run_id).cloned();
        if state.is_some_and(|state| state.close_inbox()) {
            Ok(())
        } else {
            Err(no_open_stream(run_id))
        }
    }

    /// `run_id`'s open inbox, once the runner opened it.
    fn inbox(&self, run_id: &str) -> Option<UnboundedSender<StreamMessage>> {
        let state = lock(&self.active).get(run_id).cloned()?;
        let (inbox, _) = state
            .inbox_moved
            .wait_timeout_while(lock(&state.inbox), STREAM_OPEN_WAIT, |inbox| {
                matches!(inbox, Inbox::Waiting)
            })
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match &*inbox {
            Inbox::Open(sender) if !sender.is_closed() => Some(sender.clone()),
            _ => None,
        }
    }
}

fn no_open_stream(run_id: &str) -> EngineError {
    engine_error(PremanError::new(format!("run {run_id} has no open stream")))
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use protocol::run::EXIT_OK;

    use super::*;

    type Body = Box<dyn Fn(&Run) -> Result<Vec<String>, EngineError> + Send + Sync>;

    struct Script(Body);

    impl Runner for Script {
        fn run(&self, run: &Run) -> Result<Vec<String>, EngineError> {
            (self.0)(run)
        }
    }

    fn runs(
        script: impl Fn(&Run) -> Result<Vec<String>, EngineError> + Send + Sync + 'static,
    ) -> (Arc<Runs>, mpsc::Receiver<EnginePush>) {
        let (sender, receiver) = mpsc::channel();
        let sender = Mutex::new(sender);
        let post: Post = Arc::new(move |push| {
            let _ = lock(&sender).send(push);
        });
        let runs = Runs::new(
            Arc::new(Script(Box::new(script))),
            Arc::new(Mutex::new(BodyStore::default())),
            post,
        );
        (Arc::new(runs), receiver)
    }

    fn until_done(receiver: &mpsc::Receiver<EnginePush>) -> Vec<EnginePush> {
        let mut seen = Vec::new();
        loop {
            let push = receiver.recv_timeout(Duration::from_secs(5)).expect("run-done in time");
            let done = matches!(push, EnginePush::RunDone { .. });
            seen.push(push);
            if done {
                return seen;
            }
        }
    }

    fn label(push: &EnginePush) -> String {
        match push {
            EnginePush::RunEvent { event } => serde_json::to_value(event).unwrap()["type"]
                .as_str()
                .unwrap()
                .to_owned(),
            EnginePush::RunDone { cancelled: true, .. } => "done:cancelled".to_owned(),
            EnginePush::RunDone { error: Some(_), .. } => "done:error".to_owned(),
            EnginePush::RunDone { .. } => "done".to_owned(),
            _ => "other".to_owned(),
        }
    }

    fn frames(run: &Run, node_id: &str, from: u64, count: u64) -> RunEvent {
        RunEvent::ResponseFrames {
            run_id: run.run_id().to_owned(),
            node_id: node_id.to_owned(),
            frames: (from..from + count)
                .map(|seq| SseFrame {
                    seq,
                    at: 0.0,
                    event: String::new(),
                    data: seq.to_string(),
                    id: String::new(),
                })
                .collect(),
            dropped: 0,
            byte_length: from + count,
        }
    }

    fn request(node_id: &str) -> CatalogNode {
        serde_json::from_value(serde_json::json!({
            "id": node_id, "kind": "request", "name": "Echo", "file": node_id,
            "parentId": null, "depth": 1, "order": 0
        }))
        .unwrap()
    }

    #[test]
    fn given_a_runner_when_it_succeeds_then_run_done_carries_its_warnings_and_ids_count_from_one() {
        let (runs, receiver) = runs(|run| {
            run.emit(RunEvent::RunStart {
                run_id: run.run_id().to_owned(),
                total: 1,
            });
            run.emit(RunEvent::RunEnd {
                run_id: run.run_id().to_owned(),
                exit_code: EXIT_OK,
            });
            Ok(vec!["careful".to_owned()])
        });
        assert_eq!(runs.start(RunArgs::new("n"), None), "run-1");
        let seen = until_done(&receiver);
        assert_eq!(
            seen.iter().map(label).collect::<Vec<_>>(),
            ["run-start", "run-end", "done"]
        );
        assert!(
            matches!(&seen[2], EnginePush::RunDone { run_id, warnings, .. } if run_id == "run-1" && warnings == &["careful"])
        );
        assert_eq!(runs.start(RunArgs::new("n"), None), "run-2");
    }

    #[test]
    fn given_a_run_that_fails_before_starting_when_its_node_is_a_request_then_a_build_failure_is_reported() {
        let (runs, receiver) = runs(|_| Err(crate::live::not_ported("run")));
        runs.start(
            RunArgs::new("a/Echo.request.yaml"),
            Some(request("a/Echo.request.yaml")),
        );
        let seen = until_done(&receiver);
        assert_eq!(
            seen.iter().map(label).collect::<Vec<_>>(),
            [
                "run-start",
                "request-start",
                "response-failure",
                "request-end",
                "run-end",
                "done:error"
            ]
        );
        let EnginePush::RunEvent {
            event: RunEvent::ResponseFailure { failure, .. },
        } = &seen[2]
        else {
            panic!("not a failure");
        };
        assert_eq!(failure.stage, FailureStage::Build);
        assert_eq!(failure.message, "the desktop engine does not do this yet: run");
    }

    #[test]
    fn given_a_group_that_fails_before_starting_then_only_the_run_boundary_is_reported() {
        let (runs, receiver) = runs(|_| Err(crate::live::not_ported("run")));
        runs.start(RunArgs::new("a"), None);
        let seen = until_done(&receiver);
        assert_eq!(
            seen.iter().map(label).collect::<Vec<_>>(),
            ["run-start", "run-end", "done:error"]
        );
    }

    #[test]
    fn given_fast_frames_when_emitted_then_they_leave_in_one_batch_before_the_next_event() {
        let (runs, receiver) = runs(|run| {
            run.emit(frames(run, "n", 1, 300));
            run.emit(frames(run, "n", 301, 300));
            run.emit(RunEvent::StreamEnd {
                run_id: run.run_id().to_owned(),
                node_id: "n".to_owned(),
                total: 600,
                duration_ms: 1.0,
                cut_short: None,
            });
            Ok(Vec::new())
        });
        runs.start(RunArgs::new("n"), None);
        let seen = until_done(&receiver);
        assert_eq!(
            seen.iter().map(label).collect::<Vec<_>>(),
            ["response-frames", "stream-end", "done"]
        );
        let EnginePush::RunEvent {
            event:
                RunEvent::ResponseFrames {
                    frames,
                    dropped,
                    byte_length,
                    ..
                },
        } = &seen[0]
        else {
            panic!("not frames");
        };
        assert_eq!(frames.len(), FRAME_BATCH_MAX);
        assert_eq!(frames[0].seq, 101);
        assert_eq!(*dropped, 100);
        assert_eq!(*byte_length, 601);
    }

    #[test]
    fn given_a_slow_stream_when_frames_wait_then_the_timer_hands_them_over() {
        // The runner stays inside the run until the test has the frames, so only the timer can
        // have handed them over; racing a clock against the run's end flaked on a loaded runner.
        let (release, held) = mpsc::channel::<()>();
        let held = Mutex::new(held);
        let (runs, receiver) = runs(move |run| {
            run.emit(frames(run, "n", 1, 1));
            let _ = lock(&held).recv();
            Ok(Vec::new())
        });
        runs.start(RunArgs::new("n"), None);
        let first = receiver
            .recv_timeout(Duration::from_secs(5))
            .expect("the timer hands the frames over while the run is still going");
        assert_eq!(label(&first), "response-frames");
        release.send(()).unwrap();
        assert_eq!(until_done(&receiver).iter().map(label).collect::<Vec<_>>(), ["done"]);
    }

    #[test]
    fn given_a_cancel_when_the_runner_keeps_emitting_then_run_done_is_the_last_word() {
        let (runs, receiver) = runs(|run| {
            run.emit(RunEvent::RunStart {
                run_id: run.run_id().to_owned(),
                total: 1,
            });
            run.emit(frames(run, "n", 1, 3));
            let waited = run.wait(Duration::from_secs(10));
            assert!(!waited && run.is_cancelled());
            run.emit(frames(run, "n", 4, 3));
            run.emit(RunEvent::RunEnd {
                run_id: run.run_id().to_owned(),
                exit_code: EXIT_OK,
            });
            Ok(Vec::new())
        });
        let run_id = runs.start(RunArgs::new("n"), None);
        assert_eq!(
            label(&receiver.recv_timeout(Duration::from_secs(5)).unwrap()),
            "run-start"
        );
        runs.cancel(&run_id);
        runs.cancel(&run_id);
        assert_eq!(
            label(&receiver.recv_timeout(Duration::from_secs(5)).unwrap()),
            "done:cancelled"
        );
        assert!(receiver.recv_timeout(Duration::from_millis(300)).is_err());
    }

    /// A runner that opens the stream it is given and keeps every message but `bad` until the
    /// window lets go; what it kept comes back as the run's warnings.
    fn echo_inbox(run: &Run) -> Result<Vec<String>, EngineError> {
        let Some(port) = run.streams() else {
            return Ok(Vec::new());
        };
        let (inbox, mut typed) = tokio::sync::mpsc::unbounded_channel();
        port.opened(inbox);
        let mut kept = Vec::new();
        while let Some(message) = typed.blocking_recv() {
            let answer = if message.text == "bad" {
                Err(PremanError::new("bad message"))
            } else {
                kept.push(message.text);
                Ok(())
            };
            let _ = message.done.send(answer);
        }
        Ok(kept)
    }

    #[test]
    fn given_an_interactive_run_when_messages_are_sent_and_it_is_closed_then_each_was_checked() {
        let (runs, receiver) = runs(echo_inbox);
        let mut args = RunArgs::new("a");
        args.interactive = true;
        let run_id = runs.start(args, None);

        assert_eq!(runs.send(&run_id, "one".to_owned()), Ok(()));
        let refused = runs.send(&run_id, "bad".to_owned()).unwrap_err();
        assert_eq!(refused.message, "bad message");
        assert_eq!(runs.send(&run_id, "two".to_owned()), Ok(()));
        assert_eq!(runs.close(&run_id), Ok(()));

        let seen = until_done(&receiver);
        assert!(
            matches!(seen.last(), Some(EnginePush::RunDone { warnings, .. }) if *warnings == ["one", "two"]),
            "{seen:?}"
        );
        let gone = format!("run {run_id} has no open stream");
        assert_eq!(runs.send(&run_id, "three".to_owned()).unwrap_err().message, gone);
        assert_eq!(runs.close(&run_id).unwrap_err().message, gone);
    }

    #[test]
    fn given_a_run_not_sent_from_the_editor_when_a_message_is_sent_then_it_has_no_open_stream() {
        let (runs, receiver) = runs(|run| {
            assert!(run.streams().is_none());
            Ok(Vec::new())
        });
        let run_id = runs.start(RunArgs::new("a"), None);
        let refused = runs.send(&run_id, "one".to_owned()).unwrap_err();
        assert_eq!(refused.message, format!("run {run_id} has no open stream"));
        until_done(&receiver);
    }
}
