//! Producing against the in-process fake broker: no Docker, no cluster (record 124).

use std::path::PathBuf;
use std::time::Duration;

use preman_errors::Exit;
use preman_kafka::partition::partition_for_key;
use preman_kafka::registry::Registry;
use preman_kafka::{
    Compression, ConnectOptions, OutgoingRecord, Sasl, SaslMechanism, Topics, connect, produce,
};
use preman_kafka_fake::{FakeBroker, FakeBrokerOptions, FakeRegistry};
use preman_tls::certs::TlsCertOptions;

const TOPIC: &str = "orders";
const PARTITIONS: i32 = 3;
const TIMEOUT: Duration = Duration::from_secs(5);
/// An unreachable broker or a failed handshake is retried until the deadline (record 124), so
/// the tests that expect one keep it short.
const SHORT_TIMEOUT: Duration = Duration::from_millis(800);
/// A connect deadline no test should come near: what must fail fast fails well before it.
const LONG_TIMEOUT: Duration = Duration::from_secs(30);
/// What the fake broker says when it refuses a login.
const FAKE_REFUSAL: &str = "Authentication failed: Invalid username or password";

fn broker(options: FakeBrokerOptions) -> FakeBroker {
    FakeBroker::start(FakeBrokerOptions {
        topics: vec![(TOPIC.to_owned(), PARTITIONS)],
        ..options
    })
    .expect("the fake broker starts")
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
}

fn plain(address: String) -> ConnectOptions<'static> {
    ConnectOptions {
        brokers: vec![address],
        tls: None,
        sasl: None,
        timeout: TIMEOUT,
    }
}

fn record(key: Option<&str>, value: &str) -> OutgoingRecord {
    OutgoingRecord {
        topic: TOPIC.to_owned(),
        key: key.map(|key| key.as_bytes().to_vec()),
        value: Some(value.as_bytes().to_vec()),
        ..OutgoingRecord::default()
    }
}

fn ssl(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/ssl")
        .join(name);
    std::fs::read(path).expect("fixture certificate")
}

#[test]
fn given_a_keyed_record_when_produced_then_it_lands_where_the_java_client_would_put_it() {
    let broker = broker(FakeBrokerOptions::default());
    let written = runtime().block_on(async {
        let client = connect(plain(broker.address())).await.unwrap();
        let mut outgoing = record(Some("user-42"), "{\"id\": 1}");
        outgoing.headers = vec![("trace".to_owned(), b"t-1".to_vec())];
        outgoing.timestamp_ms = Some(1_700_000_000_000);
        produce(
            &client,
            "",
            &mut Topics::default(),
            outgoing,
            Compression::None,
            TIMEOUT,
        )
        .await
        .unwrap()
    });
    assert_eq!(written.partition, partition_for_key(b"user-42", PARTITIONS));
    assert_eq!(written.offset, 0);
    assert_eq!(written.timestamp_ms, 1_700_000_000_000);
    let stored = broker.records(TOPIC);
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].partition, written.partition);
    assert_eq!(stored[0].key.as_deref(), Some(&b"user-42"[..]));
    assert_eq!(stored[0].value.as_deref(), Some(&b"{\"id\": 1}"[..]));
    assert_eq!(
        stored[0].headers,
        vec![("trace".to_owned(), Some(b"t-1".to_vec()))]
    );
    assert_eq!(stored[0].timestamp, 1_700_000_000_000);
}

#[test]
fn given_two_records_on_one_partition_when_produced_then_the_offsets_count_up() {
    let broker = broker(FakeBrokerOptions::default());
    let offsets = runtime().block_on(async {
        let client = connect(plain(broker.address())).await.unwrap();
        let mut offsets = Vec::new();
        for value in ["a", "b"] {
            let mut outgoing = record(None, value);
            outgoing.partition = Some(2);
            let written = produce(
                &client,
                "",
                &mut Topics::default(),
                outgoing,
                Compression::None,
                TIMEOUT,
            )
            .await
            .unwrap();
            offsets.push((written.partition, written.offset));
        }
        offsets
    });
    assert_eq!(offsets, [(2, 0), (2, 1)]);
}

