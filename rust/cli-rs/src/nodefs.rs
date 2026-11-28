//! `readFileSync` and `writeFileSync` as Node reports their failures: the text after a
//! `could not read` or `could not write` is preman's to keep (ADR-003), so it reads like libuv's.

use std::io::{ErrorKind, Read, Write};

/// libuv's error code alone, as `spawnSync` puts it in its message.
pub fn code(error: &std::io::Error) -> String {
    match describe(error) {
        Some((code, _)) => code.to_string(),
        None => error.to_string(),
    }
}

/// libuv's `<code>: <description>, <syscall>[ '<path>']`.
pub fn message(error: &std::io::Error, syscall: &str, path: Option<&str>) -> String {
    match describe(error) {
        Some((code, description)) => format!("{code}: {description}, {syscall}{}", quoted(path)),
        None => format!("{error}, {syscall}{}", quoted(path)),
    }
}

fn describe(error: &std::io::Error) -> Option<(&'static str, &'static str)> {
    Some(match error.kind() {
        ErrorKind::NotFound => ("ENOENT", "no such file or directory"),
        ErrorKind::PermissionDenied => ("EACCES", "permission denied"),
        ErrorKind::IsADirectory => ("EISDIR", "illegal operation on a directory"),
        ErrorKind::NotADirectory => ("ENOTDIR", "not a directory"),
        ErrorKind::AlreadyExists => ("EEXIST", "file already exists"),
        ErrorKind::InvalidFilename => ("ENAMETOOLONG", "name too long"),
        ErrorKind::ReadOnlyFilesystem => ("EROFS", "read-only file system"),
        ErrorKind::StorageFull => ("ENOSPC", "no space left on device"),
        _ => return None,
    })
}

fn quoted(path: Option<&str>) -> String {
    path.map_or(String::new(), |p| format!(" '{p}'"))
}

/// `readFileSync(path, "utf8")`: the bytes, malformed UTF-8 as U+FFFD.
pub fn read_file(path: &str) -> Result<String, String> {
    let mut file = std::fs::File::open(path).map_err(|e| message(&e, "open", Some(path)))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|e| message(&e, "read", None))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// `readFileSync(0, "utf8")`.
pub fn read_stdin() -> Result<String, String> {
    let mut bytes = Vec::new();
    std::io::stdin()
        .lock()
        .read_to_end(&mut bytes)
        .map_err(|e| message(&e, "read", None))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// `writeFileSync(path, content)`.
pub fn write_file(path: &str, content: &str) -> Result<(), String> {
    let mut file = std::fs::File::create(path).map_err(|e| message(&e, "open", Some(path)))?;
    file.write_all(content.as_bytes())
        .map_err(|e| message(&e, "write", None))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_missing_and_directory_paths_when_read_then_messages_match_node() {
        assert_eq!(
            read_file("/nonexistent/x").err().unwrap_or_default(),
            "ENOENT: no such file or directory, open '/nonexistent/x'"
        );
        let dir = std::env::temp_dir();
        let dir = dir.to_string_lossy();
        assert_eq!(
            read_file(&dir).err().unwrap_or_default(),
            "EISDIR: illegal operation on a directory, read"
        );
        assert_eq!(
            write_file(&dir, "x").err().unwrap_or_default(),
            format!("EISDIR: illegal operation on a directory, open '{dir}'")
        );
    }
}
