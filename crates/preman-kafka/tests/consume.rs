//! Reading against the in-process fake broker (record 124): start positions, the filter, the
//! stop conditions, and the bounds on memory under a flood.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use preman_errors::Exit;
use preman_kafka::consume::{
    KAFKA_BUFFERED_BYTES, KAFKA_BUFFERED_MESSAGES, MessageBatch, ReadContext, ReadFilter,
    ReadLimits, ReadOutcome, ReadRequest, ReadSink, ReadTopic, StartAt, StopAfter, StopReason,
    read,
};
use preman_kafka::decode::{Decoder, Format};
use preman_kafka::registry::Registry;
use preman_kafka::ring::{
    CONSUME_RING_BYTES, CONSUME_RING_MESSAGES, RECORD_PREVIEW_CHARS, RingLimits,
};
use preman_kafka::spill::{SpillDir, SpillLimits};
use preman_kafka::{ConnectOptions, Topics, avro, connect};
use preman_kafka_fake::{Appended, FakeBroker, FakeBrokerOptions, FakeRegistry};
use preman_tls::certs::TlsCertOptions;
use serde_json::json;

const TOPIC: &str = "orders";
const PARTITIONS: i32 = 3;
const TIMEOUT: Duration = Duration::from_secs(5);
const SHORT_READ: Duration = Duration::from_millis(600);
const BASE_TIME: i64 = 1_700_000_000_000;

fn broker() -> FakeBroker {
    FakeBroker::start(FakeBrokerOptions {
        topics: vec![(TOPIC.to_owned(), PARTITIONS)],
        ..FakeBrokerOptions::default()
    })
    .expect("the fake broker starts")
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
}

fn record(key: &str, value: &str, timestamp: i64) -> Appended {
    Appended {
        key: Some(key.as_bytes().to_vec()),
        value: Some(value.as_bytes().to_vec()),
        headers: vec![("source".to_owned(), Some(b"test".to_vec()))],
        timestamp,
    }
}

/// Three records on each partition, an hour apart per partition offset.
fn seeded() -> FakeBroker {
    let broker = broker();
    for partition in 0..PARTITIONS {
        broker.append(
            TOPIC,
            partition,
            (0..3).map(|index| {
                record(
                    &format!("order-{partition}-{index}"),
                    &format!(
                        "{{\"id\": {index}, \"state\": \"{}\"}}",
                        if index == 2 { "PAID" } else { "NEW" }
                    ),
                    BASE_TIME + i64::from(index) * 3_600_000,
                )
            }),
        );
    }
    broker
}

fn request(start: StartAt) -> ReadRequest {
    ReadRequest {
        topics: vec![ReadTopic {
            name: TOPIC.to_owned(),
            ..ReadTopic::default()
        }],
        start,
        filter: ReadFilter::default(),
        stop: StopAfter::default(),
        duration: SHORT_READ,
        connect_timeout: TIMEOUT,
    }
}

#[derive(Default)]
struct Read<'a> {
    decoder: Decoder,
    limits: ReadLimits,
    sink: Option<&'a mut (dyn ReadSink + 'a)>,
    spill: Option<preman_kafka::spill::Spill>,
    registry: Option<&'a Registry<'a>>,
}

async fn run_read(
    broker: &FakeBroker,
    request: ReadRequest,
    with: Read<'_>,
) -> Result<ReadOutcome, preman_errors::PremanError> {
    let client = connect(ConnectOptions {
        brokers: vec![broker.address()],
        tls: None,
        sasl: None,
        timeout: TIMEOUT,
    })
    .await?;
    let mut topics = Topics::default();
    read(
        ReadContext {
            client: &client,
            brokers: "fake",
            topics: &mut topics,
            registry: with.registry,
            decoder: with.decoder,
            spill: with.spill,
            sink: with.sink,
            cancel: None,
            limits: with.limits,
        },
        request,
    )
    .await
}

fn offsets(outcome: &ReadOutcome) -> Vec<(i32, i64)> {
    let mut seen: Vec<(i32, i64)> = outcome
        .ring
        .messages()
        .map(|message| (message.partition, message.offset))
        .collect();
    seen.sort_unstable();
    seen
}

#[test]
fn given_earliest_when_read_then_every_record_of_every_partition_comes_back_decoded() {
    let broker = seeded();
    let outcome = runtime()
        .block_on(run_read(
            &broker,
            request(StartAt::Earliest),
            Read::default(),
        ))
        .unwrap();
    assert_eq!(outcome.reason, StopReason::Timeout);
    assert_eq!(outcome.matched, 9);
    assert_eq!(outcome.ring.len(), 9);
    let first = outcome
        .ring
        .messages()
        .find(|message| message.partition == 1 && message.offset == 0)
        .unwrap();
    assert_eq!(
        outcome.message_json(first),
        json!({
            "topic": TOPIC,
            "partition": 1,
            "offset": 0,
            "timestamp": BASE_TIME,
            "key": "order-1-0",
            "value": {"id": 0, "state": "NEW"},
            "headers": [{"key": "source", "value": "test"}],
        })
    );
}

