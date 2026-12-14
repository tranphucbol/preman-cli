//! `grpc/message.ts`: a request's message body turned into the value that goes on the wire.
//! Decision 047 says why a comment here is not data.

use preman_errors::PremanError;
use preman_http::headers::js_trim;
use preman_protobuf::json::ParseError;
use serde_json::{Map, Value};

/// `parseMessageBody`: an empty body, or one that is nothing but comments, is `{}`.
pub fn parse_message_body(raw: &str, label: &str) -> Result<Value, PremanError> {
    parse_message_json(raw).map_err(|error| {
        let message = error.message;
        let details =
            preman_json::offending_line(raw.to_owned(), message.clone()).unwrap_or_default();
        PremanError::new(format!("{label}: {message}")).with_details(details)
    })
}

/// The JSON judgement of [`parse_message_body`], with the position it stopped at, for lint.
pub fn parse_message_json(raw: &str) -> Result<Value, ParseError> {
    if js_trim(raw).is_empty() {
        return Ok(Value::Object(Map::new()));
    }
    // INFALLIBLE: the helper returns Err only for arguments the bridge could not read.
    let source = preman_json::mask_comments(raw.to_owned()).unwrap_or_default();
    if js_trim(&source).is_empty() {
        return Ok(Value::Object(Map::new()));
    }
    preman_protobuf::json::parse_located(&source)
}
