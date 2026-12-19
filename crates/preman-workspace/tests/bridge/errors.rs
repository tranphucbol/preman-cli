//! The original's own messages, details and exit codes, byte for byte. `rust-anything diff` only
//! checks that a recorded case throws; `tests/errors.jsonl` (from `record/errors.mjs`) says what.

use serde_json::Value;

use super::LAST_ERROR;

const CRATE_PLACEHOLDER: &str = "<crate>";
const RECORDED_KINDS: &str = "supported kinds: grpc-request, http-request";
const RUNNABLE_KINDS_NOW: &str =
    "supported kinds: grpc-request, http-request, kafka-request, sql-request";

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn optional_text(value: Option<&Value>) -> Option<String> {
    value.and_then(Value::as_str).map(str::to_owned)
}

/// The errors `yaml` raises itself, whose text the port keeps; any other text after
/// `failed to parse <file>: ` is a syntax error worded by the parser (ADR-003).
const YAML_OWN_ERRORS: &[&str] = &[
    "Map keys must be unique",
    "Source contains multiple documents",
    "Set items must all have null values",
    "Unresolved alias",
];
const PARSE_FAILURE: &str = "failed to parse ";

fn same_message(actual: &str, expected: &str) -> bool {
    if actual == expected {
        return true;
    }
    let tail = |m: &str| -> Option<(String, String)> {
        let rest = m.strip_prefix(PARSE_FAILURE)?;
        let (file, yaml) = rest.split_once(": ")?;
        Some((file.to_owned(), yaml.to_owned()))
    };
    match (tail(actual), tail(expected)) {
        (Some((a, _)), Some((e, yaml))) => {
            a == e && !YAML_OWN_ERRORS.iter().any(|own| yaml.starts_with(own))
        }
        _ => false,
    }
}

/// Runs one recorded call through the bridge surface, as `index.cjs` would.
fn call(name: &str, args: &[Value]) -> Result<(), String> {
    let arg = |i: usize| args.get(i).cloned().unwrap_or(Value::Null);
    let s = |i: usize| text(&arg(i));
    match name {
        "writeFileAtomic" => super::write_file_atomic(s(0), s(1)),
        "writeSharedLink" => {
            let options = args
                .get(3)
                .filter(|o| o.is_object() && !preman_golden::is_undefined(o));
            super::write_shared_link(s(0), s(1), s(2), options.cloned()).map(drop)
        }
        "saveEnvironmentValues" => super::save_environment_values(s(0), arg(1)),
        "parseRequestFile" => super::parse_request_file(arg(0)).map(drop),
        "parseRequestDocument" => super::parse_request_document(arg(0), arg(1)).map(drop),
        "listRequests" => super::list_requests(arg(0)).map(drop),
        "sanitiseSegment" => super::sanitise_segment(s(0)).map(drop),
        "requestPathFor" => super::request_path_for(s(0), s(1)).map(drop),
        "groupPathFor" => super::group_path_for(s(0), s(1)).map(drop),
        "environmentPathFor" => super::environment_path_for(s(0), s(1)).map(drop),
        "readRequestHeader" => super::read_request_header(s(0)).map(drop),
        "readGroupDefinition" => {
            super::read_group_definition(s(0), optional_text(args.get(1)), s(2)).map(drop)
        }
        "loadEnvironment" => super::load_environment(s(0)).map(drop),
        "loadPremanConfig" => super::load_preman_config(arg(0)).map(drop),
        "pathForPersonalId" => super::path_for_personal_id(s(0), s(1)).map(drop),
        "requireWorkspace" => super::require_workspace(s(0)).map(drop),
        "listEnvironments" => super::list_environments(arg(0)).map(drop),
        "findEnvironment" => super::find_environment(arg(0), s(1)).map(drop),
        "loadGlobals" => super::load_globals(arg(0)).map(drop),
        "listEnvironmentsIn" => super::list_environments_in(s(0)).map(drop),
        other => panic!("errors.jsonl names {other}, which this test does not call"),
    }
}

#[test]
fn given_recorded_failures_when_replayed_then_messages_details_and_exit_codes_match() {
    let _scratch = super::fresh_scratch();
    let root = env!("CARGO_MANIFEST_DIR");
    let golden =
        preman_golden::resolve(include_str!("../errors.jsonl")).replace(CRATE_PLACEHOLDER, root);
    let mut failures = Vec::new();
    let mut checked = 0;
    for line in golden.lines().filter(|l| !l.trim().is_empty()) {
        let case: Value = serde_json::from_str(line).expect("errors.jsonl is JSON");
        let name = text(&case["fn"]);
        let args = case["args"].as_array().cloned().unwrap_or_default();
        LAST_ERROR.with(|last| *last.borrow_mut() = None);
        let outcome = call(&name, &args);
        let Some(expected) = case.get("error") else {
            if let Err(error) = outcome {
                failures.push(format!("{name}{args:?}: setup failed: {error}"));
            }
            continue;
        };
        checked += 1;
        let Err(actual) = outcome else {
            failures.push(format!("{name}{args:?}: did not fail"));
            continue;
        };
        if !same_message(&actual, &text(&expected["message"])) {
            failures.push(format!(
                "{name}: message\n  want {}\n  got  {actual:?}",
                expected["message"]
            ));
            continue;
        }
        // A failure the original does not raise as a PremanError (a yaml or fs error it lets
        // through) has no details or exit code to compare.
        if expected["preman"] != Value::Bool(true) {
            continue;
        }
        let Some(error) = LAST_ERROR.with(|last| last.borrow_mut().take()) else {
            failures.push(format!("{name}: {actual:?} was not a PremanError"));
            continue;
        };
        // Record 124: kafka-request is the third kind preman runs, so the line names it.
        let details: Vec<String> = expected["details"]
            .as_array()
            .map(|d| d.iter().map(text).collect::<Vec<_>>())
            .unwrap_or_default()
            .into_iter()
            .map(|detail| {
                if detail == RECORDED_KINDS {
                    RUNNABLE_KINDS_NOW.to_owned()
                } else {
                    detail
                }
            })
            .collect();
        if error.details != details {
            failures.push(format!(
                "{name}: details\n  want {details:?}\n  got  {:?}",
                error.details
            ));
        }
        if Some(i64::from(error.exit_code.code())) != expected["exitCode"].as_i64() {
            failures.push(format!("{name}: exit code {:?}", error.exit_code));
        }
    }
    assert!(checked > 90, "only {checked} recorded failures");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
