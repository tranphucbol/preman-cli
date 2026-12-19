//! What a finished (or in-flight) request looks like to the response pane, and the arithmetic
//! that turns it into something paintable. Port of `packages/desktop/src/renderer/model/response.ts`.
//!
//! The shapes themselves are `protocol`'s, so the pane cannot drift from the wire.

#![allow(dead_code, reason = "the panes that read it land in the same round")]

use protocol::run::{EXIT_BUSINESS, EXIT_CLI, EXIT_OK, EXIT_TEST, EXIT_TRANSPORT};
use protocol::{
    ConsoleLevel, ConsoleLine, ExitCode, FailureStage, HeaderPairs, ResponseFailure, ResponseHead, SideRequestRecord,
    Status, TestResult, TestStatus,
};

use crate::model::comments::utf16_len;
use crate::model::format::{js_number, js_round, js_trim, locale_integer, to_fixed};

/// The four ways anything in the pane can read. Named rather than coloured, because `app.css`
/// owns the palette and a pane that picked its own would escape the contrast audit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tone {
    Ok,
    Warn,
    Danger,
    Neutral,
}

/// The one place a tone becomes a class, so the palette has one place to drift from.
pub fn tone_class(tone: Tone) -> &'static str {
    match tone {
        Tone::Ok => "text-ok",
        Tone::Warn => "text-warn",
        Tone::Danger => "text-danger",
        Tone::Neutral => "text-ink-dim",
    }
}

/// The filled variant, for a status worn as a tag. Neutral takes `bg-control`: a grey wash on a
/// grey surface is not a tag, it is a smudge.
pub fn tone_tag_class(tone: Tone) -> &'static str {
    match tone {
        Tone::Ok => "bg-ok/10 text-ok",
        Tone::Warn => "bg-warn/10 text-warn",
        Tone::Danger => "bg-danger/10 text-danger",
        Tone::Neutral => "bg-control text-ink-dim",
    }
}

const HTTP_SUCCESS_MIN: u16 = 200;
const HTTP_REDIRECT_MIN: u16 = 300;
const HTTP_CLIENT_ERROR_MIN: u16 = 400;
const HTTP_SERVER_ERROR_MIN: u16 = 500;
/// gRPC statuses arrive as their code name, and exactly one of them is success.
const GRPC_OK: &str = "OK";
/// A Kafka producer's and a consumer's status once their records were written or read.
pub const KAFKA_WRITTEN: &str = "WRITTEN";
pub const KAFKA_READ: &str = "READ";
/// How a SQL request's transaction ended (record 131); `OK` is a read, like gRPC's.
pub const SQL_COMMITTED: &str = "COMMITTED";
pub const SQL_ROLLED_BACK: &str = "ROLLED BACK";
pub const SQL_OPEN: &str = "OPEN";
/// A statement the database answered with an error; it reads as the danger default.
pub const SQL_ERROR: &str = "ERROR";

/// Which failures the caller can fix: the `google/rpc/code.proto` mapping to HTTP, so every
/// status it maps to a 4xx reads warn and every 5xx danger. An unknown name is not excused.
fn grpc_status_tone(name: &str) -> Tone {
    match name {
        GRPC_OK | KAFKA_WRITTEN | KAFKA_READ | SQL_COMMITTED => Tone::Ok,
        // Nothing changed, by design: the write was tried and undone.
        SQL_ROLLED_BACK => Tone::Neutral,
        // Waiting on the person at the window to commit or roll back.
        SQL_OPEN => Tone::Warn,
        "CANCELLED" => Tone::Warn,           // 499
        "UNKNOWN" => Tone::Danger,           // 500
        "INVALID_ARGUMENT" => Tone::Warn,    // 400
        "DEADLINE_EXCEEDED" => Tone::Danger, // 504
        "NOT_FOUND" => Tone::Warn,           // 404
        "ALREADY_EXISTS" => Tone::Warn,      // 409
        "PERMISSION_DENIED" => Tone::Warn,   // 403
        "RESOURCE_EXHAUSTED" => Tone::Warn,  // 429
        "FAILED_PRECONDITION" => Tone::Warn, // 400
        "ABORTED" => Tone::Warn,             // 409
        "OUT_OF_RANGE" => Tone::Warn,        // 400
        "UNIMPLEMENTED" => Tone::Danger,     // 501
        "INTERNAL" => Tone::Danger,          // 500
        "UNAVAILABLE" => Tone::Danger,       // 503
        "DATA_LOSS" => Tone::Danger,         // 500
        "UNAUTHENTICATED" => Tone::Warn,     // 401
        _ => Tone::Danger,
    }
}

/// Redirects read neutral rather than ok: the engine follows them, so a 3xx that reached the pane
/// means the chain stopped there.
pub fn status_tone(status: &Status) -> Tone {
    match status {
        Status::Name(name) => grpc_status_tone(name),
        Status::Code(code) if *code >= HTTP_SERVER_ERROR_MIN => Tone::Danger,
        Status::Code(code) if *code >= HTTP_CLIENT_ERROR_MIN => Tone::Warn,
        Status::Code(code) if (HTTP_SUCCESS_MIN..HTTP_REDIRECT_MIN).contains(code) => Tone::Ok,
        Status::Code(_) => Tone::Neutral,
    }
}

pub fn status_text(status: &Status) -> String {
    status.to_string()
}

/// What a failed call is called, and what to do about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FailureCopy {
    pub title: &'static str,
    pub hint: &'static str,
}

const fn copy(title: &'static str, hint: &'static str) -> FailureCopy {
    FailureCopy { title, hint }
}

