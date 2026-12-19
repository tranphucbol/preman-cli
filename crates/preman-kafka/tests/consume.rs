//! Reading against the in-process fake broker (record 124): start positions, the filter, the
//! stop conditions, and the bounds on memory under a flood.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use preman_errors::Exit;
use preman_http::transport::AbortSignal;
use preman_kafka::consume::{
    KAFKA_BUFFERED_BYTES, KAFKA_BUFFERED_MESSAGES, KeptRead, MessageBatch, PartitionCount,
    READ_BODY_BYTES, READ_BODY_MESSAGES, ReadContext, ReadFilter, ReadLimits, ReadOutcome,
    ReadRequest, ReadSink, ReadTopic, StartAt, StopAfter, StopReason, read,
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
use tokio::sync::Semaphore;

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
    cancel: Option<&'a AbortSignal>,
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
            cancel: with.cancel,
            limits: with.limits,
        },
        request,
    )
    .await
}

fn offsets(outcome: &ReadOutcome) -> Vec<(i32, i64)> {
    let mut seen: Vec<(i32, i64)> = outcome
        .kept()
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
    let kept = outcome.kept();
    assert_eq!(kept.ring.len(), 9);
    let first = kept
        .ring
        .messages()
        .find(|message| message.partition == 1 && message.offset == 0)
        .unwrap();
    assert_eq!(
        kept.message_json(first),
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
    let kept = outcome.kept();
    assert!(kept.ring.len() <= CONSUME_RING_MESSAGES);
    assert!(kept.ring.bytes() <= CONSUME_RING_BYTES);
    assert!(kept.ring.dropped() > 0);
    assert_eq!(kept.ring.dropped() + kept.ring.len() as u64, total);
    assert!(outcome.peak_buffered_messages <= KAFKA_BUFFERED_MESSAGES);
    assert!(outcome.peak_buffered_bytes <= KAFKA_BUFFERED_BYTES);
    let rows = kept.ring.rows(10_000);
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
    let kept = outcome.kept();
    assert_eq!(kept.ring.len(), 4);
    assert_eq!(kept.ring.dropped(), 2);
    let seqs: Vec<u64> = kept.ring.messages().map(|message| message.seq).collect();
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

#[derive(Default)]
struct Opened {
    kept: Option<KeptRead>,
    opened: Vec<(String, i32)>,
    counts: Vec<PartitionCount>,
}

impl ReadSink for Opened {
    fn opened(&mut self, kept: &KeptRead, partitions: &[PartitionCount]) {
        self.kept = Some(kept.clone());
        self.opened = partitions
            .iter()
            .map(|count| (count.topic.to_string(), count.partition))
            .collect();
    }

    fn messages(&mut self, batch: MessageBatch) {
        self.counts.extend(batch.partitions);
    }
}

#[test]
fn given_a_sink_when_a_read_opens_then_it_shares_what_is_kept_and_counts_each_partition() {
    let broker = seeded();
    let mut sink = Opened::default();
    let mut read_request = request(StartAt::Earliest);
    read_request.filter.value_contains = Some("PAID".to_owned());
    read_request.duration = SHORT_READ;
    let outcome = runtime()
        .block_on(run_read(
            &broker,
            read_request,
            Read {
                sink: Some(&mut sink),
                ..Read::default()
            },
        ))
        .unwrap();
    assert_eq!(
        sink.opened,
        (0..PARTITIONS)
            .map(|partition| (TOPIC.to_owned(), partition))
            .collect::<Vec<_>>()
    );
    let shared = sink.kept.take().unwrap();
    assert_eq!(shared.lock().ring.len(), 3);
    for partition in 0..PARTITIONS {
        let last = sink
            .counts
            .iter()
            .rev()
            .find(|count| count.partition == partition)
            .unwrap();
        assert_eq!((last.scanned, last.matched), (3, 1));
    }
    let kept = outcome.kept();
    assert_eq!(kept.find(2).map(|message| message.seq), Some(2));
    assert!(kept.find(9).is_none());
    let (older, left) = kept.older(3, 1);
    assert_eq!(older.iter().map(|m| m.seq).collect::<Vec<_>>(), vec![2]);
    assert_eq!(left, 1);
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
    let kept = outcome.kept();
    let message = kept.ring.messages().next().unwrap();
    let preview = message.value.as_ref().unwrap();
    assert!(preview.truncated);
    assert_eq!(preview.text.len(), RECORD_PREVIEW_CHARS);
    assert!(message.spilled.is_some());
    assert_eq!(kept.message_json(message)["value"], json!(long));
    assert_eq!(kept.message_json(message).get("truncated"), None);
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
    let kept = outcome.kept();
    let message = kept.ring.messages().next().unwrap();
    assert_eq!(kept.message_json(message)["value"], json!({"id": "o-7"}));
    assert_eq!(kept.message_json(message)["key"], json!(null));
}

/// How far past its own time a read that must stop on time may end: scheduling, not a fetch wait.
const STOP_SLACK: Duration = Duration::from_secs(2);

#[test]
fn given_an_open_transaction_when_a_read_waits_on_it_then_the_record_its_commit_shows_comes_back() {
    let broker = Arc::new(broker());
    broker.append(TOPIC, 0, [record("before", "{\"id\": 0}", BASE_TIME)]);
    let pending = broker.append_in_transaction(TOPIC, 0, [record("txn", "{\"id\": 1}", BASE_TIME)]);
    assert_eq!(pending, 1);
    let writer = Arc::clone(&broker);
    // Committed once the reader has fetched past offset 0 and found nothing stable after it.
    let commit = std::thread::spawn(move || {
        while writer.fetches() < 3 {
            std::thread::sleep(Duration::from_millis(5));
        }
        writer.commit(TOPIC, 0)
    });
    let mut read_request = request(StartAt::Earliest);
    read_request.topics[0].partitions = Some(vec![0]);
    read_request.stop.max_records = Some(2);
    read_request.duration = TIMEOUT;
    let outcome = runtime()
        .block_on(run_read(&broker, read_request, Read::default()))
        .unwrap();
    assert_eq!(commit.join().unwrap(), 2);
    assert_eq!(outcome.reason, StopReason::Count);
    assert_eq!(offsets(&outcome), vec![(0, 0), (0, 1)]);
}

#[test]
fn given_a_commit_marker_last_when_read_then_the_read_moves_past_it_to_the_next_record() {
    let broker = Arc::new(broker());
    broker.append_in_transaction(TOPIC, 0, [record("txn", "{\"id\": 0}", BASE_TIME)]);
    assert_eq!(broker.commit(TOPIC, 0), 1);
    let writer = Arc::clone(&broker);
    let late = std::thread::spawn(move || {
        while writer.fetches() < 3 {
            std::thread::sleep(Duration::from_millis(5));
        }
        writer.append(TOPIC, 0, [record("late", "{\"id\": 2}", BASE_TIME)]);
    });
    let mut read_request = request(StartAt::Earliest);
    read_request.topics[0].partitions = Some(vec![0]);
    read_request.stop.max_records = Some(2);
    read_request.duration = TIMEOUT;
    let outcome = runtime()
        .block_on(run_read(&broker, read_request, Read::default()))
        .unwrap();
    late.join().unwrap();
    assert_eq!(outcome.reason, StopReason::Count);
    assert_eq!(offsets(&outcome), vec![(0, 0), (0, 2)]);
    assert_eq!(outcome.partitions[0].next_offset, 3);
}

#[test]
fn given_a_registry_that_never_answers_when_read_then_the_read_still_ends_on_its_duration() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    // Accepts and keeps every connection open without a byte back.
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in listener.incoming() {
            held.push(stream);
        }
    });
    let certs = TlsCertOptions::default();
    let client = Registry {
        url: &url,
        tls_certs: &certs,
        timeout_ms: 60_000,
    };
    let broker = broker();
    broker.append(
        TOPIC,
        0,
        [Appended {
            key: None,
            value: Some(avro::frame(11, b"\x06o-7")),
            headers: Vec::new(),
            timestamp: BASE_TIME,
        }],
    );
    let started = Instant::now();
    let outcome = runtime()
        .block_on(run_read(
            &broker,
            request(StartAt::Earliest),
            Read {
                decoder: Decoder::new(Format::Auto, Format::Avro),
                registry: Some(&client),
                ..Read::default()
            },
        ))
        .unwrap();
    assert_eq!(outcome.reason, StopReason::Timeout);
    assert!(
        started.elapsed() < SHORT_READ + STOP_SLACK,
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn given_a_registry_that_never_answers_when_the_read_is_cancelled_then_it_stops_at_once() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in listener.incoming() {
            held.push(stream);
        }
    });
    let certs = TlsCertOptions::default();
    let client = Registry {
        url: &url,
        tls_certs: &certs,
        timeout_ms: 60_000,
    };
    let broker = broker();
    broker.append(
        TOPIC,
        0,
        [Appended {
            key: None,
            value: Some(avro::frame(11, b"\x06o-7")),
            headers: Vec::new(),
            timestamp: BASE_TIME,
        }],
    );
    let signal = AbortSignal::new();
    let mut read_request = request(StartAt::Earliest);
    read_request.duration = Duration::from_secs(60);
    let started = Instant::now();
    let outcome = runtime().block_on(async {
        let (outcome, ()) = tokio::join!(
            run_read(
                &broker,
                read_request,
                Read {
                    decoder: Decoder::new(Format::Auto, Format::Avro),
                    registry: Some(&client),
                    cancel: Some(&signal),
                    ..Read::default()
                },
            ),
            async {
                tokio::time::sleep(Duration::from_millis(300)).await;
                signal.abort();
            }
        );
        outcome
    });
    assert_eq!(outcome.unwrap().reason, StopReason::Cancelled);
    assert!(started.elapsed() < STOP_SLACK, "{:?}", started.elapsed());
}

