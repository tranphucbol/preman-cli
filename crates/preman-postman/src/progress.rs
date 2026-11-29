//! Port of `progress.ts`: what a migration reports while it runs.

use std::sync::Mutex;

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
}

/// `ProgressTracker`: `at` moves to a phase, `read` counts one proxy call.
pub trait ProgressTracker: Send + Sync {
    fn at(&self, phase: MigrationPhase, done: usize, total: Option<usize>);
    fn read(&self);
}

/// `NO_PROGRESS`.
pub struct NoProgress;

impl ProgressTracker for NoProgress {
    fn at(&self, _: MigrationPhase, _: usize, _: Option<usize>) {}
    fn read(&self) {}
}

pub type MigrationReporter = Box<dyn Fn(MigrationProgress) + Send + Sync>;

struct Reporting {
    report: MigrationReporter,
    state: Mutex<MigrationProgress>,
}

impl Reporting {
    fn update(&self, change: impl FnOnce(&mut MigrationProgress) -> bool) {
        let snapshot = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            change(&mut state).then_some(*state)
        };
        if let Some(progress) = snapshot {
            (self.report)(progress);
        }
    }
}

impl ProgressTracker for Reporting {
    fn at(&self, phase: MigrationPhase, done: usize, total: Option<usize>) {
        self.update(|state| {
            (state.phase, state.done, state.total) = (phase, done, total);
            true
        });
    }

    fn read(&self) {
        self.update(|state| {
            state.calls += 1;
            state.calls % PROGRESS_CALL_INTERVAL == 0
        });
    }
}

/// `migrationProgress`: a tracker that reports every phase change and every 25th call.
pub fn migration_progress(report: Option<MigrationReporter>) -> Box<dyn ProgressTracker> {
    match report {
        None => Box::new(NoProgress),
        Some(report) => Box::new(Reporting {
            report,
            state: Mutex::new(MigrationProgress {
                phase: MigrationPhase::Connecting,
                done: 0,
                total: None,
                calls: 0,
            }),
        }),
    }
}
