//! test/events.test.ts, test/select.test.ts (the half that needs a run) and the group half of
//! test/cancel.test.ts, ported as cargo tests (ADR-028).
#![allow(non_snake_case)]

mod support;

use std::sync::{Arc, Mutex, OnceLock};

use preman_errors::{Exit, PremanError};
use preman_runner::{
    AbortSignal, BodyStore, EnvironmentChoice, RunDraft, RunEvent, RunEventSink, RunPorts,
    RunSelectionArgs, RunSelectionResult, RunThread, SelectionPort, run_selection,
};
use preman_workspace::collections::{RunTarget, target_label};
use preman_workspace::environments::EnvironmentEntry;
use serde_json::Value;
use support::{Clone, Collect, Failure, servers, text};

const TIMEOUT_MS: u64 = 10_000;
const SCRIPT_TIMEOUT_MS: u64 = 5_000;
const DEAD_GRPC_TIMEOUT_MS: u64 = 1_000;
const RUN_ID: &str = "run-under-test";
const HTTP_TOKEN: &str = "jwt-123";
const LIFECYCLE_TYPES: [&str; 7] = [
    "run-start",
    "request-start",
    "request-sent",
    "response-head",
    "response-body",
    "request-end",
    "run-end",
];

struct Http {
    origin: String,
    _runtime: tokio::runtime::Runtime,
}

fn http() -> &'static str {
    static HTTP: OnceLock<Http> = OnceLock::new();
    &HTTP
        .get_or_init(|| {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .enable_all()
                .build()
                .expect("a runtime for the test server");
            let origin = runtime
                .block_on(servers::start_http())
                .expect("the test server binds");
            Http {
                origin,
                _runtime: runtime,
            }
        })
        .origin
}

fn selection_args(selector: &str) -> RunSelectionArgs {
    let dir = text(&support::fixture_http_ws());
    RunSelectionArgs {
        dir: dir.clone(),
        selector: Some(selector.to_owned()),
        env: EnvironmentChoice::Named("QC".into()),
        cert_base_dir: dir,
        timeout_ms: TIMEOUT_MS,
        script_timeout_ms: SCRIPT_TIMEOUT_MS,
        vars: [
            ("http_url".to_owned(), http().to_owned()),
            ("token".to_owned(), HTTP_TOKEN.to_owned()),
        ]
        .into_iter()
        .collect(),
        ..RunSelectionArgs::default()
    }
}

/// `{ dir: FIXTURE_WS, env: "LOCAL", timeoutMs: 1_000 }`: nothing listens on the LOCAL target.
fn dead_grpc(selector: &str) -> RunSelectionArgs {
    let dir = text(&support::fixture_ws());
    RunSelectionArgs {
        dir,
        env: EnvironmentChoice::Named("LOCAL".into()),
        timeout_ms: DEAD_GRPC_TIMEOUT_MS,
        ..selection_args(selector)
    }
}

struct Observed {
    events: Vec<Value>,
    result: Result<RunSelectionResult, PremanError>,
    bodies: Arc<Mutex<BodyStore>>,
}

fn observe(args: &RunSelectionArgs, with_bodies: bool) -> Observed {
    let sink = Collect::new(RUN_ID);
    let bodies = Arc::new(Mutex::new(BodyStore::new()));
    let result = run_selection(
        args,
        RunPorts {
            sink: Some(sink.clone()),
            bodies: with_bodies.then(|| bodies.clone()),
            ..RunPorts::default()
        },
    );
    let events = sink.json().as_array().cloned().unwrap_or_default();
    Observed {
        events,
        result,
        bodies,
    }
}

fn run_with_sink(selector: &str) -> Observed {
    observe(&selection_args(selector), true)
}

fn types_of(events: &[Value]) -> Vec<&str> {
    events.iter().filter_map(|e| e["type"].as_str()).collect()
}

fn lifecycle_of(events: &[Value]) -> Vec<&str> {
    types_of(events)
        .into_iter()
        .filter(|t| LIFECYCLE_TYPES.contains(t))
        .collect()
}

fn first_of<'a>(events: &'a [Value], kind: &str) -> Option<&'a Value> {
    events.iter().find(|e| e["type"] == kind)
}

fn all_of<'a>(events: &'a [Value], kind: &str) -> Vec<&'a Value> {
    events.iter().filter(|e| e["type"] == kind).collect()
}

fn ok(observed: &Observed) -> &RunSelectionResult {
    observed.result.as_ref().expect("the run resolves")
}

fn exit(code: Exit) -> Value {
    Value::from(code.code())
}

// run events, single request

#[test]
fn givenSink_whenRequestRuns_thenEventsArriveInLifecycleOrder() {
    let observed = run_with_sink("admin/Profile");
    assert_eq!(lifecycle_of(&observed.events), LIFECYCLE_TYPES);
}

#[test]
fn givenSink_whenRequestRuns_thenEveryEventCarriesTheRunId() {
    let observed = run_with_sink("admin/Profile");
    assert!(observed.events.iter().all(|e| e["runId"] == RUN_ID));
}

