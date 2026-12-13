//! Templated answers (decision 24): Postman's tokens in an example's body and header values,
//! filled from the call when it is answered. A value goes in as text where its token stands, so
//! the example decides the quoting: `"{{$body 'n'}}"` answers a string, `{{$body 'n'}}` a number.
//! Nothing else is evaluated; a token this module does not know is left as written.

use std::cell::OnceCell;
use std::fmt;
use std::sync::Arc;

use preman_errors::PremanError;
use preman_vars::dynamic::is_supported_dynamic_variable;
use preman_vars::interpolate::{DynamicSource, next_token};
use serde_json::Value;

use crate::matcher::CallHead;
use crate::route::{
    PATH_VARIABLE_MARK, Route, Segment, json_of, parse_query, percent_decode, split_path,
};

const BODY: &str = "$body";
const QUERY_PARAMS: &str = "$queryParams";
const HEADERS: &str = "$headers";
const PATH_SEGMENTS: &str = "$pathSegments";
const DYNAMIC_MARK: char = '$';
const JSON_PATH_SEPARATOR: char = '.';
/// Postman quotes arguments with `'`; `"` is accepted too, as a hand-written example may use it.
const QUOTES: [char; 2] = ['\'', '"'];
const NO_GENERATOR: &str = "the mock has no dynamic variable generator";

type Generate = dyn Fn(&str) -> Result<String, PremanError> + Send + Sync;

/// Where an answer's `{{$randomUUID}}` and the other dynamic variables get their values. The
/// generators are faker-js behind `preman-runner`, which the mock may not reach (record 122), so
/// the front end hands them in; without one those tokens are left as written.
#[derive(Clone, Default)]
pub struct DynamicValues(Option<Arc<Generate>>);

impl DynamicValues {
    pub fn new(
        generate: impl Fn(&str) -> Result<String, PremanError> + Send + Sync + 'static,
    ) -> Self {
        DynamicValues(Some(Arc::new(generate)))
    }

    /// Each value drawn from a fresh clone of `source`, so a shared handle such as the runner's
    /// `SharedFaker` serves every answer.
    pub fn from_source<S: DynamicSource + Clone + Send + Sync + 'static>(source: S) -> Self {
        DynamicValues::new(move |name| source.clone().generate(name))
    }
}

impl DynamicSource for DynamicValues {
    fn generate(&mut self, name: &str) -> Result<String, PremanError> {
        match &self.0 {
            Some(generate) => generate(name),
            None => Err(PremanError::new(NO_GENERATOR)),
        }
    }
}

impl fmt::Debug for DynamicValues {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let shown = if self.0.is_some() {
            "generator"
        } else {
            "none"
        };
        f.debug_tuple("DynamicValues").field(&shown).finish()
    }
}

/// Two configurations agree when they hold the same generator, not merely an equal one.
impl PartialEq for DynamicValues {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Some(one), Some(other)) => Arc::ptr_eq(one, other),
            (None, None) => true,
            _ => false,
        }
    }
}

impl Eq for DynamicValues {}

/// Fills the texts of one answer from one call; the call's body is parsed once, on the first
/// `{{$body}}` that asks for it.
pub struct Filler<'c, 'a> {
    route: &'c Route,
    call: &'c CallHead<'a>,
    body: OnceCell<Option<Value>>,
}

impl<'c, 'a> Filler<'c, 'a> {
    pub fn new(route: &'c Route, call: &'c CallHead<'a>) -> Self {
        Filler {
            route,
            call,
            body: OnceCell::new(),
        }
    }

