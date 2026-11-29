//! The desktop protocol's own recording, `crates/preman-protocol/fixtures/run-events.jsonl`, replayed
//! through the Rust runner: the five runs `scripts/run-events.ts` made, made again here against
//! Rust servers, must push the same events and the same `run-done`, after the shared
//! normalisation. This is what ties the runner's events to `preman-protocol`'s types.
#![allow(non_snake_case)]

mod support;

use std::sync::Arc;

use core_runner_rs::{BodyStore, EnvironmentChoice, RunPorts, RunSelectionArgs, run_selection};
use indexmap::IndexMap;
use serde_json::{Value, json};
use support::{Clone, Collect, Failure, first_difference, normalise, servers, text};

const RECORDED: &str = include_str!("../../preman-protocol/fixtures/run-events.jsonl");
const TIMEOUT_MS: u64 = 5_000;
const HTTP_TOKEN: &str = "jwt-123";

struct Recorded {
    run_id: String,
    events: Vec<Value>,
    done: Value,
}

fn recorded() -> Result<Vec<Recorded>, Failure> {
    let mut runs: IndexMap<String, Recorded> = IndexMap::new();
    for line in RECORDED.lines().filter(|l| !l.trim().is_empty()) {
        let push: Value = serde_json::from_str(line)?;
        let (run_id, event) = match push["push"].as_str() {
            Some("run-event") => (push["event"]["runId"].clone(), Some(push["event"].clone())),
            _ => (push["runId"].clone(), None),
        };
        let run_id = run_id.as_str().unwrap_or_default().to_owned();
        let run = runs.entry(run_id.clone()).or_insert_with(|| Recorded {
            run_id,
            events: Vec::new(),
            done: Value::Null,
        });
        match event {
            Some(event) => run.events.push(event),
            None => run.done = push,
        }
    }
    Ok(runs.into_values().collect())
}

/// The origin a recorded run reached, read back from what it sent.
fn origin_of(events: &[Value]) -> Option<String> {
    events
        .iter()
        .find(|e| e["type"] == "request-sent")
        .and_then(|e| e["sent"]["url"].as_str())
        .and_then(|url| url::Url::parse(url).ok())
        .map(|url| url.origin().ascii_serialization())
}

fn args(dir: &str, selector: &str) -> RunSelectionArgs {
    RunSelectionArgs {
        dir: dir.to_owned(),
        selector: Some(selector.to_owned()),
        cert_base_dir: dir.to_owned(),
        timeout_ms: TIMEOUT_MS,
        script_timeout_ms: TIMEOUT_MS,
        ..RunSelectionArgs::default()
    }
}

/// `run-done` as `host.ts` posts it.
fn run(run_id: &str, selection: &RunSelectionArgs) -> (Vec<Value>, Value) {
    let sink = Collect::new(run_id);
    let result = run_selection(
        selection,
        RunPorts {
            sink: Some(sink.clone()),
            bodies: Some(Arc::new(std::sync::Mutex::new(BodyStore::new()))),
            ..RunPorts::default()
        },
    );
    let done = match result {
        Ok(result) => json!({
            "push": "run-done", "runId": run_id, "warnings": result.warnings, "cancelled": false,
        }),
        Err(error) => json!({
            "push": "run-done", "runId": run_id, "warnings": [], "cancelled": false,
            "error": { "message": error.message, "details": error.details, "exitCode": error.exit_code.code() },
        }),
    };
    let events = sink.json().as_array().cloned().unwrap_or_default();
    (events, done)
}

fn comparable(name: &str, context: Value, events: Vec<Value>, done: Value) -> Value {
    normalise(&json!({ "name": name, "context": context, "events": events, "result": done }))
}

#[test]
fn givenTheProtocolRecording_whenEveryRunIsMadeInRust_thenTheSamePushesArrive()
-> Result<(), Failure> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let (http, stream) = runtime.block_on(async {
        Ok::<_, Failure>((servers::start_http().await?, servers::start_stream().await?))
    })?;
    let http_ws = text(&support::fixture_http_ws());
    let ws = text(&support::fixture_ws());
    let scratch = Clone::of(&support::fixture_http_ws())?;
    std::fs::write(
        scratch.path("postman/collections/admin/Stream.request.yaml"),
        format!("$kind: http-request\nurl: \"{stream}/events\"\nmethod: GET\n"),
    )?;

    let runs = recorded()?;
    assert_eq!(runs.len(), 5, "the recording holds five runs");
    for recorded in runs {
        let selection = match recorded.run_id.as_str() {
            "run-http" => RunSelectionArgs {
                env: EnvironmentChoice::Named("QC".into()),
                vars: [
                    ("http_url".to_owned(), http.clone()),
                    ("token".to_owned(), HTTP_TOKEN.to_owned()),
                ]
                .into_iter()
                .collect(),
                ..args(&http_ws, "admin")
            },
            "run-grpc" => RunSelectionArgs {
                url: Some("127.0.0.1:1".into()),
                timeout_ms: 500,
                ..args(&ws, "Echo")
            },
            "run-build" => RunSelectionArgs {
                env: EnvironmentChoice::Named("QC".into()),
                ..args(&http_ws, "admin/Profile")
            },
            "run-none" => args(&http_ws, "admin/Nothing Here"),
            "run-stream" => args(&scratch.root(), "admin/Stream"),
            other => return Err(format!("unknown recorded run {other}").into()),
        };
        let live = if recorded.run_id == "run-stream" {
            &stream
        } else {
            &http
        };
        let key = if recorded.run_id == "run-stream" {
            "stream"
        } else {
            "http"
        };
        let (recorded_context, live_context) = match origin_of(&recorded.events) {
            Some(origin) => (json!({ key: origin }), json!({ key: live })),
            None => (json!({}), json!({})),
        };
        let expected = comparable(
            &recorded.run_id,
            recorded_context,
            recorded.events,
            recorded.done,
        );
        let (events, done) = run(&recorded.run_id, &selection);
        let actual = comparable(&recorded.run_id, live_context, events, done);
        if let Some(difference) = first_difference("", &expected, &actual) {
            return Err(format!("{}: {difference}", recorded.run_id).into());
        }
    }
    Ok(())
}
