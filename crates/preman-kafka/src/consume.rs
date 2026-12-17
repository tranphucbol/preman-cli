//! Reading topics without a consumer group (record 124): each partition is fetched from an offset
//! the read chose, nothing is ever committed, and memory is bounded at every layer. Fetchers wait
//! while the records they handed over are not yet taken; the filter and the stop condition run
//! here, before the ring; whole records go to the spill and only previews stay in memory.

use std::collections::{HashSet, VecDeque};
use std::future::Future;
use std::pin::{Pin, pin};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::Poll;
use std::time::Duration;

use preman_errors::{Exit, PremanError};
use preman_http::transport::AbortSignal;
use rskafka::chrono::{DateTime, Utc};
use rskafka::client::Client;
use rskafka::client::error::{Error as ClientError, ProtocolError};
use rskafka::client::partition::{OffsetAt, PartitionClient, UnknownTopicHandling};
use rskafka::record::RecordAndOffset;
use serde_json::{Value, json};
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore, mpsc};
use tokio::task::JoinSet;
use tokio::time::Instant;

use crate::client::timed_out;
use crate::decode::{AVRO_FORMAT, Decoder, JSON_FORMAT, PROTOBUF_FORMAT, Part};
use crate::registry::Registry;
use crate::ring::{Preview, ReadMessage, Ring, RingLimits};
use crate::spill::{RawRecord, Spill};
use crate::topics::Topics;

const MIB: usize = 1024 * 1024;
/// Fetchers wait while this many records are handed over and not yet taken.
pub const KAFKA_BUFFERED_MESSAGES: usize = 10_000;
/// Fetchers wait while this many bytes of records are handed over and not yet taken.
pub const KAFKA_BUFFERED_BYTES: usize = 8 * MIB;
/// The most one partition's fetch asks the broker for.
pub const KAFKA_FETCH_PARTITION_BYTES: usize = MIB;
/// The most every partition's fetches ask for at once: this over the partition limit is how
/// many fetches are in flight.
pub const KAFKA_FETCH_BYTES: usize = 4 * MIB;
/// How often kept records are handed to a [`ReadSink`]: two frames of a 60 Hz display.
pub const RECORD_BATCH_INTERVAL: Duration = Duration::from_millis(32);
/// The most records in one batch to a sink; past it the oldest wait no longer and are skipped.
pub const RECORD_BATCH_MESSAGES: usize = 500;
/// The most bytes of previews in one batch to a sink.
pub const RECORD_BATCH_BYTES: usize = MIB;
/// The most kept records in a read's response body, the one scripts (`pm.response.json()`,
/// `pm.response.messages`), reports, history and the window see: the newest, the older ones
/// counted as left out (record 124).
pub const READ_BODY_MESSAGES: usize = 10_000;
/// The most bytes of that body. It matches history's body cap, so the body a script saw is the
/// body history keeps.
pub const READ_BODY_BYTES: usize = 10 * MIB;
/// A body with no records, and the text around the records of one with some.
const EMPTY_BODY: &str = "[]";
const BODY_OPEN: &str = "[\n";
const BODY_CLOSE: &str = "\n]";
const BODY_FRAME_BYTES: usize = BODY_OPEN.len() + BODY_CLOSE.len();
/// `,\n` between two records of a body.
const BODY_SEPARATOR: &str = ",\n";
/// A record's lines inside the body's array, as `serde_json`'s pretty printer indents them.
const BODY_INDENT: &str = "  ";
/// The most reads that run at once in one engine process. One process serves one workspace
/// (record 068), so this is the per-workspace limit record 124 names; a read past it waits.
pub const CONSUME_READS_PER_WORKSPACE: usize = 32;
static READS: Semaphore = Semaphore::const_new(CONSUME_READS_PER_WORKSPACE);
/// How many partitions look up their offsets at once while a read opens.
const OPEN_PARTITIONS_AT_ONCE: usize = 16;
/// How long a fetch on a caught-up partition waits at the broker for a new record, when the read
/// has one partition.
const FETCH_WAIT_MS: i32 = 200;
/// The wait when a read has more than one partition. rskafka shares one connection per broker
/// and the broker answers one request on it at a time, so a quiet partition's long poll would
/// hold up a busy partition's fetch behind it.
const FETCH_WAIT_BUSY_MS: i32 = 20;
/// The least time between two fetches of a partition that answered with nothing, so a broker
/// that answers at once is not asked in a loop.
const EMPTY_FETCH_PAUSE: Duration = Duration::from_millis(20);
/// The fewest bytes a fetch asks the broker to wait for.
const FETCH_MIN_BYTES: i32 = 1;

/// Where every partition of a read starts, unless its topic names an offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartAt {
    Earliest,
    Latest,
    /// The first record at or after this time, epoch milliseconds; the end when none is.
    Timestamp(i64),
}

/// Epoch milliseconds as an ISO 8601 time in UTC, for messages; the number when it is no time.
pub fn time_label(ms: i64) -> String {
    use rskafka::chrono::{Datelike, Timelike};
    DateTime::<Utc>::from_timestamp_millis(ms).map_or_else(
        || ms.to_string(),
        |time| {
            format!(
                "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
                time.year(),
                time.month(),
                time.day(),
                time.hour(),
                time.minute(),
                time.second(),
                time.timestamp_subsec_millis()
            )
        },
    )
}

/// One topic of a read, as Postman's `topics` entry gives it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReadTopic {
    pub name: String,
    /// The partitions to read; every partition when `None`.
    pub partitions: Option<Vec<i32>>,
    /// Where each of its partitions starts, over the read's [`StartAt`].
    pub start_offset: Option<i64>,
    /// The last offset read on each of its partitions.
    pub end_offset: Option<i64>,
}

/// Which records a read keeps: every condition given must hold.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReadFilter {
    /// The key, read back as text, equals this.
    pub key: Option<String>,
    /// The value, read back as text, contains this.
    pub value_contains: Option<String>,
}

impl ReadFilter {
    fn keeps(&self, key: Option<&str>, value: Option<&str>) -> bool {
        let key_matches = self.key.as_deref().is_none_or(|wanted| key == Some(wanted));
        let value_matches = self
            .value_contains
            .as_deref()
            .is_none_or(|wanted| value.is_some_and(|value| value.contains(wanted)));
        key_matches && value_matches
    }
}

