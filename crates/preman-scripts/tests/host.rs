//! What `test/sandbox.test.ts` cannot reach from Node and the Rust host owns: `test/modules.test.ts`
//! ported (ADR-028), the two sandbox bugs ADR-010 fixes, `pm.sendRequest` against a fake HTTP
//! port, timers, the observer, inherited origins, and what one script leaves for the next.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use core_errors_rs::{Exit, PremanError};
use core_scripts_rs::live::{LiveBody, LiveRequest, Url};
use core_scripts_rs::send::{Completion, Header, HeaderValue, HttpCall, HttpOutcome, HttpPort};
use core_scripts_rs::{
    ConsoleLine, GroupKind, Sandbox, ScriptObserver, ScriptOrigin, ScriptOutcome, ScriptRun,
    SideRequestRecord, TestResult,
};
use core_vars_rs::port::store::{Scope, VariableStore};
use indexmap::IndexMap;

const PACKAGES: [&str; 12] = [
    "ajv",
    "atob",
    "btoa",
    "chai",
    "cheerio",
    "crypto-js",
    "csv-parse/lib/sync",
    "lodash",
    "moment",
    "tv4",
    "uuid",
    "xml2js",
];

fn request() -> LiveRequest {
    LiveRequest::http(
        Url::parse("http://host/pay", Vec::new()).unwrap(),
        "POST",
        Vec::new(),
        LiveBody::new(None, "", Vec::new()),
    )
}

struct Script<'a> {
    code: &'a str,
    origin: ScriptOrigin,
    timeout_ms: u64,
    http: Option<Rc<dyn HttpPort>>,
    observer: Option<Rc<dyn ScriptObserver>>,
}

impl<'a> Script<'a> {
    fn new(code: &'a str) -> Self {
        Self {
            code,
            origin: ScriptOrigin::request(),
            timeout_ms: 5000,
            http: None,
            observer: None,
        }
    }

    fn run_in(
        self,
        sandbox: &mut Sandbox,
        store: &mut VariableStore,
    ) -> Result<ScriptOutcome, PremanError> {
        let mut live = request();
        let mut run = ScriptRun::new(self.code, store, &mut live, "Probe", "beforeInvoke");
        run.origin = self.origin;
        run.timeout_ms = self.timeout_ms;
        if let Some(http) = self.http {
            run.http = http;
        }
        run.observer = self.observer;
        sandbox.run(run)
    }

    fn run(self) -> Result<ScriptOutcome, PremanError> {
        self.run_in(&mut Sandbox::new().unwrap(), &mut VariableStore::new())
    }
}

fn logs(code: &str) -> Vec<String> {
    texts(&Script::new(code).run().unwrap())
}

fn texts(outcome: &ScriptOutcome) -> Vec<String> {
    outcome.logs.iter().map(|l| l.text.clone()).collect()
}

fn failure(code: &str) -> PremanError {
    Script::new(code).run().unwrap_err()
}

// --- test/modules.test.ts -------------------------------------------------------------------

#[test]
fn given_every_allowlisted_package_when_required_then_it_loads() {
    for name in PACKAGES {
        let code = format!(
            "const m = require({name:?}); console.log(typeof m === \"object\" || typeof m === \"function\");"
        );
        assert_eq!(logs(&code), ["true"], "{name}");
    }
}

#[test]
fn given_lodash_when_required_then_pick_works() {
    assert_eq!(
        logs("console.log(JSON.stringify(require(\"lodash\").pick({ a: 1, b: 2 }, [\"a\"])));"),
        ["{\"a\":1}"]
    );
}

#[test]
fn given_same_module_twice_when_required_then_same_instance() {
    assert_eq!(
        logs("console.log(require(\"moment\") === require(\"moment\"));"),
        ["true"]
    );
}

#[test]
fn given_csv_parse_alias_when_required_then_parses() {
    assert_eq!(
        logs(
            "console.log(JSON.stringify(require(\"csv-parse/lib/sync\").parse(\"a,b\\n1,2\", { columns: true })));"
        ),
        ["[{\"a\":\"1\",\"b\":\"2\"}]"]
    );
}

#[test]
fn given_fs_when_required_then_actionable_cli_error() {
    for name in ["fs", "node:fs"] {
        let error = failure(&format!("require({name:?});"));
        assert_eq!(error.exit_code, Exit::Cli);
        assert_eq!(
            error.message,
            format!("sandbox require() cannot load \"{name}\"")
        );
        assert!(
            error.details.iter().any(|d| d.contains("lodash")),
            "{:?}",
            error.details
        );
    }
}

