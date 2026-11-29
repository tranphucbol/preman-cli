//! Port of `files.ts` and `inherit.ts`: reading a file a request names, kept inside the
//! working directory, and the auth a request inherits.

use core_errors_rs::PremanError;
use core_yaml_rs::Value;
use serde::Serialize;

use super::collections::RequestEntry;
use super::definitions::{GroupDefinition, GroupKind};
use super::path::{self, SEP};
use super::text::io_message;

const ESCAPE_HINT: &str = "pass --insecure-file-read to allow it";

/// `fileReader`: the TypeScript's pair of closures as a value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileReader {
    working_dir: String,
    allow_outside: bool,
}

fn realpath(candidate: &str) -> Result<String, String> {
    std::fs::canonicalize(candidate)
        .map(|p| p.to_string_lossy().into_owned())
        .map_err(|e| realpath_failure(candidate, &e))
}

/// `realpathSync` walks the path one part at a time, `lstat`ing each, so its error names the
/// first part that is not there (after the links before it are followed), not the whole path.
fn realpath_failure(candidate: &str, error: &std::io::Error) -> String {
    let mut current = std::path::PathBuf::new();
    for part in std::path::Path::new(candidate).components() {
        let next = current.join(part);
        if let Err(e) = std::fs::symlink_metadata(&next) {
            return io_message(&e, "lstat", &next.to_string_lossy());
        }
        current = std::fs::canonicalize(&next).unwrap_or(next);
    }
    io_message(error, "lstat", candidate)
}

impl FileReader {
    pub fn new(working_dir: &str, allow_outside: bool) -> Result<FileReader, PremanError> {
        let working_dir = realpath(&path::resolve1(working_dir)).map_err(|cause| {
            PremanError::new(format!(
                "working directory \"{working_dir}\" could not be resolved"
            ))
            .with_details([cause])
        })?;
        Ok(FileReader {
            working_dir,
            allow_outside,
        })
    }

    pub fn working_dir(&self) -> &str {
        &self.working_dir
    }

    /// `resolve(src, label)`: the real path, refused outside the working directory.
    pub fn resolve(&self, src: &str, label: &str) -> Result<String, PremanError> {
        let candidate = if path::is_absolute(src) {
            src.to_string()
        } else {
            path::resolve(&[&self.working_dir, src])
        };
        let real = realpath(&candidate).map_err(|cause| {
            PremanError::new(format!("{label} file \"{src}\" could not be resolved"))
                .with_details([cause])
        })?;
        let from_root = path::relative(&self.working_dir, &real);
        let outside = from_root == ".."
            || from_root.starts_with(&format!("..{SEP}"))
            || path::is_absolute(&from_root);
        if outside && !self.allow_outside {
            return Err(PremanError::new(format!(
                "{label} file \"{src}\" is outside the working directory"
            ))
            .with_details([
                format!("working directory: {}", self.working_dir),
                ESCAPE_HINT.into(),
            ]));
        }
        Ok(real)
    }

    /// `read(src, label)`: the bytes of a regular file.
    pub fn read(&self, src: &str, label: &str) -> Result<Vec<u8>, PremanError> {
        let real = self.resolve(src, label)?;
        let stats = std::fs::metadata(&real).map_err(|e| {
            PremanError::new(format!("{label} file \"{src}\" could not be inspected"))
                .with_details([io_message(&e, "stat", &real)])
        })?;
        if !stats.is_file() {
            return Err(PremanError::new(format!(
                "{label} file \"{src}\" is not a regular file"
            )));
        }
        std::fs::read(&real).map_err(|e| {
            PremanError::new(format!("{label} file \"{src}\" could not be read"))
                .with_details([io_message(&e, "open", &real)])
        })
    }
}

/// `scripts/chain.ts`'s `ScriptLevel`. It lives here, below the scripts port, so that an
/// inherited auth and an inherited script carry one origin type (core-scripts-rs re-exports it).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ScriptLevel {
    Collection,
    Folder,
    Request,
}

impl ScriptLevel {
    pub fn name(self) -> &'static str {
        match self {
            ScriptLevel::Collection => "collection",
            ScriptLevel::Folder => "folder",
            ScriptLevel::Request => "request",
        }
    }
}

/// `scripts/chain.ts`'s `ScriptOrigin`: `request`, or the collection or folder it inherits.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ScriptOrigin {
    pub level: ScriptLevel,
    /// `collection payment`, `folder ZAS`, `request`.
    pub label: String,
}

impl ScriptOrigin {
    /// `REQUEST_ORIGIN`.
    pub fn request() -> Self {
        ScriptOrigin {
            level: ScriptLevel::Request,
            label: ScriptLevel::Request.name().into(),
        }
    }

    /// `originOf` for a group of this kind and name: `{ level: kind, label: "<kind> <name>" }`.
    pub fn of(kind: GroupKind, name: &str) -> Self {
        let level = match kind {
            GroupKind::Collection => ScriptLevel::Collection,
            GroupKind::Folder => ScriptLevel::Folder,
        };
        ScriptOrigin {
            level,
            label: format!("{} {name}", level.name()),
        }
    }

    /// Anything but the request's own.
    pub fn inherited(&self) -> bool {
        self.level != ScriptLevel::Request
    }
}

/// `REQUEST_ORIGIN`.
pub fn request_origin() -> ScriptOrigin {
    ScriptOrigin::request()
}

/// `originOf`.
pub fn origin_of(group: &GroupDefinition) -> ScriptOrigin {
    ScriptOrigin::of(group.kind, &group.name)
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedAuth {
    pub auth: Value,
    pub origin: ScriptOrigin,
}

/// `resolveAuth`: the request's own block, else the nearest ancestor's.
pub fn resolve_auth(entry: &RequestEntry, request_auth: Option<&Value>) -> Option<ResolvedAuth> {
    if let Some(auth) = request_auth {
        return Some(ResolvedAuth {
            auth: auth.clone(),
            origin: request_origin(),
        });
    }
    entry.ancestors.iter().rev().find_map(|ancestor| {
        ancestor.auth.as_ref().map(|auth| ResolvedAuth {
            auth: auth.clone(),
            origin: origin_of(ancestor),
        })
    })
}
