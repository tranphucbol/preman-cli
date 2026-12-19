//! The recorder and its file. A front end hands it the run events it sees, the shell from every
//! engine it starts and the command line from its own run, so no engine knows history exists and
//! no workspace file changes. An entry is written when its request ends; a body the event carried
//! only the start of is read whole from whoever holds it first, up to the size Settings → History
//! allows.

mod db;
mod flow_db;
mod flows;
mod mock_db;
mod mocks;

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};
use std::thread::JoinHandle;
use std::time::{SystemTime, UNIX_EPOCH};

use preman_runner::BodyStore;
use preman_runner::wire::{
    BodyMatch, BodyWindow, ConsoleLine, ExitCode, KafkaMessageRow, ResponseBody, ResponseFailure,
    ResponseHead, RunEvent, SentRequest, SseFrame, Status, TestResult,
};
use rusqlite::Connection;

use crate::model::{
    HistoryAgent, HistoryBody, HistoryEntry, HistoryQuery, HistoryRow, HistorySettings,
    HistoryStatus, HistoryUsage, HistoryVia, McpActivity,
};
use flows::FlowLink;
use preman_flow::wire::{FlowEnvelope, PacketId};

/// The file, beside the app's `state.json` in the profile.
pub const HISTORY_FILE: &str = "history.sqlite";
/// A throwaway profile in place of the platform's app data directory: the WebdriverIO suite's
/// equivalent of the Electron harness's `--user-data-dir`, and the CLI's recorded cases'.
pub const PROFILE_ENV: &str = "PREMAN_PROFILE_DIR";
/// The profile's folder in the platform's app data, Electron's `userData` before the port.
pub const APP_DIR: &str = "preman";
/// How much of a body one read from the engine asks for, while a long body is read whole.
const FETCH_WINDOW_BYTES: u64 = 1024 * 1024;
/// A streamed response's frames kept with its entry; the rest are counted, not kept.
const KEPT_FRAMES: usize = 500;
/// A request's console lines kept with its entry.
const KEPT_CONSOLE_LINES: usize = 500;
/// The newest records of a Kafka read an entry keeps, as their previews (record 124); its body
/// is them, never the whole read.
const KEPT_KAFKA_MESSAGES: usize = 500;
/// Runs remembered after they end, so an agent's claim that arrives late still finds its run.
const KEPT_FINISHED_RUNS: usize = 64;
/// Claims for runs whose first event has not arrived yet.
const KEPT_PENDING_CLAIMS: usize = 32;
/// The duration a completed exchange's timings carry.
const DURATION_KEY: &str = "durationMs";
const GRPC_METHOD: &str = "gRPC";
/// What a Kafka producer's history row shows where an HTTP row shows its method.
const KAFKA_METHOD: &str = "PRODUCE";
const SQL_METHOD: &str = "SQL";
/// What a Kafka consumer's row shows there.
const KAFKA_READ_METHOD: &str = "CONSUME";

/// The profile the app keeps its data in, and whether it is a throwaway one named by
/// [`PROFILE_ENV`]. The command line finds the app's history here.
pub fn profile_dir() -> (PathBuf, bool) {
    match std::env::var_os(PROFILE_ENV).filter(|dir| !dir.is_empty()) {
        Some(dir) => (PathBuf::from(dir), true),
        None => (
            dirs::config_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join(APP_DIR),
            false,
        ),
    }
}

/// What history needs of its front end: the full copy of a body, the environment chosen, and a
/// way to say a workspace's history changed.
pub trait Ports: Send + Sync + 'static {
    /// A window of a body the workspace's run holds; `None` once it no longer does.
    fn body(&self, root: &str, handle: &str, offset: u64, length: u64) -> Option<BodyWindow>;
    /// The environment chosen for `root`.
    fn environment(&self, root: &str) -> Option<String>;
    /// `root`'s history changed; `None` for a change to every workspace's.
    fn changed(&self, root: Option<&str>);
    fn note(&self, line: &str);
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

/// Who sent the runs no agent claims: the app's user through the window, or whoever ran the
/// command line, an agent when it said so (record 095).
#[derive(Debug, Clone, Default)]
pub struct Origin {
    pub via: HistoryVia,
    pub agent: Option<HistoryAgent>,
}

