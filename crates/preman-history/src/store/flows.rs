//! The flow recorder (record 105): a front end hands it the flow events it sees, as it hands
//! [`History::observe`] a request run's. A run's row is written at its first event and its
//! events as they come, so `preman flow log --follow` reads a run the app is still running. A
//! source's missed items are kept from the start and the end of the run; the ones between are
//! counted by one `dropped` event in their place.

use std::collections::{HashMap, VecDeque};

use preman_flow::wire::{DropKind, FlowEnvelope, FlowEvent, PacketId, PacketRef, Verdict};
use preman_runner::wire::RunEvent;

use super::{History, Job, flow_db, lock, now};
use crate::model::{
    FlowPacket, FlowRunQuery, FlowRunRecord, FlowRunRow, HistoryAgent, HistoryVia,
    KEPT_MISSED_ITEMS, MASK, is_secret,
};

/// Ended flow runs remembered, so an agent's claim that arrives late still finds its run.
const KEPT_FINISHED_FLOW_RUNS: usize = 64;

/// What a request a flow's node sent takes from its flow run.
pub(super) struct FlowLink {
    pub key: String,
    pub node: String,
    pub agent: Option<HistoryAgent>,
    pub via: HistoryVia,
    pub environment: Option<String>,
}

/// One source's missed items: how many came, the newest past the first ones, and how many
/// fell between.
#[derive(Default)]
struct Source {
    missed: usize,
    tail: VecDeque<FlowEnvelope>,
    dropped: u64,
    /// Where the first dropped item was: the `dropped` event takes its place.
    first_dropped: Option<(u64, f64)>,
}

struct FlowLive {
    key: String,
    /// The newest event's time, where a run cut off before its end stops.
    t_ms: f64,
    agent: Option<HistoryAgent>,
    via: HistoryVia,
    environment: Option<String>,
    sources: HashMap<String, Source>,
}

#[derive(Default)]
pub(super) struct FlowRuns {
    live: HashMap<(String, String), FlowLive>,
    finished: VecDeque<((String, String), String)>,
    next: u64,
}

/// The jobs one delivery makes, in order: a run's events always go before what follows them.
#[derive(Default)]
struct Batch {
    jobs: Vec<Job>,
    events: Vec<FlowEnvelope>,
    key: Option<String>,
}

impl Batch {
    fn flush(&mut self) {
        if let Some(key) = self.key.take()
            && !self.events.is_empty()
        {
            self.jobs.push(Job::FlowEvents {
                key,
                events: std::mem::take(&mut self.events),
            });
        }
        self.events.clear();
    }

    fn event(&mut self, key: &str, envelope: FlowEnvelope) {
        if self.key.as_deref() != Some(key) {
            self.flush();
            self.key = Some(key.to_owned());
        }
        self.events.push(envelope);
    }

    fn job(&mut self, job: Job) {
        self.flush();
        self.jobs.push(job);
    }
}

impl FlowRuns {
    fn finish(&mut self, id: (String, String), key: String) {
        self.finished.push_back((id, key));
        while self.finished.len() > KEPT_FINISHED_FLOW_RUNS {
            self.finished.pop_front();
        }
    }
}

/// The exit code of a run cut off with no word why: preman's own failure.
const CUT_OFF_EXIT: u8 = 1;
const CUT_OFF_SENTENCE: &str = "The run ended before its last event";

fn cut_sentence(message: &str) -> String {
    if message.is_empty() {
        format!("{CUT_OFF_SENTENCE}.")
    } else {
        format!("{CUT_OFF_SENTENCE}: {}.", message.trim_end_matches('.'))
    }
}

/// A source's missed items kept from the end of the run, after the `dropped` event that stands
/// where the ones between were.
fn keep_missed(batch: &mut Batch, run_id: &str, key: &str, sources: HashMap<String, Source>) {
    let mut nodes: Vec<_> = sources.into_iter().collect();
    nodes.sort_by(|a, b| a.0.cmp(&b.0));
    for (node, source) in nodes {
        if let Some((seq, t_ms)) = source.first_dropped {
            batch.event(
                key,
                FlowEnvelope {
                    run_id: run_id.to_owned(),
                    seq,
                    t_ms,
                    event: FlowEvent::Dropped {
                        node,
                        what: DropKind::Items,
                        count: source.dropped,
                    },
                },
            );
        }
        for kept in source.tail {
            batch.event(key, kept);
        }
    }
}

/// A callback's credentials are not kept: the header stays, its value does not.
fn masked(mut envelope: FlowEnvelope) -> FlowEnvelope {
    if let FlowEvent::Received { item, .. } = &mut envelope.event {
        for (name, value) in &mut item.headers {
            if is_secret(name) {
                MASK.clone_into(value);
            }
        }
    }
    envelope
}

fn missed(verdict: &Verdict) -> bool {
    matches!(verdict, Verdict::Missed { .. } | Verdict::Ignored)
}

