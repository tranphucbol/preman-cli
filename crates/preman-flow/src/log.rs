//! A run's events read as the log the plan draws (034, "Run logs"): one sentence per firing and
//! per item a source saw. The CLI prints these rows, the reporters build on the firings and the
//! page can show the same text, so every surface words a run the same way. Pure data, built
//! without the engine.

use std::collections::HashMap;

use preman_runner::wire::{ExitCode, RunEvent, SentRequest};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::wire::{
    DropKind, EnvWrite, FiringStatus, FlowEnvelope, FlowEvent, FlowView, Frame, ItemPreview,
    MissReason, NodeId, PacketRef, PortId, ResolvedInput, Verdict, duration,
};

const MS_PER_SECOND: f64 = 1000.0;
/// How much of a packet a log row quotes.
const DETAIL_CHARS: usize = 80;
const ELLIPSIS: char = '…';
const DURATION_KEY: &str = "durationMs";

/// A request one firing sent, from the runner's events the flow wrapped.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestDigest {
    pub name: String,
    /// The request's node id in the workspace catalog.
    pub request: String,
    /// `POST`, or `gRPC`.
    pub method: Option<String>,
    /// As the runner words it, the method first: `POST http://h/login`.
    pub target: Option<String>,
    pub status: Option<String>,
    pub duration_ms: Option<f64>,
    pub failure: Option<String>,
    pub passed: u32,
    pub failed: u32,
    pub skipped: u32,
    /// The first failed test: its name and assertion message.
    pub first_failed: Option<(String, Option<String>)>,
    pub exit_code: Option<ExitCode>,
}

/// One firing of one node, gathered from its events.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Firing {
    pub node: NodeId,
    pub firing: u32,
    pub started_ms: f64,
    /// `None` while the firing runs.
    pub status: Option<FiringStatus>,
    pub ended_ms: Option<f64>,
    pub ms: f64,
    pub error: Option<String>,
    pub error_exit: Option<ExitCode>,
    pub inputs: Vec<PacketRef>,
    /// The loop passes it ran for, outermost first; empty outside any loop.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frame: Frame,
    /// What its list entries read from those inputs; empty for a kind that reads none, and for
    /// a run recorded before preman told it.
    #[serde(default)]
    pub resolved: Vec<ResolvedInput>,
    pub emitted: Vec<(PortId, PacketRef)>,
    pub requests: Vec<RequestDigest>,
    pub notes: Vec<String>,
    /// What its scripts set in the environment, saved or refused, apart from its notes so a
    /// page can draw each as a table (record 115).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub writes: Vec<EnvWrite>,
}

/// What a source node saw over a run: every item, and how many matched.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seen {
    pub items: u64,
    pub matched: u64,
}

/// A run's firings in the order they started, built one event at a time so a live run and a
/// recorded one read the same.
#[derive(Debug, Clone, Default)]
pub struct Digest {
    pub firings: Vec<Firing>,
    pub seen: HashMap<NodeId, Seen>,
    at: HashMap<(NodeId, u32), usize>,
}

impl Digest {
    pub fn of(events: &[FlowEnvelope]) -> Self {
        let mut digest = Self::default();
        for envelope in events {
            digest.push(envelope);
        }
        digest
    }

