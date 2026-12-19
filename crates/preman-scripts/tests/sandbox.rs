//! Port of `test/sandbox.test.ts` (ADR-028): the same scripts, the same outputs and error texts.
//! Where QuickJS words an engine error differently from V8, the assertion names both and the
//! difference is listed in `known-diffs.jsonl` (ADR-003).

use indexmap::IndexMap;
use preman_errors::PremanError;
use preman_scripts::live::{FormPart, FormSource, LiveBody, LiveRequest, Property, Url};
use preman_scripts::send::HeaderValue;
use preman_scripts::{Sandbox, ScriptOrigin, ScriptOutcome, ScriptResponse, ScriptRun, TestStatus};
use preman_vars::store::{Scope, VariableStore};

const REAL_TRANS_ID_SCRIPT: &str = "const date = new Date();
const prefix =
    (date.getFullYear() % 100) * 10000 +
    (date.getMonth() + 1) * 100 +
    date.getDate();
const id = Math.floor(Math.random() * 1000000000);
const trans_id = prefix * 1000000000 + id;
pm.environment.set(\"trans_id\", trans_id);";

const REAL_TEST_SCRIPT: &str = "const message = pm.response.messages.idx(0);

const body =
    typeof message.data === \"string\"
        ? JSON.parse(message.data)
        : message.data;

pm.test(\"Transaction status is TRANS_PROCESSING\", function () {
    pm.expect(body.transaction.status).to.equal(\"TRANS_PROCESSING\");
});";

fn grpc_request(url: &str, method_path: &str, body: &str) -> LiveRequest {
    LiveRequest::grpc(
        Url::parse(url, Vec::new()).unwrap(),
        method_path,
        Vec::new(),
        LiveBody::new(None, body, Vec::new()),
    )
}

fn http_request(
    url: &str,
    method: &str,
    body: &str,
    mode: Option<&str>,
    form: Vec<Property>,
) -> LiveRequest {
    LiveRequest::http(
        Url::parse(url, Vec::new()).unwrap(),
        method,
        Vec::new(),
        LiveBody::new(mode, body, form),
    )
}

fn store_with(entries: &[(Scope, &str, &str)]) -> VariableStore {
    let mut store = VariableStore::new();
    for (scope, key, value) in entries {
        store.set(*scope, key, *value);
    }
    // A fresh store starts with no changes, as `new VariableStore(initial)` does.
    VariableStore::with_scope_snapshot(&store)
}

trait Initial {
    fn with_scope_snapshot(store: &VariableStore) -> VariableStore;
}

impl Initial for VariableStore {
    fn with_scope_snapshot(store: &VariableStore) -> VariableStore {
        let mut fresh = VariableStore::new();
        for scope in Scope::ALL {
            fresh = fresh.with_scope(scope, store.snapshot(scope));
        }
        fresh
    }
}

struct Case<'a> {
    code: &'a str,
    request_name: &'a str,
    event_name: &'a str,
    request: LiveRequest,
    response: Option<ScriptResponse>,
    timeout_ms: Option<u64>,
    safe_eval: bool,
    iteration: Option<(u32, u32)>,
}

impl<'a> Case<'a> {
    /// `runFull`: the gRPC request of `Long Chau`.
    fn full(code: &'a str, response: Option<ScriptResponse>) -> Self {
        let event_name = if response.is_some() {
            "afterResponse"
        } else {
            "beforeInvoke"
        };
        Self {
            code,
            request_name: "Long Chau",
            event_name,
            request: grpc_request(
                "{{grpc_url}}",
                "pe.aev2.ExchangeService.Exchange",
                "{\"a\":1}",
            ),
            response,
            timeout_ms: None,
            safe_eval: false,
            iteration: None,
        }
    }

    /// `runFull2`: the HTTP request of `Bank Query`.
    fn http(code: &'a str, request: Option<LiveRequest>) -> Self {
        Self {
            request_name: "Bank Query",
            event_name: "beforeRequest",
            request: request
                .unwrap_or_else(|| http_request("http://host/pay", "POST", "", None, Vec::new())),
            ..Self::full(code, None)
        }
    }

    fn run(mut self, store: &mut VariableStore) -> Result<ScriptOutcome, PremanError> {
        let mut sandbox = Sandbox::new().unwrap();
        self.run_in(&mut sandbox, store)
    }

    fn run_in(
        &mut self,
        sandbox: &mut Sandbox,
        store: &mut VariableStore,
    ) -> Result<ScriptOutcome, PremanError> {
        let mut run = ScriptRun::new(
            self.code,
            store,
            &mut self.request,
            self.request_name,
            self.event_name,
        );
        run.response = self.response.as_ref();
        run.safe_eval = self.safe_eval;
        if let Some(timeout) = self.timeout_ms {
            run.timeout_ms = timeout;
        }
        if let Some((iteration, count)) = self.iteration {
            run.iteration = iteration;
            run.iteration_count = count;
        }
        sandbox.run(run)
    }
}

