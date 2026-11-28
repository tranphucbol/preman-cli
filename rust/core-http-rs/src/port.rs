//! The Rust port of `packages/core/src/http/`.
//!
//! Rust callers use the modules below (`core::http` in the glossary): [`request`] builds a
//! request, [`invoke`] sends it, [`engine`] lends both to `pm.sendRequest`. This file is only the
//! JS-facing surface the bindings call, over the pure helpers: it takes values as JSON, in the
//! shape `record/original.mjs` hands the original (URLs as their `href`, a store as its fields,
//! and a mutated argument returned beside the result).
//!
//! Dynamic values come from an injected `DynamicSource`; the bindings have none
//! ([`NoGenerators`]), so a value holding `{{$guid}}` fails here where the original draws one.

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

use core_errors_rs::PremanError;
use core_scripts_rs::send::HeaderValue;
use core_vars_rs::port::interpolate::NoGenerators;
use core_vars_rs::port::store::{Scope, VariableStore};
use indexmap::IndexMap;
use serde_json::{Map, Value, json};
use url::Url;

use crate::js;
use headers::KeyValue;

/// Port of `applyAuth` (`packages/core/src/http/auth.ts:35`): `{warnings, headers, url}`.
pub fn apply_auth(options: Value) -> Result<Value, String> {
    let auth = headers::json_to_yaml(&options["auth"]);
    let mut list = key_values(&options["headers"]);
    let mut url = url_of(&options["url"])?;
    let store = store_from_js(&options["store"])?;
    let warnings = auth::apply_auth(
        auth.as_ref(),
        &mut list,
        &mut url,
        &store,
        &mut NoGenerators,
    )
    .map_err(message)?;
    Ok(json!({ "warnings": warnings, "headers": key_values_json(&list), "url": url.as_str() }))
}

/// Port of `readRequestBody` (`packages/core/src/http/body.ts:227`).
pub fn read_request_body(request: Value) -> Result<Value, String> {
    let url = js_string(&request["url"]);
    let parsed = body::read_request_body(request.get("body"), &url).map_err(message)?;
    let urlencoded = match &parsed.urlencoded {
        Some(entries) => key_values_json(entries),
        None => js::undefined(),
    };
    Ok(json!({ "mode": parsed.mode, "raw": parsed.raw, "urlencoded": urlencoded }))
}

/// Port of `serializeUrlencoded` (`packages/core/src/http/body.ts:257`).
pub fn serialize_urlencoded(entries: Vec<Value>) -> Result<String, String> {
    Ok(body::serialize_urlencoded(&key_values(&Value::Array(
        entries,
    ))))
}

/// Port of `renderBody` (`packages/core/src/http/body.ts:262`).
pub fn render_body(body: Value, store: Value) -> Result<Option<String>, String> {
    let parsed = body::RequestBody {
        mode: js_string(&body["mode"]),
        raw: js_string(&body["raw"]),
        urlencoded: body["urlencoded"]
            .as_array()
            .map(|_| key_values(&body["urlencoded"])),
    };
    let store = store_from_js(&store)?;
    body::render_body(&parsed, &store, &mut NoGenerators).map_err(message)
}

/// Port of `normalizeKeyValues` (`packages/core/src/http/headers.ts:48`).
pub fn normalize_key_values(source: Value, label: String) -> Result<Vec<Value>, String> {
    let entries = headers::normalize_key_values(Some(&source), &label).map_err(message)?;
    Ok(entries.iter().map(key_value_json).collect())
}

/// Port of `findHeader` (`packages/core/src/http/headers.ts:53`).
pub fn find_header(headers: Vec<Value>, name: String) -> Result<Option<Value>, String> {
    let list = key_values(&Value::Array(headers));
    Ok(headers::find_header(&list, &name).map(key_value_json))
}

