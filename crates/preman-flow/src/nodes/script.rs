//! What Evaluate, If and Condition share: the language a block picks, its code compiled when the
//! flow compiles (record 110), the truthiness a branch reads, and its tests as a request has them.

use preman_errors::PremanError;
use preman_scripts::{TestResult, TestStatus};
use serde_json::{Value, json};

use crate::engine::NodeError;
use crate::file::RawNode;
use crate::kind::text;
use crate::kind::{FieldKind, Text};
use crate::wire::FailedTest;

pub(crate) const LANGUAGE: &str = "language";
pub(crate) const TYPESCRIPT: &str = "ts";
pub(crate) const FQL: &str = "fql";
pub(crate) const TYPESCRIPT_GRAMMAR: &str = "typescript";
pub(crate) const FQL_GRAMMAR: &str = "fql";
/// The inserted variables, as Postman names them on Evaluate.
pub(crate) const VARIABLES: &str = "variables";
pub(crate) const VARIABLE_PREFIX: &str = "variables|";
/// The packet a branch passes on, readable in its expression as `data`.
pub(crate) const DATA: &str = "data";

pub(crate) static LANGUAGES: [Text; 2] = [text(TYPESCRIPT), text(FQL)];
static LANGUAGE_LABELS: [Text; 2] = [text("TypeScript"), text("FQL")];

/// The Choice field picking a block's language.
pub(crate) const LANGUAGE_FIELD: FieldKind = FieldKind::Choice {
    options: std::borrow::Cow::Borrowed(&LANGUAGES),
    labels: std::borrow::Cow::Borrowed(&LANGUAGE_LABELS),
};

/// The language `node` picks; TypeScript when it names none.
pub(crate) fn language(node: &RawNode) -> Result<&'static str, PremanError> {
    match node.config().get(LANGUAGE).and_then(Value::as_str) {
        None | Some("") | Some(TYPESCRIPT) => Ok(TYPESCRIPT),
        Some(FQL) => Err(PremanError::new(
            "FQL is not supported yet; write this block in TypeScript",
        )),
        Some(other) => Err(PremanError::new(format!(
            "language \"{other}\" is not one of {TYPESCRIPT}, {FQL}"
        ))),
    }
}

/// `source` as the script host runs it, its types stripped; `what` names it in a syntax error.
pub(crate) fn compile_code(source: &str, what: &str) -> Result<String, PremanError> {
    preman_scripts::expression::strip_types(source).map_err(|error| {
        PremanError::new(format!(
            "{what} has a syntax error at line {}, column {}: {}",
            error.line, error.column, error.message
        ))
    })
}

/// JavaScript's truthiness, on the value as it came back: `false`, `0`, `""` and `null` (which
/// `undefined` and `NaN` became) are false.
pub(crate) fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64().is_some_and(|n| n != 0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

fn status(status: TestStatus) -> &'static str {
    status.as_str()
}

/// The tests as the `tests` port carries them, as a request's packet has them.
pub(crate) fn tests_packet(tests: &[TestResult]) -> Value {
    Value::Array(
        tests
            .iter()
            .map(|test| match &test.error {
                Some(error) => {
                    json!({ "name": test.name, "status": status(test.status), "error": error })
                }
                None => json!({ "name": test.name, "status": status(test.status) }),
            })
            .collect(),
    )
}

/// The error a block with a failed `pm.test` fails with, as a request's; `None` when all passed.
pub(crate) fn tests_failed(tests: &[TestResult]) -> Option<NodeError> {
    let failed: Vec<_> = tests
        .iter()
        .filter(|test| test.status == TestStatus::Failed)
        .collect();
    let first = failed.first()?;
    Some(NodeError::TestsFailed {
        failed: u32::try_from(failed.len()).unwrap_or(u32::MAX),
        total: u32::try_from(tests.len()).unwrap_or(u32::MAX),
        first: Some(FailedTest {
            name: first.name.clone(),
            error: first.error.clone().unwrap_or_default(),
        }),
    })
}
