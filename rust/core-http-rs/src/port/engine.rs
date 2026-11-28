//! The HTTP engine behind `pm.sendRequest` and `pm.cookies`: `send-request.ts`'s collaborators
//! (`resolveHttpUrl`, `normalizeKeyValues`, `applyAuth`, `invokeHttp`, the jar) behind
//! `core_scripts_rs::send::HttpPort`.

use std::cell::RefCell;
use std::sync::{Arc, Mutex};

use core_errors_rs::PremanError;
use core_scripts_rs::send::{Completion, Header, HttpCall, HttpOutcome, HttpPort};
use core_tls_rustls_rs::certs::TlsCertOptions;
use core_vars_rs::port::interpolate::DynamicSource;
use core_vars_rs::port::store::VariableStore;
use indexmap::IndexMap;
use url::Url;

use super::auth::apply_auth;
use super::body::BodyBytes;
use super::cookies::CookieJar;
use super::headers::{KeyValue, json_to_yaml, normalize_key_values};
use super::invoke::{HttpInvokeOptions, HttpInvokeResult, invoke_http_blocking};
use super::target::{ResolveHttpUrlOptions, resolve_http_url};
use super::transport::AbortSignal;

const INVALID_URL: &str = "TypeError: Invalid URL";

/// The state a run shares between its requests and its scripts' side requests: one jar, one set of
/// trusted certificates, one cancel signal.
pub struct HttpEngine {
    jar: Arc<Mutex<CookieJar>>,
    tls: Arc<TlsCertOptions>,
    signal: Option<AbortSignal>,
    /// `{{$guid}}` and friends in an auth block a script passes.
    dynamic: RefCell<Box<dyn DynamicSource>>,
}

impl HttpEngine {
    pub fn new(
        jar: Arc<Mutex<CookieJar>>,
        tls: Arc<TlsCertOptions>,
        signal: Option<AbortSignal>,
        dynamic: Box<dyn DynamicSource>,
    ) -> Self {
        Self {
            jar,
            tls,
            signal,
            dynamic: RefCell::new(dynamic),
        }
    }

    pub fn jar(&self) -> &Arc<Mutex<CookieJar>> {
        &self.jar
    }
}

fn key_values(headers: &[Header]) -> Vec<KeyValue> {
    headers
        .iter()
        .map(|h| KeyValue {
            key: h.key.clone(),
            value: h.value.clone(),
            disabled: None,
        })
        .collect()
}

fn invalid_url() -> PremanError {
    PremanError::new(INVALID_URL)
}

/// What a script reads of the result.
pub fn outcome(result: HttpInvokeResult) -> HttpOutcome {
    HttpOutcome {
        ok: result.ok,
        status_code: result.status_code,
        status_message: result.status_message,
        message: result.message,
        method: result.method,
        final_url: result.final_url,
        body: result.body,
        headers: result.headers,
        duration_ms: result.duration_ms.round() as u64,
    }
}

impl HttpPort for HttpEngine {
    fn resolve_url(&self, raw: &str) -> Result<String, PremanError> {
        let resolved = resolve_http_url(&ResolveHttpUrlOptions {
            raw_url: raw.to_owned(),
            ..ResolveHttpUrlOptions::default()
        })?;
        Ok(resolved.url.to_string())
    }

    fn normalize_headers(
        &self,
        source: &serde_json::Value,
        label: &str,
    ) -> Result<Vec<Header>, PremanError> {
        Ok(normalize_key_values(Some(source), label)?
            .into_iter()
            .map(|e| Header {
                key: e.key,
                value: e.value,
            })
            .collect())
    }

    fn apply_auth(
        &self,
        auth: Option<&serde_json::Value>,
        headers: &mut Vec<Header>,
        url: &mut String,
        store: &VariableStore,
    ) -> Result<(), PremanError> {
        let auth = auth.and_then(json_to_yaml);
        let mut entries = key_values(headers);
        let mut parsed = Url::parse(url).map_err(|_| invalid_url())?;
        let mut dynamic = self.dynamic.borrow_mut();
        apply_auth(
            auth.as_ref(),
            &mut entries,
            &mut parsed,
            store,
            dynamic.as_mut(),
        )?;
        *headers = entries
            .into_iter()
            .map(|e| Header {
                key: e.key,
                value: e.value,
            })
            .collect();
        *url = parsed.to_string();
        Ok(())
    }

    fn invoke(&self, call: HttpCall, done: Completion) {
        let Ok(url) = Url::parse(&call.url) else {
            done(Err(invalid_url()));
            return;
        };
        let jar = Arc::clone(&self.jar);
        let tls = Arc::clone(&self.tls);
        let signal = self.signal.clone();
        let slot = Arc::new(Mutex::new(Some(done)));
        let finish = Arc::clone(&slot);
        let spawned = std::thread::Builder::new()
            .name("preman-send-request".into())
            .spawn(move || {
                let result = invoke_http_blocking(HttpInvokeOptions {
                    url,
                    method: call.method,
                    headers: key_values(&call.headers),
                    body: call.body.map(BodyBytes::Text),
                    timeout_ms: call.timeout_ms,
                    jar: Some(&jar),
                    max_redirects: None,
                    tls_certs: &tls,
                    signal,
                    stream: None,
                    pool: None,
                });
                if let Some(done) = finish.lock().ok().and_then(|mut d| d.take()) {
                    done(Ok(outcome(result)));
                }
            });
        if let Err(error) = spawned
            && let Some(done) = slot.lock().ok().and_then(|mut d| d.take())
        {
            done(Err(PremanError::new(error.to_string())));
        }
    }

    fn cookie(&self, name: &str) -> Option<String> {
        self.jar.lock().ok().and_then(|jar| jar.get(name))
    }

    fn cookies(&self) -> IndexMap<String, String> {
        self.jar
            .lock()
            .map(|jar| jar.to_object())
            .unwrap_or_default()
    }
}
