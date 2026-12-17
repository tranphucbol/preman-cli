//! The route table: each HTTP request's examples, grouped by the method, path and query they
//! route on (decision 6).

use std::path::Path;

use preman_errors::PremanError;
use preman_vars::interpolate::next_token;
use preman_workspace::collections::{
    RequestEntry, RunTarget, compare_order_then_name, target_labels,
};
use preman_workspace::examples::{ExampleEntry, examples_of};
use preman_workspace::request_file::HTTP_KIND;
use serde_json::Value;

use crate::RESERVED_PREFIX;

const DEFAULT_METHOD: &str = "GET";
const SCHEME_MARK: &str = "://";
/// A `:name` segment is a wildcard, as in Postman's path variables.
pub(crate) const PATH_VARIABLE_MARK: char = ':';
const LOWEST_STATUS: f64 = 100.0;
const HIGHEST_STATUS: f64 = 999.0;
const RADIX_HEX: u32 = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RouteId(pub usize);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ExampleId(pub usize);

/// Only HTTP in v1 (decision 3); the field is here so gRPC can land without a new table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Transport {
    Http,
}

/// One path segment of a route, after its variables are resolved.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Segment {
    /// Percent-decoded; matched case-sensitively.
    Literal(String),
    /// A `{{var}}` left unresolved or a `:name`; the text as written. Matches any one segment.
    Wildcard(String),
}

impl Segment {
    pub fn is_literal(&self) -> bool {
        matches!(self, Segment::Literal(_))
    }

    fn shown(&self) -> &str {
        match self {
            Segment::Literal(text) | Segment::Wildcard(text) => text,
        }
    }
}

/// A query parameter the call must carry. `value` is `None` when it is an unresolved variable:
/// then the key must be there with any value.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct QueryParam {
    pub key: String,
    pub value: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Route {
    pub id: RouteId,
    pub transport: Transport,
    /// Upper case.
    pub method: String,
    pub segments: Vec<Segment>,
    pub query: Vec<QueryParam>,
    /// The [`RequestEntry::file`] whose examples these are.
    pub request_file: String,
    /// The request's label, distinct across the table (`target_labels`).
    pub request: String,
    /// The examples on this route, first by `order` then file name.
    pub examples: Vec<ExampleId>,
}

impl Route {
    /// `/users/{{id}}`, the segments as they route.
    pub fn path(&self) -> String {
        let segments: Vec<&str> = self.segments.iter().map(Segment::shown).collect();
        format!("/{}", segments.join("/"))
    }

