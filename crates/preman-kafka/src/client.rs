//! Connecting to a cluster: the bootstrap brokers, TLS from preman-tls and a SASL login.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use preman_errors::{Exit, PremanError};
use preman_tls::certs::TlsCertOptions;
use rskafka::BackoffConfig;
use rskafka::client::{Client, ClientBuilder, Credentials, SaslConfig};
use tokio::sync::Notify;
use tracing::field::{Field, Visit};
use tracing::instrument::WithSubscriber;
use tracing::level_filters::LevelFilter;
use tracing::subscriber::Interest;
use tracing::{Dispatch, Event, Metadata, Subscriber, span};

const CLIENT_ID: &str = "preman";
/// The target of every event rskafka logs.
const RSKAFKA_TARGET: &str = "rskafka";
/// rskafka 0.6 logs the broker's reason for a refused login with this text, just before the
/// refusal itself.
const SASL_REASON_PREFIX: &str = "Sasl auth error message: ";
/// The listener asks for events only; a span id is never looked at.
const UNUSED_SPAN: u64 = 1;
const INITIAL_BACKOFF: Duration = Duration::from_millis(100);
const MAX_BACKOFF: Duration = Duration::from_secs(1);
const BACKOFF_BASE: f64 = 2.0;
/// rskafka names a refused login with this protocol error; preman says it in words.
const SASL_REFUSED: &str = "SaslAuthenticationFailed";
const TLS_MARKERS: [&str; 3] = [
    "received fatal alert",
    "invalid peer certificate",
    "tls handshake",
];
/// Postman's SASL mechanisms.
pub const SASL_MECHANISMS: [&str; 3] = ["plain", "scram-sha-256", "scram-sha-512"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaslMechanism {
    Plain,
    ScramSha256,
    ScramSha512,
}

impl SaslMechanism {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.to_ascii_lowercase().as_str() {
            "plain" => Some(Self::Plain),
            "scram-sha-256" => Some(Self::ScramSha256),
            "scram-sha-512" => Some(Self::ScramSha512),
            _ => None,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Sasl {
    pub mechanism: SaslMechanism,
    pub username: String,
    pub password: String,
}

/// The password stays out of a `{:?}`, which a panic or a log line would print.
impl std::fmt::Debug for Sasl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sasl")
            .field("mechanism", &self.mechanism)
            .field("username", &self.username)
            .field("password", &REDACTED)
            .finish()
    }
}

const REDACTED: &str = "<redacted>";

/// What a connection needs. `tls` is `None` for a plaintext listener.
pub struct ConnectOptions<'a> {
    pub brokers: Vec<String>,
    pub tls: Option<&'a TlsCertOptions>,
    pub sasl: Option<Sasl>,
    /// rskafka retries an unreachable broker or a failed handshake until a deadline; without one
    /// it would retry for ever (record 124). A refused login stops the connect at once.
    pub timeout: Duration,
}

/// A client that has read the cluster's metadata.
pub async fn connect(options: ConnectOptions<'_>) -> Result<Client, PremanError> {
    let shown = options.brokers.join(", ");
    let mut builder = ClientBuilder::new(options.brokers)
        .client_id(CLIENT_ID)
        .backoff_config(BackoffConfig {
            init_backoff: INITIAL_BACKOFF,
            max_backoff: MAX_BACKOFF,
            base: BACKOFF_BASE,
            deadline: Some(options.timeout),
        });
    if let Some(certs) = options.tls {
        let config = preman_tls::config::client_config(certs, &[]).map_err(|error| {
            PremanError::new(format!(
                "the TLS settings for Kafka cannot be used: {error}"
            ))
        })?;
        builder = builder.tls_config(Arc::new(config));
    }
    if let Some(sasl) = options.sasl {
        let credentials = Credentials::new(sasl.username, sasl.password);
        builder = builder.sasl_config(match sasl.mechanism {
            SaslMechanism::Plain => SaslConfig::Plain(credentials),
            SaslMechanism::ScramSha256 => SaslConfig::ScramSha256(credentials),
            SaslMechanism::ScramSha512 => SaslConfig::ScramSha512(credentials),
        });
    }
    let listener = LoginListener::default();
    let heard = Arc::clone(&listener.0);
    let build = builder.build().with_subscriber(Dispatch::new(listener));
    let attempt = async {
        tokio::select! {
            built = build => built.map_err(|error| connect_error(&shown, &error.to_string())),
            () = heard.refused.notified() => Err(login_refused(&shown, &heard)),
        }
    };
    match tokio::time::timeout(options.timeout, attempt).await {
        Ok(result) => result,
        Err(_) => Err(timed_out(&shown, options.timeout)),
    }
}