/// When a read stops, beside its duration.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StopAfter {
    /// Stop once this many records were kept; never when `None`.
    pub max_records: Option<u64>,
    /// Stop when no record arrived for this long.
    pub idle: Option<Duration>,
    /// A partition is done at its first record at or after this time, epoch milliseconds.
    pub end_timestamp: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct ReadRequest {
    pub topics: Vec<ReadTopic>,
    pub start: StartAt,
    pub filter: ReadFilter,
    pub stop: StopAfter,
    /// The longest the read runs once it started reading.
    pub duration: Duration,
    /// The longest finding the partitions and their offsets may take.
    pub connect_timeout: Duration,
}

/// Every bound a read keeps to; the defaults are the constants above (record 124).
#[derive(Debug, Clone, Copy)]
pub struct ReadLimits {
    pub buffered_messages: usize,
    pub buffered_bytes: usize,
    pub fetch_partition_bytes: usize,
    pub fetch_bytes: usize,
    pub ring: RingLimits,
    pub batch_messages: usize,
    pub batch_bytes: usize,
    pub batch_interval: Duration,
    /// The reads that may run at once, [`CONSUME_READS_PER_WORKSPACE`] shared by the whole
    /// process; a test hands its own.
    pub reads: &'static Semaphore,
}

impl Default for ReadLimits {
    fn default() -> Self {
        Self {
            buffered_messages: KAFKA_BUFFERED_MESSAGES,
            buffered_bytes: KAFKA_BUFFERED_BYTES,
            fetch_partition_bytes: KAFKA_FETCH_PARTITION_BYTES,
            fetch_bytes: KAFKA_FETCH_BYTES,
            ring: RingLimits::default(),
            batch_messages: RECORD_BATCH_MESSAGES,
            batch_bytes: RECORD_BATCH_BYTES,
            batch_interval: RECORD_BATCH_INTERVAL,
            reads: &READS,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    /// `max_records` were kept.
    Count,
    /// The read's duration ran out.
    Timeout,
    /// No record arrived for the idle time.
    Idle,
    /// Every partition reached its end offset or end time.
    End,
    Cancelled,
}

impl StopReason {
    pub fn name(self) -> &'static str {
        match self {
            Self::Count => "count",
            Self::Timeout => "timeout",
            Self::Idle => "idle",
            Self::End => "end",
            Self::Cancelled => "cancelled",
        }
    }
}

/// One partition, as the read left it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartitionRead {
    pub topic: String,
    pub partition: i32,
    pub start_offset: i64,
    /// The offset after the last record looked at.
    pub next_offset: i64,
    /// The broker's next offset when last asked.
    pub high_watermark: i64,
    pub scanned: u64,
    pub matched: u64,
}

/// One partition's counts so far, as a sink sees them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartitionCount {
    pub topic: Arc<str>,
    pub partition: i32,
    pub scanned: u64,
    pub matched: u64,
}

/// Kept records handed to a sink, at most every [`RECORD_BATCH_INTERVAL`].
#[derive(Debug, Clone, PartialEq)]
pub struct MessageBatch {
    pub messages: Vec<ReadMessage>,
    /// Kept records left out of this batch to keep it within its limits, oldest first.
    pub skipped: u64,
    /// Records kept so far.
    pub matched: u64,
    /// Records looked at so far.
    pub scanned: u64,
    /// The partitions whose counts moved since the last batch.
    pub partitions: Vec<PartitionCount>,
}

/// Reads records as they are kept: what the window draws a read from. Like `HttpStreamSink` for
/// a stream (decision 052).
pub trait ReadSink: Send {
    /// The partitions are open and reading starts; `kept` is what the read keeps, shared, so a
    /// window can page through it and read whole records back while the read runs.
    fn opened(&mut self, kept: &KeptRead, partitions: &[PartitionCount]) {
        let _ = (kept, partitions);
    }

    fn messages(&mut self, batch: MessageBatch);
}

/// What a read keeps: the ring of previews, the spill of whole records behind it, and the decoder
/// that reads the spill back.
#[derive(Debug)]
pub struct Kept {
    pub ring: Ring,
    pub spill: Option<Spill>,
    pub decoder: Decoder,
}

/// A read's response body (record 124).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadBody {
    /// A pretty JSON array of the records, oldest first: the text `serde_json::to_string_pretty`
    /// gives for them.
    pub json: String,
    /// How many records it holds.
    pub messages: usize,
    /// Kept records older than them: past either limit, or already dropped from the ring.
    pub left_out: u64,
}

impl Kept {
    /// The response body: the newest kept records that fit both `messages` and `bytes`, oldest
    /// first. Built newest first, one record at a time, so the ring is never copied whole. A
    /// truncated record comes whole from the spill when it fits the room left and as its preview
    /// with `truncated: true` when it does not, so the oldest records in a full body may be
    /// previews. The first record that fits in neither form ends the body, so what it holds is
    /// always the newest run of records with no hole in it.
    pub fn body(&self, messages: usize, bytes: usize) -> ReadBody {
        let rows = self.ring.rows(messages);
        let mut room = bytes.saturating_sub(BODY_FRAME_BYTES);
        let mut records: Vec<String> = Vec::new();
        for message in rows.messages.iter().rev() {
            let separator = if records.is_empty() {
                0
            } else {
                BODY_SEPARATOR.len()
            };
            let Some(record) = self.body_record(message, room.saturating_sub(separator)) else {
                break;
            };
            room = room.saturating_sub(separator + record.len());
            records.push(record);
        }
        let left_out = rows.gap + (rows.messages.len() - records.len()) as u64;
        let json = if records.is_empty() {
            EMPTY_BODY.to_owned()
        } else {
            let size = BODY_FRAME_BYTES
                + records.iter().map(String::len).sum::<usize>()
                + BODY_SEPARATOR.len() * (records.len() - 1);
            let mut json = String::with_capacity(size);
            json.push_str(BODY_OPEN);
            for (index, record) in records.iter().rev().enumerate() {
                if index > 0 {
                    json.push_str(BODY_SEPARATOR);
                }
                json.push_str(record);
            }
            json.push_str(BODY_CLOSE);
            json
        };
        ReadBody {
            json,
            messages: records.len(),
            left_out,
        }
    }