#[test]
fn givenSink_whenRequestRuns_thenNodeIdIsThePosixPathFromTheWorkspaceRoot() {
    let observed = run_with_sink("admin/Profile");
    assert_eq!(
        first_of(&observed.events, "request-start").map(|e| &e["nodeId"]),
        Some(&Value::from(
            "postman/collections/admin/Profile.request.yaml"
        ))
    );
}

#[test]
fn givenSink_whenRequestSent_thenTargetAndSentBodyDescribeTheWire() {
    let observed = run_with_sink("admin/Login");
    let sent = first_of(&observed.events, "request-sent").expect("request-sent");
    assert_eq!(sent["target"], format!("POST {}/login", http()));
    assert_eq!(sent["sent"]["method"], "POST");
    assert_eq!(sent["sent"]["url"], format!("{}/login", http()));
}

fn draft(yaml: &str, file_path: Option<String>) -> Option<RunDraft> {
    Some(RunDraft {
        document: preman_yaml::parse::parse(yaml, preman_yaml::parse::Mode::Strict).expect("yaml"),
        file_path,
    })
}

#[test]
fn given_a_draft_for_a_request_when_run_then_the_draft_is_sent_and_the_file_is_left_alone() {
    let args = RunSelectionArgs {
        draft: draft(
            "$kind: http-request\nurl: \"{{http_url}}/login?from=draft\"\nmethod: POST\n",
            None,
        ),
        ..selection_args("admin/Login")
    };
    let file = format!("{}/postman/collections/admin/Login.request.yaml", args.dir);
    let before = std::fs::read_to_string(&file).expect("login");

    let observed = observe(&args, false);

    let sent = first_of(&observed.events, "request-sent").expect("request-sent");
    assert_eq!(sent["sent"]["url"], format!("{}/login?from=draft", http()));
    assert_eq!(std::fs::read_to_string(&file).expect("login"), before);
}

#[test]
fn given_a_draft_no_file_holds_when_run_then_it_runs_in_its_folder_without_a_file() {
    let dir = text(&support::fixture_http_ws());
    let file_path = format!("{dir}/postman/collections/admin/Draft.request.yaml");
    let args = RunSelectionArgs {
        selector: None,
        draft: draft(
            "$kind: http-request\nname: Draft\nurl: \"{{http_url}}/login\"\nmethod: POST\n",
            Some(file_path.clone()),
        ),
        ..selection_args("admin/Login")
    };

    let observed = observe(&args, false);

    let start = first_of(&observed.events, "request-start").expect("request-start");
    assert_eq!(start["name"], "Draft");
    let sent = first_of(&observed.events, "request-sent").expect("request-sent");
    assert_eq!(sent["sent"]["url"], format!("{}/login", http()));
    assert!(!std::path::Path::new(&file_path).exists());
}

#[test]
fn given_a_draft_for_a_folder_when_run_then_it_is_refused() {
    let args = RunSelectionArgs {
        draft: draft("$kind: http-request\nurl: http://x\n", None),
        ..selection_args("admin")
    };

    let error = observe(&args, false).result.expect_err("a folder");

    assert!(error.message.contains("a draft stands in for one request"));
}

#[test]
fn givenSink_whenResponseArrives_thenHeadCarriesStatusHeadersAndDuration() {
    let observed = run_with_sink("admin/Profile");
    let head = first_of(&observed.events, "response-head").expect("response-head");
    assert_eq!(head["status"], 200);
    let headers = head["headers"].as_array().cloned().unwrap_or_default();
    assert!(headers.iter().any(|pair| pair[0] == "content-type"));
    assert!(head["timings"]["durationMs"].as_f64().unwrap_or(-1.0) >= 0.0);
}

#[test]
fn givenSink_whenResponseArrives_thenBodyEventNamesAHandleTheStoreHolds() {
    let observed = run_with_sink("admin/Profile");
    let body = first_of(&observed.events, "response-body").expect("response-body");
    assert_eq!(body["truncated"], false);
    assert!(
        body["contentType"]
            .as_str()
            .unwrap_or_default()
            .contains("application/json")
    );
    let handle = body["handle"].as_str().unwrap_or_default();
    let length = body["byteLength"].as_u64().unwrap_or_default();
    let mut store = observed.bodies.lock().expect("the store");
    assert_eq!(store.head(handle).map(|h| h.byte_length).ok(), Some(length));
    assert_eq!(
        store
            .window(handle, 0, length)
            .map(|w| w.text)
            .ok()
            .as_deref(),
        body["preview"].as_str()
    );
}

#[test]
fn givenFailedRequest_whenRunning_thenRequestEndCarriesTheTransportExitCode() {
    let observed = run_with_sink("admin/Denied");
    assert_eq!(
        first_of(&observed.events, "request-end").map(|e| &e["exitCode"]),
        Some(&exit(Exit::Business))
    );
    assert_eq!(
        first_of(&observed.events, "run-end").map(|e| &e["exitCode"]),
        Some(&exit(Exit::Business))
    );
}

