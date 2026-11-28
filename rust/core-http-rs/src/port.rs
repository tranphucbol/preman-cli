//! The Rust port of `packages/core/src/http/`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

pub mod auth;
pub mod body;
pub mod cookies;
pub mod date;
pub mod engine;
pub mod headers;
pub mod invoke;
pub mod json;
pub mod query;
pub mod request;
pub mod sse;
pub mod target;
pub mod transport;

/// Port of `applyAuth` (`packages/core/src/http/auth.ts:35`).
pub fn apply_auth(options: serde_json::Value) -> Result<Vec<String>, String> {
    let _ = &options;
    unimplemented!("port `applyAuth` from packages/core/src/http/auth.ts")
}

/// Port of `readRequestBody` (`packages/core/src/http/body.ts:227`).
pub fn read_request_body(request: serde_json::Value) -> Result<serde_json::Value, String> {
    let _ = &request;
    unimplemented!("port `readRequestBody` from packages/core/src/http/body.ts")
}

/// Port of `serializeUrlencoded` (`packages/core/src/http/body.ts:257`).
pub fn serialize_urlencoded(entries: Vec<serde_json::Value>) -> Result<String, String> {
    let _ = &entries;
    unimplemented!("port `serializeUrlencoded` from packages/core/src/http/body.ts")
}

/// Port of `renderBody` (`packages/core/src/http/body.ts:262`).
pub fn render_body(
    body: serde_json::Value,
    store: serde_json::Value,
) -> Result<Option<String>, String> {
    let _ = (&body, &store);
    unimplemented!("port `renderBody` from packages/core/src/http/body.ts")
}

/// Port of `normalizeKeyValues` (`packages/core/src/http/headers.ts:48`).
pub fn normalize_key_values(
    source: Option<serde_json::Value>,
    label: String,
) -> Result<Vec<serde_json::Value>, String> {
    let _ = (&source, &label);
    unimplemented!("port `normalizeKeyValues` from packages/core/src/http/headers.ts")
}

/// Port of `findHeader` (`packages/core/src/http/headers.ts:53`).
pub fn find_header(
    headers: Vec<serde_json::Value>,
    name: String,
) -> Result<Option<serde_json::Value>, String> {
    let _ = (&headers, &name);
    unimplemented!("port `findHeader` from packages/core/src/http/headers.ts")
}

/// Port of `hasHeader` (`packages/core/src/http/headers.ts:58`).
pub fn has_header(headers: Vec<serde_json::Value>, name: String) -> Result<bool, String> {
    let _ = (&headers, &name);
    unimplemented!("port `hasHeader` from packages/core/src/http/headers.ts")
}

/// Port of `setHeaderIfAbsent` (`packages/core/src/http/headers.ts:63`).
pub fn set_header_if_absent(
    headers: Vec<serde_json::Value>,
    name: String,
    value: String,
) -> Result<(), String> {
    let _ = (&headers, &name, &value);
    unimplemented!("port `setHeaderIfAbsent` from packages/core/src/http/headers.ts")
}

/// Port of `replaceHeader` (`packages/core/src/http/headers.ts:79`).
pub fn replace_header(
    headers: Vec<serde_json::Value>,
    name: String,
    value: String,
) -> Result<Vec<String>, String> {
    let _ = (&headers, &name, &value);
    unimplemented!("port `replaceHeader` from packages/core/src/http/headers.ts")
}

/// Port of `dropEmptyValues` (`packages/core/src/http/headers.ts:100`).
pub fn drop_empty_values(
    headers: Vec<serde_json::Value>,
) -> Result<Vec<serde_json::Value>, String> {
    let _ = &headers;
    unimplemented!("port `dropEmptyValues` from packages/core/src/http/headers.ts")
}

/// Port of `toOutgoingHeaders` (`packages/core/src/http/headers.ts:111`).
pub fn to_outgoing_headers(headers: Vec<serde_json::Value>) -> Result<serde_json::Value, String> {
    let _ = &headers;
    unimplemented!("port `toOutgoingHeaders` from packages/core/src/http/headers.ts")
}

/// Port of `mergeQuery` (`packages/core/src/http/query.ts:10`).
pub fn merge_query(
    url: serde_json::Value,
    params: Vec<serde_json::Value>,
) -> Result<Vec<String>, String> {
    let _ = (&url, &params);
    unimplemented!("port `mergeQuery` from packages/core/src/http/query.ts")
}

