//! Replays tests/fixtures/converter.json, written by record/converter.mjs from
//! @grpc/proto-loader: every encode must give protobufjs's bytes or its error text, every
//! decode the text preman prints (`JSON.stringify(object, null, 2)`) or its error text.
#![expect(
    non_snake_case,
    reason = "tests are named givenX_whenY_thenZ (AGENTS.md)"
)]

use std::collections::BTreeMap;
use std::path::PathBuf;

use core_protobuf_rs::{Schema, base64, json, load_descriptor_set, load_proto_file};
use serde_json::Value;

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap_or_default())
        .collect()
}

fn schemas(recording: &Value) -> BTreeMap<String, Schema> {
    let proto_dir = fixtures().join("proto");
    let include = vec![proto_dir.to_string_lossy().into_owned()];
    let mut out = BTreeMap::new();
    for (name, file) in recording["protos"].as_object().into_iter().flatten() {
        let path = proto_dir.join(file.as_str().unwrap_or_default());
        let schema = load_proto_file(&path.to_string_lossy(), &include);
        out.insert(
            name.clone(),
            schema.unwrap_or_else(|e| panic!("{name}: {e}")),
        );
    }
    for (name, set) in recording["sets"].as_object().into_iter().flatten() {
        let bytes = base64::node_decode(set.as_str().unwrap_or_default());
        let schema = load_descriptor_set(&bytes);
        out.insert(
            name.clone(),
            schema.unwrap_or_else(|e| panic!("{name}: {e}")),
        );
    }
    out
}

#[test]
fn givenRecordedConversions_whenReplayed_thenBytesTextAndErrorsMatchProtobufjs() {
    let text = std::fs::read_to_string(fixtures().join("converter.json")).unwrap_or_default();
    let recording = json::parse(&text).unwrap_or_else(|e| panic!("{e}"));
    let schemas = schemas(&recording);
    let cases = recording["cases"].as_array().cloned().unwrap_or_default();
    assert!(cases.len() > 700, "recording has {} cases", cases.len());
    let mut failures = Vec::new();
    for (index, case) in cases.iter().enumerate() {
        let schema = &schemas[case["schema"].as_str().unwrap_or_default()];
        let service_name = match case["schema"].as_str() {
            Some(name) if name.starts_with("rich") => "conv.rich.Conv",
            _ => "conv.legacy.Old",
        };
        let service = schema
            .service(service_name)
            .unwrap_or_else(|| panic!("{service_name}"));
        let method = schema
            .method(&service, case["method"].as_str().unwrap_or_default())
            .unwrap_or_else(|| panic!("method {}", case["method"]));
        let (actual, expected) = if case["kind"] == "encode" {
            let actual = match method.serialize(&case["input"]) {
                Ok(bytes) => format!("hex {}", hex(&bytes)),
                Err(error) => format!("error {error}"),
            };
            let expected = match case.get("hex") {
                Some(hex) => format!("hex {}", hex.as_str().unwrap_or_default()),
                None => format!("error {}", case["error"].as_str().unwrap_or_default()),
            };
            (actual, expected)
        } else {
            let bytes = unhex(case["hex"].as_str().unwrap_or_default());
            let actual = match method.deserialize(&bytes) {
                Ok(value) => format!("json {}", json::stringify(&value, 2)),
                Err(error) => format!("error {error}"),
            };
            let expected = match case.get("json") {
                Some(json) => format!("json {}", json.as_str().unwrap_or_default()),
                None => format!("error {}", case["error"].as_str().unwrap_or_default()),
            };
            (actual, expected)
        };
        if actual != expected {
            failures.push(format!(
                "#{index} {} {} {}\n  input: {}\n  expected: {expected}\n  actual:   {actual}",
                case["kind"],
                case["schema"],
                case["method"],
                case.get("input")
                    .or(case.get("hex"))
                    .unwrap_or(&Value::Null)
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} cases differ:\n{}",
        failures.len(),
        cases.len(),
        failures.join("\n")
    );
}
