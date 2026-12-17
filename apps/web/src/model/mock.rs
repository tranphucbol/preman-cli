//! The mock server pane's model: the calls the page keeps, what the list shows of them, and the
//! route table's rows. Pure, so the pane only paints it.

use std::collections::{HashMap, VecDeque};

use protocol::mock::{
    AnswerKind, BodyEncoding, CapturedCall, CapturedHeader, MOCK_CALLS_KEPT, MOCK_JOURNAL_PATH, MockConflict,
    MockRouteTable, MockState, ScriptAnswer, ScriptEnd,
};
use protocol::{CatalogNode, CatalogNodeKind, CatalogProtocol, HeaderPairs};

use crate::model::history::{Day, curl_command};
use crate::model::response::Tone;

/// The calls the page holds (decision 17): as many as the host keeps, so the list never shows a
/// call the host could not read whole.
pub const CALL_RING: usize = MOCK_CALLS_KEPT;
const REQUEST_SUFFIX: &str = ".request.yaml";
const SCHEME: &str = "http://";
const FALLBACK_HOST: &str = "127.0.0.1";
const NO_ROUTE: &str = "No route";
const AMBIGUOUS: &str = "Ambiguous";
const REFUSED: &str = "Refused";
const PREFLIGHT: &str = "Preflight";
const UNMATCHED: &str = "Unmatched answer";
/// What curl writes itself, so a copied command does not send them twice.
const SENDER_WRITES: [&str; 4] = ["host", "content-length", "connection", "transfer-encoding"];
const MIN_PORT: u16 = 1;
pub const PORT_HINT: &str = "A port is a whole number from 1 to 65535; leave it empty to let preman pick one.";
const MIN_STATUS: u16 = 100;
const MAX_STATUS: u16 = 999;
const STATUS_HINT: &str = "A status is a whole number from 100 to 999.";
const DEFAULT_EXAMPLE_STATUS: u16 = 200;

/// The calls of one listener session, oldest first, at most [`CALL_RING`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CallRing {
    calls: VecDeque<CapturedCall>,
}

impl CallRing {
    /// What the host still keeps, read when the pane opens or the workspace changes.
    pub fn replace(&mut self, mut calls: Vec<CapturedCall>) {
        calls.sort_by_key(|call| call.id);
        let skip = calls.len().saturating_sub(CALL_RING);
        self.calls = calls.into_iter().skip(skip).collect();
    }

    /// A pushed batch. A call already held is not added twice: a batch can cross the read that
    /// [`replace`](Self::replace) made.
    pub fn merge(&mut self, calls: Vec<CapturedCall>) {
        let mut newest = self.calls.back().map(|call| call.id);
        for call in calls {
            if newest.is_some_and(|newest| call.id <= newest) {
                continue;
            }
            newest = Some(call.id);
            self.calls.push_back(call);
        }
        let over = self.calls.len().saturating_sub(CALL_RING);
        self.calls.drain(..over);
    }

    pub fn clear(&mut self) {
        self.calls.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.calls.is_empty()
    }

