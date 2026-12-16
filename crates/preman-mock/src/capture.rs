//! A call the listener received, as the front ends keep and print it (decision 1: every call is
//! captured, whoever answered it). Plain data with no socket in it, so a front end that never
//! listens can still read one.

use serde::{Deserialize, Serialize};

/// How a captured body is written: as it came when it is UTF-8, else base64.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BodyEncoding {
    #[default]
    Text,
    Base64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapturedHeader {
    pub key: String,
    pub value: String,
}

/// Which of the mock's answers a call got; `x-preman-mock` on the answer says the same.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum AnswerKind {
    Example {
        request_file: String,
        example_file: String,
        name: String,
    },
    Ambiguous {
        candidates: Vec<AmbiguousCandidate>,
    },
    /// preman's `404` naming the near routes.
    NoMatch,
    /// The answer the user set for calls no example matches.
    Unmatched,
    /// Not answered by the mock at all: a foreign `Host` (`421`) or a body over the limit (`413`).
    Refused,
    /// A CORS preflight no example routes, answered by the listener (decision 10).
    Preflight,
    /// A code mock's script, or a scenario condition in its place (record 125).
    Script(Box<ScriptAnswer>),
}

/// Which code mock answered a call, under which scenario and session, and what its script wrote
/// while the call ran.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptAnswer {
    /// The mock's name.
    pub mock: String,
    /// The mock's `id`, else its folder: what its state and captures are kept under, so a
    /// renamed slug keeps them.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub key: String,
    pub scenario: String,
    /// What `x-mock-scenario` asked for when the mock has no such scenario: the default answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unknown_scenario: Option<String>,
    /// The `pm.state` session: `shared`, or the call's `x-mock-session`.
    pub session: String,
    /// Added by the scenario's `latency` condition.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay_ms: Option<u64>,
    /// How the call ended when the handler did not answer it itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<ScriptEnd>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<ScriptNote>,
    /// Notes past the per-call limit, counted and not kept.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub notes_dropped: u32,
}

fn is_zero(count: &u32) -> bool {
    *count == 0
}

/// What answered a code mock's call in place of its handler.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ScriptEnd {
    /// The scenario's `error` or `chaos` condition.
    Injected { condition: String, status: u16 },
    /// The scenario's `rate_limit` condition: past its calls per minute.
    RateLimited { requests_per_minute: u32 },
    /// The handler threw or its promise rejected before it answered.
    HandlerError {
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stack: Option<String>,
    },
    /// Nothing left to run could answer the call.
    NoAnswer,
    /// The handler's timers ran past the call timeout.
    TimedOut { ms: u64 },
    /// The script ran past its time without yielding; the realm was made again.
    Interrupted { ms: u64 },
    /// The script ran out of memory; the realm was made again.
    OutOfMemory,
    /// The scenario's file did not load.
    LoadFailed { message: String },
}

/// One line a code mock's script wrote while a call ran.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptNote {
    /// `log`, `info`, `warn`, `error` or `debug` for the console; `passed`, `failed` or `skipped`
    /// for a `pm.test`; `state` for a `pm.state` change.
    pub kind: String,
    pub text: String,
    /// A failed test's error, an error's stack, or the value a state change wrote, as JSON.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// One line a code mock wrote outside a call (as its file loaded, from a timer), numbered in the
/// order it wrote them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MockLogRecord {
    pub seq: u64,
    /// Unix milliseconds.
    pub at: u64,
    #[serde(flatten)]
    pub note: ScriptNote,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AmbiguousCandidate {
    /// The request's label.
    pub request: String,
    pub example: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapturedCall {
    /// Counts up from 1 for each listener start.
    pub id: u64,
    /// Milliseconds since the Unix epoch, when the call's head arrived.
    pub at: u64,
    pub method: String,
    /// Raw, before percent-decoding.
    pub path: String,
    /// Raw, without the `?`; empty when the call had none.
    pub query: String,
    pub headers: Vec<CapturedHeader>,
    /// At most the listener's capture limit of the body; see `clipped`.
    pub body: String,
    pub body_encoding: BodyEncoding,
    /// The body's whole size in bytes, also when it was clipped or not read.
    pub body_size: u64,
    pub clipped: bool,
    /// The peer's address.
    pub remote: String,
    pub answer: AnswerKind,
    pub status: u16,
    pub duration_ms: u64,
    /// What the listener answered, for a front end that shows it beside the call; left out by a
    /// capture that predates it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response: Option<CapturedResponse>,
}

/// The answer a call got: its headers and as much of its body as the capture limit keeps.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapturedResponse {
    pub headers: Vec<CapturedHeader>,
    pub body: String,
    pub body_encoding: BodyEncoding,
    pub body_size: u64,
    pub clipped: bool,
}

impl CapturedResponse {
    /// `bytes` kept up to `limit`, written the way a call's body is.
    pub fn new(headers: Vec<CapturedHeader>, bytes: &[u8], limit: usize) -> Self {
        let kept = &bytes[..bytes.len().min(limit)];
        let (body, body_encoding) = encode_body(kept);
        CapturedResponse {
            headers,
            body,
            body_encoding,
            body_size: bytes.len() as u64,
            clipped: kept.len() < bytes.len(),
        }
    }
}

impl CapturedCall {
    /// The kept body's bytes, decoded from how it is written.
    pub fn body_bytes(&self) -> Vec<u8> {
        match self.body_encoding {
            BodyEncoding::Text => self.body.clone().into_bytes(),
            BodyEncoding::Base64 => decode_base64(&self.body),
        }
    }
}

/// The kept body as text when it is UTF-8, else as base64.
pub fn encode_body(bytes: &[u8]) -> (String, BodyEncoding) {
    match std::str::from_utf8(bytes) {
        Ok(text) => (text.to_string(), BodyEncoding::Text),
        Err(_) => {
            use base64::Engine;
            (
                base64::engine::general_purpose::STANDARD.encode(bytes),
                BodyEncoding::Base64,
            )
        }
    }
}

fn decode_base64(text: &str) -> Vec<u8> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .decode(text)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn given_binary_body_when_encoded_then_base64_and_decodes_back() {
        let bytes = [0xff, 0x00, 0x41];
        let (body, encoding) = encode_body(&bytes);
        assert_eq!(encoding, BodyEncoding::Base64);
        let call = CapturedCall {
            id: 1,
            at: 0,
            method: "POST".into(),
            path: "/hooks".into(),
            query: String::new(),
            headers: Vec::new(),
            body,
            body_encoding: encoding,
            body_size: 3,
            clipped: false,
            remote: "127.0.0.1:1".into(),
            answer: AnswerKind::NoMatch,
            status: 404,
            duration_ms: 0,
            response: None,
        };
        assert_eq!(call.body_bytes(), bytes);
    }

    #[test]
    fn given_example_answer_when_serialized_then_kind_tagged_camel_case() {
        let answer = AnswerKind::Example {
            request_file: "a.request.yaml".into(),
            example_file: "a.example.yaml".into(),
            name: "A".into(),
        };
        assert_eq!(
            serde_json::to_value(&answer).ok(),
            Some(json!({
                "kind": "example",
                "requestFile": "a.request.yaml",
                "exampleFile": "a.example.yaml",
                "name": "A",
            }))
        );
        assert_eq!(
            serde_json::to_value(AnswerKind::NoMatch).ok(),
            Some(json!({ "kind": "noMatch" }))
        );
    }
}
