//! `main/resources.ts`: what the app costs, read by the shell, which outlives every other process
//! it owns (repo ADR 040: the sampler holds a thread only between `watch(true)` and
//! `watch(false)`, so the idle app is not measured by its own measuring).
//!
//! Electron reads `app.getAppMetrics()`; Tauri has no such call, so the shell reads the system's
//! process table: itself (Main), every engine process it spawned (Engine — <workspace>), and the
//! webview's processes. On Linux and Windows those are the shell's descendants. On macOS WebKit
//! runs them as XPC services whose parent is launchd, so they are found by name and counted as
//! this app's when they started after the shell did; another WebKit app launched later would be
//! counted too, which the tab's hint says.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use protocol::session::{ProcessReading, ResourceSample};
use sysinfo::{Pid, Process, ProcessRefreshKind, ProcessesToUpdate, System};
use tauri::{AppHandle, Emitter, Runtime};

use crate::engine_host::ENGINE_HOST_FLAG;

/// `resourceSample`: one reading a second while the tab is open.
pub const SAMPLE_EVENT: &str = "resource-sample";
/// `SAMPLE_INTERVAL_MS`: the width of the window each CPU percentage averages over.
const SAMPLE_INTERVAL: Duration = Duration::from_secs(1);
const MAIN_LABEL: &str = "Main";
const WINDOW_LABEL: &str = "Window";
const ENGINE_LABEL_PREFIX: &str = "Engine — ";
const BYTES_PER_KB: f64 = 1024.0;
/// The webview's page process: WebKitGTK's on Linux, WebView2's on Windows.
const WINDOW_PROCESSES: [&str; 2] = ["WebKitWebProcess", "msedgewebview2"];
/// WebKit's XPC services, and what this app calls each: `com.apple.WebKit.WebContent` is the
/// page, the one Electron calls the window.
const WEBKIT_PREFIX: &str = "com.apple.WebKit.";
const WEBKIT_NAMES: [(&str, &str); 3] = [
    ("WebContent", WINDOW_LABEL),
    ("Networking", "Network Service"),
    ("GPU", "GPU"),
];
/// Rows are ordered by what they are, then by pid, never by what they cost.
const RANK_MAIN: u8 = 0;
const RANK_WINDOW: u8 = 1;
const RANK_ENGINE: u8 = 2;
const RANK_OTHER: u8 = 4;

/// One process of the app, before it is a row.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub pid: u32,
    pub label: String,
    rank: u8,
}

fn name_of(process: &Process) -> String {
    process.name().to_string_lossy().into_owned()
}

/// What a process is to this app, or `None` when it is not this app's.
fn classify(process: &Process, shell: Pid, shell_started: u64, ancestors: &dyn Fn(&Process) -> bool) -> Option<Found> {
    // Linux lists every thread as a task beside its process, with the process's command line, so
    // without this one engine is a row per thread.
    if process.thread_kind().is_some() {
        return None;
    }
    let pid = process.pid().as_u32();
    if process.pid() == shell {
        return Some(Found {
            pid,
            label: MAIN_LABEL.to_owned(),
            rank: RANK_MAIN,
        });
    }
    let args: Vec<String> = process
        .cmd()
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    if ancestors(process) {
        if let Some(root) = engine_root(&args) {
            let name = Path::new(root)
                .file_name()
                .map_or_else(|| root.to_owned(), |name| name.to_string_lossy().into_owned());
            return Some(Found {
                pid,
                label: format!("{ENGINE_LABEL_PREFIX}{name}"),
                rank: RANK_ENGINE,
            });
        }
        let name = name_of(process);
        let window = is_window(&name, &args);
        return Some(Found {
            pid,
            label: if window { WINDOW_LABEL.to_owned() } else { name },
            rank: if window { RANK_WINDOW } else { RANK_OTHER },
        });
    }
    webkit_label(&name_of(process))
        .filter(|_| cfg!(target_os = "macos") && process.start_time() >= shell_started)
        .map(|(label, rank)| Found {
            pid,
            label: label.to_owned(),
            rank,
        })
}

fn engine_root(args: &[String]) -> Option<&str> {
    let at = args.iter().position(|arg| arg == ENGINE_HOST_FLAG)?;
    args.get(at + 1).map(String::as_str)
}

/// Linux names a process by its first 15 bytes (`WebKitWebProces`), so the executable in the
/// command line is read too.
fn is_window(name: &str, args: &[String]) -> bool {
    let executable = args
        .first()
        .and_then(|first| Path::new(first).file_name())
        .map(|file| file.to_string_lossy());
    WINDOW_PROCESSES
        .iter()
        .any(|window| name.contains(window) || executable.as_deref().is_some_and(|file| file.contains(window)))
}

fn webkit_label(name: &str) -> Option<(&'static str, u8)> {
    let service = name.strip_prefix(WEBKIT_PREFIX)?;
    WEBKIT_NAMES
        .iter()
        .find(|(prefix, _)| service.starts_with(prefix))
        .map(|(_, label)| {
            (
                *label,
                if *label == WINDOW_LABEL {
                    RANK_WINDOW
                } else {
                    RANK_OTHER
                },
            )
        })
}

struct Reader {
    system: System,
    shell: Pid,
    /// The highest memory seen per pid since the app started watching: sysinfo has no peak.
    peaks: HashMap<u32, f64>,
}

