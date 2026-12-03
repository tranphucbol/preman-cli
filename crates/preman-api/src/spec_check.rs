//! `preman protos --check`: compile every declared proto the way Send compiles a request's, and
//! say where each one that does not compile breaks (record 089). `preman lint` reads its
//! `grpc-method-unknown` rule through the same [`Compiled`] cache.

use std::cell::RefCell;
use std::collections::HashMap;

use preman_errors::PremanError;
use preman_grpc::schema::load_from_proto_file;
use preman_protobuf::Schema;
use preman_workspace::discover::require_workspace;
use preman_workspace::links::shared_proto_root;
use preman_workspace::resources::{Resources, load_resources_in};
use preman_workspace::text::read_utf8;
use serde::Serialize;

use crate::specs::{DeclaredSpec, IncludeDir, describe_specs_in};

const NOT_ON_DISK: &str = "is not on disk";
const RELINK_HINT: &str = "point the link at its checkout with `preman protos link";
const UNLINKED_HINT: &str = "correct the path in .postman/resources.yaml";

/// Where a compile failure points. `line` and `column` are 1-based.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CheckLocation {
    pub file: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<u32>,
    /// The text of `line` as it is on disk, for a window to show the place with a caret under
    /// it. Only the Protos pane and the method picker read it, so `preman protos --check` leaves
    /// it out and its output stays what it was.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub excerpt: Option<String>,
}

impl CheckLocation {
    /// This place with the text of its line read from disk; unchanged when there is no line or
    /// the file cannot be read.
    pub fn with_excerpt(mut self) -> Self {
        self.excerpt = self.line.and_then(|line| source_line(&self.file, line));
        self
    }
}

/// Line `line` (1-based) of `file`, without its line ending.
pub fn source_line(file: &str, line: u32) -> Option<String> {
    let index = usize::try_from(line.checked_sub(1)?).ok()?;
    let text = read_utf8(file).ok()?;
    text.lines().nth(index).map(str::to_owned)
}

/// Why one declared proto did not compile: the error Send would give for a request that names
/// it, with record 085's place and suggestion kept beside the text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CheckFailure {
    pub message: String,
    pub details: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<CheckLocation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<String>,
}