    pub fn newest_first(&self) -> impl Iterator<Item = &CapturedCall> {
        self.calls.iter().rev()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CallFilter {
    #[default]
    All,
    Matched,
    NoRoute,
}

impl CallFilter {
    fn admits(self, call: &CapturedCall) -> bool {
        match self {
            Self::All => true,
            Self::Matched => matches!(call.answer, AnswerKind::Example { .. }),
            Self::NoRoute => matches!(call.answer, AnswerKind::NoMatch | AnswerKind::Unmatched),
        }
    }
}

/// The path with its query, as the call asked for it.
pub fn call_target(call: &CapturedCall) -> String {
    if call.query.is_empty() {
        call.path.clone()
    } else {
        format!("{}?{}", call.path, call.query)
    }
}

/// The list's rows, newest first: the filter text is matched against the path and query.
pub fn shown_calls(ring: &CallRing, text: &str, filter: CallFilter) -> Vec<CapturedCall> {
    let wanted = text.trim().to_lowercase();
    ring.newest_first()
        .filter(|call| filter.admits(call))
        .filter(|call| wanted.is_empty() || call_target(call).to_lowercase().contains(&wanted))
        .cloned()
        .collect()
}

/// A request file's name as the tree shows it.
pub fn request_of_file(file: &str) -> &str {
    let name = file.rsplit('/').next().unwrap_or(file);
    name.strip_suffix(REQUEST_SUFFIX).unwrap_or(name)
}

/// A request label (`admin/Side Login (http-request)`) as a name: its last part, without its kind.
pub fn request_name(label: &str) -> &str {
    let bare = match label.rfind(" (") {
        Some(at) if label.ends_with(')') => &label[..at],
        _ => label,
    };
    bare.rsplit('/').next().unwrap_or(bare)
}

/// Who answered a call, for the list's second line; `true` when it is a failure to read in red.
pub fn answered(call: &CapturedCall) -> (String, bool) {
    match &call.answer {
        AnswerKind::Example { request_file, name, .. } => (format!("{}, {name}", request_of_file(request_file)), false),
        AnswerKind::Ambiguous { .. } => (AMBIGUOUS.to_owned(), true),
        AnswerKind::NoMatch => (NO_ROUTE.to_owned(), false),
        AnswerKind::Unmatched => (UNMATCHED.to_owned(), false),
        AnswerKind::Refused => (REFUSED.to_owned(), true),
        AnswerKind::Preflight => (PREFLIGHT.to_owned(), false),
        AnswerKind::Script(told) => (format!("{}, {}", told.mock, told.scenario), script_failed(told)),
    }
}

/// A code mock's call its handler did not answer itself: an error, no answer, a spoiled realm.
/// An injected condition is the scenario working as written.
pub fn script_failed(told: &ScriptAnswer) -> bool {
    matches!(
        told.end,
        Some(
            ScriptEnd::HandlerError { .. }
                | ScriptEnd::NoAnswer
                | ScriptEnd::TimedOut { .. }
                | ScriptEnd::Interrupted { .. }
                | ScriptEnd::OutOfMemory
                | ScriptEnd::LoadFailed { .. }
        )
    )
}

/// The route fact of a call's detail: the example that answered, else `none`.
pub fn route_fact(call: &CapturedCall) -> String {
    match &call.answer {
        AnswerKind::Example { .. } => answered(call).0,
        AnswerKind::Ambiguous { candidates } => candidates
            .iter()
            .map(|candidate| request_name(&candidate.request))
            .collect::<Vec<_>>()
            .join(", "),
        _ => "none".to_owned(),
    }
}

/// `HH:MM:SS` with its milliseconds: calls in a burst share a second.
pub fn with_millis(clock: &str, at: u64) -> String {
    format!("{clock}.{:03}", at % 1000)
}

/// `2026-12-13 14:02:40.552`.
pub fn received_stamp(day: Day, clock: &str, at: u64) -> String {
    format!(
        "{:04}-{:02}-{:02} {}",
        day.year,
        day.month,
        day.day,
        with_millis(clock, at)
    )
}

pub fn header_pairs(headers: &[CapturedHeader]) -> HeaderPairs {
    headers
        .iter()
        .map(|header| (header.key.clone(), header.value.clone()))
        .collect()
}

fn header<'a>(headers: &'a [CapturedHeader], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|header| header.key.eq_ignore_ascii_case(name))
        .map(|header| header.value.as_str())
}

pub fn content_type(headers: &[CapturedHeader]) -> Option<&str> {
    header(headers, "content-type")
}

/// The URL the call was sent to, by its own Host header.
pub fn call_url(call: &CapturedCall) -> String {
    let host = header(&call.headers, "host").unwrap_or(FALLBACK_HOST);
    format!("{SCHEME}{host}{}", call_target(call))
}

