//! The mock server's routes from a workspace (record 122): the requests a selector names, their
//! saved examples, and the variables their URLs use, resolved the way a run resolves them. The
//! command line and the desktop's engine host both build their table here.

use std::collections::HashMap;
use std::path::Path;

use indexmap::IndexMap;
use preman_errors::{Exit, PremanError};
use preman_mock::{
    AnswerKind, BodyEncoding, CapturedCall, Conflict, RouteTable, build_routes, conflicts,
};
use preman_workspace::collections::{RequestEntry, RunTarget, list_requests};
use preman_workspace::definitions::{GroupDefinition, collection_variables_of};
use preman_workspace::discover::require_workspace;
use preman_workspace::environments::load_globals;
use preman_workspace::examples::{ExampleEntry, write_example};
use preman_workspace::request_file::{HTTP_KIND, parse_request_file};
use preman_workspace::text::read_utf8;
use preman_yaml::Value;
use preman_yaml::parse::{Mode, parse};
use preman_yaml::value::Map;

use crate::select::FAIL_ON_AMBIGUITY;
use crate::selection::{EnvironmentChoice, select_environment, select_target};

/// A workspace's routes as one listener start or one reload reads them.
#[derive(Debug)]
pub struct MockRoutes {
    pub root: String,
    pub table: RouteTable,
    pub conflicts: Vec<Conflict>,
    /// The HTTP requests the selection named, with or without examples.
    pub requests: usize,
}

impl MockRoutes {
    /// The selection's HTTP requests that no route comes from: they have no saved example.
    pub fn without_examples(&self) -> usize {
        let mut routed: Vec<&str> = self
            .table
            .routes
            .iter()
            .map(|route| route.request_file.as_str())
            .collect();
        routed.sort_unstable();
        routed.dedup();
        self.requests.saturating_sub(routed.len())
    }
}

/// Reads `dir`'s workspace: every request, or the request or folder `selector` names (an ambiguous
/// one is an error that lists the candidates), with variables from `environment`, the request's
/// collection and the globals, in the runner's order.
pub fn load_mock_routes(
    dir: &str,
    selector: Option<&str>,
    environment: &EnvironmentChoice,
) -> Result<MockRoutes, PremanError> {
    let ws = require_workspace(dir)?;
    let all = list_requests(&ws)?;
    let requests = match selector {
        None => all,
        Some(given) => match select_target(&all, Some(given), &FAIL_ON_AMBIGUITY)? {
            RunTarget::Request(entry) => vec![entry],
            RunTarget::Group(group) => group.requests,
        },
    };
    let environment = select_environment(&ws, environment, &FAIL_ON_AMBIGUITY)?
        .map(|entry| entry.values)
        .unwrap_or_default();
    let globals = load_globals(&ws)?;
    let collections: HashMap<&str, IndexMap<String, String>> = requests
        .iter()
        .map(|entry| (entry.file.as_str(), collection_variables(entry)))
        .collect();
    // The runner's order: environment over collection over globals.
    let resolve = |entry: &RequestEntry, name: &str| {
        environment
            .get(name)
            .or_else(|| collections.get(entry.file.as_str())?.get(name))
            .or_else(|| globals.get(name))
            .cloned()
    };
    let table = build_routes(Path::new(&ws.root), &requests, &resolve)?;
    let conflicts = conflicts(&table);
    Ok(MockRoutes {
        root: ws.root,
        conflicts,
        requests: requests
            .iter()
            .filter(|entry| entry.kind == HTTP_KIND)
            .count(),
        table,
    })
}

/// The answer a new example keeps.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExampleAnswer {
    pub status: u16,
    pub status_text: Option<String>,
    pub headers: Vec<(String, String)>,
    /// `None` for a body that is not text: an example file keeps text only.
    pub body: Option<String>,
}

/// What a new example's request says.
#[derive(Clone, Copy, Debug)]
pub enum ExampleCall<'a> {
    /// The request file's own method, URL, headers, query and body: it got the answer.
    Sent,
    /// A call the mock received; its URL keeps the request's origin, so a run's variables
    /// still lead to the same route.
    Received(&'a CapturedCall),
}