#[test]
fn givenRequestThatCannotBeSent_whenRunning_thenTheRowIsStillOpenedAndClosed() {
    let observed = observe(&dead_grpc("payment/Legacy Http"), false);
    let error = observed.result.as_ref().expect_err("the run throws");
    assert!(
        error.message.contains("does not support"),
        "{}",
        error.message
    );
    assert_eq!(
        types_of(&observed.events),
        [
            "run-start",
            "request-start",
            "response-failure",
            "request-end",
            "run-end"
        ]
    );
    assert_eq!(
        first_of(&observed.events, "request-end").map(|e| &e["exitCode"]),
        Some(&exit(Exit::Cli))
    );
    assert_eq!(
        first_of(&observed.events, "run-end").map(|e| &e["exitCode"]),
        Some(&exit(Exit::Cli))
    );
}

// run events, what left the process

#[test]
fn givenHttpRequest_whenRun_thenRequestSentCarriesTheHttpProtocolTag() {
    let observed = run_with_sink("admin/Login");
    assert_eq!(
        first_of(&observed.events, "request-sent").map(|e| &e["sent"]["protocol"]),
        Some(&Value::from("http"))
    );
}

#[test]
fn givenHttpRequest_whenRun_thenRequestSentCarriesTheHeadersActuallySent() {
    let observed = run_with_sink("admin/Login");
    let sent = &first_of(&observed.events, "request-sent").expect("request-sent")["sent"];
    let headers = sent["headers"].as_array().cloned().unwrap_or_default();
    assert!(headers.iter().any(|pair| {
        pair[0]
            .as_str()
            .is_some_and(|key| key.eq_ignore_ascii_case("content-type"))
    }));
}

#[test]
fn givenGrpcRequest_whenRun_thenRequestSentCarriesTheGrpcProtocolTag() {
    let observed = observe(&dead_grpc("payment/Echo"), false);
    let sent = &first_of(&observed.events, "request-sent").expect("request-sent")["sent"];
    assert_eq!(sent["protocol"], "grpc");
    assert_eq!(sent["methodPath"], "test.echo.EchoService.Echo");
}

#[test]
fn givenGrpcRequestWithMetadata_whenRun_thenRequestSentCarriesTheMetadata() {
    let observed = observe(&dead_grpc("payment/Echo"), false);
    let sent = &first_of(&observed.events, "request-sent").expect("request-sent")["sent"];
    let metadata = sent["metadata"].as_array().cloned().unwrap_or_default();
    let value = |key: &str| {
        metadata
            .iter()
            .find(|pair| pair[0] == key)
            .and_then(|pair| pair[1].as_str().map(str::to_owned))
    };
    let id = value("x-request-id").unwrap_or_default();
    assert_eq!(id.len(), 36, "{id}");
    assert!(id.chars().all(|c| c.is_ascii_hexdigit() || c == '-'));
    assert_eq!(value("x-scripted").as_deref(), Some("beforeInvoke"));
}

#[test]
fn givenGrpcRequestWithDisabledMetadata_whenRun_thenTheDisabledEntryIsAbsent() {
    let observed = observe(&dead_grpc("payment/Ping"), false);
    let sent = &first_of(&observed.events, "request-sent").expect("request-sent")["sent"];
    let metadata = sent["metadata"].as_array().cloned().unwrap_or_default();
    assert!(metadata.iter().all(|pair| pair[0] != "x-disabled"));
}

/// structuredClone has no Rust counterpart; the desktop hands events across a process boundary
/// as JSON, so the round trip through serde is what has to survive.
#[test]
fn givenRequestSent_whenStructuredCloned_thenTheSentPayloadSurvives() {
    let observed = observe(&dead_grpc("payment/Echo"), false);
    let sent = first_of(&observed.events, "request-sent").expect("request-sent");
    let event: preman_runner::RunEvent =
        serde_json::from_value(sent.clone()).expect("the event parses back");
    assert_eq!(
        serde_json::to_value(event).expect("and serialises"),
        sent.clone()
    );
}

// run events, failures

#[test]
fn givenGrpcCallRejected_whenRun_thenResponseFailureCarriesServerMessage() {
    let observed = observe(&dead_grpc("payment/Echo"), false);
    let failure = first_of(&observed.events, "response-failure").expect("response-failure");
    assert_ne!(failure["message"], "");
    assert_eq!(
        first_of(&observed.events, "response-head").map(|e| &e["status"]),
        Some(&Value::from("UNAVAILABLE"))
    );
}

#[test]
fn givenGrpcCallRejected_whenRun_thenNoResponseBodyIsEmitted() {
    let observed = observe(&dead_grpc("payment/Echo"), true);
    let types = types_of(&observed.events);
    assert!(types.contains(&"response-failure"));
    assert!(!types.contains(&"response-body"));
}

