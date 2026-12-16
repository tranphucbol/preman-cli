//! What the mock sends back: an example's saved response, or one of preman's own answers, each
//! saying in `x-preman-mock` which it is (decision 9).

use preman_vars::interpolate::DynamicSource;
use serde_json::{Value, json};

use crate::capture::{AmbiguousCandidate, AnswerKind};
use crate::matcher::{CallHead, Candidate, Match, match_call};
use crate::route::{ExampleId, RouteId, RouteTable, key_values};
use crate::template::Filler;
use crate::{PREMAN_MOCK_HEADER, PREMAN_ROUTE_HEADER};

pub const ANSWER_EXAMPLE: &str = "example";
pub const ANSWER_NO_MATCH: &str = "no-match";
pub const ANSWER_AMBIGUOUS: &str = "ambiguous";
/// The user's own answer to an unmatched call (`--unmatched`, `--unmatched-body`).
pub const ANSWER_UNMATCHED: &str = "unmatched-answer";
/// The listener would not answer the call: a foreign `Host` or a body over the limit.
pub const ANSWER_REFUSED: &str = "refused";
/// A CORS preflight the listener answered because no example routes `OPTIONS` there.
pub const ANSWER_PREFLIGHT: &str = "preflight";
/// A code mock's script, or a scenario condition in its place (record 125).
pub const ANSWER_SCRIPT: &str = "script";