#[test]
fn given_relative_path_when_required_then_refused() {
    assert_eq!(
        failure("require(\"./helper.js\");").message,
        "sandbox require() cannot load \"./helper.js\""
    );
}

#[test]
fn given_no_name_when_required_then_refused() {
    assert_eq!(
        failure("require(undefined);").message,
        "sandbox require() cannot load without a module name"
    );
}

#[test]
fn given_chai_when_required_twice_then_same_configured_instance() {
    assert_eq!(
        logs(
            "const a = require(\"chai\"); console.log(a === require(\"chai\"), a.config.truncateThreshold, typeof a.expect);"
        ),
        ["true 400 function"]
    );
}

#[test]
fn given_libraries_needing_function_when_used_then_they_work() {
    assert_eq!(
        logs(
            "const Ajv = require(\"ajv\"); const ajv = new Ajv(); \
             const check = ajv.compile({ type: \"object\", required: [\"id\"] }); \
             console.log(check({ id: 1 }), check({}), _.template(\"hi <%= name %>\")({ name: \"x\" }));"
        ),
        ["true false hi x"]
    );
}

#[test]
fn given_remaining_libraries_when_used_then_they_answer() {
    assert_eq!(
        logs(
            "console.log(require(\"uuid\").v4().length, require(\"tv4\").validate(1, { type: \"number\" }), \
             require(\"atob\")(require(\"btoa\")(\"ok\")));"
        ),
        ["36 true ok"]
    );
}

// --- ADR-010: one realm, a deadline after await ----------------------------------------------

#[test]
fn given_one_realm_when_checking_array_instanceof_then_true() {
    assert_eq!(
        logs(
            "console.log([] instanceof Array, {} instanceof Object, JSON.parse(\"[]\") instanceof Array);"
        ),
        ["true true true"]
    );
}

// --- ADR-036: a fresh realm per script, modules kept in the module realm ----------------------

#[test]
fn given_two_scripts_in_one_sandbox_when_first_patches_built_ins_then_second_has_fresh_ones() {
    let mut sandbox = Sandbox::new().unwrap();
    let mut store = VariableStore::new();
    Script::new(
        "Array.prototype.first = function () { return this[0]; }; \
         Object.prototype.polluted = true; JSON.stringify = () => \"patched\"; Math.PI = 3;",
    )
    .run_in(&mut sandbox, &mut store)
    .unwrap();
    let outcome = Script::new(
        "console.log(typeof [].first, ({}).polluted, JSON.stringify({ a: 1 }), Math.PI > 3);",
    )
    .run_in(&mut sandbox, &mut store)
    .unwrap();
    assert_eq!(texts(&outcome), ["undefined undefined {\"a\":1} true"]);
}

#[test]
fn given_library_values_when_checked_against_script_built_ins_then_instanceof_holds() {
    assert_eq!(
        logs(
            "const _ = require(\"lodash\"); const moment = require(\"moment\"); \
             console.log(_.map([1], (x) => x) instanceof Array, _.clone({}) instanceof Object, \
             moment(0).toDate() instanceof Date, _.noop instanceof Object, \
             require(\"csv-parse/lib/sync\").parse(\"a,b\")[0] instanceof Array, \
             pm.response === undefined, [] instanceof Array, Array.isArray(_.range(2)));"
        ),
        ["true true true true true true true true"]
    );
}

#[test]
fn given_errors_from_either_realm_when_asserted_then_chai_and_logs_see_their_class() {
    let outcome = Script::new(
        "pm.test(\"script error\", () => pm.expect(() => { throw new TypeError(\"x\"); }).to.throw(TypeError)); \
         pm.test(\"library error\", () => pm.expect(() => require(\"lodash\").template(\"<%= a b %>\")()).to.throw(SyntaxError)); \
         pm.test(\"instance\", () => pm.expect(require(\"lodash\").range(1)).to.be.an.instanceof(Array)); \
         pm.test(\"fails\", () => pm.expect(1).to.equal(2)); \
         class Mine extends Array {} \
         console.log(new Mine() instanceof Mine, [] instanceof Mine, new Mine() instanceof Array);",
    )
    .run()
    .unwrap();
    let tests: Vec<(String, String)> = outcome
        .tests
        .iter()
        .map(|t| (t.name.clone(), t.error.clone().unwrap_or_default()))
        .collect();
    assert_eq!(
        tests,
        [
            ("script error".to_string(), String::new()),
            ("library error".to_string(), String::new()),
            ("instance".to_string(), String::new()),
            ("fails".to_string(), "expected 1 to equal 2".to_string()),
        ]
    );
    assert_eq!(texts(&outcome), ["true false true"]);
}