#[test]
fn givenNoResponseArrives_whenRun_thenResponseFailureCarriesTheSocketMessage() {
    let mut args = selection_args("admin/Profile");
    args.vars
        .insert("http_url".into(), "http://127.0.0.1:1".into());
    args.vars.insert("token".into(), "x".into());
    let observed = observe(&args, false);
    let failure = first_of(&observed.events, "response-failure").expect("response-failure");
    assert_ne!(failure["message"], "");
    assert_eq!(failure["trailers"], Value::Array(Vec::new()));
    assert!(!types_of(&observed.events).contains(&"response-head"));
}

#[test]
fn givenHttpClientError_whenRun_thenNoResponseFailureIsEmittedAndTheBodyStands() {
    let observed = run_with_sink("admin/Denied");
    assert!(!types_of(&observed.events).contains(&"response-failure"));
    assert_eq!(
        first_of(&observed.events, "response-head").map(|e| &e["status"]),
        Some(&Value::from(401))
    );
    let length = first_of(&observed.events, "response-body")
        .and_then(|e| e["byteLength"].as_u64())
        .unwrap_or_default();
    assert!(length > 0);
}

#[test]
fn givenRequestCannotBeBuilt_whenRun_thenResponseFailureCarriesThePremanError() {
    let observed = observe(&dead_grpc("payment/Legacy Http"), false);
    assert!(observed.result.is_err());
    let failure = first_of(&observed.events, "response-failure").expect("response-failure");
    assert_eq!(failure["stage"], "build");
    assert!(
        failure["message"]
            .as_str()
            .unwrap_or_default()
            .contains("does not support")
    );
    assert!(!types_of(&observed.events).contains(&"response-head"));
    assert_eq!(failure["trailers"], Value::Array(Vec::new()));
    assert!(failure.get("location").is_none());
    assert!(failure.get("suggestion").is_none());
}

#[test]
fn givenProtoThatDoesNotParse_whenRun_thenResponseFailureCarriesItsLineAndColumn()
-> Result<(), Failure> {
    let ws = Clone::of(&support::fixture_ws())?;
    let proto = ws.path("src/main/proto/echo/echo.proto");
    std::fs::write(
        &proto,
        "syntax = \"proto3\";\npackage test.echo;\nmessage {\n",
    )
    .map_err(|e| e.to_string())?;
    let observed = observe(
        &RunSelectionArgs {
            dir: ws.root(),
            ..dead_grpc("payment/Echo")
        },
        false,
    );
    assert!(observed.result.is_err());
    let failure = first_of(&observed.events, "response-failure").expect("response-failure");
    let file = text(&proto);
    assert_eq!(failure["stage"], "build");
    assert_eq!(
        failure["location"],
        serde_json::json!({ "file": file, "line": 3, "column": 9 })
    );
    let message = failure["message"].as_str().unwrap_or_default();
    assert!(
        message.ends_with(&format!(
            "{file}: line 3, column 9: expected an identifier, but found '{{'"
        )),
        "{message}"
    );
    assert_eq!(failure["details"], Value::Array(Vec::new()));
    Ok(())
}