/// One request of a run, as its events arrive.
#[derive(Default)]
struct Draft {
    at: u64,
    node_id: String,
    name: String,
    iteration: u64,
    target: Option<String>,
    sent: Option<SentRequest>,
    head: Option<ResponseHead>,
    body: Option<ResponseBody>,
    frames: Vec<SseFrame>,
    kafka_messages: VecDeque<KafkaMessageRow>,
    stream_duration: Option<f64>,
    failure: Option<ResponseFailure>,
    tests: Vec<TestResult>,
    console: Vec<ConsoleLine>,
    flow_node: Option<String>,
}

struct Live {
    key: String,
    agent: Option<HistoryAgent>,
    via: HistoryVia,
    environment: Option<String>,
    drafts: HashMap<String, Draft>,
    /// The flow run whose request node this run is, by its key.
    flow: Option<String>,
}

#[derive(Default)]
struct Runs {
    live: HashMap<(String, String), Live>,
    /// Ended runs' keys, newest last.
    finished: VecDeque<((String, String), String)>,
    pending: VecDeque<((String, String), HistoryAgent, Option<String>)>,
    next: u64,
}

impl Runs {
    fn finish(&mut self, id: &(String, String)) {
        if let Some(live) = self.live.remove(id) {
            self.finished.push_back((id.clone(), live.key));
            while self.finished.len() > KEPT_FINISHED_RUNS {
                self.finished.pop_front();
            }
        }
    }
}

/// An entry finished, with what the writer still has to do before it is kept.
struct Finished {
    entry: db::NewEntry,
    /// The engine's handle for a body the event carried only the start of.
    fetch: Option<String>,
    /// A Kafka read's kept records, stored as the body once the size limit is known.
    rows: Option<Vec<KafkaMessageRow>>,
    settings: HistorySettings,
}

enum Job {
    Record(Box<Finished>),
    Attribute {
        root: String,
        key: String,
        agent: HistoryAgent,
    },
    Activity(McpActivity),
    FlowStart(Box<flow_db::NewFlowRun>),
    FlowEvents {
        key: String,
        events: Vec<FlowEnvelope>,
    },
    FlowPacket {
        root: String,
        key: String,
        id: PacketId,
        bytes: u64,
        preview: String,
        /// The body store's handle for a packet longer than its preview.
        handle: Option<String>,
        limit: u64,
    },
    FlowEnd {
        root: String,
        key: String,
        end: Box<flow_db::FlowEnd>,
        settings: HistorySettings,
    },
    MoveFlows {
        root: String,
        moves: Vec<(String, String)>,
    },
    AttributeFlow {
        root: String,
        key: String,
        agent: HistoryAgent,
    },
    Mock {
        root: String,
        session: String,
        via: HistoryVia,
        call: Box<preman_mock::CapturedCall>,
    },
    MockState {
        root: String,
        change: Box<crate::model::MockStateChange>,
    },
    /// Answered once every job before it is written.
    #[cfg(test)]
    Flush(Sender<()>),
}

pub struct History {
    file: PathBuf,
    settings: RwLock<HistorySettings>,
    db: Option<Arc<Mutex<Connection>>>,
    error: Option<String>,
    origin: Origin,
    runs: Mutex<Runs>,
    flows: Mutex<flows::FlowRuns>,
    jobs: Mutex<Option<Sender<Job>>>,
    writer: Mutex<Option<JoinHandle<()>>>,
    /// The file's `data_version` when last looked at: it moves when another process writes.
    seen: AtomicI64,
    ports: Arc<dyn Ports>,
}

