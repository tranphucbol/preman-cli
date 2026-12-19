//! `report/json.ts`: the stable machine-readable shape of `--json`.

use preman_protobuf::json::parse;
use preman_protobuf::jsval::js_number;
use preman_runner::outcome::{KafkaRunOutcome, KafkaWritten, SqlRunOutcome};
use preman_runner::{GroupRunItem, GroupRunOutcome, GrpcRunOutcome, HttpRunOutcome, RunOutcome};
use preman_scripts::tests::{TestSummary, count_tests};
use preman_workspace::files::ScriptOrigin;
use serde_json::{Map, Value, json};

use crate::fixed_number;

/// Every duration in a report is rounded to the microsecond.
const DURATION_DIGITS: usize = 3;

fn origin(origin: &ScriptOrigin) -> Value {
    json!({ "level": origin.level.name(), "label": origin.label })
}

fn optional(text: Option<&str>) -> Value {
    text.map_or(Value::Null, |text| Value::String(text.to_owned()))
}

fn string_map<'a, V: serde::Serialize + 'a>(
    entries: impl IntoIterator<Item = (&'a String, &'a V)>,
) -> Value {
    Value::Object(
        entries
            .into_iter()
            .map(|(key, value)| {
                (
                    key.clone(),
                    serde_json::to_value(value).unwrap_or(Value::Null),
                )
            })
            .collect(),
    )
}

/// `{ total, passed, failed, skipped }`.
pub fn test_summary(summary: &TestSummary) -> Value {
    json!({
        "total": summary.total,
        "passed": summary.passed,
        "failed": summary.failed,
        "skipped": summary.skipped,
    })
}

fn duration(ms: f64) -> Value {
    js_number(fixed_number(ms, DURATION_DIGITS))
}

/// `parseJson`: `None` when the text is not JSON, so an error page survives as-is.
pub fn parse_body(text: &str) -> Option<Value> {
    if preman_protobuf::jsval::js_trim(text).is_empty() {
        return None;
    }
    parse(text).ok()
}

/// `commonJsonReport`, then the protocol's own fields appended to it.
fn common(outcome: &RunOutcome) -> Map<String, Value> {
    let report = outcome.report();
    let target = match outcome {
        RunOutcome::Grpc(grpc) => json!({
            "authority": grpc.target.authority,
            "tls": grpc.target.tls,
            "source": grpc.target.source,
        }),
        RunOutcome::Http(http) => json!({
            "origin": http.target.origin,
            "tls": http.target.tls,
            "source": http.target.source,
        }),
        RunOutcome::Kafka(kafka) => json!({ "brokers": kafka.brokers }),
        RunOutcome::Sql(sql) => json!({ "connection": sql.connection, "url": sql.url }),
    };
    let console: Vec<Value> = report
        .console_lines
        .iter()
        .map(|line| json!({ "level": line.level, "text": line.text, "origin": origin(&line.origin) }))
        .collect();
    let side_requests: Vec<Value> = report
        .side_requests
        .iter()
        .map(|side| {
            json!({
                "method": side.method,
                "url": side.url,
                "statusCode": side.status_code,
                "statusMessage": side.status_message,
                "message": side.message,
                "ok": side.ok,
                "durationMs": side.duration_ms,
            })
        })
        .collect();
    let tests: Vec<Value> = report
        .tests
        .iter()
        .map(|test| {
            json!({
                "name": test.name,
                "status": test.status.as_str(),
                "error": optional(test.error.as_deref()),
                "origin": origin(&test.origin),
            })
        })
        .collect();
    let entry = &report.entry;
    let mut out = Map::new();
    out.insert(
        "request".into(),
        json!({ "name": entry.name, "path": entry.path, "file": entry.file_path }),
    );
    out.insert("protocol".into(), outcome.protocol().into());
    out.insert("target".into(), target);
    out.insert("warnings".into(), json!(report.warnings));
    out.insert("console".into(), Value::Array(console));
    out.insert("sideRequests".into(), Value::Array(side_requests));
    out.insert("tests".into(), Value::Array(tests));
    out.insert(
        "testSummary".into(),
        test_summary(&count_tests(&report.tests)),
    );
    out.insert("savedVars".into(), json!(report.saved_vars));
    out.insert("savedTo".into(), optional(report.saved_to.as_deref()));
    out.insert("exitCode".into(), report.exit_code.code().into());
    out
}

fn grpc_fields(outcome: &GrpcRunOutcome, out: &mut Map<String, Value>) {
    let invoke = &outcome.invoke;
    out.insert("methodPath".into(), outcome.method_path.clone().into());
    out.insert("schemaSource".into(), outcome.schema_source.name().into());
    out.insert("request_message".into(), outcome.sent_message.clone());
    out.insert("request_metadata".into(), string_map(&outcome.metadata));
    // True only when the gRPC status was OK; `exitCode` also folds in `return_code`.
    out.insert("ok".into(), invoke.ok.into());
    out.insert(
        "status".into(),
        json!({ "code": js_number(invoke.code), "name": invoke.code_name, "message": invoke.message }),
    );
    out.insert("durationMs".into(), duration(invoke.duration_ms));
    match &outcome.stream {
        // A stream has no one response: its messages, and how many went each way (plan 037).
        Some(stream) => {
            out.insert("messages".into(), Value::Array(stream.kept.clone()));
            out.insert("sent".into(), stream.sent.into());
            out.insert("received".into(), stream.received.into());
            out.insert("leftOut".into(), stream.left_out.into());
        }
        None => {
            out.insert(
                "response".into(),
                invoke.response.clone().unwrap_or(Value::Null),
            );
        }
    }
    out.insert("responseMetadata".into(), string_map(&invoke.metadata));
    out.insert("trailers".into(), string_map(&invoke.trailers));
    out.insert(
        "returnCode".into(),
        optional(outcome.return_code.as_deref()),
    );
}