impl Reader {
    fn new() -> Self {
        Self {
            system: System::new(),
            shell: Pid::from_u32(std::process::id()),
            peaks: HashMap::new(),
        }
    }

    fn refresh(&mut self) {
        self.system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing()
                .with_cpu()
                .with_memory()
                .with_cmd(sysinfo::UpdateKind::OnlyIfNotSet),
        );
    }

    fn read(&mut self) -> Vec<ProcessReading> {
        self.refresh();
        let processes = self.system.processes();
        let shell = self.shell;
        let shell_started = processes.get(&shell).map_or(0, Process::start_time);
        let descends = |process: &Process| {
            let mut parent = process.parent();
            while let Some(pid) = parent {
                if pid == shell {
                    return true;
                }
                parent = processes.get(&pid).and_then(Process::parent);
            }
            false
        };
        let mut found: Vec<(Found, &Process)> = processes
            .values()
            .filter_map(|process| classify(process, shell, shell_started, &descends).map(|found| (found, process)))
            .collect();
        found.sort_by_key(|(found, _)| (found.rank, found.pid));
        let readings: Vec<ProcessReading> = found
            .into_iter()
            .map(|(found, process)| {
                let memory_kb = process.memory() as f64 / BYTES_PER_KB;
                let peak = self.peaks.entry(found.pid).or_insert(memory_kb);
                *peak = peak.max(memory_kb);
                ProcessReading {
                    pid: found.pid,
                    label: found.label,
                    cpu_percent: f64::from(process.cpu_usage()),
                    memory_kb,
                    peak_memory_kb: *peak,
                }
            })
            .collect();
        let alive: Vec<u32> = readings.iter().map(|reading| reading.pid).collect();
        self.peaks.retain(|pid, _| alive.contains(pid));
        readings
    }
}

fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_millis() as f64)
}

/// `createResourceSampler`. Each `watch(true)` starts one sampling thread; `watch(false)` (or a
/// later `watch(true)` after it) ends it at its next wake, by generation.
pub struct Sampler {
    emit: Arc<dyn Fn(ResourceSample) + Send + Sync>,
    generation: Arc<AtomicU64>,
    watching: Mutex<bool>,
    reader: Arc<Mutex<Option<Reader>>>,
}

impl Sampler {
    pub fn new<R: Runtime>(app: AppHandle<R>) -> Self {
        Self {
            emit: Arc::new(move |sample| {
                let _ = app.emit(SAMPLE_EVENT, sample);
            }),
            generation: Arc::default(),
            watching: Mutex::new(false),
            reader: Arc::default(),
        }
    }

    /// Idempotent both ways: the tab can remount without stacking threads.
    pub fn watch(&self, watching: bool) {
        let mut on = self.watching.lock().unwrap_or_else(PoisonError::into_inner);
        if *on == watching {
            return;
        }
        *on = watching;
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        if !watching {
            return;
        }
        let (emit, current, reader) = (self.emit.clone(), self.generation.clone(), self.reader.clone());
        std::thread::spawn(move || {
            let mut slot = reader.lock().unwrap_or_else(PoisonError::into_inner);
            let reader = slot.get_or_insert_with(Reader::new);
            // Taken and thrown away: a percentage is an average since the last reading, and the
            // first after a gap would average over the gap.
            reader.refresh();
            loop {
                std::thread::sleep(SAMPLE_INTERVAL);
                if current.load(Ordering::SeqCst) != generation {
                    return;
                }
                emit(ResourceSample {
                    taken_at: now_ms(),
                    processes: reader.read(),
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_engine_arguments_when_read_then_the_root_is_the_one_after_the_flag() {
        let args = [
            "preman".to_owned(),
            ENGINE_HOST_FLAG.to_owned(),
            "/w/payments".to_owned(),
        ];
        assert_eq!(engine_root(&args), Some("/w/payments"));
        assert_eq!(engine_root(&args[..1]), None);
    }

    #[test]
    fn given_a_name_cut_to_fifteen_bytes_when_its_command_names_the_web_process_then_it_is_the_window() {
        let args = [
            "/usr/lib/aarch64-linux-gnu/webkit2gtk-4.1/WebKitWebProcess".to_owned(),
            "7".to_owned(),
        ];
        assert!(is_window("WebKitWebProces", &args));
        assert!(is_window("msedgewebview2.exe", &[]));
        assert!(!is_window(
            "WebKitNetworkPr",
            &["/usr/lib/WebKitNetworkProcess".to_owned()]
        ));
    }

    #[test]
    fn given_webkit_services_when_named_then_the_page_is_the_window() {
        assert_eq!(
            webkit_label("com.apple.WebKit.WebContent"),
            Some((WINDOW_LABEL, RANK_WINDOW))
        );
        assert_eq!(
            webkit_label("com.apple.WebKit.Networking"),
            Some(("Network Service", RANK_OTHER))
        );
        assert_eq!(webkit_label("Safari"), None);
    }

    #[test]
    fn given_this_process_when_read_then_main_comes_first_with_memory() {
        let mut reader = Reader::new();
        reader.refresh();
        let rows = reader.read();
        let main = rows.first().unwrap();
        assert_eq!(main.label, MAIN_LABEL);
        assert_eq!(main.pid, std::process::id());
        assert!(main.memory_kb > 0.0 && main.peak_memory_kb >= main.memory_kb);
    }
}
