//! What a run has told us so far, assembled from `RunEvent`s as they arrive. Port of
//! `stores/runs.ts` as a plain struct; the Dioxus signal that owns it lives with the panes.
//!
//! It never holds a response body: a handle, a byte count and a preview, and the viewer asks the
//! engine for windows as it scrolls. Clocks are the caller's: every `Date.now()` in the TypeScript
//! is a `now` argument here, in epoch milliseconds.

#![allow(dead_code, reason = "the panes that read it land in the same round")]

use crate::model::kafka::{CANCELLED_REASON, KafkaRead};
use crate::model::response::{ConsoleRow, DURATION_KEY, NO_TESTS, Stamped, TestTotals, add_test, merge_console};
use protocol::run::ExitCode;
use protocol::{
    ConsoleLine, EngineError, ResponseBody, ResponseFailure, ResponseHead, RunEvent, SentRequest, SideRequestRecord,
    SseFrame, Status, TestResult,
};
use std::collections::{HashMap, HashSet};

/// A script in a loop must not be able to exhaust the heap.
pub const CONSOLE_MAX_LINES: usize = 5000;
/// Frames of a stream kept to be shown, dropped from the front: a reader watches a stream's end,
/// and every byte is still reachable through the body handle. `StreamState::total` says how many.
pub const STREAM_MAX_FRAMES: usize = 1000;
/// Iterations are zero-based on the wire; a run has entered one the moment it starts.
const SINGLE_ITERATION: u32 = 1;
const NO_REQUESTS: u32 = 0;
const NO_FRAMES: u64 = 0;
/// Between the run, the node and the iteration in an item key; no id contains it.
const KEY_SEPARATOR: char = '\u{0}';

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestStatus {
    Running,
    Done,
}

/// A `text/event-stream` response, as much of it as is worth keeping.
#[derive(Clone, Debug, PartialEq)]
pub struct StreamState {
    /// The most recent frames, oldest first; at most `STREAM_MAX_FRAMES`.
    pub frames: Vec<SseFrame>,
    /// Every frame the stream dispatched, including those no longer in `frames`.
    pub total: u64,
    /// Raw bytes read off the wire so far.
    pub byte_length: u64,
    /// False once the stream closed, which happens before the request ends.
    pub open: bool,
    /// Why it stopped early; `None` for a stream the server closed itself.
    pub cut_short: Option<String>,
}

/// What a stream looks like before its first frame: known to exist, known to be empty.
fn empty_stream() -> StreamState {
    StreamState {
        frames: Vec::new(),
        total: NO_FRAMES,
        byte_length: NO_FRAMES,
        open: true,
        cut_short: None,
    }
}

/// One request inside a run; a collection run has one per item per iteration.
#[derive(Clone, Debug, PartialEq)]
pub struct RequestRun {
    pub run_id: String,
    pub node_id: String,
    pub name: String,
    pub iteration: u32,
    pub status: RequestStatus,
    pub target: Option<String>,
    pub sent: Option<SentRequest>,
    pub head: Option<ResponseHead>,
    pub body: Option<ResponseBody>,
    /// Set with `head` when the response arrived as a stream; the Body tab then lists events.
    pub stream: Option<StreamState>,
    /// Set by `kafka-read-start`: a consumer's records as they arrive.
    pub kafka: Option<KafkaRead>,
    /// Set instead of `body` when the transport produced nothing to inspect.
    pub failure: Option<ResponseFailure>,
    pub tests: Vec<TestResult>,
    pub exit_code: Option<ExitCode>,
    pub return_code: Option<String>,
    /// When the reader asked, in epoch ms: the Send click where there was one, `request-start`
    /// otherwise. The wait, not the exchange `head.timings.durationMs` measures.
    pub started_at: f64,
    /// Set by `request-end` (or `finish`), in the same clock. `None` while running.
    pub finished_at: Option<f64>,
}

impl RequestRun {
    /// The status to show, `None` while a gRPC stream is open: its head carries the headers, and
    /// the call has no status until its trailers do.
    pub fn settled_status(&self) -> Option<&Status> {
        let grpc = matches!(self.sent, Some(SentRequest::Grpc { .. }));
        let open = self.stream.as_ref().is_some_and(|stream| stream.open);
        if grpc && open {
            return None;
        }
        self.head.as_ref().map(|head| &head.status)
    }
}

/// A whole run: one request, or a collection.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub run_id: String,
    pub total: u32,
    pub done: bool,
    pub cancelled: bool,
    pub exit_code: Option<ExitCode>,
    pub warnings: Vec<String>,
    pub error: Option<EngineError>,
    /// Iterations actually entered, derived from events: with a data file core picks the number.
    pub iterations: u32,
    /// Every assertion in the run, counted as it arrives rather than folded over `items` on read.
    pub tests: TestTotals,
    /// Item keys in arrival order, so the runner's list needs no sorting.
    pub items: Vec<String>,
}

impl Run {
    fn new(run_id: &str, total: u32) -> Self {
        Self {
            run_id: run_id.to_owned(),
            total,
            done: false,
            cancelled: false,
            exit_code: None,
            warnings: Vec::new(),
            error: None,
            iterations: SINGLE_ITERATION,
            tests: NO_TESTS,
            items: Vec::new(),
        }
    }
}

/// The run is part of the key so pressing Send twice gives two items, and the iteration so a
/// collection run gives one per pass.
pub fn item_key_for(run_id: &str, node_id: &str, iteration: u32) -> String {
    format!("{run_id}{KEY_SEPARATOR}{node_id}#{iteration}")
}

/// Only `request-start` carries the iteration; a run executes one request at a time, so the open
/// item per run and node is exact.
fn open_key(run_id: &str, node_id: &str) -> String {
    format!("{run_id}{KEY_SEPARATOR}{node_id}")
}

