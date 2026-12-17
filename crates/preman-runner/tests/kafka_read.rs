//! Consumers through `run_selection` against the in-process fake broker: where a read starts, what
//! it keeps, when it stops and what scripts see (record 124).

mod support;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use indexmap::IndexMap;
use preman_errors::Exit;
use preman_kafka_fake::{Appended, FakeBroker, FakeBrokerOptions};
use preman_runner::outcome::KafkaRunOutcome;
use preman_runner::{
    AbortSignal, BodyStore, RunEvent, RunOutcome, RunPorts, RunSelectionArgs, RunSelectionResult,
    kafka_topics, run_selection,
};
use preman_scripts::tests::TestStatus;
use support::{Clone, Collect, Failure};

const TIMEOUT_MS: u64 = 10_000;
const ORDERS: &str = "orders";
const ORDER_PARTITIONS: i32 = 3;
const READ_NAME: &str = "Read";
const READ_FILE: &str = "postman/collections/shop/Read.request.yaml";
const READ_FILE_OF_FEED: &str = "postman/collections/shop/Order Feed.request.yaml";
/// A time every seeded record carries: long before any run starts.
const SEEDED_AT_MS: i64 = 1_700_000_000_000;
const READ_BODY_MESSAGES: usize = 10_000;
const READ_BODY_BYTES: usize = 10 * 1024 * 1024;
/// A flood record's value whole: five times its preview, so the ring holds every one while the
/// whole records overflow the response body.
const FLOOD_VALUE_BYTES: usize = 5 * 1024;
/// Enough of them to come to about one and a half times the body cap whole.
const FLOOD_RECORDS: usize = READ_BODY_BYTES * 3 / 2 / FLOOD_VALUE_BYTES;
/// A read limit no machine, however slow, reads five records past: these tests prove what a read
/// keeps when its time is up, not how fast it gets there.
const READ_WINDOW_MS: u64 = 2_000;
/// Time for twelve thousand records on a slow machine; the read stops on its count well before.
const LONG_READ_MS: u64 = 60_000;

fn kafka_ws() -> Result<Clone, Failure> {
    Clone::of(&support::fixtures().join("kafka-ws"))
}

fn broker() -> Result<FakeBroker, Failure> {
    Ok(FakeBroker::start(FakeBrokerOptions {
        topics: vec![(ORDERS.to_owned(), ORDER_PARTITIONS)],
        ..FakeBrokerOptions::default()
    })?)
}

fn order(key: &str, value: &str) -> Appended {
    Appended {
        key: Some(key.as_bytes().to_vec()),
        value: Some(value.as_bytes().to_vec()),
        headers: vec![("source".to_owned(), Some(b"seed".to_vec()))],
        timestamp: SEEDED_AT_MS,
    }
}