    /// `text` with every token this module knows replaced; dynamic variables are drawn from
    /// `dynamic`, one fresh value per token.
    pub fn fill(&self, text: &str, dynamic: &mut dyn DynamicSource) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some((start, end, inner)) = next_token(rest) {
            out.push_str(&rest[..start]);
            match self.value(inner.trim(), dynamic) {
                Some(value) => out.push_str(&value),
                None => out.push_str(&rest[start..end]),
            }
            rest = &rest[end..];
        }
        out.push_str(rest);
        out
    }

    /// The token's value, or `None` to leave it as written. A lookup that finds nothing answers
    /// its second argument, else empty.
    fn value(&self, token: &str, dynamic: &mut dyn DynamicSource) -> Option<String> {
        let words = words(token)?;
        let (name, args) = words.split_first()?;
        let arg = |at: usize| args.get(at).map(String::as_str);
        let found = match name.as_str() {
            BODY => self.body_value(arg(0).unwrap_or_default()),
            QUERY_PARAMS => {
                let key = arg(0).unwrap_or_default();
                parse_query(self.call.query)
                    .into_iter()
                    .find(|(name, _)| name == key)
                    .map(|(_, value)| value)
            }
            HEADERS => {
                let key = arg(0).unwrap_or_default();
                self.call
                    .headers
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case(key))
                    .map(|(_, value)| value.clone())
            }
            PATH_SEGMENTS => arg(0)
                .and_then(|at| at.parse::<usize>().ok())
                .and_then(|at| split_path(self.call.path).get(at).copied())
                .map(|segment| percent_decode(segment, false)),
            _ if !args.is_empty() => return None,
            dynamic_name
                if dynamic_name.starts_with(DYNAMIC_MARK)
                    && is_supported_dynamic_variable(dynamic_name.to_string()).unwrap_or(false) =>
            {
                return dynamic.generate(dynamic_name).ok();
            }
            wildcard => return self.wildcard(wildcard),
        };
        Some(found.unwrap_or_else(|| arg(1).unwrap_or_default().to_string()))
    }

    /// The JSON value at a dot path of the call's body (a number indexes an array; an empty path
    /// is the whole body): a string as its text, anything else as compact JSON.
    fn body_value(&self, path: &str) -> Option<String> {
        let root = self.body.get_or_init(|| json_of(self.call.body)).as_ref()?;
        let found = if path.is_empty() {
            root
        } else {
            path.split(JSON_PATH_SEPARATOR)
                .try_fold(root, |value, part| match value {
                    Value::Object(map) => map.get(part),
                    Value::Array(items) => items.get(part.parse::<usize>().ok()?),
                    _ => None,
                })?
        };
        Some(match found {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        })
    }

    /// The call's path segment where the route has a wildcard of this name, percent-decoded.
    fn wildcard(&self, name: &str) -> Option<String> {
        let at = self.route.segments.iter().position(
            |segment| matches!(segment, Segment::Wildcard(raw) if wildcard_name(raw) == Some(name)),
        )?;
        split_path(self.call.path)
            .get(at)
            .map(|segment| percent_decode(segment, false))
    }
}

/// `orderId` for a `:orderId` or `{{orderId}}` segment; `None` for a segment that holds a token
/// among other text, whose call segment is not the variable's value alone.
fn wildcard_name(raw: &str) -> Option<&str> {
    if let Some(name) = raw.strip_prefix(PATH_VARIABLE_MARK) {
        return Some(name);
    }
    match next_token(raw) {
        Some((0, end, inner)) if end == raw.len() => Some(inner.trim()),
        _ => None,
    }
}

/// A token's words: its name, then its arguments, each quoted or bare. `None` when a quote is
/// left open, so the token stays as written.
fn words(token: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut rest = token.trim_start();
    while !rest.is_empty() {
        let quote = rest.chars().next().filter(|first| QUOTES.contains(first));
        let (word, after) = match quote {
            Some(quote) => {
                let inside = &rest[quote.len_utf8()..];
                let close = inside.find(quote)?;
                (&inside[..close], &inside[close + quote.len_utf8()..])
            }
            None => rest.split_at(rest.find(char::is_whitespace).unwrap_or(rest.len())),
        };
        words.push(word.to_string());
        rest = after.trim_start();
    }
    Some(words)
}

#[cfg(test)]
mod tests {
    use preman_vars::interpolate::NoGenerators;
    use serde_json::json;

    use super::*;
    use crate::answer::example_answer;
    use crate::route::{ExampleId, RouteTable, routes_from};
    use crate::testing::{example, request, saved};

    /// One example on `url` whose response body is `body`.
    fn answering(url: &str, body: &str) -> RouteTable {
        let get = request("Order", "GET");
        let entry = example(
            &get,
            &saved("Order", "GET", url, 200),
            json!({ "body": { "type": "json", "content": body } }),
        );
        routes_from(&[(get, vec![entry])], &|_, _| None)
    }

    fn filled(table: &RouteTable, call: &CallHead<'_>, dynamic: &mut dyn DynamicSource) -> String {
        let answer = example_answer(table, ExampleId(0), call, dynamic);
        String::from_utf8(answer.body).expect("a text body")
    }