const NO_MATCH_STATUS: u16 = 404;
const AMBIGUOUS_STATUS: u16 = 500;
/// `421 Misdirected Request`: the call named a host this listener does not serve.
const FOREIGN_HOST_STATUS: u16 = 421;
const TOO_LARGE_STATUS: u16 = 413;
const PREFLIGHT_STATUS: u16 = 204;
const PREFLIGHT_METHOD: &str = "OPTIONS";
const ORIGIN: &str = "origin";
const REQUEST_METHOD: &str = "access-control-request-method";
const REQUEST_HEADERS: &str = "access-control-request-headers";
const ALLOW_ORIGIN: &str = "access-control-allow-origin";
/// How long a browser may reuse a preflight answer, in seconds.
const PREFLIGHT_MAX_AGE: &str = "600";
/// So a browser page can read whose answer it got.
const EXPOSED_HEADERS: &str = "x-preman-mock, x-preman-mock-route";
const CONTENT_TYPE: &str = "content-type";
const CONTENT_LENGTH: &str = "content-length";
const JSON_TYPE: &str = "application/json";
/// Framing the saved headers describe is not the framing the mock sends: an example saved from a
/// gzip response holds the decoded body.
const DROPPED_EXAMPLE_HEADERS: [&str; 4] = [
    "content-length",
    "transfer-encoding",
    "content-encoding",
    "connection",
];
/// A saved `body.type`'s content type, for an example whose headers name none.
const BODY_TYPES: [(&str, &str); 4] = [
    ("json", JSON_TYPE),
    ("xml", "application/xml"),
    ("html", "text/html; charset=utf-8"),
    ("text", "text/plain; charset=utf-8"),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Answer {
    pub fn new(
        status: u16,
        mut headers: Vec<(String, String)>,
        body: Vec<u8>,
        kind: &str,
    ) -> Answer {
        headers.push((CONTENT_LENGTH.into(), body.len().to_string()));
        headers.push((PREMAN_MOCK_HEADER.into(), kind.into()));
        Answer {
            status,
            headers,
            body,
        }
    }

    pub fn json(status: u16, body: &Value, kind: &str) -> Answer {
        let bytes = serde_json::to_vec(body).unwrap_or_default();
        Answer::new(
            status,
            vec![(CONTENT_TYPE.into(), JSON_TYPE.into())],
            bytes,
            kind,
        )
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// The example's saved status, headers and body, their templates filled from `call`
/// (decision 24), plus `x-preman-mock-route` naming its file. `content-length` counts the filled
/// body.
pub fn example_answer(
    table: &RouteTable,
    id: ExampleId,
    call: &CallHead<'_>,
    dynamic: &mut dyn DynamicSource,
) -> Answer {
    let example = table.example(id);
    let filler = Filler::new(table.route(example.route), call);
    let response = &example.response;
    let mut headers: Vec<(String, String)> = key_values(&response["headers"])
        .into_iter()
        .filter(|(key, _)| {
            !DROPPED_EXAMPLE_HEADERS
                .iter()
                .any(|dropped| key.eq_ignore_ascii_case(dropped))
        })
        .map(|(key, value)| {
            let value = filler.fill(&value, dynamic);
            (key, value)
        })
        .collect();
    let body = &response["body"];
    let has_type = headers
        .iter()
        .any(|(key, _)| key.eq_ignore_ascii_case(CONTENT_TYPE));
    if !has_type
        && let Some((_, content_type)) = BODY_TYPES
            .iter()
            .find(|(kind, _)| body["type"].as_str() == Some(kind))
    {
        headers.push((CONTENT_TYPE.into(), (*content_type).into()));
    }
    let bytes = match &body["content"] {
        Value::Null => Vec::new(),
        Value::String(text) => filler.fill(text, dynamic).into_bytes(),
        other => filler.fill(&other.to_string(), dynamic).into_bytes(),
    };
    headers.push((PREMAN_ROUTE_HEADER.into(), percent_encode(&example.file)));
    Answer::new(example.status, headers, bytes, ANSWER_EXAMPLE)
}

/// `500`: the call matches examples of more than one request and the mock will not pick.
pub fn ambiguous_answer(call: &CallHead<'_>, candidates: &[Candidate]) -> Answer {
    let listed: Vec<Value> = candidates
        .iter()
        .map(|c| json!({ "request": c.request, "example": c.example_name }))
        .collect();
    Answer::json(
        AMBIGUOUS_STATUS,
        &json!({
            "error": format!(
                "{} {} matches examples of {} requests; name one with x-mock-response-name or \
                 remove the others",
                call.method.to_uppercase(),
                call.path,
                candidates.len()
            ),
            "candidates": listed,
        }),
        ANSWER_AMBIGUOUS,
    )
}

/// `404`: no example matches; the body names the call and the routes it nearly hit.
pub fn no_match_answer(table: &RouteTable, call: &CallHead<'_>, near: &[RouteId]) -> Answer {
    let listed: Vec<Value> = near
        .iter()
        .map(|id| {
            let route = table.route(*id);
            json!({ "method": route.method, "path": route.shown(), "request": route.request })
        })
        .collect();
    let method = call.method.to_uppercase();
    Answer::json(
        NO_MATCH_STATUS,
        &json!({
            "error": format!("no example matches {method} {}", call.path),
            "method": method,
            "path": call.path,
            "near": listed,
        }),
        ANSWER_NO_MATCH,
    )
}

/// What a call no example matches is answered with (decision 1).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum UnmatchedAnswer {
    /// preman's `404` naming the call and its near routes.
    #[default]
    NoMatch,
    /// The user's own status, headers and body.
    Fixed {
        status: u16,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    },
}

/// The mock's whole decision for one call: an example, a tie, the unmatched answer, or a CORS
/// preflight the listener answers itself because no example routes `OPTIONS` there. `dynamic`
/// fills an example's dynamic variables.
pub fn answer_call(
    table: &RouteTable,
    call: &CallHead<'_>,
    unmatched: &UnmatchedAnswer,
    dynamic: &mut dyn DynamicSource,
) -> (Answer, AnswerKind) {
    let matched = match_call(table, call);
    let preflight = call.method.eq_ignore_ascii_case(PREFLIGHT_METHOD)
        && header(call.headers, REQUEST_METHOD).is_some();
    if preflight && !matches!(matched, Match::Example { .. }) {
        return (preflight_answer(call), AnswerKind::Preflight);
    }
    let (mut answer, kind) = match matched {
        Match::Example { example, .. } => {
            let saved = table.example(example);
            let kind = AnswerKind::Example {
                request_file: table.route(saved.route).request_file.clone(),
                example_file: saved.file.clone(),
                name: saved.name.clone(),
            };
            (example_answer(table, example, call, dynamic), kind)
        }
        Match::Ambiguous { candidates } => {
            let kind = AnswerKind::Ambiguous {
                candidates: candidates
                    .iter()
                    .map(|c| AmbiguousCandidate {
                        request: c.request.clone(),
                        example: c.example_name.clone(),
                    })
                    .collect(),
            };
            (ambiguous_answer(call, &candidates), kind)
        }
        Match::NoMatch { near } => match unmatched {
            UnmatchedAnswer::NoMatch => (no_match_answer(table, call, &near), AnswerKind::NoMatch),
            UnmatchedAnswer::Fixed {
                status,
                headers,
                body,
            } => (
                Answer::new(*status, headers.clone(), body.clone(), ANSWER_UNMATCHED),
                AnswerKind::Unmatched,
            ),
        },
    };
    allow_origin(&mut answer, header(call.headers, ORIGIN));
    (answer, kind)
}

/// `421`: on loopback, a `Host` that is not this machine is how DNS rebinding reaches a local
/// port, so the call is refused before any example is looked at (decision 10).
pub fn foreign_host_answer(host: &str) -> Answer {
    Answer::json(
        FOREIGN_HOST_STATUS,
        &json!({
            "error": format!(
                "host \"{host}\" is not served here; call the mock as localhost or 127.0.0.1"
            ),
        }),
        ANSWER_REFUSED,
    )
}

/// `413`: the body is larger than the listener reads.
pub fn too_large_answer(size: u64, limit: usize) -> Answer {
    Answer::json(
        TOO_LARGE_STATUS,
        &json!({
            "error": format!("the body is {size} bytes; the mock reads at most {limit}"),
        }),
        ANSWER_REFUSED,
    )
}

/// `204` allowing the origin, method and headers the browser asked for, as Postman's mock does.
pub(crate) fn preflight_answer(call: &CallHead<'_>) -> Answer {
    let mut headers = vec![
        (
            ALLOW_ORIGIN.into(),
            header(call.headers, ORIGIN).unwrap_or("*").into(),
        ),
        (
            "access-control-allow-methods".into(),
            header(call.headers, REQUEST_METHOD)
                .unwrap_or_default()
                .to_uppercase(),
        ),
        ("access-control-max-age".into(), PREFLIGHT_MAX_AGE.into()),
        ("vary".into(), ORIGIN.into()),
    ];
    if let Some(asked) = header(call.headers, REQUEST_HEADERS) {
        headers.push(("access-control-allow-headers".into(), asked.into()));
    }
    Answer::new(PREFLIGHT_STATUS, headers, Vec::new(), ANSWER_PREFLIGHT)
}

/// A browser call's answer is readable by its page: the preflight allowed it, so the answer must
/// too, unless the example saved its own CORS headers.
pub(crate) fn allow_origin(answer: &mut Answer, origin: Option<&str>) {
    let Some(origin) = origin else { return };
    if answer.header(ALLOW_ORIGIN).is_some() {
        return;
    }
    answer.headers.push((ALLOW_ORIGIN.into(), origin.into()));
    answer.headers.push((
        "access-control-expose-headers".into(),
        EXPOSED_HEADERS.into(),
    ));
    answer.headers.push(("vary".into(), ORIGIN.into()));
}

pub(crate) fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

/// Every byte but the unreserved ones and `/` as `%XX`, so a file name with spaces or non-ASCII
/// letters is a valid header value.
fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use preman_vars::interpolate::NoGenerators;
    use serde_json::json;

    use super::*;
    use crate::matcher::Match;
    use crate::route::routes_from;
    use crate::testing::{call, example, request, saved, table};

    fn head<'a>(method: &'a str, path: &'a str) -> CallHead<'a> {
        CallHead {
            method,
            path,
            query: "",
            headers: &[],
            body: &[],
        }
    }

    fn body(answer: &Answer) -> Value {
        serde_json::from_slice(&answer.body).expect("a JSON body")
    }

    fn one_example(response: Value) -> RouteTable {
        let login = request("Signed In", "POST");
        let entry = example(&login, &saved("Signed in", "POST", "/login", 200), response);
        routes_from(&[(login, vec![entry])], &|_, _| None)
    }

    #[test]
    fn given_example_with_content_encoding_when_answering_then_header_dropped() {
        let t = one_example(json!({
            "headers": [
                { "key": "Content-Encoding", "value": "gzip" },
                { "key": "Content-Length", "value": "999" },
                { "key": "Transfer-Encoding", "value": "chunked" },
                { "key": "Connection", "value": "close" },
                { "key": "X-Trace", "value": "t-1" },
                { "key": "X-Off", "value": "no", "disabled": true },
            ],
            "body": { "type": "json", "content": "{\"token\":\"t-1\"}" },
        }));
        let answer = example_answer(&t, ExampleId(0), &head("POST", "/login"), &mut NoGenerators);
        assert_eq!(answer.status, 200);
        assert_eq!(answer.body, br#"{"token":"t-1"}"#);
        assert_eq!(answer.header("content-encoding"), None);
        assert_eq!(answer.header("transfer-encoding"), None);
        assert_eq!(answer.header("connection"), None);
        assert_eq!(answer.header("x-off"), None);
        assert_eq!(answer.header("x-trace"), Some("t-1"));
        assert_eq!(answer.header("content-type"), Some(JSON_TYPE));
        assert_eq!(answer.header("content-length"), Some("15"));
        assert_eq!(answer.header(PREMAN_MOCK_HEADER), Some(ANSWER_EXAMPLE));
    }

    #[test]
    fn given_example_answer_when_answering_then_route_header_names_file() {
        let t = one_example(json!({ "headers": { "Content-Type": "text/csv" } }));
        let answer = example_answer(&t, ExampleId(0), &head("POST", "/login"), &mut NoGenerators);
        assert_eq!(
            answer.header(PREMAN_ROUTE_HEADER),
            Some(
                "postman/collections/admin/.resources/Signed%20In.resources/examples/Signed%20in.example.yaml"
            )
        );
        assert_eq!(answer.header("content-type"), Some("text/csv"));
        assert!(answer.body.is_empty());
    }

    #[test]
    fn given_ambiguous_match_when_answering_then_500_with_candidates() {
        let t = table(&[
            ("Side Login", &[saved("Side", "GET", "/profile", 200)]),
            (
                "Callback Login",
                &[saved("Callback", "GET", "/profile", 200)],
            ),
        ]);
        let Match::Ambiguous { candidates } = call(&t, "GET", "/profile", &[]) else {
            panic!("expected an ambiguous match");
        };
        let answer = ambiguous_answer(&head("GET", "/profile"), &candidates);
        assert_eq!(answer.status, 500);
        assert_eq!(answer.header(PREMAN_MOCK_HEADER), Some(ANSWER_AMBIGUOUS));
        assert_eq!(
            body(&answer)["candidates"],
            json!([
                { "request": "admin/Side Login (http-request)", "example": "Side" },
                { "request": "admin/Callback Login (http-request)", "example": "Callback" },
            ])
        );
    }

    #[test]
    fn given_no_match_when_answering_then_404_naming_call_and_near_routes() {
        let t = table(&[("Login", &[saved("Signed in", "POST", "/login", 200)])]);
        let Match::NoMatch { near } = call(&t, "delete", "/login", &[]) else {
            panic!("expected a no-match");
        };
        let answer = no_match_answer(&t, &head("delete", "/login"), &near);
        assert_eq!(answer.status, 404);
        assert_eq!(answer.header(PREMAN_MOCK_HEADER), Some(ANSWER_NO_MATCH));
        assert_eq!(
            body(&answer),
            json!({
                "error": "no example matches DELETE /login",
                "method": "DELETE",
                "path": "/login",
                "near": [
                    { "method": "POST", "path": "/login", "request": "admin/Login (http-request)" },
                ],
            })
        );
    }

    fn headers(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    }

    #[test]
    fn given_unmatched_answer_set_when_no_example_matches_then_it_answers() {
        let t = table(&[("Login", &[saved("Signed in", "POST", "/login", 200)])]);
        let unmatched = UnmatchedAnswer::Fixed {
            status: 200,
            headers: headers(&[("content-type", "text/plain")]),
            body: b"ok".to_vec(),
        };
        let (answer, kind) = answer_call(
            &t,
            &head("POST", "/hooks/payment"),
            &unmatched,
            &mut NoGenerators,
        );
        assert_eq!(answer.status, 200);
        assert_eq!(answer.body, b"ok");
        assert_eq!(answer.header(PREMAN_MOCK_HEADER), Some(ANSWER_UNMATCHED));
        assert_eq!(kind, AnswerKind::Unmatched);
        let (_, kind) = answer_call(&t, &head("POST", "/login"), &unmatched, &mut NoGenerators);
        assert!(matches!(kind, AnswerKind::Example { name, .. } if name == "Signed in"));
    }

    #[test]
    fn given_preflight_without_options_route_when_answering_then_204_allowing_origin() {
        let t = table(&[("Login", &[saved("Signed in", "POST", "/login", 200)])]);
        let asked = headers(&[
            ("Origin", "http://localhost:5173"),
            ("Access-Control-Request-Method", "post"),
            ("Access-Control-Request-Headers", "content-type"),
        ]);
        let call = CallHead {
            method: "OPTIONS",
            path: "/login",
            query: "",
            headers: &asked,
            body: &[],
        };
        let (answer, kind) = answer_call(&t, &call, &UnmatchedAnswer::NoMatch, &mut NoGenerators);
        assert_eq!(kind, AnswerKind::Preflight);
        assert_eq!(answer.status, 204);
        assert_eq!(answer.header(ALLOW_ORIGIN), Some("http://localhost:5173"));
        assert_eq!(answer.header("access-control-allow-methods"), Some("POST"));
        assert_eq!(
            answer.header("access-control-allow-headers"),
            Some("content-type")
        );
        assert_eq!(answer.header(PREMAN_MOCK_HEADER), Some(ANSWER_PREFLIGHT));
    }

    #[test]
    fn given_preflight_with_options_route_when_answering_then_example_answers() {
        let t = table(&[("Login", &[saved("Options", "OPTIONS", "/login", 200)])]);
        let asked = headers(&[("Access-Control-Request-Method", "POST")]);
        let call = CallHead {
            method: "OPTIONS",
            path: "/login",
            query: "",
            headers: &asked,
            body: &[],
        };
        let (answer, kind) = answer_call(&t, &call, &UnmatchedAnswer::NoMatch, &mut NoGenerators);
        assert!(matches!(kind, AnswerKind::Example { .. }));
        assert_eq!(answer.header(PREMAN_MOCK_HEADER), Some(ANSWER_EXAMPLE));
    }

    #[test]
    fn given_call_with_origin_when_example_answers_then_origin_allowed() {
        let t = table(&[("Login", &[saved("Signed in", "POST", "/login", 200)])]);
        let asked = headers(&[("Origin", "http://localhost:5173")]);
        let call = CallHead {
            method: "POST",
            path: "/login",
            query: "",
            headers: &asked,
            body: &[],
        };
        let (answer, _) = answer_call(&t, &call, &UnmatchedAnswer::NoMatch, &mut NoGenerators);
        assert_eq!(answer.header(ALLOW_ORIGIN), Some("http://localhost:5173"));
        assert_eq!(
            answer.header("access-control-expose-headers"),
            Some(EXPOSED_HEADERS)
        );
    }

    #[test]
    fn given_ambiguous_call_when_answering_then_kind_lists_candidates() {
        let t = table(&[
            ("Side Login", &[saved("Side", "GET", "/profile", 200)]),
            (
                "Callback Login",
                &[saved("Callback", "GET", "/profile", 200)],
            ),
        ]);
        let (answer, kind) = answer_call(
            &t,
            &head("GET", "/profile"),
            &UnmatchedAnswer::NoMatch,
            &mut NoGenerators,
        );
        assert_eq!(answer.status, 500);
        let AnswerKind::Ambiguous { candidates } = kind else {
            panic!("expected an ambiguous answer");
        };
        assert_eq!(candidates.len(), 2);
        assert_eq!(candidates[0].example, "Side");
    }
}
