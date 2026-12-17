//! A code mock's realm (record 126): the Node facade of `js/mock.ts` driven call by call.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use preman_scripts::mock::{
    MockEnd, MockRealm, MockRealmOptions, MockRequest, MockStateHost, StateReply,
};
use serde_json::{Value, json};

const FILE: &str = "postman/mocks/cart/default.js";
const ABSOLUTE: &str = "/ws/postman/mocks/cart/default.js";

/// `pm.state` as a map per session; enough to see what the realm forwards.
#[derive(Default)]
struct Memory {
    sessions: RefCell<HashMap<String, HashMap<String, Value>>>,
    ops: RefCell<Vec<String>>,
}

impl MockStateHost for Memory {
    fn state(
        &self,
        session: &str,
        op: &str,
        key: Option<&str>,
        args: &str,
    ) -> Result<StateReply, String> {
        self.ops
            .borrow_mut()
            .push(format!("{session} {op} {}", key.unwrap_or("-")));
        let args: Vec<Value> = serde_json::from_str(args).map_err(|e| e.to_string())?;
        let mut sessions = self.sessions.borrow_mut();
        let values = sessions.entry(session.to_string()).or_default();
        let key = key.unwrap_or_default().to_string();
        let answer = match op {
            "get" => values.get(&key).cloned(),
            "set" => {
                values.insert(key, args.into_iter().next().unwrap_or(Value::Null));
                None
            }
            "increment" => {
                let next = values.get(&key).and_then(Value::as_f64).unwrap_or(0.0)
                    + args.first().and_then(Value::as_f64).unwrap_or(1.0);
                values.insert(key, json!(next));
                Some(json!(next))
            }
            other => return Err(format!("unknown op {other}")),
        };
        Ok(answer.map(|value| value.to_string()).into())
    }
}

fn realm_with(memory: Rc<Memory>, timeout: Duration) -> MockRealm {
    let mut options = MockRealmOptions::new(4500, "/ws/postman/mocks/cart");
    options.timeout = timeout;
    options.environment.insert("tax".into(), "0.1".into());
    MockRealm::new(&options, memory).expect("the realm starts")
}

fn loaded(source: &str) -> (MockRealm, Rc<Memory>) {
    let memory = Rc::new(Memory::default());
    let mut realm = realm_with(memory.clone(), Duration::from_secs(5));
    realm
        .load("default", FILE, ABSOLUTE, source)
        .expect("the file loads");
    (realm, memory)
}

fn call(method: &str, url: &str, body: &str) -> MockRequest {
    MockRequest {
        scenario: "default".into(),
        session: "shared".into(),
        method: method.into(),
        url: url.into(),
        headers: vec![("Content-Type".into(), "application/json".into())],
        body: body.as_bytes().to_vec(),
        remote_address: "127.0.0.1".into(),
        remote_port: 50000,
    }
}

fn answered(end: &MockEnd) -> (u16, Value) {
    let MockEnd::Answered(response) = end else {
        panic!("expected an answer, got {end:?}");
    };
    let body = serde_json::from_slice(&response.body).unwrap_or(Value::Null);
    (response.status, body)
}

const CART: &str = r#"
const http = require("http");
let calls = 0;
const server = http.createServer(async (req, res) => {
  calls += 1;
  const cart = (await pm.state.get("cart")) || [];
  if (req.method === "POST" && req.url === "/cart/items") {
    cart.push(req.body.sku);
    await pm.state.set("cart", cart);
    res.writeHead(201, { "Content-Type": "application/json" });
    res.end(JSON.stringify({ items: cart, calls }));
    return;
  }
  res.statusCode = 404;
  res.setHeader("Content-Type", "application/json");
  res.end(JSON.stringify({ error: "Not found", path: req.url }));
});
server.listen(process.env.PORT || 4500, () => console.log("listening on", process.env.PORT));
"#;

