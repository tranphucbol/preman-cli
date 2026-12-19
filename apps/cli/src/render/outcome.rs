//! `render/outcome.ts`: the human report of a finished request or group run.

use std::sync::LazyLock;

use indexmap::IndexMap;
use preman_errors::Exit;
use preman_http::invoke::NO_RESPONSE_STATUS;
use preman_protobuf::json::{parse, stringify};
use preman_protobuf::jsval::js_trim;
use preman_report::{origin_tag, to_fixed};
use preman_runner::outcome::KafkaRunOutcome;
use preman_runner::{
    BailReason, GroupRunItem, GroupRunOutcome, GrpcCallHeading, GrpcRunOutcome, HttpRunOutcome,
    ItemStatus, RunOutcome,
};
use preman_scripts::send::HeaderValue;
use preman_scripts::tests::{TestResult, TestStatus, count_tests};
use regex::{Captures, Regex};
use serde_json::Value;

use crate::color::{self, bold, cyan, dim, green, magenta, red, yellow};
use crate::render::sql::{
    sql_header_lines, sql_label, sql_request_lines, sql_response_lines, sql_status_label,
};
use crate::text::{js_sorted, pad_end, slice_utf16, utf16_len};

/// Header values worth hiding: a verbose run is the thing people paste into a ticket.
const REDACTED_HEADERS: [&str; 4] = ["authorization", "cookie", "set-cookie", "x-csrf-token"];
const REDACT_KEEP: usize = 8;
const NO_RESPONSE_LABEL: &str = "no response";
const MESSAGE_NOUN: &str = "message";
const MESSAGES_NOUN: &str = "messages";
const JSON_INDENT: usize = 2;
const BAIL_FLAG_LINE: &str = "stopped early: --bail";
const ABORT_FALLBACK: &str = "an inherited script failed";
const TIMEOUT_BAIL_LINE: &str = "stopped early: run budget exhausted";
const CANCELLED_BAIL_LINE: &str = "stopped early: cancelled";
const KAFKA_METHOD_LABEL: &str = "PRODUCE";
const KAFKA_WRITTEN_LABEL: &str = "WRITTEN";
const KAFKA_NOT_WRITTEN_LABEL: &str = "NOT WRITTEN";
const KAFKA_TOMBSTONE_LABEL: &str = "(no value: a tombstone)";
const KAFKA_CUT_VALUE_LABEL: &str = "(cut: the whole value was not kept)";
const KAFKA_READ_METHOD_LABEL: &str = "CONSUME";
const KAFKA_READ_LABEL: &str = "READ";
const KAFKA_NOT_READ_LABEL: &str = "NOT READ";

/// JS's `\d` and `\b` are ASCII; `\s` is Unicode in both engines.
static JSON_TOKEN: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r#"("(?:\\.|[^"\\])*")(\s*:)?|(?-u:\b)(true|false|null)(?-u:\b)|(-?[0-9]+(?:\.[0-9]+)?(?:[eE][+-]?[0-9]+)?)"#,
    )
    .ok()
});

type Paint = fn(&str) -> String;

fn test_mark(status: TestStatus) -> (&'static str, Paint) {
    match status {
        TestStatus::Passed => ("✓", green),
        TestStatus::Failed => ("✗", red),
        TestStatus::Skipped => ("-", dim),
    }
}

fn status_style(status: ItemStatus) -> (&'static str, Paint) {
    match status {
        ItemStatus::Ok => ("✓", green),
        ItemStatus::Business | ItemStatus::Test => ("✗", yellow),
        ItemStatus::Transport | ItemStatus::Error => ("✗", red),
        ItemStatus::Skipped => ("-", dim),
    }
}

