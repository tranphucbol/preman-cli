//! `preman mock`: the workspace's saved examples as mock routes (record 122). `preman mock`
//! listens and prints one line per call until interrupted; `preman mock routes` prints what
//! would answer, and the conflicts, without opening a socket.

use std::net::IpAddr;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use preman_api::flow_file::iso_from_ms;
use preman_api::mock::{ExampleAnswer, ExampleCall, load_mock_routes, save_example};
use preman_api::selection::EnvironmentChoice;
use preman_api::watch::{DEFAULT_DEBOUNCE, watch_workspace};
use preman_errors::{Exit, PremanError};
use preman_http::invoke::NO_RESPONSE_STATUS;
use preman_mock::{
    AnswerKind, CAPTURE_BODY_LIMIT, CaptureSink, CapturedCall, Conflict, DEFAULT_HOST,
    DynamicValues, MOCK_DRAIN_MS, MockConfig, MockServer, RouteTable, ScriptAnswer, ScriptEnd,
    Stopped, UnmatchedAnswer, routes_document,
};
use preman_runner::RunOutcome;
use preman_runner::SharedFaker;
use preman_runner::events::flatten_headers;
use preman_workspace::paths::REQUEST_SUFFIX;
use serde_json::Value;

use crate::args::Parsed;
use crate::cli::{environment_choice, err, out, selector};
use crate::color::{bold, cyan, dim, green, red, yellow};
use crate::history::MockRecording;
use crate::render::to_json;
use crate::text::{pad_end, utf16_len};

mod calls;
mod code;

const ROUTES_COMMAND: &str = "routes";
const CALLS_COMMAND: &str = "calls";
/// Wide enough for `DELETE` and `OPTIONS`, so paths line up across methods.
const METHOD_COLUMN: usize = 7;
const PORT_AUTO: &str = "auto";
const LOCALHOST: &str = "localhost";
const JSON_TYPE: &str = "application/json";
const TEXT_TYPE: &str = "text/plain; charset=utf-8";
/// The unmatched status when only `--unmatched-body` is given.
const UNMATCHED_STATUS: u16 = 404;
const STATUSES: std::ops::RangeInclusive<u16> = 100..=999;
const CLIENT_ERROR: u16 = 400;
const SERVER_ERROR: u16 = 500;
const MISDIRECTED: u16 = 421;
const FORBIDDEN: u16 = 403;
/// `HH:MM:SS` of an ISO time.
const CLOCK: std::ops::Range<usize> = 11..19;