    /// One record's text in the body, when it fits `room`: whole first, then as its preview.
    fn body_record(&self, message: &ReadMessage, room: usize) -> Option<String> {
        let mut budget = room;
        let first = body_text(&self.message_json_within(message, &mut budget));
        if first.len() <= room {
            return Some(first);
        }
        // The record came whole from the spill and its decoded text outgrew the room; a record
        // that came as its preview has no smaller form.
        if budget == room {
            return None;
        }
        let mut spent = 0;
        let preview = body_text(&self.message_json_within(message, &mut spent));
        (preview.len() <= room).then_some(preview)
    }

    /// One kept record as scripts and reports see it: whole when it is still in memory or on
    /// disk, its preview with `truncated: true` when it is not.
    pub fn message_json(&self, message: &ReadMessage) -> Value {
        let mut budget = usize::MAX;
        self.message_json_within(message, &mut budget)
    }

    /// The kept record with this `seq`, while the ring still holds it.
    pub fn find(&self, seq: u64) -> Option<&ReadMessage> {
        self.ring
            .get(self.ring.before(seq))
            .filter(|message| message.seq == seq)
    }

    /// Up to `limit` kept records older than `before`, newest first, and how many older ones the
    /// ring still holds after them.
    pub fn older(&self, before: u64, limit: usize) -> (Vec<&ReadMessage>, usize) {
        let older = self.ring.before(before);
        let skip = older.saturating_sub(limit);
        let page: Vec<&ReadMessage> = (skip..older)
            .rev()
            .filter_map(|index| self.ring.get(index))
            .collect();
        let left = older - page.len();
        (page, left)
    }

    fn message_json_within(&self, message: &ReadMessage, budget: &mut usize) -> Value {
        let whole = message
            .truncated()
            .then(|| {
                let spill = self.spill.as_ref()?;
                let at = message.spilled?;
                // Checked before reading, so a spent budget costs no disk read.
                let left = budget.checked_sub(usize::try_from(at.bytes()).unwrap_or(usize::MAX))?;
                let raw = spill.read(at).ok().flatten()?;
                *budget = left;
                Some(raw)
            })
            .flatten();
        let (key, value, headers, truncated) = match whole {
            Some(raw) => (
                raw.key
                    .map(|key| self.decoder.decode(Part::Key, &key).value),
                raw.value
                    .map(|value| self.decoder.decode(Part::Value, &value).value),
                raw.headers
                    .into_iter()
                    .map(|(name, value)| (name, String::from_utf8_lossy(&value).into_owned()))
                    .collect(),
                false,
            ),
            None => (
                message.key.as_ref().map(preview_value),
                message.value.as_ref().map(preview_value),
                message
                    .headers
                    .iter()
                    .map(|(name, value)| (name.clone(), value.text.clone()))
                    .collect::<Vec<_>>(),
                message.truncated(),
            ),
        };
        let mut out = json!({
            "topic": &*message.topic,
            "partition": message.partition,
            "offset": message.offset,
            "timestamp": message.timestamp_ms,
            "key": key,
            "value": value,
            "headers": headers
                .into_iter()
                .map(|(key, value)| json!({ "key": key, "value": value }))
                .collect::<Vec<_>>(),
        });
        if truncated && let Some(object) = out.as_object_mut() {
            object.insert("truncated".to_owned(), Value::Bool(true));
        }
        out
    }
}

/// A record as an element of the body's pretty array: its pretty text, each line indented once.
/// JSON text holds no raw newline inside a string, so splitting on one splits only lines.
fn body_text(record: &Value) -> String {
    let pretty = serde_json::to_string_pretty(record).unwrap_or_default();
    let lines = pretty.bytes().filter(|byte| *byte == b'\n').count() + 1;
    let mut out = String::with_capacity(pretty.len() + BODY_INDENT.len() * lines);
    for (index, line) in pretty.split('\n').enumerate() {
        if index > 0 {
            out.push('\n');
        }
        out.push_str(BODY_INDENT);
        out.push_str(line);
    }
    out
}

/// [`Kept`], shared between the read that fills it and whoever pages through it meanwhile.
#[derive(Debug, Clone)]
pub struct KeptRead(Arc<Mutex<Kept>>);

impl KeptRead {
    pub fn new(kept: Kept) -> Self {
        Self(Arc::new(Mutex::new(kept)))
    }

    /// A poisoned lock still holds whole records: a panic elsewhere does not lose the read.
    pub fn lock(&self) -> MutexGuard<'_, Kept> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether anything besides this handle holds the read, such as the reader still filling it.
    pub fn shared(&self) -> bool {
        Arc::strong_count(&self.0) > 1
    }
}

/// What a read needs beside the request.
pub struct ReadContext<'a, 's> {
    pub client: &'a Client,
    /// The bootstrap servers as one label, for messages.
    pub brokers: &'a str,
    pub topics: &'a mut Topics,
    /// For Avro: the schemas the records' ids name.
    pub registry: Option<&'a Registry<'a>>,
    pub decoder: Decoder,
    pub spill: Option<Spill>,
    pub sink: Option<&'a mut (dyn ReadSink + 's)>,
    pub cancel: Option<&'a AbortSignal>,
    pub limits: ReadLimits,
}

/// A finished read.
#[derive(Debug)]
pub struct ReadOutcome {
    pub kept: KeptRead,
    pub reason: StopReason,
    pub scanned: u64,
    pub matched: u64,
    pub partitions: Vec<PartitionRead>,
    pub warnings: Vec<String>,
    /// The most records and bytes fetched and not yet taken at any moment: the fetch gate's
    /// proof.
    pub peak_buffered_messages: usize,
    pub peak_buffered_bytes: usize,
}

impl ReadOutcome {
    /// What the read kept; see [`Kept`].
    pub fn kept(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock()
    }

    /// [`Kept::body`].
    pub fn body(&self, messages: usize, bytes: usize) -> ReadBody {
        self.kept.lock().body(messages, bytes)
    }
}

/// A preview's value: structured formats parse back from their text, the rest stay text.
fn preview_value(preview: &Preview) -> Value {
    let structured = matches!(preview.format, JSON_FORMAT | PROTOBUF_FORMAT | AVRO_FORMAT);
    if structured
        && !preview.truncated
        && let Ok(value) = serde_json::from_str(&preview.text)
    {
        return value;
    }
    Value::String(preview.text.clone())
}