#[test]
fn given_latest_when_records_arrive_during_the_read_then_only_they_come_back() {
    let broker = Arc::new(seeded());
    let writer = Arc::clone(&broker);
    // Appended once the reader has fetched, so its latest offsets are already chosen.
    let late = std::thread::spawn(move || {
        while writer.fetches() == 0 {
            std::thread::sleep(Duration::from_millis(5));
        }
        writer.append(TOPIC, 2, [record("late", "{\"id\": 99}", BASE_TIME)]);
    });
    let mut read_request = request(StartAt::Latest);
    read_request.stop.max_records = Some(1);
    read_request.duration = TIMEOUT;
    let outcome = runtime()
        .block_on(run_read(&broker, read_request, Read::default()))
        .unwrap();
    late.join().unwrap();
    assert_eq!(outcome.reason, StopReason::Count);
    assert_eq!(offsets(&outcome), vec![(2, 3)]);
}

#[test]
fn given_a_start_time_when_read_then_each_partition_starts_at_its_first_record_at_or_after_it() {
    let broker = seeded();
    let outcome = runtime()
        .block_on(run_read(
            &broker,
            request(StartAt::Timestamp(BASE_TIME + 3_600_000)),
            Read::default(),
        ))
        .unwrap();
    assert_eq!(
        offsets(&outcome),
        vec![(0, 1), (0, 2), (1, 1), (1, 2), (2, 1), (2, 2)]
    );
}

#[test]
fn given_a_start_and_end_offset_on_one_partition_when_read_then_it_stops_at_the_end() {
    let broker = seeded();
    let mut read_request = request(StartAt::Latest);
    read_request.topics[0].partitions = Some(vec![1]);
    read_request.topics[0].start_offset = Some(1);
    read_request.topics[0].end_offset = Some(1);
    read_request.duration = TIMEOUT;
    let outcome = runtime()
        .block_on(run_read(&broker, read_request, Read::default()))
        .unwrap();
    assert_eq!(outcome.reason, StopReason::End);
    assert_eq!(offsets(&outcome), vec![(1, 1)]);
}

#[test]
fn given_a_key_filter_and_first_match_when_read_then_the_one_matching_record_stops_the_read() {
    let broker = seeded();
    let mut read_request = request(StartAt::Earliest);
    read_request.filter = ReadFilter {
        key: Some("order-2-2".to_owned()),
        value_contains: Some("PAID".to_owned()),
    };
    read_request.stop.max_records = Some(1);
    read_request.duration = TIMEOUT;
    let outcome = runtime()
        .block_on(run_read(&broker, read_request, Read::default()))
        .unwrap();
    assert_eq!(outcome.reason, StopReason::Count);
    assert_eq!(offsets(&outcome), vec![(2, 2)]);
}

#[test]
fn given_a_value_filter_and_a_count_when_read_then_only_matching_records_count() {
    let broker = seeded();
    let mut read_request = request(StartAt::Earliest);
    read_request.filter.value_contains = Some("PAID".to_owned());
    read_request.stop.max_records = Some(3);
    read_request.duration = TIMEOUT;
    let outcome = runtime()
        .block_on(run_read(&broker, read_request, Read::default()))
        .unwrap();
    assert_eq!(outcome.reason, StopReason::Count);
    assert_eq!(offsets(&outcome), vec![(0, 2), (1, 2), (2, 2)]);
    assert!(outcome.scanned >= 3);
}

#[test]
fn given_no_record_matches_when_the_duration_runs_out_then_the_read_stops_on_timeout_empty() {
    let broker = seeded();
    let mut read_request = request(StartAt::Earliest);
    read_request.filter.key = Some("nobody".to_owned());
    read_request.stop.max_records = Some(1);
    let outcome = runtime()
        .block_on(run_read(&broker, read_request, Read::default()))
        .unwrap();
    assert_eq!(outcome.reason, StopReason::Timeout);
    assert_eq!(outcome.matched, 0);
    assert_eq!(outcome.scanned, 9);
}

