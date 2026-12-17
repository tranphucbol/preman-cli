//! The runs an agent started, collected from the engine's pushes until the run is done (record
//! 092). The window keeps receiving the same pushes, so an agent's run shows in it as any other.
//!
//! The engine host answers `run` with the run's id from the run's own thread, which may already
//! be pushing events: a fast run's first events, or all of them, can arrive before the id does.
//! While an agent's run is waiting for its id, events for runs nobody claimed are kept, and the
//! claim takes the ones that turn out to be its own.

use std::collections::VecDeque;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use protocol::flow::{FlowEnvelope, FlowEvent, StopReason};
use protocol::{EngineError, EnginePush, RunEvent};
use serde_json::{Map, Value, json};

/// The finished runs kept for `wait_run` to read again; older ones are forgotten.
const KEPT_RUNS: usize = 32;
/// Events kept per run. A long stream of SSE frames is cut here rather than filling memory.
const KEPT_EVENTS: usize = 10_000;
/// Events kept for runs not yet claimed, while a claim is outstanding.
const KEPT_STRAYS: usize = 4_096;
/// How much of a body an answer carries. An agent reads the rest with `read_body`, which keeps a
/// large response out of its context unless it asks.
pub const BODY_TEXT_BYTES: usize = 32 * 1024;

#[derive(Default)]
pub struct Collector {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    pending: usize,
    strays: Vec<(String, EnginePush)>,
    runs: VecDeque<Collected>,
}

/// One run as far as it has got.
#[derive(Debug, Clone)]
pub struct Collected {
    pub root: String,
    pub run_id: String,
    pub events: Vec<RunEvent>,
    /// A flow run's events (record 105); empty for a request run.
    pub flow: Vec<FlowEnvelope>,
    pub dropped: usize,
    pub done: Option<Done>,
}

#[derive(Debug, Clone)]
pub struct Done {
    pub warnings: Vec<String>,
    pub cancelled: bool,
    pub error: Option<EngineError>,
}

/// Held while a run's id is on its way; strays are kept only while one is held.
pub struct Pending<'a>(&'a Collector);

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        let mut state = self.0.lock();
        state.pending -= 1;
        if state.pending == 0 {
            state.strays.clear();
        }
    }
}

