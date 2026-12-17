//! `main/hosts.ts`: one engine process per open workspace (ADR-016), so a crash in one workspace
//! leaves the others running, and switching back to a workspace finds its engine still warm.
//!
//! A host is spawned on first use, kept while its workspace is open, reaped five minutes after it
//! was released, and respawned when it dies with a non-zero code — three times, after which it is
//! a [`HostFailure`] the window shows. Its stderr is the engine's log: each line is written to the
//! one log at the level the engine tagged it with, and the last lines are kept for the failure.

use std::collections::{BTreeSet, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use protocol::session::HostFailure;
use protocol::{EngineError, EnginePush};

use crate::diagnostics::{Diagnostics, Level, OutputTail, read_tagged_line};
use crate::engine_host::{ANSWER, CATALOG, CATALOG_ERROR, CATALOG_PUSH, ENGINE_HOST_FLAG, HostCall, HostRequest, PUSH};

pub const HOST_IDLE: Duration = Duration::from_secs(5 * 60);
pub const HOST_RESPAWN_LIMIT: u32 = 3;
/// What the example mock pins its host as; a code mock pins it by its key, never empty.
pub const EXAMPLE_MOCK: &str = "";
const SERVICE_NAME_PREFIX: &str = "preman-engine-";
const OUTPUT_PREFIX_SEPARATOR: &str = ": ";
const SPAWN_LABEL: &str = "engine host started for ";
const RESPAWN_LABEL: &str = "engine host restarted for ";
const EXIT_LABEL: &str = "engine host exited cleanly for ";
const FAILURE_DETAIL_INDENT: &str = "  ";
const NO_OUTPUT_DETAIL: &str = "the engine wrote nothing before it stopped";
const CHECK_DETAIL: &str = "check the workspace, then reopen it";
/// The renderer's `PORT_CLOSED_MESSAGE`: what a call that was waiting on a dead engine answers,
/// and what the window says when the engine it was talking to went away.
pub const STOPPED_MESSAGE: &str = "the engine stopped";
pub const STOPPED_DETAILS: [&str; 2] = ["the workspace's engine process is gone", "reopen the workspace"];
const TRANSPORT_EXIT: i32 = 2;

/// What a host says to the window.
pub enum HostEvent {
    Catalog {
        root: String,
        json: String,
    },
    Push {
        root: String,
        push: EnginePush,
    },
    /// The process the window was talking to is gone; another may already be starting.
    Stopped {
        root: String,
    },
    /// A new process took the stopped one's place: the window opens the workspace again, as
    /// Electron's renderer resumes on the new port `attach` sends it.
    Respawned {
        root: String,
    },
    Failure(HostFailure),
}

pub type Sink = Arc<dyn Fn(HostEvent) + Send + Sync>;

/// An engine's answer.
pub enum Reply {
    Json(String),
    Catalog(Vec<u8>),
    CatalogError(EngineError),
}

/// An answer line's body as what it answers; `None` for a kind that is not an answer.
pub fn reply(kind: char, body: &[u8]) -> Option<Reply> {
    Some(match kind {
        ANSWER => Reply::Json(String::from_utf8_lossy(body).into_owned()),
        CATALOG => Reply::Catalog(body.to_vec()),
        CATALOG_ERROR => match serde_json::from_slice(body) {
            Ok(error) => Reply::CatalogError(error),
            Err(_) => Reply::CatalogError(stopped()),
        },
        _ => return None,
    })
}

pub fn stopped() -> EngineError {
    EngineError {
        message: STOPPED_MESSAGE.to_owned(),
        details: STOPPED_DETAILS.iter().map(|detail| (*detail).to_owned()).collect(),
        exit_code: TRANSPORT_EXIT,
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `serviceName`: the workspace's directory name with anything unsafe as a dash.
pub fn service_name(root: &str) -> String {
    let base = std::path::Path::new(root)
        .file_name()
        .map_or_else(|| root.to_owned(), |name| name.to_string_lossy().into_owned());
    let mut name = String::from(SERVICE_NAME_PREFIX);
    let mut dashed = false;
    for character in base.chars() {
        if character.is_ascii_alphanumeric() || character == '_' || character == '-' {
            name.push(character);
            dashed = false;
        } else if !dashed {
            name.push('-');
            dashed = true;
        }
    }
    name
}

struct Process {
    stdin: ChildStdin,
    child: Arc<Mutex<Option<Child>>>,
}

struct Host {
    root: String,
    service_name: String,
    process: Mutex<Option<Process>>,
    pending: Mutex<HashMap<u64, Sender<Option<Reply>>>>,
    next_id: AtomicU64,
    /// Bumped by every open, release and loan, so a reap timer from an earlier one does nothing.
    generation: AtomicU64,
    respawns: AtomicU32,
    /// The window has this workspace open: a loan to the MCP server must not reap it.
    held: AtomicBool,
    /// The mocks running in it, keeping it past [`HOST_IDLE`] (decision 16): the example mock's
    /// [`EXAMPLE_MOCK`] and each code mock's key (record 126).
    pins: Mutex<BTreeSet<String>>,
}

struct Shared {
    exe: PathBuf,
    /// Variables every engine starts with besides the shell's own environment; `None` takes one
    /// the shell has away from them.
    env: Mutex<Vec<(String, Option<String>)>>,
    hosts: Mutex<HashMap<String, Arc<Host>>>,
    diagnostics: Arc<Diagnostics>,
    sink: Sink,
}

/// `HostRegistry`.
#[derive(Clone)]
pub struct Hosts(Arc<Shared>);

impl Hosts {
    pub fn new(exe: PathBuf, diagnostics: Arc<Diagnostics>, sink: Sink, env: Vec<(String, String)>) -> Self {
        Self(Arc::new(Shared {
            exe,
            env: Mutex::new(env.into_iter().map(|(key, value)| (key, Some(value))).collect()),
            hosts: Mutex::new(HashMap::new()),
            diagnostics,
            sink,
        }))
    }

    fn say(&self, host: &Host, level: Level, line: &str) {
        self.0
            .diagnostics
            .write(level, &format!("{}{OUTPUT_PREFIX_SEPARATOR}{line}", host.service_name));
    }

    fn ensure(&self, root: &str) -> Arc<Host> {
        let mut hosts = lock(&self.0.hosts);
        if let Some(host) = hosts.get(root) {
            return Arc::clone(host);
        }
        let host = Arc::new(Host {
            root: root.to_owned(),
            service_name: service_name(root),
            process: Mutex::new(None),
            pending: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            generation: AtomicU64::new(0),
            respawns: AtomicU32::new(0),
            held: AtomicBool::new(false),
            pins: Mutex::new(BTreeSet::new()),
        });
        hosts.insert(root.to_owned(), Arc::clone(&host));
        drop(hosts);
        self.spawn(&host);
        host
    }

    /// What engines started from now on are given for `key`; running ones keep theirs until they
    /// are closed.
    pub fn set_env(&self, key: &str, value: Option<String>) {
        let mut env = lock(&self.0.env);
        env.retain(|(known, _)| known != key);
        env.push((key.to_owned(), value));
    }

    fn spawn(&self, host: &Arc<Host>) {
        let respawns = host.respawns.load(Ordering::SeqCst);
        let mut command = Command::new(&self.0.exe);
        for (key, value) in lock(&self.0.env).iter() {
            match value {
                Some(value) => command.env(key, value),
                None => command.env_remove(key),
            };
        }
        let spawned = command
            .arg(ENGINE_HOST_FLAG)
            .arg(&host.root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        let mut child = match spawned {
            Ok(child) => child,
            Err(error) => {
                self.say(host, Level::Error, &format!("could not start the engine: {error}"));
                self.fail(host, None, Vec::new());
                return;
            }
        };
        if respawns == 0 {
            self.say(host, Level::Info, &format!("{SPAWN_LABEL}{}", host.root));
        } else {
            self.say(
                host,
                Level::Warn,
                &format!("{RESPAWN_LABEL}{} (attempt {respawns})", host.root),
            );
        }
        let (Some(stdin), Some(stdout), Some(stderr)) = (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return;
        };
        let child = Arc::new(Mutex::new(Some(child)));
        *lock(&host.process) = Some(Process {
            stdin,
            child: Arc::clone(&child),
        });
        let tail = Arc::new(Mutex::new(OutputTail::default()));
        let errors = {
            let hosts = self.clone();
            let host = Arc::clone(host);
            let tail = Arc::clone(&tail);
            std::thread::spawn(move || hosts.capture(&host, stderr, &tail))
        };
        let hosts = self.clone();
        let host = Arc::downgrade(host);
        std::thread::spawn(move || {
            hosts.read(&host, stdout);
            let _ = errors.join();
            let code = lock(&child)
                .take()
                .and_then(|mut child| child.wait().ok())
                .and_then(|status| status.code());
            if let Some(host) = host.upgrade() {
                hosts.exited(&host, code, lock(&tail).lines());
            }
        });
    }

    /// The engine's stderr, a line at a time, into the log and the tail.
    fn capture(&self, host: &Host, stderr: impl Read, tail: &Mutex<OutputTail>) {
        let mut reader = BufReader::new(stderr);
        let mut chunk = Vec::new();
        while reader.read_until(b'\n', &mut chunk).is_ok_and(|read| read > 0) {
            let lines = lock(tail).push(&String::from_utf8_lossy(&chunk));
            chunk.clear();
            for line in lines {
                let (level, message) = read_tagged_line(&line);
                self.say(host, level, message);
            }
        }
        if let Some(line) = lock(tail).flush() {
            let (level, message) = read_tagged_line(&line);
            self.say(host, level, message);
        }
    }

    /// The engine's stdout: answers to whoever is waiting, pushes to the window.
    fn read(&self, host: &Weak<Host>, stdout: impl Read) {
        let mut reader = BufReader::new(stdout);
        let mut line = Vec::new();
        while reader.read_until(b'\n', &mut line).is_ok_and(|read| read > 0) {
            if line.last() == Some(&b'\n') {
                line.pop();
            }
            let Some(host) = host.upgrade() else { return };
            self.dispatch(&host, &line);
            line.clear();
        }
    }

    fn dispatch(&self, host: &Host, line: &[u8]) {
        let Some((&kind, rest)) = line.split_first() else {
            return;
        };
        let rest = rest.strip_prefix(b" ").unwrap_or(rest);
        let kind = char::from(kind);
        if kind == CATALOG_PUSH {
            let json = String::from_utf8_lossy(rest).into_owned();
            (self.0.sink)(HostEvent::Catalog {
                root: host.root.clone(),
                json,
            });
            return;
        }
        if kind == PUSH {
            if let Ok(push) = serde_json::from_slice::<EnginePush>(rest) {
                (self.0.sink)(HostEvent::Push {
                    root: host.root.clone(),
                    push,
                });
            }
            return;
        }
        let split = rest.iter().position(|byte| *byte == b' ').unwrap_or(rest.len());
        let Some(id) = std::str::from_utf8(&rest[..split])
            .ok()
            .and_then(|id| id.parse::<u64>().ok())
        else {
            return;
        };
        let body = rest.get(split + 1..).unwrap_or_default();
        let Some(reply) = reply(kind, body) else {
            return;
        };
        if let Some(waiting) = lock(&host.pending).remove(&id) {
            let _ = waiting.send(Some(reply));
        }
    }

    fn exited(&self, host: &Arc<Host>, code: Option<i32>, tail: Vec<String>) {
        *lock(&host.process) = None;
        for (_, waiting) in lock(&host.pending).drain() {
            let _ = waiting.send(None);
        }
        let registered = lock(&self.0.hosts)
            .get(&host.root)
            .is_some_and(|current| Arc::ptr_eq(current, host));
        // A host closed or reaped was taken off the registry first, and goes without a word.
        if !registered {
            return;
        }
        if code == Some(0) {
            lock(&self.0.hosts).remove(&host.root);
            self.say(host, Level::Info, &format!("{EXIT_LABEL}{}", host.root));
            return;
        }
        // Its mock server went with it, and nothing restarts that (decision 16).
        lock(&host.pins).clear();
        (self.0.sink)(HostEvent::Stopped {
            root: host.root.clone(),
        });
        if host.respawns.load(Ordering::SeqCst) >= HOST_RESPAWN_LIMIT {
            self.fail(host, code, tail);
            return;
        }
        host.respawns.fetch_add(1, Ordering::SeqCst);
        self.spawn(host);
        (self.0.sink)(HostEvent::Respawned {
            root: host.root.clone(),
        });
    }

    fn fail(&self, host: &Host, code: Option<i32>, tail: Vec<String>) {
        lock(&self.0.hosts).remove(&host.root);
        let code = code.map_or_else(|| "null".to_owned(), |code| code.to_string());
        let mut details = vec![format!("last exit code: {code}"), CHECK_DETAIL.to_owned()];
        if tail.is_empty() {
            details.push(NO_OUTPUT_DETAIL.to_owned());
        } else {
            details.extend(tail);
        }
        let failure = HostFailure {
            root: host.root.clone(),
            message: format!("the engine for {} stopped {} times", host.root, HOST_RESPAWN_LIMIT + 1),
            details,
        };
        self.say(host, Level::Error, &failure.message);
        for detail in &failure.details {
            self.say(host, Level::Error, &format!("{FAILURE_DETAIL_INDENT}{detail}"));
        }
        (self.0.sink)(HostEvent::Failure(failure));
    }

    /// Starts `root`'s engine ahead of the window asking it anything.
    pub fn prewarm(&self, root: &str) {
        let host = self.ensure(root);
        host.held.store(true, Ordering::SeqCst);
        host.generation.fetch_add(1, Ordering::SeqCst);
    }

    /// `root` is the open workspace again: no reap.
    pub fn open(&self, root: &str) {
        self.prewarm(root);
    }

    /// `root` is no longer open: its engine stays warm for [`HOST_IDLE`], then goes.
    pub fn release(&self, root: &str) {
        let Some(host) = lock(&self.0.hosts).get(root).cloned() else {
            return;
        };
        host.held.store(false, Ordering::SeqCst);
        self.reap_later(&host);
    }

    /// `root`'s engine for a caller that is not the window (record 092): started if it is not
    /// running, and — unless the window holds it — reaped [`HOST_IDLE`] after the last loan, the
    /// way a released workspace is.
    pub fn lend(&self, root: &str) {
        let host = self.ensure(root);
        if !host.held.load(Ordering::SeqCst) {
            self.reap_later(&host);
        }
    }

    /// `root`'s engine runs the mock `mock`: it is not reaped while it does.
    pub fn pin(&self, root: &str, mock: &str) {
        if let Some(host) = lock(&self.0.hosts).get(root) {
            lock(&host.pins).insert(mock.to_owned());
            host.generation.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// That mock stopped: a host the window does not hold and that runs no other mock is reaped
    /// like a released one.
    pub fn unpin(&self, root: &str, mock: &str) {
        let Some(host) = lock(&self.0.hosts).get(root).cloned() else {
            return;
        };
        let emptied = {
            let mut pins = lock(&host.pins);
            pins.remove(mock) && pins.is_empty()
        };
        if emptied && !host.held.load(Ordering::SeqCst) {
            self.reap_later(&host);
        }
    }

    /// The mocks `root`'s engine runs, as far as their last state pushes said.
    pub fn pins(&self, root: &str) -> Vec<String> {
        lock(&self.0.hosts)
            .get(root)
            .map(|host| lock(&host.pins).iter().cloned().collect())
            .unwrap_or_default()
    }

    fn reap_later(&self, host: &Arc<Host>) {
        let generation = host.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let hosts = self.clone();
        let host = Arc::downgrade(host);
        std::thread::spawn(move || {
            std::thread::sleep(HOST_IDLE);
            if let Some(host) = host.upgrade()
                && host.generation.load(Ordering::SeqCst) == generation
                && lock(&host.pins).is_empty()
            {
                hosts.close(&host);
            }
        });
    }

    fn close(&self, host: &Arc<Host>) {
        let removed = {
            let mut hosts = lock(&self.0.hosts);
            let registered = hosts.get(&host.root).is_some_and(|current| Arc::ptr_eq(current, host));
            if registered {
                hosts.remove(&host.root);
            }
            registered
        };
        if removed {
            // Closing its input is the engine's cue to stop its watcher and exit; one that does
            // not is killed once the reader sees it go.
            if let Some(process) = lock(&host.process).take() {
                drop(process.stdin);
                if let Some(child) = lock(&process.child).as_mut() {
                    let _ = child.kill();
                }
            }
        }
    }

    /// Every engine, at quit or when the environment they were started with changed.
    pub fn close_all(&self) {
        let hosts: Vec<Arc<Host>> = lock(&self.0.hosts).values().cloned().collect();
        for host in hosts {
            self.close(&host);
        }
    }

    /// Asks `root`'s engine, starting it if it is not running, and waits for the answer. `None`
    /// when the engine died before answering.
    pub fn call(&self, root: &str, call: HostCall) -> Option<Reply> {
        let host = self.ensure(root);
        let id = host.next_id.fetch_add(1, Ordering::SeqCst);
        let (sender, receiver) = channel();
        lock(&host.pending).insert(id, sender);
        let line = serde_json::to_vec(&HostRequest { id, call }).ok()?;
        let written = match lock(&host.process).as_mut() {
            Some(process) => process
                .stdin
                .write_all(&line)
                .and_then(|()| process.stdin.write_all(b"\n"))
                .and_then(|()| process.stdin.flush())
                .is_ok(),
            None => false,
        };
        if !written {
            lock(&host.pending).remove(&id);
            return None;
        }
        receiver.recv().ok().flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_a_root_when_named_then_unsafe_runs_are_one_dash() {
        assert_eq!(service_name("/w/my ws (copy)"), "preman-engine-my-ws-copy-");
        assert_eq!(
            service_name("/w/preman-live-4zYQNN"),
            "preman-engine-preman-live-4zYQNN"
        );
    }
}