#[test]
fn given_no_key_and_no_value_when_produced_then_a_tombstone_goes_to_partition_zero() {
    let broker = broker(FakeBrokerOptions::default());
    let written = runtime().block_on(async {
        let client = connect(plain(broker.address())).await.unwrap();
        let outgoing = OutgoingRecord {
            topic: TOPIC.to_owned(),
            ..OutgoingRecord::default()
        };
        produce(
            &client,
            "",
            &mut Topics::default(),
            outgoing,
            Compression::None,
            TIMEOUT,
        )
        .await
        .unwrap()
    });
    assert_eq!(written.partition, 0);
    assert_eq!(broker.records(TOPIC)[0].value, None);
}

#[test]
fn given_an_unknown_topic_or_partition_when_produced_then_it_is_a_transport_failure() {
    let broker = broker(FakeBrokerOptions::default());
    let (unknown, outside) = runtime().block_on(async {
        let client = connect(plain(broker.address())).await.unwrap();
        let mut missing = record(None, "x");
        missing.topic = "payments.created".to_owned();
        let unknown = produce(
            &client,
            "",
            &mut Topics::default(),
            missing,
            Compression::None,
            TIMEOUT,
        )
        .await
        .unwrap_err();
        let mut far = record(None, "x");
        far.partition = Some(PARTITIONS);
        let outside = produce(
            &client,
            "",
            &mut Topics::default(),
            far,
            Compression::None,
            TIMEOUT,
        )
        .await
        .unwrap_err();
        (unknown, outside)
    });
    assert_eq!(unknown.exit_code, Exit::Transport);
    assert_eq!(
        unknown.message,
        "topic \"payments.created\" does not exist on the Kafka cluster"
    );
    assert_eq!(outside.exit_code, Exit::Transport);
    assert_eq!(
        outside.message,
        "partition 3 does not exist: topic \"orders\" has 3 partitions (0-2)"
    );
}

#[test]
fn given_a_plain_login_when_the_password_is_right_or_wrong_then_only_the_right_one_produces() {
    let broker = broker(FakeBrokerOptions {
        plain_login: Some(("alice".to_owned(), "secret".to_owned())),
        ..FakeBrokerOptions::default()
    });
    let login = |password: &str| ConnectOptions {
        brokers: vec![broker.address()],
        tls: None,
        sasl: Some(Sasl {
            mechanism: SaslMechanism::Plain,
            username: "alice".to_owned(),
            password: password.to_owned(),
        }),
        timeout: SHORT_TIMEOUT,
    };
    let (good, bad) = runtime().block_on(async {
        let client = connect(login("secret")).await.unwrap();
        let good = produce(
            &client,
            "",
            &mut Topics::default(),
            record(None, "x"),
            Compression::None,
            TIMEOUT,
        )
        .await;
        let bad = connect(login("wrong")).await.map(|_| ());
        (good, bad)
    });
    assert!(good.is_ok(), "{good:?}");
    let bad = bad.unwrap_err();
    assert_eq!(bad.exit_code, Exit::Transport);
    assert!(
        bad.message.ends_with("refused the SASL login"),
        "{}",
        bad.message
    );
    assert!(
        !bad.details.join("\n").contains("wrong"),
        "the password leaked"
    );
}

#[test]
fn given_a_wrong_password_and_a_long_deadline_when_connecting_then_it_fails_at_once_with_the_brokers_reason()
 {
    let broker = broker(FakeBrokerOptions {
        plain_login: Some(("alice".to_owned(), "secret".to_owned())),
        ..FakeBrokerOptions::default()
    });
    let started = std::time::Instant::now();
    let error = runtime()
        .block_on(connect(ConnectOptions {
            brokers: vec![broker.address()],
            tls: None,
            sasl: Some(Sasl {
                mechanism: SaslMechanism::Plain,
                username: "alice".to_owned(),
                password: "wrong".to_owned(),
            }),
            timeout: LONG_TIMEOUT,
        }))
        .map(|_| ())
        .unwrap_err();
    let waited = started.elapsed();
    assert_eq!(error.exit_code, Exit::Transport);
    assert!(
        error.message.ends_with("refused the SASL login"),
        "{}",
        error.message
    );
    assert_eq!(
        error.details.first().map(String::as_str),
        Some(FAKE_REFUSAL)
    );
    assert!(
        waited < SHORT_TIMEOUT,
        "a refused login was retried for {waited:?}"
    );
    assert!(
        !error.details.join("\n").contains("wrong"),
        "the password leaked"
    );
}

