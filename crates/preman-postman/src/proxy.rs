//! Port of `proxy.ts`: Postman Desktop's own proxy, the only way in with the token the desktop
//! app holds.

use std::sync::Mutex;
use std::time::Duration;

use futures::future::BoxFuture;
use preman_errors::{Exit, PremanError};
use preman_http::pool::ConnectionPool;
use preman_tls::certs::{TlsCertOptions, empty_tls_certs};
use preman_yaml::value::Value;
use tokio::time::Instant;

use crate::model::proxy_error;
use crate::progress::{NoProgress, ProgressTracker};
use crate::session::PostmanSession;
use crate::web::fetch;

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

const RATE_LIMITED: &str = "RATE_LIMITED";
const TOO_MANY_REQUESTS: u16 = 429;
/// How many times one call is sent while Postman keeps answering it with a rate limit. With the
/// delays below the last attempt goes out about a minute and a half after the first, past the
/// window a per-minute limit counts in.
pub const RATE_LIMIT_ATTEMPTS: u32 = 8;
const RATE_LIMIT_BASE_DELAY: Duration = Duration::from_secs(1);
const RATE_LIMIT_MAX_DELAY: Duration = Duration::from_secs(30);
/// The share of a delay added at random, so the calls a pause held back do not all resume in the
/// same instant and trip the limit again.
const RATE_LIMIT_JITTER_DIVISOR: u32 = 4;

const ERROR_ADVICE: [(&str, &str); 4] = [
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
    (RATE_LIMITED, RATE_LIMIT_ADVICE),
];
const RATE_LIMIT_ADVICE: &str =
    "Postman kept limiting how fast the workspace may be read; wait a minute and migrate again";
const EXPIRED_TOKEN_ADVICE: &str =
    "the token may have expired; bring Postman Desktop to the front and try again";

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

    /// `call`, telling `progress` each time a rate limit holds it back.
    fn call_reporting<'a>(
        &'a self,
        call: ProxyCall,
        _progress: &'a dyn ProgressTracker,
    ) -> BoxFuture<'a, Result<Value, PremanError>> {
        self.call(call)
    }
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
///
/// Postman rate-limits the proxy, and a large workspace's walk trips it. A rate-limited call is
/// sent again after a growing delay, and the limit pauses every call this proxy makes, not just
/// the refused one: the calls still in flight would only be refused too.
pub struct PostmanProxy {
    url: String,
    headers: Vec<(String, String)>,
    tls: TlsCertOptions,
    pool: ConnectionPool,
    rate_limit_delay: Duration,
    resume_at: Mutex<Option<Instant>>,
}

/// One send's result: an answer, a refusal worth sending again, or a failure.
enum Attempt {
    Answered(Value),
    RateLimited(PremanError),
    Failed(PremanError),
}

/// The delay before attempt `attempt + 1`: doubling from `base`, capped.
fn backoff(base: Duration, attempt: u32) -> Duration {
    let factor = 1u32 << attempt.min(RATE_LIMIT_ATTEMPTS);
    base.saturating_mul(factor)
        .min(RATE_LIMIT_MAX_DELAY.max(base))
}