#[test]
fn given_script_values_when_handed_to_a_library_then_it_reads_them() {
    assert_eq!(
        logs(
            "const CryptoJS = require(\"crypto-js\"); \
             const words = CryptoJS.lib.WordArray.create(new Uint8Array([104, 105])); \
             console.log(CryptoJS.enc.Utf8.stringify(words), require(\"moment\").utc(new Date(0)).year(), \
             require(\"lodash\").isPlainObject({}), require(\"lodash\").isDate(new Date()));"
        ),
        ["hi 1970 true true"]
    );
}

#[test]
fn given_infinite_loop_after_await_when_run_then_times_out() {
    let mut script = Script::new("await null; while (true) {}");
    script.timeout_ms = 50;
    assert_eq!(
        script.run().unwrap_err().message,
        "script \"beforeInvoke\" timed out after 50ms"
    );
}

#[test]
fn given_infinite_loop_in_timer_when_run_then_times_out() {
    let mut script = Script::new(
        "setTimeout(() => { while (true) {} }, 1); await new Promise((r) => setTimeout(r, 5));",
    );
    script.timeout_ms = 50;
    assert_eq!(
        script.run().unwrap_err().message,
        "script \"beforeInvoke\" timed out after 50ms"
    );
}

// --- timers -----------------------------------------------------------------------------------

#[test]
fn given_timers_when_run_then_fire_in_order_and_clear_works() {
    assert_eq!(
        logs(
            "setTimeout(() => console.log(\"b\"), 20); setTimeout(() => console.log(\"a\"), 5); \
             const t = setTimeout(() => console.log(\"never\"), 1); clearTimeout(t); \
             await new Promise((r) => setTimeout(r, 30));"
        ),
        ["a", "b"]
    );
}

#[test]
fn given_throwing_timer_when_run_then_error_logged_and_script_continues() {
    let outcome = Script::new("setTimeout(() => { throw new Error(\"tick\"); }, 1); await new Promise((r) => setTimeout(r, 10)); console.log(\"after\");")
        .run()
        .unwrap();
    let lines: Vec<(String, String)> = outcome
        .logs
        .iter()
        .map(|l| (l.level.clone(), l.text.clone()))
        .collect();
    assert_eq!(
        lines,
        [
            ("error".to_string(), "tick".to_string()),
            ("log".to_string(), "after".to_string())
        ]
    );
}

// --- origins and what survives a script ------------------------------------------------------

#[test]
fn given_inherited_script_when_it_throws_then_message_prefixed_and_group_aborted() {
    let mut script = Script::new("console.log(\"x\"); throw new Error(\"nope\");");
    script.origin = ScriptOrigin::of(GroupKind::Collection, "Payments");
    let error = script.run().unwrap_err();
    assert_eq!(
        error.message,
        "collection Payments script \"beforeInvoke\" failed: nope"
    );
    assert_eq!(error.details, ["log: x"]);
    assert!(error.aborts_group);
}

#[test]
fn given_request_script_when_it_throws_then_group_not_aborted() {
    assert!(!failure("throw new Error(\"nope\");").aborts_group);
}

#[test]
fn given_two_scripts_in_one_sandbox_when_first_sets_globals_then_second_does_not_see_them() {
    let mut sandbox = Sandbox::new().unwrap();
    let mut store = VariableStore::new();
    Script::new("globalThis.leak = 1; var declared = 2; pm.environment.set(\"kept\", \"yes\");")
        .run_in(&mut sandbox, &mut store)
        .unwrap();
    let outcome = Script::new(
        "console.log(typeof leak, typeof declared, pm.environment.get(\"kept\"), typeof pm);",
    )
    .run_in(&mut sandbox, &mut store)
    .unwrap();
    assert_eq!(texts(&outcome), ["undefined undefined yes object"]);
    assert_eq!(store.get_in(Scope::Environment, "kept"), Some("yes"));
}