impl History {
    /// The file in `profile`, its settings, and the thread that writes it. A file that cannot be
    /// opened leaves history off, with the reason in [`History::status`]; the front end goes on
    /// without it.
    pub fn open(profile: &Path, origin: Origin, ports: Arc<dyn Ports>) -> Self {
        let file = profile.join(HISTORY_FILE);
        let opened =
            db::open(&file).and_then(|connection| Ok((db::settings(&connection)?, connection)));
        let (db, settings, error) = match opened {
            Ok((settings, connection)) => (Some(Arc::new(Mutex::new(connection))), settings, None),
            Err(error) => {
                ports.note(&format!(
                    "history is off: {} could not be opened: {error}",
                    file.display()
                ));
                (None, HistorySettings::default(), Some(error.to_string()))
            }
        };
        let (jobs, writer) = db
            .as_ref()
            .and_then(|db| {
                let (sender, receiver) = channel();
                let db = Arc::clone(db);
                let writing = Arc::clone(&ports);
                std::thread::Builder::new()
                    .name("history".to_owned())
                    .spawn(move || write(&db, &*writing, &receiver))
                    .ok()
                    .map(|writer| (Some(sender), Some(writer)))
            })
            .unwrap_or_default();
        Self {
            file,
            settings: RwLock::new(settings),
            db,
            error,
            origin,
            runs: Mutex::new(Runs::default()),
            flows: Mutex::new(flows::FlowRuns::default()),
            jobs: Mutex::new(jobs),
            writer: Mutex::new(writer),
            seen: AtomicI64::new(0),
            ports,
        }
    }

    /// Whether another process, the command line, wrote the file since this was last asked. The
    /// first answer only takes note.
    pub fn written_elsewhere(&self) -> bool {
        let Ok(version) = self.read(|connection| {
            connection.pragma_query_value(None, "data_version", |row| row.get::<_, i64>(0))
        }) else {
            return false;
        };
        let seen = self.seen.swap(version, Ordering::Relaxed);
        seen != 0 && seen != version
    }