/// Reads until a stop condition holds, the duration runs out, or `cancel` fires.
pub async fn read(
    context: ReadContext<'_, '_>,
    request: ReadRequest,
) -> Result<ReadOutcome, PremanError> {
    let ReadContext {
        client,
        brokers,
        topics,
        registry,
        decoder,
        spill,
        sink,
        cancel,
        limits,
    } = context;
    let mut warnings = Vec::new();
    let waiting = Instant::now();
    // Held until the read ends. The wait for it is part of the read's time.
    let permit = tokio::select! {
        biased;
        () = cancelled(cancel) => Err(StopReason::Cancelled),
        () = tokio::time::sleep(request.duration) => Err(StopReason::Timeout),
        permit = limits.reads.acquire() => Ok(permit.ok()),
    };
    // The waiting and the opening both count against the read's duration, so a read never runs
    // longer than it was given.
    let ends = waiting + request.duration;
    let (partitions, stopped) = match permit {
        Err(reason) => {
            if reason == StopReason::Timeout {
                warnings.push(
                    "the read waited for one of the reads already running in this workspace, and its time ran out"
                        .to_owned(),
                );
            }
            (Vec::new(), Some(reason))
        }
        Ok(_) => {
            let opening = tokio::time::timeout(
                request.connect_timeout,
                open_partitions(client, topics, &request),
            );
            tokio::select! {
                () = cancelled(cancel) => (Vec::new(), Some(StopReason::Cancelled)),
                opened = opening => match opened {
                    Ok(result) => {
                        let (opened, opening_warnings) = result?;
                        warnings.extend(opening_warnings);
                        (opened, None)
                    }
                    Err(_) => return Err(timed_out(brokers, request.connect_timeout)),
                },
            }
        }
    };
    let gauge = Arc::new(Gauge::default());
    let kept = KeptRead::new(Kept {
        ring: Ring::new(limits.ring),
        spill,
        decoder: decoder.clone(),
    });
    let mut reader = Reader {
        kept: kept.clone(),
        decoder,
        registry,
        sink,
        filter: request.filter,
        stop: request.stop,
        limits,
        partitions: partitions
            .iter()
            .map(|opened| PartitionState {
                read: PartitionRead {
                    topic: opened.topic.clone(),
                    partition: opened.partition,
                    start_offset: opened.start,
                    next_offset: opened.start,
                    high_watermark: opened.start,
                    scanned: 0,
                    matched: 0,
                },
                topic: Arc::from(opened.topic.as_str()),
                done: false,
            })
            .collect(),
        moved: vec![false; partitions.len()],
        scanned: 0,
        flushed_scanned: 0,
        matched: 0,
        pending: VecDeque::new(),
        pending_bytes: 0,
        skipped: 0,
        warnings,
        failed_schemas: HashSet::new(),
        gauge: Arc::clone(&gauge),
        cancel,
        deadline: ends,
    };
    if let Some(sink) = reader.sink.as_mut() {
        let counts: Vec<PartitionCount> = reader
            .partitions
            .iter()
            .map(PartitionState::count)
            .collect();
        sink.opened(&kept, &counts);
    }
    let reason = match stopped {
        Some(reason) => reason,
        None => {
            reader
                .run(partitions, ends.saturating_duration_since(Instant::now()))
                .await?
        }
    };
    reader.flush();
    let spill_warnings: Vec<String> = kept
        .lock()
        .spill
        .as_ref()
        .map(|spill| {
            spill
                .stopped()
                .map(|stopped| stopped.message())
                .into_iter()
                .chain(spill.oversized_message())
                .collect()
        })
        .unwrap_or_default();
    reader.warnings.extend(spill_warnings);
    Ok(ReadOutcome {
        kept,
        reason,
        scanned: reader.scanned,
        matched: reader.matched,
        partitions: reader
            .partitions
            .into_iter()
            .map(|state| state.read)
            .collect(),
        warnings: reader.warnings,
        peak_buffered_messages: gauge.peak_messages.load(Ordering::Relaxed),
        peak_buffered_bytes: gauge.peak_bytes.load(Ordering::Relaxed),
    })
}

async fn cancelled(cancel: Option<&AbortSignal>) {
    match cancel {
        Some(signal) => signal.cancelled().await,
        None => std::future::pending().await,
    }
}

struct Opened {
    topic: String,
    partition: i32,
    client: Arc<PartitionClient>,
    start: i64,
    end: Option<i64>,
}

/// Every partition the request names, in its order, each once. The offsets are looked up for
/// several partitions at once; errors still come in the order the request names them, so the
/// first is the one a partition-by-partition open would have hit.
async fn open_partitions(
    client: &Client,
    topics: &mut Topics,
    request: &ReadRequest,
) -> Result<(Vec<Opened>, Vec<String>), PremanError> {
    let mut wanted = Vec::new();
    let mut seen = HashSet::new();
    let mut invalid = None;
    'topics: for topic in &request.topics {
        let listed = match topics.partitions(client, &topic.name).await {
            Ok(count) => count,
            Err(error) => {
                invalid = Some(error);
                break;
            }
        };
        let partitions: Vec<i32> = match &topic.partitions {
            Some(listed) => listed.clone(),
            None => (0..listed).collect(),
        };
        for partition in partitions {
            let count = match topics
                .partitions_covering(client, &topic.name, partition)
                .await
            {
                Ok(count) => count,
                Err(error) => {
                    invalid = Some(error);
                    break 'topics;
                }
            };
            if partition < 0 || partition >= count {
                invalid = Some(missing_partition(&topic.name, partition, count));
                break 'topics;
            }
            // A partition named twice, or a topic listed twice, is read once.
            if seen.insert((topic.name.as_str(), partition)) {
                wanted.push((topic, partition));
            }
        }
    }
    let opening = wanted
        .into_iter()
        .map(|(topic, partition)| open_partition(client, topic, partition, request.start))
        .collect();
    let mut opened = Vec::new();
    let mut warnings = Vec::new();
    for result in in_order(opening, OPEN_PARTITIONS_AT_ONCE).await {
        let (partition, partition_warnings) = result?;
        opened.push(partition);
        warnings.extend(partition_warnings);
    }
    match invalid {
        Some(error) => Err(error),
        None => Ok((opened, warnings)),
    }
}