/// `preman mock --help`. Kept apart from the global help, whose text is recorded.
pub fn help() -> String {
    "preman mock — answer calls with the workspace's saved examples
(postman/collections/**/.resources/<Request>.resources/examples/*.example.yaml)

Usage
  preman mock [<request or folder>] [options]          listen until Ctrl-C, one line per call
  preman mock routes [<request or folder>] [options]   what would answer each call, and the
                                                       calls two requests would both answer
  preman mock calls [options]                          the calls the mock received here, kept
                                                       in the app's history
  preman mock calls <id> [--as-command]                one kept call whole, or as curl
  preman mock list                                     Postman's code mocks (postman/mocks/)
  preman mock <mock> [options]                         run a code mock until Ctrl-C
  preman mock endpoints <mock>                         a code mock's // @endpoint comments
  preman mock state <mock> [--session <name>]          the pm.state values a code mock kept
  preman mock state <mock> delete <key> [--session <name>]
                                                       forget one value (session: shared)
  preman mock state <mock> clear [--session <name>]    forget a session's values, or all

Options
  -e, --env <name>         environment the example URLs resolve {{variables}} from
                           (auto-selected if only one exists)
  --port <n|auto>          port to listen on (default: auto, the OS picks a free one)
  --host <address>         address to listen on (default: 127.0.0.1); any other is reachable
                           from the network
  --delay <ms>             wait this long before every answer
  --unmatched <status>     answer calls no example matches with this status instead of 404
  --unmatched-body <file>  ... and with this file as the body
  --follow                 with calls, keep printing calls as they are kept
  --limit <n>              with calls, the newest n (default: 50)
  --as-command             with calls <id>, the curl command that sends the call again
  --scenario <name>        with a code mock, the scenario calls without x-mock-scenario get
                           (default: the manifest's default)
  --seed <n>               with a code mock, the seed its chaos conditions roll with
  --session <name>         with state, one pm.state session (shared, or an x-mock-session)
  --json                   one JSON object per call (NDJSON); with routes, the table as JSON

A route is an example's method, path and query. An unresolved {{variable}} and a :name segment
match any one segment; the origin is dropped. Two requests with examples on the same route are a
conflict: the mock answers such a call 500 and lists both instead of picking one. A call no
example matches is answered 404, naming the routes it nearly hit. Every answer says whose it is in
x-preman-mock; an example's answer names its file in x-preman-mock-route. x-mock-response-name
and x-mock-response-code pick an example, as in Postman; x-mock-match-request-body: true and
x-mock-match-request-headers: <names> pick the example whose saved request has the same body or
those headers. x-preman-mock-delay: <ms> holds that one answer (at most 60000 ms).

An example's body and header values are templates: {{name}} is the segment a {{name}} or :name
route segment matched, {{$body 'path' 'default'}}, {{$queryParams 'name'}}, {{$headers 'name'}}
and {{$pathSegments 'n'}} read the call, and {{$randomUUID}} and the other dynamic variables are
new on every answer. A token preman does not know is left as written.

preman run <request> --save-example <name> keeps the response it got as a new example of that
request, beside it; the request file is not touched, and a name in use is refused.

Routes reload when a request or example file changes. Ctrl-C stops accepting and lets the calls
in flight finish; a second Ctrl-C quits at once.

Every call is kept in the app's history, the newest 1000 per workspace (PREMAN_HISTORY=off keeps
them only while the mock runs). A test reads them from the running mock itself:
  GET    /__preman/calls?path=/hooks/*&method=POST&since=<id>&wait=<ms>
                           the calls received, oldest first; with wait, held until one matches
  DELETE /__preman/calls   forget them (the history keeps its copy)
  GET    /__preman/routes  the route table, as mock routes --json prints it
/__preman/ answers only this machine.

HTTP/1.1 only: a gRPC client cannot call the mock.

A code mock is Postman 12's: postman/mocks/<name>/config.yaml and one script per scenario. A
<mock> is its slug, its folder's name or its manifest's name. Its script may require http, url,
querystring, events, buffer, util, path, timers, crypto and assert (also as node:<name>), and
ajv, atob, btoa, chai, cheerio, crypto-js, csv-parse/lib/sync, lodash, moment, tv4, uuid and
xml2js; one that requires anything else needs Node, and preman lint says where.

A code mock listens on its manifest's port, else the first free one from 4500; --port overrides
it. x-mock-scenario: <name> picks a scenario for one call; a name the mock does not have gets the
default, and the answer says so in x-preman-mock-unknown-scenario. A scenario's latency,
rate_limit, chaos and error conditions run before its handler, as in Postman. pm.state is kept in
the app's history beside the calls, per workspace, mock and session, so a mock starts where it
stopped, in the app or here (PREMAN_HISTORY=off keeps it only while the mock runs); it is never
in the workspace's files and never shared with Postman. A mock reads it as it starts: a value
changed here while the app runs the mock is seen at its next start. With enableSession: true,
x-mock-session: <name> gives a caller its own copy.

Calls into one code mock run one at a time, unlike in Postman's Node: a handler that waits on a
timer holds the next call until it answers. Saving a file in the mock's folder reloads it; a file
that does not load keeps the running one.

Exit codes
  0 stopped with Ctrl-C, or routes printed (conflicts included)
  1 a bad selector, example file, environment or option, or a call that is not kept
  2 the port is in use, or the address is not available"
        .to_string()
}

/// `preman run <request> --save-example <name>`: the response the one HTTP request got, kept as
/// a new example of it. Printed to stderr, so a `--json` report on stdout stays one document.
pub fn save_response_example(
    dir: &str,
    name: &str,
    group: bool,
    outcome: Option<&RunOutcome>,
) -> Result<(), PremanError> {
    let one_request = || {
        PremanError::new("--save-example keeps the response of one HTTP request")
            .with_exit_code(Exit::Cli)
            .with_details(["name a request, not a folder or a collection, and not a gRPC one"])
    };
    let Some(RunOutcome::Http(http)) = outcome.filter(|_| !group) else {
        return Err(one_request());
    };
    let invoke = &http.invoke;
    if invoke.status_code == NO_RESPONSE_STATUS {
        return Err(PremanError::new(format!(
            "{} got no response, so there is no example to save",
            http.report.entry.path
        ))
        .with_exit_code(Exit::Cli)
        .with_details([invoke.message.clone()]));
    }
    let answer = ExampleAnswer {
        status: invoke.status_code,
        status_text: Some(invoke.status_message.clone()),
        headers: flatten_headers(&invoke.headers),
        body: Some(invoke.body.clone()),
    };
    let saved = save_example(
        dir,
        &http.report.entry.file,
        name,
        ExampleCall::Sent,
        &answer,
    )?;
    err(&format!(
        "{} {} {}\n",
        green("saved example"),
        bold(&saved.example.name),
        dim(&saved.example.file)
    ));
    Ok(())
}

pub fn command(
    values: &Parsed,
    dir: &str,
    rest: &[String],
    json: bool,
) -> Result<Exit, PremanError> {
    match rest.split_first() {
        Some((sub, rest)) if sub == ROUTES_COMMAND => routes(values, dir, rest, json),
        Some((sub, rest)) if sub == CALLS_COMMAND => calls::command(values, dir, rest, json),
        Some((sub, [])) if sub == code::LIST_COMMAND => code::list(dir, json),
        Some((sub, rest)) if sub == code::ENDPOINTS_COMMAND => code::endpoints(dir, rest, json),
        Some((sub, rest)) if sub == code::STATE_COMMAND => code::state(values, dir, rest, json),
        _ => serve(values, dir, rest, json),
    }
}

/// What the routes are built from, kept to build them again on a reload.
#[derive(Clone)]
struct Selection {
    dir: String,
    selector: Option<String>,
    environment: EnvironmentChoice,
}

struct Loaded {
    root: String,
    table: RouteTable,
    conflicts: Vec<Conflict>,
}

impl Selection {
    fn new(values: &Parsed, dir: &str, rest: &[String]) -> Self {
        Selection {
            dir: dir.to_string(),
            selector: selector(rest),
            environment: environment_choice(values),
        }
    }

    fn load(&self) -> Result<Loaded, PremanError> {
        let loaded = load_mock_routes(&self.dir, self.selector.as_deref(), &self.environment)?;
        Ok(Loaded {
            root: loaded.root,
            table: loaded.table,
            conflicts: loaded.conflicts,
        })
    }
}

fn routes(values: &Parsed, dir: &str, rest: &[String], json: bool) -> Result<Exit, PremanError> {
    let loaded = Selection::new(values, dir, rest).load()?;
    out(&format!(
        "{}\n",
        render_routes(&loaded.root, &loaded.table, &loaded.conflicts, json)
    ));
    Ok(Exit::Ok)
}

fn serve(values: &Parsed, dir: &str, rest: &[String], json: bool) -> Result<Exit, PremanError> {
    let selection = Selection::new(values, dir, rest);
    if let Some(name) = &selection.selector
        && let Some(mock) = code::named(dir, name)?
    {
        if selection.load().is_ok() {
            return Err(PremanError::new(format!(
                "\"{name}\" names both a code mock and requests"
            ))
            .with_exit_code(Exit::Cli)
            .with_details([
                "candidates:".to_string(),
                format!("  code mock {}", mock.mock.folder),
                format!("  requests matching \"{name}\""),
                "rename one of them to tell them apart".to_string(),
            ]));
        }
        return code::serve(values, dir, mock, json);
    }
    for flag in code::CODE_ONLY {
        if values.string(flag).is_some() {
            return Err(PremanError::new(format!(
                "--{flag} is for a code mock: preman mock <mock> --{flag} <value>"
            ))
            .with_exit_code(Exit::Cli)
            .with_details(["preman mock list names the code mocks"]));
        }
    }
    let config = mock_config(values)?;
    let loaded = selection.load()?;
    for line in table_notes(&loaded) {
        err(&format!("{line}\n"));
    }
    let summary = summary(&loaded);
    let routes = Arc::new(RwLock::new(Arc::new(loaded.table)));
    let recording = MockRecording::open(&loaded.root, values.flag("verbose")).map(Arc::new);
    let mock = MockServer::start(
        config.clone(),
        Arc::clone(&routes),
        Arc::new(Printer {
            json,
            recording: recording.clone(),
        }),
    )?;
    // Watching before the start line, so an edit made as soon as the mock says it listens is seen.
    let _watch = watch_workspace(
        &loaded.root,
        &[],
        DEFAULT_DEBOUNCE,
        move |_| reload(&selection, &routes),
        |degraded| err(&format!("{}\n", yellow(&format!("warn: {degraded}")))),
    );
    let reachable = if config.host.is_loopback() {
        String::new()
    } else {
        ", reachable from the network".to_string()
    };
    err(&format!(
        "listening on http://{} ({summary}){reachable}\n",
        mock.address()
    ));
    let exit = until_interrupted(move |drain| mock.stop(drain));
    if let Some(recording) = recording {
        recording.finish();
    }
    exit
}

/// A reload that fails keeps the table the mock already serves.
fn reload(selection: &Selection, routes: &RwLock<Arc<RouteTable>>) {
    match selection.load() {
        Ok(loaded) => {
            let summary = summary(&loaded);
            for line in table_notes(&loaded) {
                err(&format!("{line}\n"));
            }
            match routes.write() {
                Ok(mut current) => *current = Arc::new(loaded.table),
                Err(poisoned) => *poisoned.into_inner() = Arc::new(loaded.table),
            }
            err(&format!(
                "{}\n",
                dim(&format!("routes reloaded ({summary})"))
            ));
        }
        Err(error) => {
            err(&format!(
                "{}\n",
                red(&format!("routes not reloaded: {}", error.message))
            ));
            for detail in &error.details {
                err(&format!("  {detail}\n"));
            }
        }
    }
}

/// The first Ctrl-C stops accepting and drains; a second one quits without waiting.
fn until_interrupted(stop: impl FnOnce(Duration) -> Stopped) -> Result<Exit, PremanError> {
    let signals = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| PremanError::new(e.to_string()))?;
    signals
        .block_on(tokio::signal::ctrl_c())
        .map_err(|e| PremanError::new(format!("cannot wait for Ctrl-C: {e}")))?;
    err(&format!(
        "{}\n",
        dim("stopping; Ctrl-C again to quit at once")
    ));
    std::thread::spawn(move || {
        let _ = signals.block_on(tokio::signal::ctrl_c());
        std::process::exit(0);
    });
    let stopped = stop(Duration::from_millis(MOCK_DRAIN_MS));
    if stopped.dropped_captures > 0 {
        err(&format!(
            "{}\n",
            yellow(&format!(
                "warn: {} answered calls were not printed; the output fell behind",
                stopped.dropped_captures
            ))
        ));
    }
    Ok(Exit::Ok)
}

/// Keeps each call in the history, then prints it.
struct Printer {
    json: bool,
    recording: Option<Arc<MockRecording>>,
}

impl CaptureSink for Printer {
    fn captured(&self, call: CapturedCall) {
        if let Some(recording) = &self.recording {
            recording.keep(&call);
        }
        out(&format!("{}\n", call_line(&call, self.json)));
    }
}

fn call_line(call: &CapturedCall, json: bool) -> String {
    if json {
        return serde_json::to_string(call).unwrap_or_default();
    }
    let answered = answered(call);
    let mut line = format!(
        "{}  {}{}  {}  {}",
        dim(&clock(call.at)),
        cyan(&pad_end(&call.method, METHOD_COLUMN)),
        target(&call.path, &call.query),
        status(call.status),
        answered_by(&answered, call.status)
    );
    if let AnswerKind::Script(told) = &call.answer {
        for note in &told.notes {
            line.push('\n');
            line.push_str(&code::note_line(note));
        }
        if told.notes_dropped > 0 {
            line.push('\n');
            line.push_str(&dim(&format!(
                "          {} more lines not kept",
                told.notes_dropped
            )));
        }
    }
    line
}

/// `HH:MM:SS`, UTC as `flow list` prints it.
fn clock(at: u64) -> String {
    let iso = iso_from_ms(at);
    iso.get(CLOCK).unwrap_or(&iso).to_string()
}

fn target(path: &str, query: &str) -> String {
    if query.is_empty() {
        path.to_string()
    } else {
        format!("{path}?{query}")
    }
}

fn status(code: u16) -> String {
    let text = code.to_string();
    if code >= SERVER_ERROR {
        red(&text)
    } else if code >= CLIENT_ERROR {
        yellow(&text)
    } else {
        green(&text)
    }
}

/// Who answered a call, from a live capture or a kept row alike.
enum Answered<'a> {
    Example {
        request_file: &'a str,
        name: &'a str,
    },
    Ambiguous(Vec<&'a str>),
    NoMatch,
    Unmatched,
    Refused,
    Preflight,
    Script(&'a ScriptAnswer),
}

fn answered(call: &CapturedCall) -> Answered<'_> {
    match &call.answer {
        AnswerKind::Example {
            request_file, name, ..
        } => Answered::Example { request_file, name },
        AnswerKind::Ambiguous { candidates } => Answered::Ambiguous(
            candidates
                .iter()
                .map(|candidate| candidate.request.as_str())
                .collect(),
        ),
        AnswerKind::NoMatch => Answered::NoMatch,
        AnswerKind::Unmatched => Answered::Unmatched,
        AnswerKind::Refused => Answered::Refused,
        AnswerKind::Preflight => Answered::Preflight,
        AnswerKind::Script(told) => Answered::Script(told),
    }
}

fn answered_by(answered: &Answered<'_>, status: u16) -> String {
    match answered {
        Answered::Example { request_file, name } => {
            let file = request_file.rsplit('/').next().unwrap_or(request_file);
            let request = file.strip_suffix(REQUEST_SUFFIX).unwrap_or(file);
            format!("{request} › {name}")
        }
        Answered::Ambiguous(requests) if requests.is_empty() => red("ambiguous"),
        Answered::Ambiguous(requests) => red(&format!("ambiguous: {}", requests.join(", "))),
        Answered::NoMatch => yellow("no route"),
        Answered::Unmatched => "unmatched answer".to_string(),
        Answered::Refused if status == MISDIRECTED => red("refused: foreign host"),
        Answered::Refused if status == FORBIDDEN => red("refused: not from this machine"),
        Answered::Refused => red("refused: body too large"),
        Answered::Preflight => dim("preflight"),
        Answered::Script(told) => script_by(told),
    }
}

/// `cart-api › flaky, error 503`: the mock, its scenario, and what answered in the handler's place.
fn script_by(told: &ScriptAnswer) -> String {
    let mut by = format!("{} › {}", told.mock, told.scenario);
    if let Some(asked) = &told.unknown_scenario {
        by.push_str(&yellow(&format!(" (no scenario \"{asked}\")")));
    }
    let Some(end) = &told.end else {
        return by;
    };
    let (what, failed) = match end {
        ScriptEnd::Injected { condition, status } => (format!("{condition} {status}"), false),
        ScriptEnd::RateLimited {
            requests_per_minute,
        } => (format!("rate limit {requests_per_minute}/min"), false),
        ScriptEnd::HandlerError { message, .. } => (format!("handler error: {message}"), true),
        ScriptEnd::NoAnswer => ("the handler did not answer".to_string(), true),
        ScriptEnd::TimedOut { ms } => (format!("the handler did not answer in {ms}ms"), true),
        ScriptEnd::Interrupted { ms } => (format!("the script ran past {ms}ms"), true),
        ScriptEnd::OutOfMemory => ("the script ran out of memory".to_string(), true),
        ScriptEnd::LoadFailed { message } => (format!("not loaded: {message}"), true),
    };
    let what = if failed { red(&what) } else { what };
    format!("{by}, {what}")
}

fn summary(loaded: &Loaded) -> String {
    format!(
        "{}, {}",
        counted(loaded.table.routes.len(), "route"),
        counted(loaded.conflicts.len(), "conflict")
    )
}

fn counted(count: usize, noun: &str) -> String {
    if count == 1 {
        format!("1 {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

/// What a listener's user should know of its table before the first call: examples it skipped and
/// the routes that will answer `500`.
fn table_notes(loaded: &Loaded) -> Vec<String> {
    let table = &loaded.table;
    let skipped = table.warnings.iter().map(|warning| {
        format!(
            "{}  {}  {}",
            yellow("skipped"),
            warning.message,
            dim(&warning.file)
        )
    });
    let tied = loaded.conflicts.iter().map(|conflict| {
        let requests: Vec<&str> = conflict
            .routes
            .iter()
            .map(|id| table.route(*id).request.as_str())
            .collect();
        format!(
            "{}  {} {}  {}",
            red("conflict"),
            conflict.method,
            conflict.path,
            requests.join(", ")
        )
    });
    skipped.chain(tied).collect()
}

fn mock_config(values: &Parsed) -> Result<MockConfig, PremanError> {
    let port = match values.string("port") {
        None | Some(PORT_AUTO) => None,
        Some(raw) => Some(
            raw.parse::<u16>()
                .ok()
                .filter(|port| *port > 0)
                .ok_or_else(|| {
                    invalid("--port", raw, "expected a port from 1 to 65535, or auto")
                })?,
        ),
    };
    let host = match values.string("host") {
        None => DEFAULT_HOST,
        Some(raw) if raw.eq_ignore_ascii_case(LOCALHOST) => DEFAULT_HOST,
        Some(raw) => raw
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<IpAddr>()
            .map_err(|_| {
                invalid(
                    "--host",
                    raw,
                    "expected an IP address, such as 127.0.0.1 or 0.0.0.0",
                )
            })?,
    };
    let delay = match values.string("delay") {
        None => Duration::ZERO,
        Some(raw) => Duration::from_millis(
            raw.parse::<u64>()
                .map_err(|_| invalid("--delay", raw, "expected milliseconds, such as 500"))?,
        ),
    };
    Ok(MockConfig {
        host,
        port,
        delay,
        unmatched: unmatched_answer(values.string("unmatched"), values.string("unmatched-body"))?,
        body_limit: CAPTURE_BODY_LIMIT,
        dynamic: DynamicValues::from_source(SharedFaker),
    })
}

fn unmatched_answer(
    status: Option<&str>,
    body_file: Option<&str>,
) -> Result<UnmatchedAnswer, PremanError> {
    if status.is_none() && body_file.is_none() {
        return Ok(UnmatchedAnswer::NoMatch);
    }
    let status = match status {
        None => UNMATCHED_STATUS,
        Some(raw) => raw
            .parse::<u16>()
            .ok()
            .filter(|status| STATUSES.contains(status))
            .ok_or_else(|| invalid("--unmatched", raw, "expected an HTTP status, such as 200"))?,
    };
    let body = match body_file {
        None => Vec::new(),
        Some(file) => std::fs::read(file)
            .map_err(|e| PremanError::new(format!("cannot read --unmatched-body {file}: {e}")))?,
    };
    let headers = if body.is_empty() {
        Vec::new()
    } else if serde_json::from_slice::<Value>(&body).is_ok() {
        vec![("content-type".to_string(), JSON_TYPE.to_string())]
    } else {
        vec![("content-type".to_string(), TEXT_TYPE.to_string())]
    };
    Ok(UnmatchedAnswer::Fixed {
        status,
        headers,
        body,
    })
}

fn invalid(flag: &str, raw: &str, expected: &str) -> PremanError {
    PremanError::new(format!("invalid {flag} \"{raw}\"")).with_details([expected])
}

fn render_routes(root: &str, table: &RouteTable, conflicts: &[Conflict], json: bool) -> String {
    if json {
        return to_json(&routes_json(root, table, conflicts));
    }
    let mut lines = vec![dim(&format!("workspace {root}")), String::new()];
    if table.routes.is_empty() {
        lines.push(yellow("no examples found"));
    } else {
        lines.push(bold("routes"));
        let widest = |width: &dyn Fn(&preman_mock::Route) -> usize| {
            table.routes.iter().map(width).max().unwrap_or(0)
        };
        let path_width = widest(&|route| utf16_len(&route.shown()));
        let request_width = widest(&|route| utf16_len(&route.request));
        let name_width = table
            .examples
            .iter()
            .map(|example| utf16_len(&example.name))
            .max()
            .unwrap_or(0);
        for route in &table.routes {
            for id in &route.examples {
                let example = table.example(*id);
                lines.push(format!(
                    "  {}{}  {}  {}  {}",
                    cyan(&pad_end(&route.method, METHOD_COLUMN)),
                    pad_end(&route.shown(), path_width),
                    dim(&pad_end(&route.request, request_width)),
                    pad_end(&example.name, name_width),
                    example.status,
                ));
            }
        }
    }
    if !table.warnings.is_empty() {
        lines.push(String::new());
        lines.push(bold("skipped"));
        for warning in &table.warnings {
            lines.push(format!(
                "  {}  {}",
                yellow(&warning.message),
                dim(&warning.file)
            ));
        }
    }
    for conflict in conflicts {
        lines.push(String::new());
        lines.push(format!(
            "{}  {} {}",
            red("conflict"),
            conflict.method,
            conflict.path
        ));
        let request_width = conflict
            .routes
            .iter()
            .map(|id| utf16_len(&table.route(*id).request))
            .max()
            .unwrap_or(0);
        for id in &conflict.routes {
            let route = table.route(*id);
            let first = table.example(route.examples[0]);
            lines.push(format!(
                "  {}  {}",
                pad_end(&route.request, request_width),
                dim(&first.name)
            ));
        }
    }
    lines.join("\n")
}

fn routes_json(root: &str, table: &RouteTable, conflicts: &[Conflict]) -> Value {
    let mut document = serde_json::Map::new();
    document.insert("root".into(), Value::String(root.to_string()));
    document.extend(routes_document(table, conflicts));
    Value::Object(document)
}
