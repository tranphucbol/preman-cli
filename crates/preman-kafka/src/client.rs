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
/// rskafka 0.6 logs each failed attempt at a broker with this message and the cause in `e`.
const CONNECT_FAILED: &str = "Failed to connect to broker";
const CAUSE_FIELD: &str = "e";
const MESSAGE_FIELD: &str = "message";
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
    let listener = ConnectListener::default();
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
        Err(_) => Err(gave_up(&shown, options.timeout, heard.failure())),
    }
}

/// rskafka's deadline counts only its backoff sleeps, so on a slow machine the timeout can end a
/// connect that failed on every attempt before rskafka says so. A failure heard is still the
/// reason; "did not answer" is kept for a broker that never said anything.
fn gave_up(brokers: &str, timeout: Duration, failure: Option<String>) -> PremanError {
    match failure {
        Some(cause) => connect_error(brokers, &cause),
        None => timed_out(brokers, timeout),
    }
}

/// A refused login, said with the broker's own reason when it gave one.
fn login_refused(brokers: &str, heard: &ConnectHeard) -> PremanError {
    let said = heard.said();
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
struct ConnectHeard {
    said: Mutex<ConnectSaid>,
    refused: Notify,
}

impl ConnectHeard {
    fn said(&self) -> ConnectSaid {
        self.said
            .lock()
            .map(|said| said.clone())
            .unwrap_or_default()
    }

    fn failure(&self) -> Option<String> {
        self.said().failure
    }
}

#[derive(Default, Clone)]
struct ConnectSaid {
    reason: Option<String>,
    refusal: Option<String>,
    /// The cause of the last failed attempt at a broker.
    failure: Option<String>,
}

/// A subscriber scoped to one connect's future, listening to rskafka's events only.
#[derive(Default, Clone)]
struct ConnectListener(Arc<ConnectHeard>);

impl Subscriber for ConnectListener {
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
        if fields.field(MESSAGE_FIELD) == Some(CONNECT_FAILED)
            && let Some(cause) = fields.field(CAUSE_FIELD)
        {
            said.failure = Some(cause.to_owned());
        }
        for (_, text) in fields.0 {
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
struct EventText(Vec<(&'static str, String)>);

impl EventText {
    fn field(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(field, _)| *field == name)
            .map(|(_, text)| text.as_str())
    }
}

impl Visit for EventText {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.push((field.name(), value.to_owned()));
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.push((field.name(), format!("{value:?}")));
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

pub fn timed_out(brokers: &str, timeout: Duration) -> PremanError {
    PremanError::new(format!(
        "Kafka at {brokers} did not answer within {} ms",
        timeout.as_millis()
    ))
    .with_exit_code(Exit::Transport)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BROKER: &str = "127.0.0.1:9";
    const TIMEOUT: Duration = Duration::from_millis(3000);
    const REFUSED: &str = "IO error: Connection refused (os error 61)";

    #[test]
    fn given_a_refused_attempt_when_the_timeout_ends_the_connect_then_it_could_not_connect() {
        let error = gave_up(BROKER, TIMEOUT, Some(REFUSED.to_owned()));

        assert_eq!(
            error.message,
            format!("could not connect to Kafka at {BROKER}")
        );
        assert_eq!(error.details, vec![REFUSED.to_owned()]);
        assert_eq!(error.exit_code, Exit::Transport);
    }

    #[test]
    fn given_no_failure_heard_when_the_timeout_ends_the_connect_then_it_did_not_answer() {
        let error = gave_up(BROKER, TIMEOUT, None);

        assert_eq!(
            error.message,
            format!("Kafka at {BROKER} did not answer within 3000 ms")
        );
    }

    #[test]
    fn given_rskafka_logs_a_failed_attempt_when_heard_then_its_cause_is_kept() {
        let listener = ConnectListener::default();
        let heard = Arc::clone(&listener.0);

        tracing::dispatcher::with_default(&Dispatch::new(listener), || {
            tracing::warn!(target: "rskafka::connection", e = %REFUSED, "Failed to connect to broker");
        });

        assert_eq!(heard.failure().as_deref(), Some(REFUSED));
    }

    #[test]
    fn given_nothing_listening_when_rskafka_connects_then_the_refused_attempt_is_heard() {
        let closed = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|listener| listener.local_addr())
            .expect("a free port");
        let listener = ConnectListener::default();
        let heard = Arc::clone(&listener.0);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");

        let built = runtime.block_on(
            ClientBuilder::new(vec![closed.to_string()])
                .backoff_config(BackoffConfig {
                    deadline: Some(INITIAL_BACKOFF),
                    ..BackoffConfig::default()
                })
                .build()
                .with_subscriber(Dispatch::new(listener)),
        );

        assert!(built.is_err());
        assert!(
            heard.failure().is_some(),
            "rskafka logged no failed attempt"
        );
    }

    #[test]
    fn given_another_rskafka_event_when_heard_then_no_failure_is_kept() {
        let listener = ConnectListener::default();
        let heard = Arc::clone(&listener.0);

        tracing::dispatcher::with_default(&Dispatch::new(listener), || {
            tracing::info!(target: "rskafka::connection", e = %REFUSED, "request encountered non-fatal error - backing off");
        });

        assert_eq!(heard.failure(), None);
    }
}