fn missing_partition(topic: &str, partition: i32, count: i32) -> PremanError {
    let range = match count {
        1 => " (0)".to_owned(),
        count if count > 1 => format!(" (0-{})", count - 1),
        _ => String::new(),
    };
    PremanError::new(format!(
        "partition {partition} does not exist: topic \"{topic}\" has {count} partition{}{range}",
        if count == 1 { "" } else { "s" },
    ))
    .with_exit_code(Exit::Transport)
}

async fn open_partition(
    client: &Client,
    topic: &ReadTopic,
    partition: i32,
    start: StartAt,
) -> Result<(Opened, Vec<String>), PremanError> {
    let partition_client = client
        .partition_client(&topic.name, partition, UnknownTopicHandling::Error)
        .await
        .map_err(|error| read_error(&topic.name, partition, &error.to_string()))?;
    let mut warnings = Vec::new();
    let start = start_offset(&partition_client, topic, partition, start, &mut warnings).await?;
    Ok((
        Opened {
            topic: topic.name.clone(),
            partition,
            client: Arc::new(partition_client),
            start,
            end: topic.end_offset,
        },
        warnings,
    ))
}

/// Runs `jobs`, at most `at_once` at a time, and gives their outputs in the jobs' order.
async fn in_order<F: Future>(jobs: Vec<F>, at_once: usize) -> Vec<F::Output> {
    let permits = Semaphore::new(at_once.max(1));
    let permits = &permits;
    let mut running: Vec<(Pin<Box<_>>, Option<F::Output>)> = jobs
        .into_iter()
        .map(|job| {
            let gated = async move {
                // The semaphore is fair, so jobs start in their order.
                let _permit = permits.acquire().await;
                job.await
            };
            (Box::pin(gated), None)
        })
        .collect();
    std::future::poll_fn(|context| {
        let mut pending = false;
        for (job, output) in &mut running {
            if output.is_none() {
                match job.as_mut().poll(context) {
                    Poll::Ready(value) => *output = Some(value),
                    Poll::Pending => pending = true,
                }
            }
        }
        if pending {
            Poll::Pending
        } else {
            Poll::Ready(())
        }
    })
    .await;
    running
        .into_iter()
        .filter_map(|(_, output)| output)
        .collect()
}

async fn start_offset(
    client: &PartitionClient,
    topic: &ReadTopic,
    partition: i32,
    start: StartAt,
    warnings: &mut Vec<String>,
) -> Result<i64, PremanError> {
    let offset_at = |at: OffsetAt| async move {
        client
            .get_offset(at)
            .await
            .map_err(|error| read_error(&topic.name, partition, &error.to_string()))
    };
    if let Some(wanted) = topic.start_offset {
        let earliest = offset_at(OffsetAt::Earliest).await?;
        let latest = offset_at(OffsetAt::Latest).await?;
        let clamped = wanted.clamp(earliest, latest.max(earliest));
        if clamped != wanted {
            warnings.push(format!(
                "\"{}\" partition {partition} holds offsets {earliest} to {latest}; reading from {clamped}, not {wanted}",
                topic.name
            ));
        }
        return Ok(clamped);
    }
    match start {
        StartAt::Earliest => offset_at(OffsetAt::Earliest).await,
        StartAt::Latest => offset_at(OffsetAt::Latest).await,
        StartAt::Timestamp(ms) => {
            let at = DateTime::<Utc>::from_timestamp_millis(ms)
                .ok_or_else(|| PremanError::new(format!("timestamp {ms} is out of range")))?;
            let found = offset_at(OffsetAt::Timestamp(at)).await?;
            if found < 0 {
                offset_at(OffsetAt::Latest).await
            } else {
                Ok(found)
            }
        }
    }
}

fn read_error(topic: &str, partition: i32, cause: &str) -> PremanError {
    PremanError::new(format!(
        "could not read \"{topic}\" partition {partition} from Kafka"
    ))
    .with_details([cause.to_owned()])
    .with_exit_code(Exit::Transport)
}

/// What a fetcher hands over.
enum Fetched {
    Records {
        index: usize,
        records: Vec<RecordAndOffset>,
        high_watermark: i64,
        _held: Held,
    },
    /// The partition passed its end offset.
    Done {
        index: usize,
    },
    /// The offset left the partition's range, as retention deletes old records, and the read
    /// went on from the nearest offset there is.
    Moved {
        index: usize,
        from: i64,
        to: i64,
    },
    Failed {
        index: usize,
        cause: String,
    },
}

/// What is past the gate and not yet taken, and the most there ever was.
#[derive(Default)]
struct Gauge {
    messages: AtomicUsize,
    bytes: AtomicUsize,
    peak_messages: AtomicUsize,
    peak_bytes: AtomicUsize,
}

impl Gauge {
    fn add(&self, count: usize, bytes: usize) {
        let messages = self.messages.fetch_add(count, Ordering::Relaxed) + count;
        let total = self.bytes.fetch_add(bytes, Ordering::Relaxed) + bytes;
        self.peak_messages.fetch_max(messages, Ordering::Relaxed);
        self.peak_bytes.fetch_max(total, Ordering::Relaxed);
    }

    fn remove(&self, count: usize, bytes: usize) {
        self.messages.fetch_sub(count, Ordering::Relaxed);
        self.bytes.fetch_sub(bytes, Ordering::Relaxed);
    }
}

/// The fetch gate's permits for one handed-over batch; dropped once it is taken.
struct Held {
    _messages: OwnedSemaphorePermit,
    _bytes: OwnedSemaphorePermit,
    gauge: Arc<Gauge>,
    count: usize,
    bytes: usize,
}

impl Drop for Held {
    fn drop(&mut self) {
        self.gauge.remove(self.count, self.bytes);
    }
}

struct Gate {
    messages: Arc<Semaphore>,
    bytes: Arc<Semaphore>,
    message_limit: usize,
    byte_limit: usize,
    gauge: Arc<Gauge>,
}

