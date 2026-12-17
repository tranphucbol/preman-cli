//! Producing a kafka-request end to end, against the in-process fake broker (record 124): no
//! Docker and no cluster.

mod support;

use std::time::{Duration, Instant};

use indexmap::IndexMap;
use preman_errors::{Exit, PremanError};
use preman_kafka_fake::{FakeBroker, FakeBrokerOptions, FakeRegistry};
use preman_runner::outcome::{ItemStatus, KafkaRunOutcome};
use preman_runner::{RunOutcome, RunPorts, RunSelectionArgs, RunSelectionResult, run_selection};
use preman_scripts::tests::TestStatus;
use support::{Clone, Failure};

const TIMEOUT_MS: u64 = 5_000;
/// The CLI's request timeout when none is given: ten minutes, far past the connect cap.
const CLI_TIMEOUT_MS: u64 = 600_000;
/// The connect cap of record 124.
const CONNECT_CAP: Duration = Duration::from_secs(10);
/// How long past the connect cap an unreachable broker may take to be reported.
const CAP_SLACK: Duration = Duration::from_secs(5);
/// What the fake broker says when it refuses a login.
const FAKE_REFUSAL: &str = "Authentication failed: Invalid username or password";
const ORDERS: &str = "orders";
const ORDER_PARTITIONS: i32 = 3;
const PAYMENTS: &str = "payments.created";
const ORDER_CREATED: &str = "postman/collections/shop/Order Created.request.yaml";
const PAYMENT_SCHEMA_ID: u32 = 7;
const CONFLUENT_HEADER_BYTES: usize = 5;
/// Java's `Utils.murmur2` puts `order-1001` on partition 0 of three, and `order-1003` on 1.
const ORDER_1001_PARTITION: i32 = 0;
const ORDER_1003_PARTITION: i32 = 1;
/// The protobuf tag of `Order.id`: field 1, length-delimited.
const ORDER_ID_TAG: u8 = 0x0a;

fn kafka_ws() -> Result<Clone, Failure> {
    Clone::of(&support::fixtures().join("kafka-ws"))
}

fn broker(plain_login: Option<(&str, &str)>) -> Result<FakeBroker, Failure> {
    Ok(FakeBroker::start(FakeBrokerOptions {
        topics: vec![
            (ORDERS.to_owned(), ORDER_PARTITIONS),
            (PAYMENTS.to_owned(), 1),
        ],
        plain_login: plain_login.map(|(user, password)| (user.to_owned(), password.to_owned())),
        ..FakeBrokerOptions::default()
    })?)
}

fn run(ws: &Clone, selector: &str, vars: &[(&str, &str)]) -> RunSelectionResult {
    run_within(ws, selector, vars, TIMEOUT_MS)
}

fn run_within(
    ws: &Clone,
    selector: &str,
    vars: &[(&str, &str)],
    timeout_ms: u64,
) -> RunSelectionResult {
    let args = RunSelectionArgs {
        dir: ws.root(),
        selector: Some(selector.to_owned()),
        cert_base_dir: ws.root(),
        timeout_ms,
        script_timeout_ms: TIMEOUT_MS,
        vars: vars
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect::<IndexMap<_, _>>(),
        ..RunSelectionArgs::default()
    };
    run_selection(&args, RunPorts::default()).expect("a kafka-request runs")
}

fn kafka(result: &RunSelectionResult) -> &KafkaRunOutcome {
    match &result.outcome {
        Some(RunOutcome::Kafka(kafka)) => kafka,
        other => panic!("expected a Kafka outcome, got {other:?}"),
    }
}

#[test]
fn given_a_postman_only_producer_when_run_then_the_keyed_record_lands_on_the_java_partition_and_the_file_is_untouched()
-> Result<(), Failure> {
    let ws = kafka_ws()?;
    let broker = broker(None)?;
    let before = std::fs::read(ws.path(ORDER_CREATED))?;

    let result = run(
        &ws,
        "shop/Order Created",
        &[("kafkaBrokers", &broker.address())],
    );

    assert_eq!(result.exit_code, Exit::Ok, "{:?}", result.outcome);
    let outcome = kafka(&result);
    assert_eq!(outcome.written.len(), 1);
    assert_eq!(outcome.written[0].partition, ORDER_1001_PARTITION);
    assert_eq!(outcome.report.tests.len(), 1);
    assert_eq!(outcome.report.tests[0].status, TestStatus::Passed);
    let stored = broker.records(ORDERS);
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].partition, ORDER_1001_PARTITION);
    assert_eq!(stored[0].key.as_deref(), Some(b"order-1001".as_slice()));
    assert_eq!(
        stored[0].headers,
        vec![("source".to_owned(), Some(b"preman".to_vec()))]
    );
    let value: serde_json::Value =
        serde_json::from_slice(stored[0].value.as_deref().unwrap_or_default())?;
    assert_eq!(value["amount"], 1500);
    assert_eq!(std::fs::read(ws.path(ORDER_CREATED))?, before);
    Ok(())
}