/// Headers an answer's transport wrote, not its sender: a mock writes its own.
const TRANSPORT_HEADERS: [&str; 6] = [
    "content-length",
    "transfer-encoding",
    "content-encoding",
    "connection",
    "date",
    "keep-alive",
];
/// A call's headers that steered the mock itself rather than said anything to the API.
const MOCK_HEADER_PREFIXES: [&str; 2] = ["x-mock-", "x-preman-"];
const RECEIVED_SENDER_HEADERS: [&str; 4] =
    ["host", "content-length", "connection", "transfer-encoding"];
const REQUEST_KEYS: [&str; 5] = ["method", "url", "headers", "queryParams", "body"];
const BODY_TYPES: [(&str, &str); 3] = [("json", "json"), ("xml", "xml"), ("html", "html")];
const TEXT_BODY: &str = "text";
const ANSWERED_STATUS: u16 = 200;

/// Saves `answer` as a new example of the HTTP request `node_id` names, called `name`, with the
/// request part `call` says. The request file is never written; a taken name is refused.
pub fn save_example(
    dir: &str,
    node_id: &str,
    name: &str,
    call: ExampleCall<'_>,
    answer: &ExampleAnswer,
) -> Result<SavedExample, PremanError> {
    let ws = require_workspace(dir)?;
    let request = list_requests(&ws)?
        .into_iter()
        .find(|entry| entry.file == node_id)
        .ok_or_else(|| {
            PremanError::new(format!("no request at {node_id}"))
                .with_exit_code(Exit::Cli)
                .with_details(["the request may have been moved or deleted since"])
        })?;
    if request.kind != HTTP_KIND {
        return Err(PremanError::new(format!(
            "{} is not an HTTP request; only HTTP requests keep examples",
            request.path
        ))
        .with_exit_code(Exit::Cli));
    }
    // Validated as a run reads it, then copied as written: the schema's defaults are not the
    // file's.
    parse_request_file(&request)?;
    let own = read_utf8(&request.file_path)
        .and_then(|text| parse(&text, Mode::Strict))
        .map_err(PremanError::new)?;
    let mut parts = Map::new();
    parts.insert(
        "request",
        Value::Map(match call {
            ExampleCall::Sent => sent_part(&own),
            ExampleCall::Received(received) => received_part(&own, received),
        }),
    );
    parts.insert("response", Value::Map(answer_part(answer)));
    Ok(SavedExample {
        example: write_example(Path::new(&ws.root), &request, name, parts)?,
        request: request.path,
    })
}

/// A written example and the request it belongs to, as the tree names it (`admin/Login`).
#[derive(Clone, Debug, PartialEq)]
pub struct SavedExample {
    pub example: ExampleEntry,
    pub request: String,
}

/// What a received call was answered with, as an example would answer it again: the saved
/// answer when an example answered, else a bare `200` to be filled in.
pub fn received_answer(call: &CapturedCall) -> ExampleAnswer {
    match (&call.answer, &call.response) {
        (AnswerKind::Example { .. }, Some(response)) => ExampleAnswer {
            status: call.status,
            status_text: None,
            headers: response
                .headers
                .iter()
                .map(|header| (header.key.clone(), header.value.clone()))
                .collect(),
            body: text_of(&response.body, response.body_encoding),
        },
        _ => ExampleAnswer {
            status: ANSWERED_STATUS,
            ..ExampleAnswer::default()
        },
    }
}

fn text_of(body: &str, encoding: BodyEncoding) -> Option<String> {
    match encoding {
        BodyEncoding::Text => Some(body.to_string()),
        BodyEncoding::Base64 => None,
    }
}

fn sent_part(own: &Value) -> Map {
    let mut part = Map::new();
    for key in REQUEST_KEYS {
        if let Some(value) = own.get(key) {
            part.insert(key, value.clone());
        }
    }
    part
}