fn jitter(delay: Duration) -> Duration {
    const PERMILLE: u32 = 1000;
    let mut bytes = [0u8; 4];
    if getrandom::fill(&mut bytes).is_err() {
        return Duration::ZERO;
    }
    let share = u32::from_le_bytes(bytes) % PERMILLE;
    delay / RATE_LIMIT_JITTER_DIVISOR * share / PERMILLE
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
            rate_limit_delay: RATE_LIMIT_BASE_DELAY,
            resume_at: Mutex::new(None),
        }
    }

    pub fn with_tls(mut self, tls: TlsCertOptions) -> Self {
        self.tls = tls;
        self
    }

    /// The first wait after a rate limit; tests shorten it so a retry costs milliseconds.
    pub fn with_rate_limit_delay(mut self, delay: Duration) -> Self {
        self.rate_limit_delay = delay;
        self
    }

    fn resume_at(&self) -> Option<Instant> {
        self.resume_at.lock().ok().and_then(|at| *at)
    }

    /// Holds every call back until `until`, unless a longer pause is already set.
    fn pause_until(&self, until: Instant) {
        if let Ok(mut at) = self.resume_at.lock()
            && at.is_none_or(|current| current < until)
        {
            *at = Some(until);
        }
    }

    async fn send(
        &self,
        call: ProxyCall,
        progress: &dyn ProgressTracker,
    ) -> Result<Value, PremanError> {
        let mut attempt = 0;
        loop {
            if let Some(at) = self.resume_at() {
                tokio::time::sleep_until(at).await;
            }
            match self.send_once(&call).await {
                Attempt::Answered(payload) => return Ok(payload),
                Attempt::Failed(error) => return Err(error),
                Attempt::RateLimited(error) if attempt + 1 >= RATE_LIMIT_ATTEMPTS => {
                    return Err(error);
                }
                Attempt::RateLimited(_) => {
                    let delay = backoff(self.rate_limit_delay, attempt);
                    let now = Instant::now();
                    self.pause_until(now + delay);
                    progress.rate_limited(delay);
                    tokio::time::sleep_until(now + delay + jitter(delay)).await;
                    attempt += 1;
                }
            }
        }
    }

    /// Sockets parked for the next call; a test's proof that calls share them.
    pub fn idle_connections(&self) -> usize {
        self.pool.idle_count()
    }

    async fn send_once(&self, call: &ProxyCall) -> Attempt {
        let method = call.method.as_deref().unwrap_or(DEFAULT_METHOD);
        let body =
            serde_json::json!({ "service": call.service, "method": method, "path": call.path })
                .to_string();
        let mut headers = self.headers.clone();
        if let Some(entity) = &call.entity_type {
            headers.push((ENTITY_TYPE_HEADER.to_owned(), entity.clone()));
        }
        let (service, path) = (&call.service, &call.path);
        let response = match fetch(
            &self.url,
            "POST",
            &headers,
            Some(body.as_bytes()),
            &self.tls,
            Some(&self.pool),
        )
        .await
        {
            Ok(response) => response,
            Err(cause) => {
                return Attempt::Failed(transport(
                    format!("could not reach the Postman proxy for {service} {path}"),
                    vec![cause, "migration needs network access to Postman".into()],
                ));
            }
        };
        let too_many = response.status == TOO_MANY_REQUESTS;
        let refused = |error: PremanError| {
            if too_many {
                Attempt::RateLimited(error)
            } else {
                Attempt::Failed(error)
            }
        };
        let payload = match response.json() {
            Ok(payload) => payload,
            Err(cause) => {
                return refused(transport(
                    format!(
                        "the Postman proxy returned {} and no JSON for {path}",
                        response.status
                    ),
                    vec![cause],
                ));
            }
        };
        if let Some((name, code, message)) = proxy_error(&payload) {
            let label = name.or(code).unwrap_or_default();
            let advice = ERROR_ADVICE.iter().find(|(key, _)| *key == label);
            let details = message
                .into_iter()
                .chain(advice.map(|(_, text)| (*text).to_owned()))
                .collect();
            let error = transport(
                format!("the Postman proxy refused {service} {path}: {label}"),
                details,
            );
            return if label == RATE_LIMITED {
                Attempt::RateLimited(error)
            } else {
                refused(error)
            };
        }
        if !response.ok() {
            let advice = if too_many {
                RATE_LIMIT_ADVICE
            } else {
                EXPIRED_TOKEN_ADVICE
            };
            return refused(transport(
                format!(
                    "the Postman proxy answered {} for {service} {path}",
                    response.status
                ),
                vec![advice.into()],
            ));
        }
        Attempt::Answered(payload)
    }
}

impl ProxyClient for PostmanProxy {
    fn call(&self, call: ProxyCall) -> BoxFuture<'_, Result<Value, PremanError>> {
        Box::pin(self.send(call, &NoProgress))
    }

    fn call_reporting<'a>(
        &'a self,
        call: ProxyCall,
        progress: &'a dyn ProgressTracker,
    ) -> BoxFuture<'a, Result<Value, PremanError>> {
        Box::pin(self.send(call, progress))
    }
}