/// Pretty-print with syntax colouring; `None` is JS's `undefined`.
pub fn colorize_json(value: Option<&Value>) -> String {
    let text = value.map_or_else(|| "undefined".to_string(), |v| stringify(v, JSON_INDENT));
    if !color::enabled() {
        return text;
    }
    let Some(pattern) = JSON_TOKEN.as_ref() else {
        return text;
    };
    pattern
        .replace_all(&text, |caps: &Captures<'_>| {
            if let Some(string) = caps.get(1) {
                return match caps.get(2) {
                    Some(colon) => format!("{}{}", cyan(string.as_str()), colon.as_str()),
                    None => green(string.as_str()),
                };
            }
            if let Some(literal) = caps.get(3) {
                return magenta(literal.as_str());
            }
            caps.get(4)
                .map_or_else(String::new, |num| yellow(num.as_str()))
        })
        .into_owned()
}

/// `None` when the text is not JSON, so an error page renders as-is.
fn parse_json(text: &str) -> Option<Value> {
    if js_trim(text).is_empty() {
        return None;
    }
    parse(text).ok()
}

fn redact_value(key: &str, value: &str) -> String {
    let lowered = key.to_lowercase();
    if !REDACTED_HEADERS.contains(&lowered.as_str()) || utf16_len(value) <= REDACT_KEEP {
        return value.to_string();
    }
    format!("{}…", slice_utf16(value, REDACT_KEEP))
}

fn ms_label(duration_ms: f64) -> String {
    format!("{}ms", to_fixed(duration_ms, 0))
}

/// ` · N messages` after a stream's status; nothing for a unary call.
fn message_count(outcome: &GrpcRunOutcome) -> String {
    outcome.stream.as_ref().map_or_else(String::new, |stream| {
        let noun = if stream.received == 1 {
            MESSAGE_NOUN
        } else {
            MESSAGES_NOUN
        };
        format!(" · {} {noun}", stream.received)
    })
}

fn grpc_status_label(outcome: &GrpcRunOutcome, exit: Exit, ms: &str) -> String {
    let count = message_count(outcome);
    if outcome
        .stream
        .as_ref()
        .is_some_and(|stream| stream.cancelled)
    {
        let label = format!("■ {}{count}", outcome.invoke.code_name);
        return format!("{} {}", yellow(&label), dim(ms));
    }
    if !outcome.invoke.ok {
        return format!(
            "{} {}",
            red(&format!("✗ {}{count}", outcome.invoke.code_name)),
            dim(ms)
        );
    }
    let label = match &outcome.return_code {
        None => format!("OK{count}"),
        Some(code) => format!("OK / {code}{count}"),
    };
    if exit == Exit::Ok {
        format!("{} {}", green(&format!("✓ {label}")), dim(ms))
    } else {
        format!("{} {}", yellow(&format!("✗ {label}")), dim(ms))
    }
}

fn http_label(outcome: &HttpRunOutcome) -> String {
    let invoke = &outcome.invoke;
    js_trim(&format!("{} {}", invoke.status_code, invoke.status_message)).to_string()
}

fn http_status_label(outcome: &HttpRunOutcome, exit: Exit, ms: &str) -> String {
    if outcome.invoke.status_code == NO_RESPONSE_STATUS {
        return format!("{} {}", red(&format!("✗ {NO_RESPONSE_LABEL}")), dim(ms));
    }
    let label = http_label(outcome);
    if exit == Exit::Ok {
        format!("{} {}", green(&format!("✓ {label}")), dim(ms))
    } else {
        format!("{} {}", yellow(&format!("✗ {label}")), dim(ms))
    }
}

fn duration_of(outcome: &RunOutcome) -> f64 {
    match outcome {
        RunOutcome::Grpc(grpc) => grpc.invoke.duration_ms,
        RunOutcome::Http(http) => http.invoke.duration_ms,
        RunOutcome::Kafka(kafka) => kafka.duration_ms,
        RunOutcome::Sql(sql) => sql.duration_ms,
    }
}

fn kafka_label(outcome: &KafkaRunOutcome) -> String {
    if outcome.consumer {
        let kept = outcome
            .read
            .as_ref()
            .map_or(0, |read| read.in_body + read.left_out);
        return format!("{KAFKA_READ_LABEL} {kept}");
    }
    format!("{KAFKA_WRITTEN_LABEL} {}", outcome.written.len())
}