impl Gate {
    fn new(limits: &ReadLimits, gauge: Arc<Gauge>) -> Self {
        Self {
            messages: Arc::new(Semaphore::new(limits.buffered_messages)),
            bytes: Arc::new(Semaphore::new(limits.buffered_bytes)),
            message_limit: limits.buffered_messages,
            byte_limit: limits.buffered_bytes,
            gauge,
        }
    }

    fn share(&self) -> Self {
        Self {
            messages: Arc::clone(&self.messages),
            bytes: Arc::clone(&self.bytes),
            message_limit: self.message_limit,
            byte_limit: self.byte_limit,
            gauge: Arc::clone(&self.gauge),
        }
    }

    /// Waits until a batch of this size fits. A batch bigger than the whole gate waits for it to
    /// be empty and then fills it alone, so what is buffered never passes the limit, or one
    /// batch when a single batch is bigger than the limit: the bound is the limit plus one batch.
    async fn enter(&self, count: usize, bytes: usize) -> Option<Held> {
        let message_permits = u32::try_from(count.clamp(1, self.message_limit)).unwrap_or(u32::MAX);
        let byte_permits = u32::try_from(bytes.clamp(1, self.byte_limit)).unwrap_or(u32::MAX);
        let messages = Arc::clone(&self.messages)
            .acquire_many_owned(message_permits)
            .await
            .ok()?;
        let byte_permit = Arc::clone(&self.bytes)
            .acquire_many_owned(byte_permits)
            .await
            .ok()?;
        self.gauge.add(count, bytes);
        Some(Held {
            _messages: messages,
            _bytes: byte_permit,
            gauge: Arc::clone(&self.gauge),
            count,
            bytes,
        })
    }
}

struct Fetcher {
    index: usize,
    client: Arc<PartitionClient>,
    offset: i64,
    end: Option<i64>,
    slots: Arc<Semaphore>,
    gate: Gate,
    max_bytes: i32,
    wait_ms: i32,
    out: mpsc::UnboundedSender<Fetched>,
    /// Told once, when the broker first answers this partition's fetch.
    answered: Arc<Notify>,
}

impl Fetcher {
    async fn run(mut self) {
        let mut told = false;
        loop {
            if self.end.is_some_and(|end| self.offset > end) {
                let _ = self.out.send(Fetched::Done { index: self.index });
                return;
            }
            let Ok(slot) = Arc::clone(&self.slots).acquire_owned().await else {
                return;
            };
            let asked = Instant::now();
            let fetched = self
                .client
                .fetch_records(
                    self.offset,
                    FETCH_MIN_BYTES..self.max_bytes.saturating_add(1),
                    self.wait_ms,
                )
                .await;
            if !told {
                told = true;
                self.answered.notify_one();
            }
            let (mut records, high_watermark) = match fetched {
                Ok(fetched) => fetched,
                Err(error) => {
                    drop(slot);
                    if let Some(to) = self.offset_in_range(&error).await {
                        let moved = self.out.send(Fetched::Moved {
                            index: self.index,
                            from: self.offset,
                            to,
                        });
                        self.offset = to;
                        if moved.is_err() {
                            return;
                        }
                        continue;
                    }
                    let _ = self.out.send(Fetched::Failed {
                        index: self.index,
                        cause: error.to_string(),
                    });
                    return;
                }
            };
            let from = self.offset;
            let furthest = records.iter().map(|record| record.offset).max();
            records.retain(|record| {
                record.offset >= from && self.end.is_none_or(|end| record.offset <= end)
            });
            let Some(last) = records.last().map(|record| record.offset) else {
                drop(slot);
                if let Some(furthest) = furthest.filter(|furthest| *furthest >= from) {
                    // Every record was past the end offset.
                    self.offset = furthest + 1;
                } else if high_watermark > from && self.below_stable_offset(from).await {
                    // Committed records lie ahead, yet none came back for this offset: a
                    // transaction marker, which the client drops, or a gap compaction left.
                    self.offset = from + 1;
                } else if let Some(pause) = EMPTY_FETCH_PAUSE.checked_sub(asked.elapsed()) {
                    // Caught up, or at a transaction still open: the high watermark counts its
                    // records, a read-committed fetch returns none of them until the commit, and
                    // the commit makes them visible at this very offset, so it is asked again.
                    tokio::time::sleep(pause).await;
                }
                continue;
            };
            let bytes = records.iter().map(|record| raw_size(&record.record)).sum();
            // The slot is held until the gate lets the batch in, so a full gate stops fetching
            // rather than piling fetched batches up in the fetchers.
            let Some(held) = self.gate.enter(records.len(), bytes).await else {
                return;
            };
            drop(slot);
            self.offset = last + 1;
            let handed = self.out.send(Fetched::Records {
                index: self.index,
                records,
                high_watermark,
                _held: held,
            });
            if handed.is_err() {
                return;
            }
        }
    }
}

impl Fetcher {
    /// Whether `offset` is below the partition's last stable offset. rskafka lists offsets
    /// read-committed, so its latest offset is that one, not the high watermark.
    async fn below_stable_offset(&self, offset: i64) -> bool {
        self.client
            .get_offset(OffsetAt::Latest)
            .await
            .is_ok_and(|stable| stable > offset)
    }

    /// After an out-of-range answer, the nearest offset the partition still holds: its earliest
    /// when retention passed the read, its latest when the read is past the end.
    async fn offset_in_range(&self, error: &ClientError) -> Option<i64> {
        let ClientError::ServerError {
            protocol_error: ProtocolError::OffsetOutOfRange,
            ..
        } = error
        else {
            return None;
        };
        let earliest = self.client.get_offset(OffsetAt::Earliest).await.ok()?;
        let to = if self.offset < earliest {
            earliest
        } else {
            self.client.get_offset(OffsetAt::Latest).await.ok()?
        };
        (to != self.offset).then_some(to)
    }
}

fn raw_size(record: &rskafka::record::Record) -> usize {
    record.key.as_ref().map_or(0, Vec::len)
        + record.value.as_ref().map_or(0, Vec::len)
        + record
            .headers
            .iter()
            .map(|(name, value)| name.len() + value.len())
            .sum::<usize>()
}

struct PartitionState {
    read: PartitionRead,
    topic: Arc<str>,
    done: bool,
}

impl PartitionState {
    fn count(&self) -> PartitionCount {
        PartitionCount {
            topic: Arc::clone(&self.topic),
            partition: self.read.partition,
            scanned: self.read.scanned,
            matched: self.read.matched,
        }
    }
}