impl History {
    /// Events of flow runs in `root`, in the order the engine numbered them.
    pub fn observe_flow(&self, root: &str, events: &[FlowEnvelope]) {
        if !self.enabled() {
            return;
        }
        let settings = self.settings();
        let mut batch = Batch::default();
        let mut requests: Vec<(RunEvent, FlowLink)> = Vec::new();
        {
            let mut flows = lock(&self.flows);
            for envelope in events {
                let id = (root.to_owned(), envelope.run_id.clone());
                if let FlowEvent::RunStart {
                    flow,
                    file,
                    scenario,
                    environment,
                    graph_hash,
                    ..
                } = &envelope.event
                {
                    flows.next += 1;
                    // Another process numbers its own runs from one too: its id keeps them apart.
                    let key = format!("flow-{}-{}-{}", now(), std::process::id(), flows.next);
                    let claim = {
                        let mut runs = lock(&self.runs);
                        let at = runs.pending.iter().position(|(claimed, ..)| *claimed == id);
                        at.and_then(|at| runs.pending.remove(at))
                    };
                    let (agent, via, claimed_environment) = match claim {
                        Some((_, agent, environment)) => {
                            (Some(agent), HistoryVia::Mcp, environment)
                        }
                        None => (self.origin.agent.clone(), self.origin.via, None),
                    };
                    let environment = claimed_environment
                        .or_else(|| environment.clone())
                        .or_else(|| self.ports.environment(root));
                    batch.job(Job::FlowStart(Box::new(flow_db::NewFlowRun {
                        key: key.clone(),
                        root: root.to_owned(),
                        run_id: envelope.run_id.clone(),
                        file: file.clone(),
                        name: flow.clone(),
                        started: now(),
                        scenario: scenario.clone(),
                        environment: environment.clone(),
                        via,
                        agent: agent.clone(),
                        graph_hash: graph_hash.clone(),
                    })));
                    flows.live.insert(
                        id.clone(),
                        FlowLive {
                            key,
                            t_ms: envelope.t_ms,
                            agent,
                            via,
                            environment,
                            sources: HashMap::new(),
                        },
                    );
                }
                // A run whose start this did not see, history turned on half way, is not kept.
                let Some(live) = flows.live.get_mut(&id) else {
                    continue;
                };
                let key = live.key.clone();
                live.t_ms = live.t_ms.max(envelope.t_ms);
                match &envelope.event {
                    FlowEvent::Received { node, verdict, .. } if missed(verdict) => {
                        let source = live.sources.entry(node.clone()).or_default();
                        source.missed += 1;
                        if source.missed <= KEPT_MISSED_ITEMS {
                            batch.event(&key, masked(envelope.clone()));
                            continue;
                        }
                        source.tail.push_back(masked(envelope.clone()));
                        if source.tail.len() > KEPT_MISSED_ITEMS
                            && let Some(old) = source.tail.pop_front()
                        {
                            source.dropped += 1;
                            source.first_dropped.get_or_insert((old.seq, old.t_ms));
                        }
                    }
                    FlowEvent::Emit { packet, .. } => {
                        batch.event(&key, envelope.clone());
                        batch.job(packet_job(root, &key, packet, settings.max_body_bytes));
                    }
                    FlowEvent::Resolved { values, .. } => {
                        batch.event(&key, envelope.clone());
                        for packet in values.iter().filter_map(|value| value.value.as_ref()) {
                            batch.job(packet_job(root, &key, packet, settings.max_body_bytes));
                        }
                    }
                    FlowEvent::Request { node, event, .. } => {
                        batch.event(&key, envelope.clone());
                        requests.push((
                            event.clone(),
                            FlowLink {
                                key: key.clone(),
                                node: node.clone(),
                                agent: live.agent.clone(),
                                via: live.via,
                                environment: live.environment.clone(),
                            },
                        ));
                    }
                    FlowEvent::RunEnd {
                        outcome,
                        exit_code,
                        stop,
                    } => {
                        let Some(live) = flows.live.remove(&id) else {
                            continue;
                        };
                        keep_missed(&mut batch, &envelope.run_id, &key, live.sources);
                        batch.event(&key, envelope.clone());
                        for output in &outcome.outputs {
                            batch.job(packet_job(
                                root,
                                &key,
                                &output.packet,
                                settings.max_body_bytes,
                            ));
                        }
                        batch.job(Job::FlowEnd {
                            root: root.to_owned(),
                            key: key.clone(),
                            end: Box::new(flow_db::FlowEnd {
                                duration_ms: envelope.t_ms,
                                exit_code: *exit_code,
                                stop: Some(stop.clone()),
                                sentence: stop.sentence(),
                            }),
                            settings: settings.clone(),
                        });
                        flows.finish(id, key);
                    }
                    _ => batch.event(&key, masked(envelope.clone())),
                }
            }
        }
        batch.flush();
        for job in batch.jobs {
            self.send(job);
        }
        for (event, link) in requests {
            self.observe_in(root, &event, Some(&link));
        }
    }

    /// The engine's word that a run is over. A run that sent its `run-end` is already written;
    /// one cut off before it, by a failure or a dying engine, ends here as cut off, so neither
    /// History nor `flow log --follow` waits for it for ever.
    pub fn flow_done(&self, root: &str, run_id: &str, error: Option<(&str, u8)>) {
        self.cut_flows(root, Some(run_id), error);
    }