    pub fn settings(&self) -> HistorySettings {
        self.settings
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Saves the settings into the file, where the command line reads them too.
    pub fn apply(&self, settings: HistorySettings) -> Result<(), String> {
        self.read(|connection| db::save_settings(connection, &settings))?;
        if !settings.enabled {
            *lock(&self.runs) = Runs::default();
            *lock(&self.flows) = flows::FlowRuns::default();
        }
        *self
            .settings
            .write()
            .unwrap_or_else(PoisonError::into_inner) = settings;
        Ok(())
    }

    /// Recording is on and the file opened.
    pub fn enabled(&self) -> bool {
        self.db.is_some() && self.settings().enabled
    }

    fn send(&self, job: Job) {
        if let Some(jobs) = lock(&self.jobs).as_ref() {
            let _ = jobs.send(job);
        }
    }

    #[cfg(test)]
    fn flush(&self) {
        let (done, wait) = channel();
        self.send(Job::Flush(done));
        let _ = wait.recv();
    }

    /// Stops the writer once what it was given is written, without waiting for it.
    pub fn stop(&self) {
        lock(&self.jobs).take();
    }

    /// Stops the writer and waits until what it was given is written: a process about to exit.
    pub fn close(&self) {
        self.stop();
        if let Some(writer) = lock(&self.writer).take() {
            let _ = writer.join();
        }
    }

    /// A run ended; its late claims still find it for a while.
    pub fn run_done(&self, root: &str, run_id: &str) {
        if self.enabled() {
            lock(&self.runs).finish(&(root.to_owned(), run_id.to_owned()));
        }
    }

    /// One of a run's events in `root`: they build the entries.
    pub fn observe(&self, root: &str, event: &RunEvent) {
        if self.enabled() {
            self.observe_in(root, event, None);
        }
    }

    /// A run's event; `link` when a flow's request node sent it.
    fn observe_in(&self, root: &str, event: &RunEvent, link: Option<&FlowLink>) {
        let id = (root.to_owned(), event.run_id().to_owned());
        let mut runs = lock(&self.runs);
        if let RunEvent::RunEnd { .. } = event {
            runs.finish(&id);
            return;
        }
        if !runs.live.contains_key(&id) {
            runs.next += 1;
            let key = format!("{}-{}", now(), runs.next);
            let claimed = runs.pending.iter().position(|(claimed, ..)| *claimed == id);
            let (agent, via, environment) = match (link, claimed) {
                (Some(link), _) => (link.agent.clone(), link.via, link.environment.clone()),
                (None, Some(at)) => match runs.pending.remove(at) {
                    Some((_, agent, environment)) => (Some(agent), HistoryVia::Mcp, environment),
                    None => (self.origin.agent.clone(), self.origin.via, None),
                },
                (None, None) => (self.origin.agent.clone(), self.origin.via, None),
            };
            let environment = environment.or_else(|| self.ports.environment(root));
            runs.live.insert(
                id.clone(),
                Live {
                    key,
                    agent,
                    via,
                    environment,
                    drafts: HashMap::new(),
                    flow: link.map(|link| link.key.clone()),
                },
            );
        }
        let Some(live) = runs.live.get_mut(&id) else {
            return;
        };
        let Some(node_id) = event.node_id() else {
            return;
        };
        if let RunEvent::RequestStart {
            name, iteration, ..
        } = event
        {
            live.drafts.insert(
                node_id.to_owned(),
                Draft {
                    at: now(),
                    node_id: node_id.to_owned(),
                    name: name.clone(),
                    iteration: *iteration,
                    flow_node: link.map(|link| link.node.clone()),
                    ..Draft::default()
                },
            );
            return;
        }
        if let RunEvent::RequestEnd {
            exit_code,
            return_code,
            ..
        } = event
        {
            if let Some(draft) = live.drafts.remove(node_id) {
                let finished = finish(
                    root,
                    event.run_id(),
                    live,
                    draft,
                    *exit_code,
                    return_code.clone(),
                );
                drop(runs);
                self.send(Job::Record(Box::new(Finished {
                    settings: self.settings(),
                    ..finished
                })));
            }
            return;
        }
        let Some(draft) = live.drafts.get_mut(node_id) else {
            return;
        };
        match event {
            RunEvent::RequestSent { target, sent, .. } => {
                draft.target = Some(target.clone());
                draft.sent = Some(sent.clone());
            }
            RunEvent::ResponseHead { head, .. } => draft.head = Some(head.clone()),
            RunEvent::ResponseFrames { frames, .. } => {
                let room = KEPT_FRAMES.saturating_sub(draft.frames.len());
                draft.frames.extend(frames.iter().take(room).cloned());
            }
            RunEvent::KafkaMessages { messages, .. } => {
                draft.kafka_messages.extend(messages.iter().cloned());
                let over = draft
                    .kafka_messages
                    .len()
                    .saturating_sub(KEPT_KAFKA_MESSAGES);
                draft.kafka_messages.drain(..over);
            }
            RunEvent::StreamEnd { duration_ms, .. } => draft.stream_duration = Some(*duration_ms),
            RunEvent::ResponseBody { body, .. } => draft.body = Some(body.clone()),
            RunEvent::ResponseFailure { failure, .. } => draft.failure = Some(failure.clone()),
            RunEvent::Console { line, .. } if draft.console.len() < KEPT_CONSOLE_LINES => {
                draft.console.push(line.clone());
            }
            RunEvent::Test { result, .. } => draft.tests.push(result.clone()),
            _ => {}
        }
    }

    /// An agent's run: the MCP `run` tool claims it once the engine answered with its id, which
    /// may be before, during or after its events arrive.
    pub fn attribute(
        &self,
        root: &str,
        run_id: &str,
        agent: HistoryAgent,
        environment: Option<String>,
    ) {
        if !self.enabled() {
            return;
        }
        if self.attribute_flow(root, run_id, &agent) {
            return;
        }
        let id = (root.to_owned(), run_id.to_owned());
        let mut runs = lock(&self.runs);
        let key = if let Some(live) = runs.live.get_mut(&id) {
            live.agent = Some(agent.clone());
            live.via = HistoryVia::Mcp;
            if environment.is_some() {
                live.environment.clone_from(&environment);
            }
            Some(live.key.clone())
        } else {
            runs.finished
                .iter()
                .rev()
                .find(|(finished, _)| *finished == id)
                .map(|(_, key)| key.clone())
        };
        match key {
            // Entries the run already finished are marked; later ones are written marked.
            Some(key) => {
                drop(runs);
                self.send(Job::Attribute {
                    root: root.to_owned(),
                    key,
                    agent,
                });
            }
            None => {
                runs.pending.push_back((id, agent, environment));
                while runs.pending.len() > KEPT_PENDING_CLAIMS {
                    runs.pending.pop_front();
                }
            }
        }
    }

    /// One MCP tool call, for Settings → MCP and, when it changed something or was refused, the
    /// workspace's timeline.
    pub fn activity(&self, activity: McpActivity) {
        if self.enabled() {
            self.send(Job::Activity(activity));
        }
    }

    fn read<T: Default>(
        &self,
        read: impl FnOnce(&Connection) -> rusqlite::Result<T>,
    ) -> Result<T, String> {
        let Some(db) = &self.db else {
            return Ok(T::default());
        };
        read(&lock(db)).map_err(|error| error.to_string())
    }

    pub fn list(&self, query: &HistoryQuery) -> Result<Vec<HistoryRow>, String> {
        self.read(|connection| db::list(connection, query))
    }

    pub fn entry(&self, id: i64) -> Result<Option<HistoryEntry>, String> {
        self.read(|connection| db::entry(connection, id))
    }

    pub fn recent_activity(&self, limit: i64) -> Vec<McpActivity> {
        self.read(|connection| db::activity(connection, limit))
            .unwrap_or_default()
    }

    pub fn window(&self, id: i64, offset: u64, length: u64) -> Result<BodyWindow, String> {
        self.read::<Option<BodyWindow>>(|connection| db::window(connection, id, offset, length))?
            .ok_or_else(|| NO_BODY_MESSAGE.to_owned())
    }

    /// The stored body in a store of its own, so a search or a format reads it exactly as the
    /// engine reads the bodies it holds.
    fn held(&self, id: i64) -> Result<(BodyStore, String), String> {
        let bytes = self
            .read::<Option<Vec<u8>>>(|connection| db::body(connection, id))?
            .ok_or_else(|| NO_BODY_MESSAGE.to_owned())?;
        let mut store = BodyStore::new();
        let handle = store.put(bytes, None);
        Ok((store, handle))
    }

    pub fn search(
        &self,
        id: i64,
        query: &str,
        limit: Option<u64>,
    ) -> Result<Vec<BodyMatch>, String> {
        let (mut store, handle) = self.held(id)?;
        store
            .search(&handle, query, limit)
            .map_err(|error| error.message)
    }

    pub fn format(&self, id: i64) -> Result<String, String> {
        let (mut store, handle) = self.held(id)?;
        store.format(&handle).map_err(|error| error.message)
    }

    /// Answers the workspace the entry was in, so the change can be announced there.
    pub fn delete(&self, id: i64) -> Result<Option<String>, String> {
        self.read(|connection| {
            let root = db::root_of(connection, id)?;
            db::delete(connection, id)?;
            Ok(root)
        })
    }

    pub fn clear(&self, root: Option<&str>) -> Result<(), String> {
        self.read(|connection| db::clear(connection, root))
    }

    /// Settings → History's view; `name` names a workspace from its root.
    pub fn status(&self, name: impl Fn(&str) -> String) -> HistoryStatus {
        let workspaces = self
            .read(db::usage)
            .unwrap_or_default()
            .into_iter()
            .map(|(root, entries, by_agents, bytes)| HistoryUsage {
                name: name(&root),
                root,
                entries,
                by_agents,
                bytes,
            })
            .collect();
        HistoryStatus {
            settings: self.settings(),
            file: self.file.display().to_string(),
            workspaces,
            error: self.error.clone(),
        }
    }
}

/// What a Kafka read's stored records are.
const KAFKA_BODY_TYPE: &str = "application/json";
const NO_BODY_MESSAGE: &str = "this entry kept no response body";

fn finish(
    root: &str,
    run_id: &str,
    live: &Live,
    draft: Draft,
    exit_code: ExitCode,
    return_code: Option<String>,
) -> Finished {
    let method = draft.sent.as_ref().map(|sent| match sent {
        SentRequest::Http { method, .. } => method.clone(),
        SentRequest::Grpc { .. } => GRPC_METHOD.to_owned(),
        SentRequest::Kafka { read: Some(_), .. } => KAFKA_READ_METHOD.to_owned(),
        SentRequest::Kafka { read: None, .. } => KAFKA_METHOD.to_owned(),
        SentRequest::Sql { .. } => SQL_METHOD.to_owned(),
    });
    let duration_ms = draft
        .head
        .as_ref()
        .and_then(|head| head.timings.get(DURATION_KEY))
        .or(draft.stream_duration);
    let status: Option<Status> = draft.head.as_ref().map(|head| head.status.clone());
    let read = matches!(draft.sent, Some(SentRequest::Kafka { read: Some(_), .. }));
    let fetch = draft
        .body
        .as_ref()
        .filter(|body| body.truncated && !read)
        .map(|body| body.handle.clone());
    // A read keeps what it kept whether or not it ended well: a stopped or timed-out read
    // publishes no body, but its records are what the entry is for.
    let rows = (read && (draft.body.is_some() || !draft.kafka_messages.is_empty()))
        .then(|| draft.kafka_messages.iter().cloned().collect());
    let body = if read {
        None
    } else {
        draft
            .body
            .as_ref()
            .map(|body| body.preview.clone().into_bytes())
    };
    Finished {
        entry: db::NewEntry {
            root: root.to_owned(),
            at: draft.at,
            run_key: live.key.clone(),
            run_id: run_id.to_owned(),
            iteration: draft.iteration,
            node_id: draft.node_id,
            name: draft.name,
            method,
            target: draft.target,
            status,
            exit_code,
            failure: draft
                .failure
                .as_ref()
                .map(|failure| failure.message.clone()),
            duration_ms,
            size: draft
                .body
                .as_ref()
                .filter(|_| !read)
                .map(|body| body.byte_length),
            environment: live.environment.clone(),
            agent: live.agent.clone(),
            via: live.via,
            detail: db::Detail {
                sent: draft.sent,
                head: draft.head,
                body: draft
                    .body
                    .as_ref()
                    .filter(|_| !read)
                    .map(|body| HistoryBody {
                        byte_length: body.byte_length,
                        stored: 0,
                        content_type: body.content_type.clone(),
                    }),
                frames: draft.frames,
                response_failure: draft.failure,
                tests: draft.tests,
                console: draft.console,
                return_code,
            },
            body,
            flow_key: live.flow.clone(),
            flow_node: draft.flow_node,
        },
        fetch,
        rows,
        settings: HistorySettings::default(),
    }
}

/// The newest of `rows` whose JSON fits in `limit`, as that JSON, and the length of all of
/// them: whole records are never cut, so what is stored always parses.
fn kafka_body(rows: &[KafkaMessageRow], limit: u64) -> (Vec<u8>, u64) {
    let json = |rows: &[KafkaMessageRow]| serde_json::to_vec_pretty(rows).unwrap_or_default();
    let whole = json(rows);
    let length = whole.len() as u64;
    if length <= limit {
        return (whole, length);
    }
    // The fewest dropped that fit: more dropped is always smaller.
    let (mut fits, mut over) = (rows.len(), 0);
    while fits - over > 1 {
        let mid = over + (fits - over) / 2;
        if json(&rows[mid..]).len() as u64 <= limit {
            fits = mid;
        } else {
            over = mid;
        }
    }
    (json(&rows[fits..]), length)
}

/// The body whole, read from the engine a window at a time up to `limit`; `None` when the
/// engine no longer holds it.
fn fetch_body(ports: &dyn Ports, root: &str, handle: &str, limit: u64) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut offset = 0;
    loop {
        let room = limit.saturating_sub(bytes.len() as u64);
        if room == 0 {
            return Some(bytes);
        }
        let window = ports.body(root, handle, offset, room.min(FETCH_WINDOW_BYTES))?;
        bytes.extend_from_slice(window.text.as_bytes());
        if window.eof || window.next_offset <= offset {
            return Some(bytes);
        }
        offset = window.next_offset;
    }
}