#[test]
fn given_two_scripts_in_one_sandbox_when_first_marks_a_module_then_second_sees_the_same_instance() {
    let mut sandbox = Sandbox::new().unwrap();
    let mut store = VariableStore::new();
    Script::new("require(\"lodash\").marker = 7;")
        .run_in(&mut sandbox, &mut store)
        .unwrap();
    let outcome = Script::new("console.log(require(\"lodash\").marker, _.marker);")
        .run_in(&mut sandbox, &mut store)
        .unwrap();
    assert_eq!(texts(&outcome), ["7 7"]);
}

#[test]
fn given_dynamic_variable_when_replace_in_then_generated() {
    assert_eq!(
        logs("console.log(pm.variables.replaceIn(\"{{$guid}}\").length);"),
        ["36"]
    );
}

// --- observer -------------------------------------------------------------------------------

#[derive(Default)]
struct Recorder {
    seen: RefCell<Vec<String>>,
}

impl ScriptObserver for Recorder {
    fn on_log(&self, line: &ConsoleLine) {
        self.seen.borrow_mut().push(format!("log {}", line.text));
    }
    fn on_test(&self, result: &TestResult) {
        self.seen.borrow_mut().push(format!("test {}", result.name));
    }
    fn on_side_request(&self, record: &SideRequestRecord) {
        self.seen
            .borrow_mut()
            .push(format!("send {} {}", record.method, record.status_code));
    }
}

// --- pm.sendRequest ---------------------------------------------------------------------------

/// Answers on another thread, as a real client would; `http://down/...` never answers.
#[derive(Default)]
struct FakeHttp {
    calls: Arc<Mutex<Vec<HttpCall>>>,
}

impl HttpPort for FakeHttp {
    fn resolve_url(&self, raw: &str) -> Result<String, PremanError> {
        Ok(if raw.contains("://") {
            raw.to_string()
        } else {
            format!("http://{raw}")
        })
    }
    fn normalize_headers(
        &self,
        source: &serde_json::Value,
        _label: &str,
    ) -> Result<Vec<Header>, PremanError> {
        Ok(match source {
            serde_json::Value::Object(map) => map
                .iter()
                .map(|(k, v)| Header {
                    key: k.clone(),
                    value: v.as_str().unwrap_or_default().to_string(),
                })
                .collect(),
            serde_json::Value::Array(items) => items
                .iter()
                .map(|i| Header {
                    key: i["key"].as_str().unwrap_or_default().to_string(),
                    value: i["value"].as_str().unwrap_or_default().to_string(),
                })
                .collect(),
            _ => Vec::new(),
        })
    }
    fn apply_auth(
        &self,
        _auth: Option<&serde_json::Value>,
        _headers: &mut Vec<Header>,
        _url: &mut String,
        _store: &VariableStore,
    ) -> Result<(), PremanError> {
        Ok(())
    }
    fn invoke(&self, call: HttpCall, done: Completion) {
        self.calls.lock().unwrap().push(call.clone());
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(2));
            let down = call.url.starts_with("http://down");
            let mut headers = IndexMap::new();
            headers.insert(
                "content-type".to_string(),
                HeaderValue::One("application/json".into()),
            );
            done(Ok(HttpOutcome {
                ok: !down,
                status_code: if down { 0 } else { 200 },
                status_message: if down { String::new() } else { "OK".into() },
                message: if down {
                    "connect ECONNREFUSED".into()
                } else {
                    String::new()
                },
                method: call.method.clone(),
                final_url: call.url.clone(),
                body: if down {
                    String::new()
                } else {
                    format!("{{\"echo\":{:?}}}", call.body.unwrap_or_default())
                },
                headers: if down { IndexMap::new() } else { headers },
                duration_ms: 2,
            }));
        });
    }
    fn cookie(&self, name: &str) -> Option<String> {
        (name == "session").then(|| "abc".to_string())
    }
    fn cookies(&self) -> IndexMap<String, String> {
        IndexMap::from([("session".to_string(), "abc".to_string())])
    }
}

fn send(code: &str) -> (Result<ScriptOutcome, PremanError>, Vec<HttpCall>) {
    let http = FakeHttp::default();
    let calls = http.calls.clone();
    let mut script = Script::new(code);
    script.http = Some(Rc::new(http));
    let mut store = VariableStore::new();
    store.set(Scope::Environment, "token", "t-1");
    let result = script.run_in(&mut Sandbox::new().unwrap(), &mut store);
    let calls = calls.lock().unwrap().clone();
    (result, calls)
}