    /// The path with the query the route requires: `/profile?tab=main`.
    pub fn shown(&self) -> String {
        let query: Vec<String> = self
            .query
            .iter()
            .map(|param| match &param.value {
                Some(value) => format!("{}={value}", param.key),
                None => param.key.clone(),
            })
            .collect();
        if query.is_empty() {
            self.path()
        } else {
            format!("{}?{}", self.path(), query.join("&"))
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RouteExample {
    pub id: ExampleId,
    pub route: RouteId,
    /// Root-relative and unique.
    pub file: String,
    pub name: String,
    pub order: Option<f64>,
    pub status: u16,
    /// The file's `request` block: what opt-in body and header matching compares a call with.
    pub request: Value,
    /// The file's `response` block.
    pub response: Value,
}

/// An example that does not route, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Warning {
    pub file: String,
    pub message: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RouteTable {
    pub routes: Vec<Route>,
    pub examples: Vec<RouteExample>,
    pub warnings: Vec<Warning>,
}

impl RouteTable {
    pub fn route(&self, id: RouteId) -> &Route {
        &self.routes[id.0]
    }

    pub fn example(&self, id: ExampleId) -> &RouteExample {
        &self.examples[id.0]
    }
}

/// Reads the examples of every HTTP request in `requests` and routes them. `resolve` answers a
/// variable for one request (environment, collection, globals, in the runner's order); `None`
/// leaves it unresolved. A file that is not an example is an error; an example that cannot route
/// is a warning in the table.
pub fn build_routes(
    root: &Path,
    requests: &[RequestEntry],
    resolve: &dyn Fn(&RequestEntry, &str) -> Option<String>,
) -> Result<RouteTable, PremanError> {
    let http: Vec<&RequestEntry> = requests.iter().filter(|r| r.kind == HTTP_KIND).collect();
    let mut read = Vec::with_capacity(http.len());
    // Raised in request order, so the first error is the one a sequential read would hit.
    for (request, examples) in http.iter().zip(read_examples(root, &http)) {
        read.push(((*request).clone(), examples?));
    }
    Ok(routes_from(&read, resolve))
}

/// Below this many requests a thread costs more than the reads it would share.
const PARALLEL_READ_MIN: usize = 64;
/// As the catalog's readers: opening small files stops scaling at about eight.
const MAX_READERS: usize = 8;

/// Every request's examples, in `requests` order. Most of the time is opening a folder and a
/// file per request, which overlaps across threads.
fn read_examples(
    root: &Path,
    requests: &[&RequestEntry],
) -> Vec<Result<Vec<ExampleEntry>, PremanError>> {
    let read = |part: &[&RequestEntry]| -> Vec<Result<Vec<ExampleEntry>, PremanError>> {
        part.iter().map(|r| examples_of(root, r)).collect()
    };
    let readers = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(MAX_READERS);
    if readers < 2 || requests.len() < PARALLEL_READ_MIN {
        return read(requests);
    }
    std::thread::scope(|scope| {
        let parts: Vec<_> = requests
            .chunks(requests.len().div_ceil(readers))
            .map(|part| scope.spawn(move || read(part)))
            .collect();
        parts
            .into_iter()
            .flat_map(|part| part.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
            .collect()
    })
}

/// The table for requests whose examples are already read. Each request's examples are taken
/// first by `order`, then file name, so the first on a route is its default.
pub fn routes_from(
    requests: &[(RequestEntry, Vec<ExampleEntry>)],
    resolve: &dyn Fn(&RequestEntry, &str) -> Option<String>,
) -> RouteTable {
    let mut table = RouteTable::default();
    let mut routed: Vec<&RequestEntry> = Vec::new();
    for (request, examples) in requests {
        let first_route = table.routes.len();
        let mut examples: Vec<&ExampleEntry> = examples.iter().collect();
        preman_workspace::js::sort(&mut examples, |a, b| {
            compare_order_then_name((a.order, &a.file), (b.order, &b.file))
        });
        for example in examples {
            match shape_of(request, example, resolve) {
                Ok(shape) => add(&mut table, first_route, request, example, shape),
                Err(message) => table.warnings.push(Warning {
                    file: example.file.clone(),
                    message,
                }),
            }
        }
        if table.routes.len() > first_route {
            routed.push(request);
        }
    }
    let targets: Vec<RunTarget> = routed
        .iter()
        .map(|r| RunTarget::Request((*r).clone()))
        .collect();
    for (request, label) in routed.iter().zip(target_labels(&targets)) {
        for route in table
            .routes
            .iter_mut()
            .filter(|route| route.request_file == request.file)
        {
            route.request.clone_from(&label);
        }
    }
    table
}

struct Shape {
    method: String,
    segments: Vec<Segment>,
    query: Vec<QueryParam>,
    status: u16,
}

fn add(
    table: &mut RouteTable,
    first_route: usize,
    request: &RequestEntry,
    example: &ExampleEntry,
    shape: Shape,
) {
    let existing = table.routes[first_route..].iter().position(|route| {
        route.method == shape.method
            && route.segments == shape.segments
            && route.query == shape.query
    });
    let route_id = match existing {
        Some(at) => RouteId(first_route + at),
        None => {
            let id = RouteId(table.routes.len());
            table.routes.push(Route {
                id,
                transport: Transport::Http,
                method: shape.method,
                segments: shape.segments,
                query: shape.query,
                request_file: request.file.clone(),
                request: String::new(),
                examples: Vec::new(),
            });
            id
        }
    };
    let id = ExampleId(table.examples.len());
    table.examples.push(RouteExample {
        id,
        route: route_id,
        file: example.file.clone(),
        name: example.name.clone(),
        order: example.order,
        status: shape.status,
        request: example.example["request"].clone(),
        response: example.example["response"].clone(),
    });
    table.routes[route_id.0].examples.push(id);
}

fn shape_of(
    request: &RequestEntry,
    example: &ExampleEntry,
    resolve: &dyn Fn(&RequestEntry, &str) -> Option<String>,
) -> Result<Shape, String> {
    let saved = &example.example["request"];
    let url = saved["url"]
        .as_str()
        .map(str::trim)
        .filter(|url| !url.is_empty())
        .ok_or("the example's request has no URL")?;
    let status = example.example["response"]["statusCode"]
        .as_f64()
        .filter(|code| code.fract() == 0.0 && (LOWEST_STATUS..=HIGHEST_STATUS).contains(code))
        .ok_or("the example's statusCode is not an HTTP status")?;
    let method = saved["method"]
        .as_str()
        .map(str::trim)
        .filter(|method| !method.is_empty())
        .map(str::to_uppercase)
        .or_else(|| request.label.clone())
        .unwrap_or_else(|| DEFAULT_METHOD.to_string());

    let lookup = |name: &str| resolve(request, name);
    let resolved = resolve_tokens(url, &lookup);
    let (path, query) = split_url(&resolved);
    if path == RESERVED_PREFIX.trim_end_matches('/') || path.starts_with(RESERVED_PREFIX) {
        return Err(format!(
            "the example's path {path} is under {RESERVED_PREFIX}, which the mock keeps for itself"
        ));
    }
    let segments = split_path(path)
        .into_iter()
        .map(|segment| {
            if next_token(segment).is_some()
                || (segment.starts_with(PATH_VARIABLE_MARK) && segment.len() > 1)
            {
                Segment::Wildcard(segment.to_string())
            } else {
                Segment::Literal(percent_decode(segment, false))
            }
        })
        .collect();
    let mut params: Vec<QueryParam> = parse_query(query)
        .into_iter()
        .map(|(key, value)| query_param(key, &value))
        .collect();
    for (key, value) in key_values(&saved["queryParams"]) {
        if !params.iter().any(|p| p.key == key) {
            let value = resolve_tokens(&value, &lookup);
            params.push(query_param(key, &value));
        }
    }
    params.sort();
    params.dedup();
    Ok(Shape {
        method,
        segments,
        query: params,
        status: status as u16,
    })
}

fn query_param(key: String, value: &str) -> QueryParam {
    QueryParam {
        key,
        value: next_token(value).is_none().then(|| value.to_string()),
    }
}

/// Every `{{name}}` `lookup` answers is replaced; the others stay as written.
fn resolve_tokens(text: &str, lookup: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((start, end, inner)) = next_token(rest) {
        out.push_str(&rest[..start]);
        match lookup(inner.trim()) {
            Some(value) => out.push_str(&value),
            None => out.push_str(&rest[start..end]),
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// The path and the query of a URL, its origin dropped: whatever comes before the first `/`
/// after the scheme, so `{{http_url}}/login` routes `/login` whether or not `http_url` resolved.
fn split_url(url: &str) -> (&str, &str) {
    let url = url.split('#').next().unwrap_or_default();
    let (before, query) = url.split_once('?').unwrap_or((url, ""));
    let after_scheme = before
        .find(SCHEME_MARK)
        .map_or(before, |at| &before[at + SCHEME_MARK.len()..]);
    let path = if before.starts_with('/') {
        before
    } else {
        after_scheme.find('/').map_or("/", |at| &after_scheme[at..])
    };
    (path, query)
}

/// A path's segments, raw, with one trailing slash dropped: `/profile/` is `["profile"]`.
pub(crate) fn split_path(path: &str) -> Vec<&str> {
    let trimmed = path.strip_prefix('/').unwrap_or(path);
    let trimmed = trimmed.strip_suffix('/').unwrap_or(trimmed);
    if trimmed.is_empty() {
        return Vec::new();
    }
    trimmed.split('/').collect()
}

/// `k=v&k2` as decoded pairs; a key alone has an empty value.
pub(crate) fn parse_query(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (percent_decode(key, true), percent_decode(value, true))
        })
        .collect()
}

/// The enabled rows of a `headers` or `queryParams` block: a map, or rows with `disabled`.
pub(crate) fn key_values(block: &Value) -> Vec<(String, String)> {
    match block {
        Value::Object(map) => map.iter().map(|(k, v)| (k.clone(), scalar(v))).collect(),
        Value::Array(rows) => rows
            .iter()
            .filter(|row| row["disabled"] != Value::Bool(true))
            .filter_map(|row| Some((row["key"].as_str()?.to_string(), scalar(&row["value"]))))
            .collect(),
        _ => Vec::new(),
    }
}

/// A YAML scalar as the text a request would send.
fn scalar(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// A body as preman reads JSON: comments masked (`preman-json`), then parsed. `None` when it is
/// not UTF-8 or not JSON.
pub(crate) fn json_of(body: &[u8]) -> Option<Value> {
    let text = std::str::from_utf8(body).ok()?;
    let masked = preman_json::comments::mask_comments(text.to_string()).ok()?;
    serde_json::from_str(&masked).ok()
}

/// `%XX` decoded as UTF-8 (lossily); with `plus_is_space`, `+` is a space as in a form query.
pub(crate) fn percent_decode(text: &str, plus_is_space: bool) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        let hex = || {
            let high = char::from(*bytes.get(at + 1)?).to_digit(RADIX_HEX)?;
            let low = char::from(*bytes.get(at + 2)?).to_digit(RADIX_HEX)?;
            u8::try_from(high * RADIX_HEX + low).ok()
        };
        match byte {
            b'%' => match hex() {
                Some(decoded) => {
                    out.push(decoded);
                    at += 3;
                    continue;
                }
                None => out.push(byte),
            },
            b'+' if plus_is_space => out.push(b' '),
            _ => out.push(byte),
        }
        at += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::testing::{example, request, saved, table};

    fn only_route(table: &RouteTable) -> &Route {
        assert_eq!(table.routes.len(), 1, "{table:?}");
        &table.routes[0]
    }

    #[test]
    fn given_unresolved_origin_variable_when_building_routes_then_origin_dropped() {
        let t = table(&[(
            "Login",
            &[saved("Signed in", "POST", "{{http_url}}/login", 200)],
        )]);
        let route = only_route(&t);
        assert_eq!(route.method, "POST");
        assert_eq!(route.segments, [Segment::Literal("login".into())]);
        assert!(t.warnings.is_empty());
    }

    #[test]
    fn given_resolved_origin_when_building_routes_then_scheme_and_host_dropped() {
        let login = request("Login", "POST");
        let saved = saved("Signed in", "POST", "{{http_url}}/v1/{{who}}", 200);
        let read = vec![(login.clone(), vec![example(&login, &saved, json!({}))])];
        let t = routes_from(&read, &|_, name| match name {
            "http_url" => Some("http://localhost:3000".into()),
            "who" => Some("me".into()),
            _ => None,
        });
        assert_eq!(only_route(&t).path(), "/v1/me");
    }

    #[test]
    fn given_colon_segment_when_building_routes_then_wildcard() {
        let t = table(&[("User", &[saved("Any", "GET", "/users/:id/orders", 200)])]);
        assert_eq!(
            only_route(&t).segments,
            [
                Segment::Literal("users".into()),
                Segment::Wildcard(":id".into()),
                Segment::Literal("orders".into()),
            ]
        );
    }

    #[test]
    fn given_example_under_reserved_prefix_when_building_routes_then_skipped_with_warning() {
        let t = table(&[
            ("Calls", &[saved("Calls", "GET", "/__preman/calls", 200)]),
            ("Root", &[saved("Root", "GET", "/__preman", 200)]),
        ]);
        assert!(t.routes.is_empty());
        assert_eq!(t.warnings.len(), 2);
        assert!(t.warnings[0].file.ends_with("Calls.example.yaml"));
        assert!(t.warnings[0].message.contains(RESERVED_PREFIX));
    }

    #[test]
    fn given_example_without_url_when_building_routes_then_skipped_with_warning() {
        let t = table(&[("Login", &[saved("Signed in", "POST", "  ", 200)])]);
        assert!(t.routes.is_empty());
        assert_eq!(t.warnings[0].message, "the example's request has no URL");
    }

    #[test]
    fn given_query_in_url_and_params_when_building_routes_then_both_required_once() {
        let profile = request("Profile", "GET");
        let mut entry = example(
            &profile,
            &saved("Main", "GET", "/profile?tab=main", 200),
            json!({}),
        );
        entry.example["request"]["queryParams"] = json!([
            { "key": "tab", "value": "side" },
            { "key": "page", "value": 2 },
            { "key": "debug", "value": "1", "disabled": true },
            { "key": "id", "value": "{{id}}" },
        ]);
        let t = routes_from(&[(profile, vec![entry])], &|_, _| None);
        assert_eq!(only_route(&t).shown(), "/profile?id&page=2&tab=main");
    }

    #[test]
    fn given_two_examples_on_one_shape_when_building_routes_then_one_route_holds_both() {
        let t = table(&[(
            "Login",
            &[
                saved("Signed in", "POST", "/login", 200),
                saved("Wrong password", "POST", "/login/", 401),
            ],
        )]);
        assert_eq!(only_route(&t).examples, [ExampleId(0), ExampleId(1)]);
        assert_eq!(t.example(ExampleId(1)).status, 401);
    }

    #[test]
    fn given_status_out_of_range_when_building_routes_then_skipped_with_warning() {
        let t = table(&[("Login", &[saved("Odd", "POST", "/login", 42)])]);
        assert!(t.routes.is_empty());
        assert_eq!(
            t.warnings[0].message,
            "the example's statusCode is not an HTTP status"
        );
    }
}