fn received_part(own: &Value, call: &CapturedCall) -> Map {
    let origin = own.get("url").and_then(Value::as_str).map_or("", origin_of);
    let query = if call.query.is_empty() {
        String::new()
    } else {
        format!("?{}", call.query)
    };
    let mut part = Map::new();
    part.insert("method", Value::Str(call.method.to_uppercase()));
    part.insert("url", Value::Str(format!("{origin}{}{query}", call.path)));
    let headers: Vec<(String, String)> = call
        .headers
        .iter()
        .filter(|header| {
            let key = header.key.to_lowercase();
            !RECEIVED_SENDER_HEADERS.contains(&key.as_str()) && !steers_the_mock(&key)
        })
        .map(|header| (header.key.clone(), header.value.clone()))
        .collect();
    if !headers.is_empty() {
        part.insert("headers", header_map(&headers));
    }
    if let Some(text) = text_of(&call.body, call.body_encoding).filter(|text| !text.is_empty()) {
        part.insert("body", body_value(content_type(&headers), text));
    }
    part
}

fn answer_part(answer: &ExampleAnswer) -> Map {
    let mut part = Map::new();
    part.insert("statusCode", Value::Num(f64::from(answer.status)));
    if let Some(text) = answer.status_text.as_ref().filter(|text| !text.is_empty()) {
        part.insert("statusText", Value::Str(text.clone()));
    }
    let headers: Vec<(String, String)> = answer
        .headers
        .iter()
        .filter(|(key, _)| {
            let key = key.to_lowercase();
            !TRANSPORT_HEADERS.contains(&key.as_str()) && !steers_the_mock(&key)
        })
        .cloned()
        .collect();
    if !headers.is_empty() {
        part.insert("headers", header_map(&headers));
    }
    if let Some(text) = answer.body.as_ref().filter(|text| !text.is_empty()) {
        part.insert("body", body_value(content_type(&headers), text.clone()));
    }
    part
}

fn steers_the_mock(key: &str) -> bool {
    MOCK_HEADER_PREFIXES
        .iter()
        .any(|prefix| key.starts_with(prefix))
}

/// Headers as a map, the form Postman writes; a repeated header keeps its last value.
fn header_map(headers: &[(String, String)]) -> Value {
    let mut map = Map::new();
    for (key, value) in headers {
        map.insert(key.clone(), Value::Str(value.clone()));
    }
    Value::Map(map)
}

fn content_type(headers: &[(String, String)]) -> Option<&str> {
    headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case("content-type"))
        .map(|(_, value)| value.as_str())
}

fn body_value(content_type: Option<&str>, content: String) -> Value {
    let content_type = content_type.unwrap_or_default().to_lowercase();
    let kind = BODY_TYPES
        .iter()
        .find(|(needle, _)| content_type.contains(needle))
        .map_or(TEXT_BODY, |(_, kind)| kind);
    let mut body = Map::new();
    body.insert("type", Value::Str(kind.to_string()));
    body.insert("content", Value::Str(content));
    Value::Map(body)
}

/// The part of a request's URL before its path: `{{base}}` or `https://host:port`, which a
/// received call's path goes after.
fn origin_of(url: &str) -> &str {
    let url = url.split(['?', '#']).next().unwrap_or_default();
    if let Some(scheme) = url.find("://") {
        let host = scheme + "://".len();
        return url[host..].find('/').map_or(url, |at| &url[..host + at]);
    }
    if url.starts_with("{{") {
        return url.find("}}").map_or("", |end| &url[..end + "}}".len()]);
    }
    if url.starts_with('/') {
        return "";
    }
    url.find('/').map_or(url, |at| &url[..at])
}

fn collection_variables(entry: &RequestEntry) -> IndexMap<String, String> {
    let ancestors: Vec<GroupDefinition> = entry
        .ancestors
        .iter()
        .map(|ancestor| GroupDefinition::clone(ancestor))
        .collect();
    collection_variables_of(&ancestors)
}