#[test]
fn given_a_failing_pm_test_when_run_then_the_record_is_written_and_it_exits_four()
-> Result<(), Failure> {
    let ws = kafka_ws()?;
    let broker = broker(None)?;

    let result = run(
        &ws,
        "shop/Wrong Amount",
        &[("kafkaBrokers", &broker.address())],
    );

    assert_eq!(result.exit_code, Exit::Test);
    let outcome = kafka(&result);
    assert_eq!(outcome.report.tests[0].status, TestStatus::Failed);
    assert_eq!(broker.records(ORDERS)[0].partition, 0);
    Ok(())
}

#[test]
fn given_no_broker_listening_when_run_then_it_exits_two_and_skips_after_produce()
-> Result<(), Failure> {
    let ws = kafka_ws()?;
    let closed = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?;

    let result = run(
        &ws,
        "shop/Order Created",
        &[("kafkaBrokers", &closed.to_string())],
    );

    assert_eq!(result.exit_code, Exit::Transport);
    let outcome = kafka(&result);
    assert!(outcome.written.is_empty());
    let failure = outcome.failure.as_ref().expect("a transport failure");
    assert!(
        failure.message.starts_with("could not connect to Kafka at"),
        "{failure:?}"
    );
    assert!(outcome.report.tests.is_empty());
    assert!(
        outcome
            .report
            .warnings
            .iter()
            .any(|warning| warning.starts_with("afterProduce scripts skipped")),
        "{:?}",
        outcome.report.warnings
    );
    Ok(())
}

#[test]
fn given_a_topic_the_cluster_lacks_when_run_then_it_exits_two() -> Result<(), Failure> {
    let ws = kafka_ws()?;
    let broker = FakeBroker::start(FakeBrokerOptions {
        topics: vec![(PAYMENTS.to_owned(), 1)],
        ..FakeBrokerOptions::default()
    })?;

    let result = run(
        &ws,
        "shop/Order Created",
        &[("kafkaBrokers", &broker.address())],
    );

    assert_eq!(result.exit_code, Exit::Transport);
    let failure = kafka(&result).failure.as_ref().expect("a refused topic");
    assert_eq!(
        failure.message,
        "topic \"orders\" does not exist on the Kafka cluster"
    );
    Ok(())
}

#[test]
fn given_a_protobuf_value_when_run_then_the_broker_stores_the_encoded_message()
-> Result<(), Failure> {
    let ws = kafka_ws()?;
    let broker = broker(None)?;

    let result = run(
        &ws,
        "shop/Order Proto",
        &[("kafkaBrokers", &broker.address())],
    );

    assert_eq!(result.exit_code, Exit::Ok, "{:?}", result.outcome);
    let stored = broker.records(ORDERS);
    assert_eq!(stored[0].partition, ORDER_1003_PARTITION);
    let value = stored[0].value.clone().unwrap_or_default();
    assert_eq!(value.first(), Some(&ORDER_ID_TAG));
    assert!(
        value
            .windows(b"order-1003".len())
            .any(|window| window == b"order-1003"),
        "{value:?}"
    );
    Ok(())
}

#[test]
fn given_an_avro_value_and_a_registry_when_run_then_the_value_is_in_the_confluent_wire_format()
-> Result<(), Failure> {
    let ws = kafka_ws()?;
    let broker = broker(None)?;
    let schema = std::fs::read_to_string(ws.path("avro/payment.avsc"))?;
    let registry = FakeRegistry::start(vec![(
        format!("{PAYMENTS}-value"),
        PAYMENT_SCHEMA_ID,
        schema,
    )])?;

    let result = run(
        &ws,
        "shop/Order Avro",
        &[
            ("kafkaBrokers", &broker.address()),
            ("registryUrl", &registry.url()),
        ],
    );

    assert_eq!(result.exit_code, Exit::Ok, "{:?}", result.outcome);
    let value = broker.records(PAYMENTS)[0]
        .value
        .clone()
        .unwrap_or_default();
    let mut header = vec![0];
    header.extend_from_slice(&PAYMENT_SCHEMA_ID.to_be_bytes());
    assert_eq!(&value[..CONFLUENT_HEADER_BYTES], header.as_slice());
    // "pay-1" as an Avro string: zig-zag length 5 (0x0a), then the bytes.
    assert_eq!(
        &value[CONFLUENT_HEADER_BYTES..CONFLUENT_HEADER_BYTES + 6],
        b"\x0apay-1"
    );
    Ok(())
}