#[test]
fn given_an_idle_limit_when_the_topic_goes_quiet_then_the_read_stops_on_idle() {
    let broker = seeded();
    let mut read_request = request(StartAt::Earliest);
    read_request.stop.idle = Some(Duration::from_millis(300));
    read_request.duration = TIMEOUT;
    let outcome = runtime()
        .block_on(run_read(&broker, read_request, Read::default()))
        .unwrap();
    assert_eq!(outcome.reason, StopReason::Idle);
    assert_eq!(outcome.matched, 9);
}

#[test]
fn given_an_unknown_topic_when_read_then_it_fails_as_a_transport_error() {
    let broker = seeded();
    let mut read_request = request(StartAt::Earliest);
    read_request.topics[0].name = "missing".to_owned();
    let error = runtime()
        .block_on(run_read(&broker, read_request, Read::default()))
        .unwrap_err();
    assert_eq!(error.exit_code, Exit::Transport);
    assert!(
        error.message.contains("\"missing\" does not exist"),
        "{}",
        error.message
    );
}

#[test]
fn given_a_partition_the_topic_lacks_when_read_then_it_fails_naming_the_range() {
    let broker = seeded();
    let mut read_request = request(StartAt::Earliest);
    read_request.topics[0].partitions = Some(vec![7]);
    let error = runtime()
        .block_on(run_read(&broker, read_request, Read::default()))
        .unwrap_err();
    assert!(
        error.message.contains("partition 7 does not exist"),
        "{}",
        error.message
    );
}

#[test]
fn given_a_small_fetch_gate_when_a_partition_floods_then_no_more_than_the_gate_is_ever_buffered() {
    let broker = broker();
    broker.append(
        TOPIC,
        0,
        (0..5_000).map(|index| record("k", &format!("v{index}"), BASE_TIME)),
    );
    let limits = ReadLimits {
        buffered_messages: 50,
        fetch_partition_bytes: 256,
        ..ReadLimits::default()
    };
    let mut read_request = request(StartAt::Earliest);
    read_request.stop.max_records = Some(5_000);
    read_request.duration = Duration::from_secs(30);
    let outcome = runtime()
        .block_on(run_read(
            &broker,
            read_request,
            Read {
                limits,
                ..Read::default()
            },
        ))
        .unwrap();
    assert_eq!(outcome.reason, StopReason::Count);
    assert_eq!(outcome.matched, 5_000);
    assert!(
        outcome.peak_buffered_messages <= 50,
        "{}",
        outcome.peak_buffered_messages
    );
}

#[test]
fn given_a_flood_of_records_when_read_with_the_default_limits_then_memory_stays_bounded_and_the_gap_is_counted()
 {
    let broker = broker();
    let total: u64 = 150_000;
    let value = "x".repeat(200);
    for partition in 0..PARTITIONS {
        broker.append(
            TOPIC,
            partition,
            (0..total / 3).map(|index| record(&format!("k{index}"), &value, BASE_TIME)),
        );
    }
    let mut read_request = request(StartAt::Earliest);
    read_request.stop.max_records = Some(total);
    read_request.duration = Duration::from_secs(120);
    let outcome = runtime()
        .block_on(run_read(&broker, read_request, Read::default()))
        .unwrap();
    assert_eq!(outcome.reason, StopReason::Count);
    assert_eq!(outcome.matched, total);
    assert!(outcome.ring.len() <= CONSUME_RING_MESSAGES);
    assert!(outcome.ring.bytes() <= CONSUME_RING_BYTES);
    assert!(outcome.ring.dropped() > 0);
    assert_eq!(outcome.ring.dropped() + outcome.ring.len() as u64, total);
    assert!(outcome.peak_buffered_messages <= KAFKA_BUFFERED_MESSAGES);
    assert!(outcome.peak_buffered_bytes <= KAFKA_BUFFERED_BYTES);
    let rows = outcome.ring.rows(10_000);
    assert_eq!(rows.messages.len(), 10_000);
    assert_eq!(rows.gap, total - 10_000);
}

#[test]
fn given_a_small_ring_when_more_records_are_kept_then_the_oldest_drop_out_as_a_gap() {
    let broker = seeded();
    let limits = ReadLimits {
        ring: RingLimits {
            messages: 4,
            bytes: usize::MAX,
        },
        ..ReadLimits::default()
    };
    let mut read_request = request(StartAt::Earliest);
    read_request.topics[0].partitions = Some(vec![0, 1]);
    read_request.stop.max_records = Some(6);
    read_request.duration = TIMEOUT;
    let outcome = runtime()
        .block_on(run_read(
            &broker,
            read_request,
            Read {
                limits,
                ..Read::default()
            },
        ))
        .unwrap();
    assert_eq!(outcome.ring.len(), 4);
    assert_eq!(outcome.ring.dropped(), 2);
    let seqs: Vec<u64> = outcome.ring.messages().map(|message| message.seq).collect();
    assert_eq!(seqs, vec![3, 4, 5, 6]);
}

