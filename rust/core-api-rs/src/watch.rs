//! `api/watch.ts`: the workspace's directories watched recursively, changes batched over a
//! short quiet period and handed over as absolute paths.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use core_workspace_rs::port::path;
use core_workspace_rs::port::paths::{DOT_POSTMAN_DIR, POSTMAN_DIR};
use indexmap::IndexSet;
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};

/// `DEFAULT_DEBOUNCE_MS`: long enough to fold an editor's write-rename-chmod into one batch.
pub const DEFAULT_DEBOUNCE: Duration = Duration::from_millis(50);

/// Stops watching when dropped.
pub struct WorkspaceWatch {
    _watcher: Option<RecommendedWatcher>,
}

/// One watched directory as the caller named it and as the OS reports it.
struct Watched {
    given: String,
    real: PathBuf,
}

/// An event path in the caller's spelling: the OS reports `/private/var/...` for `/var/...`.
fn spelled(watched: &[Watched], reported: &Path) -> String {
    for dir in watched {
        if let Ok(rest) = reported.strip_prefix(&dir.real) {
            let rest = rest.to_string_lossy();
            return if rest.is_empty() {
                dir.given.clone()
            } else {
                path::join(&[&dir.given, &rest])
            };
        }
    }
    reported.to_string_lossy().into_owned()
}

/// `watchWorkspace(root, onChange, { debounceMs, onDegraded, extraDirs })`.
pub fn watch_workspace(
    root: &str,
    extra_dirs: &[String],
    debounce: Duration,
    on_change: impl Fn(Vec<String>) + Send + 'static,
    on_degraded: impl Fn(String) + Send + 'static,
) -> WorkspaceWatch {
    let candidates = [
        path::join(&[root, POSTMAN_DIR]),
        path::join(&[root, DOT_POSTMAN_DIR]),
    ];
    let watched: Vec<Watched> = candidates
        .iter()
        .chain(extra_dirs)
        .filter_map(|dir| {
            let real = std::fs::canonicalize(dir).ok()?;
            real.is_dir().then(|| Watched {
                given: dir.clone(),
                real,
            })
        })
        .collect();
    let (tx, rx) = mpsc::channel::<PathBuf>();
    let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        let Ok(event) = event else { return };
        if matches!(event.kind, EventKind::Access(_)) {
            return;
        }
        for changed in event.paths {
            let _ = tx.send(changed);
        }
    });
    let mut watcher = match watcher {
        Ok(watcher) => watcher,
        Err(e) => {
            on_degraded(format!("cannot watch {root}: {e}"));
            return WorkspaceWatch { _watcher: None };
        }
    };
    let mut watching = 0;
    for dir in &watched {
        match watcher.watch(&dir.real, RecursiveMode::Recursive) {
            Ok(()) => watching += 1,
            Err(e) => {
                on_degraded(format!(
                    "recursive watching is unavailable for {}: {e}",
                    dir.given
                ));
                match watcher.watch(&dir.real, RecursiveMode::NonRecursive) {
                    Ok(()) => watching += 1,
                    Err(e) => on_degraded(format!("cannot watch {}: {e}", dir.given)),
                }
            }
        }
    }
    if watching == 0 {
        on_degraded(format!(
            "nothing to watch under {root}; external edits will be missed"
        ));
    }
    std::thread::Builder::new()
        .name("preman-watch".into())
        .spawn(move || {
            while let Ok(first) = rx.recv() {
                let mut pending = IndexSet::new();
                pending.insert(spelled(&watched, &first));
                loop {
                    match rx.recv_timeout(debounce) {
                        Ok(next) => {
                            pending.insert(spelled(&watched, &next));
                        }
                        Err(RecvTimeoutError::Timeout) => break,
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
                on_change(pending.into_iter().collect());
            }
        })
        .ok();
    WorkspaceWatch {
        _watcher: Some(watcher),
    }
}