impl From<PremanError> for CheckFailure {
    fn from(error: PremanError) -> Self {
        Self {
            location: error.location().map(|at| CheckLocation {
                file: at.file.clone(),
                line: at.line,
                column: at.column,
                excerpt: None,
            }),
            suggestion: error.suggestion().map(str::to_owned),
            message: error.message,
            details: error.details,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SpecCheck {
    /// Exactly as written in `resources.yaml`.
    pub declared: String,
    /// Where that resolves on this machine.
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// Every method it defines, as `pkg.Service.Method`; empty when it failed.
    pub methods: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<CheckFailure>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpecsCheck {
    pub root: String,
    pub resources_path: String,
    pub specs: Vec<SpecCheck>,
    /// How many of `specs` did not compile; the command fails when this is not zero.
    pub failed: usize,
    /// The include dirs `.postman/preman.yaml` declares (record 090). One that is not on disk
    /// fails the command too: every proto compiled, but a teammate's may only because their
    /// tree happens to hold what the dir would have.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub include_dirs: Vec<IncludeDir>,
}

impl SpecsCheck {
    /// The declared include dirs this machine does not have.
    pub fn missing_include_dirs(&self) -> impl Iterator<Item = &IncludeDir> {
        self.include_dirs.iter().filter(|dir| !dir.exists)
    }

    /// Whether the command fails: a proto that does not compile, or an include dir not there.
    pub fn fails(&self) -> bool {
        self.failed > 0 || self.missing_include_dirs().next().is_some()
    }
}

pub fn check_specs(dir: &str) -> Result<SpecsCheck, PremanError> {
    check_specs_in(dir, &shared_proto_root())
}

pub fn check_specs_in(dir: &str, shared_root: &str) -> Result<SpecsCheck, PremanError> {
    let view = describe_specs_in(dir, shared_root)?;
    let resources = load_resources_in(&require_workspace(dir)?, shared_root)?;
    let specs: Vec<SpecCheck> = view
        .specs
        .iter()
        .map(|spec| check_spec(spec, &resources))
        .collect();
    Ok(SpecsCheck {
        failed: specs.iter().filter(|s| s.failure.is_some()).count(),
        root: view.root,
        resources_path: view.resources_path,
        specs,
        include_dirs: view.include_dirs,
    })
}

fn check_spec(spec: &DeclaredSpec, resources: &Resources) -> SpecCheck {
    let outcome = if spec.exists {
        load_from_proto_file(&spec.path, &resources.include_dirs_for(&spec.path))
            .map(|schema| schema.list_methods())
            .map_err(CheckFailure::from)
    } else {
        let hint = match &spec.link {
            Some(link) => format!("{RELINK_HINT} {link} <path-to-checkout>`"),
            None => UNLINKED_HINT.to_owned(),
        };
        Err(CheckFailure {
            message: format!("{} {NOT_ON_DISK}", spec.path),
            details: vec![hint],
            location: None,
            suggestion: None,
        })
    };
    let (methods, failure) = match outcome {
        Ok(methods) => (methods, None),
        Err(failure) => (Vec::new(), Some(failure)),
    };
    SpecCheck {
        declared: spec.declared.clone(),
        path: spec.path.clone(),
        link: spec.link.clone(),
        methods,
        failure,
    }
}

/// Protos compiled once per lint, each with the include dirs Send would give it. A proto that
/// does not compile is remembered as such, so lint asks once and leaves the reason to
/// `preman protos --check`.
pub(crate) struct Compiled {
    resources: Option<Resources>,
    schemas: RefCell<HashMap<String, Option<Schema>>>,
}

impl Compiled {
    pub(crate) fn new(resources: Option<Resources>) -> Self {
        Self {
            resources,
            schemas: RefCell::new(HashMap::new()),
        }
    }

    /// Runs `read` on the proto at `path`, compiled; `None` when it does not compile.
    pub(crate) fn with<T>(&self, path: &str, read: impl FnOnce(&Schema) -> T) -> Option<T> {
        let resources = self.resources.as_ref()?;
        let mut schemas = self.schemas.borrow_mut();
        let schema = schemas
            .entry(path.to_owned())
            .or_insert_with(|| load_from_proto_file(path, &resources.include_dirs_for(path)).ok());
        schema.as_ref().map(read)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_a_failure_with_a_place_when_converted_then_the_place_and_suggestion_are_kept() {
        let error = PremanError::new("failed to load a.proto: a.proto:3:5: boom")
            .with_details(["one"])
            .with_location(Some(preman_errors::SourceLocation {
                file: "a.proto".into(),
                line: Some(3),
                column: Some(5),
            }))
            .with_suggestion(Some("b.proto".into()));
        let failure = CheckFailure::from(error);
        assert_eq!(
            failure.location,
            Some(CheckLocation {
                file: "a.proto".into(),
                line: Some(3),
                column: Some(5),
                excerpt: None,
            })
        );
        assert_eq!(failure.suggestion.as_deref(), Some("b.proto"));
        assert_eq!(failure.details, ["one"]);
    }

    fn place(file: &str, line: Option<u32>) -> CheckLocation {
        CheckLocation {
            file: file.into(),
            line,
            column: Some(1),
            excerpt: None,
        }
    }

    #[test]
    fn given_a_place_on_a_line_when_excerpted_then_that_line_is_read_without_its_ending() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.proto");
        std::fs::write(&file, "syntax = \"proto3\";\r\n\tmessage A {\r\nlast").unwrap();
        let file = file.to_string_lossy();
        assert_eq!(
            place(&file, Some(2)).with_excerpt().excerpt.as_deref(),
            Some("\tmessage A {")
        );
        assert_eq!(
            place(&file, Some(3)).with_excerpt().excerpt.as_deref(),
            Some("last")
        );
    }

    #[test]
    fn given_a_place_with_no_line_past_the_end_or_unreadable_when_excerpted_then_there_is_none() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.proto");
        std::fs::write(&file, "one\n").unwrap();
        let file = file.to_string_lossy();
        assert_eq!(place(&file, None).with_excerpt().excerpt, None);
        assert_eq!(place(&file, Some(0)).with_excerpt().excerpt, None);
        assert_eq!(place(&file, Some(2)).with_excerpt().excerpt, None);
        assert_eq!(
            place("/no/such.proto", Some(1)).with_excerpt().excerpt,
            None
        );
    }

    #[test]
    fn given_a_place_without_an_excerpt_when_serialized_then_the_field_is_left_out() {
        let json = serde_json::to_value(place("a.proto", Some(1))).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"file": "a.proto", "line": 1, "column": 1})
        );
    }
}
