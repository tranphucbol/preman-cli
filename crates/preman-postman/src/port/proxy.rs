//! Port of `proxy.ts`: Postman Desktop's own proxy, the only way in with the token the desktop
//! app holds.

use core_errors_rs::{Exit, PremanError};
use core_http_rs::port::pool::ConnectionPool;
use core_tls_rustls_rs::certs::{TlsCertOptions, empty_tls_certs};
use core_yaml_rs::value::Value;
use futures::future::BoxFuture;

use super::model::proxy_error;
use super::session::PostmanSession;
use super::web::fetch;

pub const DEFAULT_PROXY_URL: &str = "https://bifrost-https-v4.gw.postman.com/ws/proxy";
const DEFAULT_METHOD: &str = "GET";
const ACCESS_TOKEN_HEADER: &str = "x-access-token";
const TEAM_ID_HEADER: &str = "x-entity-team-id";
const ENTITY_TYPE_HEADER: &str = "x-entity-type";
const CONTENT_TYPE_HEADER: &str = "content-type";
const JSON_CONTENT_TYPE: &str = "application/json";

pub const WORKSPACES_SERVICE: &str = "workspaces";
pub const SYNC_SERVICE: &str = "sync";
pub const COLLECTION_SERVICE: &str = "collection";

const ERROR_ADVICE: [(&str, &str); 3] = [
    (
        "invalidServiceError",
        "Postman no longer allows this service through the proxy",
    ),
    (
        "invalidPathError",
        "Postman no longer allows this path through the proxy",
    ),
    (
        "instanceNotFoundError",
        "the service and path are valid but the id does not exist for this account",
    ),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProxyCall {
    pub service: String,
    pub path: String,
    pub method: Option<String>,
    pub entity_type: Option<String>,
}

impl ProxyCall {
    pub fn new(service: &str, path: impl Into<String>) -> Self {
        Self {
            service: service.to_owned(),
            path: path.into(),
            method: None,
            entity_type: None,
        }
    }

    pub fn entity(mut self, entity_type: &str) -> Self {
        self.entity_type = Some(entity_type.to_owned());
        self
    }
}

/// `ProxyClient`: one call through the proxy, its JSON payload or a failure.
pub trait ProxyClient: Send + Sync {
    fn call(&self, call: ProxyCall) -> BoxFuture<'_, Result<Value, PremanError>>;
}

fn transport(message: String, details: Vec<String>) -> PremanError {
    PremanError::new(message)
        .with_exit_code(Exit::Transport)
        .with_details(details)
}

/// `postmanProxy`: the client over HTTP. `tls` stays empty for Postman itself; tests point
/// it at their own CA.
///
/// A migration is hundreds of calls to one origin, and Node's `fetch` sends them over kept-alive
/// sockets; `pool` does the same, so only the first eight calls (the fetch walk's ceiling) pay a
/// handshake. Its sockets belong to the tokio runtime that opened them: one proxy, one runtime.
pub struct PostmanProxy {
    url: String,
    headers: Vec<(String, String)>,
    tls: TlsCertOptions,
    pool: ConnectionPool,
}

impl PostmanProxy {
    pub fn new(session: &PostmanSession, url: Option<&str>) -> Self {
        let mut headers = vec![
            (CONTENT_TYPE_HEADER.to_owned(), JSON_CONTENT_TYPE.to_owned()),
            (ACCESS_TOKEN_HEADER.to_owned(), session.access_token.clone()),
        ];
        if let Some(team) = &session.team_id {
            headers.push((TEAM_ID_HEADER.to_owned(), team.clone()));
        }
        Self {
            url: url.unwrap_or(DEFAULT_PROXY_URL).to_owned(),
            headers,
            tls: empty_tls_certs(),
            pool: ConnectionPool::new(),
        }
    }

    pub fn with_tls(mut self, tls: TlsCertOptions) -> Self {
        self.tls = tls;
        self
    }

    /// Sockets parked for the next call; a test's proof that calls share them.
    pub fn idle_connections(&self) -> usize {
        self.pool.idle_count()
    }

    async fn send(&self, call: ProxyCall) -> Result<Value, PremanError> {
        let method = call.method.as_deref().unwrap_or(DEFAULT_METHOD);
        let body =
            serde_json::json!({ "service": call.service, "method": method, "path": call.path })
                .to_string();
        let mut headers = self.headers.clone();
        if let Some(entity) = &call.entity_type {
            headers.push((ENTITY_TYPE_HEADER.to_owned(), entity.clone()));
        }
        let (service, path) = (&call.service, &call.path);
        let response = fetch(
            &self.url,
            "POST",
            &headers,
            Some(body.as_bytes()),
            &self.tls,
            Some(&self.pool),
        )
        .await
        .map_err(|cause| {
            transport(
                format!("could not reach the Postman proxy for {service} {path}"),
                vec![cause, "migration needs network access to Postman".into()],
            )
        })?;
        let payload = response.json().map_err(|cause| {
            transport(
                format!(
                    "the Postman proxy returned {} and no JSON for {path}",
                    response.status
                ),
                vec![cause],
            )
        })?;
        if let Some((name, code, message)) = proxy_error(&payload) {
            let label = name.or(code).unwrap_or_default();
            let advice = ERROR_ADVICE.iter().find(|(key, _)| *key == label);
            let details = message
                .into_iter()
                .chain(advice.map(|(_, text)| (*text).to_owned()))
                .collect();
            return Err(transport(
                format!("the Postman proxy refused {service} {path}: {label}"),
                details,
            ));
        }
        if !response.ok() {
            return Err(transport(
                format!(
                    "the Postman proxy answered {} for {service} {path}",
                    response.status
                ),
                vec![
                    "the token may have expired; bring Postman Desktop to the front and try again"
                        .into(),
                ],
            ));
        }
        Ok(payload)
    }
}

impl ProxyClient for PostmanProxy {
    fn call(&self, call: ProxyCall) -> BoxFuture<'_, Result<Value, PremanError>> {
        Box::pin(self.send(call))
    }
}
