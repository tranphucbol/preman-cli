//! Shared by the runner's cargo tests: fixture paths, the recorder's digest of a result, and the
//! one normalisation both the TypeScript recording and the Rust run go through before comparing.
#![allow(dead_code)]

pub mod servers;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use indexmap::IndexMap;
use preman_runner::outcome::{GroupRunOutcome, RunOutcome};
use preman_runner::{RunEvent, RunEventSink, RunSelectionResult};
use preman_scripts::send::HeaderValue;
use serde_json::{Map, Value, json};

pub type Failure = Box<dyn std::error::Error + Send + Sync>;

pub fn repo() -> PathBuf {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    repo.canonicalize().unwrap_or(repo)
}

pub fn fixtures() -> PathBuf {
    repo().join("tests/fixtures")
}

pub fn fixture_ws() -> PathBuf {
    fixtures().join("ws")
}

pub fn fixture_http_ws() -> PathBuf {
    fixtures().join("http-ws")
}

pub fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// A temp copy of a fixture workspace, removed on drop.
pub struct Clone {
    pub dir: tempfile::TempDir,
}

impl Clone {
    pub fn of(source: &Path) -> Result<Self, Failure> {
        let dir = tempfile::Builder::new()
            .prefix("preman-runner-")
            .tempdir()?;
        copy_dir(source, dir.path())?;
        Ok(Self { dir })
    }

    pub fn root(&self) -> String {
        text(self.dir.path())
    }

    pub fn path(&self, relative: &str) -> PathBuf {
        self.dir.path().join(relative)
    }
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// A sink that keeps every event, as the recorder does.
#[derive(Default)]
pub struct Collect {
    pub run_id: String,
    pub events: Mutex<Vec<RunEvent>>,
}

impl Collect {
    pub fn new(run_id: &str) -> Arc<Self> {
        Arc::new(Self {
            run_id: run_id.to_owned(),
            events: Mutex::default(),
        })
    }

    pub fn events(&self) -> Vec<RunEvent> {
        self.events.lock().map(|e| e.clone()).unwrap_or_default()
    }

    pub fn json(&self) -> Value {
        serde_json::to_value(self.events()).unwrap_or(Value::Null)
    }
}

impl RunEventSink for Collect {
    fn run_id(&self) -> &str {
        &self.run_id
    }