/// `bytes` cut to at most `limit`, on a codepoint boundary.
fn cut(mut bytes: Vec<u8>, limit: u64) -> Vec<u8> {
    let Ok(limit) = usize::try_from(limit) else {
        return bytes;
    };
    if bytes.len() > limit {
        let mut end = limit;
        while end > 0 && bytes[end] & 0b1100_0000 == 0b1000_0000 {
            end -= 1;
        }
        bytes.truncate(end);
    }
    bytes
}

fn record(connection: &mut Connection, finished: Finished) -> rusqlite::Result<()> {
    let Finished {
        mut entry,
        rows,
        settings,
        ..
    } = finished;
    let limit = settings.max_body_bytes;
    if let Some(rows) = rows {
        let (body, byte_length) = kafka_body(&rows, limit);
        entry.size = Some(byte_length);
        entry.detail.body = Some(HistoryBody {
            byte_length,
            stored: body.len() as u64,
            content_type: Some(KAFKA_BODY_TYPE.to_owned()),
        });
        entry.body = Some(body);
    } else if let Some(body) = entry.body.take() {
        let body = cut(body, limit);
        if let Some(meta) = entry.detail.body.as_mut() {
            meta.stored = body.len() as u64;
        }
        entry.body = Some(body);
    }
    db::insert(connection, &entry)?;
    db::retain(connection, &entry.root, &settings)?;
    Ok(())
}