    /// Every run of `root` still going ends as cut off: its engine stopped.
    pub fn flows_stopped(&self, root: &str, message: &str) {
        self.cut_flows(root, None, Some((message, CUT_OFF_EXIT)));
    }

    fn cut_flows(&self, root: &str, run_id: Option<&str>, error: Option<(&str, u8)>) {
        if !self.enabled() {
            return;
        }
        let settings = self.settings();
        let mut batch = Batch::default();
        {
            let mut flows = lock(&self.flows);
            let cut: Vec<(String, String)> = flows
                .live
                .keys()
                .filter(|(at, id)| at == root && run_id.is_none_or(|run_id| run_id == id))
                .cloned()
                .collect();
            for id in cut {
                let Some(live) = flows.live.remove(&id) else {
                    continue;
                };
                keep_missed(&mut batch, &id.1, &live.key, live.sources);
                let (message, exit_code) = error.unwrap_or(("", CUT_OFF_EXIT));
                batch.job(Job::FlowEnd {
                    root: root.to_owned(),
                    key: live.key.clone(),
                    end: Box::new(flow_db::FlowEnd {
                        duration_ms: live.t_ms,
                        exit_code,
                        stop: None,
                        sentence: cut_sentence(message),
                    }),
                    settings: settings.clone(),
                });
                flows.finish(id, live.key);
            }
        }
        batch.flush();
        for job in batch.jobs {
            self.send(job);
        }
    }

    /// An agent's claim on a flow run; `false` when `run_id` is no flow run this has seen.
    pub(super) fn attribute_flow(&self, root: &str, run_id: &str, agent: &HistoryAgent) -> bool {
        let id = (root.to_owned(), run_id.to_owned());
        let key = {
            let mut flows = lock(&self.flows);
            if let Some(live) = flows.live.get_mut(&id) {
                live.agent = Some(agent.clone());
                live.via = HistoryVia::Mcp;
                Some(live.key.clone())
            } else {
                flows
                    .finished
                    .iter()
                    .rev()
                    .find(|(finished, _)| *finished == id)
                    .map(|(_, key)| key.clone())
            }
        };
        let Some(key) = key else {
            return false;
        };
        self.send(Job::AttributeFlow {
            root: root.to_owned(),
            key,
            agent: agent.clone(),
        });
        true
    }

    /// A workspace's flow runs, newest first; one still running has no exit code yet.
    pub fn flow_runs(&self, query: &FlowRunQuery) -> Result<Vec<FlowRunRow>, String> {
        self.read(|connection| flow_db::list(connection, query))
    }

    /// One flow run whole: its row, its kept events in order and its packets.
    pub fn flow_run(&self, id: i64) -> Result<Option<FlowRunRecord>, String> {
        self.read(|connection| flow_db::record(connection, id))
    }

    pub fn flow_run_row(&self, id: i64) -> Result<Option<FlowRunRow>, String> {
        self.read(|connection| flow_db::row(connection, id))
    }

    /// A run's kept events after `after`, every one when it is `None`: what `--follow` polls.
    pub fn flow_events(&self, id: i64, after: Option<u64>) -> Result<Vec<FlowEnvelope>, String> {
        self.read(|connection| flow_db::events_of(connection, id, after))
    }

    /// The run `reference` names in `root`: [`crate::model::LAST_RUN`], its history number, or the id
    /// its events carry.
    pub fn find_flow_run(&self, root: &str, reference: &str) -> Result<Option<i64>, String> {
        self.read(|connection| flow_db::find(connection, root, reference))
    }

    /// One packet of the run `reference` names in `root`, as far as it was kept.
    pub fn flow_packet(
        &self,
        root: &str,
        reference: &str,
        packet: PacketId,
    ) -> Result<Option<FlowPacket>, String> {
        self.read(
            |connection| match flow_db::find(connection, root, reference)? {
                Some(run) => flow_db::kept(connection, run, packet),
                None => Ok(None),
            },
        )
    }

    /// The runs of flow files a rename or a move gave new paths (workspace-relative, `from` to
    /// `to`) follow them, after every run already recorded (decision 116).
    pub fn move_flow_runs(&self, root: &str, moves: Vec<(String, String)>) {
        if !moves.is_empty() {
            self.send(Job::MoveFlows {
                root: root.to_owned(),
                moves,
            });
        }
    }

    /// Answers the workspace the run was in, so the change can be announced there.
    pub fn delete_flow_run(&self, id: i64) -> Result<Option<String>, String> {
        self.read(|connection| flow_db::delete(connection, id))
    }
}

fn packet_job(root: &str, key: &str, packet: &PacketRef, limit: u64) -> Job {
    Job::FlowPacket {
        root: root.to_owned(),
        key: key.to_owned(),
        id: packet.id,
        bytes: packet.bytes,
        preview: packet.preview.clone(),
        handle: packet.body_handle.clone(),
        limit,
    }
}
