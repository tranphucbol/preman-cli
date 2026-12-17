//! Writing one record: find the topic, pick the partition, produce, and say where it landed.

use std::collections::BTreeMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use preman_errors::{Exit, PremanError};
use rskafka::chrono::{DateTime, Utc};
use rskafka::client::Client;
use rskafka::client::partition::{Compression as WireCompression, UnknownTopicHandling};
use rskafka::record::Record;

use crate::client::timed_out;
use crate::partition::{UNKEYED_PARTITION, partition_for_key};
use crate::topics::Topics;

/// Postman's `settings.compression` values.
pub const COMPRESSIONS: [&str; 5] = ["none", "gzip", "snappy", "lz4", "zstd"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Compression {
    #[default]
    None,
    Gzip,
    Snappy,
    Lz4,
    Zstd,
}

impl Compression {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "none" => Some(Self::None),
            "gzip" => Some(Self::Gzip),
            "snappy" => Some(Self::Snappy),
            "lz4" => Some(Self::Lz4),
            "zstd" => Some(Self::Zstd),
            _ => None,
        }
    }

    fn wire(self) -> WireCompression {
        match self {
            Self::None => WireCompression::NoCompression,
            Self::Gzip => WireCompression::Gzip,
            Self::Snappy => WireCompression::Snappy,
            Self::Lz4 => WireCompression::Lz4,
            Self::Zstd => WireCompression::Zstd,
        }
    }
}

/// A record as the file describes it, its key and value already bytes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OutgoingRecord {
    pub topic: String,
    /// `None` lets the partitioner choose (record 124).
    pub partition: Option<i32>,
    pub key: Option<Vec<u8>>,
    /// `None` is a tombstone.
    pub value: Option<Vec<u8>>,
    /// In file order; a repeated key keeps its last value, as rskafka holds headers in a map.
    pub headers: Vec<(String, Vec<u8>)>,
    pub timestamp_ms: Option<i64>,
}

/// Where a record landed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrittenRecord {
    pub topic: String,
    pub partition: i32,
    pub offset: i64,
    /// The timestamp preman wrote: the broker's log-append time is not returned (record 124).
    pub timestamp_ms: i64,
}

/// Produce `record` and wait for the broker's acknowledgement.
pub async fn produce(
    client: &Client,
    brokers: &str,
    topics: &mut Topics,
    record: OutgoingRecord,
    compression: Compression,
    timeout: Duration,
) -> Result<WrittenRecord, PremanError> {
    match tokio::time::timeout(timeout, produce_now(client, topics, record, compression)).await {
        Ok(result) => result,
        Err(_) => Err(timed_out(brokers, timeout)),
    }
}

/// Whether a record can carry this time in milliseconds since 1970, so a run checks every
/// message before it writes the first.
pub fn is_timestamp(ms: i64) -> bool {
    DateTime::<Utc>::from_timestamp_millis(ms).is_some()
}

async fn produce_now(
    client: &Client,
    topics: &mut Topics,
    record: OutgoingRecord,
    compression: Compression,
) -> Result<WrittenRecord, PremanError> {
    let partitions = match record.partition {
        Some(partition) => {
            topics
                .partitions_covering(client, &record.topic, partition)
                .await?
        }
        None => topics.partitions(client, &record.topic).await?,
    };
    let partition = match record.partition {
        Some(partition) if partition < 0 || partition >= partitions => {
            return Err(PremanError::new(format!(
                "partition {partition} does not exist: topic \"{}\" has {partitions} partition{} (0-{})",
                record.topic,
                if partitions == 1 { "" } else { "s" },
                partitions - 1
            ))
            .with_exit_code(Exit::Transport));
        }
        Some(partition) => partition,
        None => record
            .key
            .as_deref()
            .map_or(UNKEYED_PARTITION, |key| partition_for_key(key, partitions)),
    };
    let timestamp_ms = record.timestamp_ms.unwrap_or_else(now_ms);
    let timestamp = DateTime::<Utc>::from_timestamp_millis(timestamp_ms)
        .ok_or_else(|| PremanError::new(format!("timestamp {timestamp_ms} is out of range")))?;
    let wire = Record {
        key: record.key,
        value: record.value,
        headers: record.headers.into_iter().collect::<BTreeMap<_, _>>(),
        timestamp,
    };
    let partition_client = client
        .partition_client(&record.topic, partition, UnknownTopicHandling::Error)
        .await
        .map_err(|error| broker_error(&record.topic, &error.to_string()))?;
    let offsets = partition_client
        .produce(vec![wire], compression.wire())
        .await
        .map_err(|error| broker_error(&record.topic, &error.to_string()))?;
    let offset = offsets.first().copied().ok_or_else(|| {
        PremanError::new(format!(
            "the Kafka broker acknowledged the record for \"{}\" without an offset",
            record.topic
        ))
        .with_exit_code(Exit::Transport)
    })?;
    Ok(WrittenRecord {
        topic: record.topic,
        partition,
        offset,
        timestamp_ms,
    })
}

fn broker_error(topic: &str, cause: &str) -> PremanError {
    PremanError::new(format!(
        "the Kafka broker refused the record for \"{topic}\""
    ))
    .with_details([cause.to_owned()])
    .with_exit_code(Exit::Transport)
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}