/// Keyed by gRPC code name, which is what `response-head` carries for a gRPC call.
fn grpc_failure_copy(name: &str) -> Option<FailureCopy> {
    Some(match name {
        "CANCELLED" => copy(
            "The call was cancelled",
            "Something on either end gave up before the server answered.",
        ),
        "UNKNOWN" => copy(
            "The server failed without saying why",
            "It threw before it could set a status. Its own logs will have more than this.",
        ),
        "INVALID_ARGUMENT" => copy(
            "The request was rejected",
            "The server understood the message and refused it. Check the fields it names below.",
        ),
        "DEADLINE_EXCEEDED" => copy(
            "The call ran out of time",
            "The deadline passed before an answer arrived. Raise the timeout, or find what the server is waiting on.",
        ),
        "NOT_FOUND" => copy(
            "Could not find the entity",
            "The server looked and found nothing. Check the identifiers in the message you sent.",
        ),
        "ALREADY_EXISTS" => copy(
            "The entity already exists",
            "The server refused to create something it already has.",
        ),
        "PERMISSION_DENIED" => copy(
            "Not allowed to call this",
            "The caller was identified and refused. This is authorisation, not authentication.",
        ),
        "RESOURCE_EXHAUSTED" => copy(
            "The server is out of a resource",
            "A quota, a rate limit, or a message larger than it accepts.",
        ),
        "FAILED_PRECONDITION" => copy(
            "The system is not in a state for this",
            "The call is valid but the server is not ready for it. Retrying it unchanged will fail the same way.",
        ),
        "ABORTED" => copy(
            "The call was aborted",
            "Usually a concurrency conflict. Retrying may work.",
        ),
        "OUT_OF_RANGE" => copy(
            "A value was out of range",
            "The server was asked to read past the end of something.",
        ),
        "UNIMPLEMENTED" => copy(
            "The server does not implement this method",
            "Check the method path, and that the server runs the schema you are compiling against.",
        ),
        "INTERNAL" => copy(
            "The server broke",
            "An invariant failed inside it. Its own logs will have more than this.",
        ),
        "UNAVAILABLE" => copy(
            "Could not reach the server",
            "It is down, restarting, or the address is wrong. Retrying may work.",
        ),
        "DATA_LOSS" => copy("Data was lost", "Unrecoverable on the server's side."),
        "UNAUTHENTICATED" => copy(
            "The caller was not authenticated",
            "No valid credentials were presented. Check the auth on this request, or on a folder above it.",
        ),
        _ => return None,
    })
}

const UNKNOWN_FAILURE: FailureCopy = copy(
    "The call failed",
    "The server refused the call with a status this build does not recognise.",
);

/// No status at all is HTTP's way of saying the socket never produced one.
const NO_RESPONSE_FAILURE: FailureCopy = copy(
    "No response arrived",
    "The request never reached a server that answered. The message below is what the socket reported.",
);

/// Nothing was sent, so no status exists and none is implied.
const BUILD_FAILURE: FailureCopy = copy(
    "The request could not be built",
    "preman stopped before sending anything. The message below says what it could not resolve.",
);

const PROTO_FAILURE: FailureCopy = copy(
    "The proto could not be loaded",
    "Nothing was sent. Check the Proto file on the Settings tab, or declare the proto in the Protos pane.",
);

const METHOD_FAILURE: FailureCopy = copy(
    "The method could not be resolved",
    "Nothing was sent. The Method path reads package.Service.Method; pick one from the list beside it.",
);

/// The part of the request a build failure is about. The wire carries one stage for everything
/// raised before sending, and the recorded run events pin that shape, so the page reads the part
/// from the engine's own words rather than widening the event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildPart {
    Proto,
    Method,
}

const PROTO_MESSAGES: [&str; 3] = ["failed to load ", "no usable schema for ", "methodDescriptor "];
const METHOD_MESSAGES: [&str; 3] = ["cannot parse methodPath ", "service \"", "method \""];

pub fn build_part(message: &str) -> Option<BuildPart> {
    let starts = |prefixes: &[&str]| prefixes.iter().any(|prefix| message.starts_with(prefix));
    if starts(&PROTO_MESSAGES) {
        Some(BuildPart::Proto)
    } else if starts(&METHOD_MESSAGES) {
        Some(BuildPart::Method)
    } else {
        None
    }
}

/// The tag the response header wears in place of the sections a request that was never sent
/// does not have.
pub fn build_part_label(part: BuildPart) -> &'static str {
    match part {
        BuildPart::Proto => "proto",
        BuildPart::Method => "method",
    }
}

const KAFKA_AUTH_FAILURE: FailureCopy = copy(
    "The broker refused the login",
    "Check the mechanism, username and password on the Auth tab, or on a folder above it.",
);
const KAFKA_TLS_FAILURE: FailureCopy = copy(
    "The TLS handshake failed",
    "Turn TLS off on the Settings tab if the broker does not use it, or turn certificate checks off for a self-signed one.",
);
const KAFKA_UNREACHABLE: FailureCopy = copy(
    "Could not reach the broker",
    "It is down, or the address is wrong. Check the brokers beside Send.",
);
const KAFKA_UNKNOWN_TOPIC: FailureCopy = copy(
    "The topic does not exist",
    "Check its name beside Send. The list there shows the topics the cluster has.",
);
const KAFKA_NOTHING_READ: FailureCopy = copy(
    "No message arrived",
    "The read stopped before a record came in. Start from the beginning, or wait longer on the Read tab.",
);
const KAFKA_NOTHING_MATCHED: FailureCopy = copy(
    "No message matched",
    "Records came in, and the filter on the Read tab kept none of them.",
);
const CANCELLED_FAILURE: FailureCopy = copy("Stopped", "The run was stopped before it finished.");
const SQL_REFUSED: FailureCopy = copy(
    "The statement was refused",
    "Nothing changed. The message below says why.",
);

/// What the Kafka client and the runner say, in the words of `preman-kafka` and `kafka_read.rs`.
const KAFKA_AUTH_MESSAGE: &str = "refused the SASL login";
const KAFKA_TLS_MESSAGE: &str = "TLS handshake with the Kafka broker";
const KAFKA_UNREACHABLE_MESSAGES: [&str; 2] = ["could not connect to Kafka at ", " did not answer within "];
const KAFKA_UNKNOWN_TOPIC_MESSAGE: &str = "does not exist on the Kafka cluster";
const KAFKA_NOTHING_READ_MESSAGE: &str = "no message arrived on ";
const KAFKA_NOTHING_MATCHED_MESSAGE: &str = "no message matched on ";
const CANCELLED_MESSAGE: &str = "the request was cancelled";