fn saturating_u32(value: u64) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// Keeps the last `max` entries, as `slice(-max)` does.
fn keep_last<T>(list: &mut Vec<T>, max: usize) {
    if list.len() > max {
        list.drain(..list.len() - max);
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Runs {
    runs: HashMap<String, Run>,
    /// Arrival order, as a JS `Map` iterates; `request_index` finds a key's position.
    requests: Vec<(String, RequestRun)>,
    request_index: HashMap<String, usize>,
    /// `open_key(run, node)` to the item key currently receiving that request's events.
    open_items: HashMap<String, String>,
    pub console: Vec<Stamped<ConsoleLine>>,
    pub side_requests: Vec<Stamped<SideRequestRecord>>,
    /// Where each main call sits in the console's arrival order; the value is its item key.
    pub calls: Vec<Stamped<String>>,
    expanded_calls: HashSet<String>,
    /// The run the response pane is showing.
    pub active_run_id: Option<String>,
    /// The item within `active_run_id` the response pane is showing.
    pub active_item_key: Option<String>,
    next_seq: u64,
    /// Node id to the epoch ms of a Send click that has not reached `request-start` yet. Removed
    /// by whoever proves it spent or void, never by age.
    pending_sends: HashMap<String, f64>,
    /// Node ids among `pending_sends` sent from the editor, whose client or bidi stream stays
    /// open for Send message (plan 037, decision 13).
    interactive_sends: HashSet<String>,
    /// Runs started from `interactive_sends` whose stream the reader has not ended.
    open_streams: HashSet<String>,
}

impl Runs {
    pub fn apply(&mut self, event: &RunEvent, now: f64) {
        match event {
            RunEvent::RunStart { run_id, total } => {
                self.runs
                    .insert(run_id.clone(), Run::new(run_id, saturating_u32(*total)));
                self.active_run_id = Some(run_id.clone());
                self.active_item_key = None;
            }
            RunEvent::RequestStart {
                run_id,
                node_id,
                name,
                iteration,
            } => {
                let iteration = saturating_u32(*iteration);
                let key = item_key_for(run_id, node_id, iteration);
                // The click if there was one, now otherwise: a collection run's wait began when
                // it reached the request, not when anybody pressed anything.
                let clicked = self.pending_sends.remove(node_id);
                if self.interactive_sends.remove(node_id) {
                    self.open_streams.insert(run_id.clone());
                }
                let item = RequestRun {
                    run_id: run_id.clone(),
                    node_id: node_id.clone(),
                    name: name.clone(),
                    iteration,
                    status: RequestStatus::Running,
                    target: None,
                    sent: None,
                    head: None,
                    body: None,
                    stream: None,
                    kafka: None,
                    failure: None,
                    tests: Vec::new(),
                    exit_code: None,
                    return_code: None,
                    started_at: clicked.unwrap_or(now),
                    finished_at: None,
                };
                self.insert_request(key.clone(), item);
                if let Some(run) = self.runs.get_mut(run_id) {
                    run.iterations = run.iterations.max(iteration.saturating_add(SINGLE_ITERATION));
                    run.items.push(key.clone());
                }
                self.open_items.insert(open_key(run_id, node_id), key.clone());
                // A single-request run focuses itself, so sending shows the response unasked.
                if self.active_item_key.is_none() {
                    self.active_item_key = Some(key);
                }
            }
            RunEvent::Console { run_id, node_id, line } => {
                let entry = self.stamp(run_id, node_id, line.clone());
                self.console.push(entry);
                keep_last(&mut self.console, CONSOLE_MAX_LINES);
            }
            RunEvent::SideRequest {
                run_id,
                node_id,
                summary,
            } => {
                // Capped separately: a script that only calls `pm.sendRequest` logs nothing.
                let entry = self.stamp(run_id, node_id, summary.clone());
                self.side_requests.push(entry);
                keep_last(&mut self.side_requests, CONSOLE_MAX_LINES);
            }
            RunEvent::RunEnd { run_id, exit_code } => {
                if let Some(run) = self.runs.get_mut(run_id) {
                    run.exit_code = Some(*exit_code);
                }
            }
            _ => self.apply_to_item(event, now),
        }
    }

    /// The per-request events, which all need the same open-item lookup.
    fn apply_to_item(&mut self, event: &RunEvent, now: f64) {
        let Some(node_id) = event.node_id() else { return };
        let run_id = event.run_id();
        let Some(key) = self.open_items.get(&open_key(run_id, node_id)).cloned() else {
            return;
        };
        let Some(&position) = self.request_index.get(&key) else {
            return;
        };

        // `request-sent` is the one per-request event that mints a seq: at the start there is no
        // target to show, and at the end the row would sort below the logs it caused.
        if let RunEvent::RequestSent { .. } = event {
            let call = self.stamp(run_id, node_id, key.clone());
            self.calls.push(call);
            keep_last(&mut self.calls, CONSOLE_MAX_LINES);
        }
        let Some((_, item)) = self.requests.get_mut(position) else {
            return;
        };
        match event {
            RunEvent::RequestSent { target, sent, .. } => {
                item.target = Some(target.clone());
                item.sent = Some(sent.clone());
            }
            RunEvent::ResponseHead { head, streaming, .. } => {
                item.head = Some(head.clone());
                // Opened by the head, not the first frame: "connected, nothing yet" is the wait
                // the pane narrates.
                if *streaming && item.stream.is_none() {
                    item.stream = Some(empty_stream());
                }
            }
            RunEvent::ResponseFrames {
                frames,
                dropped,
                byte_length,
                ..
            } => {
                let stream = item.stream.get_or_insert_with(empty_stream);
                // Concatenate then trim: the window is over the stream, not the batch, and the
                // dropped frames existed so they count.
                stream.frames.extend(frames.iter().cloned());
                keep_last(&mut stream.frames, STREAM_MAX_FRAMES);
                stream.total += frames.len() as u64 + dropped;
                stream.byte_length = *byte_length;
            }
            RunEvent::StreamEnd {
                total,
                duration_ms,
                cut_short,
                ..
            } => {
                let stream = item.stream.get_or_insert_with(empty_stream);
                // Taken rather than accumulated: core counted every frame it dispatched.
                stream.total = *total;
                stream.open = false;
                stream.cut_short = cut_short.clone();
                // The head went out before the exchange had a duration; this is it, late.
                if let Some(head) = item.head.as_mut() {
                    let timings = &mut head.timings.0;
                    match timings.iter_mut().find(|(name, _)| name == DURATION_KEY) {
                        Some((_, value)) => *value = *duration_ms,
                        None => timings.push((DURATION_KEY.to_owned(), *duration_ms)),
                    }
                }
            }
            RunEvent::KafkaReadStart { handle, partitions, .. } => {
                item.kafka = Some(KafkaRead::started(handle.clone(), partitions));
            }
            RunEvent::KafkaMessages {
                messages,
                scanned,
                matched,
                partitions,
                ..
            } => {
                let read = item.kafka.get_or_insert_with(|| KafkaRead::started(None, &[]));
                read.batch(messages, *scanned, *matched, partitions);
            }
            RunEvent::KafkaReadEnd {
                reason,
                scanned,
                matched,
                ..
            } => {
                if let Some(read) = item.kafka.as_mut() {
                    read.end(reason, *scanned, *matched);
                }
            }
            RunEvent::ResponseBody { body, .. } => item.body = Some(body.clone()),
            RunEvent::ResponseFailure { failure, .. } => item.failure = Some(failure.clone()),
            RunEvent::Test { result, .. } => {
                item.tests.push(result.clone());
                if let Some(run) = self.runs.get_mut(run_id) {
                    run.tests = add_test(run.tests, result);
                }
            }
            RunEvent::RequestEnd {
                exit_code, return_code, ..
            } => {
                item.status = RequestStatus::Done;
                item.exit_code = Some(*exit_code);
                item.return_code = return_code.clone();
                item.finished_at = Some(now);
                // Nothing else can belong to it; a late event from an abandoned run lands nowhere.
                self.open_items.remove(&open_key(run_id, node_id));
            }
            _ => {}
        }
    }

    /// The engine's terminal signal, the only one carrying the run's own error. A run nothing has
    /// heard of is materialised rather than dropped, so its error still reaches the window.
    pub fn finish(
        &mut self,
        run_id: &str,
        warnings: &[String],
        cancelled: bool,
        error: Option<&EngineError>,
        now: f64,
    ) {
        let run = self
            .runs
            .entry(run_id.to_owned())
            .or_insert_with(|| Run::new(run_id, NO_REQUESTS));
        run.done = true;
        run.cancelled = cancelled;
        run.warnings = warnings.to_vec();
        run.error = error.cloned();
        self.open_streams.remove(run_id);
        let items = run.items.clone();
        // Nothing may be left spinning, nor its clock counting up; a cancelled stream never gets
        // its `stream-end`, so it is closed here.
        for key in items {
            let Some(&position) = self.request_index.get(&key) else {
                continue;
            };
            let Some((_, item)) = self.requests.get_mut(position) else {
                continue;
            };
            if item.status != RequestStatus::Running {
                continue;
            }
            item.status = RequestStatus::Done;
            item.finished_at = Some(now);
            if let Some(stream) = item.stream.as_mut() {
                stream.open = false;
            }
            if let Some(read) = item.kafka.as_mut() {
                read.open = false;
                // Like a stream's end, a stopped read's `kafka-read-end` never arrives.
                if cancelled && read.reason.is_none() {
                    read.reason = Some(CANCELLED_REASON.to_owned());
                }
            }
        }
    }

    /// The Send click, before anything has been asked of the engine.
    pub fn mark_send(&mut self, node_id: &str, at: f64) {
        self.pending_sends.insert(node_id.to_owned(), at);
    }

    /// The click came to nothing: the save failed, or the engine refused the run.
    pub fn drop_send(&mut self, node_id: &str) {
        self.pending_sends.remove(node_id);
        self.interactive_sends.remove(node_id);
    }

    /// A collection run is starting, so no click is owed to any request it enters.
    pub fn drop_all_sends(&mut self) {
        self.pending_sends.clear();
        self.interactive_sends.clear();
    }

    /// The pending send of `node_id` came from the editor and may keep its stream open.
    pub fn mark_interactive(&mut self, node_id: &str) {
        self.interactive_sends.insert(node_id.to_owned());
    }

    /// The run of `node_id` whose stream takes messages by hand: running, sent from the editor,
    /// and not ended by the reader. Whether the method streams its request is the caller's to say.
    pub fn open_stream_for(&self, node_id: &str) -> Option<&str> {
        self.running_for(node_id)
            .filter(|run| self.open_streams.contains(&run.run_id))
            .map(|run| run.run_id.as_str())
    }

    /// End streaming: the run goes on to its end, but takes no more messages.
    pub fn end_stream(&mut self, run_id: &str) {
        self.open_streams.remove(run_id);
    }

    /// A held SQL write ended after its run did, so its status changes in place (record 131).
    pub fn settle_status(&mut self, run_id: &str, status: &str) {
        for (_, request) in self.requests.iter_mut().filter(|(_, request)| request.run_id == run_id) {
            if let Some(head) = request.head.as_mut() {
                head.status = Status::Name(status.to_owned());
            }
        }
    }

    pub fn pending_send(&self, node_id: &str) -> Option<f64> {
        self.pending_sends.get(node_id).copied()
    }

    /// Shows `item_key` in the response pane, and its run with it.
    pub fn focus(&mut self, item_key: &str) {
        let run_id = match self.request(item_key) {
            Some(item) => item.run_id.clone(),
            None => item_key.split(KEY_SEPARATOR).next().unwrap_or_default().to_owned(),
        };
        self.active_run_id = Some(run_id);
        self.active_item_key = Some(item_key.to_owned());
    }

    /// Expansion lives here because the console's virtualizer unmounts off-screen rows.
    pub fn toggle_call(&mut self, item_key: &str) {
        if !self.expanded_calls.remove(item_key) {
            self.expanded_calls.insert(item_key.to_owned());
        }
    }

    pub fn is_expanded(&self, item_key: &str) -> bool {
        self.expanded_calls.contains(item_key)
    }

    /// All three streams and the expansion set: kept keys would reopen the next call's row.
    pub fn clear_console(&mut self) {
        self.console.clear();
        self.side_requests.clear();
        self.calls.clear();
        self.expanded_calls.clear();
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn request(&self, item_key: &str) -> Option<&RequestRun> {
        self.request_index
            .get(item_key)
            .and_then(|&position| self.requests.get(position))
            .map(|(_, item)| item)
    }

    /// Every request, in arrival order, with its item key.
    pub fn requests(&self) -> impl Iterator<Item = (&str, &RequestRun)> {
        self.requests.iter().map(|(key, item)| (key.as_str(), item))
    }

    pub fn run(&self, run_id: &str) -> Option<&Run> {
        self.runs.get(run_id)
    }

    /// `useFocusedRequest`: the item the response pane shows.
    pub fn focused_request(&self) -> Option<&RequestRun> {
        self.active_item_key.as_deref().and_then(|key| self.request(key))
    }

    /// `useActiveRun`.
    pub fn active_run(&self) -> Option<&Run> {
        self.active_run_id.as_deref().and_then(|id| self.run(id))
    }

    /// `useLatestRunFor`: the most recent run of a node, which a request tab's own pane shows.
    pub fn latest_for(&self, node_id: &str) -> Option<&RequestRun> {
        self.requests
            .iter()
            .rev()
            .map(|(_, item)| item)
            .find(|item| item.node_id == node_id)
    }

    /// The first running request for a node, as `App.tsx` finds it.
    pub fn running_for(&self, node_id: &str) -> Option<&RequestRun> {
        self.requests
            .iter()
            .map(|(_, item)| item)
            .find(|item| item.node_id == node_id && item.status == RequestStatus::Running)
    }

    pub fn is_running(&self, node_id: &str) -> bool {
        self.running_for(node_id).is_some()
    }

    pub fn console_rows(&self) -> Vec<ConsoleRow> {
        merge_console(&self.console, &self.side_requests, &self.calls)
    }

    /// What the status bar counts: lines and side requests, not calls.
    pub fn console_len(&self) -> usize {
        self.console.len() + self.side_requests.len()
    }

    fn stamp<T>(&mut self, run_id: &str, node_id: &str, value: T) -> Stamped<T> {
        let seq = self.next_seq;
        self.next_seq += 1;
        Stamped {
            run_id: run_id.to_owned(),
            node_id: node_id.to_owned(),
            seq,
            value,
        }
    }

    /// `Map.set`: a key already present keeps its position.
    fn insert_request(&mut self, key: String, item: RequestRun) {
        match self.request_index.get(&key) {
            Some(&position) => {
                if let Some(slot) = self.requests.get_mut(position) {
                    slot.1 = item;
                }
            }
            None => {
                self.request_index.insert(key.clone(), self.requests.len());
                self.requests.push((key, item));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::response::{test_totals, waited_ms};
    use protocol::run::{EXIT_OK, EXIT_TEST, EXIT_TRANSPORT};
    use protocol::{ConsoleLevel, EnginePush, FailureStage, ScriptLevel, ScriptOrigin, Status, TestStatus, Timings};

    const RUN_ID: &str = "run-1";
    const SECOND_RUN: &str = "run-2";
    const PING_ID: &str = "postman/collections/payment/Ping.request.yaml";
    const PROFILE_ID: &str = "postman/collections/admin/Profile.request.yaml";
    const ITERATED_TOTAL: u64 = 4;
    const ONE_REQUEST: u64 = 1;
    const FIRST_ITERATION: u32 = 0;
    const SECOND_ITERATION: u32 = 1;
    const ITERATION_COUNT: u32 = 2;
    const FIRST_ITERATION_COUNT: u32 = 1;
    const RUN_WARNING: &str = "no environment selected";
    const ASSERTION_COUNT: usize = 30;
    const CLICKED_AT: f64 = 1_700_000_000_000.0;
    /// The renderer clock at `request-start` when no click is pending.
    const NOW: f64 = 1_700_000_005_000.0;
    const WAITED_MS: f64 = 420.0;
    const EXCHANGE_MS: f64 = 55.0;
    const HEADERS_MS: f64 = 42.0;
    const DURATION_MS: f64 = 3850.0;
    const SOME_BYTES: u64 = 64;
    const NOTHING_DROPPED: u64 = 0;
    const AT: f64 = 1_704_103_367_149.0;

    fn origin() -> ScriptOrigin {
        ScriptOrigin {
            level: ScriptLevel::Request,
            label: "request".to_owned(),
        }
    }

    fn run_start(runs: &mut Runs, run_id: &str, total: u64) {
        runs.apply(
            &RunEvent::RunStart {
                run_id: run_id.to_owned(),
                total,
            },
            NOW,
        );
    }

    fn request_start(runs: &mut Runs, run_id: &str, node_id: &str, iteration: u32) {
        let event = RunEvent::RequestStart {
            run_id: run_id.to_owned(),
            node_id: node_id.to_owned(),
            name: node_id.to_owned(),
            iteration: u64::from(iteration),
        };
        runs.apply(&event, NOW);
    }

    /// `run-start` then `request-start` for one request, the shape every single-request case opens with.
    fn started(runs: &mut Runs, node_id: &str, iteration: u32) {
        run_start(runs, RUN_ID, ITERATED_TOTAL);
        request_start(runs, RUN_ID, node_id, iteration);
    }

    fn request_end(run_id: &str, node_id: &str, exit_code: ExitCode) -> RunEvent {
        RunEvent::RequestEnd {
            run_id: run_id.to_owned(),
            node_id: node_id.to_owned(),
            exit_code,
            return_code: None,
        }
    }

    fn test_result(name: &str, status: TestStatus) -> TestResult {
        TestResult {
            name: name.to_owned(),
            status,
            error: None,
            origin: origin(),
        }
    }

    fn test_event(node_id: &str, result: TestResult) -> RunEvent {
        RunEvent::Test {
            run_id: RUN_ID.to_owned(),
            node_id: node_id.to_owned(),
            result,
        }
    }

    fn sent(run_id: &str, node_id: &str) -> RunEvent {
        RunEvent::RequestSent {
            run_id: run_id.to_owned(),
            node_id: node_id.to_owned(),
            target: format!("POST https://api.example/{node_id}"),
            sent: SentRequest::Http {
                method: "POST".to_owned(),
                url: "https://api.example/".to_owned(),
                headers: Vec::new(),
                body: None,
            },
        }
    }

    fn grpc_sent() -> RunEvent {
        RunEvent::RequestSent {
            run_id: RUN_ID.to_owned(),
            node_id: PING_ID.to_owned(),
            target: "grpcs://localhost:443/test.echo.EchoService.Echo".to_owned(),
            sent: SentRequest::Grpc {
                method_path: "test.echo.EchoService.Echo".to_owned(),
                metadata: vec![("x-request-id".to_owned(), "abc".to_owned())],
                message: serde_json::json!({ "text": "hi" }),
            },
        }
    }

    fn logged(text: &str, node_id: &str) -> RunEvent {
        RunEvent::Console {
            run_id: RUN_ID.to_owned(),
            node_id: node_id.to_owned(),
            line: ConsoleLine {
                level: ConsoleLevel::Log,
                text: text.to_owned(),
                origin: origin(),
            },
        }
    }

    fn side_request() -> RunEvent {
        RunEvent::SideRequest {
            run_id: RUN_ID.to_owned(),
            node_id: PING_ID.to_owned(),
            summary: SideRequestRecord {
                method: "POST".to_owned(),
                url: "https://auth.example/token".to_owned(),
                status_code: 200,
                status_message: "OK".to_owned(),
                message: String::new(),
                ok: true,
                duration_ms: 12.0,
            },
        }
    }

    fn head(run_id: &str, node_id: &str, status: Status, timings: &[(&str, f64)], streaming: bool) -> RunEvent {
        head_with(run_id, node_id, status, Vec::new(), timings, streaming)
    }

    fn head_with(
        run_id: &str,
        node_id: &str,
        status: Status,
        headers: Vec<(String, String)>,
        timings: &[(&str, f64)],
        streaming: bool,
    ) -> RunEvent {
        RunEvent::ResponseHead {
            run_id: run_id.to_owned(),
            node_id: node_id.to_owned(),
            head: ResponseHead {
                status,
                headers,
                timings: Timings(
                    timings
                        .iter()
                        .map(|(name, value)| ((*name).to_owned(), *value))
                        .collect(),
                ),
            },
            streaming,
        }
    }

    fn failure(stage: FailureStage, message: &str, details: &[&str], trailers: &[(&str, &str)]) -> ResponseFailure {
        ResponseFailure {
            stage,
            message: message.to_owned(),
            details: details.iter().map(|detail| (*detail).to_owned()).collect(),
            trailers: trailers
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect(),
            location: None,
            suggestion: None,
        }
    }

    fn failure_event(failure: ResponseFailure) -> RunEvent {
        RunEvent::ResponseFailure {
            run_id: RUN_ID.to_owned(),
            node_id: PING_ID.to_owned(),
            failure,
        }
    }

    fn only_request(runs: &Runs) -> &RequestRun {
        let all: Vec<_> = runs.requests().collect();
        assert_eq!(all.len(), 1, "expected one request in the store");
        all[0].1
    }

    fn label_of(row: &ConsoleRow) -> String {
        match row {
            ConsoleRow::Line { line, .. } => line.text.clone(),
            ConsoleRow::SideRequest { summary, .. } => summary.url.clone(),
            ConsoleRow::Call { item_key, .. } => item_key.clone(),
        }
    }

    // ---- what the collection runner reads off a run (stores.test.ts) ----

    #[test]
    fn given_an_iterated_folder_run_when_events_arrive_then_items_and_iterations_follow_the_events() {
        let mut runs = Runs::default();
        run_start(&mut runs, RUN_ID, ITERATED_TOTAL);
        assert_eq!(runs.run(RUN_ID).map(|run| run.iterations), Some(FIRST_ITERATION_COUNT));

        for iteration in [FIRST_ITERATION, SECOND_ITERATION] {
            for node_id in [PING_ID, PROFILE_ID] {
                request_start(&mut runs, RUN_ID, node_id, iteration);
                runs.apply(&request_end(RUN_ID, node_id, EXIT_OK), NOW);
            }
        }

        let run = runs.run(RUN_ID).cloned();
        assert_eq!(
            run.as_ref().map(|run| run.items.clone()),
            Some(vec![
                item_key_for(RUN_ID, PING_ID, FIRST_ITERATION),
                item_key_for(RUN_ID, PROFILE_ID, FIRST_ITERATION),
                item_key_for(RUN_ID, PING_ID, SECOND_ITERATION),
                item_key_for(RUN_ID, PROFILE_ID, SECOND_ITERATION),
            ])
        );
        assert_eq!(run.map(|run| run.iterations), Some(ITERATION_COUNT));
        // The first item focuses itself, so a run shows a response without a click.
        assert_eq!(
            runs.active_item_key,
            Some(item_key_for(RUN_ID, PING_ID, FIRST_ITERATION))
        );
    }

    #[test]
    fn given_assertions_across_an_iteration_when_counted_then_the_run_holds_stable_totals() {
        let mut runs = Runs::default();
        started(&mut runs, PING_ID, FIRST_ITERATION);
        runs.apply(&test_event(PING_ID, test_result("first", TestStatus::Passed)), NOW);
        runs.apply(&test_event(PING_ID, test_result("second", TestStatus::Failed)), NOW);

        let tests = runs.run(RUN_ID).map(|run| run.tests);
        assert_eq!(
            tests,
            Some(TestTotals {
                passed: 1,
                failed: 1,
                skipped: 0,
                total: 2
            })
        );
        assert_eq!(runs.run(RUN_ID).map(|run| run.tests), tests);
    }

    #[test]
    fn given_two_items_in_a_run_when_one_receives_a_response_then_the_other_object_is_untouched() {
        let mut runs = Runs::default();
        started(&mut runs, PING_ID, FIRST_ITERATION);
        request_start(&mut runs, RUN_ID, PROFILE_ID, FIRST_ITERATION);

        let untouched_before = runs.request(&item_key_for(RUN_ID, PING_ID, FIRST_ITERATION)).cloned();
        runs.apply(&request_end(RUN_ID, PROFILE_ID, EXIT_TEST), NOW);

        assert_eq!(
            runs.request(&item_key_for(RUN_ID, PING_ID, FIRST_ITERATION)).cloned(),
            untouched_before
        );
        assert_eq!(
            runs.request(&item_key_for(RUN_ID, PROFILE_ID, FIRST_ITERATION))
                .and_then(|item| item.exit_code),
            Some(EXIT_TEST)
        );
    }

    #[test]
    fn given_a_run_that_died_mid_request_when_finished_then_nothing_is_left_running() {
        let mut runs = Runs::default();
        started(&mut runs, PING_ID, FIRST_ITERATION);

        let error = EngineError {
            message: "cancelled".to_owned(),
            details: Vec::new(),
            exit_code: 2,
        };
        runs.finish(RUN_ID, &[RUN_WARNING.to_owned()], true, Some(&error), NOW);

        let run = runs.run(RUN_ID).cloned();
        assert_eq!(run.as_ref().map(|run| run.done), Some(true));
        assert_eq!(run.as_ref().map(|run| run.cancelled), Some(true));
        assert_eq!(run.map(|run| run.warnings), Some(vec![RUN_WARNING.to_owned()]));
        assert_eq!(
            runs.request(&item_key_for(RUN_ID, PING_ID, FIRST_ITERATION))
                .map(|item| item.status),
            Some(RequestStatus::Done)
        );
    }

    #[test]
    fn given_a_run_that_never_started_when_finished_then_the_error_is_still_reported() {
        let mut runs = Runs::default();
        let error = EngineError {
            message: "\"payment/Freeze\" is ambiguous".to_owned(),
            details: vec!["a".to_owned(), "b".to_owned()],
            exit_code: 1,
        };

        runs.finish(RUN_ID, &[], false, Some(&error), NOW);

        let run = runs.run(RUN_ID).cloned();
        assert_eq!(run.as_ref().map(|run| run.done), Some(true));
        assert_eq!(run.as_ref().and_then(|run| run.error.clone()), Some(error));
        assert_eq!(run.map(|run| run.items), Some(Vec::new()));
    }

    // ---- what the console reads off a run (stores.test.ts) ----

    #[test]
    fn given_request_sent_event_when_applied_then_a_call_entry_is_appended() {
        let mut runs = Runs::default();
        started(&mut runs, PING_ID, FIRST_ITERATION);
        runs.apply(&sent(RUN_ID, PING_ID), NOW);

        let key = item_key_for(RUN_ID, PING_ID, FIRST_ITERATION);
        assert_eq!(
            runs.calls,
            vec![Stamped {
                run_id: RUN_ID.to_owned(),
                node_id: PING_ID.to_owned(),
                seq: 0,
                value: key.clone()
            }]
        );
        assert!(matches!(
            runs.request(&key).and_then(|item| item.sent.as_ref()),
            Some(SentRequest::Http { .. })
        ));
    }

    #[test]
    fn given_request_sent_event_when_applied_then_its_seq_interleaves_with_console_lines() {
        let mut runs = Runs::default();
        started(&mut runs, PING_ID, FIRST_ITERATION);
        runs.apply(&logged("pre-request", PING_ID), NOW);
        runs.apply(&sent(RUN_ID, PING_ID), NOW);
        runs.apply(&logged("post-response", PING_ID), NOW);

        // One counter, or the pre-request log would not sort above the call it belongs to.
        assert_eq!(
            runs.console.iter().map(|entry| entry.seq).collect::<Vec<_>>(),
            vec![0, 2]
        );
        assert_eq!(runs.calls.iter().map(|entry| entry.seq).collect::<Vec<_>>(), vec![1]);
    }

    #[test]
    fn given_more_calls_than_the_cap_when_applied_then_the_oldest_are_dropped() {
        let overflow = 5;
        let mut runs = Runs::default();
        run_start(&mut runs, RUN_ID, ITERATED_TOTAL);
        for index in 0..CONSOLE_MAX_LINES + overflow {
            let node_id = format!("{PING_ID}/{index}");
            request_start(&mut runs, RUN_ID, &node_id, FIRST_ITERATION);
            runs.apply(&sent(RUN_ID, &node_id), NOW);
        }

        // `calls` needs its own cap: a run that logs nothing would never trip the console's.
        assert_eq!(runs.calls.len(), CONSOLE_MAX_LINES);
        assert_eq!(runs.calls[0].node_id, format!("{PING_ID}/{overflow}"));
    }

    #[test]
    fn given_expanded_call_when_toggled_then_it_collapses() {
        let mut runs = Runs::default();
        started(&mut runs, PING_ID, FIRST_ITERATION);
        runs.apply(&sent(RUN_ID, PING_ID), NOW);
        let key = item_key_for(RUN_ID, PING_ID, FIRST_ITERATION);

        runs.toggle_call(&key);
        assert!(runs.is_expanded(&key));

        runs.toggle_call(&key);
        assert!(!runs.is_expanded(&key));
    }

    #[test]
    fn given_the_same_request_sent_twice_when_one_row_is_expanded_then_the_other_row_stays_shut() {
        let mut runs = Runs::default();
        started(&mut runs, PING_ID, FIRST_ITERATION);
        runs.apply(&sent(RUN_ID, PING_ID), NOW);
        run_start(&mut runs, SECOND_RUN, ITERATED_TOTAL);
        request_start(&mut runs, SECOND_RUN, PING_ID, FIRST_ITERATION);
        runs.apply(&sent(SECOND_RUN, PING_ID), NOW);

        let first = item_key_for(RUN_ID, PING_ID, FIRST_ITERATION);
        let second = item_key_for(SECOND_RUN, PING_ID, FIRST_ITERATION);
        assert_eq!(
            runs.calls.iter().map(|call| call.value.clone()).collect::<Vec<_>>(),
            vec![first.clone(), second.clone()]
        );

        runs.toggle_call(&second);
        assert!(!runs.is_expanded(&first));
        assert!(runs.is_expanded(&second));
    }

    #[test]
    fn given_the_same_request_sent_twice_when_the_second_responds_then_the_first_row_keeps_its_own() {
        let mut runs = Runs::default();
        started(&mut runs, PING_ID, FIRST_ITERATION);
        runs.apply(&sent(RUN_ID, PING_ID), NOW);
        runs.apply(&head(RUN_ID, PING_ID, Status::Code(200), &[], false), NOW);
        runs.apply(&request_end(RUN_ID, PING_ID, EXIT_OK), NOW);

        run_start(&mut runs, SECOND_RUN, ITERATED_TOTAL);
        request_start(&mut runs, SECOND_RUN, PING_ID, FIRST_ITERATION);
        runs.apply(&sent(SECOND_RUN, PING_ID), NOW);
        runs.apply(&head(SECOND_RUN, PING_ID, Status::Code(500), &[], false), NOW);

        let status = |run_id: &str| {
            runs.request(&item_key_for(run_id, PING_ID, FIRST_ITERATION))
                .and_then(|item| item.head.as_ref())
                .map(|head| head.status.clone())
        };
        assert_eq!(status(RUN_ID), Some(Status::Code(200)));
        assert_eq!(status(SECOND_RUN), Some(Status::Code(500)));
    }

    #[test]
    fn given_expanded_calls_and_logs_when_console_cleared_then_all_three_streams_are_empty() {
        let mut runs = Runs::default();
        started(&mut runs, PING_ID, FIRST_ITERATION);
        runs.apply(&logged("something", PING_ID), NOW);
        runs.apply(&sent(RUN_ID, PING_ID), NOW);
        runs.apply(&side_request(), NOW);
        runs.toggle_call(&item_key_for(RUN_ID, PING_ID, FIRST_ITERATION));

        runs.clear_console();

        assert!(runs.console.is_empty());
        assert!(runs.side_requests.is_empty());
        assert!(runs.calls.is_empty());
        assert!(!runs.is_expanded(&item_key_for(RUN_ID, PING_ID, FIRST_ITERATION)));
        assert_eq!(runs.console_len(), 0);
    }

    #[test]
    fn given_a_send_from_the_editor_when_its_run_starts_then_its_stream_is_open_until_ended() {
        let mut runs = Runs::default();
        runs.mark_send(PING_ID, CLICKED_AT);
        runs.mark_interactive(PING_ID);

        single(&mut runs);

        assert_eq!(runs.open_stream_for(PING_ID), Some(RUN_ID));
        runs.end_stream(RUN_ID);
        assert_eq!(runs.open_stream_for(PING_ID), None);
    }

    #[test]
    fn given_an_open_stream_when_its_run_finishes_then_it_is_no_longer_open() {
        let mut runs = Runs::default();
        runs.mark_send(PING_ID, CLICKED_AT);
        runs.mark_interactive(PING_ID);
        single(&mut runs);

        runs.finish(RUN_ID, &[], true, None, NOW);

        assert_eq!(runs.open_stream_for(PING_ID), None);
    }

    #[test]
    fn given_a_send_not_from_the_editor_when_its_run_starts_then_no_stream_is_open() {
        let mut runs = Runs::default();
        runs.mark_send(PING_ID, CLICKED_AT);

        single(&mut runs);

        assert_eq!(runs.open_stream_for(PING_ID), None);
    }

    #[test]
    fn given_an_editor_send_that_came_to_nothing_when_a_later_run_starts_then_no_stream_is_open() {
        let mut runs = Runs::default();
        runs.mark_send(PING_ID, CLICKED_AT);
        runs.mark_interactive(PING_ID);
        runs.drop_send(PING_ID);

        single(&mut runs);

        assert_eq!(runs.open_stream_for(PING_ID), None);
    }

    // ---- what the response pane reads off a run (response.test.ts) ----

    fn single(runs: &mut Runs) {
        run_start(runs, RUN_ID, ONE_REQUEST);
        request_start(runs, RUN_ID, PING_ID, SECOND_ITERATION);
    }

    #[test]
    fn given_test_events_for_one_request_when_applied_then_the_tests_list_grows_one_per_event() {
        let mut runs = Runs::default();
        single(&mut runs);

        for index in 0..ASSERTION_COUNT {
            let last = index == ASSERTION_COUNT - 1;
            let mut result = test_result(&format!("assertion {index}"), TestStatus::Passed);
            if last {
                result.status = TestStatus::Failed;
                result.error = Some("expected 1 to equal 2".to_owned());
            }
            runs.apply(&test_event(PING_ID, result), NOW);
            assert_eq!(only_request(&runs).tests.len(), index + 1);
        }

        let totals = test_totals(&only_request(&runs).tests);
        assert_eq!(totals.total, ASSERTION_COUNT);
        assert_eq!(totals.failed, 1);
        assert_eq!(only_request(&runs).status, RequestStatus::Running);
    }

    #[test]
    fn given_console_and_side_requests_when_merged_then_arrival_order_is_recovered() {
        let mut runs = Runs::default();
        single(&mut runs);
        runs.apply(&logged("before", PING_ID), NOW);
        runs.apply(&side_request(), NOW);
        runs.apply(&logged("after", PING_ID), NOW);

        let rows = runs.console_rows();

        assert_eq!(
            rows.iter().map(label_of).collect::<Vec<_>>(),
            vec!["before", "https://auth.example/token", "after"]
        );
        assert!(rows.windows(2).all(|pair| pair[0].seq() < pair[1].seq()));
        assert_eq!(runs.console_len(), 3);
    }

    #[test]
    fn given_logs_and_calls_and_side_requests_when_merged_then_rows_are_in_seq_order() {
        let mut runs = Runs::default();
        single(&mut runs);
        runs.apply(&logged("pre-request", PING_ID), NOW);
        runs.apply(&grpc_sent(), NOW);
        runs.apply(&side_request(), NOW);
        runs.apply(&logged("post-response", PING_ID), NOW);

        assert_eq!(
            runs.console_rows().iter().map(label_of).collect::<Vec<_>>(),
            vec![
                "pre-request".to_owned(),
                item_key_for(RUN_ID, PING_ID, SECOND_ITERATION),
                "https://auth.example/token".to_owned(),
                "post-response".to_owned(),
            ]
        );
    }

    #[test]
    fn given_only_calls_when_merged_then_every_call_is_a_row() {
        let mut runs = Runs::default();
        single(&mut runs);
        runs.apply(&grpc_sent(), NOW);

        let rows = runs.console_rows();

        assert_eq!(rows.len(), 1);
        assert!(matches!(rows[0], ConsoleRow::Call { .. }));
        // Calls are rows in the drawer but not lines in the status bar's count.
        assert_eq!(runs.console_len(), 0);
    }

    #[test]
    fn given_response_failure_event_when_applied_then_the_item_holds_it() {
        let mut runs = Runs::default();
        single(&mut runs);
        runs.apply(
            &head(
                RUN_ID,
                PING_ID,
                Status::Name("NOT_FOUND".to_owned()),
                &[(DURATION_KEY, 55.0)],
                false,
            ),
            NOW,
        );
        let refused = failure(
            FailureStage::Transport,
            "Not found app_id=100331.",
            &[],
            &[("x-handled-by", "test-server")],
        );
        runs.apply(&failure_event(refused.clone()), NOW);

        // The pane branches on `failure` first, so "no body" is never the last word.
        assert_eq!(only_request(&runs).body, None);
        assert_eq!(only_request(&runs).failure, Some(refused));
    }

    #[test]
    fn given_build_failure_event_when_applied_then_the_item_holds_the_stage_and_details() {
        let mut runs = Runs::default();
        single(&mut runs);
        // No `response-head`: nothing was sent, so there is no status to carry one.
        runs.apply(
            &failure_event(failure(
                FailureStage::Build,
                "no usable schema for acquiring_core.upay.v1.UserPayment.CreateOrder",
                &["schema.location resolved to /Users/Shared/postman-protos/acquiring-core/user_payment.proto"],
                &[],
            )),
            NOW,
        );

        let item = only_request(&runs);
        assert_eq!(item.head, None);
        assert_eq!(
            item.failure.as_ref().map(|failure| failure.stage),
            Some(FailureStage::Build)
        );
        assert_eq!(item.failure.as_ref().map(|failure| failure.details.len()), Some(1));
    }

    // ---- the clock in the response header (response.test.ts) ----

    #[test]
    fn given_a_click_before_the_run_exists_when_the_request_starts_then_the_clock_runs_from_the_click() {
        let mut runs = Runs::default();
        runs.mark_send(PING_ID, CLICKED_AT);
        single(&mut runs);

        assert_eq!(only_request(&runs).started_at, CLICKED_AT);
        assert_eq!(only_request(&runs).finished_at, None);
        // Spent, so a second run through the same node cannot claim it again.
        assert_eq!(runs.pending_send(PING_ID), None);
    }

    #[test]
    fn given_no_click_to_adopt_when_the_request_starts_then_the_clock_starts_where_the_event_did() {
        let mut runs = Runs::default();
        single(&mut runs);

        assert_eq!(only_request(&runs).started_at, NOW);
    }

    #[test]
    fn given_a_stale_click_when_a_collection_run_starts_then_it_is_not_lent_to_the_run() {
        let mut runs = Runs::default();
        runs.mark_send(PING_ID, CLICKED_AT);
        runs.drop_all_sends();
        single(&mut runs);

        assert!(only_request(&runs).started_at > CLICKED_AT);
    }

    #[test]
    fn given_a_failed_send_when_the_click_is_dropped_then_nothing_is_left_to_adopt() {
        let mut runs = Runs::default();
        runs.mark_send(PING_ID, CLICKED_AT);
        assert_eq!(runs.pending_send(PING_ID), Some(CLICKED_AT));

        runs.drop_send(PING_ID);

        assert_eq!(runs.pending_send(PING_ID), None);
    }

    #[test]
    fn given_a_request_that_ended_when_the_wait_is_read_then_it_spans_the_click_to_the_end() {
        let mut runs = Runs::default();
        runs.mark_send(PING_ID, NOW - WAITED_MS);
        single(&mut runs);
        runs.apply(
            &head(
                RUN_ID,
                PING_ID,
                Status::Code(200),
                &[(DURATION_KEY, EXCHANGE_MS)],
                false,
            ),
            NOW,
        );
        runs.apply(&request_end(RUN_ID, PING_ID, EXIT_OK), NOW);

        let item = only_request(&runs);
        assert_eq!(item.status, RequestStatus::Done);
        let waited = waited_ms(item.started_at, item.finished_at);
        // The wait covers the exchange and everything either side of it, so it can only be longer.
        assert!(waited.is_some_and(|waited| waited >= WAITED_MS));
        assert!(waited.is_some_and(|waited| waited > EXCHANGE_MS));
    }

    #[test]
    fn given_a_run_cancelled_in_flight_when_finished_then_every_clock_stops() {
        let mut runs = Runs::default();
        single(&mut runs);
        assert_eq!(only_request(&runs).finished_at, None);

        runs.finish(RUN_ID, &[], true, None, NOW + WAITED_MS);

        assert_eq!(only_request(&runs).finished_at, Some(NOW + WAITED_MS));
        assert_eq!(only_request(&runs).status, RequestStatus::Done);
    }

    // ---- what the window keeps of a stream (stream.test.ts) ----

    fn frame(seq: u64, data: &str) -> SseFrame {
        SseFrame {
            seq,
            at: AT,
            event: String::new(),
            data: data.to_owned(),
            id: String::new(),
        }
    }

    fn frames(list: Vec<SseFrame>, byte_length: u64, dropped: u64) -> RunEvent {
        RunEvent::ResponseFrames {
            run_id: RUN_ID.to_owned(),
            node_id: PING_ID.to_owned(),
            frames: list,
            dropped,
            byte_length,
        }
    }

    fn stream_end(total: u64, cut_short: Option<&str>) -> RunEvent {
        RunEvent::StreamEnd {
            run_id: RUN_ID.to_owned(),
            node_id: PING_ID.to_owned(),
            total,
            duration_ms: DURATION_MS,
            cut_short: cut_short.map(str::to_owned),
        }
    }

    fn content_type(value: &str) -> Vec<(String, String)> {
        vec![("content-type".to_owned(), value.to_owned())]
    }

    /// Drives the store to the point a stream has opened, which is a head and nothing else.
    fn open_stream() -> Runs {
        let mut runs = Runs::default();
        single(&mut runs);
        let streaming = head_with(
            RUN_ID,
            PING_ID,
            Status::Code(200),
            content_type("text/event-stream"),
            &[("headersMs", HEADERS_MS)],
            true,
        );
        runs.apply(&streaming, NOW);
        runs
    }

    fn current_stream(runs: &Runs) -> &RequestRun {
        let item = runs.request(&item_key_for(RUN_ID, PING_ID, SECOND_ITERATION));
        assert!(item.is_some(), "the request is not in the store");
        only_request(runs)
    }

    fn open_grpc_stream() -> Runs {
        let mut runs = Runs::default();
        single(&mut runs);
        runs.apply(&grpc_sent(), NOW);
        let streaming = head(
            RUN_ID,
            PING_ID,
            Status::Name("OK".to_owned()),
            &[("headersMs", HEADERS_MS)],
            true,
        );
        runs.apply(&streaming, NOW);
        runs
    }

    #[test]
    fn given_an_open_grpc_stream_then_it_shows_no_status_until_its_trailers() {
        let mut runs = open_grpc_stream();
        runs.apply(&frames(vec![frame(1, "one")], SOME_BYTES, NOTHING_DROPPED), NOW);

        assert_eq!(current_stream(&runs).settled_status(), None);

        runs.apply(&stream_end(1, None), NOW);

        assert_eq!(
            current_stream(&runs).settled_status(),
            Some(&Status::Name("OK".to_owned()))
        );
    }

    #[test]
    fn given_a_grpc_stream_that_failed_then_the_failing_status_shows_once_it_ends() {
        let mut runs = open_grpc_stream();
        let failed = head(RUN_ID, PING_ID, Status::Name("INTERNAL".to_owned()), &[], true);
        runs.apply(&failed, NOW);

        assert_eq!(current_stream(&runs).settled_status(), None);

        runs.apply(&stream_end(0, Some("boom")), NOW);

        assert_eq!(
            current_stream(&runs).settled_status(),
            Some(&Status::Name("INTERNAL".to_owned()))
        );
    }

    #[test]
    fn given_a_held_write_when_it_is_settled_then_its_status_changes_in_place() {
        let mut runs = Runs::default();
        single(&mut runs);
        runs.apply(&head(RUN_ID, PING_ID, Status::Name("OPEN".to_owned()), &[], false), NOW);

        runs.settle_status(RUN_ID, "COMMITTED");

        assert_eq!(
            only_request(&runs).settled_status(),
            Some(&Status::Name("COMMITTED".to_owned()))
        );
    }

    #[test]
    fn given_an_open_http_stream_then_its_status_shows_from_the_head() {
        let runs = open_stream();

        assert_eq!(current_stream(&runs).settled_status(), Some(&Status::Code(200)));
    }

    #[test]
    fn given_frames_when_applied_then_they_land_newest_last_with_a_total() {
        let mut runs = open_stream();
        runs.apply(
            &frames(vec![frame(1, "one"), frame(2, "two")], SOME_BYTES, NOTHING_DROPPED),
            NOW,
        );

        let stream = current_stream(&runs).stream.clone();
        assert_eq!(
            stream
                .as_ref()
                .map(|s| s.frames.iter().map(|f| f.data.clone()).collect::<Vec<_>>()),
            Some(vec!["one".to_owned(), "two".to_owned()])
        );
        assert_eq!(stream.as_ref().map(|s| s.total), Some(2));
        assert_eq!(stream.as_ref().map(|s| s.byte_length), Some(SOME_BYTES));
        assert_eq!(stream.map(|s| s.open), Some(true));
    }

    #[test]
    fn given_a_head_alone_when_no_frame_has_arrived_then_the_stream_is_known_and_empty() {
        let runs = open_stream();

        let stream = current_stream(&runs).stream.clone();
        assert!(stream.is_some());
        assert_eq!(stream.as_ref().map(|s| s.frames.len()), Some(0));
        assert_eq!(stream.map(|s| s.open), Some(true));
    }

    #[test]
    fn given_a_head_that_does_not_stream_when_the_type_says_otherwise_then_no_stream_is_opened() {
        let mut runs = Runs::default();
        single(&mut runs);
        // Core declines to read a compressed event-stream live; the window follows what core did.
        let mut headers = content_type("text/event-stream");
        headers.push(("content-encoding".to_owned(), "gzip".to_owned()));
        runs.apply(
            &head_with(
                RUN_ID,
                PING_ID,
                Status::Code(200),
                headers,
                &[(DURATION_KEY, DURATION_MS)],
                false,
            ),
            NOW,
        );

        assert_eq!(current_stream(&runs).stream, None);
    }

    #[test]
    fn given_more_frames_than_the_window_when_applied_then_the_oldest_are_dropped_and_the_total_is_not() {
        let mut runs = open_stream();
        let overflow = STREAM_MAX_FRAMES + 250;
        let many = (1..=overflow)
            .map(|index| frame(index as u64, &format!("frame {index}")))
            .collect();
        runs.apply(&frames(many, SOME_BYTES, NOTHING_DROPPED), NOW);

        let stream = current_stream(&runs).stream.clone();
        assert_eq!(stream.as_ref().map(|s| s.frames.len()), Some(STREAM_MAX_FRAMES));
        assert_eq!(stream.as_ref().map(|s| s.total), Some(overflow as u64));
        // The end of the stream is what a reader is watching, so that is the end kept.
        assert_eq!(
            stream.and_then(|s| s.frames.last().map(|f| f.data.clone())),
            Some(format!("frame {overflow}"))
        );
    }

    #[test]
    fn given_the_engine_dropped_frames_when_applied_then_the_total_counts_them_anyway() {
        let mut runs = open_stream();
        runs.apply(&frames(vec![frame(9, "ninth")], SOME_BYTES, 8), NOW);

        let stream = current_stream(&runs).stream.clone();
        assert_eq!(stream.as_ref().map(|s| s.frames.len()), Some(1));
        assert_eq!(stream.map(|s| s.total), Some(9));
    }

    #[test]
    fn given_a_stream_end_when_applied_then_the_head_gains_its_duration_and_keeps_its_headers_ms() {
        let mut runs = open_stream();
        runs.apply(&frames(vec![frame(1, "one")], SOME_BYTES, NOTHING_DROPPED), NOW);
        runs.apply(&stream_end(400, None), NOW);

        let item = current_stream(&runs);
        assert_eq!(item.stream.as_ref().map(|s| s.open), Some(false));
        assert_eq!(item.stream.as_ref().map(|s| s.total), Some(400));
        assert_eq!(item.stream.as_ref().and_then(|s| s.cut_short.clone()), None);
        assert_eq!(
            item.head.as_ref().map(|head| head.timings.clone()),
            Some(Timings(vec![
                ("headersMs".to_owned(), HEADERS_MS),
                (DURATION_KEY.to_owned(), DURATION_MS)
            ]))
        );
    }

    #[test]
    fn given_a_stream_cut_short_when_it_ends_then_the_reason_is_kept() {
        let mut runs = open_stream();
        runs.apply(&stream_end(0, Some("the request was cancelled")), NOW);

        assert_eq!(
            current_stream(&runs).stream.as_ref().and_then(|s| s.cut_short.clone()),
            Some("the request was cancelled".to_owned())
        );
    }

    #[test]
    fn given_a_cancelled_run_when_it_finishes_then_an_open_stream_is_closed_anyway() {
        let mut runs = open_stream();
        runs.apply(&frames(vec![frame(1, "one")], SOME_BYTES, NOTHING_DROPPED), NOW);
        runs.finish(RUN_ID, &[], true, None, NOW);

        let item = current_stream(&runs);
        assert_eq!(item.stream.as_ref().map(|s| s.open), Some(false));
        assert_eq!(item.status, RequestStatus::Done);
    }

    #[test]
    fn given_a_running_read_when_its_run_is_cancelled_then_it_reads_as_stopped() {
        let mut runs = Runs::default();
        single(&mut runs);
        runs.apply(
            &RunEvent::KafkaReadStart {
                run_id: RUN_ID.to_owned(),
                node_id: PING_ID.to_owned(),
                handle: Some("kafka-read-1".to_owned()),
                partitions: Vec::new(),
            },
            NOW,
        );
        runs.finish(RUN_ID, &[], true, None, NOW);

        let read = runs.latest_for(PING_ID).and_then(|run| run.kafka.as_ref());
        assert_eq!(read.map(|read| read.open), Some(false));
        assert_eq!(read.and_then(|read| read.reason.as_deref()), Some(CANCELLED_REASON));
    }

    #[test]
    fn given_a_non_streamed_response_when_it_completes_then_there_is_no_stream() {
        let mut runs = Runs::default();
        single(&mut runs);
        let plain = head_with(
            RUN_ID,
            PING_ID,
            Status::Code(200),
            content_type("application/json"),
            &[(DURATION_KEY, DURATION_MS)],
            false,
        );
        runs.apply(&plain, NOW);
        runs.apply(&request_end(RUN_ID, PING_ID, EXIT_OK), NOW);

        assert_eq!(current_stream(&runs).stream, None);
    }

    // ---- beyond the TypeScript suites ----

    #[test]
    fn given_two_runs_of_one_node_when_asked_then_the_latest_and_the_running_one_are_found() {
        let mut runs = Runs::default();
        started(&mut runs, PING_ID, FIRST_ITERATION);
        runs.apply(&request_end(RUN_ID, PING_ID, EXIT_OK), NOW);
        assert!(!runs.is_running(PING_ID));

        run_start(&mut runs, SECOND_RUN, ONE_REQUEST);
        request_start(&mut runs, SECOND_RUN, PING_ID, FIRST_ITERATION);

        assert_eq!(
            runs.latest_for(PING_ID).map(|item| item.run_id.as_str()),
            Some(SECOND_RUN)
        );
        assert_eq!(
            runs.running_for(PING_ID).map(|item| item.run_id.as_str()),
            Some(SECOND_RUN)
        );
        assert!(runs.is_running(PING_ID));
        assert!(!runs.is_running(PROFILE_ID));
        assert_eq!(runs.latest_for(PROFILE_ID), None);
    }

    #[test]
    fn given_an_item_key_when_focused_then_its_run_becomes_active() {
        let mut runs = Runs::default();
        started(&mut runs, PING_ID, FIRST_ITERATION);
        run_start(&mut runs, SECOND_RUN, ONE_REQUEST);
        assert_eq!(runs.active_run_id.as_deref(), Some(SECOND_RUN));

        let key = item_key_for(RUN_ID, PING_ID, FIRST_ITERATION);
        runs.focus(&key);

        assert_eq!(runs.active_run_id.as_deref(), Some(RUN_ID));
        assert_eq!(runs.active_item_key.as_deref(), Some(key.as_str()));
        assert_eq!(runs.focused_request().map(|item| item.node_id.as_str()), Some(PING_ID));
        assert_eq!(runs.active_run().map(|run| run.run_id.as_str()), Some(RUN_ID));
    }

    #[test]
    fn given_an_event_after_request_end_when_applied_then_it_lands_nowhere() {
        let mut runs = Runs::default();
        started(&mut runs, PING_ID, FIRST_ITERATION);
        runs.apply(&request_end(RUN_ID, PING_ID, EXIT_OK), NOW);
        let before = runs.clone();

        runs.apply(&test_event(PING_ID, test_result("late", TestStatus::Passed)), NOW);

        assert_eq!(runs, before);
    }

    #[test]
    fn given_the_recorded_engine_pushes_when_replayed_then_every_run_reads_as_it_happened() {
        const FIXTURE: &str = include_str!("../../../../crates/preman-protocol/fixtures/run-events.jsonl");
        let mut runs = Runs::default();
        for line in FIXTURE.lines().filter(|line| !line.trim().is_empty()) {
            match serde_json::from_str::<EnginePush>(line) {
                Ok(EnginePush::RunEvent { event }) => runs.apply(&event, NOW),
                Ok(EnginePush::RunDone {
                    run_id,
                    warnings,
                    cancelled,
                    error,
                }) => {
                    runs.finish(&run_id, &warnings, cancelled, error.as_ref(), NOW);
                }
                Ok(_) => {}
                Err(error) => panic!("unparsable push {line}: {error}"),
            }
        }

        let login = runs.latest_for("postman/collections/admin/Login.request.yaml");
        assert_eq!(
            login
                .and_then(|item| item.head.as_ref())
                .map(|head| head.status.clone()),
            Some(Status::Code(200))
        );
        assert_eq!(login.map(|item| item.tests.len()), Some(2));
        assert_eq!(login.and_then(|item| item.exit_code), Some(EXIT_OK));
        assert!(
            runs.run("run-http")
                .is_some_and(|run| run.done && run.total == 9 && run.tests.total > 0)
        );

        let echo = runs.latest_for("postman/collections/payment/Echo.request.yaml");
        assert_eq!(
            echo.and_then(|item| item.failure.as_ref()).map(|failure| failure.stage),
            Some(FailureStage::Transport)
        );
        assert_eq!(echo.and_then(|item| item.exit_code), Some(EXIT_TRANSPORT));
        assert_eq!(runs.run("run-grpc").and_then(|run| run.exit_code), Some(EXIT_TRANSPORT));

        let stream = runs
            .latest_for("postman/collections/admin/Stream.request.yaml")
            .and_then(|item| item.stream.clone());
        assert_eq!(
            stream.as_ref().map(|s| (s.frames.len(), s.total, s.open)),
            Some((3, 3, false))
        );

        let build = runs.run("run-build");
        assert_eq!(
            build.and_then(|run| run.error.as_ref()).map(|error| error.exit_code),
            Some(1)
        );
        let none = runs.run("run-none");
        assert!(none.is_some_and(|run| run.done && run.items.is_empty() && run.error.is_some()));
        assert!(runs.requests().all(|(_, item)| item.status == RequestStatus::Done));
    }
}