/// What a request that failed shows in place of its count.
fn kafka_failed_label(outcome: &KafkaRunOutcome) -> String {
    match (outcome.consumer, &outcome.read) {
        (false, _) => KAFKA_NOT_WRITTEN_LABEL.to_owned(),
        (true, None) => KAFKA_NOT_READ_LABEL.to_owned(),
        (true, Some(_)) => kafka_label(outcome),
    }
}

fn kafka_status_label(outcome: &KafkaRunOutcome, exit: Exit, ms: &str) -> String {
    if outcome.failure.is_some() {
        return format!(
            "{} {}",
            red(&format!("✗ {}", kafka_failed_label(outcome))),
            dim(ms)
        );
    }
    let label = kafka_label(outcome);
    if exit == Exit::Ok {
        format!("{} {}", green(&format!("✓ {label}")), dim(ms))
    } else {
        format!("{} {}", yellow(&format!("✗ {label}")), dim(ms))
    }
}

fn status_label(outcome: &RunOutcome) -> String {
    let ms = ms_label(duration_of(outcome));
    match outcome {
        RunOutcome::Grpc(grpc) => grpc_status_label(grpc, outcome.exit_code(), &ms),
        RunOutcome::Http(http) => http_status_label(http, outcome.exit_code(), &ms),
        RunOutcome::Kafka(kafka) => kafka_status_label(kafka, outcome.exit_code(), &ms),
        RunOutcome::Sql(sql) => sql_status_label(sql, outcome.exit_code(), &ms),
    }
}

/// Per-test lines plus a one-line tally. Always shown: a silent test is a useless test.
fn render_tests(tests: &[TestResult], out: &mut Vec<String>) {
    if tests.is_empty() {
        return;
    }
    let summary = count_tests(tests);
    out.push(String::new());
    for test in tests {
        let (mark, paint) = test_mark(test.status);
        out.push(format!(
            "{} {}{}",
            paint(mark),
            test.name,
            dim(&origin_tag(&test.origin))
        ));
        if let Some(error) = &test.error {
            out.push(red(&format!("  {error}")));
        }
    }
    let noun = if summary.total == 1 { "test" } else { "tests" };
    let mut parts = vec![format!("{} {noun}", summary.total)];
    if summary.passed > 0 {
        parts.push(green(&format!("{} passed", summary.passed)));
    }
    if summary.failed > 0 {
        parts.push(red(&format!("{} failed", summary.failed)));
    }
    if summary.skipped > 0 {
        parts.push(dim(&format!("{} skipped", summary.skipped)));
    }
    out.push(dim(&parts.join(" · ")));
}

fn header_values(value: &HeaderValue) -> Vec<&str> {
    match value {
        HeaderValue::One(one) => vec![one.as_str()],
        HeaderValue::Many(many) => many.iter().map(String::as_str).collect(),
    }
}

fn render_entries<'a>(
    label: &str,
    entries: impl IntoIterator<Item = (&'a String, Vec<&'a str>)>,
    out: &mut Vec<String>,
) {
    let entries: IndexMap<&String, Vec<&str>> = entries.into_iter().collect();
    if entries.is_empty() {
        return;
    }
    out.push(dim(&format!("{label}:")));
    for key in js_sorted(entries.keys().copied()) {
        let shown: Vec<String> = entries[key].iter().map(|v| redact_value(key, v)).collect();
        out.push(dim(&format!("  {key}: {}", shown.join(", "))));
    }
}

fn string_entries(map: &IndexMap<String, String>) -> impl Iterator<Item = (&String, Vec<&str>)> {
    map.iter().map(|(k, v)| (k, vec![v.as_str()]))
}

fn header_entries(
    map: &IndexMap<String, HeaderValue>,
) -> impl Iterator<Item = (&String, Vec<&str>)> {
    map.iter().map(|(k, v)| (k, header_values(v)))
}

