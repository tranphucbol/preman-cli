//! Request history (record 095): every request a run sent, the window's or an agent's through
//! MCP, kept with what came back, in one SQLite file in the profile.
//!
//! The shell records it from the run events every engine pushes, the way the MCP collector
//! watches them, so no engine knows history exists and no workspace file changes. An entry is
//! written when its request ends; a body the event carried only the start of is read whole from
//! the engine first, up to the size Settings → History allows, while the engine still holds it.

mod db;

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};

use preman_runner::BodyStore;
use protocol::history::{
    HistoryAgent, HistoryBody, HistoryEntry, HistoryQuery, HistoryRow, HistorySettings, HistoryStatus, HistoryUsage,
};
use protocol::mcp::McpActivity;
use protocol::run::{
    ConsoleLine, ExitCode, ResponseBody, ResponseFailure, ResponseHead, RunEvent, SentRequest, SseFrame, Status,
    TestResult,
};
use protocol::{BodyMatch, BodyWindow, EnginePush};
use rusqlite::Connection;

/// The file, beside `state.json` in the profile.
pub const HISTORY_FILE: &str = "history.sqlite";
/// How much of a body one read from the engine asks for, while a long body is read whole.
const FETCH_WINDOW_BYTES: u64 = 1024 * 1024;
/// A streamed response's frames kept with its entry; the rest are counted, not kept.
const KEPT_FRAMES: usize = 500;
/// A request's console lines kept with its entry.
const KEPT_CONSOLE_LINES: usize = 500;
/// Runs remembered after they end, so an agent's claim that arrives late still finds its run.
const KEPT_FINISHED_RUNS: usize = 64;
/// Claims for runs whose first event has not arrived yet.
const KEPT_PENDING_CLAIMS: usize = 32;
/// The duration a completed exchange's timings carry.
const DURATION_KEY: &str = "durationMs";
const GRPC_METHOD: &str = "gRPC";
/// The MCP activity Settings → MCP shows.
pub const SHOWN_ACTIVITY: i64 = 20;

/// What history needs of the app: the engine's copy of a body, the window's environment, and a
/// way to say a workspace's history changed.
pub trait Ports: Send + Sync + 'static {
    /// A window of a body the workspace's engine holds; `None` once it no longer does.
    fn body(&self, root: &str, handle: &str, offset: u64, length: u64) -> Option<BodyWindow>;
    /// The environment the window has chosen for `root`.
    fn environment(&self, root: &str) -> Option<String>;
    /// `root`'s history changed; `None` for a change to every workspace's.
    fn changed(&self, root: Option<&str>);
    fn note(&self, line: &str);
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now() -> u64 {
    crate::store::now_ms() as u64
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
    stream_duration: Option<f64>,
    failure: Option<ResponseFailure>,
    tests: Vec<TestResult>,
    console: Vec<ConsoleLine>,
}

struct Live {
    key: String,
    agent: Option<HistoryAgent>,
    environment: Option<String>,
    drafts: HashMap<String, Draft>,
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
    /// Answered once every job before it is written.
    #[cfg(test)]
    Flush(Sender<()>),
}

pub struct History {
    file: PathBuf,
    settings: RwLock<HistorySettings>,
    db: Option<Arc<Mutex<Connection>>>,
    error: Option<String>,
    runs: Mutex<Runs>,
    jobs: Mutex<Option<Sender<Job>>>,
    ports: Arc<dyn Ports>,
}

impl History {
    /// The file in `profile`, and the thread that writes it. A file that cannot be opened leaves
    /// history off, with the reason in [`History::status`]; the app goes on without it.
    pub fn open(profile: &Path, settings: HistorySettings, ports: Arc<dyn Ports>) -> Self {
        let file = profile.join(HISTORY_FILE);
        let (db, error) = match db::open(&file) {
            Ok(connection) => (Some(Arc::new(Mutex::new(connection))), None),
            Err(error) => {
                ports.note(&format!(
                    "history is off: {} could not be opened: {error}",
                    file.display()
                ));
                (None, Some(error.to_string()))
            }
        };
        let jobs = db.as_ref().and_then(|db| {
            let (sender, receiver) = channel();
            let db = Arc::clone(db);
            let writing = Arc::clone(&ports);
            std::thread::Builder::new()
                .name("history".to_owned())
                .spawn(move || write(&db, &*writing, &receiver))
                .ok()
                .map(|_| sender)
        });
        Self {
            file,
            settings: RwLock::new(settings),
            db,
            error,
            runs: Mutex::new(Runs::default()),
            jobs: Mutex::new(jobs),
            ports,
        }
    }

