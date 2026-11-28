//! The file system as the TypeScript reaches it.

use std::fs::FileType;

use core_errors_rs::{Exit, PremanError};
use core_workspace_rs::port::text::io_message;

/// `readdirSync(dir, { withFileTypes: true })`. libuv's scandir sorts the names with `strcmp`,
/// so the order is the bytes', not the file system's.
pub(crate) fn read_dir(dir: &str) -> Result<Vec<(String, FileType)>, PremanError> {
    let fail = |e: std::io::Error| PremanError::new(io_message(&e, "scandir", dir));
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(fail)? {
        let entry = entry.map_err(fail)?;
        let kind = entry.file_type().map_err(fail)?;
        out.push((entry.file_name().to_string_lossy().into_owned(), kind));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

pub(crate) fn is_dir(path: &str) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_dir())
}

/// The engine's `usage(message, details)`: a mistake the caller can correct, exit code 1.
pub(crate) fn usage<I, S>(message: impl Into<String>, details: I) -> PremanError
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    PremanError::new(message)
        .with_details(details)
        .with_exit_code(Exit::Cli)
}

/// A failure of the file system itself, the message Node's would carry.
pub(crate) fn io_error(e: &std::io::Error, syscall: &str, path: &str) -> PremanError {
    PremanError::new(io_message(e, syscall, path))
}