#[test]
fn given_a_sasl_plain_login_when_run_then_it_writes_and_a_wrong_password_exits_two()
-> Result<(), Failure> {
    let ws = kafka_ws()?;
    let broker = broker(Some(("shop", "secret")))?;
    let file = std::fs::read_to_string(ws.path(ORDER_CREATED))?;
    let with_auth = file.replace(
        "mode: producer\n",
        "mode: producer\nauth:\n  type: sasl\n  credentials:\n    mechanism: plain\n    username: shop\n    password: \"{{kafkaPassword}}\"\n",
    );
    std::fs::write(ws.path(ORDER_CREATED), with_auth)?;

    let right = run(
        &ws,
        "shop/Order Created",
        &[
            ("kafkaBrokers", &broker.address()),
            ("kafkaPassword", "secret"),
        ],
    );
    let wrong = run(
        &ws,
        "shop/Order Created",
        &[
            ("kafkaBrokers", &broker.address()),
            ("kafkaPassword", "nope"),
        ],
    );

    assert_eq!(right.exit_code, Exit::Ok, "{:?}", right.outcome);
    assert_eq!(wrong.exit_code, Exit::Transport);
    let failure = kafka(&wrong).failure.as_ref().expect("a refused login");
    assert!(
        failure.message.contains("refused the SASL login"),
        "{failure:?}"
    );
    assert!(!format!("{failure:?}").contains("nope"));
    assert_eq!(broker.records(ORDERS).len(), 1);
    Ok(())
}

#[test]
fn given_the_clis_ten_minute_timeout_and_a_wrong_password_when_run_then_it_exits_two_at_once_with_the_brokers_reason()
-> Result<(), Failure> {
    let ws = kafka_ws()?;
    let broker = broker(Some(("shop", "secret")))?;
    let file = std::fs::read_to_string(ws.path(ORDER_CREATED))?;
    let with_auth = file.replace(
        "mode: producer\n",
        "mode: producer\nauth:\n  type: sasl\n  credentials:\n    mechanism: plain\n    username: shop\n    password: nope\n",
    );
    std::fs::write(ws.path(ORDER_CREATED), with_auth)?;

    let started = Instant::now();
    let result = run_within(
        &ws,
        "shop/Order Created",
        &[("kafkaBrokers", &broker.address())],
        CLI_TIMEOUT_MS,
    );
    let waited = started.elapsed();

    assert_eq!(result.exit_code, Exit::Transport);
    let failure = kafka(&result).failure.as_ref().expect("a refused login");
    assert!(
        failure.message.contains("refused the SASL login"),
        "{failure:?}"
    );
    assert!(
        failure.details.iter().any(|detail| detail == FAKE_REFUSAL),
        "{failure:?}"
    );
    assert!(
        waited < CAP_SLACK,
        "a refused login was retried for {waited:?}"
    );
    assert!(broker.records(ORDERS).is_empty());
    Ok(())
}

#[test]
fn given_the_clis_ten_minute_timeout_and_no_broker_when_run_then_it_gives_up_at_the_connect_cap()
-> Result<(), Failure> {
    let ws = kafka_ws()?;
    let closed = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?;

    let started = Instant::now();
    let result = run_within(
        &ws,
        "shop/Order Created",
        &[("kafkaBrokers", &closed.to_string())],
        CLI_TIMEOUT_MS,
    );
    let waited = started.elapsed();

    assert_eq!(result.exit_code, Exit::Transport);
    let failure = kafka(&result)
        .failure
        .as_ref()
        .expect("a transport failure");
    assert!(
        failure.message.starts_with("could not connect to Kafka at")
            || failure.message.ends_with("did not answer within 10000 ms"),
        "{failure:?}"
    );
    assert!(
        waited < CONNECT_CAP + CAP_SLACK,
        "an unreachable broker held the run for {waited:?}"
    );
    Ok(())
}