/// Port of `hasHeader` (`packages/core/src/http/headers.ts:58`).
pub fn has_header(headers: Vec<Value>, name: String) -> Result<bool, String> {
    Ok(headers::has_header(
        &key_values(&Value::Array(headers)),
        &name,
    ))
}

/// Port of `setHeaderIfAbsent` (`packages/core/src/http/headers.ts:63`): the list it mutated.
pub fn set_header_if_absent(
    headers: Vec<Value>,
    name: String,
    value: String,
) -> Result<Vec<Value>, String> {
    let mut list = key_values(&Value::Array(headers));
    headers::set_header_if_absent(&mut list, &name, &value);
    Ok(list.iter().map(key_value_json).collect())
}

/// Port of `replaceHeader` (`packages/core/src/http/headers.ts:79`): `{displaced, headers}`.
pub fn replace_header(headers: Vec<Value>, name: String, value: String) -> Result<Value, String> {
    let mut list = key_values(&Value::Array(headers));
    let displaced = headers::replace_header(&mut list, &name, &value);
    Ok(json!({ "displaced": displaced, "headers": key_values_json(&list) }))
}

/// Port of `dropEmptyValues` (`packages/core/src/http/headers.ts:100`).
pub fn drop_empty_values(headers: Vec<Value>) -> Result<Vec<Value>, String> {
    let list = key_values(&Value::Array(headers));
    Ok(headers::drop_empty_values(&list)
        .iter()
        .map(key_value_json)
        .collect())
}

/// Port of `toOutgoingHeaders` (`packages/core/src/http/headers.ts:111`).
pub fn to_outgoing_headers(headers: Vec<Value>) -> Result<Value, String> {
    let list = key_values(&Value::Array(headers));
    Ok(header_map_json(&headers::to_outgoing_headers(&list)))
}

/// Port of `mergeQuery` (`packages/core/src/http/query.ts:10`): `{skipped, url}`.
pub fn merge_query(url: Value, params: Vec<Value>) -> Result<Value, String> {
    let mut url = url_of(&url)?;
    let skipped = query::merge_query(&mut url, &key_values(&Value::Array(params)));
    Ok(json!({ "skipped": skipped, "url": url.as_str() }))
}

/// Port of `isEventStream` (`packages/core/src/http/sse.ts:33`).
pub fn is_event_stream(content_type: Option<String>) -> Result<bool, String> {
    Ok(sse::is_event_stream(content_type.as_deref()))
}

/// Port of `pathPortion` (`packages/core/src/http/target.ts:38`).
pub fn path_portion(raw_url: String) -> Result<String, String> {
    Ok(target::path_portion(&raw_url))
}

/// Port of `resolveHttpUrl` (`packages/core/src/http/target.ts:82`): the URL as its `href`.
pub fn resolve_http_url(options: Value) -> Result<Value, String> {
    let optional = |key: &str| options.get(key).filter(|v| !js::is_undefined(v));
    let resolved = target::resolve_http_url(&target::ResolveHttpUrlOptions {
        raw_url: js_string(&options["rawUrl"]),
        override_url: optional("override").map(js_string),
        tls_override: optional("tlsOverride").map(|v| v.as_bool() == Some(true)),
    })
    .map_err(message)?;
    let target = &resolved.target;
    Ok(json!({
        "url": resolved.url.as_str(),
        "target": { "origin": target.origin, "tls": target.tls, "source": target.source },
        "warnings": resolved.warnings,
    }))
}

/// Port of class `CookieJar` (`packages/core/src/http/cookies.ts:107`), over [`cookies::CookieJar`].
pub struct CookieJar {
    jar: cookies::CookieJar,
}

impl CookieJar {
    /// Port of `CookieJar` constructor (`packages/core/src/http/cookies.ts:107`).
    pub fn new() -> Result<Self, String> {
        Ok(Self {
            jar: cookies::CookieJar::new(),
        })
    }

