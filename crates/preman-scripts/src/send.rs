//! Port of `scripts/send-request.ts`: `pm.sendRequest` up to the wire.
//!
//! `http/` is not in Rust yet, so what it does here (resolving the url, reading a header list,
//! applying auth, sending) is the [`HttpPort`] seam; the reading of the script's argument, the
//! interpolation and the content type stay here, in the TypeScript's order, so its errors win in
//! the same order.

use core_errors_rs::PremanError;
use core_vars_rs::port::interpolate::{DynamicSamples, DynamicSource, interpolate_strict};
use core_vars_rs::port::store::VariableStore;
use indexmap::IndexMap;

const CONTENT_TYPE: &str = "content-type";
const MODE_CONTENT_TYPES: [(&str, &str); 2] = [
    ("json", "application/json"),
    ("urlencoded", "application/x-www-form-urlencoded"),
];
const BAD_INPUT_HINT: &str = "pass a url string, or { url, method, header, body: { mode, raw } }";

/// One header of a side request (`KeyValue`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    pub key: String,
    pub value: String,
}

/// A header value as Node reports it: repeated headers arrive as a list.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(untagged)]
pub enum HeaderValue {
    One(String),
    Many(Vec<String>),
}

/// What `invokeHttp` is called with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpCall {
    pub url: String,
    pub method: String,
    pub headers: Vec<Header>,
    pub body: Option<String>,
    pub timeout_ms: u64,
}

/// What a script reads of `HttpInvokeResult`. `status_code` 0 means no response arrived.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HttpOutcome {
    pub ok: bool,
    pub status_code: u16,
    pub status_message: String,
    pub message: String,
    pub method: String,
    pub final_url: String,
    pub body: String,
    pub headers: IndexMap<String, HeaderValue>,
    pub duration_ms: u64,
}

/// Called once with the outcome, from any thread.
pub type Completion = Box<dyn FnOnce(Result<HttpOutcome, PremanError>) + Send>;

/// The parts of `http/` that `pm.sendRequest` and `pm.cookies` use. The HTTP port implements it;
/// the cookie jar, TLS options and the abort signal are its own state.
pub trait HttpPort {
    /// `resolveHttpUrl({ rawUrl }).url`.
    fn resolve_url(&self, raw: &str) -> Result<String, PremanError>;
    /// `normalizeKeyValues(source, label)`, given the script's value as JSON.
    fn normalize_headers(
        &self,
        source: &serde_json::Value,
        label: &str,
    ) -> Result<Vec<Header>, PremanError>;
    /// `applyAuth`: may add headers or query parameters to `url`. Warnings are dropped, as today.
    fn apply_auth(
        &self,
        auth: Option<&serde_json::Value>,
        headers: &mut Vec<Header>,
        url: &mut String,
        store: &VariableStore,
    ) -> Result<(), PremanError>;
    /// `invokeHttp`: sends and calls `done` once, from any thread.
    fn invoke(&self, call: HttpCall, done: Completion);
    /// `CookieJar.get`.
    fn cookie(&self, name: &str) -> Option<String>;
    /// `CookieJar.toObject`.
    fn cookies(&self) -> IndexMap<String, String>;
}

/// Where no HTTP engine is given: the jar is empty and sending fails with a clear message.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoHttp;

impl HttpPort for NoHttp {
    fn resolve_url(&self, raw: &str) -> Result<String, PremanError> {
        Ok(raw.to_string())
    }
    fn normalize_headers(
        &self,
        _source: &serde_json::Value,
        label: &str,
    ) -> Result<Vec<Header>, PremanError> {
        Err(PremanError::new(format!(
            "{label}: no HTTP engine was given to the Rust sandbox"
        )))
    }
    fn apply_auth(
        &self,
        _auth: Option<&serde_json::Value>,
        _headers: &mut Vec<Header>,
        _url: &mut String,
        _store: &VariableStore,
    ) -> Result<(), PremanError> {
        Ok(())
    }
    fn invoke(&self, call: HttpCall, done: Completion) {
        done(Err(PremanError::new(format!(
            "pm.sendRequest to {} needs an HTTP engine, and none was given to the Rust sandbox",
            call.url
        ))));
    }
    fn cookie(&self, _name: &str) -> Option<String> {
        None
    }
    fn cookies(&self) -> IndexMap<String, String> {
        IndexMap::new()
    }
}

/// The script's argument as `js/pm.ts` `prepareSend` read it: the type checks that need
/// JavaScript happen there, everything that can fail later happens here in the TypeScript order.
#[derive(Debug, Clone, PartialEq, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendInput {
    pub method: String,
    pub url: String,
    /// `header ?? headers`, as JSON.
    pub headers: Option<String>,
    /// `auth`, as JSON.
    pub auth: Option<String>,
    pub body: Option<String>,
    pub mode: Option<String>,
    /// `typeof body` when it was neither a string nor an object.
    pub body_type: Option<String>,
}

pub fn bad_input(detail: impl Into<String>) -> PremanError {
    PremanError::new("pm.sendRequest could not read the request")
        .with_details([detail.into(), BAD_INPUT_HINT.into()])
}