#[test]
fn given_a_collection_that_produces_then_consumes_when_run_then_the_consumers_read_what_it_wrote()
-> Result<(), Failure> {
    let ws = kafka_ws()?;
    let broker = broker(None)?;
    let schema = std::fs::read_to_string(ws.path("avro/payment.avsc"))?;
    let registry = FakeRegistry::start(vec![(
        format!("{PAYMENTS}-value"),
        PAYMENT_SCHEMA_ID,
        schema,
    )])?;

    let result = run(
        &ws,
        "shop",
        &[
            ("kafkaBrokers", &broker.address()),
            ("registryUrl", &registry.url()),
        ],
    );

    let group = result.group.as_ref().expect("a collection run");
    let statuses: Vec<(&str, ItemStatus)> = group
        .items
        .iter()
        .map(|item| (item.entry.name.as_str(), item.status))
        .collect();
    assert_eq!(
        statuses,
        [
            ("Order Created", ItemStatus::Ok),
            ("Wrong Amount", ItemStatus::Test),
            ("Order Proto", ItemStatus::Ok),
            ("Order Avro", ItemStatus::Ok),
            ("Order Feed", ItemStatus::Ok),
            ("Order Reply", ItemStatus::Ok),
        ]
    );
    let feed = match &group.items[4].outcome {
        Some(RunOutcome::Kafka(kafka)) => kafka.read.as_ref().expect("a read"),
        other => panic!("expected a Kafka outcome, got {other:?}"),
    };
    let messages = feed.messages();
    let ids: Vec<&str> = messages
        .iter()
        .filter_map(|message| message["key"].as_str())
        .collect();
    assert_eq!(ids.len(), 2, "the two keyed orders: {messages:?}");
    assert_eq!(messages.len(), 3, "the three orders the run wrote");
    let reply = match &group.items[5].outcome {
        Some(RunOutcome::Kafka(kafka)) => kafka,
        other => panic!("expected a Kafka outcome, got {other:?}"),
    };
    assert_eq!(reply.report.tests.len(), 1);
    assert_eq!(reply.report.tests[0].status, TestStatus::Passed);
    assert_eq!(result.exit_code, Exit::Test);
    Ok(())
}

const SCRIPTED: &str = "postman/collections/shop/Scripted.request.yaml";

const SCRIPTED_REQUEST: &str = r#"$kind: kafka-request
name: Scripted
url:
  - "{{kafkaBrokers}}"
mode: producer
messages:
  - $kind: kafka-message
    name: scripted
    topic: orders
    key:
      contentType: hex
      content: "6b 65 79"
    value:
      contentType: text
      content: before
    headers:
      - key: "{{traceHeader}}"
        value: abc
scripts:
  - type: beforeProduce
    language: text/javascript
    code: |-
      pm.request.topic = "payments.created";
      pm.request.body.raw = "after";
      pm.request.url = "localhost:1";
order: 60
"#;

#[test]
fn given_a_before_produce_script_when_run_then_its_topic_and_value_are_written_and_a_url_edit_is_ignored()
-> Result<(), Failure> {
    let ws = kafka_ws()?;
    let broker = broker(None)?;
    std::fs::write(ws.path(SCRIPTED), SCRIPTED_REQUEST)?;
    let brokers = format!("{0}, {0}", broker.address());

    let result = run(
        &ws,
        "shop/Scripted",
        &[("kafkaBrokers", &brokers), ("traceHeader", "trace-id")],
    );

    assert_eq!(result.exit_code, Exit::Ok, "{:?}", result.outcome);
    let records = broker.records(PAYMENTS);
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].key.as_deref(), Some(b"key".as_slice()));
    assert_eq!(records[0].value.as_deref(), Some(b"after".as_slice()));
    assert_eq!(
        records[0].headers,
        [("trace-id".to_owned(), Some(b"abc".to_vec()))]
    );
    assert!(broker.records(ORDERS).is_empty());
    assert!(
        kafka(&result)
            .report
            .warnings
            .iter()
            .any(|warning| warning.starts_with("pm.request.url was changed by a script")),
        "{:?}",
        kafka(&result).report.warnings
    );
    Ok(())
}