    /// Port of `CookieJar.storeFrom` (`packages/core/src/http/cookies.ts:113`).
    pub fn store_from(
        &mut self,
        url: Value,
        set_cookie_headers: Vec<String>,
    ) -> Result<(), String> {
        self.jar.store_from(&url_of(&url)?, &set_cookie_headers);
        Ok(())
    }

    /// Port of `CookieJar.headerFor` (`packages/core/src/http/cookies.ts:133`).
    pub fn header_for(&mut self, url: Value) -> Result<Option<String>, String> {
        Ok(self.jar.header_for(&url_of(&url)?))
    }

    /// Port of `CookieJar.get` (`packages/core/src/http/cookies.ts:145`).
    pub fn get(&mut self, name: String) -> Result<Option<String>, String> {
        Ok(self.jar.get(&name))
    }

    /// Port of `CookieJar.has` (`packages/core/src/http/cookies.ts:150`).
    pub fn has(&mut self, name: String) -> Result<bool, String> {
        Ok(self.jar.has(&name))
    }

    /// Port of `CookieJar.toObject` (`packages/core/src/http/cookies.ts:154`).
    pub fn to_object(&mut self) -> Result<Value, String> {
        let object: Map<String, Value> = self
            .jar
            .to_object()
            .into_iter()
            .map(|(name, value)| (name, Value::String(value)))
            .collect();
        Ok(Value::Object(object))
    }

    /// Port of `CookieJar.all` (`packages/core/src/http/cookies.ts:161`).
    pub fn all(&mut self) -> Result<Vec<Value>, String> {
        let cookie_json = |c: cookies::Cookie| {
            json!({
                "name": c.name,
                "value": c.value,
                "domain": c.domain,
                "path": c.path,
                "expiresAt": c.expires_at.map_or_else(js::undefined, js::number),
                "hostOnly": c.host_only,
                "httpOnly": c.http_only,
                "secure": c.secure,
            })
        };
        Ok(self.jar.all().into_iter().map(cookie_json).collect())
    }
}

/// Port of class `SseParser` (`packages/core/src/http/sse.ts:70`), over [`sse::SseParser`].
pub struct SseParser {
    parser: sse::SseParser,
}

impl SseParser {
    /// Port of `SseParser` constructor (`packages/core/src/http/sse.ts:70`).
    pub fn new() -> Result<Self, String> {
        Ok(Self {
            parser: sse::SseParser::new(),
        })
    }

    /// Port of `SseParser.push` (`packages/core/src/http/sse.ts:82`). A string passes through
    /// `StringDecoder.write` as it is; anything but bytes or text is the error Node throws.
    pub fn push(&mut self, chunk: Value, at: f64) -> Result<Vec<Value>, String> {
        let frames = match (&chunk, bytes_of(&chunk)) {
            (_, Some(bytes)) => self.parser.push(&bytes, at),
            (Value::String(text), None) => self.parser.push_text(text, at),
            _ => return Err(buffer_error(&chunk)),
        };
        Ok(frames.into_iter().map(frame_json).collect())
    }

    /// Port of `SseParser.end` (`packages/core/src/http/sse.ts:94`).
    pub fn end(&mut self, at: f64) -> Result<Vec<Value>, String> {
        Ok(self.parser.end(at).into_iter().map(frame_json).collect())
    }
}

fn frame_json(frame: sse::SseFrame) -> Value {
    json!({
        "seq": frame.seq,
        "at": js::number(frame.at),
        "event": frame.event,
        "data": frame.data,
        "id": frame.id,
    })
}

/// The bytes of a `Buffer` or `Uint8Array` argument as the bridge marks them.
fn bytes_of(value: &Value) -> Option<Vec<u8>> {
    let object = value.as_object().filter(|o| o.len() == 1)?;
    let list = object.get("$buffer").or_else(|| object.get("$bytes"))?;
    list.as_array()?
        .iter()
        .map(|b| b.as_u64().and_then(|b| u8::try_from(b).ok()))
        .collect()
}