#[derive(Default)]
struct Collect(Arc<Mutex<Vec<MessageBatch>>>);

impl ReadSink for Collect {
    fn messages(&mut self, batch: MessageBatch) {
        self.0.lock().unwrap().push(batch);
    }
}

#[test]
fn given_a_sink_when_many_records_are_kept_at_once_then_batches_stay_bounded_and_skips_are_counted()
{
    let broker = broker();
    broker.append(
        TOPIC,
        0,
        (0..2_000).map(|index| record("k", &format!("v{index}"), BASE_TIME)),
    );
    let batches = Arc::new(Mutex::new(Vec::new()));
    let mut sink = Collect(Arc::clone(&batches));
    let limits = ReadLimits {
        batch_messages: 100,
        batch_interval: Duration::from_secs(60),
        ..ReadLimits::default()
    };
    let mut read_request = request(StartAt::Earliest);
    read_request.stop.max_records = Some(2_000);
    read_request.duration = TIMEOUT;
    let outcome = runtime()
        .block_on(run_read(
            &broker,
            read_request,
            Read {
                limits,
                sink: Some(&mut sink),
                ..Read::default()
            },
        ))
        .unwrap();
    assert_eq!(outcome.matched, 2_000);
    let batches = batches.lock().unwrap();
    let sent: usize = batches.iter().map(|batch| batch.messages.len()).sum();
    let skipped: u64 = batches.iter().map(|batch| batch.skipped).sum();
    assert!(batches.iter().all(|batch| batch.messages.len() <= 100));
    assert_eq!(sent as u64 + skipped, 2_000);
    let last = batches.last().unwrap();
    assert_eq!(last.messages.last().map(|message| message.seq), Some(2_000));
    assert_eq!(last.matched, 2_000);
}

#[test]
fn given_a_value_longer_than_the_preview_when_read_then_memory_keeps_the_preview_and_the_spill_the_whole()
 {
    let broker = broker();
    let long = "y".repeat(RECORD_PREVIEW_CHARS * 5);
    broker.append(TOPIC, 0, [record("big", &long, BASE_TIME)]);
    let base = tempfile::tempdir().unwrap();
    let dir = SpillDir::for_process(base.path());
    let spill = dir.open(SpillLimits::default()).unwrap();
    let mut read_request = request(StartAt::Earliest);
    read_request.stop.max_records = Some(1);
    read_request.duration = TIMEOUT;
    let outcome = runtime()
        .block_on(run_read(
            &broker,
            read_request,
            Read {
                decoder: Decoder::new(Format::Text, Format::Text),
                spill: Some(spill),
                ..Read::default()
            },
        ))
        .unwrap();
    let message = outcome.ring.messages().next().unwrap();
    let preview = message.value.as_ref().unwrap();
    assert!(preview.truncated);
    assert_eq!(preview.text.len(), RECORD_PREVIEW_CHARS);
    assert!(message.spilled.is_some());
    assert_eq!(outcome.message_json(message)["value"], json!(long));
    assert_eq!(outcome.message_json(message).get("truncated"), None);
}

#[test]
fn given_avro_values_when_read_then_the_registry_schema_by_id_decodes_them() {
    let schema = r#"{"type":"record","name":"Order","fields":[{"name":"id","type":"string"}]}"#;
    let registry =
        FakeRegistry::start(vec![("orders-value".to_owned(), 11, schema.to_owned())]).unwrap();
    let url = registry.url();
    let certs = TlsCertOptions::default();
    let client = Registry {
        url: &url,
        tls_certs: &certs,
        timeout_ms: 5_000,
    };
    let broker = broker();
    let framed = avro::frame(
        11,
        &avro::encode_datum(schema, &json!({"id": "o-7"})).unwrap(),
    );
    broker.append(
        TOPIC,
        0,
        [Appended {
            key: None,
            value: Some(framed),
            headers: Vec::new(),
            timestamp: BASE_TIME,
        }],
    );
    let mut read_request = request(StartAt::Earliest);
    read_request.stop.max_records = Some(1);
    read_request.filter.value_contains = Some("o-7".to_owned());
    read_request.duration = TIMEOUT;
    let outcome = runtime()
        .block_on(run_read(
            &broker,
            read_request,
            Read {
                decoder: Decoder::new(Format::Auto, Format::Avro),
                registry: Some(&client),
                ..Read::default()
            },
        ))
        .unwrap();
    let message = outcome.ring.messages().next().unwrap();
    assert_eq!(outcome.message_json(message)["value"], json!({"id": "o-7"}));
    assert_eq!(outcome.message_json(message)["key"], json!(null));
}