/// Five orders over three partitions: `order-1`..`order-5`, the even ones paid.
fn seed(broker: &FakeBroker) {
    for index in 1..=5_i32 {
        let state = if index % 2 == 0 { "paid" } else { "open" };
        broker.append(
            ORDERS,
            index % ORDER_PARTITIONS,
            [order(
                &format!("order-{index}"),
                &format!(r#"{{"id": "order-{index}", "state": "{state}"}}"#),
            )],
        );
    }
}

/// A consumer of `orders` with the given lines after its `url`, written beside the fixture's.
fn write_read(ws: &Clone, rest: &str) -> Result<(), Failure> {
    let request = format!(
        "$kind: kafka-request\nname: {READ_NAME}\nurl:\n  - \"{{{{kafkaBrokers}}}}\"\nmode: consumer\n\
         topics:\n  - name: {ORDERS}\n{rest}order: 70\n"
    );
    std::fs::write(ws.path(READ_FILE), request)?;
    Ok(())
}

fn args(ws: &Clone, selector: &str, broker: &FakeBroker) -> RunSelectionArgs {
    RunSelectionArgs {
        dir: ws.root(),
        selector: Some(selector.to_owned()),
        cert_base_dir: ws.root(),
        timeout_ms: TIMEOUT_MS,
        script_timeout_ms: TIMEOUT_MS,
        vars: [("kafkaBrokers".to_owned(), broker.address())]
            .into_iter()
            .collect::<IndexMap<_, _>>(),
        ..RunSelectionArgs::default()
    }
}

fn run(ws: &Clone, selector: &str, broker: &FakeBroker) -> RunSelectionResult {
    run_selection(&args(ws, selector, broker), RunPorts::default()).expect("a consumer runs")
}

fn kafka(result: &RunSelectionResult) -> &KafkaRunOutcome {
    match &result.outcome {
        Some(RunOutcome::Kafka(kafka)) => kafka,
        other => panic!("expected a Kafka outcome, got {other:?}"),
    }
}

fn keys(outcome: &KafkaRunOutcome) -> Vec<String> {
    let read = outcome.read.as_ref().expect("a read");
    let mut keys: Vec<String> = read
        .messages()
        .iter()
        .filter_map(|message| message["key"].as_str().map(str::to_owned))
        .collect();
    keys.sort();
    keys
}

#[test]
fn given_seeded_orders_when_a_postman_consumer_reads_from_the_beginning_then_it_keeps_all_of_them()
-> Result<(), Failure> {
    let ws = kafka_ws()?;
    let broker = broker()?;
    seed(&broker);

    let result = run(&ws, "shop/Order Feed", &broker);

    let outcome = kafka(&result);
    assert_eq!(result.exit_code, Exit::Ok, "{:?}", outcome.failure);
    assert!(outcome.consumer);
    let read = outcome.read.as_ref().expect("a read");
    assert_eq!(read.start, "earliest");
    assert_eq!(read.reason, "idle");
    assert_eq!(read.scanned, 5);
    assert_eq!(
        keys(outcome),
        ["order-1", "order-2", "order-3", "order-4", "order-5"]
    );
    let first = &read.messages()[0];
    assert_eq!(first["topic"], ORDERS);
    assert_eq!(first["headers"][0]["key"], "source");
    assert_eq!(first["headers"][0]["value"], "seed");
    assert!(
        first["value"]["state"].is_string(),
        "decoded as JSON: {first}"
    );
    assert!(
        outcome.report.warnings.is_empty(),
        "{:?}",
        outcome.report.warnings
    );
    Ok(())
}

#[test]
fn given_a_key_and_value_filter_when_the_first_match_is_wanted_then_it_keeps_that_one_record()
-> Result<(), Failure> {
    let ws = kafka_ws()?;
    let broker = broker()?;
    seed(&broker);
    write_read(
        &ws,
        "startPosition:\n  type: beginning\nstopAfter:\n  maxRecords: 1\n  maxDurationMs: 5000\n\
         preman:\n  filter:\n    key: order-4\n    valueContains: paid\n",
    )?;

    let result = run(&ws, "shop/Read", &broker);

    let outcome = kafka(&result);
    assert_eq!(result.exit_code, Exit::Ok, "{:?}", outcome.failure);
    assert_eq!(keys(outcome), ["order-4"]);
    assert_eq!(outcome.read.as_ref().map(|read| read.reason), Some("count"));
    Ok(())
}

#[test]
fn given_a_value_filter_and_a_count_when_read_then_it_stops_at_the_count() -> Result<(), Failure> {
    let ws = kafka_ws()?;
    let broker = broker()?;
    seed(&broker);
    write_read(
        &ws,
        "startPosition:\n  type: beginning\nstopAfter:\n  maxRecords: 2\n  maxDurationMs: 5000\n\
         preman:\n  filter:\n    valueContains: paid\n",
    )?;

    let result = run(&ws, "shop/Read", &broker);

    let outcome = kafka(&result);
    assert_eq!(result.exit_code, Exit::Ok, "{:?}", outcome.failure);
    assert_eq!(keys(outcome), ["order-2", "order-4"]);
    let read = outcome.read.as_ref().expect("a read");
    assert_eq!(read.reason, "count");
    assert_eq!(read.matched, 2);
    Ok(())
}

#[test]
fn given_no_record_matches_when_the_read_times_out_then_it_exits_two_and_after_consume_still_runs()
-> Result<(), Failure> {
    let ws = kafka_ws()?;
    let broker = broker()?;
    seed(&broker);
    write_read(
        &ws,
        &format!(
            "startPosition:\n  type: beginning\nstopAfter:\n  maxRecords: 1\n  \
             maxDurationMs: {READ_WINDOW_MS}\npreman:\n  filter:\n    key: order-9\nscripts:\n  \
             - type: afterConsume\n    language: text/javascript\n    code: |-\n      \
             pm.test(\"nothing kept\", () => pm.expect(pm.response.json()).to.have.length(0));\n"
        ),
    )?;

    let result = run(&ws, "shop/Read", &broker);

    let outcome = kafka(&result);
    assert_eq!(result.exit_code, Exit::Transport);
    let failure = outcome.failure.as_ref().expect("a failure");
    assert_eq!(
        failure.message,
        format!("no message matched on orders within {READ_WINDOW_MS} ms")
    );
    assert_eq!(outcome.read.as_ref().map(|read| read.scanned), Some(5));
    assert_eq!(outcome.report.tests.len(), 1);
    assert_eq!(outcome.report.tests[0].status, TestStatus::Passed);
    Ok(())
}

#[test]
fn given_an_after_consume_test_that_fails_when_read_then_it_exits_four() -> Result<(), Failure> {
    let ws = kafka_ws()?;
    let broker = broker()?;
    seed(&broker);
    write_read(
        &ws,
        "startPosition:\n  type: beginning\nstopAfter:\n  maxRecords: 1\n  maxDurationMs: 5000\n\
         scripts:\n  - type: afterConsume\n    language: text/javascript\n    code: |-\n      \
         pm.test(\"it is order 9\", () => pm.expect(pm.response.json()[0].key).to.equal(\"order-9\"));\n",
    )?;

    let result = run(&ws, "shop/Read", &broker);

    let outcome = kafka(&result);
    assert_eq!(result.exit_code, Exit::Test);
    assert!(outcome.failure.is_none());
    assert_eq!(outcome.report.tests[0].status, TestStatus::Failed);
    Ok(())
}

#[test]
fn given_a_read_that_never_stops_on_a_count_when_its_time_is_up_then_it_keeps_everything_it_saw()
-> Result<(), Failure> {
    let ws = kafka_ws()?;
    let broker = broker()?;
    seed(&broker);
    write_read(
        &ws,
        &format!(
            "startPosition:\n  type: beginning\nstopAfter:\n  maxDurationMs: {READ_WINDOW_MS}\n\
             preman:\n  stopAfter: never\n"
        ),
    )?;

    let result = run(&ws, "shop/Read", &broker);

    let outcome = kafka(&result);
    assert_eq!(result.exit_code, Exit::Ok, "{:?}", outcome.failure);
    let read = outcome.read.as_ref().expect("a read");
    assert_eq!(read.reason, "timeout");
    assert_eq!(read.messages().len(), 5);
    Ok(())
}

#[test]
fn given_records_from_before_the_run_when_read_from_run_start_then_only_the_runs_own_are_kept()
-> Result<(), Failure> {
    let ws = kafka_ws()?;
    let broker = broker()?;
    seed(&broker);
    // Order Created writes order-1001 in this run; Order Reply reads from the run's start.
    let run_args = args(&ws, "shop", &broker);
    std::fs::remove_file(ws.path("postman/collections/shop/Wrong Amount.request.yaml"))?;
    std::fs::remove_file(ws.path("postman/collections/shop/Order Proto.request.yaml"))?;
    std::fs::remove_file(ws.path("postman/collections/shop/Order Avro.request.yaml"))?;
    std::fs::remove_file(ws.path("postman/collections/shop/Order Feed.request.yaml"))?;

    let result = run_selection(&run_args, RunPorts::default())?;

    assert_eq!(result.exit_code, Exit::Ok);
    let group = result.group.as_ref().expect("a collection run");
    let reply = match &group.items[1].outcome {
        Some(RunOutcome::Kafka(kafka)) => kafka,
        other => panic!("expected a Kafka outcome, got {other:?}"),
    };
    let read = reply.read.as_ref().expect("a read");
    assert_eq!(read.start, "run-start");
    assert_eq!(read.scanned, 1, "the seeded orders are before the run");
    assert_eq!(keys(reply), ["order-1001"]);
    Ok(())
}

#[test]
fn given_a_topic_the_cluster_lacks_when_read_then_it_exits_two() -> Result<(), Failure> {
    let ws = kafka_ws()?;
    let broker = broker()?;
    let request =
        std::fs::read_to_string(ws.path("postman/collections/shop/Order Feed.request.yaml"))?
            .replace("name: orders", "name: refunds");
    std::fs::write(
        ws.path("postman/collections/shop/Order Feed.request.yaml"),
        request,
    )?;

    let result = run(&ws, "shop/Order Feed", &broker);

    let outcome = kafka(&result);
    assert_eq!(result.exit_code, Exit::Transport);
    assert!(outcome.read.is_none());
    assert_eq!(
        outcome
            .failure
            .as_ref()
            .map(|failure| failure.message.as_str()),
        Some("topic \"refunds\" does not exist on the Kafka cluster")
    );
    Ok(())
}

#[test]
fn given_a_partition_listed_twice_when_read_then_its_records_come_back_once() -> Result<(), Failure>
{
    let ws = kafka_ws()?;
    let broker = broker()?;
    seed(&broker);
    write_read(
        &ws,
        "    partitions: [2, 2]\nstartPosition:\n  type: beginning\nstopAfter:\n  idleMs: 300\n",
    )?;

    let result = run(&ws, "shop/Read", &broker);

    assert_eq!(result.exit_code, Exit::Ok);
    assert_eq!(keys(kafka(&result)), vec!["order-2", "order-5"]);
    Ok(())
}

#[test]
fn given_a_negative_partition_when_read_then_it_is_a_usage_error() -> Result<(), Failure> {
    let ws = kafka_ws()?;
    let broker = broker()?;
    write_read(
        &ws,
        "    partitions: [-1]\nstartPosition:\n  type: beginning\n",
    )?;

    let failure = run_selection(&args(&ws, "shop/Read", &broker), RunPorts::default())
        .err()
        .map(|error| (error.exit_code, error.message));
    assert_eq!(
        failure,
        Some((
            Exit::Cli,
            "topic \"orders\" lists -1, which is not a partition".to_owned()
        ))
    );
    Ok(())
}

#[test]
fn given_a_read_when_run_then_its_messages_stream_as_batches_before_the_end() -> Result<(), Failure>
{
    let ws = kafka_ws()?;
    let broker = broker()?;
    seed(&broker);
    let collect = Collect::new("read");
    let ports = RunPorts {
        sink: Some(Arc::clone(&collect) as Arc<dyn preman_runner::RunEventSink>),
        ..RunPorts::default()
    };

    let result = run_selection(&args(&ws, "shop/Order Feed", &broker), ports)?;

    assert_eq!(result.exit_code, Exit::Ok);
    let streamed: usize = collect
        .events()
        .iter()
        .map(|event| match event {
            RunEvent::KafkaMessages { messages, .. } => messages.len(),
            _ => 0,
        })
        .sum();
    assert_eq!(streamed, 5);
    let order: Vec<&'static str> = collect
        .events()
        .iter()
        .filter_map(|event| match event {
            RunEvent::RequestSent { .. } => Some("sent"),
            RunEvent::KafkaMessages { .. } => Some("messages"),
            RunEvent::ResponseHead { .. } => Some("head"),
            _ => None,
        })
        .collect();
    assert_eq!(order.first(), Some(&"sent"));
    assert_eq!(order.last(), Some(&"head"));
    Ok(())
}

#[test]
fn given_a_body_store_when_a_read_runs_then_the_window_can_page_its_kept_records_and_read_one_whole()
-> Result<(), Failure> {
    let ws = kafka_ws()?;
    let broker = broker()?;
    seed(&broker);
    let collect = Collect::new("read");
    let bodies = Arc::new(Mutex::new(BodyStore::new()));
    let ports = RunPorts {
        sink: Some(Arc::clone(&collect) as Arc<dyn preman_runner::RunEventSink>),
        bodies: Some(Arc::clone(&bodies)),
        ..RunPorts::default()
    };

    let result = run_selection(&args(&ws, "shop/Order Feed", &broker), ports)?;

    assert_eq!(result.exit_code, Exit::Ok);
    let events = collect.events();
    let (handle, lanes) = events
        .iter()
        .find_map(|event| match event {
            RunEvent::KafkaReadStart {
                handle, partitions, ..
            } => Some((handle.clone(), partitions.len())),
            _ => None,
        })
        .ok_or("no kafka-read-start")?;
    assert_eq!(lanes, usize::try_from(ORDER_PARTITIONS)?);
    let handle = handle.ok_or("the read has no handle")?;
    let ended = events.iter().find_map(|event| match event {
        RunEvent::KafkaReadEnd {
            reason, matched, ..
        } => Some((reason.clone(), *matched)),
        _ => None,
    });
    assert_eq!(ended.map(|(_, matched)| matched), Some(5));
    let counted: u64 = events
        .iter()
        .filter_map(|event| match event {
            RunEvent::KafkaMessages { partitions, .. } => Some(partitions),
            _ => None,
        })
        .flatten()
        .fold(std::collections::BTreeMap::new(), |mut last, count| {
            last.insert(count.partition, count.matched);
            last
        })
        .values()
        .sum();
    assert_eq!(counted, 5);

    let store = bodies.lock().map_err(|_| "poisoned")?;
    let page = store.kafka_rows(&handle, 5, 2)?;
    let seqs: Vec<u64> = page.messages.iter().map(|row| row.seq).collect();
    assert_eq!(seqs, vec![4, 3]);
    assert_eq!(page.older, 2);
    let whole = store.kafka_record(&handle, 1)?;
    assert_eq!(whole["topic"], ORDERS);
    Ok(())
}

#[test]
fn given_a_kafka_request_when_its_topics_are_listed_then_every_topic_comes_with_its_partitions()
-> Result<(), Failure> {
    let ws = kafka_ws()?;
    let broker = broker()?;

    let topics = kafka_topics(&args(&ws, "shop/Order Feed", &broker), None)?;

    assert_eq!(
        topics
            .iter()
            .find(|topic| topic.name == ORDERS)
            .map(|topic| topic.partitions),
        Some(ORDER_PARTITIONS)
    );
    Ok(())
}

#[test]
fn given_more_records_than_scripts_hold_when_read_then_pm_response_json_keeps_the_newest_ten_thousand()
-> Result<(), Failure> {
    let ws = kafka_ws()?;
    let broker = broker()?;
    let total = READ_BODY_MESSAGES + 2_000;
    broker.append(
        ORDERS,
        0,
        (0..total).map(|index| order(&format!("k-{index}"), &format!("{index}"))),
    );
    write_read(
        &ws,
        &format!(
            "startPosition:\n  type: beginning\nstopAfter:\n  maxRecords: {total}\n  \
             maxDurationMs: {LONG_READ_MS}\nscripts:\n  - type: afterConsume\n    language: text/javascript\n    \
             code: |-\n      pm.test(\"capped\", () => {{\n        const kept = pm.response.json();\n        \
             pm.expect(kept).to.have.length({READ_BODY_MESSAGES});\n        \
             pm.expect(kept[kept.length - 1].key).to.equal(\"k-{last}\");\n        \
             pm.expect(pm.response.read.inResponse).to.equal({READ_BODY_MESSAGES});\n        \
             pm.expect(pm.response.read.leftOut).to.equal(2000);\n      }});\n",
            last = total - 1
        ),
    )?;

    let run_args = RunSelectionArgs {
        timeout_ms: LONG_READ_MS,
        ..args(&ws, "shop/Read", &broker)
    };

    let result = run_selection(&run_args, RunPorts::default())?;

    let outcome = kafka(&result);
    assert_eq!(result.exit_code, Exit::Ok, "{:?}", outcome.report.tests);
    assert_eq!(outcome.read.as_ref().map(|read| read.reason), Some("count"));
    let read = outcome.read.as_ref().expect("a read");
    assert_eq!(read.scanned, u64::try_from(total)?);
    assert_eq!(read.messages().len(), READ_BODY_MESSAGES);
    assert_eq!(read.in_body, u64::try_from(READ_BODY_MESSAGES)?);
    assert_eq!(read.left_out, 2_000);
    assert_eq!(
        outcome.report.tests.first().map(|test| &test.status),
        Some(&TestStatus::Passed),
        "{:?}",
        outcome.report.tests
    );
    assert!(
        outcome
            .report
            .warnings
            .iter()
            .any(|warning| warning.starts_with("2000 older messages left out")),
        "{:?}",
        outcome.report.warnings
    );
    Ok(())
}

#[test]
fn given_a_flood_bigger_than_the_body_cap_when_read_then_the_body_stays_under_it_and_says_what_it_left_out()
-> Result<(), Failure> {
    let ws = kafka_ws()?;
    let broker = broker()?;
    let value = "v".repeat(FLOOD_VALUE_BYTES);
    broker.append(
        ORDERS,
        0,
        (0..FLOOD_RECORDS).map(|index| order(&format!("k-{index}"), &value)),
    );
    write_read(
        &ws,
        &format!(
            "startPosition:\n  type: beginning\nstopAfter:\n  maxRecords: {FLOOD_RECORDS}\n  \
             maxDurationMs: {LONG_READ_MS}\nscripts:\n  - type: afterConsume\n    language: text/javascript\n    \
             code: |-\n      pm.test(\"left out\", () => {{\n        const read = pm.response.read;\n        \
             pm.expect(read.leftOut).to.be.above(0);\n        \
             pm.expect(read.inResponse + read.leftOut).to.equal(read.kept);\n        \
             pm.expect(pm.response.json()).to.have.length(read.inResponse);\n        \
             pm.expect(pm.response.responseSize).to.be.at.most({READ_BODY_BYTES});\n        \
             pm.expect(pm.response.json().at(-1).key).to.equal(\"k-{last}\");\n      }});\n",
            last = FLOOD_RECORDS - 1
        ),
    )?;
    let run_args = RunSelectionArgs {
        timeout_ms: LONG_READ_MS,
        ..args(&ws, "shop/Read", &broker)
    };
    let collect = Collect::new("read");
    let ports = RunPorts {
        sink: Some(Arc::clone(&collect) as Arc<dyn preman_runner::RunEventSink>),
        bodies: Some(Arc::new(std::sync::Mutex::new(
            preman_runner::BodyStore::new(),
        ))),
        ..RunPorts::default()
    };

    let result = run_selection(&run_args, ports)?;

    let outcome = kafka(&result);
    assert_eq!(result.exit_code, Exit::Ok, "{:?}", outcome.report.tests);
    assert_eq!(
        outcome.report.tests.first().map(|test| &test.status),
        Some(&TestStatus::Passed),
        "{:?}",
        outcome.report.tests
    );
    let read = outcome.read.as_ref().expect("a read");
    assert_eq!(read.matched, u64::try_from(FLOOD_RECORDS)?);
    assert!(read.body.len() <= READ_BODY_BYTES, "{}", read.body.len());
    assert!(read.left_out > 0);
    assert_eq!(read.in_body + read.left_out, read.matched);
    assert_eq!(
        u64::try_from(read.messages().len())?,
        read.in_body,
        "the body parses to the records it counts"
    );
    let window_body = collect.events().into_iter().find_map(|event| match event {
        RunEvent::ResponseBody { body, .. } => Some(body.byte_length),
        _ => None,
    });
    assert_eq!(
        window_body,
        Some(u64::try_from(read.body.len())?),
        "the window gets the same body"
    );
    assert!(
        outcome
            .report
            .warnings
            .iter()
            .any(|warning| warning
                .starts_with(&format!("{} older messages left out", read.left_out))),
        "{:?}",
        outcome.report.warnings
    );
    Ok(())
}

/// A consumer whose `afterConsume` script would pass, so a warning is the only sign it was skipped.
const AFTER_CONSUME: &str = "scripts:\n  - type: afterConsume\n    language: text/javascript\n    \
                             code: |-\n      pm.test(\"ran\", () => {});\n";
const SKIPPED_NOT_READ: &str = "afterConsume scripts skipped: the read never started";
const SKIPPED_CANCELLED: &str = "afterConsume scripts skipped: the run was stopped";
/// Long enough that a stop always lands while the read or its connect is still waiting.
const STOP_AFTER: Duration = Duration::from_millis(300);

/// Fires `signal` after [`STOP_AFTER`], as the window's stop button would mid-run.
fn stop_later(signal: &AbortSignal) -> std::thread::JoinHandle<()> {
    let signal = signal.clone();
    std::thread::spawn(move || {
        std::thread::sleep(STOP_AFTER);
        signal.abort();
    })
}

fn usage_error(ws: &Clone, broker: &FakeBroker) -> Option<(Exit, String)> {
    run_selection(&args(ws, "shop/Read", broker), RunPorts::default())
        .err()
        .map(|error| (error.exit_code, error.message))
}

#[test]
fn given_limits_no_read_can_keep_to_when_read_then_each_is_a_usage_error_naming_it()
-> Result<(), Failure> {
    let ws = kafka_ws()?;
    let broker = broker()?;
    let cases = [
        (
            "stopAfter:\n  maxRecords: -1\n",
            "stopAfter.maxRecords is -1, which is not a count of records",
        ),
        (
            "stopAfter:\n  maxRecords: 0\n",
            "stopAfter.maxRecords is 0, which is not a count of records",
        ),
        (
            "stopAfter:\n  maxRecords: 2.5\n",
            "stopAfter.maxRecords is 2.5, which is not a count of records",
        ),
        (
            "stopAfter:\n  maxDurationMs: -100\n",
            "stopAfter.maxDurationMs is -100, which is not a time in milliseconds",
        ),
        (
            "stopAfter:\n  idleMs: 0.5\n",
            "stopAfter.idleMs is 0.5, which is not a time in milliseconds",
        ),
        (
            "startPosition:\n  type: timestamp\n  timestamp: -1\n",
            "startPosition.timestamp is -1, which is not a time in milliseconds since 1970",
        ),
        (
            "stopAfter:\n  endPosition:\n    type: timestamp\n    timestamp: 1.5\n",
            "stopAfter.endPosition.timestamp is 1.5, which is not a time in milliseconds since 1970",
        ),
    ];

    for (rest, message) in cases {
        write_read(&ws, rest)?;
        assert_eq!(
            usage_error(&ws, &broker),
            Some((Exit::Cli, message.to_owned())),
            "{rest}"
        );
    }
    Ok(())
}

#[test]
fn given_zero_for_the_time_limits_when_read_then_they_stay_unset_as_postman_writes_them()
-> Result<(), Failure> {
    let ws = kafka_ws()?;
    let broker = broker()?;
    seed(&broker);
    write_read(
        &ws,
        "startPosition:\n  type: beginning\nstopAfter:\n  maxRecords: 5\n  maxDurationMs: 0\n  \
         idleMs: 0\n",
    )?;

    let result = run(&ws, "shop/Read", &broker);

    let outcome = kafka(&result);
    assert_eq!(result.exit_code, Exit::Ok, "{:?}", outcome.failure);
    assert_eq!(outcome.read.as_ref().map(|read| read.reason), Some("count"));
    Ok(())
}

#[test]
fn given_a_topic_pattern_when_read_then_it_is_refused_before_connecting() -> Result<(), Failure> {
    let ws = kafka_ws()?;
    let broker = broker()?;
    let request = std::fs::read_to_string(ws.path(READ_FILE_OF_FEED))?
        .replace("name: orders", "name: \"^orders-.*\"");
    std::fs::write(ws.path(READ_FILE_OF_FEED), request)?;

    let failure = run_selection(&args(&ws, "shop/Order Feed", &broker), RunPorts::default())
        .err()
        .map(|error| (error.exit_code, error.message));

    assert_eq!(
        failure,
        Some((
            Exit::Cli,
            "topic \"^orders-.*\" is a pattern; preman does not support topic patterns".to_owned()
        ))
    );
    Ok(())
}

#[test]
fn given_a_broker_nobody_listens_on_when_read_then_it_exits_two_and_says_the_read_never_started()
-> Result<(), Failure> {
    let ws = kafka_ws()?;
    let broker = broker()?;
    write_read(
        &ws,
        &format!("startPosition:\n  type: beginning\n{AFTER_CONSUME}"),
    )?;
    let closed = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?;
    let mut run_args = args(&ws, "shop/Read", &broker);
    run_args
        .vars
        .insert("kafkaBrokers".to_owned(), closed.to_string());

    let result = run_selection(&run_args, RunPorts::default())?;

    let outcome = kafka(&result);
    assert_eq!(result.exit_code, Exit::Transport);
    assert!(outcome.read.is_none());
    assert!(outcome.failure.is_some());
    assert!(outcome.report.tests.is_empty());
    assert!(
        outcome
            .report
            .warnings
            .contains(&SKIPPED_NOT_READ.to_owned()),
        "{:?}",
        outcome.report.warnings
    );
    Ok(())
}

#[test]
fn given_nothing_matches_when_the_read_goes_idle_then_it_exits_two() -> Result<(), Failure> {
    let ws = kafka_ws()?;
    let broker = broker()?;
    seed(&broker);
    write_read(
        &ws,
        "startPosition:\n  type: beginning\nstopAfter:\n  idleMs: 300\n  maxDurationMs: 5000\n\
         preman:\n  filter:\n    key: order-9\n",
    )?;

    let result = run(&ws, "shop/Read", &broker);

    let outcome = kafka(&result);
    assert_eq!(result.exit_code, Exit::Transport);
    assert_eq!(outcome.read.as_ref().map(|read| read.reason), Some("idle"));
    assert_eq!(
        outcome
            .failure
            .as_ref()
            .map(|failure| failure.message.as_str()),
        Some("no message matched on orders before the read went idle")
    );
    Ok(())
}

#[test]
fn given_a_stop_while_reading_when_read_then_it_is_cancelled_and_its_scripts_do_not_run()
-> Result<(), Failure> {
    let ws = kafka_ws()?;
    let broker = broker()?;
    seed(&broker);
    write_read(
        &ws,
        &format!(
            "startPosition:\n  type: beginning\nstopAfter:\n  maxDurationMs: {TIMEOUT_MS}\n\
             preman:\n  stopAfter: never\n{AFTER_CONSUME}"
        ),
    )?;
    let signal = AbortSignal::new();
    let stopper = stop_later(&signal);

    let result = run_selection(
        &args(&ws, "shop/Read", &broker),
        RunPorts {
            signal: Some(signal),
            ..RunPorts::default()
        },
    )?;
    stopper.join().map_err(|_| "the stopper panicked")?;

    let outcome = kafka(&result);
    assert_eq!(result.exit_code, Exit::Transport);
    assert_eq!(
        outcome.read.as_ref().map(|read| read.reason),
        Some("cancelled")
    );
    assert!(outcome.report.tests.is_empty());
    assert!(
        outcome
            .report
            .warnings
            .contains(&SKIPPED_CANCELLED.to_owned()),
        "{:?}",
        outcome.report.warnings
    );
    Ok(())
}

#[test]
fn given_a_stop_while_connecting_when_read_then_it_says_the_run_was_stopped() -> Result<(), Failure>
{
    let ws = kafka_ws()?;
    let broker = broker()?;
    write_read(
        &ws,
        &format!("startPosition:\n  type: beginning\n{AFTER_CONSUME}"),
    )?;
    // Accepts the connection and never answers, so the connect waits out its timeout.
    let silent = std::net::TcpListener::bind("127.0.0.1:0")?;
    let mut run_args = args(&ws, "shop/Read", &broker);
    run_args
        .vars
        .insert("kafkaBrokers".to_owned(), silent.local_addr()?.to_string());
    let signal = AbortSignal::new();
    let stopper = stop_later(&signal);

    let result = run_selection(
        &run_args,
        RunPorts {
            signal: Some(signal),
            ..RunPorts::default()
        },
    )?;
    stopper.join().map_err(|_| "the stopper panicked")?;

    let outcome = kafka(&result);
    assert!(outcome.read.is_none());
    let warnings = &outcome.report.warnings;
    assert!(
        warnings.contains(&SKIPPED_CANCELLED.to_owned()),
        "{warnings:?}"
    );
    assert!(
        !warnings.contains(&SKIPPED_NOT_READ.to_owned()),
        "{warnings:?}"
    );
    Ok(())
}

#[test]
fn given_an_after_produce_script_on_a_consumer_when_read_then_it_warns_that_it_does_not_run()
-> Result<(), Failure> {
    let ws = kafka_ws()?;
    let broker = broker()?;
    seed(&broker);
    write_read(
        &ws,
        "startPosition:\n  type: beginning\nstopAfter:\n  maxRecords: 1\nscripts:\n  - type: \
         afterProduce\n    language: text/javascript\n    code: |-\n      pm.test(\"never\", () => {});\n",
    )?;

    let result = run(&ws, "shop/Read", &broker);

    let outcome = kafka(&result);
    assert_eq!(result.exit_code, Exit::Ok, "{:?}", outcome.failure);
    assert!(outcome.report.tests.is_empty());
    assert!(
        outcome.report.warnings.iter().any(|warning| warning
            .starts_with("script type \"afterProduce\" does not run for a Kafka consumer")),
        "{:?}",
        outcome.report.warnings
    );
    Ok(())
}