/// Runs `shop/Scripted` written as `request` and returns the error the run refuses it with.
fn refused(request: &str, trace_header: &str) -> Result<PremanError, Failure> {
    let ws = kafka_ws()?;
    let broker = broker(None)?;
    std::fs::write(ws.path(SCRIPTED), request)?;

    let args = RunSelectionArgs {
        dir: ws.root(),
        selector: Some("shop/Scripted".to_owned()),
        cert_base_dir: ws.root(),
        timeout_ms: TIMEOUT_MS,
        script_timeout_ms: TIMEOUT_MS,
        vars: IndexMap::from([
            ("kafkaBrokers".to_owned(), broker.address()),
            ("traceHeader".to_owned(), trace_header.to_owned()),
        ]),
        ..RunSelectionArgs::default()
    };
    let error = run_selection(&args, RunPorts::default()).expect_err("the request is refused");
    assert!(broker.records(ORDERS).is_empty() && broker.records(PAYMENTS).is_empty());
    Ok(error)
}

#[test]
fn given_a_timestamp_that_is_not_a_time_when_run_then_nothing_is_written() -> Result<(), Failure> {
    // 9000000000000000 is a whole number a YAML double holds, but past the last time a record
    // can carry, so it must be refused before the first message is written.
    for timestamp in ["-5", "9000000000000000"] {
        let request = SCRIPTED_REQUEST.replace(
            "    headers:\n",
            &format!("    timestamp: {timestamp}\n    headers:\n"),
        );
        let error = refused(&request, "trace-id")?;

        assert_eq!(error.exit_code, Exit::Cli);
        assert_eq!(
            error.message,
            format!(
                "messages[0].timestamp is {timestamp}, which is not a time in milliseconds since 1970"
            )
        );
    }
    Ok(())
}

#[test]
fn given_a_header_name_that_resolves_empty_when_run_then_nothing_is_written() -> Result<(), Failure>
{
    let error = refused(SCRIPTED_REQUEST, "")?;

    assert_eq!(error.exit_code, Exit::Cli);
    assert_eq!(
        error.message,
        "messages[0].headers has a header named \"{{traceHeader}}\", which is empty once its variables resolve"
    );
    Ok(())
}

#[test]
fn given_a_registry_nobody_listens_on_when_run_then_it_exits_two_and_writes_nothing()
-> Result<(), Failure> {
    let ws = kafka_ws()?;
    let broker = broker(None)?;
    let closed = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?;

    let result = run(
        &ws,
        "shop/Order Avro",
        &[
            ("kafkaBrokers", &broker.address()),
            ("registryUrl", &format!("http://{closed}")),
        ],
    );

    assert_eq!(result.exit_code, Exit::Transport);
    let outcome = kafka(&result);
    assert!(outcome.written.is_empty());
    let failure = outcome.failure.as_ref().expect("a transport failure");
    assert!(failure.message.contains("schema registry"), "{failure:?}");
    assert!(broker.records(PAYMENTS).is_empty());
    Ok(())
}

#[test]
fn given_a_collection_login_kafka_cannot_use_when_run_then_the_error_names_where_it_came_from()
-> Result<(), Failure> {
    let ws = kafka_ws()?;
    let broker = broker(None)?;
    let definition = ws.path("postman/collections/shop/.resources/definition.yaml");
    let mut collection = std::fs::read_to_string(&definition)?;
    collection.push_str("auth:\n  type: bearer\n  credentials:\n    token: abc\n");
    std::fs::write(&definition, collection)?;

    let error = refused_with(&ws, "shop/Order Created", &broker)?;

    assert_eq!(error.exit_code, Exit::Cli);
    assert_eq!(
        error.message,
        "auth type \"bearer\" is not supported for a Kafka request"
    );
    assert!(
        error
            .details
            .iter()
            .any(|detail| detail.contains("inherited from collection shop")),
        "{:?}",
        error.details
    );
    assert!(
        error
            .details
            .iter()
            .any(|detail| detail.contains("set auth: {type: noauth} on the request")),
        "{:?}",
        error.details
    );
    Ok(())
}

fn refused_with(ws: &Clone, selector: &str, broker: &FakeBroker) -> Result<PremanError, Failure> {
    let args = RunSelectionArgs {
        dir: ws.root(),
        selector: Some(selector.to_owned()),
        cert_base_dir: ws.root(),
        timeout_ms: TIMEOUT_MS,
        script_timeout_ms: TIMEOUT_MS,
        vars: [("kafkaBrokers".to_owned(), broker.address())]
            .into_iter()
            .collect::<IndexMap<_, _>>(),
        ..RunSelectionArgs::default()
    };
    run_selection(&args, RunPorts::default())
        .err()
        .ok_or_else(|| "the run was not refused".into())
}