#[test]
fn given_awaited_send_when_run_then_response_and_record() {
    let (result, calls) = send(
        "const res = await pm.sendRequest({ url: \"http://host/echo\", method: \"post\", \
         header: { Authorization: \"Bearer {{token}}\" }, body: { mode: \"json\", raw: \"{{token}}\" } }); \
         console.log(res.code, res.status, res.json().echo, res.headers.get(\"Content-Type\"));",
    );
    let outcome = result.unwrap();
    assert_eq!(texts(&outcome), ["200 OK t-1 application/json"]);
    assert_eq!(
        outcome.side_requests,
        [SideRequestRecord {
            method: "POST".into(),
            url: "http://host/echo".into(),
            status_code: 200,
            status_message: "OK".into(),
            message: String::new(),
            ok: true,
            duration_ms: 2,
        }]
    );
    let call = &calls[0];
    assert_eq!(call.method, "POST");
    assert_eq!(call.body.as_deref(), Some("t-1"));
    assert_eq!(
        call.headers,
        [
            Header {
                key: "Authorization".into(),
                value: "Bearer t-1".into()
            },
            Header {
                key: "content-type".into(),
                value: "application/json".into()
            },
        ]
    );
    assert_eq!(call.timeout_ms, 5000);
}

#[test]
fn given_callback_send_when_run_then_callback_receives_response() {
    let (result, _) = send(
        "await new Promise((done) => pm.sendRequest(\"host/cb\", (err, res) => { console.log(err, res.code, res.text()); done(); }));",
    );
    assert_eq!(texts(&result.unwrap()), ["null 200 {\"echo\":\"\"}"]);
}

#[test]
fn given_no_response_with_callback_when_run_then_callback_gets_error() {
    let (result, _) = send(
        "await new Promise((done) => pm.sendRequest(\"http://down/x\", (err, res) => { console.log(err.message, res); done(); }));",
    );
    assert_eq!(texts(&result.unwrap()), ["connect ECONNREFUSED undefined"]);
}

#[test]
fn given_unobserved_failed_send_when_script_ends_then_script_fails() {
    let (result, _) = send("pm.sendRequest(\"http://down/x\");");
    assert_eq!(
        result.unwrap_err().message,
        "script \"beforeInvoke\" failed: connect ECONNREFUSED"
    );
}

#[test]
fn given_caught_failed_send_when_script_ends_then_script_passes() {
    let (result, _) =
        send("pm.sendRequest(\"http://down/x\").catch((e) => console.log(\"caught\", e.message));");
    assert_eq!(texts(&result.unwrap()), ["caught connect ECONNREFUSED"]);
}

#[test]
fn given_eleven_sends_when_run_then_the_eleventh_is_refused() {
    let (result, calls) =
        send("for (let i = 0; i < 11; i++) await pm.sendRequest(\"http://host/\" + i);");
    let error = result.unwrap_err();
    assert_eq!(
        error.message,
        "pm.sendRequest was called more than 10 times in one script"
    );
    assert_eq!(
        error.details,
        ["move the loop out of the script, or split the work across requests"]
    );
    assert_eq!(calls.len(), 10);
}

#[test]
fn given_bad_input_when_sending_then_typescript_error() {
    let (result, _) = send("await pm.sendRequest(42);");
    let error = result.unwrap_err();
    assert_eq!(error.message, "pm.sendRequest could not read the request");
    assert_eq!(
        error.details,
        [
            "expected a string or an object, got number",
            "pass a url string, or { url, method, header, body: { mode, raw } }"
        ]
    );
}

#[test]
fn given_cookies_when_read_then_from_the_jar() {
    let (result, _) = send(
        "console.log(pm.cookies.get(\"session\"), pm.cookies.has(\"nope\"), JSON.stringify(pm.cookies.toObject()));",
    );
    assert_eq!(texts(&result.unwrap()), ["abc false {\"session\":\"abc\"}"]);
}

#[test]
fn given_observer_when_run_then_sees_logs_tests_and_sends_as_they_happen() {
    let recorder = Rc::new(Recorder::default());
    let mut script = Script::new(
        "console.log(\"one\"); pm.test(\"t\", () => {}); await pm.sendRequest(\"http://host/x\"); console.log(\"two\");",
    );
    script.http = Some(Rc::new(FakeHttp::default()));
    script.observer = Some(recorder.clone());
    script.run().unwrap();
    assert_eq!(
        *recorder.seen.borrow(),
        ["log one", "test t", "send GET 200", "log two"]
    );
}
