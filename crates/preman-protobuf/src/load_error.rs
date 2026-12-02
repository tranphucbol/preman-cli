//! Why a `.proto` did not load, in a form a person can act on: where the loader stopped (line
//! and column, led by the file when that is an import), and for an import that is not there, the
//! file under an import root it most likely meant.

use std::fmt;
use std::path::{Path, PathBuf};

use miette::Diagnostic;
use protox::Error;

/// How far apart two import paths may be for one to be suggested for the other.
const SUGGEST_DISTANCE: usize = 2;
/// How deep and how wide the suggestion walk goes under one import root: a root can be a whole
/// repository, and a typo must not cost a full scan of it.
const WALK_DEPTH: usize = 8;
const WALK_FILES: usize = 5_000;
const PROTO_EXTENSION: &str = "proto";

/// A failed `load_proto_file`. `Display` is the message: the loader's own text, led by the place
/// it points at when it points at one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtoLoadError {
    pub message: String,
    /// The file the loader stopped in, as a path on disk when it was read from one.
    pub file: Option<String>,
    /// 1-based, as editors count.
    pub line: Option<u32>,
    pub column: Option<u32>,
    /// The file or import was not found under any import root (and not a parse or check error).
    pub not_found: bool,
    /// The import that was not found, as it was written.
    pub missing_import: Option<String>,
    /// For a missing import: the name of a file that exists under an import root and is close to
    /// it (same file name, or a small edit away).
    pub suggestion: Option<String>,
}

impl fmt::Display for ProtoLoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ProtoLoadError {}

impl From<ProtoLoadError> for String {
    fn from(error: ProtoLoadError) -> Self {
        error.message
    }
}

/// `error` with its place on disk: `main` is the file being loaded, `on_disk` turns a protoc file
/// name into the path it was read from; `missing` is the last import the resolver could not find,
/// and `roots` where it looked.
pub(crate) fn describe(
    error: &Error,
    main: &Path,
    on_disk: impl Fn(&str) -> Option<PathBuf>,
    missing: Option<String>,
    roots: &[PathBuf],
) -> ProtoLoadError {
    let text = error.to_string();
    let read_from = error.file().map(|name| (name, on_disk(name)));
    let in_main = read_from
        .as_ref()
        .is_some_and(|(_, path)| path.as_deref() == Some(main));
    let file = read_from.map(|(name, path)| path.map_or_else(|| name.to_owned(), |p| display(&p)));
    let (line, column) = position(error).unzip();
    // The caller already names the file it loaded, so a stop inside that file gives only the
    // position; a stop inside an import names the import.
    let message = match (&file, line, column) {
        (Some(_), Some(line), Some(column)) if in_main => {
            format!("line {line}, column {column}: {text}")
        }
        (Some(file), Some(line), Some(column)) => format!("{file}:{line}:{column}: {text}"),
        _ => text,
    };
    let not_found = error.is_file_not_found();
    let missing_import = missing.filter(|_| not_found);
    let suggestion = missing_import
        .as_deref()
        .and_then(|name| suggest(name, roots));
    ProtoLoadError {
        message,
        file,
        line,
        column,
        not_found,
        missing_import,
        suggestion,
    }
}

/// Where the first labelled span of the diagnostic starts, 1-based.
fn position(error: &Error) -> Option<(u32, u32)> {
    let source = error.source_code()?;
    let span = error.labels()?.next()?;
    let contents = source.read_span(span.inner(), 0, 0).ok()?;
    let line = u32::try_from(contents.line() + 1).ok()?;
    let column = u32::try_from(contents.column() + 1).ok()?;
    Some((line, column))
}

fn display(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// The closest `.proto` to `name` under `roots`, named relative to its root as an import would
/// name it. Same file name counts as close whatever the directories; otherwise at most
/// `SUGGEST_DISTANCE` edits. Closest wins, then the earlier root, then the earlier name.
fn suggest(name: &str, roots: &[PathBuf]) -> Option<String> {
    let wanted_file = file_name(name);
    let mut best: Option<(usize, String)> = None;
    let mut seen = Vec::new();
    for root in roots {
        if seen.contains(root) {
            continue;
        }
        seen.push(root.clone());
        for candidate in protos_under(root) {
            // The import is spelled right and only its root is missing: renaming it would be
            // the wrong fix.
            if root.join(&candidate).ends_with(name) {
                continue;
            }
            let distance = edit_distance(&candidate, name);
            let close = distance <= SUGGEST_DISTANCE || file_name(&candidate) == wanted_file;
            if close && best.as_ref().is_none_or(|(d, _)| distance < *d) {
                best = Some((distance, candidate));
            }
        }
    }
    best.map(|(_, candidate)| candidate)
}

fn file_name(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

/// Every `.proto` under `root`, `/`-separated and relative to it, in a stable order.
fn protos_under(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut pending = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<PathBuf> = entries.filter_map(|e| Some(e.ok()?.path())).collect();
        entries.sort();
        for path in entries.into_iter().rev() {
            if out.len() >= WALK_FILES {
                return out;
            }
            let hidden = path
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with('.'));
            if hidden {
                continue;
            }
            if path.is_dir() {
                if depth < WALK_DEPTH {
                    pending.push((path, depth + 1));
                }
            } else if path.extension().is_some_and(|e| e == PROTO_EXTENSION)
                && let Ok(relative) = path.strip_prefix(root)
            {
                let parts: Vec<String> = relative
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect();
                out.push(parts.join("/"));
            }
        }
    }
    out.sort();
    out
}

