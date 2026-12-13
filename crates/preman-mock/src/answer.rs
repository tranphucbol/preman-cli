//! What the mock sends back: an example's saved response, or one of preman's own answers, each
//! saying in `x-preman-mock` which it is (decision 9).

use serde_json::{Value, json};

use crate::matcher::{CallHead, Candidate};
use crate::route::{ExampleId, RouteId, RouteTable, key_values};
use crate::{PREMAN_MOCK_HEADER, PREMAN_ROUTE_HEADER};

pub const ANSWER_EXAMPLE: &str = "example";
pub const ANSWER_NO_MATCH: &str = "no-match";
pub const ANSWER_AMBIGUOUS: &str = "ambiguous";
/// The user's own answer to an unmatched call; set from a later phase's listener options.
pub const ANSWER_UNMATCHED: &str = "unmatched-answer";

const NO_MATCH_STATUS: u16 = 404;
const AMBIGUOUS_STATUS: u16 = 500;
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
    fn new(status: u16, mut headers: Vec<(String, String)>, body: Vec<u8>, kind: &str) -> Answer {
        headers.push((CONTENT_LENGTH.into(), body.len().to_string()));
        headers.push((PREMAN_MOCK_HEADER.into(), kind.into()));
        Answer {
            status,
            headers,
            body,
        }
    }

    fn json(status: u16, body: &Value, kind: &str) -> Answer {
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

/// The example's saved status, headers and body, plus `x-preman-mock-route` naming its file.
pub fn example_answer(table: &RouteTable, id: ExampleId) -> Answer {
    let example = table.example(id);
    let response = &example.response;
    let mut headers: Vec<(String, String)> = key_values(&response["headers"])
        .into_iter()
        .filter(|(key, _)| {
            !DROPPED_EXAMPLE_HEADERS
                .iter()
                .any(|dropped| key.eq_ignore_ascii_case(dropped))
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
        Value::String(text) => text.clone().into_bytes(),
        other => serde_json::to_vec(other).unwrap_or_default(),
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
        let answer = example_answer(&t, ExampleId(0));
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
        let answer = example_answer(&t, ExampleId(0));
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
}