fn kafka_failure_copy(message: &str) -> Option<FailureCopy> {
    if message.contains(KAFKA_AUTH_MESSAGE) {
        Some(KAFKA_AUTH_FAILURE)
    } else if message.contains(KAFKA_TLS_MESSAGE) {
        Some(KAFKA_TLS_FAILURE)
    } else if KAFKA_UNREACHABLE_MESSAGES.iter().any(|said| message.contains(said)) {
        Some(KAFKA_UNREACHABLE)
    } else if message.contains(KAFKA_UNKNOWN_TOPIC_MESSAGE) {
        Some(KAFKA_UNKNOWN_TOPIC)
    } else if message.starts_with(KAFKA_NOTHING_READ_MESSAGE) {
        Some(KAFKA_NOTHING_READ)
    } else if message.starts_with(KAFKA_NOTHING_MATCHED_MESSAGE) {
        Some(KAFKA_NOTHING_MATCHED)
    } else if message == CANCELLED_MESSAGE {
        Some(CANCELLED_FAILURE)
    } else {
        None
    }
}

/// A numeric status never reaches here (an HTTP 4xx/5xx has a body); if one does, this
/// under-explains rather than failing.
pub fn failure_copy(failure: &ResponseFailure, status: Option<&Status>) -> FailureCopy {
    match (failure.stage, status) {
        (FailureStage::Build, _) => match build_part(&failure.message) {
            Some(BuildPart::Proto) => PROTO_FAILURE,
            Some(BuildPart::Method) => METHOD_FAILURE,
            None => BUILD_FAILURE,
        },
        (_, None) => kafka_failure_copy(&failure.message).unwrap_or(NO_RESPONSE_FAILURE),
        (_, Some(Status::Code(_))) => UNKNOWN_FAILURE,
        (_, Some(Status::Name(name))) if name == SQL_ERROR => SQL_REFUSED,
        (_, Some(Status::Name(name))) => grpc_failure_copy(name).unwrap_or(UNKNOWN_FAILURE),
    }
}

/// The request's YAML keys as the editor labels them. The engine's text names the keys because
/// the CLI's reader edits the file; the page's reader edits the fields.
const UI_LABELS: [(&str, &str); 3] = [
    ("schema.location", "Proto file"),
    ("methodDescriptor", "embedded descriptor"),
    ("methodPath", "Method path"),
];

/// grpc-js ends an unreachable call's text with a resolution note even when it has none; the CLI
/// keeps that byte for byte (record 065), the page drops the empty label.
const EMPTY_NOTE: &str = "Resolution note:";

/// The engine's words for a run that fell back to the request's own descriptor, and the two
/// reasons it gives for falling back. Read by prefix: the file name follows.
const DESCRIPTOR_USED: &str = "using the descriptor embedded in the request";
const PROTO_MISSING: &str = "schema file not found: ";
const PROTO_UNLOADED: &str = "could not load ";
const PROTO_UNLOADED_END: &str = ", falling back to the embedded descriptor";

/// The one line above a response whose run warned. A call answered from the embedded descriptor
/// looks like any other answer, so that case says which proto it did not use and why.
pub fn warning_headline(warnings: &[String]) -> Option<String> {
    if warnings.is_empty() {
        return None;
    }
    if warnings.iter().any(|warning| warning.starts_with(DESCRIPTOR_USED)) {
        let missing = warnings
            .iter()
            .find_map(|warning| warning.strip_prefix(PROTO_MISSING))
            .map(|file| format!("Ran from the embedded descriptor. {file} is not on disk"));
        let unloaded = || {
            warnings
                .iter()
                .find_map(|warning| warning.strip_prefix(PROTO_UNLOADED)?.strip_suffix(PROTO_UNLOADED_END))
                .map(|file| format!("Ran from the embedded descriptor. {file} did not load"))
        };
        return Some(
            missing
                .or_else(unloaded)
                .unwrap_or_else(|| "Ran from the embedded descriptor; it may be stale or partial".to_owned()),
        );
    }
    Some(match warnings.len() {
        1 => "The run raised a warning".to_owned(),
        count => format!("The run raised {count} warnings"),
    })
}

/// One line of a failure as the page shows it.
pub fn failure_text(text: &str) -> String {
    let trimmed = text.trim_end();
    let kept = trimmed.strip_suffix(EMPTY_NOTE).map_or(text, str::trim_end);
    UI_LABELS
        .iter()
        .fold(kept.to_owned(), |line, (key, label)| line.replace(key, label))
}

/// An exit code core never emits. The TypeScript's `Record<ExitCode, …>` cannot be asked for one.
const UNKNOWN_EXIT_LABEL: &str = "failed";

/// The words behind the exit codes, so the pane never shows a bare number.
pub fn exit_label(exit_code: ExitCode) -> &'static str {
    match exit_code {
        EXIT_OK => "ok",
        EXIT_CLI => "configuration",
        EXIT_TRANSPORT => "transport",
        EXIT_BUSINESS => "return code",
        EXIT_TEST => "test failed",
        _ => UNKNOWN_EXIT_LABEL,
    }
}

/// A non-zero `return_code` is the server answering, not the call breaking, so it reads warn.
pub fn exit_tone(exit_code: ExitCode) -> Tone {
    match exit_code {
        EXIT_OK => Tone::Ok,
        EXIT_BUSINESS => Tone::Warn,
        _ => Tone::Danger,
    }
}

/// A clean exit is already told by the status and the tests; only failures earn the space.
pub fn is_clean_exit(exit_code: ExitCode) -> bool {
    exit_code == EXIT_OK
}

pub fn level_tone(level: ConsoleLevel) -> Tone {
    match level {
        ConsoleLevel::Log | ConsoleLevel::Info | ConsoleLevel::Debug => Tone::Neutral,
        ConsoleLevel::Warn => Tone::Warn,
        ConsoleLevel::Error => Tone::Danger,
    }
}