/// Port of `finaliseHttpRequest` (`packages/core/src/http/request.ts:208`).
pub fn finalise_http_request(
    request: serde_json::Value,
    target: serde_json::Value,
    prepared_body: Option<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    let _ = (&request, &target, &prepared_body);
    unimplemented!("port `finaliseHttpRequest` from packages/core/src/http/request.ts")
}

/// Port of `isEventStream` (`packages/core/src/http/sse.ts:33`).
pub fn is_event_stream(content_type: Option<String>) -> Result<bool, String> {
    let _ = &content_type;
    unimplemented!("port `isEventStream` from packages/core/src/http/sse.ts")
}

/// Port of `pathPortion` (`packages/core/src/http/target.ts:38`).
pub fn path_portion(raw_url: String) -> Result<String, String> {
    let _ = &raw_url;
    unimplemented!("port `pathPortion` from packages/core/src/http/target.ts")
}

/// Port of `resolveHttpUrl` (`packages/core/src/http/target.ts:82`).
pub fn resolve_http_url(options: serde_json::Value) -> Result<serde_json::Value, String> {
    let _ = &options;
    unimplemented!("port `resolveHttpUrl` from packages/core/src/http/target.ts")
}

/// Port of class `CookieJar` (`packages/core/src/http/cookies.ts:107`): holds the instance state.
pub struct CookieJar {}

impl CookieJar {
    /// Port of `CookieJar` constructor (`packages/core/src/http/cookies.ts:107`).
    pub fn new() -> Result<Self, String> {
        unimplemented!("port the `CookieJar` constructor")
    }

    /// Port of `CookieJar.storeFrom` (`packages/core/src/http/cookies.ts:113`).
    pub fn store_from(
        &mut self,
        url: serde_json::Value,
        set_cookie_headers: Vec<String>,
    ) -> Result<(), String> {
        let _ = (&url, &set_cookie_headers);
        unimplemented!("port `CookieJar.storeFrom`")
    }

    /// Port of `CookieJar.headerFor` (`packages/core/src/http/cookies.ts:133`).
    pub fn header_for(&mut self, url: serde_json::Value) -> Result<Option<String>, String> {
        let _ = &url;
        unimplemented!("port `CookieJar.headerFor`")
    }

    /// Port of `CookieJar.get` (`packages/core/src/http/cookies.ts:145`).
    pub fn get(&mut self, name: String) -> Result<Option<String>, String> {
        let _ = &name;
        unimplemented!("port `CookieJar.get`")
    }

    /// Port of `CookieJar.has` (`packages/core/src/http/cookies.ts:150`).
    pub fn has(&mut self, name: String) -> Result<bool, String> {
        let _ = &name;
        unimplemented!("port `CookieJar.has`")
    }

    /// Port of `CookieJar.toObject` (`packages/core/src/http/cookies.ts:154`).
    pub fn to_object(&mut self) -> Result<serde_json::Value, String> {
        unimplemented!("port `CookieJar.toObject`")
    }

    /// Port of `CookieJar.all` (`packages/core/src/http/cookies.ts:161`).
    pub fn all(&mut self) -> Result<Vec<serde_json::Value>, String> {
        unimplemented!("port `CookieJar.all`")
    }
}

/// Port of class `SseParser` (`packages/core/src/http/sse.ts:70`): holds the instance state.
pub struct SseParser {}

impl SseParser {
    /// Port of `SseParser` constructor (`packages/core/src/http/sse.ts:70`).
    pub fn new() -> Result<Self, String> {
        unimplemented!("port the `SseParser` constructor")
    }

    /// Port of `SseParser.push` (`packages/core/src/http/sse.ts:82`).
    pub fn push(
        &mut self,
        chunk: serde_json::Value,
        at: f64,
    ) -> Result<Vec<serde_json::Value>, String> {
        let _ = (&chunk, &at);
        unimplemented!("port `SseParser.push`")
    }

    /// Port of `SseParser.end` (`packages/core/src/http/sse.ts:94`).
    pub fn end(&mut self, at: f64) -> Result<Vec<serde_json::Value>, String> {
        let _ = &at;
        unimplemented!("port `SseParser.end`")
    }
}