impl Collector {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Call before asking the engine to run, and keep the guard until [`Self::claim`].
    pub fn begin(&self) -> Pending<'_> {
        self.lock().pending += 1;
        Pending(self)
    }

    /// The run `run_id` on `root` is an agent's: collect it, starting with what already arrived.
    pub fn claim(&self, root: &str, run_id: &str) {
        let mut state = self.lock();
        let mut run = Collected {
            root: root.to_owned(),
            run_id: run_id.to_owned(),
            events: Vec::new(),
            flow: Vec::new(),
            dropped: 0,
            done: None,
        };
        let strays = std::mem::take(&mut state.strays);
        for (from, push) in strays {
            if from == root && push_run_id(&push) == Some(run_id) {
                run.take(push);
            } else {
                state.strays.push((from, push));
            }
        }
        if state.runs.len() == KEPT_RUNS {
            state.runs.pop_front();
        }
        state.runs.push_back(run);
        drop(state);
        self.changed.notify_all();
    }

    /// Every push from every engine host passes here; only run pushes are looked at.
    pub fn observe(&self, root: &str, push: &EnginePush) {
        let Some(run_id) = push_run_id(push) else {
            return;
        };
        let mut state = self.lock();
        if let Some(run) = state
            .runs
            .iter_mut()
            .find(|run| run.root == root && run.run_id == run_id)
        {
            run.take(push.clone());
        } else if state.pending > 0 && state.strays.len() < KEPT_STRAYS {
            state.strays.push((root.to_owned(), push.clone()));
        } else {
            return;
        }
        drop(state);
        self.changed.notify_all();
    }

    /// The run once it is done, or as far as it got when `timeout` passes. `None` when no agent
    /// started a run by that id, or it was forgotten.
    pub fn wait(&self, root: &str, run_id: &str, timeout: Duration) -> Option<Collected> {
        let deadline = Instant::now() + timeout;
        let mut state = self.lock();
        loop {
            let run = state.runs.iter().find(|run| run.root == root && run.run_id == run_id)?;
            let left = deadline.saturating_duration_since(Instant::now());
            if run.done.is_some() || left.is_zero() {
                return Some(run.clone());
            }
            state = self
                .changed
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

impl Collected {
    fn take(&mut self, push: EnginePush) {
        match push {
            EnginePush::RunEvent { event } if self.events.len() < KEPT_EVENTS => self.events.push(event),
            EnginePush::RunEvent { .. } => self.dropped += 1,
            EnginePush::RunDone {
                warnings,
                cancelled,
                error,
                ..
            } => {
                self.done = Some(Done {
                    warnings,
                    cancelled,
                    error,
                });
            }
            EnginePush::FlowEvent { events } => {
                for envelope in events {
                    if self.flow.len() < KEPT_EVENTS {
                        self.flow.push(envelope);
                    } else {
                        self.dropped += 1;
                    }
                }
            }
            EnginePush::FlowDone { error, .. } => {
                let cancelled = self.flow.iter().any(|envelope| {
                    matches!(
                        envelope.event,
                        FlowEvent::RunEnd {
                            stop: StopReason::Cancelled { .. },
                            ..
                        }
                    )
                });
                self.done = Some(Done {
                    warnings: Vec::new(),
                    cancelled,
                    error,
                });
            }
            _ => {}
        }
    }

    /// What an agent reads: one entry per request sent, in order, and how the run ended. Bodies
    /// are cut to [`BODY_TEXT_BYTES`]; the handle reads the rest.
    pub fn summary(&self) -> Value {
        self.summary_titled(&super::flows::Titles::new())
    }

    /// The flow run's file, `postman/flows/<name>.flow`, when this is a flow run.
    pub fn flow_file(&self) -> Option<&str> {
        self.flow.iter().find_map(|envelope| match &envelope.event {
            FlowEvent::RunStart { file, .. } => Some(file.as_str()),
            _ => None,
        })
    }

    /// [`Self::summary`], a flow run's nodes named by `titles`.
    pub fn summary_titled(&self, titles: &super::flows::Titles) -> Value {
        if !self.flow.is_empty() {
            let mut summary = super::flows::summary(&self.flow, &[], titles);
            summary["done"] = json!(self.done.is_some());
            if let Some(error) = self.done.as_ref().and_then(|done| done.error.as_ref()) {
                summary["error"] = json!(error);
            }
            if self.dropped > 0 {
                summary["droppedEvents"] = json!(self.dropped);
            }
            return summary;
        }
        let mut requests: Vec<Map<String, Value>> = Vec::new();
        let mut exit_code = None;
        for event in &self.events {
            if let RunEvent::RequestStart {
                node_id,
                name,
                iteration,
                ..
            } = event
            {
                let mut entry = Map::new();
                entry.insert("request".into(), json!(node_id));
                entry.insert("name".into(), json!(name));
                entry.insert("iteration".into(), json!(iteration));
                requests.push(entry);
                continue;
            }
            if let RunEvent::RunEnd { exit_code: code, .. } = event {
                exit_code = Some(*code);
                continue;
            }
            let Some(entry) = requests.last_mut() else {
                continue;
            };
            describe(entry, event);
        }
        let mut summary = Map::new();
        summary.insert("runId".into(), json!(self.run_id));
        summary.insert("done".into(), json!(self.done.is_some()));
        if let Some(code) = exit_code {
            summary.insert("exitCode".into(), json!(code));
        }
        if let Some(done) = &self.done {
            if done.cancelled {
                summary.insert("cancelled".into(), json!(true));
            }
            if !done.warnings.is_empty() {
                summary.insert("warnings".into(), json!(done.warnings));
            }
            if let Some(error) = &done.error {
                summary.insert("error".into(), json!(error));
            }
        }
        if self.dropped > 0 {
            summary.insert("droppedEvents".into(), json!(self.dropped));
        }
        summary.insert(
            "requests".into(),
            Value::Array(requests.into_iter().map(Value::Object).collect()),
        );
        Value::Object(summary)
    }
}

fn describe(entry: &mut Map<String, Value>, event: &RunEvent) {
    match event {
        RunEvent::RequestSent { sent, .. } => {
            entry.insert("sent".into(), json!(sent));
        }
        RunEvent::ResponseHead { head, .. } => {
            entry.insert("status".into(), json!(head.status));
            entry.insert("headers".into(), json!(head.headers));
            entry.insert("timings".into(), json!(head.timings));
        }
        RunEvent::ResponseBody { body, .. } => {
            let (text, cut) = clip(&body.preview, BODY_TEXT_BYTES);
            let mut value = json!({
                "handle": body.handle,
                "byteLength": body.byte_length,
                "contentType": body.content_type,
                "text": text,
            });
            if cut || body.truncated {
                value["truncated"] = json!(true);
            }
            entry.insert("body".into(), value);
        }
        RunEvent::ResponseFrames { frames, dropped, .. } => {
            let list = entry.entry("frames").or_insert_with(|| Value::Array(Vec::new()));
            if let Value::Array(list) = list {
                list.extend(frames.iter().map(|frame| json!(frame)));
            }
            if *dropped > 0 {
                entry.insert("droppedFrames".into(), json!(dropped));
            }
        }
        // The kept records come whole in the response body; a batch only moves the counts.
        RunEvent::KafkaMessages { scanned, matched, .. } => {
            entry.insert("read".into(), json!({ "scanned": scanned, "matched": matched }));
        }
        RunEvent::KafkaReadEnd {
            reason,
            scanned,
            matched,
            ..
        } => {
            entry.insert(
                "read".into(),
                json!({ "scanned": scanned, "matched": matched, "stopped": reason }),
            );
        }
        RunEvent::KafkaReadStart { .. } => {}
        RunEvent::StreamEnd { cut_short, .. } => {
            if let Some(reason) = cut_short {
                entry.insert("cutShort".into(), json!(reason));
            }
        }
        RunEvent::ResponseFailure { failure, .. } => {
            entry.insert("failure".into(), json!(failure));
        }
        RunEvent::Console { line, .. } => push(entry, "console", json!(line)),
        RunEvent::Test { result, .. } => push(entry, "tests", json!(result)),
        RunEvent::SideRequest { summary, .. } => push(entry, "sideRequests", json!(summary)),
        RunEvent::RequestEnd {
            exit_code, return_code, ..
        } => {
            entry.insert("exitCode".into(), json!(exit_code));
            if let Some(code) = return_code {
                entry.insert("returnCode".into(), json!(code));
            }
        }
        RunEvent::RunStart { .. } | RunEvent::RequestStart { .. } | RunEvent::RunEnd { .. } => {}
    }
}

fn push(entry: &mut Map<String, Value>, key: &str, value: Value) {
    if let Value::Array(list) = entry.entry(key).or_insert_with(|| Value::Array(Vec::new())) {
        list.push(value);
    }
}

/// `text` cut to at most `limit` bytes on a character boundary, and whether it was cut.
pub(super) fn clip(text: &str, limit: usize) -> (&str, bool) {
    if text.len() <= limit {
        return (text, false);
    }
    let mut end = limit;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (&text[..end], true)
}

fn push_run_id(push: &EnginePush) -> Option<&str> {
    match push {
        EnginePush::RunEvent { event } => Some(event.run_id()),
        EnginePush::RunDone { run_id, .. } | EnginePush::FlowDone { run_id, .. } => Some(run_id),
        EnginePush::FlowEvent { events } => events.first().map(|envelope| envelope.run_id.as_str()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start(run_id: &str) -> EnginePush {
        EnginePush::RunEvent {
            event: RunEvent::RunStart {
                run_id: run_id.to_owned(),
                total: 1,
            },
        }
    }

    fn done(run_id: &str) -> EnginePush {
        EnginePush::RunDone {
            run_id: run_id.to_owned(),
            warnings: Vec::new(),
            cancelled: false,
            error: None,
        }
    }

    #[test]
    fn given_events_before_the_claim_when_claimed_then_the_run_has_them() {
        let collector = Collector::default();
        let pending = collector.begin();
        collector.observe("/ws", &start("r1"));
        collector.observe("/ws", &start("r2"));
        collector.observe("/ws", &done("r1"));
        collector.claim("/ws", "r1");
        drop(pending);

        let run = collector.wait("/ws", "r1", Duration::ZERO).unwrap();
        assert_eq!(run.events.len(), 1);
        assert!(run.done.is_some());
    }

    #[test]
    fn given_no_claim_outstanding_when_a_run_pushes_then_it_is_not_kept() {
        let collector = Collector::default();
        collector.observe("/ws", &start("r1"));
        let _pending = collector.begin();
        collector.claim("/ws", "r1");

        let run = collector.wait("/ws", "r1", Duration::ZERO).unwrap();
        assert!(run.events.is_empty());
    }

    #[test]
    fn given_the_same_run_id_on_another_root_when_observed_then_it_is_not_taken() {
        let collector = Collector::default();
        let pending = collector.begin();
        collector.claim("/ws", "r1");
        drop(pending);
        collector.observe("/other", &done("r1"));

        let run = collector.wait("/ws", "r1", Duration::ZERO).unwrap();
        assert!(run.done.is_none());
    }

    #[test]
    fn given_a_run_finishing_later_when_waited_then_the_wait_returns_it_done() {
        let collector = std::sync::Arc::new(Collector::default());
        let pending = collector.begin();
        collector.claim("/ws", "r1");
        drop(pending);
        let pusher = std::sync::Arc::clone(&collector);
        let thread = std::thread::spawn(move || pusher.observe("/ws", &done("r1")));

        let run = collector.wait("/ws", "r1", Duration::from_secs(5)).unwrap();
        thread.join().unwrap();
        assert!(run.done.is_some());
    }

    #[test]
    fn given_a_multibyte_text_when_clipped_then_it_cuts_on_a_boundary() {
        assert_eq!(clip("aé", 2), ("a", true));
        assert_eq!(clip("ab", 2), ("ab", false));
    }
}