/// A refused login, said with the broker's own reason when it gave one.
fn login_refused(brokers: &str, heard: &LoginHeard) -> PremanError {
    let said = heard
        .said
        .lock()
        .map(|said| said.clone())
        .unwrap_or_default();
    PremanError::new(format!(
        "the Kafka broker at {brokers} refused the SASL login"
    ))
    .with_details(said.reason.into_iter().chain(said.refusal))
    .with_exit_code(Exit::Transport)
}

/// What rskafka said while connecting. It retries every failed connection until its deadline, a
/// refused login too, and drops the broker's reason after logging it; a wrong password is not
/// going to become right, so the connect stops at the first refusal and keeps that reason.
#[derive(Default)]
struct LoginHeard {
    said: Mutex<LoginSaid>,
    refused: Notify,
}

#[derive(Default, Clone)]
struct LoginSaid {
    reason: Option<String>,
    refusal: Option<String>,
}

/// A subscriber scoped to one connect's future, listening to rskafka's events only.
#[derive(Default, Clone)]
struct LoginListener(Arc<LoginHeard>);

impl Subscriber for LoginListener {
    fn register_callsite(&self, metadata: &'static Metadata<'static>) -> Interest {
        if self.enabled(metadata) {
            Interest::sometimes()
        } else {
            Interest::never()
        }
    }

    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.is_event() && metadata.target().starts_with(RSKAFKA_TARGET)
    }

    fn max_level_hint(&self) -> Option<LevelFilter> {
        Some(LevelFilter::DEBUG)
    }

    fn new_span(&self, _: &span::Attributes<'_>) -> span::Id {
        span::Id::from_u64(UNUSED_SPAN)
    }

    fn record(&self, _: &span::Id, _: &span::Record<'_>) {}

    fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut fields = EventText::default();
        event.record(&mut fields);
        let Ok(mut said) = self.0.said.lock() else {
            return;
        };
        for text in fields.0 {
            if let Some(reason) = text.strip_prefix(SASL_REASON_PREFIX) {
                said.reason = Some(reason.to_owned());
            } else if text.contains(SASL_REFUSED) {
                said.refusal = Some(text);
                self.0.refused.notify_one();
            }
        }
    }

    fn enter(&self, _: &span::Id) {}

    fn exit(&self, _: &span::Id) {}
}

#[derive(Default)]
struct EventText(Vec<String>);

impl Visit for EventText {
    fn record_str(&mut self, _: &Field, value: &str) {
        self.0.push(value.to_owned());
    }

    fn record_debug(&mut self, _: &Field, value: &dyn std::fmt::Debug) {
        self.0.push(format!("{value:?}"));
    }
}

/// Why a connection failed, said as the broker would be checked: the login, the TLS handshake or
/// the address.
fn connect_error(brokers: &str, cause: &str) -> PremanError {
    let lowered = cause.to_ascii_lowercase();
    let message = if cause.contains(SASL_REFUSED) {
        format!("the Kafka broker at {brokers} refused the SASL login")
    } else if TLS_MARKERS.iter().any(|marker| lowered.contains(marker)) {
        format!("the TLS handshake with the Kafka broker at {brokers} failed")
    } else {
        format!("could not connect to Kafka at {brokers}")
    };
    PremanError::new(message)
        .with_details([cause.to_owned()])
        .with_exit_code(Exit::Transport)
}

pub(crate) fn timed_out(brokers: &str, timeout: Duration) -> PremanError {
    PremanError::new(format!(
        "Kafka at {brokers} did not answer within {} ms",
        timeout.as_millis()
    ))
    .with_exit_code(Exit::Transport)
}