    /// Takes one event in; the index of the firing it ended, if it ended one.
    pub fn push(&mut self, envelope: &FlowEnvelope) -> Option<usize> {
        match &envelope.event {
            FlowEvent::FiringStart {
                node,
                firing,
                inputs,
                frame,
            } => {
                self.at.insert((node.clone(), *firing), self.firings.len());
                self.firings.push(Firing {
                    node: node.clone(),
                    firing: *firing,
                    started_ms: envelope.t_ms,
                    status: None,
                    ended_ms: None,
                    ms: 0.0,
                    error: None,
                    error_exit: None,
                    inputs: inputs.clone(),
                    frame: frame.clone(),
                    resolved: Vec::new(),
                    emitted: Vec::new(),
                    requests: Vec::new(),
                    notes: Vec::new(),
                    writes: Vec::new(),
                });
                None
            }
            FlowEvent::Emit {
                node,
                firing,
                port,
                packet,
                ..
            } => {
                if let Some(entry) = self.firing_mut(node, *firing) {
                    entry.emitted.push((port.clone(), packet.clone()));
                }
                None
            }
            FlowEvent::Request {
                node,
                firing,
                event,
            } => {
                if let Some(entry) = self.firing_mut(node, *firing) {
                    if matches!(event, RunEvent::RequestStart { .. }) {
                        entry.requests.push(RequestDigest::default());
                    }
                    if let Some(request) = entry.requests.last_mut() {
                        request.take(event);
                    }
                }
                None
            }
            FlowEvent::Resolved {
                node,
                firing,
                values,
            } => {
                if let Some(entry) = self.firing_mut(node, *firing) {
                    entry.resolved.extend(values.iter().cloned());
                }
                None
            }
            FlowEvent::Note {
                node,
                firing,
                text,
                environment,
                ..
            } => {
                if let Some(entry) = self.firing_mut(node, *firing) {
                    match environment {
                        Some(write) => entry.writes.push(write.clone()),
                        None => entry.notes.push(text.clone()),
                    }
                }
                None
            }
            FlowEvent::FiringEnd {
                node,
                firing,
                status,
                ms,
                error,
            } => {
                let index = *self.at.get(&(node.clone(), *firing))?;
                let entry = &mut self.firings[index];
                entry.status = Some(*status);
                entry.ended_ms = Some(envelope.t_ms);
                entry.ms = *ms;
                entry.error = error.as_ref().map(|error| error.message.clone());
                entry.error_exit = error.as_ref().map(|error| error.exit_code);
                Some(index)
            }
            FlowEvent::Received { node, verdict, .. } => {
                let seen = self.seen.entry(node.clone()).or_default();
                seen.items += 1;
                if matches!(verdict, Verdict::Matched { .. }) {
                    seen.matched += 1;
                }
                None
            }
            FlowEvent::RunStart { .. }
            | FlowEvent::Waiting { .. }
            | FlowEvent::Skipped { .. }
            | FlowEvent::Dropped { .. }
            | FlowEvent::RunEnd { .. } => None,
        }
    }

    fn firing_mut(&mut self, node: &str, firing: u32) -> Option<&mut Firing> {
        let index = *self.at.get(&(node.to_owned(), firing))?;
        self.firings.get_mut(index)
    }

    /// The digest as it stood earlier in the run, rebuilt from where it ended: the first
    /// `count` firings, with `open` (by index) as they were then, still running. A firing that
    /// ended takes no more events, so the others are what they ended up; a replay keeps only
    /// this much of a point instead of a copy of every firing.
    #[must_use]
    pub fn rewound(
        ended: &[Firing],
        count: usize,
        open: &[(usize, Firing)],
        seen: HashMap<NodeId, Seen>,
    ) -> Self {
        let mut firings = ended[..count.min(ended.len())].to_vec();
        for (index, firing) in open {
            if let Some(slot) = firings.get_mut(*index) {
                slot.clone_from(firing);
            }
        }
        let at = firings
            .iter()
            .enumerate()
            .map(|(index, firing)| ((firing.node.clone(), firing.firing), index))
            .collect();
        Self { firings, seen, at }
    }

    /// The node's firing numbered `firing`.
    pub fn numbered(&self, node: &str, firing: u32) -> Option<&Firing> {
        let index = self.at.get(&(node.to_owned(), firing))?;
        self.firings.get(*index)
    }

    /// Firings still running, oldest first.
    pub fn running(&self) -> impl Iterator<Item = &Firing> {
        self.firings.iter().filter(|firing| firing.status.is_none())
    }
}

impl RequestDigest {
    fn take(&mut self, event: &RunEvent) {
        match event {
            RunEvent::RequestStart { name, node_id, .. } => {
                self.name = name.clone();
                self.request = node_id.clone();
            }
            RunEvent::RequestSent { target, sent, .. } => {
                self.target = Some(target.clone());
                self.method = Some(match sent {
                    SentRequest::Http { method, .. } => method.clone(),
                    SentRequest::Grpc { .. } => "gRPC".to_owned(),
                    SentRequest::Kafka { read: Some(_), .. } => "CONSUME".to_owned(),
                    SentRequest::Kafka { read: None, .. } => "PRODUCE".to_owned(),
                    SentRequest::Sql { .. } => "SQL".to_owned(),
                });
            }
            RunEvent::ResponseHead { head, .. } => {
                self.status = Some(head.status.to_string());
                self.duration_ms = head.timings.get(DURATION_KEY).or(self.duration_ms);
            }
            RunEvent::StreamEnd { duration_ms, .. } => self.duration_ms = Some(*duration_ms),
            RunEvent::ResponseFailure { failure, .. } => {
                self.failure = Some(failure.message.clone());
            }
            RunEvent::Test { result, .. } => match result.status {
                preman_runner::wire::TestStatus::Passed => self.passed += 1,
                preman_runner::wire::TestStatus::Skipped => self.skipped += 1,
                preman_runner::wire::TestStatus::Failed => {
                    self.failed += 1;
                    if self.first_failed.is_none() {
                        self.first_failed = Some((result.name.clone(), result.error.clone()));
                    }
                }
            },
            RunEvent::RequestEnd { exit_code, .. } => self.exit_code = Some(*exit_code),
            _ => {}
        }
    }

