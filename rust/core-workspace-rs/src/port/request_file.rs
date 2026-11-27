//! Port of `request-file.ts`: a request file, checked against its kind's schema.

use core_errors_rs::PremanError;
use core_yaml_rs::Value;
use core_yaml_rs::check::{Issue, safe_parse};
use core_yaml_rs::parse::{Mode, parse};

use super::collections::RequestEntry;
use super::discover::{ROOT_PATH, or_empty};
use super::schemas::{GRPC_REQUEST, HTTP_REQUEST, OTHER_REQUEST};
use super::text::read_utf8;

pub const GRPC_KIND: &str = "grpc-request";
pub const HTTP_KIND: &str = "http-request";
/// The `$kind` values preman can invoke, in the order the error lists them.
pub const RUNNABLE_KINDS: [&str; 2] = [GRPC_KIND, HTTP_KIND];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protocol {
    Grpc,
    Http,
}

impl Protocol {
    pub fn name(self) -> &'static str {
        match self {
            Protocol::Grpc => "grpc",
            Protocol::Http => "http",
        }
    }
}

/// `ParsedRequest`: the protocol, and the request as zod outputs it (defaults applied).
#[derive(Clone, Debug, PartialEq)]
pub struct ParsedRequest {
    pub protocol: Protocol,
    pub request: Value,
}

fn shape_error(entry: &RequestEntry, issues: &[Issue]) -> PremanError {
    PremanError::new(format!("unexpected shape in {}", entry.file_path))
        .with_details(issues.iter().map(|i| i.line(ROOT_PATH)))
}

/// `String(kind)` for the kinds a document can hold.
fn shown(kind: Option<&Value>) -> String {
    match kind {
        None => "undefined".into(),
        Some(Value::Seq(items)) => items
            .iter()
            .map(|v| match v {
                Value::Null => String::new(),
                v => shown(Some(v)),
            })
            .collect::<Vec<_>>()
            .join(","),
        Some(Value::Map(_)) => "[object Object]".into(),
        Some(Value::Other(other)) => match other {
            core_yaml_rs::Other::Set => "[object Set]".into(),
            core_yaml_rs::Other::OrderedMap => "[object Map]".into(),
            core_yaml_rs::Other::Binary | core_yaml_rs::Other::Date => "[object Object]".into(),
        },
        Some(v) => v.js_string().unwrap_or_default(),
    }
}

/// `parseRequestDocument`: validate an already-parsed document.
pub fn parse_request_document(
    raw: &Value,
    entry: &RequestEntry,
) -> Result<ParsedRequest, PremanError> {
    let kind = raw.get("$kind");
    let (protocol, schema) = match kind.and_then(Value::as_str) {
        Some(GRPC_KIND) => (Protocol::Grpc, &GRPC_REQUEST),
        Some(HTTP_KIND) => (Protocol::Http, &HTTP_REQUEST),
        _ => {
            let shown = match safe_parse(&OTHER_REQUEST, raw) {
                Ok(other) => other
                    .get("$kind")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                Err(_) => shown(kind),
            };
            return Err(PremanError::new(format!(
                "\"{}\" is a {shown}, which preman does not support yet",
                entry.name
            ))
            .with_details([format!("supported kinds: {}", RUNNABLE_KINDS.join(", "))]));
        }
    };
    let request = safe_parse(schema, raw).map_err(|issues| shape_error(entry, &issues))?;
    Ok(ParsedRequest { protocol, request })
}

/// `parseRequestFile`. A YAML error reaches the caller as the parser's own message, unwrapped,
/// as the TypeScript lets it through.
pub fn parse_request_file(entry: &RequestEntry) -> Result<ParsedRequest, PremanError> {
    let raw = read_utf8(&entry.file_path)
        .and_then(|text| parse(&text, Mode::Strict))
        .map_err(PremanError::new)?;
    parse_request_document(&or_empty(raw), entry)
}
