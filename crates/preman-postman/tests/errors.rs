//! Every recorded failure replayed for its text, details and exit code: `rust-anything diff`
//! compares only that a case threw. `tests/errors.jsonl` is written by the original
//! (`record/errors.mjs`); the arguments are read the way the bridge reads them, and `$CRATE` and
//! `$REPO` stand for this checkout's crate and repository.

mod bridge;

use std::path::Path;

use preman_errors::PremanError;
use serde_json::Value;

use bridge::source_from_js;
use preman_postman::{convert, session};

const ERRORS: &str = include_str!("errors.jsonl");
const KNOWN_DIFFS: &str = include_str!("../known-diffs.jsonl");

fn checkout(text: &str) -> String {
    let crate_dir = env!("CARGO_MANIFEST_DIR");
    let repo = Path::new(crate_dir)
        .ancestors()
        .nth(2)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    text.replace("$CRATE", crate_dir).replace("$REPO", &repo)
}

fn located(value: &Value) -> Value {
    match value {
        Value::String(text) => Value::String(checkout(text)),
        Value::Array(items) => Value::Array(items.iter().map(located).collect()),
        Value::Object(map) => {
            Value::Object(map.iter().map(|(k, v)| (k.clone(), located(v))).collect())
        }
        other => other.clone(),
    }
}

fn run(name: &str, args: &[Value]) -> Result<(), PremanError> {
    match name {
        "planWorkspace" => convert::plan_workspace(&source_from_js(&args[0])).map(drop),
        "harvestToken" => {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap_or_else(|e| panic!("{e}"));
            let dir = args[0].as_str().unwrap_or_default().to_owned();
            runtime.block_on(session::harvest_token(&dir)).map(drop)
        }
        other => panic!("no replay for {other}"),
    }
}

/// `(fn, args)` of each accepted difference in `known-diffs.jsonl`; `golden.rs` proves its
/// result, so here it only has to stop failing.
fn known_differences() -> Vec<(String, Value)> {
    KNOWN_DIFFS
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let row: Value = serde_json::from_str(line).unwrap_or_else(|e| panic!("{e}: {line}"));
            let name = row["fn"].as_str().unwrap_or_default().to_owned();
            (name, row["args"].clone())
        })
        .collect()
}

#[test]
fn given_each_recorded_failure_when_replayed_then_message_details_and_exit_code_match() {
    let known = known_differences();
    let mut checked = 0;
    let mut superseded = 0;
    for line in ERRORS.lines().filter(|line| !line.trim().is_empty()) {
        let row = located(&serde_json::from_str(line).unwrap_or_else(|e| panic!("{e}: {line}")));
        let name = row["fn"].as_str().unwrap_or_default();
        let args = row["args"].as_array().cloned().unwrap_or_default();
        if known
            .iter()
            .any(|(n, a)| n == name && a == &Value::Array(args.clone()))
        {
            assert!(
                run(name, &args).is_ok(),
                "known difference still fails: {line}"
            );
            superseded += 1;
            continue;
        }
        let expected = &row["error"];
        let Err(error) = run(name, &args) else {
            panic!("{name} did not fail: {line}");
        };
        if expected["preman"] == true {
            assert_eq!(expected["message"], error.message, "{line}");
            assert_eq!(
                expected["details"],
                serde_json::json!(error.details),
                "{line}"
            );
            assert_eq!(expected["exitCode"], error.exit_code as i32, "{line}");
        } else {
            // A Node error the original lets through becomes a `PremanError` with its message;
            // the class name in front is the one thing that cannot cross.
            let text = expected["message"].as_str().unwrap_or_default();
            let message = text.split_once(": ").map_or(text, |(_, rest)| rest);
            assert_eq!(message, error.message, "{line}");
        }
        checked += 1;
    }
    assert_eq!((checked, superseded), (50, 2));
}