#[test]
fn given_a_tls_listener_when_the_ca_is_trusted_then_the_record_is_produced() {
    let broker = broker(FakeBrokerOptions {
        tls: Some((ssl("server.crt"), ssl("server.key"))),
        ..FakeBrokerOptions::default()
    });
    let address = broker.address().replace("127.0.0.1", "localhost");
    let trusted = TlsCertOptions {
        extra_ca_certs: Some(ssl("ca.crt")),
        ..TlsCertOptions::default()
    };
    let untrusted = TlsCertOptions::default();
    let (good, bad) = runtime().block_on(async {
        let good = connect(ConnectOptions {
            brokers: vec![address.clone()],
            tls: Some(&trusted),
            sasl: None,
            timeout: TIMEOUT,
        })
        .await
        .map(|_| ());
        let bad = connect(ConnectOptions {
            brokers: vec![address.clone()],
            tls: Some(&untrusted),
            sasl: None,
            timeout: SHORT_TIMEOUT,
        })
        .await
        .map(|_| ());
        (good, bad)
    });
    assert!(good.is_ok(), "{good:?}");
    let bad = bad.unwrap_err();
    assert_eq!(bad.exit_code, Exit::Transport);
    assert!(bad.message.contains("TLS handshake"), "{}", bad.message);
}

#[test]
fn given_nothing_listening_when_connecting_then_it_is_a_transport_failure() {
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .map(|address| address.port())
        .unwrap();
    let error = runtime()
        .block_on(connect(ConnectOptions {
            brokers: vec![format!("127.0.0.1:{port}")],
            tls: None,
            sasl: None,
            timeout: SHORT_TIMEOUT,
        }))
        .map(|_| ())
        .unwrap_err();
    assert_eq!(error.exit_code, Exit::Transport);
    assert_eq!(
        error.message,
        format!("could not connect to Kafka at 127.0.0.1:{port}")
    );
}

#[test]
fn given_a_registry_when_a_subject_or_id_is_read_then_the_schema_comes_back() {
    let registry = FakeRegistry::start(vec![(
        "orders-value".to_owned(),
        7,
        "\"string\"".to_owned(),
    )])
    .unwrap();
    let url = registry.url();
    let certs = TlsCertOptions::default();
    let client = Registry {
        url: &url,
        tls_certs: &certs,
        timeout_ms: 5_000,
    };
    let (latest, by_id, missing) = runtime().block_on(async {
        (
            client.latest("orders-value").await,
            client.by_id(7).await,
            client.latest("orders-key").await,
        )
    });
    assert_eq!(latest.unwrap().id, 7);
    assert_eq!(by_id.unwrap().schema, "\"string\"");
    let missing = missing.unwrap_err();
    assert_eq!(missing.exit_code, Exit::Transport);
    assert!(missing.message.contains("404"), "{}", missing.message);
}

#[test]
fn given_a_registry_url_with_a_login_when_read_then_it_is_sent_as_basic_and_never_shown() {
    let registry = FakeRegistry::start(vec![(
        "orders-value".to_owned(),
        7,
        "\"string\"".to_owned(),
    )])
    .unwrap();
    let url = registry.url().replace("http://", "http://reader:s%40cret@");
    let certs = TlsCertOptions::default();
    let client = Registry {
        url: &url,
        tls_certs: &certs,
        timeout_ms: 5_000,
    };
    let (found, missing) = runtime().block_on(async {
        (
            client.latest("orders-value").await,
            client.latest("orders-key").await,
        )
    });
    assert_eq!(found.unwrap().id, 7);
    // base64("reader:s@cret")
    assert_eq!(registry.logins()[0], "Basic cmVhZGVyOnNAY3JldA==");
    let missing = format!("{:?}", missing.unwrap_err());
    assert!(!missing.contains("cret"), "{missing}");
    assert!(!missing.contains("reader"), "{missing}");
}

#[test]
fn given_many_records_when_produced_with_one_topic_list_then_the_cluster_lists_its_topics_once() {
    let broker = broker(FakeBrokerOptions::default());
    let after_first = runtime().block_on(async {
        let client = connect(plain(broker.address())).await.unwrap();
        let mut topics = Topics::default();
        let mut after_first = 0;
        for index in 0..5 {
            let outgoing = record(Some(&format!("key-{index}")), "x");
            produce(
                &client,
                "",
                &mut topics,
                outgoing,
                Compression::None,
                TIMEOUT,
            )
            .await
            .unwrap();
            if index == 0 {
                after_first = broker.topic_listings();
            }
        }
        after_first
    });
    assert_eq!(broker.records(TOPIC).len(), 5);
    assert_eq!(broker.topic_listings(), after_first);
}
