//! Every recorded failure replayed for its text, details and exit code: `rust-anything diff`
//! compares only that a case threw. `tests/errors.jsonl` is written by the original
//! (`record/errors.mjs`); the arguments are read the way the bridge reads them.

use core_errors_rs::PremanError;
use core_vars_rs::port::interpolate::NoGenerators;
use serde_json::Value;

use core_http_rs::port::values::{js_string, key_values, store_from_js, url_of};
use core_http_rs::port::{auth, body, headers, target};

const ERRORS: &str = include_str!("errors.jsonl");

fn fail<T>(text: String) -> T {
    panic!("the bridge could not read its arguments: {text}")
}

fn run(name: &str, args: &[Value]) -> Result<(), PremanError> {
    match name {
        "applyAuth" => {
            let options = &args[0];
            let auth = headers::json_to_yaml(&options["auth"]);
            let mut list = key_values(&options["headers"]);
            let mut url = url_of(&options["url"]).unwrap_or_else(fail);
            let store = store_from_js(&options["store"]).unwrap_or_else(fail);
            auth::apply_auth(
                auth.as_ref(),
                &mut list,
                &mut url,
                &store,
                &mut NoGenerators,
            )
            .map(drop)
        }
        "normalizeKeyValues" => {
            headers::normalize_key_values(Some(&args[0]), &js_string(&args[1])).map(drop)
        }
        "readRequestBody" => {
            let url = js_string(&args[0]["url"]);
            body::read_request_body(args[0].get("body"), &url).map(drop)
        }
        "renderBody" => {
            let parsed = body::RequestBody {
                mode: js_string(&args[0]["mode"]),
                raw: js_string(&args[0]["raw"]),
                urlencoded: args[0]["urlencoded"]
                    .as_array()
                    .map(|_| key_values(&args[0]["urlencoded"])),
            };
            let store = store_from_js(&args[1]).unwrap_or_else(fail);
            body::render_body(&parsed, &store, &mut NoGenerators).map(drop)
        }
        "resolveHttpUrl" => {
            let options = &args[0];
            let optional = |key: &str| {
                options
                    .get(key)
                    .filter(|v| v.get("$undefined").is_none())
                    .map(js_string)
            };
            target::resolve_http_url(&target::ResolveHttpUrlOptions {
                raw_url: js_string(&options["rawUrl"]),
                override_url: optional("override"),
                tls_override: options
                    .get("tlsOverride")
                    .map(|v| v.as_bool() == Some(true)),
            })
            .map(drop)
        }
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
        assert_eq!(expected["message"], error.message, "{line}");
        assert_eq!(
            expected["details"],
            serde_json::json!(error.details),
            "{line}"
        );
        assert_eq!(expected["exitCode"], error.exit_code as i32, "{line}");
        checked += 1;
    }
    assert_eq!(checked, 89);
}
