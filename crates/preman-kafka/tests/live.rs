//! Live checks against a real cluster (record 124). Ignored by default; run them on purpose with
//! `cargo test -p preman-kafka --test live -- --ignored`. The cluster comes from `PREMAN_KAFKA_*`
//! in the environment or in `.env.local` at the checkout's root. Unset brokers skip the check.
//! Credentials are never printed.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use preman_kafka::registry::Registry;
use preman_kafka::{
    Compression, ConnectOptions, OutgoingRecord, Sasl, SaslMechanism, Topics, connect, produce,
};
use preman_tls::certs::TlsCertOptions;

const ENV_FILE: &str = ".env.local";
const PREFIX: &str = "PREMAN_KAFKA_";
const LIVE_TOPIC_PREFIX: &str = "preman-live-";
const TIMEOUT: Duration = Duration::from_secs(20);
const TOPIC_TIMEOUT_MS: i32 = 10_000;
const PEM_START: &str = "-----BEGIN";

/// `PREMAN_KAFKA_*` from `.env.local`, then the environment, which wins.
fn settings() -> BTreeMap<String, String> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut found = BTreeMap::new();
    if let Ok(text) = std::fs::read_to_string(root.join(ENV_FILE)) {
        for line in text.lines().map(str::trim) {
            if let Some((key, value)) = line.split_once('=')
                && key.trim().starts_with(PREFIX)
            {
                let value = value.trim().trim_matches('"').trim_matches('\'');
                found.insert(key.trim().to_owned(), value.to_owned());
            }
        }
    }
    for (key, value) in std::env::vars() {
        if key.starts_with(PREFIX) {
            found.insert(key, value);
        }
    }
    found
}

fn setting<'a>(settings: &'a BTreeMap<String, String>, name: &str) -> Option<&'a str> {
    settings
        .get(&format!("{PREFIX}{name}"))
        .map(String::as_str)
        .filter(|value| !value.is_empty())
}

#[test]
#[ignore = "needs a Kafka cluster in PREMAN_KAFKA_BROKERS"]
fn given_a_live_cluster_when_a_record_is_produced_then_the_broker_acknowledges_it() {
    let settings = settings();
    let Some(brokers) = setting(&settings, "BROKERS") else {
        println!("skipped: PREMAN_KAFKA_BROKERS is not set");
        return;
    };
    let brokers: Vec<String> = brokers
        .split(',')
        .map(|broker| broker.trim().to_owned())
        .collect();
    let tls_wanted = setting(&settings, "TLS").is_some_and(|value| value == "true" || value == "1");
    let ca = setting(&settings, "CA_PEM").map(|ca| {
        if ca.starts_with(PEM_START) {
            ca.as_bytes().to_vec()
        } else {
            std::fs::read(ca).expect("PREMAN_KAFKA_CA_PEM names a readable file")
        }
    });
    let certs = TlsCertOptions {
        extra_ca_certs: ca,
        ..TlsCertOptions::default()
    };
    let sasl = setting(&settings, "SASL_MECHANISM").map(|mechanism| Sasl {
        mechanism: SaslMechanism::parse(mechanism).expect("a known SASL mechanism"),
        username: setting(&settings, "USERNAME")
            .unwrap_or_default()
            .to_owned(),
        password: setting(&settings, "PASSWORD")
            .unwrap_or_default()
            .to_owned(),
    });
    let given_topic = setting(&settings, "TOPIC").map(str::to_owned);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    runtime.block_on(async {
        let client = connect(ConnectOptions {
            brokers: brokers.clone(),
            tls: tls_wanted.then_some(&certs),
            sasl,
            timeout: TIMEOUT,
        })
        .await
        .unwrap_or_else(|error| panic!("{}", error.message));
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_millis())
            .unwrap_or_default();
        let topic = given_topic
            .clone()
            .unwrap_or_else(|| format!("{LIVE_TOPIC_PREFIX}{}-{millis}", std::process::id()));
        if given_topic.is_none() {
            client
                .controller_client()
                .expect("a controller")
                .create_topic(&topic, 1, 1, TOPIC_TIMEOUT_MS)
                .await
                .expect("the live topic is created");
        }
        let written = produce(
            &client,
            &brokers.join(", "),
            &mut Topics::default(),
            OutgoingRecord {
                topic: topic.clone(),
                key: Some(b"preman-live".to_vec()),
                value: Some(b"{\"check\": \"live\"}".to_vec()),
                headers: vec![("source".to_owned(), b"preman".to_vec())],
                ..OutgoingRecord::default()
            },
            Compression::None,
            TIMEOUT,
        )
        .await;
        if given_topic.is_none() {
            let _ = client
                .controller_client()
                .expect("a controller")
                .delete_topic(&topic, TOPIC_TIMEOUT_MS)
                .await;
        }
        let written = written.unwrap_or_else(|error| panic!("{}", error.message));
        println!(
            "produced to {} partition {} offset {}",
            written.topic, written.partition, written.offset
        );
        if let Some(url) = setting(&settings, "REGISTRY_URL") {
            let registry = Registry {
                url,
                tls_certs: &certs,
                timeout_ms: TIMEOUT.as_millis() as u64,
            };
            match registry.latest(&format!("{topic}-value")).await {
                Ok(schema) => println!("registry: {topic}-value is schema id {}", schema.id),
                Err(error) => println!("registry answered: {}", error.message),
            }
        }
    });
}