    pub fn settings(&self) -> HistorySettings {
        self.settings.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn apply(&self, settings: HistorySettings) {
        if !settings.enabled {
            *lock(&self.runs) = Runs::default();
        }
        *self.settings.write().unwrap_or_else(PoisonError::into_inner) = settings;
    }

    fn enabled(&self) -> bool {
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

    /// Stops the writer once what it was given is written.
    pub fn stop(&self) {
        lock(&self.jobs).take();
    }

    /// An engine's push: run events build the entries; anything else is not history's.
    pub fn observe(&self, root: &str, push: &EnginePush) {
        if !self.enabled() {
            return;
        }
        match push {
            EnginePush::RunEvent { event } => self.event(root, event),
            EnginePush::RunDone { run_id, .. } => lock(&self.runs).finish(&(root.to_owned(), run_id.clone())),
            _ => {}
        }
    }

    fn event(&self, root: &str, event: &RunEvent) {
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
            let (agent, environment) = match claimed.and_then(|at| runs.pending.remove(at)) {
                Some((_, agent, environment)) => (Some(agent), environment),
                None => (None, None),
            };
            let environment = environment.or_else(|| self.ports.environment(root));
            runs.live.insert(
                id.clone(),
                Live {
                    key,
                    agent,
                    environment,
                    drafts: HashMap::new(),
                },
            );
        }
        let Some(live) = runs.live.get_mut(&id) else {
            return;
        };
        let Some(node_id) = event.node_id() else {
            return;
        };
        if let RunEvent::RequestStart { name, iteration, .. } = event {
            live.drafts.insert(
                node_id.to_owned(),
                Draft {
                    at: now(),
                    node_id: node_id.to_owned(),
                    name: name.clone(),
                    iteration: *iteration,
                    ..Draft::default()
                },
            );
            return;
        }
        if let RunEvent::RequestEnd {
            exit_code, return_code, ..
        } = event
        {
            if let Some(draft) = live.drafts.remove(node_id) {
                let finished = finish(root, event.run_id(), live, draft, *exit_code, return_code.clone());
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
    pub fn attribute(&self, root: &str, run_id: &str, agent: HistoryAgent, environment: Option<String>) {
        if !self.enabled() {
            return;
        }
        let id = (root.to_owned(), run_id.to_owned());
        let mut runs = lock(&self.runs);
        let key = if let Some(live) = runs.live.get_mut(&id) {
            live.agent = Some(agent.clone());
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

    fn read<T: Default>(&self, read: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T, String> {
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

    pub fn search(&self, id: i64, query: &str, limit: Option<u64>) -> Result<Vec<BodyMatch>, String> {
        let (mut store, handle) = self.held(id)?;
        store.search(&handle, query, limit).map_err(|error| error.message)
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
    });
    let duration_ms = draft
        .head
        .as_ref()
        .and_then(|head| head.timings.get(DURATION_KEY))
        .or(draft.stream_duration);
    let status: Option<Status> = draft.head.as_ref().map(|head| head.status.clone());
    let fetch = draft
        .body
        .as_ref()
        .filter(|body| body.truncated)
        .map(|body| body.handle.clone());
    let body = draft.body.as_ref().map(|body| body.preview.clone().into_bytes());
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
            failure: draft.failure.as_ref().map(|failure| failure.message.clone()),
            duration_ms,
            size: draft.body.as_ref().map(|body| body.byte_length),
            environment: live.environment.clone(),
            agent: live.agent.clone(),
            detail: db::Detail {
                sent: draft.sent,
                head: draft.head,
                body: draft.body.as_ref().map(|body| HistoryBody {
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
        },
        fetch,
        settings: HistorySettings::default(),
    }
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
        mut entry, settings, ..
    } = finished;
    let limit = settings.max_body_bytes;
    if let Some(body) = entry.body.take() {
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
                    && let Some(whole) = fetch_body(ports, &root, &handle, finished.settings.max_body_bytes)
                {
                    finished.entry.body = Some(whole);
                }
                (Some(root), record(&mut lock(db), finished).map(|()| true))
            }
            Job::Attribute { root, key, agent } => {
                let changed = db::attribute(&lock(db), &key, &agent).map(|rows| rows > 0);
                (Some(root), changed)
            }
            Job::Activity(activity) => {
                let shown = db::on_timeline(&activity);
                let root = activity.root.clone();
                (root, db::insert_activity(&lock(db), &activity).map(|()| shown))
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
mod tests;