fn parse_json(text: &str) -> Result<serde_json::Value, PremanError> {
    serde_json::from_str(text)
        .map_err(|e| PremanError::new(format!("pm.sendRequest could not read the request: {e}")))
}

/// `sendScriptRequest` up to `invokeHttp`.
pub fn prepare_call(
    input: &SendInput,
    store: &VariableStore,
    source: &mut dyn DynamicSource,
    port: &dyn HttpPort,
    timeout_ms: u64,
) -> Result<HttpCall, PremanError> {
    let mut samples = DynamicSamples::new();
    let mut strict =
        |text: &str, label: &str| interpolate_strict(text, store, label, &mut samples, source);
    let mut url = port.resolve_url(&strict(&input.url, "pm.sendRequest url")?)?;
    let mut headers = match &input.headers {
        None => Vec::new(),
        Some(json) => port.normalize_headers(&parse_json(json)?, "pm.sendRequest headers")?,
    };
    for header in &mut headers {
        header.value = strict(
            &header.value,
            &format!("pm.sendRequest header \"{}\"", header.key),
        )?;
    }
    let auth = input.auth.as_deref().map(parse_json).transpose()?;
    port.apply_auth(auth.as_ref(), &mut headers, &mut url, store)?;
    if let Some(kind) = &input.body_type {
        return Err(bad_input(format!(
            "body must be a string or an object, got {kind}"
        )));
    }
    let body = match input.body.as_deref() {
        None | Some("") => None,
        Some(content) => Some(strict(content, "pm.sendRequest body")?),
    };
    let content_type = input.mode.as_deref().and_then(|mode| {
        MODE_CONTENT_TYPES
            .iter()
            .find(|(m, _)| *m == mode)
            .map(|(_, t)| *t)
    });
    if let (Some(_), Some(content_type)) = (&body, content_type)
        && !headers.iter().any(|h| h.key.to_lowercase() == CONTENT_TYPE)
    {
        headers.push(Header {
            key: CONTENT_TYPE.into(),
            value: content_type.into(),
        });
    }
    Ok(HttpCall {
        url,
        method: input.method.clone(),
        headers,
        body,
        timeout_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_vars_rs::port::interpolate::NoGenerators;
    use core_vars_rs::port::store::Scope;

    struct Port;
    impl HttpPort for Port {
        fn resolve_url(&self, raw: &str) -> Result<String, PremanError> {
            Ok(raw.to_string())
        }
        fn normalize_headers(
            &self,
            source: &serde_json::Value,
            _label: &str,
        ) -> Result<Vec<Header>, PremanError> {
            Ok(source
                .as_object()
                .into_iter()
                .flatten()
                .map(|(k, v)| Header {
                    key: k.clone(),
                    value: v.as_str().unwrap_or_default().into(),
                })
                .collect())
        }
        fn apply_auth(
            &self,
            _auth: Option<&serde_json::Value>,
            _headers: &mut Vec<Header>,
            _url: &mut String,
            _store: &VariableStore,
        ) -> Result<(), PremanError> {
            Ok(())
        }
        fn invoke(&self, _call: HttpCall, _done: Completion) {}
        fn cookie(&self, _name: &str) -> Option<String> {
            None
        }
        fn cookies(&self) -> IndexMap<String, String> {
            IndexMap::new()
        }
    }

    #[test]
    fn given_json_body_when_prepared_then_interpolated_with_content_type() {
        let mut store = VariableStore::new();
        store.set(Scope::Environment, "host", "api");
        store.set(Scope::Environment, "token", "t1");
        let input = SendInput {
            method: "POST".into(),
            url: "http://{{host}}/login".into(),
            headers: Some(r#"{"Authorization":"Bearer {{token}}"}"#.into()),
            body: Some(r#"{"u":"{{host}}"}"#.into()),
            mode: Some("json".into()),
            ..Default::default()
        };
        let call = prepare_call(&input, &store, &mut NoGenerators, &Port, 100).unwrap();
        assert_eq!(call.url, "http://api/login");
        assert_eq!(call.headers[0].value, "Bearer t1");
        assert_eq!(
            call.headers[1],
            Header {
                key: "content-type".into(),
                value: "application/json".into()
            }
        );
        assert_eq!(call.body.as_deref(), Some(r#"{"u":"api"}"#));
    }

    #[test]
    fn given_unresolved_url_and_bad_body_when_prepared_then_url_error_first() {
        let input = SendInput {
            method: "GET".into(),
            url: "http://{{missing}}/x".into(),
            body_type: Some("number".into()),
            ..Default::default()
        };
        let error =
            prepare_call(&input, &VariableStore::new(), &mut NoGenerators, &Port, 1).unwrap_err();
        assert!(
            error.message.contains("pm.sendRequest url"),
            "{}",
            error.message
        );
        let input = SendInput {
            url: "http://x".into(),
            ..input
        };
        let error =
            prepare_call(&input, &VariableStore::new(), &mut NoGenerators, &Port, 1).unwrap_err();
        assert_eq!(error.message, "pm.sendRequest could not read the request");
        assert_eq!(
            error.details[0],
            "body must be a string or an object, got number"
        );
    }
}
