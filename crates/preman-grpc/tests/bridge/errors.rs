//! Every recorded failure replayed for its text, details and exit code: `rust-anything diff`
//! compares only that a case threw. `tests/errors.jsonl` is written by the original
//! (`record/errors.mjs`); the arguments are read the way the bridge reads them.
//!
//! Two messages end in a loader's own text, which ADR-003 lets differ: `failed to load <path>: `
//! (protobufjs there, protox here) and `failed to load embedded methodDescriptor: ` (protobufjs's
//! reader there, prost's decoder here). Those are compared up to that prefix; their details,
//! which preman writes, are compared whole.

use super::values::{js_string, store_from_js};
use preman_errors::PremanError;
use preman_http::headers::json_to_yaml;
use preman_vars::interpolate::NoGenerators;
use serde_json::Value;

use preman_grpc::{auth, call, message, schema, target};

const ERRORS: &str = include_str!("../errors.jsonl");
/// Rows preman now answers differently on purpose: each names its line in `errors.jsonl` and the
/// fields of `error` it replaces, and passes only with those. An `error` of `null` is a call that
/// no longer fails at all.
const KNOWN_DIFFS: &str = include_str!("../errors-known-diffs.jsonl");
const KNOWN_DIFF_COUNT: usize = 5;
const LIBRARY_TEXT: [&str; 2] = [
    "failed to load embedded methodDescriptor: ",
    "failed to load ",
];

fn fail<T>(text: String) -> T {
    panic!("the bridge could not read its arguments: {text}")
}

fn flag(options: &Value, key: &str) -> bool {
    options[key] == Value::Bool(true)
}

fn run(name: &str, args: &[Value]) -> Result<(), PremanError> {
    let options = &args[0];
    match name {
        "parseMessageBody" => {
            message::parse_message_body(&js_string(&args[0]), &js_string(&args[1])).map(drop)
        }
        "splitMethodPath" => schema::split_method_path(&js_string(options)).map(drop),
        "resolveTarget" => target::resolve_target(&target::ResolveTargetOptions {
            url: js_string(&options["url"]),
            workspace_root: js_string(&options["workspaceRoot"]),
            override_url: super::optional_string(&options["override"]),
            tls_override: super::optional(&options["tlsOverride"])
                .map(|v| v.as_bool() == Some(true)),
            default_port: super::optional(&options["defaultPort"]).and_then(Value::as_f64),
        })
        .map(drop),
        "applyGrpcAuth" => {
            let mut metadata = super::property_list(&options["metadata"]);
            let store = store_from_js(&options["store"]).unwrap_or_else(fail);
            let auth = json_to_yaml(&options["auth"]);
            auth::apply_grpc_auth(auth.as_ref(), &mut metadata, &store, &mut NoGenerators).map(drop)
        }
        "resolveMethod" => {
            let dirs = super::include_dirs(&options["includeDirs"]);
            let location = super::optional_string(&options["schemaLocation"]);
            let method_path = js_string(&options["methodPath"]);
            schema::resolve_method(&schema::ResolveMethodOptions {
                request_file_path: &js_string(&options["requestFilePath"]),
                schema_location: location.as_deref(),
                method_descriptor: super::optional(&options["methodDescriptor"]),
                method_path: &method_path,
                include_dirs_for: &|_| dirs.clone(),
                prefer_descriptor: flag(options, "preferDescriptor"),
            })
            .map(drop)
        }
        "resolveGrpcCall" => {
            let entry = super::entry_of(&options["entry"]);
            let request = json_to_yaml(&options["request"]).unwrap_or(preman_yaml::Value::Null);
            let store = store_from_js(&options["store"]).unwrap_or_else(fail);
            let dirs = super::include_dirs(&options["includeDirs"]);
            let url_override = super::optional_string(&options["urlOverride"]);
            call::resolve_grpc_call(call::ResolveGrpcCallOptions {
                entry: &entry,
                request: &request,
                store: &store,
                workspace_root: &js_string(&options["workspaceRoot"]),
                url_override: url_override.as_deref(),
                tls_override: super::optional(&options["tlsOverride"])
                    .map(|v| v.as_bool() == Some(true)),
                include_dirs_for: &|_| dirs.clone(),
                prefer_descriptor: flag(options, "preferDescriptor"),
                dynamic: &mut NoGenerators,
            })
            .map(drop)
        }
        other => panic!("no replay for {other}"),
    }
}

#[test]
fn given_each_recorded_failure_when_replayed_then_message_details_and_exit_code_match() {
    let mut checked = 0;
    let mut known_used = 0;
    let known = known_diffs();
    let errors = preman_golden::resolve(ERRORS);
    for (index, line) in errors.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let row: Value = serde_json::from_str(line).unwrap_or_else(|e| panic!("{e}: {line}"));
        let name = row["fn"].as_str().unwrap_or_default();
        let args = row["args"].as_array().cloned().unwrap_or_default();
        let mut expected = row["error"].clone();
        if let Some(Value::Null) = known.get(&(index + 1)) {
            assert!(
                run(name, &args).is_ok(),
                "a known difference that still fails: line {}",
                index + 1
            );
            known_used += 1;
            checked += 1;
            continue;
        }
        if let Some(Value::Object(accepted)) = known.get(&(index + 1)) {
            assert_ne!(
                accepted
                    .iter()
                    .map(|(k, _)| &expected[k])
                    .collect::<Vec<_>>(),
                accepted.values().collect::<Vec<_>>(),
                "a known difference that no longer differs from the recording: line {}",
                index + 1
            );
            for (key, value) in accepted {
                expected[key] = value.clone();
            }
            known_used += 1;
        }
        let expected = &expected;
        let want = expected["message"].as_str().unwrap_or_default();
        if expected["preman"] != Value::Bool(true) {
            // A TypeError the bridge raises as text; only shouldUseTls has one.
            let got = super::should_use_tls(args[0].clone()).expect_err(line);
            assert_eq!(want, got, "{line}");
            checked += 1;
            continue;
        }
        let Err(error) = run(name, &args) else {
            panic!("{name} did not fail: {line}");
        };
        match LIBRARY_TEXT.iter().find(|prefix| want.starts_with(*prefix)) {
            Some(prefix) => {
                let head = |text: &str| text.split_once(": ").map(|(h, _)| h.to_owned());
                assert!(
                    error.message.starts_with(prefix),
                    "{line}\n{}",
                    error.message
                );
                assert_eq!(head(want), head(&error.message), "{line}");
            }
            None => assert_eq!(want, error.message, "{line}"),
        }
        assert_eq!(
            expected["details"],
            serde_json::json!(error.details),
            "{line}"
        );
        assert_eq!(expected["exitCode"], error.exit_code as i32, "{line}");
        checked += 1;
    }
    assert_eq!(checked, 96);
    assert_eq!(known_used, KNOWN_DIFF_COUNT);
}

/// `errors-known-diffs.jsonl` by recorded line, tokens resolved as in the recording.
fn known_diffs() -> std::collections::HashMap<usize, Value> {
    preman_golden::resolve(KNOWN_DIFFS)
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let row: Value = serde_json::from_str(line).unwrap_or_else(|e| panic!("{e}: {line}"));
            let at = row["line"]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .unwrap_or_else(|| panic!("a known difference names no line: {line}"));
            (at, row["error"].clone())
        })
        .collect()
}