    fn head<'a>(path: &'a str, query: &'a str, headers: &'a [(String, String)]) -> CallHead<'a> {
        CallHead {
            method: "GET",
            path,
            query,
            headers,
            body: &[],
        }
    }

    #[test]
    fn given_wildcard_token_in_body_when_answering_then_segment_echoed() {
        for url in ["/orders/{{orderId}}/lines", "/orders/:orderId/lines"] {
            let t = answering(url, r#"{"orderId":"{{orderId}}","again":"{{ orderId }}"}"#);
            let call = head("/orders/abc%20123/lines", "", &[]);
            assert_eq!(
                filled(&t, &call, &mut NoGenerators),
                r#"{"orderId":"abc 123","again":"abc 123"}"#,
                "{url}"
            );
        }
    }

    #[test]
    fn given_body_token_with_default_when_path_missing_then_default() {
        let t = answering(
            "/orders",
            r#"{"id":{{$body 'user.id' 'none'}},"tag":"{{$body 'tags.1'}}","gone":"{{$body 'user.age' 'none'}}","empty":"{{$body 'nope'}}"}"#,
        );
        let mut call = head("/orders", "", &[]);
        call.body = br#"{"user":{"id":7},"tags":["a","b"]}"#;
        assert_eq!(
            filled(&t, &call, &mut NoGenerators),
            r#"{"id":7,"tag":"b","gone":"none","empty":""}"#
        );
        call.body = b"not json";
        assert_eq!(
            filled(&t, &call, &mut NoGenerators),
            r#"{"id":none,"tag":"","gone":"none","empty":""}"#
        );
    }

    #[test]
    fn given_query_and_header_tokens_when_answering_then_filled() {
        let t = answering(
            "/orders",
            r#"{"q":"{{$queryParams 'q'}}","tenant":"{{$headers 'x-tenant'}}","second":"{{$pathSegments "1"}}","none":"{{$queryParams 'missing'}}"}"#,
        );
        let headers = vec![("X-Tenant".to_string(), "acme".to_string())];
        let call = head("/orders/a%2Fb", "q=hello+world&x=1", &headers);
        assert_eq!(
            filled(&t, &call, &mut NoGenerators),
            r#"{"q":"hello world","tenant":"acme","second":"a/b","none":""}"#
        );
    }

    #[test]
    fn given_dynamic_variable_when_answering_twice_then_values_differ() {
        let t = answering(
            "/orders",
            r#"{"trace":"{{$randomUUID}}","at":{{$timestamp}}}"#,
        );
        let drawn = std::sync::atomic::AtomicUsize::new(0);
        let counter = Arc::new(drawn);
        let shared = Arc::clone(&counter);
        let mut dynamic = DynamicValues::new(move |name| {
            let n = shared.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Ok(format!("{name}-{n}"))
        });
        let call = head("/orders", "", &[]);
        let first = filled(&t, &call, &mut dynamic);
        let second = filled(&t, &call, &mut dynamic);
        assert_eq!(first, r#"{"trace":"$randomUUID-0","at":$timestamp-1}"#);
        assert_ne!(first, second);
    }

    #[test]
    fn given_unknown_token_when_answering_then_left_as_written() {
        let t = answering(
            "/orders",
            r#"{"a":"{{http_url}}","b":"{{$nope}}","c":"{{$randomUUID}}","d":"{{$body 'open}}","e":"{{other 'x'}}"}"#,
        );
        let call = head("/orders", "", &[]);
        assert_eq!(
            filled(&t, &call, &mut NoGenerators),
            r#"{"a":"{{http_url}}","b":"{{$nope}}","c":"{{$randomUUID}}","d":"{{$body 'open}}","e":"{{other 'x'}}"}"#
        );
    }

    #[test]
    fn given_token_in_header_value_when_answering_then_filled_and_length_after() {
        let get = request("Order", "GET");
        let entry = example(
            &get,
            &saved("Order", "GET", "/orders/:id", 200),
            json!({
                "headers": { "Location": "/orders/{{id}}" },
                "body": { "type": "text", "content": "{{id}}" },
            }),
        );
        let t = routes_from(&[(get, vec![entry])], &|_, _| None);
        let call = head("/orders/12345", "", &[]);
        let answer = example_answer(&t, ExampleId(0), &call, &mut NoGenerators);
        assert_eq!(answer.header("location"), Some("/orders/12345"));
        assert_eq!(answer.body, b"12345");
        assert_eq!(answer.header("content-length"), Some("5"));
    }
}