/// A SQL run's statement, and its rows as the request's scripts saw them (record 131).
fn sql_fields(outcome: &SqlRunOutcome, out: &mut Map<String, Value>) {
    out.insert("ok".into(), outcome.failure.is_none().into());
    out.insert(
        "failure".into(),
        outcome.failure.as_ref().map_or(
            Value::Null,
            |failure| json!({ "message": failure.message, "details": failure.details }),
        ),
    );
    out.insert("durationMs".into(), duration(outcome.duration_ms));
    out.insert("dialect".into(), outcome.dialect.name().into());
    out.insert("query".into(), outcome.query.clone().into());
    out.insert("params".into(), Value::Array(outcome.params.clone()));
    out.insert("status".into(), outcome.status().into());
    let Some(result) = &outcome.result else {
        out.insert("result".into(), Value::Null);
        return;
    };
    out.insert("result".into(), result.body());
}

fn kafka_fields(outcome: &KafkaRunOutcome, out: &mut Map<String, Value>) {
    out.insert("ok".into(), outcome.failure.is_none().into());
    out.insert(
        "failure".into(),
        outcome.failure.as_ref().map_or(
            Value::Null,
            |failure| json!({ "message": failure.message, "details": failure.details }),
        ),
    );
    out.insert("durationMs".into(), duration(outcome.duration_ms));
    if !outcome.consumer {
        let written: Vec<Value> = outcome.written.iter().map(KafkaWritten::to_json).collect();
        out.insert("written".into(), Value::Array(written));
        return;
    }
    let Some(read) = &outcome.read else {
        out.insert("read".into(), Value::Null);
        return;
    };
    out.insert(
        "read".into(),
        json!({
            "start": read.start,
            "stoppedBy": read.reason,
            "scanned": read.scanned,
            "matched": read.matched,
            "inResponse": read.in_body,
            "leftOut": read.left_out,
            "partitions": read.partitions.iter().map(|partition| json!({
                "topic": partition.topic,
                "partition": partition.partition,
                "startOffset": partition.start_offset,
                "nextOffset": partition.next_offset,
                "highWatermark": partition.high_watermark,
                "scanned": partition.scanned,
                "matched": partition.matched,
            })).collect::<Vec<_>>(),
            "messages": read.messages(),
        }),
    );
}

fn http_fields(outcome: &HttpRunOutcome, out: &mut Map<String, Value>) {
    let invoke = &outcome.invoke;
    out.insert("method".into(), invoke.method.clone().into());
    out.insert("url".into(), invoke.url.clone().into());
    out.insert("finalUrl".into(), invoke.final_url.clone().into());
    out.insert(
        "request_headers".into(),
        string_map(&invoke.request_headers),
    );
    out.insert(
        "request_body".into(),
        optional(invoke.request_body.as_deref()),
    );
    // True only for 2xx; `exitCode` folds in failed `pm.test` assertions too.
    out.insert("ok".into(), invoke.ok.into());
    out.insert(
        "status".into(),
        json!({ "code": invoke.status_code, "name": invoke.status_message, "message": invoke.message }),
    );
    out.insert("durationMs".into(), duration(invoke.duration_ms));
    // Parsed when the body is JSON, so `--json` output stays queryable.
    let response = match parse_body(&invoke.body) {
        Some(parsed) => parsed,
        None if invoke.body.is_empty() => Value::Null,
        None => Value::String(invoke.body.clone()),
    };
    out.insert("response".into(), response);
    out.insert("responseHeaders".into(), string_map(&invoke.headers));
    out.insert("setCookies".into(), json!(invoke.set_cookies));
    let redirects: Vec<Value> = invoke
        .redirects
        .iter()
        .map(|hop| json!({ "status": hop.status, "from": hop.from, "to": hop.to }))
        .collect();
    out.insert("redirects".into(), Value::Array(redirects));
}

/// `toJsonReport`: the stable machine-readable shape of one request's `--json`.
pub fn to_json_report(outcome: &RunOutcome) -> Value {
    let mut out = common(outcome);
    match outcome {
        RunOutcome::Grpc(grpc) => grpc_fields(grpc, &mut out),
        RunOutcome::Http(http) => http_fields(http, &mut out),
        RunOutcome::Kafka(kafka) => kafka_fields(kafka, &mut out),
        RunOutcome::Sql(sql) => sql_fields(sql, &mut out),
    }
    Value::Object(out)
}

fn group_item(item: &GroupRunItem) -> Value {
    let entry = &item.entry;
    let error = item.error.as_ref().map_or(
        Value::Null,
        |error| json!({ "message": error.message, "details": error.details }),
    );
    json!({
        "request": { "name": entry.name, "path": entry.path, "file": entry.file_path, "kind": entry.kind },
        "iteration": item.iteration,
        "status": item.status.as_str(),
        "error": error,
        "run": item.outcome.as_ref().map_or(Value::Null, to_json_report),
    })
}

/// `toGroupJsonReport`: the shape of `--json` on a collection or folder run.
pub fn to_group_json_report(outcome: &GroupRunOutcome) -> Value {
    json!({
        "group": outcome.group_path,
        "items": outcome.items.iter().map(group_item).collect::<Vec<_>>(),
        "bailed": outcome.bailed,
        "bailReason": outcome.bail_reason.map_or(Value::Null, |reason| reason.as_str().into()),
        "iterations": outcome.iterations,
        "tests": test_summary(&outcome.tests),
        "savedVars": outcome.saved_vars,
        "savedTo": optional(outcome.saved_to.as_deref()),
        "durationMs": duration(outcome.duration_ms),
        "exitCode": outcome.exit_code.code(),
    })
}
