//! Port of `write.ts`: a plan onto disk. Only new files, each written atomically.

use core_errors_rs::{Exit, PremanError};
use core_workspace_rs::port::atomic::write_file_atomic;
use core_workspace_rs::port::path;
use core_workspace_rs::port::text::{exists, io_message};

use super::convert::FilePlan;
use super::progress::{MigrationPhase, ProgressTracker};

const OS_BOOKKEEPING: [&str; 3] = [".DS_Store", "Thumbs.db", ".localized"];
const PROGRESS_FILE_INTERVAL: usize = 25;

fn occupants(target: &str) -> Result<Vec<String>, PremanError> {
    if !exists(target) {
        return Ok(Vec::new());
    }
    let entries = std::fs::read_dir(target)
        .map_err(|e| PremanError::new(io_message(&e, "scandir", target)))?;
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| PremanError::new(io_message(&e, "scandir", target)))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !OS_BOOKKEEPING.contains(&name.as_str()) {
            names.push(name);
        }
    }
    // libuv's scandir sorts names bytewise; only the first is ever shown.
    names.sort();
    Ok(names)
}

/// `applyPlan`: refuses a target that holds anything but OS bookkeeping.
pub fn apply_plan(
    target: &str,
    plan: &FilePlan,
    progress: &dyn ProgressTracker,
) -> Result<(), PremanError> {
    let existing = occupants(target)?;
    if !existing.is_empty() {
        let held = match existing.as_slice() {
            [one] => one.clone(),
            many => format!("{} entries", many.len()),
        };
        return Err(PremanError::new(format!("{target} is not empty"))
            .with_exit_code(Exit::Cli)
            .with_details([
                format!("it already holds {held}"),
                "migration writes a new workspace; choose a directory that does not exist yet"
                    .to_owned(),
            ]));
    }

    let total = plan.files.len();
    progress.at(MigrationPhase::Writing, 0, Some(total));
    let mut written = 0;
    for file in &plan.files {
        let mut parts = vec![target];
        parts.extend(file.relative_path.split('/'));
        write_file_atomic(&path::join(&parts), &file.contents)?;
        written += 1;
        if written % PROGRESS_FILE_INTERVAL == 0 {
            progress.at(MigrationPhase::Writing, written, Some(total));
        }
    }
    progress.at(MigrationPhase::Writing, written, Some(total));
    Ok(())
}