fn grpc_request_lines(outcome: &GrpcRunOutcome, out: &mut Vec<String>) {
    render_entries("request metadata", header_entries(&outcome.metadata), out);
    out.push(dim("request body:"));
    out.push(colorize_json(Some(&outcome.sent_message)));
}

fn http_request_lines(outcome: &HttpRunOutcome, out: &mut Vec<String>) {
    render_entries(
        "request headers",
        header_entries(&outcome.invoke.request_headers),
        out,
    );
    if let Some(body) = outcome
        .invoke
        .request_body
        .as_deref()
        .filter(|b| !b.is_empty())
    {
        out.push(dim("request body:"));
        out.push(parse_json(body).map_or_else(|| body.to_string(), |v| colorize_json(Some(&v))));
    }
}

fn kafka_request_lines(outcome: &KafkaRunOutcome, out: &mut Vec<String>) {
    for record in &outcome.written {
        let headers: IndexMap<String, String> = record.headers.iter().cloned().collect();
        render_entries(
            &format!("request headers {}", record.topic),
            string_entries(&headers),
            out,
        );
        if let Some(key) = &record.key {
            out.push(dim(&format!("request key: {}", shown_json(key))));
        }
    }
}

/// A key the way a person reads it: a string as itself, anything else as JSON.
fn shown_json(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}

fn kafka_response_lines(outcome: &KafkaRunOutcome, out: &mut Vec<String>) {
    if let Some(read) = &outcome.read {
        if read.left_out > 0 {
            out.push(dim(&format!("… {} older messages left out", read.left_out)));
        }
        for message in &read.messages() {
            kafka_message_lines(message, out);
        }
        let mut summary = format!(
            "stopped by {} · read {} · kept {}",
            read.reason, read.scanned, read.matched
        );
        if read.left_out > 0 {
            summary.push_str(&format!(
                " · {} in the response, {} left out",
                read.in_body, read.left_out
            ));
        }
        out.push(dim(&summary));
    }
    for record in &outcome.written {
        out.push(dim(&format!(
            "{} · partition {} · offset {}",
            record.topic, record.partition, record.offset
        )));
        match &record.value {
            None => out.push(dim(KAFKA_TOMBSTONE_LABEL)),
            Some(Value::String(text)) => out.push(text.clone()),
            Some(value) => out.push(colorize_json(Some(value))),
        }
    }
    if let Some(failure) = &outcome.failure {
        out.push(red(&failure.message));
        for detail in &failure.details {
            out.push(dim(&format!("  {detail}")));
        }
    }
}

/// One kept record: where it is, its key and headers, then its value.
fn kafka_message_lines(message: &Value, out: &mut Vec<String>) {
    let number = |name: &str| message.get(name).map_or_else(String::new, Value::to_string);
    let mut place = format!(
        "{} · partition {} · offset {}",
        message
            .get("topic")
            .and_then(Value::as_str)
            .unwrap_or_default(),
        number("partition"),
        number("offset")
    );
    if let Some(key) = message.get("key").filter(|key| !key.is_null()) {
        place.push_str(&format!(" · key {}", shown_json(key)));
    }
    out.push(dim(&place));
    if let Some(Value::Array(headers)) = message.get("headers")
        && !headers.is_empty()
    {
        let shown: Vec<String> = headers
            .iter()
            .map(|header| {
                format!(
                    "{}={}",
                    header
                        .get("key")
                        .and_then(Value::as_str)
                        .unwrap_or_default(),
                    header.get("value").map_or_else(String::new, shown_json)
                )
            })
            .collect();
        out.push(dim(&format!("headers {}", shown.join(", "))));
    }
    match message.get("value") {
        None | Some(Value::Null) => out.push(dim(KAFKA_TOMBSTONE_LABEL)),
        Some(Value::String(text)) => out.push(text.clone()),
        Some(value) => out.push(colorize_json(Some(value))),
    }
    if message.get("truncated") == Some(&Value::Bool(true)) {
        out.push(dim(KAFKA_CUT_VALUE_LABEL));
    }
}

