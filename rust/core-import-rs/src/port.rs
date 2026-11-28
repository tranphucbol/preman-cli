//! The Rust port of `packages/core/src/import/`.
//!
//! This file is the bridge surface only (strings in, JSON out); the Rust API is in `port/`, where
//! failures are `PremanError`s with their details and exit code. Across napi only the message
//! survives; `tests/errors.rs` replays the rest against what the TypeScript threw.

#![forbid(unsafe_code)]

pub mod curl;
pub mod grpcurl;
pub mod plan;
pub mod shell;
pub mod text;

const CURL_ORDER: &[&str] = &[
    "method",
    "url",
    "headers",
    "queryParams",
    "body",
    "auth",
    "dropped",
    "warnings",
];
const GRPCURL_ORDER: &[&str] = &[
    "url",
    "methodPath",
    "message",
    "metadata",
    "protos",
    "dropped",
    "warnings",
];

fn to_value<T: serde::Serialize>(value: &T) -> Result<serde_json::Value, String> {
    serde_json::to_value(value).map_err(|error| error.to_string())
}

/// The original returns its optional fields as present-but-`undefined` keys, in declaration
/// order; serde leaves a `None` out. Rebuilds `value` with every key of `order`, missing ones as
/// `undefined`, so the result crosses the bridge with the original's shape.
fn with_undefined(value: &mut serde_json::Value, order: &[&str]) {
    let serde_json::Value::Object(object) = value else {
        return;
    };
    let mut rebuilt = serde_json::Map::with_capacity(order.len());
    for key in order {
        let field = object.remove(*key).unwrap_or_else(crate::js::undefined);
        rebuilt.insert((*key).to_string(), field);
    }
    rebuilt.append(object);
    *object = rebuilt;
}

/// Port of `nameForUrl` (`packages/core/src/import/curl.ts:287`).
pub fn name_for_url(url: String) -> Result<String, String> {
    Ok(curl::name_for_url(&url))
}

/// Port of `looksLikeUrl` (`packages/core/src/import/curl.ts:303`).
pub fn looks_like_url(word: String) -> Result<bool, String> {
    Ok(curl::looks_like_url(&word))
}

/// Port of `parseCurl` (`packages/core/src/import/curl.ts:579`).
pub fn parse_curl(words: Vec<String>) -> Result<serde_json::Value, String> {
    let parsed = curl::parse_curl(&words)?;
    let mut value = to_value(&parsed)?;
    if let (Some(curl::ParsedBody::Formdata { formdata }), Some(entries)) = (
        &parsed.body,
        value
            .pointer_mut("/body/formdata")
            .and_then(|v| v.as_array_mut()),
    ) {
        for (entry, json) in formdata.iter().zip(entries) {
            if !entry.bare {
                let filled = if entry.value.is_some() {
                    "value"
                } else {
                    "src"
                };
                with_undefined(json, &["key", "type", filled, "contentType"]);
            }
        }
    }
    with_undefined(&mut value, CURL_ORDER);
    Ok(value)
}

/// Port of `nameForMethod` (`packages/core/src/import/grpcurl.ts:148`).
pub fn name_for_method(method_path: String) -> Result<String, String> {
    Ok(grpcurl::name_for_method(&method_path))
}

/// Port of `parseGrpcurl` (`packages/core/src/import/grpcurl.ts:296`).
pub fn parse_grpcurl(words: Vec<String>) -> Result<serde_json::Value, String> {
    let mut value = to_value(&grpcurl::parse_grpcurl(&words)?)?;
    with_undefined(&mut value, GRPCURL_ORDER);
    Ok(value)
}

/// Port of `splitWords` (`packages/core/src/import/shell.ts:175`).
pub fn split_words(text: String) -> Result<Vec<String>, String> {
    Ok(shell::split_words(&text)?)
}
