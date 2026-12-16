//! Connecting to a cluster: the bootstrap brokers, TLS from preman-tls and a SASL login.

use std::sync::Arc;
use std::time::Duration;

use preman_errors::{Exit, PremanError};
use preman_tls::certs::TlsCertOptions;
use rskafka::BackoffConfig;
use rskafka::client::{Client, ClientBuilder, Credentials, SaslConfig};

const CLIENT_ID: &str = "preman";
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
    /// rskafka retries a refused login or a failed handshake until a deadline; without one it
    /// would retry for ever (record 124).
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
    match tokio::time::timeout(options.timeout, builder.build()).await {
        Ok(Ok(client)) => Ok(client),
        Ok(Err(error)) => Err(connect_error(&shown, &error.to_string())),
        Err(_) => Err(timed_out(&shown, options.timeout)),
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