struct Reader<'a, 's> {
    kept: KeptRead,
    /// The read's own copy, so decoding a record does not wait on a window paging through
    /// [`Kept`]; schemas it loads go to both.
    decoder: Decoder,
    registry: Option<&'a Registry<'a>>,
    sink: Option<&'a mut (dyn ReadSink + 's)>,
    filter: ReadFilter,
    stop: StopAfter,
    limits: ReadLimits,
    partitions: Vec<PartitionState>,
    /// Which partitions' counts moved since the last batch.
    moved: Vec<bool>,
    scanned: u64,
    /// `scanned` when the last batch went out, so counts still move when nothing is kept.
    flushed_scanned: u64,
    matched: u64,
    pending: VecDeque<ReadMessage>,
    pending_bytes: usize,
    skipped: u64,
    warnings: Vec<String>,
    failed_schemas: HashSet<u32>,
    gauge: Arc<Gauge>,
    cancel: Option<&'a AbortSignal>,
    /// When the read's time is up; [`Reader::run`] sets it as it starts.
    deadline: Instant,
}

/// What one handed-over batch meant for the read.
enum Step {
    Continue,
    Stop(StopReason),
}

impl Reader<'_, '_> {
    async fn run(
        &mut self,
        partitions: Vec<Opened>,
        duration: Duration,
    ) -> Result<StopReason, PremanError> {
        if self.stop.max_records == Some(0) || partitions.is_empty() {
            return Ok(if partitions.is_empty() {
                StopReason::End
            } else {
                StopReason::Count
            });
        }
        let (out, mut handed) = mpsc::unbounded_channel();
        let slot_count =
            (self.limits.fetch_bytes / self.limits.fetch_partition_bytes.max(1)).max(1);
        let slots = Arc::new(Semaphore::new(slot_count));
        let wait_ms = if partitions.len() == 1 {
            FETCH_WAIT_MS
        } else {
            FETCH_WAIT_BUSY_MS
        };
        // One fetch round: the fetches in flight answered in turn on one broker connection, each
        // after its wait. A quiet time shorter than that would stop a read whose records are
        // still coming, only queued behind the other partitions' polls.
        let in_flight = u32::try_from(partitions.len().min(slot_count)).unwrap_or(u32::MAX);
        let fetch_round =
            Duration::from_millis(u64::try_from(wait_ms).unwrap_or(0)).saturating_mul(in_flight);
        let gate = Gate::new(&self.limits, Arc::clone(&self.gauge));
        let answered = Arc::new(Notify::new());
        let max_bytes = i32::try_from(self.limits.fetch_partition_bytes).unwrap_or(i32::MAX);
        let mut fetchers = JoinSet::new();
        let mut aborts = Vec::new();
        for (index, opened) in partitions.into_iter().enumerate() {
            let fetcher = Fetcher {
                index,
                client: opened.client,
                offset: opened.start,
                end: opened.end,
                slots: Arc::clone(&slots),
                gate: gate.share(),
                max_bytes,
                wait_ms,
                out: out.clone(),
                answered: Arc::clone(&answered),
            };
            aborts.push(fetchers.spawn(fetcher.run()));
        }
        drop(out);
        let started = Instant::now();
        self.deadline = started + duration;
        let mut deadline = pin!(tokio::time::sleep_until(self.deadline));
        let idle = self.stop.idle.map(|idle| idle.max(fetch_round));
        // The quiet clock starts when the broker first answers, not when the read starts: a
        // broker slow to take the first fetch would otherwise end the read before it was asked.
        let mut quiet = pin!(tokio::time::sleep_until(self.deadline));
        let mut unanswered = true;
        let mut tick = tokio::time::interval(self.limits.batch_interval);
        let mut cancelled = pin!(cancelled(self.cancel));
        let reason = loop {
            tokio::select! {
                biased;
                () = &mut cancelled => break StopReason::Cancelled,
                () = &mut deadline => break StopReason::Timeout,
                () = answered.notified(), if unanswered => {
                    unanswered = false;
                    if let Some(idle) = idle {
                        quiet.as_mut().reset(Instant::now() + idle);
                    }
                }
                () = &mut quiet, if idle.is_some() && !unanswered => break StopReason::Idle,
                _ = tick.tick() => self.flush(),
                fetched = handed.recv() => {
                    let Some(fetched) = fetched else {
                        break StopReason::End;
                    };
                    if let (Some(idle), Fetched::Records { .. }) = (idle, &fetched) {
                        unanswered = false;
                        quiet.as_mut().reset(Instant::now() + idle);
                    }
                    match self.take(fetched, &aborts).await? {
                        Step::Continue => {}
                        Step::Stop(reason) => break reason,
                    }
                }
            }
        };
        fetchers.abort_all();
        Ok(reason)
    }

    async fn take(
        &mut self,
        fetched: Fetched,
        aborts: &[tokio::task::AbortHandle],
    ) -> Result<Step, PremanError> {
        match fetched {
            Fetched::Records {
                index,
                records,
                high_watermark,
                _held,
            } => Ok(self
                .take_records(index, records, high_watermark, aborts)
                .await),
            Fetched::Done { index } => Ok(self.finish_partition(index, aborts)),
            Fetched::Moved { index, from, to } => {
                let state = &mut self.partitions[index].read;
                state.next_offset = to;
                self.warnings.push(if to > from {
                    format!(
                        "\"{}\" partition {} no longer holds offsets {from} to {}; read on from {to}",
                        state.topic,
                        state.partition,
                        to - 1
                    )
                } else {
                    format!(
                        "\"{}\" partition {} ends at offset {to}; read on from there, not {from}",
                        state.topic, state.partition
                    )
                });
                Ok(Step::Continue)
            }
            Fetched::Failed { index, cause } => {
                let state = &self.partitions[index].read;
                Err(read_error(&state.topic, state.partition, &cause))
            }
        }
    }

    fn finish_partition(&mut self, index: usize, aborts: &[tokio::task::AbortHandle]) -> Step {
        self.partitions[index].done = true;
        if let Some(abort) = aborts.get(index) {
            abort.abort();
        }
        if self.partitions.iter().all(|state| state.done) {
            Step::Stop(StopReason::End)
        } else {
            Step::Continue
        }
    }