/// The writer: every change to the file happens here, in arrival order, off the threads that
/// deliver engine pushes and answer the window.
fn write(db: &Mutex<Connection>, ports: &dyn Ports, jobs: &Receiver<Job>) {
    for job in jobs {
        let (root, written) = match job {
            Job::Record(finished) => {
                let root = finished.entry.root.clone();
                // The body is read from the engine before the file is locked: a slow engine
                // never holds up the window's reads.
                let mut finished = *finished;
                if let Some(handle) = finished.fetch.take()
                    && let Some(whole) =
                        fetch_body(ports, &root, &handle, finished.settings.max_body_bytes)
                {
                    finished.entry.body = Some(whole);
                }
                (Some(root), record(&mut lock(db), finished).map(|()| true))
            }
            Job::Attribute { root, key, agent } => {
                let changed = db::attribute(&lock(db), &key, &agent).map(|rows| rows > 0);
                (Some(root), changed)
            }
            Job::FlowStart(run) => {
                let root = run.root.clone();
                (Some(root), flow_db::start(&lock(db), &run).map(|()| true))
            }
            Job::FlowEvents { key, events } => {
                if let Err(error) = flow_db::events(&mut lock(db), &key, &events) {
                    ports.note(&format!("history could not be written: {error}"));
                }
                continue;
            }
            Job::FlowPacket {
                root,
                key,
                id,
                bytes,
                preview,
                handle,
                limit,
            } => {
                let data = handle
                    .and_then(|handle| fetch_body(ports, &root, &handle, limit))
                    .map_or_else(|| preview.into_bytes(), |whole| cut(whole, limit));
                if let Err(error) = flow_db::packet(&lock(db), &key, id, bytes, &data) {
                    ports.note(&format!("history could not be written: {error}"));
                }
                continue;
            }
            Job::FlowEnd {
                root,
                key,
                end,
                settings,
            } => {
                let ended = flow_db::end(&lock(db), &root, &key, &end, &settings, now());
                (Some(root), ended.map(|()| true))
            }
            Job::AttributeFlow { root, key, agent } => {
                let changed = flow_db::attribute(&lock(db), &key, &agent).map(|rows| rows > 0);
                (Some(root), changed)
            }
            Job::MoveFlows { root, moves } => {
                let changed =
                    flow_db::move_files(&mut lock(db), &root, &moves).map(|rows| rows > 0);
                (Some(root), changed)
            }
            Job::Mock {
                root,
                session,
                via,
                call,
            } => {
                let mut connection = lock(db);
                let written = mock_db::insert(&mut connection, &root, &session, via, &call)
                    .and_then(|_| mock_db::retain(&connection, &root))
                    .map(|_| true);
                (Some(root), written)
            }
            Job::MockState { root, change } => {
                if let Err(error) = mock_db::change_state(&lock(db), &root, &change) {
                    ports.note(&format!("history could not be written: {error}"));
                }
                continue;
            }
            Job::Activity(activity) => {
                let shown = db::on_timeline(&activity);
                let root = activity.root.clone();
                (
                    root,
                    db::insert_activity(&lock(db), &activity).map(|()| shown),
                )
            }
            #[cfg(test)]
            Job::Flush(done) => {
                let _ = done.send(());
                continue;
            }
        };
        match written {
            Ok(true) => ports.changed(root.as_deref()),
            Ok(false) => {}
            Err(error) => ports.note(&format!("history could not be written: {error}")),
        }
    }
}

#[cfg(test)]
mod flow_tests;
#[cfg(test)]
mod tests;
