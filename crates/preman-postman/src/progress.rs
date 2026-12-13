//! Port of `progress.ts`: what a migration reports while it runs.

use std::sync::Mutex;
use std::time::{Duration, Instant};

const PROGRESS_CALL_INTERVAL: usize = 25;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MigrationPhase {
    Connecting,
    ReadingWorkspace,
    ReadingCollections,
    ReadingEnvironments,
    Converting,
    Writing,
}

impl MigrationPhase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Connecting => "connecting",
            Self::ReadingWorkspace => "reading-workspace",
            Self::ReadingCollections => "reading-collections",
            Self::ReadingEnvironments => "reading-environments",
            Self::Converting => "converting",
            Self::Writing => "writing",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MigrationProgress {
    pub phase: MigrationPhase,
    pub done: usize,
    pub total: Option<usize>,
    pub calls: usize,
    /// While Postman's rate limit holds the reads back: how long until they are sent again.
    pub rate_limited: Option<Duration>,
}

/// `ProgressTracker`: `at` moves to a phase, `read` counts one proxy call, `rate_limited` says
/// Postman refused a call for going too fast and it waits `wait` before going again.
pub trait ProgressTracker: Send + Sync {
    fn at(&self, phase: MigrationPhase, done: usize, total: Option<usize>);
    fn read(&self);
    fn rate_limited(&self, wait: Duration);
}

/// `NO_PROGRESS`.
pub struct NoProgress;

impl ProgressTracker for NoProgress {
    fn at(&self, _: MigrationPhase, _: usize, _: Option<usize>) {}
    fn read(&self) {}
    fn rate_limited(&self, _: Duration) {}
}

pub type MigrationReporter = Box<dyn Fn(MigrationProgress) + Send + Sync>;

struct State {
    progress: MigrationProgress,
    /// When the longest pause reported so far ends.
    resume_at: Option<Instant>,
}

struct Reporting {
    report: MigrationReporter,
    state: Mutex<State>,
}

impl Reporting {
    fn update(&self, change: impl FnOnce(&mut State) -> bool) {
        let snapshot = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            change(&mut state).then_some(state.progress)
        };
        if let Some(progress) = snapshot {
            (self.report)(progress);
        }
    }
}

impl ProgressTracker for Reporting {
    fn at(&self, phase: MigrationPhase, done: usize, total: Option<usize>) {
        self.update(|state| {
            let progress = &mut state.progress;
            (progress.phase, progress.done, progress.total) = (phase, done, total);
            true
        });
    }

    /// A read answered after the pause ended clears the limit; one answered during it was already
    /// in flight and says nothing about the calls held back.
    fn read(&self) {
        self.update(|state| {
            state.progress.calls += 1;
            let resumed = state.resume_at.is_some_and(|at| Instant::now() >= at);
            if resumed {
                state.resume_at = None;
                state.progress.rate_limited = None;
            }
            resumed || state.progress.calls % PROGRESS_CALL_INTERVAL == 0
        });
    }

    fn rate_limited(&self, wait: Duration) {
        self.update(|state| {
            let now = Instant::now();
            let until = state.resume_at.map_or(now + wait, |at| at.max(now + wait));
            state.resume_at = Some(until);
            state.progress.rate_limited = Some(until - now);
            true
        });
    }
}

/// `migrationProgress`: a tracker that reports every phase change and every 25th call.
pub fn migration_progress(report: Option<MigrationReporter>) -> Box<dyn ProgressTracker> {
    match report {
        None => Box::new(NoProgress),
        Some(report) => Box::new(Reporting {
            report,
            state: Mutex::new(State {
                progress: MigrationProgress {
                    phase: MigrationPhase::Connecting,
                    done: 0,
                    total: None,
                    calls: 0,
                    rate_limited: None,
                },
                resume_at: None,
            }),
        }),
    }
}