#[test]
fn given_cart_handler_when_called_twice_then_module_and_state_carry_over() {
    let (mut realm, memory) = loaded(CART);
    let first = realm.call(&call("POST", "/cart/items", r#"{"sku":"a"}"#));
    let second = realm.call(&call("POST", "/cart/items", r#"{"sku":"b"}"#));
    assert_eq!(
        answered(&first.end),
        (201, json!({ "items": ["a"], "calls": 1 }))
    );
    assert_eq!(
        answered(&second.end),
        (201, json!({ "items": ["a", "b"], "calls": 2 }))
    );
    assert_eq!(
        memory.ops.borrow()[..2],
        ["shared get cart", "shared set cart"]
    );
}

#[test]
fn given_listen_callback_when_loaded_then_it_runs_with_the_bound_port() {
    let memory = Rc::new(Memory::default());
    let mut realm = realm_with(memory, Duration::from_secs(5));
    let load = realm
        .load("default", FILE, ABSOLUTE, CART)
        .expect("the file loads");
    assert_eq!(load.notes.len(), 1);
    assert_eq!(load.notes[0].kind, "log");
    assert_eq!(load.notes[0].text, "listening on 4500");
}

#[test]
fn given_unknown_path_when_called_then_handler_answers_404_with_headers() {
    let (mut realm, _) = loaded(CART);
    let report = realm.call(&call("GET", "/nope?x=1", ""));
    let MockEnd::Answered(response) = &report.end else {
        panic!("expected an answer");
    };
    assert_eq!(response.status, 404);
    assert_eq!(
        response.headers,
        [("Content-Type".to_string(), "application/json".to_string())]
    );
    assert_eq!(answered(&report.end).1["path"], "/nope?x=1");
}

#[test]
fn given_handler_reading_data_events_after_an_await_when_called_then_whole_body_arrives() {
    let (mut realm, _) = loaded(
        r#"
require("node:http").createServer(async (req, res) => {
  await Promise.resolve();
  let raw = "";
  req.setEncoding("utf8");
  req.on("data", (chunk) => (raw += chunk));
  req.on("end", () => res.end(JSON.stringify({ raw, parsed: req.body, query: req.query })));
}).listen();
"#,
    );
    let report = realm.call(&call("PUT", "/items?id=7&id=8", r#"{"n":1}"#));
    assert_eq!(
        answered(&report.end).1,
        json!({ "raw": "{\"n\":1}", "parsed": { "n": 1 }, "query": { "id": ["7", "8"] } })
    );
}

#[test]
fn given_handler_that_throws_when_called_then_failed_with_its_message() {
    let (mut realm, _) =
        loaded(r#"require("http").createServer(() => { throw new Error("kaboom"); }).listen();"#);
    let report = realm.call(&call("GET", "/", ""));
    let MockEnd::Failed { message, stack } = report.end else {
        panic!("expected a failure");
    };
    assert_eq!(message, "kaboom");
    assert!(stack.is_some_and(|stack| stack.contains(FILE)));
}

#[test]
fn given_async_handler_that_rejects_when_called_then_failed() {
    let (mut realm, _) =
        loaded(r#"require("http").createServer(async () => { await null; null.x; }).listen();"#);
    let report = realm.call(&call("GET", "/", ""));
    assert!(matches!(report.end, MockEnd::Failed { .. }), "{report:?}");
}

#[test]
fn given_handler_that_never_ends_when_called_then_no_answer_at_once() {
    let (mut realm, _) = loaded(r#"require("http").createServer(() => {}).listen();"#);
    let started = Instant::now();
    let report = realm.call(&call("GET", "/", ""));
    assert_eq!(report.end, MockEnd::NoAnswer);
    assert!(started.elapsed() < Duration::from_secs(1));
}

#[test]
fn given_handler_waiting_on_a_timer_when_called_then_answered_after_it() {
    let (mut realm, _) = loaded(
        r#"require("http").createServer((req, res) => setTimeout(() => res.end("late"), 40)).listen();"#,
    );
    let started = Instant::now();
    let report = realm.call(&call("GET", "/", ""));
    let MockEnd::Answered(response) = report.end else {
        panic!("expected an answer");
    };
    assert_eq!(response.body, b"late");
    assert!(started.elapsed() >= Duration::from_millis(40));
}

#[test]
fn given_endless_loop_when_called_then_interrupted_and_realm_spoiled() {
    let memory = Rc::new(Memory::default());
    let mut realm = realm_with(memory, Duration::from_millis(100));
    realm
        .load(
            "default",
            FILE,
            ABSOLUTE,
            r#"require("http").createServer(() => { for (;;) {} }).listen();"#,
        )
        .expect("the file loads");
    let report = realm.call(&call("GET", "/", ""));
    assert_eq!(report.end, MockEnd::Interrupted);
    assert!(report.end.spoils_realm());
}

#[test]
fn given_require_fs_when_loaded_then_error_says_it_needs_node() {
    let memory = Rc::new(Memory::default());
    let mut realm = realm_with(memory, Duration::from_secs(5));
    let error = realm
        .load("default", FILE, ABSOLUTE, r#"const fs = require("fs");"#)
        .expect_err("fs is refused");
    assert!(
        error.message.starts_with("require(\"fs\") needs Node"),
        "{}",
        error.message
    );
}

#[test]
fn given_file_without_a_server_when_loaded_then_error_names_the_file() {
    let memory = Rc::new(Memory::default());
    let mut realm = realm_with(memory, Duration::from_secs(5));
    let error = realm
        .load("default", FILE, ABSOLUTE, "const x = 1;")
        .expect_err("no server");
    assert_eq!(
        error.message,
        format!("{FILE} made no server: a code mock calls http.createServer")
    );
}

#[test]
fn given_syntax_error_when_loaded_then_error_is_the_engines() {
    let memory = Rc::new(Memory::default());
    let mut realm = realm_with(memory, Duration::from_secs(5));
    let error = realm
        .load("default", FILE, ABSOLUTE, "const = ;")
        .expect_err("not JavaScript");
    assert!(
        error.message.starts_with("SyntaxError"),
        "{}",
        error.message
    );
}

#[test]
fn given_console_and_pm_test_when_called_then_notes_belong_to_the_call() {
    let (mut realm, _) = loaded(
        r#"
require("http").createServer((req, res) => {
  console.warn("careful", { n: 1 });
  pm.test("is a GET", () => pm.expect(req.method).to.equal("GET"));
  pm.test("is a POST", () => pm.expect(req.method).to.equal("POST"));
  res.end();
}).listen();
"#,
    );
    let report = realm.call(&call("GET", "/", ""));
    let notes: Vec<_> = report
        .notes
        .iter()
        .map(|note| {
            (
                note.kind.as_str(),
                note.text.as_str(),
                note.detail.is_some(),
            )
        })
        .collect();
    assert_eq!(
        notes,
        [
            ("warn", "careful {\"n\":1}", false),
            ("passed", "is a GET", false),
            ("failed", "is a POST", true),
        ]
    );
}

#[test]
fn given_interval_at_top_level_when_timers_run_between_calls_then_it_fires() {
    let (mut realm, _) = loaded(
        r#"
let ticks = 0;
setInterval(() => { ticks += 1; }, 10);
require("http").createServer((req, res) => res.end(String(ticks))).listen();
"#,
    );
    let due = realm.next_timer().expect("an interval is set");
    std::thread::sleep(due.saturating_duration_since(Instant::now()) + Duration::from_millis(5));
    let (_, spoiled) = realm.run_timers();
    assert!(!spoiled);
    let MockEnd::Answered(response) = realm.call(&call("GET", "/", "")).end else {
        panic!("expected an answer");
    };
    assert_eq!(response.body, b"1");
}

#[test]
fn given_node_modules_when_required_then_crypto_url_and_bundled_libraries_work() {
    let (mut realm, _) = loaded(
        r#"
const crypto = require("crypto");
const { URL } = require("url");
const qs = require("querystring");
const _ = require("lodash");
const path = require("path");
require("http").createServer((req, res) => {
  const url = new URL(req.url, "http://localhost");
  res.end(JSON.stringify({
    sha: crypto.createHash("sha256").update("abc").digest("hex"),
    hmac: crypto.createHmac("sha1", "key").update("text").digest("base64"),
    uuid: crypto.randomUUID().length,
    id: url.searchParams.get("id"),
    qs: qs.stringify({ a: [1, 2] }),
    chunk: _.chunk([1, 2, 3], 2),
    joined: path.join("/a", "b/../c", "d.json"),
    env: pm.environment.get("tax"),
  }));
}).listen();
"#,
    );
    let report = realm.call(&call("GET", "/x?id=42", ""));
    assert_eq!(
        answered(&report.end).1,
        json!({
            "sha": "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            "hmac": "Np4pWetJRQM4shJ0j3fY3tdIR7s=",
            "uuid": 36,
            "id": "42",
            "qs": "a=1&a=2",
            "chunk": [[1, 2], [3]],
            "joined": "/a/c/d.json",
            "env": "0.1",
        })
    );
}

#[test]
fn given_binary_body_when_answered_then_bytes_survive() {
    let (mut realm, _) = loaded(
        r#"require("http").createServer((req, res) => res.end(Buffer.from([0, 255, 128, 10]))).listen();"#,
    );
    let MockEnd::Answered(response) = realm.call(&call("GET", "/", "")).end else {
        panic!("expected an answer");
    };
    assert_eq!(response.body, [0, 255, 128, 10]);
}

#[test]
fn given_state_session_when_called_then_host_sees_the_calls_session() {
    let (mut realm, memory) = loaded(CART);
    let mut request = call("POST", "/cart/items", r#"{"sku":"a"}"#);
    request.session = "alice".into();
    realm.call(&request);
    assert_eq!(
        memory.ops.borrow()[..],
        ["alice get cart", "alice set cart"]
    );
}

#[test]
fn given_second_scenario_file_when_loaded_then_its_server_answers_its_calls() {
    let (mut realm, _) = loaded(CART);
    realm
        .load(
            "slow",
            "postman/mocks/cart/slow.js",
            "/ws/postman/mocks/cart/slow.js",
            r#"require("http").createServer((req, res) => res.end("slow")).listen();"#,
        )
        .expect("the scenario loads");
    let mut request = call("GET", "/", "");
    request.scenario = "slow".into();
    let MockEnd::Answered(response) = realm.call(&request).end else {
        panic!("expected an answer");
    };
    assert_eq!(response.body, b"slow");
}