fn texts(outcome: &ScriptOutcome) -> Vec<String> {
    outcome.logs.iter().map(|l| l.text.clone()).collect()
}

fn run(code: &str, store: &mut VariableStore) -> Result<Vec<String>, PremanError> {
    Case::full(code, None).run(store).map(|o| texts(&o))
}

fn run_fresh(code: &str) -> Result<Vec<String>, PremanError> {
    run(code, &mut VariableStore::new())
}

fn first_log(code: &str) -> String {
    run_fresh(code).unwrap().remove(0)
}

fn changes(store: &VariableStore, scope: Scope) -> Vec<(String, String)> {
    store.changes(scope).into_iter().collect()
}

fn pairs(items: &[(&str, &str)]) -> Vec<(String, String)> {
    items
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn one(value: &str) -> HeaderValue {
    HeaderValue::One(value.into())
}

fn grpc_response(response: Option<serde_json::Value>) -> ScriptResponse {
    ScriptResponse::Grpc {
        code: 0,
        code_name: "OK".into(),
        message: String::new(),
        duration_ms: 42,
        response,
        messages: None,
        metadata: IndexMap::from([("content-type".to_string(), one("application/grpc"))]),
        trailers: IndexMap::from([("x-handled-by".to_string(), one("echo"))]),
    }
}

#[test]
fn given_real_trans_id_script_when_run_then_sets_date_prefixed_numeric_environment_variable() {
    let mut store = store_with(&[(Scope::Environment, "trans_id", "")]);
    run(REAL_TRANS_ID_SCRIPT, &mut store).unwrap();
    let trans_id = store.get("trans_id").unwrap().to_string();
    assert!(trans_id.bytes().all(|b| b.is_ascii_digit()), "{trans_id}");
    assert!(trans_id.len() >= 14, "{trans_id}");
    assert_eq!(
        changes(&store, Scope::Environment),
        pairs(&[("trans_id", &trans_id)])
    );
}

#[test]
fn given_console_calls_when_run_then_captures_level_and_formatted_text() {
    let outcome = Case::full(
        "\n      console.log(\"plain\", 1, true);\n      console.warn({ a: 1 });\n      console.error(\"boom\");\n    ",
        None,
    )
    .run(&mut VariableStore::new())
    .unwrap();
    let lines: Vec<_> = outcome
        .logs
        .iter()
        .map(|l| (l.level.as_str(), l.text.as_str(), &l.origin))
        .collect();
    let origin = ScriptOrigin::request();
    assert_eq!(
        lines,
        [
            ("log", "plain 1 true", &origin),
            ("warn", "{\"a\":1}", &origin),
            ("error", "boom", &origin)
        ]
    );
}

#[test]
fn given_scope_apis_when_run_then_reads_and_writes_the_right_layer() {
    let mut store = store_with(&[
        (Scope::Globals, "g", "from-globals"),
        (Scope::Environment, "e", "from-env"),
    ]);
    let logs = run(
        "pm.environment.set(\"e2\", \"env-written\");
      pm.globals.set(\"g2\", \"globals-written\");
      pm.collectionVariables.set(\"c\", \"collection-written\");
      pm.variables.set(\"v\", \"local-written\");
      console.log(pm.environment.get(\"e\"), pm.globals.get(\"g\"), pm.variables.get(\"e\"));
      console.log(String(pm.environment.has(\"nope\")), String(pm.variables.has(\"g\")));",
        &mut store,
    )
    .unwrap();
    assert_eq!(logs, ["from-env from-globals from-env", "false true"]);
    assert_eq!(
        changes(&store, Scope::Environment),
        pairs(&[("e2", "env-written")])
    );
    assert_eq!(
        changes(&store, Scope::Globals),
        pairs(&[("g2", "globals-written")])
    );
    assert_eq!(
        changes(&store, Scope::Collection),
        pairs(&[("c", "collection-written")])
    );
    assert_eq!(
        changes(&store, Scope::Local),
        pairs(&[("v", "local-written")])
    );
    assert_eq!(store.get("v"), Some("local-written"));
}

#[test]
fn given_scope_isolation_when_reading_from_another_scope_then_returns_undefined() {
    let mut store = store_with(&[(Scope::Globals, "only", "in-globals")]);
    let logs = run(
        "console.log(String(pm.environment.get(\"only\")), String(pm.globals.get(\"only\")));",
        &mut store,
    );
    assert_eq!(logs.unwrap(), ["undefined in-globals"]);
}

#[test]
fn given_unset_and_clear_when_run_then_records_empty_string_changes() {
    let mut store = store_with(&[
        (Scope::Environment, "a", "1"),
        (Scope::Environment, "b", "2"),
    ]);
    run(
        "pm.environment.unset(\"a\"); pm.globals.set(\"keep\", \"1\");",
        &mut store,
    )
    .unwrap();
    assert_eq!(changes(&store, Scope::Environment), pairs(&[("a", "")]));
    let mut store2 = store_with(&[
        (Scope::Environment, "a", "1"),
        (Scope::Environment, "b", "2"),
    ]);
    run("pm.environment.clear();", &mut store2).unwrap();
    assert_eq!(
        changes(&store2, Scope::Environment),
        pairs(&[("a", ""), ("b", "")])
    );
}

#[test]
fn given_legacy_postman_api_when_run_then_writes_environment_variable() {
    let mut store = store_with(&[(Scope::Environment, "legacy", "old")]);
    run("postman.setEnvironmentVariable(\"legacy\", postman.getEnvironmentVariable(\"legacy\") + \"-new\");", &mut store)
        .unwrap();
    assert_eq!(store.get("legacy"), Some("old-new"));
}

#[test]
fn given_pm_info_and_request_when_run_then_exposes_request_context() {
    assert_eq!(
        first_log(
            "console.log(pm.info.requestName, pm.info.eventName, pm.request.methodPath, pm.request.body.raw);"
        ),
        "Long Chau beforeInvoke pe.aev2.ExchangeService.Exchange {\"a\":1}"
    );
}

#[test]
fn given_iteration_data_when_script_reads_then_value_returned() {
    let mut store = store_with(&[(Scope::Data, "msisdn", "84900000001")]);
    let logs = run(
        "console.log(pm.iterationData.get(\"msisdn\"), pm.iterationData.has(\"msisdn\"));",
        &mut store,
    );
    assert_eq!(logs.unwrap(), ["84900000001 true"]);
}

#[test]
fn given_iteration_data_when_script_calls_set_then_type_error() {
    let mut store = store_with(&[(Scope::Data, "msisdn", "84900000001")]);
    let error = run("pm.iterationData.set(\"msisdn\", \"changed\");", &mut store).unwrap_err();
    // V8: "pm.iterationData.set is not a function"; QuickJS: "not a function" (ADR-003).
    assert!(
        error.message.contains("TypeError: not a function"),
        "{}",
        error.message
    );
    assert_eq!(store.get_in(Scope::Data, "msisdn"), Some("84900000001"));
}

#[test]
fn given_iteration_two_of_five_when_script_reads_pm_info_then_reports_two_and_five() {
    let case = Case {
        request_name: "iterate",
        request: grpc_request("localhost:9090", "", ""),
        iteration: Some((2, 5)),
        ..Case::full(
            "console.log(pm.info.iteration, pm.info.iterationCount);",
            None,
        )
    };
    assert_eq!(
        texts(&case.run(&mut VariableStore::new()).unwrap()),
        ["2 5"]
    );
}

#[test]
fn given_no_iteration_options_when_script_reads_pm_info_then_reports_zero_and_one() {
    assert_eq!(
        first_log("console.log(pm.info.iteration, pm.info.iterationCount);"),
        "0 1"
    );
}

#[test]
fn given_to_object_when_run_then_merges_scopes_by_precedence() {
    let mut store = store_with(&[
        (Scope::Globals, "shared", "g"),
        (Scope::Globals, "g", "1"),
        (Scope::Environment, "shared", "e"),
    ]);
    let logs = run(
        "console.log(JSON.stringify(pm.variables.toObject()));",
        &mut store,
    )
    .unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&logs[0]).unwrap();
    assert_eq!(parsed, serde_json::json!({ "shared": "e", "g": "1" }));
}

#[test]
fn given_throwing_script_when_run_then_throws_preman_error_carrying_logs() {
    let error =
        run_fresh("console.log(\"before the boom\"); throw new Error(\"nope\");").unwrap_err();
    assert_eq!(error.message, "script \"beforeInvoke\" failed: nope");
    assert_eq!(error.details, ["log: before the boom"]);
}

#[test]
fn given_infinite_loop_when_run_then_times_out() {
    let case = Case {
        request_name: "spin",
        timeout_ms: Some(50),
        ..Case::full("while (true) {}", None)
    };
    let error = case.run(&mut VariableStore::new()).unwrap_err();
    assert_eq!(
        error.message,
        "script \"beforeInvoke\" failed: Error: Script execution timed out after 50ms"
    );
}

#[test]
fn given_script_awaiting_forever_when_run_then_hits_the_outer_deadline() {
    let case = Case {
        request_name: "hang",
        timeout_ms: Some(50),
        ..Case::full("await new Promise(() => {});", None)
    };
    let error = case.run(&mut VariableStore::new()).unwrap_err();
    assert_eq!(
        error.message,
        "script \"beforeInvoke\" timed out after 50ms"
    );
}

#[test]
fn given_awaiting_script_when_run_then_variables_written_after_the_await_are_visible() {
    let mut store = store_with(&[(Scope::Environment, "late", "")]);
    run("await new Promise((resolve) => setTimeout(resolve, 1)); pm.environment.set(\"late\", \"written\");", &mut store)
        .unwrap();
    assert_eq!(store.get("late"), Some("written"));
}

#[test]
fn given_script_touching_host_globals_when_run_then_only_allowlisted_require_is_present() {
    assert_eq!(
        first_log("console.log(typeof process, typeof require, typeof fetch);"),
        "undefined function undefined"
    );
}

#[test]
fn given_script_when_require_lodash_then_pick_works() {
    assert_eq!(
        first_log(
            "console.log(JSON.stringify(require(\"lodash\").pick({ a: 1, b: 2 }, [\"b\"])));"
        ),
        "{\"b\":2}"
    );
}

#[test]
fn given_script_when_using_bare_underscore_then_lodash_available() {
    assert_eq!(
        first_log("console.log(_.camelCase(\"bare lodash global\"));"),
        "bareLodashGlobal"
    );
}

#[test]
fn given_script_when_using_bare_crypto_js_then_hmac_matches_known_vector() {
    let mut store = VariableStore::new();
    run(
        "pm.environment.set(\"hmac\", CryptoJS.HmacSHA256(\"payload\", \"secret\").toString());",
        &mut store,
    )
    .unwrap();
    assert_eq!(
        store.get("hmac"),
        Some("b82fcb791acec57859b989b430a826488ce2e479fdf92326bd0a2e8375a42ba4")
    );
}

#[test]
fn given_script_when_using_moment_then_formatted_date() {
    assert_eq!(
        first_log(
            "console.log(require(\"moment\").utc(\"2026-07-26T12:34:56Z\").format(\"YYYYMMDDHHmmss\"));"
        ),
        "20260726123456"
    );
}

#[test]
fn given_script_when_using_buffer_base64_then_round_trips() {
    assert_eq!(
        first_log(
            "const value = Buffer.from(\"preman\").toString(\"base64\"); console.log(Buffer.from(value, \"base64\").toString());"
        ),
        "preman"
    );
}

#[test]
fn given_script_when_using_btoa_atob_then_round_trips() {
    assert_eq!(first_log("console.log(atob(btoa(\"preman\")));"), "preman");
}

#[test]
fn given_script_when_using_xml2js_then_parses_to_object() {
    assert_eq!(
        first_log(
            "const parsed = await require(\"xml2js\").parseStringPromise(\"<root><id>7</id></root>\"); console.log(parsed.root.id[0]);"
        ),
        "7"
    );
}

#[test]
fn given_script_when_using_cheerio_then_selects_element() {
    assert_eq!(
        first_log(
            "const $ = require(\"cheerio\").load(\"<p class='value'>seven</p>\"); console.log($(\".value\").text());"
        ),
        "seven"
    );
}

#[test]
fn given_script_when_calling_function_constructor_then_throws() {
    let error = run_fresh("Function(\"return process\")();").unwrap_err();
    // V8: "Function is not a function" (ADR-003).
    assert!(
        error.message.contains("not a function"),
        "{}",
        error.message
    );
}

#[test]
fn given_script_when_calling_eval_without_safe_eval_then_throws() {
    let error = run_fresh("eval(\"1 + 1\");").unwrap_err();
    assert!(
        error.message.contains("not a function"),
        "{}",
        error.message
    );
}

fn safe_eval(code: &str, store: &mut VariableStore) -> Result<ScriptOutcome, PremanError> {
    let case = Case {
        request_name: "Long Chau",
        safe_eval: true,
        ..Case::http(
            code,
            Some(http_request(
                "http://host/pay",
                "POST",
                "",
                None,
                Vec::new(),
            )),
        )
    };
    case.run(store)
}

#[test]
fn given_safe_eval_when_evaluating_library_source_then_defines_usable_function() {
    let mut store = store_with(&[(
        Scope::Environment,
        "lib_code",
        "function lib() { return CryptoJS.MD5(\"x\").toString().slice(0, 4); }",
    )]);
    let outcome = safe_eval(
        "eval(pm.environment.get(\"lib_code\")); console.log(lib());",
        &mut store,
    )
    .unwrap();
    assert_eq!(texts(&outcome), ["9dd4"]);
}

#[test]
fn given_safe_eval_when_calling_function_constructor_then_still_throws() {
    let error =
        safe_eval("Function(\"return process\")();", &mut VariableStore::new()).unwrap_err();
    assert!(
        error.message.contains("not a function"),
        "{}",
        error.message
    );
}

#[test]
fn given_script_when_requiring_fs_then_script_fails_with_allow_list() {
    let error = run_fresh("require(\"fs\");").unwrap_err();
    assert_eq!(error.message, "sandbox require() cannot load \"fs\"");
    assert!(error.details.join("\n").contains("crypto-js"));
}

#[test]
fn given_script_when_using_pm_require_then_same_as_require() {
    assert_eq!(
        first_log("console.log(pm.require(\"lodash\") === require(\"lodash\"));"),
        "true"
    );
}

#[test]
fn given_long_running_library_call_when_script_exceeds_budget_then_deadline_still_fires() {
    let case = Case {
        request_name: "library hang",
        timeout_ms: Some(50),
        ..Case::full("require(\"ajv\"); await new Promise(() => {});", None)
    };
    let error = case.run(&mut VariableStore::new()).unwrap_err();
    assert_eq!(
        error.message,
        "script \"beforeInvoke\" timed out after 50ms"
    );
}

#[test]
fn given_pre_script_when_run_then_response_and_message_are_absent() {
    assert_eq!(
        first_log("console.log(typeof pm.response, typeof pm.message);"),
        "undefined undefined"
    );
}

#[test]
fn given_pre_request_script_when_headers_upsert_then_next_script_in_chain_sees_it() {
    let mut sandbox = Sandbox::new().unwrap();
    let mut store = VariableStore::new();
    let mut first = Case {
        request_name: "Pay",
        ..Case::http("pm.request.headers.upsert(\"X-Signature\", \"abc\");", None)
    };
    first.run_in(&mut sandbox, &mut store).unwrap();
    let mut second = Case {
        request: first.request,
        request_name: "Pay",
        ..Case::http(
            "console.log(pm.request.headers.get(\"x-signature\"));",
            None,
        )
    };
    assert_eq!(
        texts(&second.run_in(&mut sandbox, &mut store).unwrap()),
        ["abc"]
    );
    assert_eq!(second.request.headers().get("X-SIGNATURE"), Some("abc"));
}

#[test]
fn given_pre_request_script_when_url_query_add_then_url_to_string_includes_it() {
    let case = Case::http(
        "pm.request.url.query.add(\"ts\", \"123\"); console.log(String(pm.request.url));",
        None,
    );
    assert_eq!(
        texts(&case.run(&mut VariableStore::new()).unwrap()),
        ["http://host/pay?ts=123"]
    );
}

fn frozen(code: &str, request: LiveRequest) -> PremanError {
    let mut request = request;
    request.freeze();
    let case = Case {
        request_name: "Pay",
        event_name: "afterResponse",
        request,
        ..Case::http(code, None)
    };
    case.run(&mut VariableStore::new()).unwrap_err()
}

#[test]
fn given_post_response_script_when_mutating_request_then_throws_frozen_error() {
    let request = http_request("http://host/pay", "POST", "", None, Vec::new());
    let error = frozen("pm.request.headers.add(\"X-Late\", \"nope\");", request);
    assert_eq!(
        error.message,
        "pm.request is read-only after the request has been sent"
    );
}

#[test]
fn given_frozen_request_when_replacing_nested_object_then_throws_frozen_error() {
    for code in [
        "pm.request.body = {};",
        "pm.request.url.query = {};",
        "pm.request.headers = {};",
        "pm.request.protocol = \"grpc\";",
        "pm.request.body.urlencoded = {};",
        "pm.request.body.formdata = {};",
        "pm.request.body.formdata.upsert({ key: \"late\", value: \"1\" });",
        "pm.request.url.path.push(\"late\");",
        "pm.request.url.host[0] = \"other\";",
        "Object.setPrototypeOf(pm.request.url.path, null);",
        "Object.preventExtensions(pm.request.url.host);",
    ] {
        let error = frozen(
            code,
            http_request("http://host/pay", "POST", "", None, Vec::new()),
        );
        assert_eq!(
            error.message, "pm.request is read-only after the request has been sent",
            "{code}"
        );
    }
}

#[test]
fn given_frozen_grpc_request_when_replacing_metadata_then_throws_frozen_error() {
    let error = frozen(
        "pm.request.metadata = {};",
        grpc_request("grpc://host:9090", "test.Echo", "{}"),
    );
    assert_eq!(
        error.message,
        "pm.request is read-only after the request has been sent"
    );
}

#[test]
fn given_script_when_replace_in_then_token_resolved() {
    let mut store = store_with(&[(Scope::Environment, "token", "resolved")]);
    let outcome = Case::http(
        "console.log(pm.variables.replaceIn(\"Bearer {{token}}\"));",
        None,
    )
    .run(&mut store);
    assert_eq!(texts(&outcome.unwrap()), ["Bearer resolved"]);
}

fn post(code: &str, response: Option<serde_json::Value>) -> Result<ScriptOutcome, PremanError> {
    Case::full(code, Some(grpc_response(response))).run(&mut VariableStore::new())
}

fn statuses(outcome: &ScriptOutcome) -> Vec<(String, &'static str)> {
    outcome
        .tests
        .iter()
        .map(|t| (t.name.clone(), t.status.as_str()))
        .collect()
}

#[test]
fn given_real_test_script_when_status_matches_then_test_passes() {
    let body =
        serde_json::json!({ "return_code": "OK", "transaction": { "status": "TRANS_PROCESSING" } });
    let outcome = post(REAL_TEST_SCRIPT, Some(body)).unwrap();
    assert_eq!(outcome.tests.len(), 1);
    let test = &outcome.tests[0];
    assert_eq!(
        (test.name.as_str(), test.status, &test.error, &test.origin),
        (
            "Transaction status is TRANS_PROCESSING",
            TestStatus::Passed,
            &None,
            &ScriptOrigin::request()
        )
    );
}

#[test]
fn given_real_test_script_when_status_differs_then_test_fails_with_the_chai_message() {
    let body =
        serde_json::json!({ "return_code": "OK", "transaction": { "status": "TRANS_SUCCESS" } });
    let outcome = post(REAL_TEST_SCRIPT, Some(body)).unwrap();
    assert_eq!(outcome.tests[0].status, TestStatus::Failed);
    assert_eq!(
        outcome.tests[0].error.as_deref(),
        Some("expected 'TRANS_SUCCESS' to equal 'TRANS_PROCESSING'")
    );
}

#[test]
fn given_string_message_data_when_real_test_script_parses_it_then_test_passes() {
    let raw =
        serde_json::Value::String("{\"transaction\":{\"status\":\"TRANS_PROCESSING\"}}".into());
    assert_eq!(
        post(REAL_TEST_SCRIPT, Some(raw)).unwrap().tests[0].status,
        TestStatus::Passed
    );
}

#[test]
fn given_response_when_script_reads_it_then_postman_shaped_fields_are_available() {
    let outcome = post(
        "console.log(pm.response.code, pm.response.status, pm.response.responseTime);
       console.log(pm.response.metadata.get(\"Content-Type\"), pm.response.metadata.has(\"nope\"));
       console.log(pm.response.headers.get(\"content-type\"));
       console.log(pm.response.trailers.has(\"x-handled-by\"));
       console.log(pm.response.messages.count(), pm.message.timestamp instanceof Date);
       console.log(pm.response.responseSize > 0);",
        Some(serde_json::json!({ "return_code": "OK" })),
    );
    assert_eq!(
        texts(&outcome.unwrap()),
        [
            "0 OK 42",
            "application/grpc false",
            "application/grpc",
            "true",
            "1 true",
            "true"
        ]
    );
}

#[test]
fn given_custom_assertions_when_used_then_they_match_the_documented_postman_api() {
    let outcome = post(
        "pm.test(\"status by code\", function () { pm.response.to.have.status(0); });
       pm.test(\"status by name\", function () { pm.response.to.have.status(\"ok\"); });
       pm.test(\"wrong status\", function () { pm.response.to.have.status(5); });
       pm.test(\"not that status\", function () { pm.response.to.not.have.status(5); });
       pm.test(\"metadata pair\", function () { pm.response.to.have.metadata(\"content-type\", \"application/grpc\"); });
       pm.test(\"metadata mismatch\", function () { pm.response.to.have.metadata(\"content-type\", \"text/plain\"); });
       pm.test(\"trailer present\", function () { pm.response.to.have.trailer(\"x-handled-by\"); });
       pm.test(\"trailer absent\", function () { pm.response.to.have.trailer(\"grpc-status-details-bin\"); });
       pm.test(\"messages include\", function () { pm.response.messages.to.include({ return_code: \"OK\" }); });
       pm.test(\"messages exclude\", function () { pm.response.messages.to.include({ return_code: \"NOPE\" }); });",
        Some(serde_json::json!({ "return_code": "OK", "transaction": { "status": "TRANS_PROCESSING" } })),
    )
    .unwrap();
    let expected = [
        ("status by code", "passed"),
        ("status by name", "passed"),
        ("wrong status", "failed"),
        ("not that status", "passed"),
        ("metadata pair", "passed"),
        ("metadata mismatch", "failed"),
        ("trailer present", "passed"),
        ("trailer absent", "failed"),
        ("messages include", "passed"),
        ("messages exclude", "failed"),
    ];
    assert_eq!(
        statuses(&outcome),
        expected.map(|(n, s)| (n.to_string(), s))
    );
    let errors: Vec<_> = outcome
        .tests
        .iter()
        .filter_map(|t| t.error.as_deref())
        .collect();
    assert_eq!(
        errors,
        [
            "expected status 5 but got 0 (OK)",
            "expected response metadata \"content-type\" to be \"text/plain\" but got \"application/grpc\"",
            "expected response trailers to contain \"grpc-status-details-bin\"",
            "expected a response message to include {\"return_code\":\"NOPE\"}",
        ]
    );
}

#[test]
fn given_plain_chai_include_when_used_on_ordinary_values_then_it_still_behaves_normally() {
    let outcome = post(
        "pm.test(\"array include\", function () { pm.expect([1, 2, 3]).to.include(2); });
       pm.test(\"string include\", function () { pm.expect(\"abc\").to.include(\"b\"); });
       pm.test(\"object include\", function () { pm.expect({ a: 1, b: 2 }).to.include({ a: 1 }); });
       pm.test(\"include fails\", function () { pm.expect([1]).to.include(9); });",
        Some(serde_json::json!({})),
    )
    .unwrap();
    let got: Vec<_> = outcome.tests.iter().map(|t| t.status.as_str()).collect();
    assert_eq!(got, ["passed", "passed", "passed", "failed"]);
}

#[test]
fn given_async_tests_when_run_then_they_fail_loudly_instead_of_passing_silently() {
    let outcome = post(
        "pm.test(\"done callback\", function (done) { done(); });
       pm.test(\"promise\", function () { return Promise.reject(new Error(\"late\")); });",
        Some(serde_json::json!({})),
    )
    .unwrap();
    for test in &outcome.tests {
        assert_eq!(test.status, TestStatus::Failed);
        assert_eq!(
            test.error.as_deref(),
            Some(
                "async tests are not supported: pm.test callbacks must be synchronous (no done callback, no async function)"
            )
        );
    }
    assert_eq!(outcome.tests.len(), 2);
}

#[test]
fn given_skipped_and_invalid_tests_when_run_then_recorded_as_skipped() {
    let outcome = post(
        "pm.test.skip(\"not now\", function () { throw new Error(\"never runs\"); });
       pm.test.todo(\"later\");
       pm.test(\"no callback\");",
        Some(serde_json::json!({})),
    )
    .unwrap();
    let expected = [
        ("not now", "skipped"),
        ("later", "skipped"),
        ("no callback", "skipped"),
    ];
    assert_eq!(
        statuses(&outcome),
        expected.map(|(n, s)| (n.to_string(), s))
    );
}

#[test]
fn given_a_failing_test_when_more_code_follows_then_the_script_keeps_running() {
    let mut store = store_with(&[(Scope::Environment, "last", "")]);
    let outcome = Case::full(
        "pm.test(\"fails\", function () { pm.expect(1).to.equal(2); });
       console.log(\"still here\");
       pm.environment.set(\"last\", \"written\");",
        Some(grpc_response(Some(serde_json::json!({})))),
    )
    .run(&mut store)
    .unwrap();
    assert_eq!(outcome.tests[0].status, TestStatus::Failed);
    assert_eq!(
        outcome.tests[0].error.as_deref(),
        Some("expected 1 to equal 2")
    );
    assert_eq!(texts(&outcome), ["still here"]);
    assert_eq!(
        changes(&store, Scope::Environment),
        pairs(&[("last", "written")])
    );
}

#[test]
fn given_script_throwing_after_a_test_when_run_then_test_results_are_in_the_error_details() {
    let error = post(
        "pm.test(\"ran first\", function () { pm.expect(1).to.equal(1); });
         pm.response.nope.boom;",
        Some(serde_json::json!({})),
    )
    .unwrap_err();
    assert!(
        error
            .message
            .starts_with("script \"afterResponse\" failed: TypeError: "),
        "{}",
        error.message
    );
    assert_eq!(error.details, ["test passed: ran first"]);
}

#[test]
fn given_no_response_body_when_script_reads_messages_then_the_list_is_empty() {
    let outcome = post(
        "console.log(pm.response.messages.count(), pm.message === undefined);",
        None,
    );
    assert_eq!(texts(&outcome.unwrap()), ["0 true"]);
}

#[test]
fn given_a_urlencoded_body_when_script_reads_it_then_the_fields_are_visible() {
    let form = vec![Property::new("clientid", "11"), Property::new("sig", "abc")];
    let request = http_request("http://host/pay", "POST", "", Some("urlencoded"), form);
    let outcome = Case::http(
        "const fields = {};
       pm.request.body.urlencoded.toJSON().forEach((entry) => { fields[entry.key] = entry.value; });
       console.log(pm.request.body.mode, JSON.stringify(fields), pm.request.body.urlencoded.get(\"sig\"));",
        Some(request),
    )
    .run(&mut VariableStore::new());
    assert_eq!(
        texts(&outcome.unwrap()),
        ["urlencoded {\"clientid\":\"11\",\"sig\":\"abc\"} abc"]
    );
}

#[test]
fn given_no_urlencoded_body_when_script_reads_it_then_the_list_is_empty_rather_than_undefined() {
    let request = http_request(
        "http://host/pay",
        "POST",
        "{\"a\":1}",
        Some("json"),
        Vec::new(),
    );
    let outcome = Case::http(
        "console.log(pm.request.body.urlencoded.count(), pm.request.body.raw);",
        Some(request),
    )
    .run(&mut VariableStore::new());
    assert_eq!(texts(&outcome.unwrap()), ["0 {\"a\":1}"]);
}

fn form_part(key: &str, value: &str, part: FormPart) -> Property {
    Property {
        part: Some(part),
        ..Property::new(key, value)
    }
}

fn text_part() -> FormPart {
    FormPart {
        kind: Some("text".to_owned()),
        ..FormPart::default()
    }
}

fn form_data_request() -> LiveRequest {
    let parts = vec![
        form_part("clientid", "1", text_part()),
        form_part(
            "receipt",
            "",
            FormPart {
                kind: Some("file".to_owned()),
                src: Some(FormSource::One("receipt.pdf".to_owned())),
                content_type: Some("application/pdf".to_owned()),
            },
        ),
    ];
    LiveRequest::http(
        Url::parse("http://host/pay", Vec::new()).unwrap(),
        "POST",
        Vec::new(),
        LiveBody::new(Some("formdata"), "", Vec::new()).with_formdata(parts),
    )
}

#[test]
fn given_a_form_data_body_when_script_reads_it_then_every_part_is_visible() {
    let outcome = Case::http(
        "console.log(pm.request.body.mode, pm.request.body.formdata.count(), pm.request.body.formdata.get(\"clientid\"));
       console.log(JSON.stringify(pm.request.body.formdata.toJSON()));",
        Some(form_data_request()),
    )
    .run(&mut VariableStore::new());
    assert_eq!(
        texts(&outcome.unwrap()),
        [
            "formdata 2 1",
            "[{\"key\":\"clientid\",\"value\":\"1\",\"type\":\"text\"},{\"key\":\"receipt\",\"value\":\"\",\"type\":\"file\",\"src\":\"receipt.pdf\",\"contentType\":\"application/pdf\"}]",
        ]
    );
}

#[test]
fn given_a_script_editing_form_data_when_run_then_the_request_holds_the_edited_parts() {
    let mut case = Case::http(
        "pm.request.body.formdata.upsert({ key: \"clientid\", value: \"2\", type: \"text\" });
       pm.request.body.formdata.remove(\"receipt\");
       pm.request.body.formdata.add({ key: \"docs\", type: \"file\", src: [\"a.pdf\", \"b.pdf\"] });",
        Some(form_data_request()),
    );
    case.run_in(&mut Sandbox::new().unwrap(), &mut VariableStore::new())
        .unwrap();
    let body = case.request.body();
    assert!(body.changed());
    assert_eq!(
        body.formdata().all(),
        [
            form_part("clientid", "2", text_part()),
            form_part(
                "docs",
                "",
                FormPart {
                    kind: Some("file".to_owned()),
                    src: Some(FormSource::Many(vec![
                        "a.pdf".to_owned(),
                        "b.pdf".to_owned()
                    ])),
                    content_type: None,
                },
            ),
        ]
    );
}

#[test]
fn given_no_form_data_body_when_script_reads_it_then_the_list_is_empty_rather_than_undefined() {
    let outcome = Case::http("console.log(pm.request.body.formdata.count());", None)
        .run(&mut VariableStore::new());
    assert_eq!(texts(&outcome.unwrap()), ["0"]);
}

#[test]
fn given_a_script_assigning_form_data_when_run_then_it_is_told_to_use_the_list() {
    let error = Case::http("pm.request.body.formdata = [];", Some(form_data_request()))
        .run(&mut VariableStore::new())
        .unwrap_err();
    assert!(
        error
            .message
            .contains("pm.request.body.formdata must be edited through its PropertyList methods"),
        "{}",
        error.message
    );
}

#[test]
fn given_a_script_using_crypto_js_when_run_then_the_digest_matches_node() {
    let mut store = VariableStore::new();
    Case::http(
        "pm.environment.set(\"sig\", CryptoJS.SHA256(\"11|payload\").toString());",
        None,
    )
    .run(&mut store)
    .unwrap();
    assert_eq!(
        store.get("sig"),
        Some("b1b65969fd6cfff54cab49e5e9b3d7cee696f0e714c68d766616690fe26504dc")
    );
}