    /// `POST http://h/login  200 · 182 ms`, or the failure in place of the status.
    pub fn sentence(&self) -> String {
        // The runner's target already leads with the method: `POST http://h/login`.
        let mut text = self.target.clone().unwrap_or_else(|| self.name.clone());
        if let Some(failure) = &self.failure {
            text.push_str("  ");
            text.push_str(failure);
        } else if let Some(status) = &self.status {
            text.push_str("  ");
            text.push_str(status);
            if let Some(ms) = self.duration_ms {
                text.push_str(" · ");
                text.push_str(&duration(ms));
            }
        }
        text
    }

    fn tests(&self) -> u32 {
        self.passed + self.failed
    }
}

/// How a row's outcome reads: the one coloured thing on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Tone {
    Plain,
    Ok,
    Danger,
    /// A miss: normal while waiting; only the run's end decides whether it mattered.
    Dim,
}

/// One row of the log: when, which node, what happened, and how it came out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub seq: u64,
    pub t_ms: f64,
    pub node: NodeId,
    pub firing: Option<u32>,
    pub detail: String,
    pub outcome: String,
    pub tone: Tone,
    /// For a firing inside a loop, its pass of the innermost one: `3/10`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pass: Option<String>,
}

/// What a row calls a node and a port: the flow's own titles when it is at hand, the ids when not.
pub trait Names {
    fn node(&self, id: &str) -> String;
}

impl Names for () {
    fn node(&self, id: &str) -> String {
        id.to_owned()
    }
}

impl Names for FlowView {
    fn node(&self, id: &str) -> String {
        self.nodes
            .iter()
            .find(|node| node.id == id)
            .map_or_else(|| id.to_owned(), |node| node.title.clone())
    }
}

impl<T: Names + ?Sized> Names for &T {
    fn node(&self, id: &str) -> String {
        (**self).node(id)
    }
}

/// `+0.018`: seconds since the run started, three decimals.
pub fn offset(t_ms: f64) -> String {
    format!("+{:.3}", t_ms / MS_PER_SECOND)
}

fn clip(text: &str) -> String {
    if text.chars().count() <= DETAIL_CHARS {
        return text.to_owned();
    }
    let mut clipped: String = text.chars().take(DETAIL_CHARS - 1).collect();
    clipped.push(ELLIPSIS);
    clipped
}

/// A packet as a row quotes it: an object as `key=value` pairs, anything else as its JSON.
fn quoted(packet: &PacketRef) -> String {
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&packet.preview) else {
        return clip(&packet.preview);
    };
    let pairs: Vec<String> = map
        .iter()
        .map(|(key, value)| match value {
            Value::String(text) => format!("{key}={text}"),
            other => format!("{key}={other}"),
        })
        .collect();
    clip(&pairs.join(" "))
}