/// A body as the pane shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BodyShown {
    Empty,
    Text(String),
    Binary(u64),
}

pub fn body_shown(body: &str, encoding: BodyEncoding, size: u64) -> BodyShown {
    if size == 0 && body.is_empty() {
        BodyShown::Empty
    } else if encoding == BodyEncoding::Base64 {
        BodyShown::Binary(size)
    } else {
        BodyShown::Text(body.to_owned())
    }
}

/// Copy as curl: the call again, with the headers curl does not write itself. A body that is not
/// text, or was clipped, is left out rather than sent wrong.
pub fn call_curl(call: &CapturedCall) -> String {
    let headers: HeaderPairs = call
        .headers
        .iter()
        .filter(|header| !SENDER_WRITES.iter().any(|skip| header.key.eq_ignore_ascii_case(skip)))
        .map(|header| (header.key.clone(), header.value.clone()))
        .collect();
    let body = (call.body_encoding == BodyEncoding::Text && !call.body.is_empty() && !call.clipped)
        .then_some(call.body.as_str());
    curl_command(&call.method.to_uppercase(), &call_url(call), &headers, body)
}

pub fn address_url(address: &str) -> String {
    format!("{SCHEME}{address}")
}

pub fn journal_url(address: &str) -> String {
    format!("{SCHEME}{address}{MOCK_JOURNAL_PATH}")
}

pub fn state_tag(state: &MockState) -> (&'static str, Tone) {
    match state {
        MockState::Stopped => ("Stopped", Tone::Neutral),
        MockState::Listening { .. } => ("Listening", Tone::Ok),
        MockState::Failed { .. } => ("Failed", Tone::Danger),
    }
}

/// What a failed start says: a busy port in words, anything else as the host put it.
pub fn failure_text(state: &MockState) -> Option<String> {
    match state {
        MockState::Failed {
            busy_port: Some(port), ..
        } => Some(format!(
            "Port {port} is in use. Start on another port or let preman pick one."
        )),
        MockState::Failed { message, .. } => Some(message.clone()),
        _ => None,
    }
}

/// A remembered port that was busy, so the listener took another (decision 12).
pub fn moved_note(state: &MockState) -> Option<String> {
    match state {
        MockState::Listening {
            moved_from: Some(port),
            address,
            ..
        } => Some(format!(
            "Port {port} was in use, so the mock listens on {}.",
            address_url(address)
        )),
        _ => None,
    }
}

/// The port field: empty lets the system pick one.
pub fn parse_port(text: &str) -> Result<Option<u16>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    match text.parse::<u16>() {
        Ok(port) if port >= MIN_PORT => Ok(Some(port)),
        _ => Err(PORT_HINT.to_owned()),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Picked {
    /// The route's first example, which answers when the call names none.
    Default,
    /// Answers only a call that names it with `x-mock-response-name` or `-code`.
    ByName,
    /// Another request answers the same calls, so neither does until named.
    Conflict,
}

impl Picked {
    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::ByName => "By name",
            Self::Conflict => "Conflict",
        }
    }
}

/// One example of the route table; a route's other examples follow its first with no method or
/// request of their own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteRow {
    pub key: String,
    pub method: Option<String>,
    pub path: String,
    pub request: Option<String>,
    pub example: String,
    pub status: u16,
    pub picked: Picked,
}

fn in_conflict(table: &MockRouteTable, method: &str, request: &str) -> bool {
    table.conflicts.iter().any(|conflict| {
        conflict.method.eq_ignore_ascii_case(method)
            && conflict.candidates.iter().any(|candidate| candidate.request == request)
    })
}