#[test]
fn givenImportWithATypo_whenRun_thenResponseFailureSuggestsTheFileThatExists() -> Result<(), Failure>
{
    let ws = Clone::of(&support::fixture_ws())?;
    let proto = ws.path("src/main/proto/echo/echo.proto");
    let source = std::fs::read_to_string(&proto).map_err(|e| e.to_string())?;
    std::fs::write(
        &proto,
        source.replace("\"echo/common.proto\"", "\"echo/commons.proto\""),
    )
    .map_err(|e| e.to_string())?;
    let observed = observe(
        &RunSelectionArgs {
            dir: ws.root(),
            ..dead_grpc("payment/Echo")
        },
        false,
    );
    let failure = first_of(&observed.events, "response-failure").expect("response-failure");
    assert_eq!(failure["suggestion"], "echo/common.proto");
    assert_eq!(failure["location"]["file"], text(&proto));
    let details: Vec<&str> = failure["details"]
        .as_array()
        .map(|d| d.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    assert_eq!(details.first(), Some(&"include dirs tried:"));
    assert_eq!(details.last(), Some(&"did you mean \"echo/common.proto\"?"));
    assert!(
        details.contains(&"  (bundled google protos)"),
        "{details:?}"
    );
    Ok(())
}

// run events, scripts

fn outcome_json(observed: &Observed, field: &str) -> Value {
    let report = ok(observed).outcome.as_ref().expect("an outcome").report();
    let value = match field {
        "tests" => serde_json::to_value(
            report
                .tests
                .iter()
                .map(|t| (t.name.clone(), t.status.as_str()))
                .collect::<Vec<_>>(),
        ),
        "consoleLines" => serde_json::to_value(
            report
                .console_lines
                .iter()
                .map(|l| (l.level.clone(), l.text.clone()))
                .collect::<Vec<_>>(),
        ),
        _ => serde_json::to_value(
            report
                .side_requests
                .iter()
                .map(|s| (s.method.clone(), s.url.clone(), s.status_code))
                .collect::<Vec<_>>(),
        ),
    };
    value.unwrap_or(Value::Null)
}

#[test]
fn givenScriptWithManyTests_whenRunning_thenTestsAppearIncrementally() {
    let observed = run_with_sink("admin/Profile");
    let tests: Vec<Value> = all_of(&observed.events, "test")
        .into_iter()
        .map(|e| serde_json::json!([e["result"]["name"], e["result"]["status"]]))
        .collect();
    assert!(!tests.is_empty());
    assert_eq!(Value::Array(tests), outcome_json(&observed, "tests"));
}

#[test]
fn givenScriptThatLogs_whenRunning_thenConsoleEventsMatchTheBatchLines() {
    let observed = run_with_sink("admin/Login");
    let lines: Vec<Value> = all_of(&observed.events, "console")
        .into_iter()
        .map(|e| serde_json::json!([e["line"]["level"], e["line"]["text"]]))
        .collect();
    assert_eq!(Value::Array(lines), outcome_json(&observed, "consoleLines"));
}

#[test]
fn givenScriptCallingSendRequest_whenRunning_thenSideRequestEventsMatchTheBatchRecords() {
    let observed = run_with_sink("admin/Side Login");
    let summaries: Vec<Value> = all_of(&observed.events, "side-request")
        .into_iter()
        .map(|e| {
            serde_json::json!([
                e["summary"]["method"],
                e["summary"]["url"],
                e["summary"]["statusCode"]
            ])
        })
        .collect();
    assert!(!summaries.is_empty());
    assert_eq!(
        Value::Array(summaries),
        outcome_json(&observed, "sideRequests")
    );
}

#[test]
fn givenTestEvents_whenRunning_thenTheyPrecedeRequestEnd() {
    let observed = run_with_sink("admin/Profile");
    let types = types_of(&observed.events);
    let last_test = types.iter().rposition(|t| *t == "test").expect("a test");
    let end = types
        .iter()
        .position(|t| *t == "request-end")
        .expect("an end");
    assert!(last_test < end);
}

// run events, group run

#[test]
fn givenSink_whenGroupRun_thenEventsArriveBeforeRunEnd() {
    let observed = run_with_sink("admin");
    let types = types_of(&observed.events);
    assert_eq!(types.first(), Some(&"run-start"));
    assert_eq!(types.last(), Some(&"run-end"));
    assert_eq!(types.iter().filter(|t| **t == "run-start").count(), 1);
    assert_eq!(types.iter().filter(|t| **t == "run-end").count(), 1);
}

#[test]
fn givenFolderRun_whenRunning_thenPerRequestStatusStreams() {
    let observed = run_with_sink("admin");
    let items = ok(&observed).group.as_ref().expect("a group").items.len();
    let starts: Vec<usize> = (0..observed.events.len())
        .filter(|i| observed.events[*i]["type"] == "request-start")
        .collect();
    let ends: Vec<usize> = (0..observed.events.len())
        .filter(|i| observed.events[*i]["type"] == "request-end")
        .collect();
    assert_eq!(
        first_of(&observed.events, "run-start").map(|e| &e["total"]),
        Some(&Value::from(items))
    );
    assert_eq!(starts.len(), items);
    assert_eq!(ends.len(), starts.len());
    for (start, end) in starts.iter().zip(&ends) {
        assert_eq!(
            observed.events[*end]["nodeId"],
            observed.events[*start]["nodeId"]
        );
        assert!(start < end);
    }
}

#[test]
fn givenUnsupportedKindInGroup_whenRunning_thenItStillGetsAStartAndAnEnd() {
    let observed = observe(&dead_grpc("payment"), false);
    let group = ok(&observed).group.as_ref().expect("a group");
    let skipped = group
        .items
        .iter()
        .filter(|item| item.status.as_str() == "skipped")
        .count();
    assert_eq!(skipped, 1);
    let starts = all_of(&observed.events, "request-start");
    assert_eq!(starts.len(), group.items.len());
    assert!(starts.iter().any(|e| e["name"] == "Legacy Http"));
}

#[test]
fn givenGroupRun_whenRunning_thenEveryStartCarriesItsIteration() {
    let observed = run_with_sink("admin");
    assert!(
        all_of(&observed.events, "request-start")
            .iter()
            .all(|e| e["iteration"] == 0)
    );
}

// the CLI path stays untouched

#[test]
fn givenCliRun_whenNoSinkPassed_thenOutcomeIsByteIdenticalToBefore() {
    let plain = run_selection(&selection_args("admin/Profile"), RunPorts::default())
        .expect("the plain run resolves");
    let observed = run_with_sink("admin/Profile");
    let seen = ok(&observed);
    assert_eq!(plain.exit_code, seen.exit_code);
    assert_eq!(plain.warnings, seen.warnings);
    let (plain, seen) = (
        plain.outcome.expect("plain outcome"),
        seen.outcome.as_ref().expect("observed outcome"),
    );
    assert_eq!(
        format!("{:?}", plain.report().tests),
        format!("{:?}", seen.report().tests)
    );
    assert_eq!(
        format!("{:?}", plain.report().console_lines),
        format!("{:?}", seen.report().console_lines)
    );
    assert_eq!(plain.protocol(), "http");
    let body = |outcome: &preman_runner::RunOutcome| match outcome {
        preman_runner::RunOutcome::Http(http) => Some(http.invoke.body.clone()),
        preman_runner::RunOutcome::Grpc(_)
        | preman_runner::RunOutcome::Kafka(_)
        | preman_runner::RunOutcome::Sql(_) => None,
    };
    assert_eq!(body(&plain), body(seen));
}

/// A sink that hears every event but takes no HTTP response in parts, as the CLI's message
/// printer is when no history listens.
struct Whole(Arc<Collect>);

impl RunEventSink for Whole {
    fn run_id(&self) -> &str {
        self.0.run_id()
    }

    fn emit(&self, event: RunEvent) {
        self.0.emit(event);
    }

    fn streams_http(&self) -> bool {
        false
    }
}

fn stream_events(
    sink: impl FnOnce(Arc<Collect>) -> Arc<dyn RunEventSink>,
) -> Result<Vec<Value>, Failure> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()?;
    let origin = runtime.block_on(servers::start_stream())?;
    let ws = Clone::of(&support::fixture_http_ws())?;
    std::fs::write(
        ws.path("postman/collections/admin/Stream.request.yaml"),
        format!("$kind: http-request\nurl: \"{origin}/events\"\nmethod: GET\n"),
    )?;
    let collect = Collect::new(RUN_ID);
    let args = RunSelectionArgs {
        dir: ws.root(),
        cert_base_dir: ws.root(),
        ..selection_args("admin/Stream")
    };
    run_selection(
        &args,
        RunPorts {
            sink: Some(sink(collect.clone())),
            ..RunPorts::default()
        },
    )?;
    Ok(collect.json().as_array().cloned().unwrap_or_default())
}