/// Node's `ERR_INVALID_ARG_TYPE` for `StringDecoder.write`.
fn buffer_error(value: &Value) -> String {
    let received = match value {
        Value::Null => "null".to_owned(),
        Value::Bool(b) => format!("type boolean ({b})"),
        Value::Array(_) => "an instance of Array".to_owned(),
        Value::Object(_) if js::is_undefined(value) => "undefined".to_owned(),
        Value::Object(_) => "an instance of Object".to_owned(),
        other => format!(
            "type number ({})",
            js::as_number(other).map_or_else(String::new, js::number_to_string)
        ),
    };
    format!(
        "TypeError: The \"buf\" argument must be an instance of Buffer, TypedArray, or DataView. Received {received}"
    )
}

fn message(error: PremanError) -> String {
    error.message
}

/// `String(value)` for the scalars a recording passes where the original interpolates one.
fn js_string(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null => "null".to_owned(),
        Value::Bool(b) => b.to_string(),
        Value::Array(items) => items.iter().map(js_string).collect::<Vec<_>>().join(","),
        Value::Object(_) if js::is_undefined(value) => "undefined".to_owned(),
        Value::Object(_) => "[object Object]".to_owned(),
        Value::Number(_) => js::as_number(value).map_or_else(String::new, js::number_to_string),
    }
}

/// `new URL(String(value))`.
fn url_of(value: &Value) -> Result<Url, String> {
    Url::parse(&js_string(value)).map_err(|_| "TypeError: Invalid URL".to_owned())
}

/// A list of `{key, value, disabled?}` rows, as the helpers' callers build them.
fn key_values(value: &Value) -> Vec<KeyValue> {
    let rows = value.as_array().map(Vec::as_slice).unwrap_or_default();
    rows.iter()
        .map(|row| KeyValue {
            key: js_string(&row["key"]),
            value: js_string(&row["value"]),
            disabled: row["disabled"].as_bool(),
        })
        .collect()
}

fn key_value_json(entry: &KeyValue) -> Value {
    let mut row = json!({ "key": entry.key, "value": entry.value });
    if let (Some(disabled), Value::Object(fields)) = (entry.disabled, &mut row) {
        fields.insert("disabled".to_owned(), Value::Bool(disabled));
    }
    row
}

fn key_values_json(entries: &[KeyValue]) -> Value {
    Value::Array(entries.iter().map(key_value_json).collect())
}

fn header_map_json(headers: &IndexMap<String, HeaderValue>) -> Value {
    let object: Map<String, Value> = headers
        .iter()
        .map(|(name, value)| {
            let value = match value {
                HeaderValue::One(one) => json!(one),
                HeaderValue::Many(many) => json!(many),
            };
            (name.clone(), value)
        })
        .collect();
    Value::Object(object)
}

/// A `store` argument: a `VariableStore`'s own fields as they serialize, or the error the
/// original meets calling `store.get` on anything else. The reading core-auth-rs's bridge does.
fn store_from_js(value: &Value) -> Result<VariableStore, String> {
    let fields = value
        .as_object()
        .filter(|object| object.contains_key("scopes") && object.contains_key("dirty"));
    let Some(fields) = fields else {
        let receiver = if value.is_null() {
            "null"
        } else if js::is_undefined(value) {
            "undefined"
        } else {
            return Err("TypeError: store.get is not a function".to_owned()); // recorded-literal: V8's TypeError text
        };
        return Err(format!(
            "TypeError: Cannot read properties of {receiver} (reading 'get')"
        ));
    };
    let mut store = VariableStore::new();
    for scope in Scope::ALL {
        let entries = fields["scopes"][scope.name()]["$map"].as_array();
        let pairs = entries
            .into_iter()
            .flatten()
            .filter_map(|pair| Some((pair[0].as_str()?.to_owned(), pair[1].as_str()?.to_owned())));
        store = store.with_scope(scope, pairs.collect::<Vec<_>>());
    }
    Ok(store)
}