fn grpc_response_lines(outcome: &GrpcRunOutcome, verbose: bool, out: &mut Vec<String>) {
    let cancelled = outcome
        .stream
        .as_ref()
        .is_some_and(|stream| stream.cancelled);
    if !outcome.invoke.ok && !cancelled {
        if !outcome.invoke.message.is_empty() {
            out.push(red(&outcome.invoke.message));
        }
    } else if outcome.stream.is_none() {
        // A stream's messages were printed as they arrived.
        out.push(colorize_json(outcome.invoke.response.as_ref()));
    }
    if !verbose {
        return;
    }
    render_entries(
        "response metadata",
        string_entries(&outcome.invoke.metadata),
        out,
    );
    render_entries("trailers", string_entries(&outcome.invoke.trailers), out);
}

fn http_response_lines(outcome: &HttpRunOutcome, verbose: bool, out: &mut Vec<String>) {
    let invoke = &outcome.invoke;
    if invoke.status_code == NO_RESPONSE_STATUS {
        if !invoke.message.is_empty() {
            out.push(red(&invoke.message));
        }
        return;
    }
    if !invoke.body.is_empty() {
        out.push(
            parse_json(&invoke.body)
                .map_or_else(|| invoke.body.clone(), |v| colorize_json(Some(&v))),
        );
    }
    if !verbose {
        return;
    }
    for hop in &invoke.redirects {
        out.push(dim(&format!(
            "redirect {}: {} → {}",
            hop.status, hop.from, hop.to
        )));
    }
    render_entries("response headers", header_entries(&invoke.headers), out);
    if !invoke.set_cookies.is_empty() {
        out.push(dim("set-cookie:"));
        for cookie in &invoke.set_cookies {
            out.push(dim(&format!("  {}", redact_value("set-cookie", cookie))));
        }
    }
}

/// `new URL(url)`'s `pathname + search`.
fn path_and_search(raw: &str) -> String {
    match url::Url::parse(raw) {
        Ok(url) => {
            let search = url
                .query()
                .filter(|q| !q.is_empty())
                .map_or(String::new(), |q| format!("?{q}"));
            format!("{}{search}", url.path())
        }
        Err(_) => raw.to_string(),
    }
}

/// The two lines naming a gRPC call: path and method, then target and schema.
pub fn grpc_header_lines(call: &GrpcCallHeading) -> Vec<String> {
    let tls = if call.target.tls { "tls" } else { "plaintext" };
    vec![
        format!(
            "{}  {}  {}",
            bold(&call.path),
            dim("→"),
            cyan(&call.method_path)
        ),
        dim(&format!(
            "target {} [{tls}] ({}) · schema {}",
            call.target.authority,
            call.target.source,
            call.schema_source.name()
        )),
    ]
}

fn header_lines(outcome: &RunOutcome) -> Vec<String> {
    let path = &outcome.report().entry.path;
    match outcome {
        RunOutcome::Grpc(grpc) => grpc_header_lines(&GrpcCallHeading {
            path: path.clone(),
            method_path: grpc.method_path.clone(),
            target: grpc.target.clone(),
            schema_source: grpc.schema_source,
        }),
        RunOutcome::Kafka(kafka) => {
            let tls = if kafka.tls { "tls" } else { "plaintext" };
            let method = if kafka.consumer {
                KAFKA_READ_METHOD_LABEL
            } else {
                KAFKA_METHOD_LABEL
            };
            let call = format!("{method} {}", kafka.topics.join(", "));
            let mut target = format!("brokers {} [{tls}]", kafka.brokers.join(", "));
            if let Some(read) = &kafka.read {
                target.push_str(&format!(" · from {}", read.start));
            }
            vec![
                format!("{}  {}  {}", bold(path), dim("→"), cyan(js_trim(&call))),
                dim(&target),
            ]
        }
        RunOutcome::Sql(sql) => sql_header_lines(path, sql),
        RunOutcome::Http(http) => {
            let tls = if http.target.tls { "tls" } else { "plaintext" };
            let call = format!(
                "{} {}",
                http.invoke.method,
                path_and_search(&http.invoke.url)
            );
            vec![
                format!("{}  {}  {}", bold(path), dim("→"), cyan(&call)),
                dim(&format!(
                    "target {} [{tls}] ({})",
                    http.target.origin, http.target.source
                )),
            ]
        }
    }
}