#[test]
fn given_a_sink_that_streams_http_when_an_event_stream_runs_then_its_frames_arrive_before_the_end()
-> Result<(), Failure> {
    let events = stream_events(|collect| collect)?;

    assert!(!all_of(&events, "response-frames").is_empty());
    assert!(first_of(&events, "stream-end").is_some());
    Ok(())
}

#[test]
fn given_a_sink_that_takes_http_whole_when_an_event_stream_runs_then_it_is_read_as_one_response()
-> Result<(), Failure> {
    let events = stream_events(|collect| Arc::new(Whole(collect)))?;

    assert!(all_of(&events, "response-frames").is_empty());
    assert!(first_of(&events, "stream-end").is_none());
    let heads = all_of(&events, "response-head");
    assert_eq!(heads.len(), 1);
    assert_ne!(heads[0]["streaming"], true);
    Ok(())
}

#[test]
fn givenNoBodyStore_whenRunning_thenNoResponseBodyEventIsEmitted() {
    let observed = observe(&selection_args("admin/Profile"), false);
    let types = types_of(&observed.events);
    assert!(!types.contains(&"response-body"));
    assert!(types.contains(&"response-head"));
}

// a cancelled group run (test/cancel.test.ts)

#[test]
fn givenSignalAbortedBeforeTheRun_whenRunningAGroup_thenItStopsWithoutEnteringARequest() {
    let signal = AbortSignal::new();
    signal.abort();
    let sink = Collect::new(RUN_ID);
    let result = run_selection(
        &selection_args("admin"),
        RunPorts {
            sink: Some(sink.clone()),
            signal: Some(signal),
            ..RunPorts::default()
        },
    )
    .expect("the run resolves");
    let group = result.group.expect("a group");
    assert!(group.bailed);
    assert_eq!(group.bail_reason.map(|r| r.as_str()), Some("cancelled"));
    assert!(group.items.is_empty());
    assert!(
        !types_of(sink.json().as_array().map_or(&[][..], Vec::as_slice)).contains(&"request-sent")
    );
}

// request and environment selection, the half that needs a run (test/select.test.ts)

#[derive(Default)]
struct SpyPort {
    request_calls: Mutex<Vec<(Vec<String>, Option<String>)>>,
    environment_calls: Mutex<usize>,
}

impl SelectionPort for SpyPort {
    fn pick_request(
        &self,
        candidates: &[RunTarget],
        selector: Option<&str>,
    ) -> Result<RunTarget, PremanError> {
        if let Ok(mut calls) = self.request_calls.lock() {
            calls.push((
                candidates.iter().map(target_label).collect(),
                selector.map(str::to_owned),
            ));
        }
        candidates
            .first()
            .cloned()
            .ok_or_else(|| PremanError::new("no candidates"))
    }

