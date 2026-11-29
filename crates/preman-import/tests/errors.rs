//! Every recorded failure replayed for its text, details and exit code: `rust-anything diff`
//! compares only that a case threw. `tests/errors.jsonl` is written by the original
//! (`record/errors.mjs`).

use core_errors_rs::PremanError;
use serde_json::Value;

use core_import_rs::port::{curl, grpcurl, shell};

const ERRORS: &str = include_str!("errors.jsonl");

fn words(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|items| {
            items
                .iter()
                .map(|item| item.as_str().unwrap_or_default().to_owned())
                .collect()
        })
        .unwrap_or_default()
}

fn run(name: &str, args: &[Value]) -> Result<(), PremanError> {
    match name {
        "splitWords" => shell::split_words(args[0].as_str().unwrap_or_default()).map(drop),
        "parseCurl" => curl::parse_curl(&words(&args[0])).map(drop),
        "parseGrpcurl" => grpcurl::parse_grpcurl(&words(&args[0])).map(drop),
        other => panic!("no replay for {other}"),
    }
}

#[test]
fn given_each_recorded_failure_when_replayed_then_message_details_and_exit_code_match() {
    let mut checked = 0;
    for line in ERRORS.lines().filter(|line| !line.trim().is_empty()) {
        let row: Value = serde_json::from_str(line).unwrap_or_else(|e| panic!("{e}: {line}"));
        let name = row["fn"].as_str().unwrap_or_default();
        let args = row["args"].as_array().cloned().unwrap_or_default();
        let expected = &row["error"];
        let Err(error) = run(name, &args) else {
            panic!("{name} did not fail: {line}");
        };
        assert_eq!(expected["preman"], true, "{line}");
        assert_eq!(expected["message"], error.message, "{line}");
        assert_eq!(
            expected["details"],
            serde_json::json!(error.details),
            "{line}"
        );
        assert_eq!(expected["exitCode"], error.exit_code as i32, "{line}");
        checked += 1;
    }
    assert_eq!(checked, 185);
}