fn saved_line(saved: &IndexMap<String, String>, saved_to: Option<&str>) -> Option<String> {
    let to = saved_to.filter(|to| !to.is_empty())?;
    if saved.is_empty() {
        return None;
    }
    let pairs: Vec<String> = saved.iter().map(|(k, v)| format!("{k}={v}")).collect();
    Some(dim(&format!("saved {} → {to}", pairs.join(" "))))
}

/// The human-facing report for a completed run.
pub fn render_outcome(outcome: &RunOutcome, verbose: bool) -> String {
    render_outcome_lines(outcome, verbose, header_lines(outcome))
}

/// `preman run`'s report of one request. A stream's heading was printed when it opened, above
/// its messages (`StreamPrinter`, which stands in front of every human reporter), so it is not
/// printed again below them.
pub fn render_run_outcome(outcome: &RunOutcome, verbose: bool) -> String {
    let headed = matches!(outcome, RunOutcome::Grpc(grpc) if grpc.stream.is_some());
    let header = if headed {
        Vec::new()
    } else {
        header_lines(outcome)
    };
    render_outcome_lines(outcome, verbose, header)
}

fn render_outcome_lines(outcome: &RunOutcome, verbose: bool, header: Vec<String>) -> String {
    let report = outcome.report();
    let mut lines = header;
    if verbose {
        for (field, source) in &report.tls_sources {
            lines.push(dim(&format!("cert {field} ← {source}")));
        }
    }
    for warning in &report.warnings {
        lines.push(yellow(&format!("warn: {warning}")));
    }
    if verbose {
        for line in &report.console_lines {
            lines.push(dim(&format!(
                "script {}{}: {}",
                line.level,
                origin_tag(&line.origin),
                line.text
            )));
        }
        for side in &report.side_requests {
            let status = if side.status_code == NO_RESPONSE_STATUS {
                NO_RESPONSE_LABEL.to_string()
            } else {
                format!("{} {}", side.status_code, side.status_message)
            };
            lines.push(dim(&format!(
                "script request {} {} → {status} {}ms",
                side.method, side.url, side.duration_ms
            )));
        }
        match outcome {
            RunOutcome::Grpc(grpc) => grpc_request_lines(grpc, &mut lines),
            RunOutcome::Http(http) => http_request_lines(http, &mut lines),
            RunOutcome::Kafka(kafka) => kafka_request_lines(kafka, &mut lines),
            RunOutcome::Sql(sql) => sql_request_lines(sql, &mut lines),
        }
    }

    lines.push(String::new());
    lines.push(status_label(outcome));
    match outcome {
        RunOutcome::Grpc(grpc) => grpc_response_lines(grpc, verbose, &mut lines),
        RunOutcome::Http(http) => http_response_lines(http, verbose, &mut lines),
        RunOutcome::Kafka(kafka) => kafka_response_lines(kafka, &mut lines),
        RunOutcome::Sql(sql) => sql_response_lines(sql, &mut lines),
    }
    render_tests(&report.tests, &mut lines);
    lines.extend(saved_line(&report.saved_vars, report.saved_to.as_deref()));
    lines.join("\n")
}

