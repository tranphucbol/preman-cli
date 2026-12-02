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
use serde::Serialize;

use crate::specs::{DeclaredSpec, describe_specs_in};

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
            })
        );
        assert_eq!(failure.suggestion.as_deref(), Some("b.proto"));
        assert_eq!(failure.details, ["one"]);
    }
}
