//! `preman run` on a kafka-request: the built binary against a copy of `tests/fixtures/kafka-ws`
//! and the in-process fake broker (record 124), so the exit codes and the render are the ones a
//! user sees.

use std::path::Path;
use std::process::{Command, Output};

use preman_kafka_fake::{FakeBroker, FakeBrokerOptions};

const ORDERS: (&str, i32) = ("orders", 3);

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