/// The status half of an item label, without the test tally.
fn item_status_text(outcome: &RunOutcome, status: ItemStatus) -> String {
    let paint: Paint = if status == ItemStatus::Ok {
        green
    } else {
        yellow
    };
    match outcome {
        RunOutcome::Grpc(grpc) => {
            if grpc.stream.as_ref().is_some_and(|stream| stream.cancelled) {
                return yellow(&grpc.invoke.code_name);
            }
            if !grpc.invoke.ok {
                return red(&grpc.invoke.code_name);
            }
            match &grpc.return_code {
                None => paint("OK"),
                Some(code) => paint(&format!("OK / {code}")),
            }
        }
        RunOutcome::Http(http) => {
            if http.invoke.status_code == NO_RESPONSE_STATUS {
                return red(NO_RESPONSE_LABEL);
            }
            paint(&http_label(http))
        }
        RunOutcome::Kafka(kafka) => {
            if kafka.failure.is_some() {
                return red(&kafka_failed_label(kafka));
            }
            paint(&kafka_label(kafka))
        }
        RunOutcome::Sql(sql) => {
            if sql.failure.is_some() {
                return red(&sql_label(sql));
            }
            paint(&sql_label(sql))
        }
    }
}

fn item_label(item: &GroupRunItem) -> String {
    let message = item.error.as_ref().map(|e| e.message.as_str());
    match item.status {
        ItemStatus::Skipped => {
            return dim(&format!("skipped: {}", message.unwrap_or("unsupported")));
        }
        ItemStatus::Error => return red(&format!("error: {}", message.unwrap_or("failed"))),
        _ => {}
    }
    let Some(outcome) = &item.outcome else {
        return String::new();
    };
    let ms = dim(&ms_label(duration_of(outcome)));
    let painted = item_status_text(outcome, item.status);
    let tests = count_tests(&outcome.report().tests);
    if tests.total == 0 {
        return format!("{painted} {ms}");
    }
    let tally = format!("{}/{} tests", tests.passed, tests.total);
    let tally = if tests.failed > 0 {
        red(&tally)
    } else {
        dim(&tally)
    };
    format!("{painted} {ms} {tally}")
}

fn failed_test_lines(item: &GroupRunItem, out: &mut Vec<String>) {
    let Some(outcome) = &item.outcome else {
        return;
    };
    for test in outcome
        .report()
        .tests
        .iter()
        .filter(|t| t.status == TestStatus::Failed)
    {
        out.push(red(&format!("  ✗ {}", test.name)));
        if let Some(error) = &test.error {
            out.push(dim(&format!("    {error}")));
        }
    }
}

fn counts_line(outcome: &GroupRunOutcome) -> String {
    let tally = |status: ItemStatus| outcome.items.iter().filter(|i| i.status == status).count();
    let total = outcome.items.len();
    let noun = if total == 1 { "request" } else { "requests" };
    let mut parts = vec![
        format!("{total} {noun}"),
        green(&format!("{} ok", tally(ItemStatus::Ok))),
    ];
    if outcome.iterations > 1 {
        parts.insert(0, format!("{} iterations", outcome.iterations));
    }
    let optional: [(ItemStatus, &str, Paint); 5] = [
        (ItemStatus::Business, "business", yellow),
        (ItemStatus::Test, "with failed tests", yellow),
        (ItemStatus::Transport, "failed", red),
        (ItemStatus::Error, "errored", red),
        (ItemStatus::Skipped, "skipped", dim),
    ];
    for (status, label, paint) in optional {
        let n = tally(status);
        if n > 0 {
            parts.push(paint(&format!("{n} {label}")));
        }
    }
    let tests = &outcome.tests;
    if tests.total > 0 {
        let noun = if tests.total == 1 {
            "assertion"
        } else {
            "assertions"
        };
        parts.push(format!("{} {noun}", tests.total));
        if tests.passed > 0 {
            parts.push(green(&format!("{} passed", tests.passed)));
        }
        if tests.failed > 0 {
            parts.push(red(&format!("{} failed", tests.failed)));
        }
        if tests.skipped > 0 {
            parts.push(dim(&format!("{} skipped", tests.skipped)));
        }
    }
    parts.push(dim(&ms_label(outcome.duration_ms)));
    parts.join(&dim(" · "))
}