pub fn route_rows(table: &MockRouteTable, text: &str) -> Vec<RouteRow> {
    let wanted = text.trim().to_lowercase();
    let mut rows = Vec::new();
    for route in &table.routes {
        if !wanted.is_empty() && !route.path.to_lowercase().contains(&wanted) {
            continue;
        }
        let conflicted = in_conflict(table, &route.method, &route.request);
        for (at, example) in route.examples.iter().enumerate() {
            let first = at == 0;
            rows.push(RouteRow {
                key: example.file.clone(),
                method: first.then(|| route.method.clone()),
                path: route.path.clone(),
                request: first.then(|| request_name(&route.request).to_owned()),
                example: example.name.clone(),
                status: example.status,
                picked: match (first, conflicted) {
                    (true, true) => Picked::Conflict,
                    (true, false) => Picked::Default,
                    (false, _) => Picked::ByName,
                },
            });
        }
    }
    rows
}

fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// The Routes view's count: `4 routes from 4 requests`.
pub fn routes_summary(table: &MockRouteTable) -> String {
    let mut requests: Vec<&str> = table.routes.iter().map(|route| route.request_file.as_str()).collect();
    requests.sort_unstable();
    requests.dedup();
    format!(
        "{} from {}",
        plural(table.routes.len(), "route", "routes"),
        plural(requests.len(), "request", "requests")
    )
}

pub fn calls_summary(count: usize) -> String {
    plural(count, "call", "calls")
}

pub fn without_examples_line(count: usize) -> Option<String> {
    match count {
        0 => None,
        1 => Some("1 request has no saved examples.".to_owned()),
        many => Some(format!("{many} requests have no saved examples.")),
    }
}

/// The banner over a conflict: who answers what, and how a call gets past it.
pub fn conflict_sentence(conflict: &MockConflict) -> String {
    let mut names: Vec<&str> = conflict
        .candidates
        .iter()
        .map(|candidate| request_name(&candidate.request))
        .collect();
    names.dedup();
    let both = if names.len() == 2 { "both" } else { "all" };
    let joined = match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        Some((last, _)) => (*last).to_owned(),
        None => String::new(),
    };
    format!(
        "{joined} {both} answer {} {}. Those calls get a 500 until they send x-mock-response-name.",
        conflict.method, conflict.path
    )
}

/// The status field of `Save as example`.
pub fn parse_status(text: &str) -> Result<u16, String> {
    match text.trim().parse::<u16>() {
        Ok(code) if (MIN_STATUS..=MAX_STATUS).contains(&code) => Ok(code),
        _ => Err(STATUS_HINT.to_owned()),
    }
}

/// The HTTP requests an example can be saved to, in tree order, each named by its path from the
/// collection: `admin/Login`.
pub fn example_requests(nodes: &[CatalogNode]) -> Vec<(String, String)> {
    let by_id: HashMap<&str, &CatalogNode> = nodes.iter().map(|node| (node.id.as_str(), node)).collect();
    nodes
        .iter()
        .filter(|node| node.kind == CatalogNodeKind::Request && node.protocol == Some(CatalogProtocol::Http))
        .map(|node| {
            let mut names = vec![node.name.as_str()];
            let mut parent = node.parent_id.as_deref();
            while let Some(id) = parent {
                let Some(group) = by_id.get(id) else { break };
                names.push(group.name.as_str());
                parent = group.parent_id.as_deref();
            }
            names.reverse();
            (node.id.clone(), names.join("/"))
        })
        .collect()
}

/// The request a call's example goes to first: the one whose example answered it, else the first
/// with the call's method, else the first.
pub fn example_request(call: &CapturedCall, requests: &[(String, String)], nodes: &[CatalogNode]) -> Option<String> {
    if let AnswerKind::Example { request_file, .. } = &call.answer
        && requests.iter().any(|(id, _)| id == request_file)
    {
        return Some(request_file.clone());
    }
    let same_method = requests.iter().find(|(id, _)| {
        nodes.iter().any(|node| {
            node.id == *id
                && node
                    .label
                    .as_deref()
                    .is_some_and(|method| method.eq_ignore_ascii_case(&call.method))
        })
    });
    same_method.or(requests.first()).map(|(id, _)| id.clone())
}