    fn pick_environment(
        &self,
        candidates: &[EnvironmentEntry],
    ) -> Result<EnvironmentEntry, PremanError> {
        if let Ok(mut calls) = self.environment_calls.lock() {
            *calls += 1;
        }
        candidates
            .first()
            .cloned()
            .ok_or_else(|| PremanError::new("no candidates"))
    }
}

/// `BASE` of select.test.ts: every run dials the unbound LOCAL port and fails at the transport,
/// which is enough, because the selection has already happened by then.
fn select_args(dir: &str, selector: Option<&str>) -> RunSelectionArgs {
    RunSelectionArgs {
        dir: dir.to_owned(),
        selector: selector.map(str::to_owned),
        env: EnvironmentChoice::Named("LOCAL".into()),
        cert_base_dir: text(&support::fixtures()),
        timeout_ms: 5_000,
        script_timeout_ms: 5_000,
        vars: [("greeting", "hi"), ("mode", "SUCCEED")]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect(),
        ..RunSelectionArgs::default()
    }
}

fn entry_path(result: &RunSelectionResult) -> Option<&str> {
    result
        .outcome
        .as_ref()
        .map(|o| o.report().entry.path.as_str())
}

fn keep_only_request(clone: &Clone, keep: &str) -> Result<(), Failure> {
    for name in ["Ping", "Echo", "Legacy Http", "Descriptor Only"] {
        if name != keep {
            std::fs::remove_file(
                clone.path(&format!("postman/collections/payment/{name}.request.yaml")),
            )?;
        }
    }
    std::fs::remove_dir_all(clone.path("postman/collections/payment/nested"))?;
    Ok(())
}

#[test]
fn givenSingleCandidate_whenSelecting_thenPortIsNotConsulted() -> Result<(), Failure> {
    let ws = Clone::of(&support::fixture_ws())?;
    keep_only_request(&ws, "Echo")?;
    let port = SpyPort::default();
    let result = run_selection(
        &select_args(&ws.root(), None),
        RunPorts {
            select: Some(&port),
            ..RunPorts::default()
        },
    )?;
    assert_eq!(entry_path(&result), Some("payment/Echo"));
    assert!(
        port.request_calls
            .lock()
            .map_err(|e| e.to_string())?
            .is_empty()
    );
    Ok(())
}

#[test]
fn givenSiblingsSharingAName_whenSelectedByFile_thenTheNamedOneRuns() -> Result<(), Failure> {
    let ws = Clone::of(&support::fixture_ws())?;
    std::fs::copy(
        ws.path("postman/collections/payment/Echo.request.yaml"),
        ws.path("postman/collections/payment/Echo (2).request.yaml"),
    )?;
    let result = run_selection(
        &select_args(
            &ws.root(),
            Some("postman/collections/payment/Echo (2).request.yaml"),
        ),
        RunPorts::default(),
    )?;
    assert_eq!(
        result.outcome.map(|o| o.report().entry.file.clone()),
        Some("postman/collections/payment/Echo (2).request.yaml".to_owned())
    );
    Ok(())
}

#[test]
fn givenAmbiguousSelector_whenPortSupplied_thenPortChoiceIsUsed() -> Result<(), Failure> {
    let port = SpyPort::default();
    let result = run_selection(
        &select_args(&text(&support::fixture_ws()), Some("cho")),
        RunPorts {
            select: Some(&port),
            ..RunPorts::default()
        },
    )?;
    let calls = port.request_calls.lock().map_err(|e| e.to_string())?;
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].1.as_deref(), Some("cho"));
    assert_eq!(calls[0].0, ["payment/Echo", "payment/nested/Deep Echo"]);
    assert_eq!(entry_path(&result), Some("payment/Echo"));
    Ok(())
}

#[test]
fn givenNamedEnvironment_whenSelecting_thenPortIsNotConsulted() -> Result<(), Failure> {
    let port = SpyPort::default();
    let mut args = select_args(&text(&support::fixture_ws()), Some("Echo"));
    args.env = EnvironmentChoice::Named("local".into());
    run_selection(
        &args,
        RunPorts {
            select: Some(&port),
            ..RunPorts::default()
        },
    )?;
    assert_eq!(
        *port.environment_calls.lock().map_err(|e| e.to_string())?,
        0
    );
    Ok(())
}

#[test]
fn givenNoEnvironmentSelected_whenRun_thenWarningIsReturnedNotPrinted() -> Result<(), Failure> {
    let ws = Clone::of(&support::fixture_ws())?;
    std::fs::remove_dir_all(ws.path("postman/environments"))?;
    let mut args = select_args(&ws.root(), Some("Ping"));
    args.env = EnvironmentChoice::Unchosen;
    args.vars = [("grpc_url".to_owned(), String::new())]
        .into_iter()
        .collect();
    let result = run_selection(&args, RunPorts::default())?;
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w == "no environment selected; only --var values are available")
    );
    Ok(())
}