#[test]
fn given_a_read_running_when_it_is_cancelled_then_it_stops_cancelled_promptly() {
    let broker = seeded();
    let signal = AbortSignal::new();
    let mut read_request = request(StartAt::Earliest);
    read_request.duration = Duration::from_secs(60);
    let started = Instant::now();
    let outcome = runtime().block_on(async {
        let (outcome, ()) = tokio::join!(
            run_read(
                &broker,
                read_request,
                Read {
                    cancel: Some(&signal),
                    ..Read::default()
                },
            ),
            async {
                tokio::time::sleep(Duration::from_millis(300)).await;
                signal.abort();
            }
        );
        outcome
    });
    let outcome = outcome.unwrap();
    assert_eq!(outcome.reason, StopReason::Cancelled);
    assert_eq!(outcome.matched, 9);
    assert!(started.elapsed() < STOP_SLACK, "{:?}", started.elapsed());
}

static NO_READ_LEFT: Semaphore = Semaphore::const_new(1);
static ONE_READ_FREED: Semaphore = Semaphore::const_new(1);
static CANCELLED_WAITING: Semaphore = Semaphore::const_new(1);

#[test]
fn given_every_read_already_running_when_a_read_starts_then_it_waits_and_its_time_runs_out() {
    let broker = seeded();
    let _running = NO_READ_LEFT.try_acquire().unwrap();
    let started = Instant::now();
    let outcome = runtime()
        .block_on(run_read(
            &broker,
            request(StartAt::Earliest),
            Read {
                limits: ReadLimits {
                    reads: &NO_READ_LEFT,
                    ..ReadLimits::default()
                },
                ..Read::default()
            },
        ))
        .unwrap();
    assert_eq!(outcome.reason, StopReason::Timeout);
    assert_eq!(outcome.matched, 0);
    assert_eq!(broker.fetches(), 0);
    assert!(
        outcome
            .warnings
            .iter()
            .any(|warning| warning.contains("waited")),
        "{:?}",
        outcome.warnings
    );
    assert!(
        started.elapsed() < SHORT_READ + STOP_SLACK,
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn given_a_read_waiting_for_its_turn_when_one_ends_then_it_reads_in_the_time_left() {
    let broker = seeded();
    let running = ONE_READ_FREED.try_acquire().unwrap();
    let mut read_request = request(StartAt::Earliest);
    read_request.stop.max_records = Some(9);
    read_request.duration = TIMEOUT;
    let outcome = runtime().block_on(async {
        let (outcome, ()) = tokio::join!(
            run_read(
                &broker,
                read_request,
                Read {
                    limits: ReadLimits {
                        reads: &ONE_READ_FREED,
                        ..ReadLimits::default()
                    },
                    ..Read::default()
                },
            ),
            async {
                tokio::time::sleep(Duration::from_millis(200)).await;
                drop(running);
            }
        );
        outcome
    });
    let outcome = outcome.unwrap();
    assert_eq!(outcome.reason, StopReason::Count);
    assert_eq!(outcome.matched, 9);
}

#[test]
fn given_a_read_waiting_for_its_turn_when_it_is_cancelled_then_it_stops_cancelled() {
    let broker = seeded();
    let _running = CANCELLED_WAITING.try_acquire().unwrap();
    let signal = AbortSignal::new();
    let mut read_request = request(StartAt::Earliest);
    read_request.duration = Duration::from_secs(60);
    let started = Instant::now();
    let outcome = runtime().block_on(async {
        let (outcome, ()) = tokio::join!(
            run_read(
                &broker,
                read_request,
                Read {
                    limits: ReadLimits {
                        reads: &CANCELLED_WAITING,
                        ..ReadLimits::default()
                    },
                    cancel: Some(&signal),
                    ..Read::default()
                },
            ),
            async {
                tokio::time::sleep(Duration::from_millis(100)).await;
                signal.abort();
            }
        );
        outcome
    });
    let outcome = outcome.unwrap();
    assert_eq!(outcome.reason, StopReason::Cancelled);
    assert_eq!(outcome.matched, 0);
    assert!(started.elapsed() < STOP_SLACK, "{:?}", started.elapsed());
}

#[test]
fn given_an_idle_limit_shorter_than_a_fetch_when_a_record_comes_within_the_fetch_then_the_read_gets_it()
 {
    let broker = Arc::new(broker());
    let writer = Arc::clone(&broker);
    // Inside the first long poll: the read must still be fetching when the record lands.
    let late = std::thread::spawn(move || {
        while writer.fetches() == 0 {
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(50));
        writer.append(TOPIC, 0, [record("late", "{\"id\": 0}", BASE_TIME)]);
    });
    let mut read_request = request(StartAt::Latest);
    read_request.topics[0].partitions = Some(vec![0]);
    read_request.stop.idle = Some(Duration::from_millis(1));
    read_request.stop.max_records = Some(1);
    read_request.duration = TIMEOUT;
    let outcome = runtime()
        .block_on(run_read(&broker, read_request, Read::default()))
        .unwrap();
    late.join().unwrap();
    assert_eq!(outcome.reason, StopReason::Count);
    assert_eq!(offsets(&outcome), vec![(0, 0)]);
}

#[test]
fn given_a_broker_slower_than_the_idle_limit_to_take_the_first_fetch_when_a_record_comes_within_it_then_the_read_gets_it()
 {
    let broker = Arc::new(broker());
    // Longer than a fetch round: a quiet clock started with the read would run out while the
    // first fetch still waits at the broker.
    broker.delay_fetches(Duration::from_millis(400));
    let writer = Arc::clone(&broker);
    // Written while the broker still holds the first fetch, so the record is there when it is
    // taken and no thread's timing decides the outcome.
    let late = std::thread::spawn(move || {
        while writer.fetches_asked() == 0 {
            std::thread::sleep(Duration::from_millis(5));
        }
        writer.append(TOPIC, 0, [record("late", "{\"id\": 0}", BASE_TIME)]);
    });
    let mut read_request = request(StartAt::Latest);
    read_request.topics[0].partitions = Some(vec![0]);
    read_request.stop.idle = Some(Duration::from_millis(1));
    read_request.stop.max_records = Some(1);
    read_request.duration = TIMEOUT;
    let outcome = runtime()
        .block_on(run_read(&broker, read_request, Read::default()))
        .unwrap();
    late.join().unwrap();
    assert_eq!(outcome.reason, StopReason::Count);
    assert_eq!(offsets(&outcome), vec![(0, 0)]);
}

#[test]
fn given_retention_passed_the_start_when_read_then_it_reads_on_from_the_earliest_left_and_warns() {
    let broker = broker();
    broker.append(
        TOPIC,
        0,
        (0..5).map(|index| record(&format!("k{index}"), "{}", BASE_TIME)),
    );
    broker.expire_on_next_fetch(TOPIC, 0, 3);
    let mut read_request = request(StartAt::Earliest);
    read_request.topics[0].partitions = Some(vec![0]);
    read_request.stop.max_records = Some(2);
    read_request.duration = TIMEOUT;
    let outcome = runtime()
        .block_on(run_read(&broker, read_request, Read::default()))
        .unwrap();
    assert_eq!(outcome.reason, StopReason::Count);
    assert_eq!(offsets(&outcome), vec![(0, 3), (0, 4)]);
    assert!(
        outcome
            .warnings
            .iter()
            .any(|warning| warning.contains("no longer holds offsets 0 to 2; read on from 3")),
        "{:?}",
        outcome.warnings
    );
}

#[test]
fn given_a_partition_named_twice_when_read_then_it_is_read_once() {
    let broker = seeded();
    let mut read_request = request(StartAt::Earliest);
    read_request.topics = vec![
        ReadTopic {
            name: TOPIC.to_owned(),
            partitions: Some(vec![1, 1]),
            ..ReadTopic::default()
        },
        ReadTopic {
            name: TOPIC.to_owned(),
            partitions: Some(vec![1]),
            ..ReadTopic::default()
        },
    ];
    let outcome = runtime()
        .block_on(run_read(&broker, read_request, Read::default()))
        .unwrap();
    assert_eq!(outcome.partitions.len(), 1);
    assert_eq!(outcome.matched, 3);
    assert_eq!(offsets(&outcome), vec![(1, 0), (1, 1), (1, 2)]);
}

#[test]
fn given_a_partition_added_after_the_topic_was_listed_when_read_then_the_topic_is_listed_again() {
    let broker = seeded();
    let outcome = runtime().block_on(async {
        let client = connect(ConnectOptions {
            brokers: vec![broker.address()],
            tls: None,
            sasl: None,
            timeout: TIMEOUT,
        })
        .await
        .unwrap();
        let mut topics = Topics::default();
        assert_eq!(topics.partitions(&client, TOPIC).await.unwrap(), PARTITIONS);
        broker.set_partitions(TOPIC, PARTITIONS + 1);
        broker.append(TOPIC, PARTITIONS, [record("new", "{}", BASE_TIME)]);
        let mut read_request = request(StartAt::Earliest);
        read_request.topics[0].partitions = Some(vec![PARTITIONS]);
        read_request.stop.max_records = Some(1);
        read_request.duration = TIMEOUT;
        read(
            ReadContext {
                client: &client,
                brokers: "fake",
                topics: &mut topics,
                registry: None,
                decoder: Decoder::default(),
                spill: None,
                sink: None,
                cancel: None,
                limits: ReadLimits::default(),
            },
            read_request,
        )
        .await
    });
    let outcome = outcome.unwrap();
    assert_eq!(outcome.reason, StopReason::Count);
    assert_eq!(offsets(&outcome), vec![(PARTITIONS, 0)]);
}

#[test]
fn given_one_fetched_batch_bigger_than_the_gate_when_read_then_the_buffer_peaks_below_the_gate_plus_one_batch()
 {
    let broker = broker();
    let value = "z".repeat(100);
    for partition in 0..PARTITIONS {
        broker.append(
            TOPIC,
            partition,
            (0..1_000).map(|_| record("k", &value, BASE_TIME)),
        );
    }
    let gate_bytes = 2_000;
    let batch_bytes = 16_384;
    let limits = ReadLimits {
        buffered_bytes: gate_bytes,
        fetch_partition_bytes: batch_bytes,
        ..ReadLimits::default()
    };
    let mut read_request = request(StartAt::Earliest);
    read_request.stop.max_records = Some(3_000);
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
    assert_eq!(outcome.matched, 3_000);
    // A batch past the gate did enter, so the bound below is the one under test.
    assert!(
        outcome.peak_buffered_bytes > gate_bytes,
        "{}",
        outcome.peak_buffered_bytes
    );
    assert!(
        outcome.peak_buffered_bytes <= gate_bytes + batch_bytes,
        "{}",
        outcome.peak_buffered_bytes
    );
}

#[test]
fn given_a_record_bigger_than_the_read_keeps_on_disk_when_read_then_it_keeps_its_preview_and_warns_once()
 {
    let broker = broker();
    let long = "y".repeat(RECORD_PREVIEW_CHARS * 5);
    broker.append(
        TOPIC,
        0,
        [
            record("big", &long, BASE_TIME),
            record("big", &long, BASE_TIME),
        ],
    );
    let base = tempfile::tempdir().unwrap();
    let dir = SpillDir::for_process(base.path());
    let spill = dir
        .open(SpillLimits {
            read_bytes: (RECORD_PREVIEW_CHARS * 2) as u64,
            ..SpillLimits::default()
        })
        .unwrap();
    let mut read_request = request(StartAt::Earliest);
    read_request.stop.max_records = Some(2);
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
    {
        let kept = outcome.kept();
        assert!(
            kept.ring
                .messages()
                .all(|message| message.spilled.is_none())
        );
        let message = kept.ring.messages().next().unwrap();
        assert_eq!(kept.message_json(message)["truncated"], json!(true));
    }
    let warned: Vec<&String> = outcome
        .warnings
        .iter()
        .filter(|warning| warning.contains("bigger than"))
        .collect();
    assert_eq!(warned.len(), 1, "{:?}", outcome.warnings);
    assert!(warned[0].starts_with("2 record"), "{}", warned[0]);
}

#[test]
fn given_a_spilled_record_bigger_than_the_body_cap_when_the_body_is_built_then_it_holds_its_preview()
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
    let short = outcome.body(10, long.len() / 2);
    assert!(short.json.len() <= long.len() / 2, "{}", short.json.len());
    assert_eq!((short.messages, short.left_out), (1, 0));
    let records: serde_json::Value = serde_json::from_str(&short.json).unwrap();
    assert_eq!(records[0]["truncated"], json!(true));
    let whole = outcome.body(10, long.len() * 2);
    let records: serde_json::Value = serde_json::from_str(&whole.json).unwrap();
    assert_eq!(records[0]["value"], json!(long));
    assert_eq!(records[0].get("truncated"), None);
}

#[test]
fn given_kept_records_when_the_body_is_built_then_it_is_their_pretty_json_oldest_first() {
    let broker = broker();
    broker.append(
        TOPIC,
        0,
        (0..5).map(|index| {
            record(
                &format!("k{index}"),
                &format!("{{\"n\": {index}}}"),
                BASE_TIME,
            )
        }),
    );
    let mut read_request = request(StartAt::Earliest);
    read_request.stop.max_records = Some(5);
    read_request.duration = TIMEOUT;
    let outcome = runtime()
        .block_on(run_read(
            &broker,
            read_request,
            Read {
                decoder: Decoder::new(Format::Text, Format::Json),
                ..Read::default()
            },
        ))
        .unwrap();
    let all: Vec<serde_json::Value> = {
        let kept = outcome.kept();
        kept.ring
            .messages()
            .map(|message| kept.message_json(message))
            .collect()
    };
    let body = outcome.body(READ_BODY_MESSAGES, READ_BODY_BYTES);
    assert_eq!(body.json, serde_json::to_string_pretty(&all).unwrap());
    assert_eq!((body.messages, body.left_out), (5, 0));
    let newest = outcome.body(2, READ_BODY_BYTES);
    assert_eq!(
        newest.json,
        serde_json::to_string_pretty(&all[3..]).unwrap()
    );
    assert_eq!((newest.messages, newest.left_out), (2, 3));
    let empty = outcome.body(0, READ_BODY_BYTES);
    assert_eq!(
        (empty.json.as_str(), empty.messages, empty.left_out),
        ("[]", 0, 5)
    );
}

/// Each flood record is this big whole, so its preview is a fifth of it and the ring holds every
/// one while the whole records overflow the body.
const FLOOD_VALUE_BYTES: usize = RECORD_PREVIEW_CHARS * 5;
/// Enough of them to come to about one and a half times the body cap whole.
const FLOOD_RECORDS: usize = READ_BODY_BYTES * 3 / 2 / FLOOD_VALUE_BYTES;

#[test]
fn given_a_flood_bigger_than_the_body_cap_when_the_body_is_built_then_it_keeps_the_newest_that_fit()
{
    let broker = broker();
    let value = "z".repeat(FLOOD_VALUE_BYTES);
    broker.append(
        TOPIC,
        0,
        (0..FLOOD_RECORDS).map(|index| record(&format!("k{index}"), &value, BASE_TIME)),
    );
    let base = tempfile::tempdir().unwrap();
    let dir = SpillDir::for_process(base.path());
    let spill = dir
        .open(SpillLimits {
            min_free_bytes: 0,
            ..SpillLimits::default()
        })
        .unwrap();
    let mut read_request = request(StartAt::Earliest);
    read_request.stop.max_records = Some(FLOOD_RECORDS as u64);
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
    assert_eq!(outcome.kept().ring.len(), FLOOD_RECORDS);
    let body = outcome.body(READ_BODY_MESSAGES, READ_BODY_BYTES);
    assert!(body.json.len() <= READ_BODY_BYTES, "{}", body.json.len());
    assert!(body.left_out > 0);
    assert_eq!(body.messages as u64 + body.left_out, FLOOD_RECORDS as u64);
    let records: Vec<serde_json::Value> = serde_json::from_str(&body.json).unwrap();
    assert_eq!(records.len(), body.messages);
    let offsets: Vec<u64> = records
        .iter()
        .map(|record| record["offset"].as_u64().unwrap())
        .collect();
    let first = body.left_out;
    assert_eq!(
        offsets,
        (first..FLOOD_RECORDS as u64).collect::<Vec<_>>(),
        "the newest records, with no hole"
    );
    // Whole while a whole record fits the room left, then the oldest few as their previews.
    let previews = records
        .iter()
        .take_while(|record| record["truncated"] == json!(true))
        .count();
    assert!(
        previews < records.len() / 2,
        "{previews} of {}",
        records.len()
    );
    assert!(
        records[previews..]
            .iter()
            .all(|record| record["value"] == json!(value) && record.get("truncated").is_none())
    );
}
