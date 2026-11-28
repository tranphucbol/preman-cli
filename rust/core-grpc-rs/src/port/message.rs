//! `grpc/message.ts`: a request's message body turned into the value that goes on the wire.
//! Decision 047 says why a comment here is not data.

use core_errors_rs::PremanError;
use core_http_rs::port::headers::js_trim;
use serde_json::{Map, Value};

/// `parseMessageBody`: an empty body, or one that is nothing but comments, is `{}`.
pub fn parse_message_body(raw: &str, label: &str) -> Result<Value, PremanError> {
    if js_trim(raw).is_empty() {
        return Ok(Value::Object(Map::new()));
    }
    // INFALLIBLE: both helpers return Err only for arguments the bridge could not read.
    let source = core_json_rs::port::mask_comments(raw.to_owned()).unwrap_or_default();
    if js_trim(&source).is_empty() {
        return Ok(Value::Object(Map::new()));
    }
    core_protobuf_rs::json::parse(&source).map_err(|message| {
        let details =
            core_json_rs::port::offending_line(raw.to_owned(), message.clone()).unwrap_or_default();
        PremanError::new(format!("{label}: {message}")).with_details(details)
    })
}
