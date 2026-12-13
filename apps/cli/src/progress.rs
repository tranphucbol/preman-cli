//! `packages/cli/src/progress.ts`: a migration's progress on stderr.
//!
//! On a TTY one line is redrawn in place; anywhere else each phase is logged once, so a CI log
//! reads as a list of phases rather than a smear of carriage returns.

use std::io::{IsTerminal, Write};
use std::sync::{Arc, Mutex, PoisonError};

use preman_postman::progress::{MigrationPhase, MigrationProgress, MigrationReporter};

use crate::render::migrate::render_progress;

const ERASE_LINE: &str = "\x1b[2K\r";
const ASSUMED_COLUMNS: usize = 80;
const NO_COLUMNS: usize = 0;

#[derive(Default)]
struct State {
    drawn: bool,
    announced: Option<MigrationPhase>,
    limited: bool,
}

#[derive(Clone)]
pub struct ProgressWriter {
    tty: bool,
    state: Arc<Mutex<State>>,
}

fn write(chunk: &str) {
    let mut stderr = std::io::stderr().lock();
    let _ = stderr.write_all(chunk.as_bytes());
    let _ = stderr.flush();
}

fn columns() -> usize {
    match crossterm::terminal::size() {
        Ok((columns, _)) if columns > 0 => usize::from(columns),
        _ => ASSUMED_COLUMNS,
    }
}

impl ProgressWriter {
    pub fn stderr() -> Self {
        Self {
            tty: std::io::stderr().is_terminal(),
            state: Arc::default(),
        }
    }

    fn report_one(&self, progress: &MigrationProgress) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if self.tty {
            write(&format!(
                "{ERASE_LINE}{}",
                render_progress(progress, columns())
            ));
            state.drawn = true;
        } else {
            // A log line when a rate limit starts, too: a run that goes quiet for a minute in CI
            // otherwise reads as hung.
            let limited = progress.rate_limited.is_some();
            let starts_limit = limited && !state.limited;
            state.limited = limited;
            if state.announced != Some(progress.phase) || starts_limit {
                state.announced = Some(progress.phase);
                write(&format!("{}\n", render_progress(progress, NO_COLUMNS)));
            }
        }
    }

    /// Hand this to `on_progress`.
    pub fn reporter(&self) -> MigrationReporter {
        let writer = self.clone();
        Box::new(move |progress| writer.report_one(&progress))
    }

    /// Take the line back down, before whatever is printed next. Safe to call twice.
    pub fn clear(&self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.drawn {
            state.drawn = false;
            write(ERASE_LINE);
        }
    }
}