#[test]
fn givenCertPathRelative_whenCertBaseDirDiffersFromDir_thenResolvedAgainstCertBaseDir()
-> Result<(), Failure> {
    let ssl = support::fixtures().join("ssl");
    let mut args = select_args(&text(&support::fixture_ws()), Some("Echo"));
    args.tls_certs.extra_ca_certs = Some("ca.crt".into());
    args.cert_base_dir = text(&ssl);
    let result = run_selection(&args, RunPorts::default())?;
    let sources = result
        .outcome
        .map(|o| o.report().tls_sources.clone())
        .unwrap_or_default();
    let expected = format!("--ssl-* ({})", text(&ssl.join("ca.crt")));
    assert!(
        sources
            .iter()
            .any(|(key, value)| key == "extraCaCerts" && *value == expected),
        "{sources:?}"
    );

    args.cert_base_dir = text(&support::fixture_ws());
    let error = run_selection(&args, RunPorts::default()).err();
    assert!(
        error
            .as_ref()
            .is_some_and(|e| e.message.contains("cannot read --ssl-extra-ca-certs file")),
        "{error:?}"
    );
    Ok(())
}

// aggregateTests (test/groups.test.ts)

#[test]
fn givenGroupWithAssertions_whenAggregateTests_thenTotalsSummed() {
    let observed = run_with_sink("admin");
    let group = ok(&observed).group.as_ref().expect("a group");
    let summed = preman_runner::outcome::aggregate_tests(&group.items);
    let counted: usize = group
        .items
        .iter()
        .filter_map(|item| item.outcome.as_ref())
        .map(|outcome| outcome.report().tests.len())
        .sum();
    assert_eq!(summed.total, counted);
    assert_eq!(group.tests.total, summed.total);
    assert!(summed.total > 0);
    assert_eq!(summed.passed + summed.failed + summed.skipped, summed.total);
}

// a warm run thread (ADR-039): the desktop engine's `RunThread`

fn http_body(result: &RunSelectionResult) -> Value {
    match result.outcome.as_ref().expect("a single-request outcome") {
        preman_runner::RunOutcome::Http(http) => {
            serde_json::from_str(&http.invoke.body).expect("a JSON body")
        }
        preman_runner::RunOutcome::Grpc(_)
        | preman_runner::RunOutcome::Kafka(_)
        | preman_runner::RunOutcome::Sql(_) => {
            panic!("not an HTTP outcome")
        }
    }
}

#[test]
fn givenRunThread_whenRunsFollowEachOther_thenEachMatchesAColdRunAndKeepsItsOwnCookies() {
    let thread = RunThread::new();
    let observe_on = |selector: &str| {
        let sink = Collect::new(RUN_ID);
        let result = thread.run_selection(
            &selection_args(selector),
            RunPorts {
                sink: Some(sink.clone()),
                ..RunPorts::default()
            },
        );
        (sink.json(), result.expect("the run resolves"))
    };
    let (_, login) = observe_on("admin/Login");
    assert_eq!(login.exit_code, Exit::Ok);
    let (events, profile) = observe_on("admin/Profile");
    let cold = run_selection(&selection_args("admin/Profile"), RunPorts::default())
        .expect("the cold run resolves");
    assert_eq!(
        lifecycle_of(events.as_array().expect("events")),
        LIFECYCLE_TYPES
            .iter()
            .filter(|t| **t != "response-body")
            .copied()
            .collect::<Vec<_>>()
    );
    assert_eq!(profile.exit_code, cold.exit_code);
    assert_eq!(profile.warnings, cold.warnings);
    // The login's cookie stayed with the login: a cookie jar belongs to one run, as in Node.
    assert_eq!(http_body(&profile)["cookie"], "");
    assert_eq!(http_body(&profile), http_body(&cold));
}

#[test]
fn givenRunThread_whenRunsOverlap_thenBothRunToTheEnd() {
    let thread = RunThread::new();
    let outcomes = std::thread::scope(|scope| {
        let runs = ["admin/Profile", "admin/Echo Get Body", "admin"].map(|selector| {
            scope.spawn(|| thread.run_selection(&selection_args(selector), RunPorts::default()))
        });
        runs.map(|run| run.join().expect("the caller survives"))
    });
    for outcome in &outcomes {
        assert!(outcome.is_ok(), "{outcome:?}");
    }
    let again = thread
        .run_selection(&selection_args("admin/Profile"), RunPorts::default())
        .expect("the thread is still there");
    assert_eq!(again.exit_code, Exit::Ok);
}

#[test]
fn givenRunThread_whenTheSelectionFails_thenTheErrorIsTheColdRunsAndTheThreadStaysUsable() {
    let thread = RunThread::new();
    let warm = thread
        .run_selection(&selection_args("admin/Nope"), RunPorts::default())
        .expect_err("no such request");
    let cold = run_selection(&selection_args("admin/Nope"), RunPorts::default())
        .expect_err("no such request");
    assert_eq!(warm, cold);
    assert!(
        thread
            .run_selection(&selection_args("admin/Profile"), RunPorts::default())
            .is_ok()
    );
}
