//! `preman run` on a kafka-request: the built binary against a copy of `tests/fixtures/kafka-ws`
//! and the in-process fake broker (record 124), so the exit codes and the render are the ones a
//! user sees.

use std::path::Path;
use std::process::{Command, Output};

use preman_kafka_fake::{Appended, FakeBroker, FakeBrokerOptions};

const ORDERS: (&str, i32) = ("orders", 3);
/// A time every seeded record carries: long before any run starts.
const SEEDED_AT_MS: i64 = 1_700_000_000_000;

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("a target dir");
    for entry in std::fs::read_dir(from).expect("the fixture") {
        let entry = entry.expect("an entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("a file type").is_dir() {
            copy(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).expect("a copy");
        }
    }
}

/// `preman <args>` in a fresh copy of the Kafka fixture, with `kafkaBrokers` set to `brokers`.
fn preman(brokers: &str, args: &[&str]) -> Output {
    let dir = tempfile::tempdir().expect("a temp dir");
    let root = dir.path().join("ws");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/kafka-ws");
    copy(&fixture, &root);
    Command::new(env!("CARGO_BIN_EXE_preman"))
        .args(args)
        .args(["--var", &format!("kafkaBrokers={brokers}")])
        .args(["--timeout-request", "3000"])
        .current_dir(&root)
        .env("PREMAN_PROFILE_DIR", dir.path().join("profile"))
        .env("NO_COLOR", "1")
        .env_remove("FORCE_COLOR")
        .output()
        .expect("run preman")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn broker() -> FakeBroker {
    FakeBroker::start(FakeBrokerOptions {
        topics: vec![(ORDERS.0.to_owned(), ORDERS.1)],
        ..FakeBrokerOptions::default()
    })
    .expect("the fake broker starts")
}

#[test]
fn given_a_reachable_broker_when_a_producer_runs_then_it_prints_where_the_record_went_and_exits_0()
{
    let broker = broker();

    let output = preman(&broker.address(), &["run", "shop/Order Created"]);

    let printed = stdout(&output);
    assert_eq!(output.status.code(), Some(0), "{printed}");
    assert!(
        printed.contains("shop/Order Created  →  PRODUCE orders"),
        "{printed}"
    );
    assert!(printed.contains("✓ WRITTEN 1"), "{printed}");
    assert!(
        printed.contains("orders · partition 0 · offset 0"),
        "{printed}"
    );
    assert!(printed.contains("1 test · 1 passed"), "{printed}");
}

#[test]
fn given_a_failing_pm_test_when_a_producer_runs_then_it_exits_4() {
    let broker = broker();

    let output = preman(&broker.address(), &["run", "shop/Wrong Amount"]);

    let printed = stdout(&output);
    assert_eq!(output.status.code(), Some(4), "{printed}");
    assert!(printed.contains("✗ the amount is 2000"), "{printed}");
}

#[test]
fn given_no_broker_when_a_producer_runs_then_it_prints_not_written_and_exits_2() {
    let closed = std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("a free port");

    let output = preman(&closed.to_string(), &["run", "shop/Order Created"]);

    let printed = stdout(&output);
    assert_eq!(output.status.code(), Some(2), "{printed}");
    assert!(printed.contains("✗ NOT WRITTEN"), "{printed}");
    assert!(
        printed.contains("could not connect to Kafka at"),
        "{printed}"
    );
}

fn seed(broker: &FakeBroker) {
    for (partition, key) in [(0, "order-1"), (1, "order-2"), (2, "order-3")] {
        broker.append(
            ORDERS.0,
            partition,
            [Appended {
                key: Some(key.as_bytes().to_vec()),
                value: Some(format!(r#"{{"id": "{key}"}}"#).into_bytes()),
                headers: Vec::new(),
                timestamp: SEEDED_AT_MS,
            }],
        );
    }
}

#[test]
fn given_seeded_orders_when_a_consumer_reads_from_the_beginning_then_it_prints_each_and_exits_0() {
    let broker = broker();
    seed(&broker);

    let output = preman(&broker.address(), &["run", "shop/Order Feed"]);

    let printed = stdout(&output);
    assert_eq!(output.status.code(), Some(0), "{printed}");
    assert!(
        printed.contains("shop/Order Feed  →  CONSUME orders"),
        "{printed}"
    );
    assert!(printed.contains("✓ READ 3"), "{printed}");
    assert!(
        printed.contains("orders · partition 1 · offset 0 · key order-2"),
        "{printed}"
    );
    assert!(
        printed.contains("stopped by idle · read 3 · kept 3"),
        "{printed}"
    );
}

#[test]
fn given_an_empty_topic_when_a_consumer_reads_then_it_prints_read_0_and_exits_2() {
    let broker = broker();

    let output = preman(&broker.address(), &["run", "shop/Order Feed"]);

    let printed = stdout(&output);
    assert_eq!(output.status.code(), Some(2), "{printed}");
    assert!(printed.contains("✗ READ 0"), "{printed}");
    assert!(
        printed.contains("no message arrived on orders before the read went idle"),
        "{printed}"
    );
}

#[test]
fn given_seeded_orders_when_a_consumer_reports_json_then_the_read_is_in_the_report() {
    let broker = broker();
    seed(&broker);

    let output = preman(
        &broker.address(),
        &["run", "shop/Order Feed", "--reporter", "json"],
    );

    let printed = stdout(&output);
    assert_eq!(output.status.code(), Some(0), "{printed}");
    let report: serde_json::Value = serde_json::from_str(&printed).expect("a JSON report");
    assert_eq!(report["protocol"], "kafka", "{printed}");
    assert_eq!(report["exitCode"], 0, "{printed}");
    assert_eq!(report["failure"], serde_json::Value::Null, "{printed}");
    let read = &report["read"];
    assert_eq!(read["stoppedBy"], "idle", "{printed}");
    assert_eq!(read["scanned"], 3, "{printed}");
    assert_eq!(read["dropped"], 0, "{printed}");
    assert_eq!(
        read["partitions"].as_array().map(Vec::len),
        Some(3),
        "{printed}"
    );
    assert_eq!(
        read["messages"].as_array().map(Vec::len),
        Some(3),
        "{printed}"
    );
}

#[test]
fn given_a_producer_when_it_reports_json_then_where_the_record_went_is_in_the_report() {
    let broker = broker();

    let output = preman(
        &broker.address(),
        &["run", "shop/Order Created", "--reporter", "json"],
    );

    let printed = stdout(&output);
    assert_eq!(output.status.code(), Some(0), "{printed}");
    let report: serde_json::Value = serde_json::from_str(&printed).expect("a JSON report");
    assert_eq!(report["ok"], true, "{printed}");
    let written = report["written"].as_array().expect("written records");
    assert_eq!(written.len(), 1, "{printed}");
    assert_eq!(written[0]["topic"], "orders", "{printed}");
    assert_eq!(written[0]["offset"], 0, "{printed}");
}

#[test]
fn given_an_empty_topic_when_a_consumer_reports_junit_then_the_read_is_an_error_case() {
    let broker = broker();

    let output = preman(
        &broker.address(),
        &["run", "shop/Order Feed", "--reporter", "junit"],
    );

    let printed = stdout(&output);
    assert_eq!(output.status.code(), Some(2), "{printed}");
    assert!(printed.contains("<error"), "{printed}");
    assert!(
        printed.contains("no message arrived on orders before the read went idle"),
        "{printed}"
    );
}

#[test]
fn given_a_collection_that_produces_then_consumes_when_run_then_the_reply_test_passes() {
    let broker = broker();

    let output = preman(&broker.address(), &["run", "shop"]);

    let printed = stdout(&output);
    // `Order Avro` names no registry here (exit 2) and `Wrong Amount` fails its pm.test (exit 4):
    // the run reports the worse, and every request after them still ran.
    assert_eq!(output.status.code(), Some(2), "{printed}");
    assert!(printed.contains("✗ shop/Wrong Amount"), "{printed}");
    let avro = printed
        .lines()
        .find(|line| line.contains("shop/Order Avro"))
        .unwrap_or_default();
    assert!(
        avro.starts_with('✗') && avro.contains("NOT WRITTEN"),
        "{printed}"
    );
    let reply = printed
        .lines()
        .find(|line| line.contains("shop/Order Reply"))
        .unwrap_or_default();
    assert!(reply.starts_with('✓'), "{printed}");
    assert!(reply.contains("READ 1"), "{printed}");
    assert!(reply.ends_with("1/1 tests"), "{printed}");
    let feed = printed
        .lines()
        .find(|line| line.contains("shop/Order Feed"))
        .unwrap_or_default();
    assert!(feed.contains("READ 3"), "{printed}");
}