/// Levenshtein distance over characters.
fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = if ca == *cb {
                diagonal
            } else {
                1 + diagonal.min(above).min(row[j])
            };
            diagonal = above;
        }
    }
    row[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_two_paths_when_measured_then_counts_single_character_edits() {
        assert_eq!(edit_distance("echo/commons.proto", "echo/common.proto"), 1);
        assert_eq!(edit_distance("a", "a"), 0);
        assert_eq!(edit_distance("", "abc"), 3);
        assert_eq!(edit_distance("kitten", "sitting"), 3);
    }

    #[test]
    fn given_a_typo_under_a_root_when_suggested_then_names_the_file_as_an_import_would() {
        let dir = tempdir("suggest");
        std::fs::create_dir_all(dir.join("echo")).unwrap();
        std::fs::write(dir.join("echo/common.proto"), "").unwrap();
        std::fs::write(dir.join("echo/echo.proto"), "").unwrap();
        assert_eq!(
            suggest("echo/commons.proto", std::slice::from_ref(&dir)),
            Some("echo/common.proto".to_owned())
        );
        assert_eq!(
            suggest("other/common.proto", std::slice::from_ref(&dir)),
            Some("echo/common.proto".to_owned())
        );
        assert_eq!(
            suggest("nowhere/missing.proto", std::slice::from_ref(&dir)),
            None
        );
        // From `echo/` the import `echo/common.proto` is right; the include dir is what is missing.
        assert_eq!(suggest("echo/common.proto", &[dir.join("echo")]), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn given_a_proto_that_does_not_parse_when_loaded_then_leads_with_line_and_column_only() {
        let dir = tempdir("parse");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("bad.proto");
        std::fs::write(&file, "syntax = \"proto3\";\npackage odd;\nmessage {\n").unwrap();
        let path = file.to_string_lossy().into_owned();
        let error =
            crate::load_proto_file(&path, &[dir.to_string_lossy().into_owned()]).unwrap_err();
        assert!(
            error.message.starts_with("line 3, column 9: "),
            "{}",
            error.message
        );
        assert!(!error.message.contains(&path), "{}", error.message);
        assert_eq!(error.file.as_deref(), Some(path.as_str()));
        assert_eq!((error.line, error.column), (Some(3), Some(9)));
        assert!(!error.not_found);
        assert_eq!(error.suggestion, None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn given_an_import_with_a_typo_when_loaded_then_points_at_the_import_and_suggests() {
        let dir = tempdir("import");
        std::fs::create_dir_all(dir.join("echo")).unwrap();
        std::fs::write(dir.join("echo/common.proto"), "syntax = \"proto3\";\n").unwrap();
        let main = dir.join("echo/echo.proto");
        std::fs::write(
            &main,
            "syntax = \"proto3\";\nimport \"echo/commons.proto\";\n",
        )
        .unwrap();
        let path = main.to_string_lossy().into_owned();
        let error =
            crate::load_proto_file(&path, &[dir.to_string_lossy().into_owned()]).unwrap_err();
        assert!(error.not_found);
        assert_eq!(error.missing_import.as_deref(), Some("echo/commons.proto"));
        assert_eq!(error.suggestion.as_deref(), Some("echo/common.proto"));
        assert_eq!(error.file.as_deref(), Some(path.as_str()));
        assert_eq!(error.line, Some(2));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn given_an_import_that_does_not_parse_when_loaded_then_names_the_import_with_its_position() {
        let dir = tempdir("import-parse");
        let broken = dir.join("broken.proto");
        std::fs::write(&broken, "syntax = \"proto3\";\nmessage {\n").unwrap();
        let main = dir.join("main.proto");
        std::fs::write(&main, "syntax = \"proto3\";\nimport \"broken.proto\";\n").unwrap();
        let error = crate::load_proto_file(
            &main.to_string_lossy(),
            &[dir.to_string_lossy().into_owned()],
        )
        .unwrap_err();
        let broken = broken.to_string_lossy().into_owned();
        assert!(
            error.message.starts_with(&format!("{broken}:2:9: ")),
            "{}",
            error.message
        );
        assert_eq!(error.file.as_deref(), Some(broken.as_str()));
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn tempdir(label: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("preman-protobuf-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
}