fn counted(count: u32, noun: &str) -> String {
    if count == 1 {
        format!("1 {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

impl Firing {
    /// What the firing did: the requests it sent, else its last note, else what it emitted last.
    pub fn detail(&self) -> String {
        if !self.requests.is_empty() {
            return self
                .requests
                .iter()
                .map(RequestDigest::sentence)
                .collect::<Vec<_>>()
                .join("; ");
        }
        if let Some(note) = self.notes.last() {
            return clip(note);
        }
        if let Some((_, packet)) = self.emitted.last() {
            return quoted(packet);
        }
        self.inputs.last().map(quoted).unwrap_or_default()
    }

    /// How it came out: its tests, its error, or plain `ok`.
    pub fn outcome(&self) -> (String, Tone) {
        let failed: u32 = self.requests.iter().map(|request| request.failed).sum();
        let tests: u32 = self.requests.iter().map(RequestDigest::tests).sum();
        match self.status {
            None => ("running".to_owned(), Tone::Plain),
            Some(FiringStatus::Stopped) => ("stopped".to_owned(), Tone::Dim),
            Some(FiringStatus::Failed) if failed > 0 => (
                format!("{failed} of {} failed", counted(tests, "test")),
                Tone::Danger,
            ),
            // The request's sentence already says what went wrong on the wire.
            Some(FiringStatus::Failed)
                if self
                    .requests
                    .iter()
                    .any(|request| request.failure.is_some()) =>
            {
                ("failed".to_owned(), Tone::Danger)
            }
            Some(FiringStatus::Failed) => (
                self.error
                    .as_deref()
                    .map_or_else(|| "failed".to_owned(), |error| format!("failed: {error}")),
                Tone::Danger,
            ),
            Some(FiringStatus::Ok) if failed > 0 => (
                format!("{failed} of {} failed, ignored", counted(tests, "test")),
                Tone::Ok,
            ),
            Some(FiringStatus::Ok) if tests > 0 => {
                (format!("{} passed", counted(tests, "test")), Tone::Ok)
            }
            Some(FiringStatus::Ok) => ("ok".to_owned(), Tone::Ok),
        }
    }

    pub fn row(&self, seq: u64) -> Row {
        let (outcome, tone) = self.outcome();
        Row {
            seq,
            t_ms: self.ended_ms.unwrap_or(self.started_ms),
            node: self.node.clone(),
            firing: Some(self.firing),
            detail: self.detail(),
            outcome,
            tone,
            pass: crate::wire::pass(&self.frame),
        }
    }
}

/// `missed: body.order_no is "A12", wanted "A13"`, and the rest of the verdicts in words.
pub fn verdict(verdict: &Verdict) -> (String, Tone) {
    match verdict {
        Verdict::Matched { by } => (format!("matched {by}"), Tone::Ok),
        Verdict::Buffered => ("kept for later".to_owned(), Tone::Plain),
        Verdict::Ignored => ("ignored".to_owned(), Tone::Dim),
        Verdict::Missed { reason } => (
            match reason {
                MissReason::ValueDiffers { path, got, want } => {
                    format!("missed: {path} is {got}, wanted {want}")
                }
                MissReason::PathAbsent { path } => format!("missed: no {path}"),
                MissReason::NotJson => "missed: not JSON".to_owned(),
            },
            Tone::Dim,
        ),
    }
}

fn received(item: &ItemPreview) -> String {
    match &item.key {
        Some(key) => format!("received {} · {key}", item.title),
        None => format!("received {}", item.title),
    }
}

/// Reads a run into rows one event at a time, so a live run, a followed one and a recorded one
/// print the same.
#[derive(Debug, Clone, Default)]
pub struct Reader {
    pub digest: Digest,
}

impl Reader {
    /// The row this event makes, if it is one worth reading: a firing as it ends, an item as it
    /// arrives, what was not kept.
    pub fn push(&mut self, envelope: &FlowEnvelope) -> Option<Row> {
        if let Some(index) = self.digest.push(envelope) {
            return Some(self.digest.firings[index].row(envelope.seq));
        }
        match &envelope.event {
            FlowEvent::Received {
                node,
                item,
                verdict: seen,
                ..
            } => {
                let (outcome, tone) = verdict(seen);
                Some(Row {
                    seq: envelope.seq,
                    t_ms: envelope.t_ms,
                    node: node.clone(),
                    firing: None,
                    detail: received(item),
                    outcome,
                    tone,
                    pass: None,
                })
            }
            FlowEvent::Dropped { node, what, count } => {
                let noun = match what {
                    DropKind::Items => "records",
                    DropKind::Packets => "packets",
                };
                Some(Row {
                    seq: envelope.seq,
                    t_ms: envelope.t_ms,
                    node: node.clone(),
                    firing: None,
                    detail: format!("{count} {noun} not kept"),
                    outcome: String::new(),
                    tone: Tone::Dim,
                    pass: None,
                })
            }
            _ => None,
        }
    }
}

/// Every row of a run worth reading, in event order. The stop explanation is not a row; it is
/// the run's last line.
pub fn rows(events: &[FlowEnvelope]) -> Vec<Row> {
    let mut reader = Reader::default();
    events
        .iter()
        .filter_map(|envelope| reader.push(envelope))
        .collect()
}