pub fn test_tone(status: TestStatus) -> Tone {
    match status {
        TestStatus::Passed => Tone::Ok,
        TestStatus::Failed => Tone::Danger,
        TestStatus::Skipped => Tone::Neutral,
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TestTotals {
    pub passed: usize,
    pub failed: usize,
    pub skipped: usize,
    pub total: usize,
}

pub const NO_TESTS: TestTotals = TestTotals {
    passed: 0,
    failed: 0,
    skipped: 0,
    total: 0,
};

/// One more result folded into a running count: re-scanning thousands of items on every
/// assertion would be quadratic in the length of the run.
pub fn add_test(totals: TestTotals, result: &TestResult) -> TestTotals {
    TestTotals {
        passed: totals.passed + usize::from(result.status == TestStatus::Passed),
        failed: totals.failed + usize::from(result.status == TestStatus::Failed),
        skipped: totals.skipped + usize::from(result.status == TestStatus::Skipped),
        total: totals.total + 1,
    }
}

pub fn test_totals(tests: &[TestResult]) -> TestTotals {
    tests.iter().fold(NO_TESTS, add_test)
}

const SET_COOKIE: &str = "set-cookie";
const COOKIE_SEPARATOR: char = ';';
const ATTRIBUTE_SEPARATOR: char = '=';
const HTTP_ONLY: &str = "httponly";
const SECURE: &str = "secure";
const DOMAIN: &str = "domain";
const PATH: &str = "path";
const EXPIRES: &str = "expires";
const MAX_AGE: &str = "max-age";
const SAME_SITE: &str = "samesite";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CookieRow {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub path: String,
    /// `Expires` verbatim, or the `Max-Age` seconds if that is all the server sent.
    pub expires: String,
    pub same_site: String,
    pub http_only: bool,
    pub secure: bool,
}

/// The response's own `Set-Cookie` headers rather than the jar: what this request was told is the
/// question asked when a login stopped working. Forgiving: a malformed cookie is dropped.
pub fn parse_set_cookie(headers: &HeaderPairs) -> Vec<CookieRow> {
    headers
        .iter()
        .filter(|(name, _)| name.to_lowercase() == SET_COOKIE)
        .filter_map(|(_, value)| parse_one_cookie(value))
        .collect()
}

fn parse_one_cookie(header: &str) -> Option<CookieRow> {
    let mut parts = header.split(COOKIE_SEPARATOR);
    let pair = parts.next()?;
    let (name, value) = pair.split_once(ATTRIBUTE_SEPARATOR)?;
    let mut row = CookieRow {
        name: js_trim(name).to_owned(),
        value: js_trim(value).to_owned(),
        ..CookieRow::default()
    };
    for attribute in parts {
        let (key, detail) = match attribute.split_once(ATTRIBUTE_SEPARATOR) {
            Some((key, detail)) => (key, js_trim(detail)),
            None => (attribute, ""),
        };
        match js_trim(key).to_lowercase().as_str() {
            HTTP_ONLY => row.http_only = true,
            SECURE => row.secure = true,
            DOMAIN => row.domain = detail.to_owned(),
            PATH => row.path = detail.to_owned(),
            EXPIRES => row.expires = detail.to_owned(),
            MAX_AGE if row.expires.is_empty() => row.expires = detail.to_owned(),
            SAME_SITE => row.same_site = detail.to_owned(),
            _ => {}
        }
    }
    Some(row)
}

/// A value with the addressing the console drawer merges on.
#[derive(Debug, Clone, PartialEq)]
pub struct Stamped<T> {
    pub run_id: String,
    pub node_id: String,
    pub seq: u64,
    pub value: T,
}

/// One line of the console drawer. Side requests and calls are interleaved with the logs so a
/// `pm.sendRequest` appears where it happened, and a main call divides the requests of a run.
#[derive(Debug, Clone, PartialEq)]
pub enum ConsoleRow {
    Line {
        seq: u64,
        run_id: String,
        node_id: String,
        line: ConsoleLine,
    },
    SideRequest {
        seq: u64,
        run_id: String,
        node_id: String,
        summary: SideRequestRecord,
    },
    Call {
        seq: u64,
        run_id: String,
        node_id: String,
        /// Key into the store's requests; the row reads the live item itself.
        item_key: String,
    },
}

impl ConsoleRow {
    pub fn seq(&self) -> u64 {
        match self {
            Self::Line { seq, .. } | Self::SideRequest { seq, .. } | Self::Call { seq, .. } => *seq,
        }
    }
}

/// Past every real `seq`, so an exhausted stream never wins a comparison.
const NO_SEQ: u64 = u64::MAX;

/// All three inputs are appended in `seq` order, so this is a three-finger merge rather than a
/// concat and sort: the drawer re-derives on every console event.
pub fn merge_console(
    lines: &[Stamped<ConsoleLine>],
    side_requests: &[Stamped<SideRequestRecord>],
    calls: &[Stamped<String>],
) -> Vec<ConsoleRow> {
    let mut rows = Vec::with_capacity(lines.len() + side_requests.len() + calls.len());
    let (mut left, mut middle, mut right) = (0, 0, 0);
    loop {
        let line = lines.get(left);
        let side = side_requests.get(middle);
        let call = calls.get(right);
        let line_seq = line.map_or(NO_SEQ, |each| each.seq);
        let side_seq = side.map_or(NO_SEQ, |each| each.seq);
        let call_seq = call.map_or(NO_SEQ, |each| each.seq);
        if let Some(line) = line.filter(|_| line_seq <= side_seq && line_seq <= call_seq) {
            rows.push(ConsoleRow::Line {
                seq: line.seq,
                run_id: line.run_id.clone(),
                node_id: line.node_id.clone(),
                line: line.value.clone(),
            });
            left += 1;
        } else if let Some(side) = side.filter(|_| side_seq <= call_seq) {
            rows.push(ConsoleRow::SideRequest {
                seq: side.seq,
                run_id: side.run_id.clone(),
                node_id: side.node_id.clone(),
                summary: side.value.clone(),
            });
            middle += 1;
        } else if let Some(call) = call {
            rows.push(ConsoleRow::Call {
                seq: call.seq,
                run_id: call.run_id.clone(),
                node_id: call.node_id.clone(),
                item_key: call.value.clone(),
            });
            right += 1;
        } else {
            break;
        }
    }
    rows
}

/// `http/invoke.ts` reports a response that never arrived as status zero.
const NO_RESPONSE_STATUS: u16 = 0;

/// A side request with no response shows the transport's message: `0` would read as a status.
pub fn side_request_status(summary: &SideRequestRecord) -> String {
    if summary.status_code == NO_RESPONSE_STATUS {
        summary.message.clone()
    } else {
        summary.status_code.to_string()
    }
}

const MS_IN_SECOND: f64 = 1000.0;
const SECONDS_IN_MINUTE: f64 = 60.0;
const DURATION_PRECISION: usize = 2;
const MINUTE_PRECISION: usize = 1;

/// What a duration that rounds to nothing reads as: `0ms` says it took no time at all.
const UNDER_A_MILLISECOND: &str = "<1ms";

/// `1234ms` is harder to read at a glance than `1.23s`.
pub fn format_duration(ms: f64) -> String {
    if ms < MS_IN_SECOND {
        let rounded = js_round(ms);
        if rounded == 0.0 {
            return UNDER_A_MILLISECOND.to_owned();
        }
        return format!("{}ms", js_number(rounded));
    }
    let seconds = ms / MS_IN_SECOND;
    if seconds < SECONDS_IN_MINUTE {
        return format!("{}s", to_fixed(seconds, DURATION_PRECISION));
    }
    format!("{}m", to_fixed(seconds / SECONDS_IN_MINUTE, MINUTE_PRECISION))
}

/// The whole exchange; a stream's head gets it from `stream-end` instead.
pub const DURATION_KEY: &str = "durationMs";
/// First byte sent to status line read, emitted only for a stream.
pub const HEADERS_KEY: &str = "headersMs";

pub fn duration_of(head: Option<&ResponseHead>) -> Option<f64> {
    head.and_then(|head| head.timings.get(DURATION_KEY))
}

pub fn headers_ms_of(head: Option<&ResponseHead>) -> Option<f64> {
    head.and_then(|head| head.timings.get(HEADERS_KEY))
}

/// How often the in-flight clock repaints: a reading rate, not a precision.
pub const ELAPSED_TICK_MS: u32 = 100;

/// A clock that has not started, for a request that has not been sent.
const NOT_STARTED: f64 = 0.0;

/// The wall time a request took, or `None` while it runs. Clamped at zero: the two readings can
/// straddle a clock adjustment.
pub fn waited_ms(started_at: f64, finished_at: Option<f64>) -> Option<f64> {
    finished_at.map(|finished_at| (finished_at - started_at).max(NOT_STARTED))
}

/// The same measurement while it is still running.
pub fn elapsed_ms(started_at: f64, now: f64) -> f64 {
    (now - started_at).max(NOT_STARTED)
}

/// The transport's own duration wherever there is one, so the header agrees with the Timeline,
/// the console and the CLI; wall time only when nothing was measured.
pub fn settled_ms(head: Option<&ResponseHead>, waited: Option<f64>) -> Option<f64> {
    duration_of(head).or(waited)
}

/// Lines of a body a console row shows before it defers to the response pane.
pub const CONSOLE_BODY_LINES: usize = 12;
/// And a character cap (UTF-16 units), because a minified JSON body is one enormous line.
pub const CONSOLE_BODY_CHARS: usize = 2000;
const NEWLINE: &str = "\n";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClampedBody {
    pub text: String,
    pub shown_lines: usize,
    pub total_lines: usize,
    pub clamped: bool,
}

/// As much of a body as a collapsed console row may grow to show. Two caps, because a line cap
/// alone lets a minified body through as one quarter-megabyte line.
///
/// The character cap counts UTF-16 units like the TypeScript; a surrogate pair straddling it is
/// dropped whole where the TypeScript would keep half of it.
pub fn clamp_body(text: &str) -> ClampedBody {
    if text.is_empty() {
        return ClampedBody {
            text: String::new(),
            shown_lines: 0,
            total_lines: 0,
            clamped: false,
        };
    }
    let total_lines = text.split(NEWLINE).count();
    let kept = text
        .split(NEWLINE)
        .take(CONSOLE_BODY_LINES)
        .collect::<Vec<_>>()
        .join(NEWLINE);
    let trimmed = utf16_prefix(&kept, CONSOLE_BODY_CHARS).to_owned();
    ClampedBody {
        shown_lines: trimmed.split(NEWLINE).count(),
        total_lines,
        clamped: utf16_len(&trimmed) < utf16_len(text),
        text: trimmed,
    }
}

/// The longest prefix of `text` no more than `units` UTF-16 code units long.
pub(crate) fn utf16_prefix(text: &str, units: usize) -> &str {
    let mut used = 0;
    for (at, character) in text.char_indices() {
        used += character.len_utf16();
        if used > units {
            return &text[..at];
        }
    }
    text
}

/// Characters were cut but no whole line was, so a line count would say nothing.
const SHOW_WHOLE_BODY: &str = "Show the whole body";

/// What the control under a clamped body says: what pressing it gets you.
pub fn show_all_label(clamped: &ClampedBody) -> String {
    if clamped.shown_lines >= clamped.total_lines {
        return SHOW_WHOLE_BODY.to_owned();
    }
    format!("Show all {} lines", locale_integer(clamped.total_lines))
}

/// A call row's status column; `None` when no response arrived, since `0` would read as a status.
pub fn call_status(head: Option<&ResponseHead>) -> Option<String> {
    head.map(|head| status_text(&head.status))
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::{ScriptLevel, ScriptOrigin, Timings};

    const RUN_ID: &str = "run-1";
    const PING_ID: &str = "postman/collections/payment/Ping.request.yaml";
    const SMALL_BODY: &str = r#"{"ok":true}"#;
    const JSON_TYPE: &str = "application/json";
    const CLICKED_AT: f64 = 1_700_000_000_000.0;
    const WAITED_MS: f64 = 420.0;
    const EXCHANGE_MS: f64 = 55.0;
    const NO_TIME: f64 = 0.0;
    const ASSERTION_COUNT: usize = 30;

    fn origin() -> ScriptOrigin {
        ScriptOrigin {
            level: ScriptLevel::Request,
            label: "request".to_owned(),
        }
    }

    fn log_line(text: &str) -> ConsoleLine {
        ConsoleLine {
            level: ConsoleLevel::Log,
            text: text.to_owned(),
            origin: origin(),
        }
    }

    fn stamped<T>(seq: u64, value: T) -> Stamped<T> {
        Stamped {
            run_id: RUN_ID.to_owned(),
            node_id: PING_ID.to_owned(),
            seq,
            value,
        }
    }

    fn side_request() -> SideRequestRecord {
        SideRequestRecord {
            method: "POST".to_owned(),
            url: "https://auth.example/token".to_owned(),
            status_code: 200,
            status_message: "OK".to_owned(),
            message: String::new(),
            ok: true,
            duration_ms: 12.0,
        }
    }

    fn label_of(row: &ConsoleRow) -> String {
        match row {
            ConsoleRow::Line { line, .. } => line.text.clone(),
            ConsoleRow::SideRequest { summary, .. } => summary.url.clone(),
            ConsoleRow::Call { item_key, .. } => item_key.clone(),
        }
    }

    fn head(status: Status, duration: f64) -> ResponseHead {
        ResponseHead {
            status,
            headers: Vec::new(),
            timings: Timings(vec![(DURATION_KEY.to_owned(), duration)]),
        }
    }

    fn numbered_lines(total: usize) -> String {
        (0..total)
            .map(|index| format!("line {index}"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn failed(stage: FailureStage, message: &str) -> ResponseFailure {
        ResponseFailure {
            stage,
            message: message.to_owned(),
            details: Vec::new(),
            trailers: Vec::new(),
            location: None,
            suggestion: None,
        }
    }

    fn name(status: &str) -> Status {
        Status::Name(status.to_owned())
    }

    /// The pure half of `givenTestEventsForOneRequest`: the last of thirty assertions fails.
    #[test]
    fn given_test_events_for_one_request_when_totalled_then_every_one_is_counted() {
        let results: Vec<TestResult> = (0..ASSERTION_COUNT)
            .map(|index| TestResult {
                name: format!("assertion {index}"),
                status: if index == ASSERTION_COUNT - 1 {
                    TestStatus::Failed
                } else {
                    TestStatus::Passed
                },
                error: None,
                origin: origin(),
            })
            .collect();
        let totals = test_totals(&results);
        assert_eq!(totals.total, ASSERTION_COUNT);
        assert_eq!(totals.failed, 1);
        assert_eq!(totals.passed, ASSERTION_COUNT - 1);
        assert_eq!(test_totals(&[]), NO_TESTS);
    }

    /// The merge half of the store test: seqs as the store stamps them in arrival order.
    #[test]
    fn given_console_and_side_requests_when_merged_then_arrival_order_is_recovered() {
        let lines = [stamped(0, log_line("before")), stamped(2, log_line("after"))];
        let sides = [stamped(1, side_request())];
        let rows = merge_console(&lines, &sides, &[]);
        let labels: Vec<String> = rows.iter().map(label_of).collect();
        assert_eq!(labels, ["before", "https://auth.example/token", "after"]);
        let seqs: Vec<u64> = rows.iter().map(ConsoleRow::seq).collect();
        let mut sorted = seqs.clone();
        sorted.sort_unstable();
        assert_eq!(seqs, sorted);
    }

    #[test]
    fn given_logs_and_calls_and_side_requests_when_merged_then_rows_are_in_seq_order() {
        let item_key = format!("{RUN_ID}|{PING_ID}|1");
        let lines = [
            stamped(0, log_line("pre-request")),
            stamped(3, log_line("post-response")),
        ];
        let sides = [stamped(2, side_request())];
        let calls = [stamped(1, item_key.clone())];
        let labels: Vec<String> = merge_console(&lines, &sides, &calls).iter().map(label_of).collect();
        assert_eq!(
            labels,
            [
                "pre-request".to_owned(),
                item_key,
                "https://auth.example/token".to_owned(),
                "post-response".to_owned()
            ]
        );
    }

    #[test]
    fn given_only_calls_when_merged_then_every_call_is_a_row() {
        let rows = merge_console(&[], &[], &[stamped(0, "key".to_owned())]);
        assert_eq!(rows.len(), 1);
        assert!(matches!(rows[0], ConsoleRow::Call { .. }));
    }

    #[test]
    fn given_two_streams_empty_when_merged_then_the_third_is_returned_whole() {
        let lines = [stamped(0, log_line("one")), stamped(1, log_line("two"))];
        let labels: Vec<String> = merge_console(&lines, &[], &[]).iter().map(label_of).collect();
        assert_eq!(labels, ["one", "two"]);
        assert_eq!(merge_console(&[], &[], &[]), Vec::new());
    }

    #[test]
    fn given_short_body_when_clamped_then_nothing_is_trimmed() {
        let clamped = clamp_body(SMALL_BODY);
        assert_eq!(clamped.text, SMALL_BODY);
        assert!(!clamped.clamped);
        assert_eq!(clamped.total_lines, 1);
        let empty = clamp_body("");
        assert_eq!(empty.total_lines, 0);
        assert!(!empty.clamped);
    }

    #[test]
    fn given_many_lines_when_clamped_then_the_line_cap_applies() {
        let total = CONSOLE_BODY_LINES * 4;
        let clamped = clamp_body(&numbered_lines(total));
        assert_eq!(clamped.shown_lines, CONSOLE_BODY_LINES);
        assert_eq!(clamped.total_lines, total);
        assert!(clamped.clamped);
    }

    #[test]
    fn given_one_long_line_when_clamped_then_the_character_cap_applies() {
        let clamped = clamp_body(&"x".repeat(CONSOLE_BODY_CHARS * 4));
        assert_eq!(clamped.text.len(), CONSOLE_BODY_CHARS);
        assert_eq!(clamped.total_lines, 1);
        assert_eq!(clamped.shown_lines, 1);
        assert!(clamped.clamped);
    }

    #[test]
    fn given_astral_text_when_clamped_then_the_cap_counts_utf16_units() {
        let clamped = clamp_body(&"😀".repeat(CONSOLE_BODY_CHARS));
        assert_eq!(utf16_len(&clamped.text), CONSOLE_BODY_CHARS);
        assert!(clamped.clamped);
    }

    #[test]
    fn given_a_clamped_body_when_labelled_then_the_control_names_what_it_shows() {
        let total = CONSOLE_BODY_LINES + 5;
        assert_eq!(
            show_all_label(&clamp_body(&numbered_lines(total))),
            format!("Show all {total} lines")
        );
        assert_eq!(
            show_all_label(&clamp_body(&"x".repeat(CONSOLE_BODY_CHARS * 4))),
            "Show the whole body"
        );
        let thousands = clamp_body(&numbered_lines(1234));
        assert_eq!(show_all_label(&thousands), "Show all 1,234 lines");
    }

    #[test]
    fn given_no_response_when_call_status_then_null_is_returned() {
        assert_eq!(call_status(None), None);
        assert_eq!(call_status(Some(&head(Status::Code(200), 1.0))).as_deref(), Some("200"));
        assert_eq!(call_status(Some(&head(name("OK"), 1.0))).as_deref(), Some("OK"));
    }

    #[test]
    fn given_known_grpc_status_when_failure_copy_then_title_and_hint_are_returned() {
        assert_eq!(
            failure_copy(&failed(FailureStage::Transport, ""), Some(&name("NOT_FOUND"))),
            FailureCopy {
                title: "Could not find the entity",
                hint: "The server looked and found nothing. Check the identifiers in the message you sent.",
            }
        );
    }

    #[test]
    fn given_unknown_status_name_when_failure_copy_then_the_generic_failure_is_returned() {
        assert_eq!(
            failure_copy(&failed(FailureStage::Transport, ""), Some(&name("SOMETHING_NEW"))).title,
            "The call failed"
        );
        assert_eq!(
            failure_copy(&failed(FailureStage::Transport, ""), Some(&Status::Code(500))).title,
            "The call failed"
        );
    }

    #[test]
    fn given_a_sql_error_status_when_failure_copy_then_it_says_the_statement_was_refused() {
        assert_eq!(
            failure_copy(
                &failed(FailureStage::Transport, ""),
                Some(&Status::Name(SQL_ERROR.to_owned()))
            )
            .title,
            "The statement was refused"
        );
    }

    #[test]
    fn given_no_status_when_failure_copy_then_the_no_response_copy_is_returned() {
        assert_eq!(
            failure_copy(&failed(FailureStage::Transport, ""), None).title,
            "No response arrived"
        );
    }

    #[test]
    fn given_build_stage_when_failure_copy_then_it_does_not_claim_a_response_was_awaited() {
        assert_eq!(
            failure_copy(&failed(FailureStage::Build, "variable {{x}} is not defined"), None).title,
            "The request could not be built"
        );
    }

    #[test]
    fn given_build_failures_about_the_proto_or_method_when_read_then_each_names_its_part() {
        let proto = [
            "failed to load /ws/echo.proto: no such type",
            "failed to load embedded methodDescriptor: truncated",
            "no usable schema for test.echo.EchoService.Ping",
            "methodDescriptor decoded to zero bytes",
        ];
        let method = [
            "cannot parse methodPath \"Ping\"",
            "service \"test.Echo\" not found in the loaded schema",
            "method \"Pong\" not found on test.echo.EchoService",
        ];
        for message in proto {
            assert_eq!(build_part(message), Some(BuildPart::Proto), "{message}");
            assert_eq!(failure_copy(&failed(FailureStage::Build, message), None), PROTO_FAILURE);
        }
        for message in method {
            assert_eq!(build_part(message), Some(BuildPart::Method), "{message}");
            assert_eq!(
                failure_copy(&failed(FailureStage::Build, message), None),
                METHOD_FAILURE
            );
        }
        assert_eq!(build_part("request file is not valid YAML"), None);
    }

    #[test]
    fn given_a_failure_that_names_yaml_keys_when_shown_then_it_reads_the_editors_labels() {
        assert_eq!(
            failure_text("request has no schema.location"),
            "request has no Proto file"
        );
        assert_eq!(
            failure_text("and the request has no methodDescriptor to fall back to"),
            "and the request has no embedded descriptor to fall back to"
        );
        assert_eq!(
            failure_text("cannot parse methodPath \"Ping\""),
            "cannot parse Method path \"Ping\""
        );
    }

    #[test]
    fn given_a_run_that_fell_back_to_the_descriptor_when_headlined_then_it_names_the_proto_it_skipped() {
        let fallback = "using the descriptor embedded in the request; it may be stale or partial".to_owned();
        let missing = vec!["schema file not found: /ws/echo.proto".to_owned(), fallback.clone()];
        assert_eq!(
            warning_headline(&missing).as_deref(),
            Some("Ran from the embedded descriptor. /ws/echo.proto is not on disk")
        );
        let unloaded = vec![
            "could not load /ws/echo.proto, falling back to the embedded descriptor".to_owned(),
            "  no such type: Foo".to_owned(),
            fallback.clone(),
        ];
        assert_eq!(
            warning_headline(&unloaded).as_deref(),
            Some("Ran from the embedded descriptor. /ws/echo.proto did not load")
        );
        assert_eq!(
            warning_headline(&[fallback]).as_deref(),
            Some("Ran from the embedded descriptor; it may be stale or partial")
        );
    }

    #[test]
    fn given_other_warnings_when_headlined_then_they_are_counted_and_none_is_silent() {
        assert_eq!(warning_headline(&[]), None);
        assert_eq!(
            warning_headline(&["auth inherited from Payments".to_owned()]).as_deref(),
            Some("The run raised a warning")
        );
        assert_eq!(
            warning_headline(&["a".to_owned(), "b".to_owned()]).as_deref(),
            Some("The run raised 2 warnings")
        );
    }

    #[test]
    fn given_an_unreachable_call_with_an_empty_resolution_note_when_shown_then_the_label_is_dropped() {
        let recorded = "14 UNAVAILABLE: No connection established. Last error: connect ECONNREFUSED 127.0.0.1:1 (2026-01-01T00:00:00.000Z). Resolution note: ";
        assert_eq!(
            failure_text(recorded),
            "14 UNAVAILABLE: No connection established. Last error: connect ECONNREFUSED 127.0.0.1:1 (2026-01-01T00:00:00.000Z)."
        );
        let noted = "14 UNAVAILABLE: refused. Resolution note: check the port";
        assert_eq!(failure_text(noted), noted);
    }

    #[test]
    fn given_set_cookie_headers_when_parsed_then_attributes_are_split_out() {
        let headers: HeaderPairs = [
            (
                "Set-Cookie",
                "session=abc123; Path=/; HttpOnly; SameSite=Lax; Domain=example.com",
            ),
            ("Content-Type", JSON_TYPE),
            ("set-cookie", "flag=1; Max-Age=600; Secure"),
            ("Set-Cookie", "malformed"),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
        let cookies = parse_set_cookie(&headers);
        assert_eq!(cookies.len(), 2);
        let session = &cookies[0];
        assert_eq!(session.name, "session");
        assert_eq!(session.value, "abc123");
        assert_eq!(session.path, "/");
        assert_eq!(session.domain, "example.com");
        assert_eq!(session.same_site, "Lax");
        assert!(session.http_only);
        assert!(!session.secure);
        let flag = &cookies[1];
        assert_eq!(flag.name, "flag");
        assert_eq!(flag.expires, "600");
        assert!(flag.secure);
        assert!(!flag.http_only);
    }

    #[test]
    fn given_either_protocols_status_when_toned_then_success_and_failure_are_distinguished() {
        assert_eq!(status_tone(&name("OK")), Tone::Ok);
        assert_eq!(status_tone(&name("DEADLINE_EXCEEDED")), Tone::Danger);
        assert_eq!(status_tone(&Status::Code(200)), Tone::Ok);
        assert_eq!(status_tone(&Status::Code(404)), Tone::Warn);
        assert_eq!(status_tone(&Status::Code(503)), Tone::Danger);
        assert_eq!(status_tone(&Status::Code(302)), Tone::Neutral);
    }

    #[test]
    fn given_the_same_failure_over_either_transport_when_toned_then_both_read_the_same() {
        assert_eq!(status_tone(&name("NOT_FOUND")), status_tone(&Status::Code(404)));
        assert_eq!(status_tone(&name("UNAUTHENTICATED")), status_tone(&Status::Code(401)));
        assert_eq!(status_tone(&name("UNAVAILABLE")), status_tone(&Status::Code(503)));
        assert_eq!(status_tone(&name("INTERNAL")), status_tone(&Status::Code(500)));
    }

    #[test]
    fn given_a_status_name_this_build_does_not_know_when_toned_then_it_is_not_excused() {
        assert_eq!(status_tone(&name("SOMETHING_NEW")), Tone::Danger);
    }

    #[test]
    fn given_clean_exit_when_summarised_then_the_outcome_is_left_out_and_every_failure_is_named() {
        assert!(is_clean_exit(EXIT_OK));
        for exit_code in [EXIT_CLI, EXIT_TRANSPORT, EXIT_BUSINESS, EXIT_TEST] {
            assert!(!is_clean_exit(exit_code));
            assert_ne!(exit_label(exit_code), exit_label(EXIT_OK));
        }
        assert_eq!(exit_tone(EXIT_BUSINESS), Tone::Warn);
        assert_eq!(exit_tone(EXIT_TRANSPORT), Tone::Danger);
    }

    #[test]
    fn given_a_transport_duration_when_settled_then_the_header_shows_it_rather_than_the_wait() {
        let head = head(Status::Code(200), EXCHANGE_MS);
        assert_eq!(settled_ms(Some(&head), Some(WAITED_MS)), Some(EXCHANGE_MS));
        assert_eq!(settled_ms(Some(&head), None), Some(EXCHANGE_MS));
    }

    #[test]
    fn given_no_head_at_all_when_settled_then_the_wait_is_shown_rather_than_nothing() {
        assert_eq!(settled_ms(None, Some(WAITED_MS)), Some(WAITED_MS));
        assert_eq!(settled_ms(None, None), None);
    }

    #[test]
    fn given_a_clock_that_went_backwards_when_measured_then_no_reading_is_negative() {
        assert_eq!(waited_ms(CLICKED_AT, Some(CLICKED_AT - WAITED_MS)), Some(NO_TIME));
        assert_eq!(elapsed_ms(CLICKED_AT, CLICKED_AT - WAITED_MS), NO_TIME);
        assert_eq!(waited_ms(CLICKED_AT, None), None);
        assert_eq!(elapsed_ms(CLICKED_AT, CLICKED_AT + WAITED_MS), WAITED_MS);
    }

    #[test]
    fn given_durations_when_formatted_then_they_read_as_the_typescript_prints_them() {
        assert_eq!(format_duration(0.0), "<1ms");
        assert_eq!(format_duration(0.4), "<1ms");
        assert_eq!(format_duration(0.5), "1ms");
        assert_eq!(format_duration(55.4), "55ms");
        assert_eq!(format_duration(999.5), "1000ms");
        assert_eq!(format_duration(1234.0), "1.23s");
        assert_eq!(format_duration(1235.0), "1.24s");
        assert_eq!(format_duration(90_000.0), "1.5m");
    }

    #[test]
    fn given_tones_when_classed_then_the_tailwind_literals_are_exact() {
        assert_eq!(tone_class(Tone::Neutral), "text-ink-dim");
        assert_eq!(tone_tag_class(Tone::Neutral), "bg-control text-ink-dim");
        assert_eq!(tone_tag_class(Tone::Danger), "bg-danger/10 text-danger");
        assert_eq!(level_tone(ConsoleLevel::Error), Tone::Danger);
        assert_eq!(test_tone(TestStatus::Skipped), Tone::Neutral);
    }

    #[test]
    fn given_a_side_request_with_no_response_when_shown_then_its_message_replaces_the_code() {
        let mut summary = side_request();
        assert_eq!(side_request_status(&summary), "200");
        summary.status_code = 0;
        summary.message = "ECONNREFUSED".to_owned();
        assert_eq!(side_request_status(&summary), "ECONNREFUSED");
    }
}