    async fn take_records(
        &mut self,
        index: usize,
        records: Vec<RecordAndOffset>,
        high_watermark: i64,
        aborts: &[tokio::task::AbortHandle],
    ) -> Step {
        self.partitions[index].read.high_watermark = high_watermark;
        if self.partitions[index].done {
            return Step::Continue;
        }
        for RecordAndOffset { record, offset } in records {
            let timestamp_ms = record.timestamp.timestamp_millis();
            if self
                .stop
                .end_timestamp
                .is_some_and(|end| timestamp_ms >= end)
            {
                return self.finish_partition(index, aborts);
            }
            if let Some(reason) = self.load_schemas(&record).await {
                return Step::Stop(reason);
            }
            self.scanned += 1;
            self.moved[index] = true;
            {
                let state = &mut self.partitions[index].read;
                state.scanned += 1;
                state.next_offset = offset + 1;
            }
            let key = record
                .key
                .as_deref()
                .map(|key| self.decoder.decode(Part::Key, key));
            let value = record
                .value
                .as_deref()
                .map(|value| self.decoder.decode(Part::Value, value));
            let keeps = self.filter.keeps(
                key.as_ref().map(|key| key.text.as_str()),
                value.as_ref().map(|value| value.text.as_str()),
            );
            if !keeps {
                continue;
            }
            self.matched += 1;
            self.partitions[index].read.matched += 1;
            let mut message = ReadMessage {
                seq: self.matched,
                topic: Arc::clone(&self.partitions[index].topic),
                partition: self.partitions[index].read.partition,
                offset,
                timestamp_ms,
                key: key
                    .map(|decoded| Preview::new(decoded, record.key.as_ref().map_or(0, Vec::len))),
                value: value.map(|decoded| {
                    Preview::new(decoded, record.value.as_ref().map_or(0, Vec::len))
                }),
                headers: record
                    .headers
                    .iter()
                    .map(|(name, value)| {
                        let text = String::from_utf8_lossy(value).into_owned();
                        let decoded = crate::decode::Decoded {
                            value: Value::String(text.clone()),
                            text,
                            format: crate::decode::TEXT_FORMAT,
                            error: None,
                        };
                        (name.clone(), Preview::new(decoded, value.len()))
                    })
                    .collect(),
                spilled: None,
            };
            self.note_errors(&message);
            let mut kept = self.kept.lock();
            if message.truncated()
                && let Some(spill) = kept.spill.as_mut()
            {
                message.spilled = spill.write(&RawRecord {
                    key: record.key,
                    value: record.value,
                    headers: record.headers.into_iter().collect(),
                });
            }
            let queued = self.sink.is_some().then(|| message.clone());
            kept.ring.push(message);
            drop(kept);
            if let Some(message) = queued {
                self.queue(message);
            }
            if self.stop.max_records.is_some_and(|max| self.matched >= max) {
                return Step::Stop(StopReason::Count);
            }
        }
        Step::Continue
    }

    /// Fetches the Avro schemas a record names that are not loaded yet; a schema that cannot be
    /// fetched is asked for once and its records show as bytes. A registry that does not answer
    /// holds the read no longer than its time and no longer than a cancel: the reason it stopped.
    async fn load_schemas(&mut self, record: &rskafka::record::Record) -> Option<StopReason> {
        let parts = [
            (Part::Key, record.key.as_deref()),
            (Part::Value, record.value.as_deref()),
        ];
        for (part, bytes) in parts {
            let Some(id) = bytes.and_then(|bytes| self.decoder.missing_schema(part, bytes)) else {
                continue;
            };
            if !self.failed_schemas.insert(id) {
                continue;
            }
            let Some(registry) = self.registry else {
                self.warnings.push(format!(
                    "records name Avro schema {id}, but the request has no schema registry (schema.url)"
                ));
                continue;
            };
            let found = tokio::select! {
                biased;
                () = cancelled(self.cancel) => return Some(StopReason::Cancelled),
                () = tokio::time::sleep_until(self.deadline) => return Some(StopReason::Timeout),
                found = registry.by_id(id) => found,
            };
            let loaded = match found {
                Ok(found) => self
                    .decoder
                    .add_avro_schema(id, &found.schema)
                    .and_then(|()| self.kept.lock().decoder.add_avro_schema(id, &found.schema)),
                Err(error) => Err(error.message),
            };
            match loaded {
                Ok(()) => {
                    self.failed_schemas.remove(&id);
                }
                Err(cause) => self
                    .warnings
                    .push(format!("Avro schema {id} could not be read: {cause}")),
            }
        }
        None
    }

    /// Warns once per format that did not read its bytes.
    fn note_errors(&mut self, message: &ReadMessage) {
        let parts = [
            ("key", message.key.as_ref()),
            ("value", message.value.as_ref()),
        ];
        for (part, preview) in parts {
            let Some(error) = preview.and_then(|preview| preview.error.as_ref()) else {
                continue;
            };
            let warning = format!("a {part} was shown as base64: {error}");
            if !self.warnings.contains(&warning) {
                self.warnings.push(warning);
            }
        }
    }

    fn queue(&mut self, message: ReadMessage) {
        self.pending_bytes += message.cost();
        self.pending.push_back(message);
        while self.pending.len() > self.limits.batch_messages
            || (self.pending_bytes > self.limits.batch_bytes && self.pending.len() > 1)
        {
            if let Some(old) = self.pending.pop_front() {
                self.pending_bytes -= old.cost();
                self.skipped += 1;
            }
        }
    }

    fn flush(&mut self) {
        let Some(sink) = self.sink.as_mut() else {
            return;
        };
        if self.pending.is_empty() && self.skipped == 0 && self.scanned == self.flushed_scanned {
            return;
        }
        let partitions = self
            .partitions
            .iter()
            .zip(self.moved.iter_mut())
            .filter_map(|(state, moved)| std::mem::take(moved).then(|| state.count()))
            .collect();
        sink.messages(MessageBatch {
            messages: self.pending.drain(..).collect(),
            skipped: std::mem::take(&mut self.skipped),
            matched: self.matched,
            scanned: self.scanned,
            partitions,
        });
        self.flushed_scanned = self.scanned;
        self.pending_bytes = 0;
    }
}