/// Why a group run stopped short.
fn stopped_line(outcome: &GroupRunOutcome) -> Option<String> {
    match outcome.bail_reason? {
        BailReason::BailFlag => Some(yellow(BAIL_FLAG_LINE)),
        BailReason::Timeout => Some(red(TIMEOUT_BAIL_LINE)),
        BailReason::Cancelled => Some(yellow(CANCELLED_BAIL_LINE)),
        BailReason::InheritedScript => {
            let cause = outcome
                .items
                .last()
                .and_then(|i| i.error.as_ref())
                .map_or(ABORT_FALLBACK, |e| e.message.as_str());
            Some(red(&format!("aborted: {cause}")))
        }
    }
}

/// The human-facing report for a collection or folder run.
pub fn render_group_outcome(outcome: &GroupRunOutcome, verbose: bool) -> String {
    let total = outcome.items.len();
    let noun = if total == 1 { "request" } else { "requests" };
    let mut lines = vec![
        format!(
            "{}  {}",
            bold(&outcome.group_path),
            dim(&format!("{total} {noun}"))
        ),
        String::new(),
    ];
    let details = |item: &GroupRunItem, lines: &mut Vec<String>| {
        for detail in item.error.iter().flat_map(|e| e.details.iter()) {
            lines.push(dim(&format!("  {detail}")));
        }
    };

    if verbose {
        for item in &outcome.items {
            if let Some(run) = &item.outcome {
                lines.push(render_outcome(run, true));
                lines.push(String::new());
                continue;
            }
            let (mark, paint) = status_style(item.status);
            lines.push(format!(
                "{} {}  {}",
                paint(mark),
                bold(&item.entry.path),
                item_label(item)
            ));
            details(item, &mut lines);
            lines.push(String::new());
        }
    } else {
        let width = outcome
            .items
            .iter()
            .map(|i| utf16_len(&i.entry.path))
            .max()
            .unwrap_or(0);
        for item in &outcome.items {
            let (mark, paint) = status_style(item.status);
            let iteration = if outcome.iterations > 1 {
                format!("[{}] ", item.iteration)
            } else {
                String::new()
            };
            lines.push(format!(
                "{iteration}{} {}  {}",
                paint(mark),
                pad_end(&item.entry.path, width),
                item_label(item)
            ));
            details(item, &mut lines);
            failed_test_lines(item, &mut lines);
        }
        lines.push(String::new());
    }

    lines.push(counts_line(outcome));
    lines.extend(stopped_line(outcome));
    lines.extend(saved_line(&outcome.saved_vars, outcome.saved_to.as_deref()));
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_colour_when_json_is_colorized_then_each_token_is_painted() {
        color::set_enabled(true);
        let value = serde_json::json!({ "a": 1, "b": [true, null, "x"] });
        let painted = colorize_json(Some(&value));
        assert!(painted.contains("\x1b[36m\"a\"\x1b[39m: \x1b[33m1\x1b[39m"));
        assert!(painted.contains("\x1b[35mtrue\x1b[39m"));
        assert!(painted.contains("\x1b[32m\"x\"\x1b[39m"));
        color::set_enabled(false);
        assert_eq!(colorize_json(None), "undefined");
    }

    #[test]
    fn given_a_credential_header_when_redacted_then_eight_units_survive() {
        assert_eq!(redact_value("Authorization", "Bearer abcdef"), "Bearer a…");
        assert_eq!(
            redact_value("accept", "application/json"),
            "application/json"
        );
        assert_eq!(redact_value("cookie", "short"), "short");
    }

    #[test]
    fn given_urls_when_split_then_pathname_and_search_follow_whatwg() {
        assert_eq!(path_and_search("https://x.test/a/b?c=1"), "/a/b?c=1");
        assert_eq!(path_and_search("https://x.test/?"), "/");
        assert_eq!(path_and_search("https://x.test"), "/");
    }
}