/// A name for the example: the method and the path's segments, as `Open as request` names its
/// draft, since a `/` cannot be in a file name.
pub fn example_name(call: &CapturedCall) -> String {
    let segments: Vec<&str> = call.path.split('/').filter(|segment| !segment.is_empty()).collect();
    if segments.is_empty() {
        return call.method.to_uppercase();
    }
    format!("{} {}", call.method.to_uppercase(), segments.join(" "))
}

/// The status the example answers with: the one an example gave, or a plain 200 for a call
/// nothing answered on purpose.
pub fn example_status(call: &CapturedCall) -> u16 {
    match call.answer {
        AnswerKind::Example { .. } => call.status,
        _ => DEFAULT_EXAMPLE_STATUS,
    }
}

/// A sidebar mock row's status dot: lit while it listens, a hollow ring while it is stopped.
pub const DOT_LISTENING: &str = "bg-ok";
pub const DOT_STOPPED: &str = "border border-glyph";
pub const DOT_FAILED: &str = "bg-danger";
pub const DOT_WARN: &str = "bg-warn";

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use protocol::mock::{AmbiguousCandidate, MockRoute, MockRouteExample};

    pub(crate) fn call(id: u64, path: &str, answer: AnswerKind) -> CapturedCall {
        CapturedCall {
            id,
            at: 1_765_634_551_204 + id,
            method: "post".to_owned(),
            path: path.to_owned(),
            query: String::new(),
            headers: vec![
                CapturedHeader {
                    key: "host".to_owned(),
                    value: "127.0.0.1:53412".to_owned(),
                },
                CapturedHeader {
                    key: "content-type".to_owned(),
                    value: "application/json".to_owned(),
                },
                CapturedHeader {
                    key: "content-length".to_owned(),
                    value: "2".to_owned(),
                },
            ],
            body: "{}".to_owned(),
            body_encoding: BodyEncoding::Text,
            body_size: 2,
            clipped: false,
            remote: "127.0.0.1:61022".to_owned(),
            answer,
            status: 200,
            duration_ms: 1,
            response: None,
        }
    }

    fn signed_in() -> AnswerKind {
        AnswerKind::Example {
            request_file: "postman/collections/admin/Login.request.yaml".to_owned(),
            example_file: "postman/collections/admin/.resources/Login.resources/examples/Signed in.example.yaml"
                .to_owned(),
            name: "Signed in".to_owned(),
        }
    }

    fn route(method: &str, path: &str, request: &str, examples: &[(&str, u16)]) -> MockRoute {
        MockRoute {
            method: method.to_owned(),
            path: path.to_owned(),
            request: format!("admin/{request} (http-request)"),
            request_file: format!("postman/collections/admin/{request}.request.yaml"),
            examples: examples
                .iter()
                .map(|(name, status)| MockRouteExample {
                    name: (*name).to_owned(),
                    status: *status,
                    file: format!("{request}/{name}.example.yaml"),
                })
                .collect(),
        }
    }

    fn table() -> MockRouteTable {
        MockRouteTable {
            routes: vec![
                route(
                    "POST",
                    "/login",
                    "Login",
                    &[("Signed in", 200), ("Wrong password", 401)],
                ),
                route("GET", "/profile", "Side Login", &[("Side", 200)]),
                route("GET", "/profile", "Callback Login", &[("Callback", 200)]),
            ],
            conflicts: vec![MockConflict {
                method: "GET".to_owned(),
                path: "/profile".to_owned(),
                candidates: vec![
                    AmbiguousCandidate {
                        request: "admin/Side Login (http-request)".to_owned(),
                        example: "Side".to_owned(),
                    },
                    AmbiguousCandidate {
                        request: "admin/Callback Login (http-request)".to_owned(),
                        example: "Callback".to_owned(),
                    },
                ],
            }],
            warnings: Vec::new(),
            without_examples: 5,
        }
    }

    #[test]
    fn given_a_batch_crossing_the_read_when_merged_then_no_call_is_held_twice() {
        let mut ring = CallRing::default();
        ring.replace(vec![
            call(2, "/b", AnswerKind::NoMatch),
            call(1, "/a", AnswerKind::NoMatch),
        ]);
        ring.merge(vec![
            call(2, "/b", AnswerKind::NoMatch),
            call(3, "/c", AnswerKind::NoMatch),
        ]);
        let ids: Vec<u64> = ring.newest_first().map(|call| call.id).collect();
        assert_eq!(ids, [3, 2, 1]);
    }

    #[test]
    fn given_more_calls_than_the_ring_when_merged_then_the_oldest_go() {
        let mut ring = CallRing::default();
        let calls: Vec<CapturedCall> = (1..=CALL_RING as u64 + 5)
            .map(|id| call(id, "/a", AnswerKind::NoMatch))
            .collect();
        ring.merge(calls);
        assert_eq!(ring.newest_first().count(), CALL_RING);
        assert_eq!(ring.newest_first().last().map(|call| call.id), Some(6));
    }

    #[test]
    fn given_calls_when_filtered_then_matched_and_no_route_split_and_text_reads_the_path() {
        let mut ring = CallRing::default();
        ring.merge(vec![
            call(1, "/login", signed_in()),
            call(2, "/hooks/payment", AnswerKind::NoMatch),
            call(3, "/profile", AnswerKind::Ambiguous { candidates: Vec::new() }),
        ]);
        let ids =
            |text: &str, filter| -> Vec<u64> { shown_calls(&ring, text, filter).iter().map(|call| call.id).collect() };
        assert_eq!(ids("", CallFilter::All), [3, 2, 1]);
        assert_eq!(ids("", CallFilter::Matched), [1]);
        assert_eq!(ids("", CallFilter::NoRoute), [2]);
        assert_eq!(ids("HOOKS", CallFilter::All), [2]);
    }

    #[test]
    fn given_each_answer_when_described_then_the_list_line_names_it() {
        assert_eq!(
            answered(&call(1, "/login", signed_in())),
            ("Login, Signed in".to_owned(), false)
        );
        assert_eq!(
            answered(&call(1, "/x", AnswerKind::NoMatch)),
            ("No route".to_owned(), false)
        );
        let ambiguous = AnswerKind::Ambiguous { candidates: Vec::new() };
        assert_eq!(answered(&call(1, "/x", ambiguous)), ("Ambiguous".to_owned(), true));
        assert_eq!(route_fact(&call(1, "/x", AnswerKind::NoMatch)), "none");
    }

    #[test]
    fn given_a_call_when_copied_as_curl_then_curl_writes_its_own_transport_headers() {
        let mut received = call(1, "/login", signed_in());
        received.query = "debug=1".to_owned();
        assert_eq!(
            call_curl(&received),
            "curl \\\n  -X POST \\\n  'http://127.0.0.1:53412/login?debug=1' \\\n  -H 'content-type: application/json' \\\n  --data-raw '{}'"
        );
        received.clipped = true;
        assert!(!call_curl(&received).contains("--data-raw"));
    }

    #[test]
    fn given_the_route_table_when_rowed_then_other_examples_follow_and_conflicts_are_marked() {
        let rows = route_rows(&table(), "");
        let shape: Vec<(Option<&str>, Option<&str>, &str, Picked)> = rows
            .iter()
            .map(|row| {
                (
                    row.method.as_deref(),
                    row.request.as_deref(),
                    row.example.as_str(),
                    row.picked,
                )
            })
            .collect();
        assert_eq!(
            shape,
            [
                (Some("POST"), Some("Login"), "Signed in", Picked::Default),
                (None, None, "Wrong password", Picked::ByName),
                (Some("GET"), Some("Side Login"), "Side", Picked::Conflict),
                (Some("GET"), Some("Callback Login"), "Callback", Picked::Conflict),
            ]
        );
        assert_eq!(route_rows(&table(), "LOG").len(), 2);
    }

    #[test]
    fn given_the_route_table_when_summarized_then_counts_and_conflict_read_as_sentences() {
        let table = table();
        assert_eq!(routes_summary(&table), "3 routes from 3 requests");
        assert_eq!(
            conflict_sentence(&table.conflicts[0]),
            "Side Login and Callback Login both answer GET /profile. Those calls get a 500 until they send x-mock-response-name."
        );
        assert_eq!(
            without_examples_line(5).as_deref(),
            Some("5 requests have no saved examples.")
        );
        assert_eq!(without_examples_line(0), None);
    }

    #[test]
    fn given_port_text_when_parsed_then_empty_lets_the_system_pick_and_zero_is_refused() {
        assert_eq!(parse_port(" 4010 "), Ok(Some(4010)));
        assert_eq!(parse_port(""), Ok(None));
        assert!(parse_port("0").is_err());
        assert!(parse_port("http").is_err());
    }

    #[test]
    fn given_a_busy_port_when_failed_then_the_banner_says_so_in_words() {
        let state = MockState::Failed {
            message: "port 4010 is in use".to_owned(),
            details: Vec::new(),
            busy_port: Some(4010),
        };
        assert_eq!(
            failure_text(&state).as_deref(),
            Some("Port 4010 is in use. Start on another port or let preman pick one.")
        );
        assert_eq!(state_tag(&state).0, "Failed");
    }

    #[test]
    fn given_a_call_when_stamped_then_milliseconds_follow_the_clock() {
        let day = Day {
            year: 2026,
            month: 12,
            day: 3,
        };
        assert_eq!(
            received_stamp(day, "14:02:40", 1_765_634_560_552),
            "2026-12-03 14:02:40.552"
        );
    }

    #[test]
    fn given_the_tree_when_example_requests_listed_then_http_requests_named_by_their_path() {
        let mut grpc = crate::model::tests::request("Ping", "admin", 3.0, 1);
        grpc.protocol = Some(CatalogProtocol::Grpc);
        let mut login = crate::model::tests::request("Login", "admin", 1.0, 1);
        login.label = Some("POST".to_owned());
        let nodes = vec![
            crate::model::tests::collection("admin", 1.0),
            login,
            crate::model::tests::folder("users", "admin", 2.0, 1),
            crate::model::tests::request("Profile", "users", 1.0, 2),
            grpc,
        ];
        let requests = example_requests(&nodes);
        let named: Vec<&str> = requests.iter().map(|(_, label)| label.as_str()).collect();
        assert_eq!(named, ["admin/Login", "admin/users/Profile"]);

        let answered = call(1, "/login", signed_in());
        let unknown = example_request(&answered, &requests, &nodes);
        assert_eq!(
            unknown.as_deref(),
            Some("Login"),
            "the answering request is not in this tree"
        );
        let mut get = call(2, "/hooks/payment", AnswerKind::NoMatch);
        get.method = "get".to_owned();
        assert_eq!(example_request(&get, &requests, &nodes).as_deref(), Some("Profile"));
    }

    #[test]
    fn given_a_call_when_saved_as_example_then_name_and_status_come_from_it() {
        let missed = call(4, "/hooks/payment", AnswerKind::NoMatch);
        assert_eq!(example_name(&missed), "POST hooks payment");
        assert_eq!(example_status(&missed), 200);
        let mut refused = call(5, "/login", signed_in());
        refused.status = 401;
        assert_eq!(example_status(&refused), 401);
        assert_eq!(example_name(&call(6, "/", AnswerKind::NoMatch)), "POST");
    }

    #[test]
    fn given_status_text_when_parsed_then_only_three_digit_statuses_pass() {
        assert_eq!(parse_status(" 201 "), Ok(201));
        assert!(parse_status("99").is_err());
        assert!(parse_status("1000").is_err());
        assert!(parse_status("ok").is_err());
    }
}