    fn emit(&self, event: RunEvent) {
        if let Ok(mut events) = self.events.lock() {
            events.push(event);
        }
    }
}

/// A JS number: integral values print without a fraction, as `JSON.stringify` does.
pub fn number(value: f64) -> Value {
    if value.fract() == 0.0 && value.abs() < 9.0e15 {
        json!(value as i64)
    } else {
        json!(value)
    }
}

fn header_object(map: &IndexMap<String, HeaderValue>) -> Value {
    Value::Object(
        map.iter()
            .map(|(key, value)| {
                let value = match value {
                    HeaderValue::One(one) => json!(one),
                    HeaderValue::Many(many) => json!(many),
                };
                (key.clone(), value)
            })
            .collect(),
    )
}

fn string_object(map: &IndexMap<String, String>) -> Value {
    Value::Object(
        map.iter()
            .map(|(key, value)| (key.clone(), json!(value)))
            .collect(),
    )
}

fn origin(level: &str, label: &str) -> Value {
    json!({ "level": level, "label": label })
}

/// `digestOutcome` in `record/run-selection.ts`.
pub fn digest_outcome(outcome: Option<&RunOutcome>) -> Value {
    let Some(outcome) = outcome else {
        return Value::Null;
    };
    let report = outcome.report();
    let tests: Vec<Value> = report
        .tests
        .iter()
        .map(|test| {
            let mut out = Map::new();
            out.insert("name".into(), json!(test.name));
            out.insert("status".into(), json!(test.status.as_str()));
            if let Some(error) = &test.error {
                out.insert("error".into(), json!(error));
            }
            out.insert(
                "origin".into(),
                origin(test.origin.level.name(), &test.origin.label),
            );
            Value::Object(out)
        })
        .collect();
    let mut base = json!({
        "protocol": outcome.protocol(),
        "path": report.entry.path,
        "exitCode": report.exit_code.code(),
        "warnings": report.warnings,
        "consoleLines": report.console_lines.iter().map(|line| json!({
            "level": line.level,
            "text": line.text,
            "origin": origin(line.origin.level.name(), &line.origin.label),
        })).collect::<Vec<_>>(),
        "tests": tests,
        "sideRequests": report.side_requests.iter().map(|side| json!({
            "method": side.method,
            "url": side.url,
            "statusCode": side.status_code,
            "ok": side.ok,
            "message": side.message,
        })).collect::<Vec<_>>(),
        "savedVars": string_object(&report.saved_vars),
        "savedTo": report.saved_to,
    });
    let extra = match outcome {
        RunOutcome::Grpc(grpc) => json!({
            "methodPath": grpc.method_path,
            "target": {
                "authority": grpc.target.authority,
                "tls": grpc.target.tls,
                "source": grpc.target.source,
            },
            "schemaSource": grpc.schema_source.name(),
            "sentMessage": grpc.sent_message,
            "metadata": header_object(&grpc.metadata),
            "returnCode": grpc.return_code,
            "invoke": {
                "ok": grpc.invoke.ok,
                "code": number(grpc.invoke.code),
                "codeName": grpc.invoke.code_name,
                "message": grpc.invoke.message,
                "response": grpc.invoke.response.clone().unwrap_or(Value::Null),
                "metadata": string_object(&grpc.invoke.metadata),
                "trailers": string_object(&grpc.invoke.trailers),
                "warnings": grpc.invoke.warnings,
            },
        }),
        RunOutcome::Http(http) => json!({
            "target": {
                "origin": http.target.origin,
                "tls": http.target.tls,
                "source": http.target.source,
            },
            "invoke": {
                "ok": http.invoke.ok,
                "statusCode": http.invoke.status_code,
                "statusMessage": http.invoke.status_message,
                "message": http.invoke.message,
                "method": http.invoke.method,
                "url": http.invoke.url,
                "finalUrl": http.invoke.final_url,
                "requestBody": http.invoke.request_body,
                "body": http.invoke.body,
                "setCookies": http.invoke.set_cookies,
                "redirects": http.invoke.redirects.len(),
                "cutShort": http.invoke.cut_short,
                "warnings": http.invoke.warnings,
            },
        }),
        RunOutcome::Kafka(kafka) => json!({
            "brokers": kafka.brokers,
            "written": kafka.written.iter().map(|w| w.to_json()).collect::<Vec<_>>(),
            "failure": kafka.failure.as_ref().map(|failure| failure.message.clone()),
        }),
        RunOutcome::Sql(sql) => json!({
            "connection": sql.connection,
            "status": sql.status(),
            "rows": sql.records(),
            "failure": sql.failure.as_ref().map(|failure| failure.message.clone()),
        }),
    };
    if let (Some(base), Value::Object(extra)) = (base.as_object_mut(), extra) {
        base.extend(extra);
    }
    base
}

/// `digestGroup` in `record/run-selection.ts`.
pub fn digest_group(group: Option<&GroupRunOutcome>) -> Value {
    let Some(group) = group else {
        return Value::Null;
    };
    json!({
        "groupPath": group.group_path,
        "items": group.items.iter().map(|item| json!({
            "path": item.entry.path,
            "iteration": item.iteration,
            "status": item.status.as_str(),
            "error": item.error.as_ref().map(|error| json!({
                "message": error.message,
                "details": error.details,
            })),
            "outcome": digest_outcome(item.outcome.as_ref()),
        })).collect::<Vec<_>>(),
        "bailed": group.bailed,
        "bailReason": group.bail_reason.map(|reason| reason.as_str()),
        "iterations": group.iterations,
        "savedVars": string_object(&group.saved_vars),
        "savedTo": group.saved_to,
        "tests": {
            "total": group.tests.total,
            "passed": group.tests.passed,
            "failed": group.tests.failed,
            "skipped": group.tests.skipped,
        },
        "exitCode": group.exit_code.code(),
    })
}

/// `digest` in `record/run-selection.ts`.
pub fn digest(result: &RunSelectionResult) -> Value {
    json!({
        "exitCode": result.exit_code.code(),
        "warnings": result.warnings,
        "outcome": digest_outcome(result.outcome.as_ref()),
        "group": digest_group(result.group.as_ref()),
    })
}

/// Keys whose numbers are clock readings.
const CLOCK_KEYS: [&str; 4] = ["durationMs", "headersMs", "at", "duration_ms"];
/// What a gRPC server adds to every response head on its own; grpc-js and tonic differ here,
/// and the client reports it unfiltered.
const SERVER_HEADERS: [&str; 2] = ["content-type", "date"];

fn walk(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, item) in map.iter_mut() {
                if CLOCK_KEYS.contains(&key.as_str()) && item.is_number() {
                    *item = json!(0);
                } else if key == "timings" {
                    if let Value::Object(timings) = item {
                        timings.values_mut().for_each(|v| *v = json!(0));
                    }
                } else {
                    walk(item);
                }
            }
            let grpc_head = map.get("status").is_some_and(Value::is_string);
            for key in ["headers", "trailers"] {
                if let Some(Value::Array(pairs)) = map.get_mut(key) {
                    for pair in pairs.iter_mut() {
                        if pair[0] == "date" {
                            pair[1] = json!("<date>");
                        }
                    }
                    if grpc_head || key == "trailers" {
                        pairs.retain(|pair| {
                            !SERVER_HEADERS.contains(&pair[0].as_str().unwrap_or(""))
                        });
                    }
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(walk),
        _ => {}
    }
}

fn strip_server_metadata(digest: &mut Value) {
    match digest {
        Value::Object(map) => {
            if map.get("codeName").is_some() {
                for key in ["metadata", "trailers"] {
                    if let Some(Value::Object(entries)) = map.get_mut(key) {
                        entries.retain(|name, _| !SERVER_HEADERS.contains(&name.as_str()));
                    }
                }
            }
            map.values_mut().for_each(strip_server_metadata);
        }
        Value::Array(items) => items.iter_mut().for_each(strip_server_metadata),
        _ => {}
    }
}

/// Consecutive `response-frames` events as one: how frames are batched depends on how the
/// bytes arrived, which neither side controls.
fn merge_frames(events: &mut Value) {
    let Value::Array(list) = events else {
        return;
    };
    let mut merged: Vec<Value> = Vec::new();
    for event in list.drain(..) {
        if event["type"] == "response-frames"
            && let Some(last) = merged.last_mut()
            && last["type"] == "response-frames"
        {
            let mut frames = last["frames"].as_array().cloned().unwrap_or_default();
            frames.extend(event["frames"].as_array().cloned().unwrap_or_default());
            last["frames"] = Value::Array(frames);
            last["byteLength"] = event["byteLength"].clone();
            continue;
        }
        merged.push(event);
    }
    *list = merged;
}

/// One record, from either side, made comparable: server addresses and workspace paths become
/// names, generated ids and clock readings become placeholders.
pub fn normalise(record: &Value) -> Value {
    let context = &record["context"];
    let mut replacements: Vec<(String, &str)> = Vec::new();
    for (key, name) in [("ws", "<ws>"), ("data", "<data>")] {
        if let Some(path) = context[key].as_str() {
            replacements.push((path.to_owned(), name));
        }
    }
    for (key, name) in [("http", "<http>"), ("stream", "<stream>")] {
        if let Some(origin) = context[key].as_str() {
            replacements.push((origin.to_owned(), name));
            if let Some(host) = origin.strip_prefix("http://") {
                replacements.push((host.to_owned(), name));
            }
        }
    }
    if let Some(authority) = context["grpc"].as_str() {
        replacements.push((authority.to_owned(), "<grpc>"));
    }
    let mut kept = Map::new();
    for key in ["name", "events", "result", "error", "files"] {
        kept.insert(key.to_owned(), record[key].clone());
    }
    let mut text = Value::Object(kept).to_string();
    for (from, to) in &replacements {
        text = text.replace(from.as_str(), to);
    }
    let uuid = regex::Regex::new(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}")
        .expect("uuid pattern");
    let trans_id = regex::Regex::new(r"\b\d{19}\b").expect("trans id pattern");
    let text = uuid.replace_all(&text, "<uuid>");
    let text = trans_id.replace_all(&text, "<trans-id>");
    let mut value: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    walk(&mut value["events"]);
    merge_frames(&mut value["events"]);
    strip_server_metadata(&mut value["result"]);
    value
}

/// The first place two values differ, as a JSON pointer with both sides.
pub fn first_difference(path: &str, left: &Value, right: &Value) -> Option<String> {
    match (left, right) {
        (Value::Object(a), Value::Object(b)) => {
            for key in a.keys().chain(b.keys()) {
                let here = format!("{path}/{key}");
                match (a.get(key), b.get(key)) {
                    (Some(x), Some(y)) => {
                        if let Some(found) = first_difference(&here, x, y) {
                            return Some(found);
                        }
                    }
                    (x, y) => {
                        let shown = |v: Option<&Value>| v.map_or("absent".into(), Value::to_string);
                        return Some(format!("{here}: {} vs {}", shown(x), shown(y)));
                    }
                }
            }
            None
        }
        (Value::Array(a), Value::Array(b)) => {
            for (index, (x, y)) in a.iter().zip(b).enumerate() {
                if let Some(found) = first_difference(&format!("{path}/{index}"), x, y) {
                    return Some(found);
                }
            }
            (a.len() != b.len()).then(|| format!("{path}: length {} vs {}", a.len(), b.len()))
        }
        _ => (left != right).then(|| format!("{path}: {left} vs {right}")),
    }
}
