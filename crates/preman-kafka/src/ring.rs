//! The records a read keeps in memory: the newest, up to a count and a size, each cut to a
//! preview. Older records drop out at the front and are counted, so whoever shows the ring can
//! say how many are missing (record 124).

use std::collections::VecDeque;
use std::sync::Arc;

use crate::decode::Decoded;
use crate::spill::SpillRef;

const MIB: usize = 1024 * 1024;
/// The most records one read keeps in memory.
pub const CONSUME_RING_MESSAGES: usize = 100_000;
/// The most bytes of previews one read keeps in memory.
pub const CONSUME_RING_BYTES: usize = 64 * MIB;
/// How much of a key, a value or a header value is kept in memory; the rest is in the spill.
pub const RECORD_PREVIEW_CHARS: usize = 1_024;
/// What a kept record costs beyond its text: the struct, its previews and its header rows.
const MESSAGE_OVERHEAD_BYTES: usize = std::mem::size_of::<ReadMessage>();
const PREVIEW_OVERHEAD_BYTES: usize = std::mem::size_of::<Preview>();

/// A key, value or header value as kept in memory.
#[derive(Debug, Clone, PartialEq)]
pub struct Preview {
    /// The first [`RECORD_PREVIEW_CHARS`] characters of the decoded text.
    pub text: String,
    pub format: &'static str,
    /// The text was longer; the whole of it is read back from the spill.
    pub truncated: bool,
    /// The length of the raw bytes.
    pub byte_length: usize,
    pub error: Option<String>,
}

impl Preview {
    pub fn new(decoded: Decoded, byte_length: usize) -> Self {
        let Decoded {
            text,
            format,
            error,
            ..
        } = decoded;
        let (text, truncated) = cut(text);
        Self {
            text,
            format,
            truncated,
            byte_length,
            error,
        }
    }

    fn cost(&self) -> usize {
        PREVIEW_OVERHEAD_BYTES + self.text.len() + self.error.as_ref().map_or(0, String::len)
    }
}

fn cut(mut text: String) -> (String, bool) {
    match text.char_indices().nth(RECORD_PREVIEW_CHARS) {
        Some((end, _)) => {
            text.truncate(end);
            text.shrink_to_fit();
            (text, true)
        }
        None => (text, false),
    }
}

/// One record a read kept.
#[derive(Debug, Clone, PartialEq)]
pub struct ReadMessage {
    /// 1-based, in the order the read kept records; a gap in it is a dropped record.
    pub seq: u64,
    pub topic: Arc<str>,
    pub partition: i32,
    pub offset: i64,
    pub timestamp_ms: i64,
    pub key: Option<Preview>,
    pub value: Option<Preview>,
    pub headers: Vec<(String, Preview)>,
    /// Where the whole record is on disk, when it was written there.
    pub spilled: Option<SpillRef>,
}

impl ReadMessage {
    /// What keeping this record costs, as the ring counts it.
    pub fn cost(&self) -> usize {
        MESSAGE_OVERHEAD_BYTES
            + self.key.as_ref().map_or(0, Preview::cost)
            + self.value.as_ref().map_or(0, Preview::cost)
            + self
                .headers
                .iter()
                .map(|(name, value)| name.len() + value.cost())
                .sum::<usize>()
    }

    /// Whether any part of it was cut to a preview.
    pub fn truncated(&self) -> bool {
        self.key.as_ref().is_some_and(|key| key.truncated)
            || self.value.as_ref().is_some_and(|value| value.truncated)
            || self.headers.iter().any(|(_, value)| value.truncated)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RingLimits {
    pub messages: usize,
    pub bytes: usize,
}

impl Default for RingLimits {
    fn default() -> Self {
        Self {
            messages: CONSUME_RING_MESSAGES,
            bytes: CONSUME_RING_BYTES,
        }
    }
}

/// What the ring holds, oldest first, and how many records dropped out ahead of them.
#[derive(Debug, Default)]
pub struct Ring {
    limits: RingLimits,
    messages: VecDeque<ReadMessage>,
    bytes: usize,
    dropped: u64,
}

impl Ring {
    pub fn new(limits: RingLimits) -> Self {
        Self {
            limits,
            ..Self::default()
        }
    }

    /// Keeps `message`, dropping the oldest until the ring is within its limits again; returns
    /// how many dropped.
    pub fn push(&mut self, message: ReadMessage) -> u64 {
        self.bytes += message.cost();
        self.messages.push_back(message);
        let mut dropped = 0;
        while self.messages.len() > 1
            && (self.messages.len() > self.limits.messages || self.bytes > self.limits.bytes)
        {
            if let Some(old) = self.messages.pop_front() {
                self.bytes -= old.cost();
                dropped += 1;
            }
        }
        self.dropped += dropped;
        dropped
    }

    pub fn len(&self) -> usize {
        self.messages.len()
    }

    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Records that dropped out of the front.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    pub fn messages(&self) -> impl ExactSizeIterator<Item = &ReadMessage> {
        self.messages.iter()
    }

    /// The record at this place, oldest first.
    pub fn get(&self, index: usize) -> Option<&ReadMessage> {
        self.messages.get(index)
    }

    /// How many records come before `seq`; a record's `seq` only grows, so it is a binary search.
    pub fn before(&self, seq: u64) -> usize {
        self.messages.partition_point(|message| message.seq < seq)
    }

    /// The newest `limit` records, oldest first, with the gap ahead of them: every record the
    /// read kept before them that they leave out.
    pub fn rows(&self, limit: usize) -> Rows<'_> {
        let skip = self.messages.len().saturating_sub(limit);
        Rows {
            gap: self.dropped + u64::try_from(skip).unwrap_or(u64::MAX),
            messages: self.messages.iter().skip(skip).collect(),
        }
    }
}

/// A view of the ring: a gap row, then records.
#[derive(Debug)]
pub struct Rows<'a> {
    pub gap: u64,
    pub messages: Vec<&'a ReadMessage>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode::TEXT_FORMAT;
    use serde_json::Value;

    pub(crate) fn message(seq: u64, value: &str) -> ReadMessage {
        ReadMessage {
            seq,
            topic: Arc::from("orders"),
            partition: 0,
            offset: i64::try_from(seq).unwrap(),
            timestamp_ms: 0,
            key: None,
            value: Some(Preview::new(
                Decoded {
                    text: value.to_owned(),
                    value: Value::Null,
                    format: TEXT_FORMAT,
                    error: None,
                },
                value.len(),
            )),
            headers: Vec::new(),
            spilled: None,
        }
    }

    #[test]
    fn given_more_records_than_the_count_limit_when_pushed_then_the_oldest_drop_and_are_counted() {
        let mut ring = Ring::new(RingLimits {
            messages: 3,
            bytes: usize::MAX,
        });
        for seq in 1..=5 {
            ring.push(message(seq, "v"));
        }
        let seqs: Vec<u64> = ring.messages().map(|message| message.seq).collect();
        assert_eq!(seqs, vec![3, 4, 5]);
        assert_eq!(ring.dropped(), 2);
        let rows = ring.rows(2);
        assert_eq!(rows.gap, 3);
        assert_eq!(rows.messages[0].seq, 4);
    }

    #[test]
    fn given_records_past_the_byte_limit_when_pushed_then_the_ring_stays_under_it() {
        let one = message(1, &"x".repeat(100)).cost();
        let mut ring = Ring::new(RingLimits {
            messages: usize::MAX,
            bytes: one * 4,
        });
        for seq in 1..=10 {
            ring.push(message(seq, &"x".repeat(100)));
        }
        assert_eq!(ring.len(), 4);
        assert!(ring.bytes() <= one * 4);
        assert_eq!(ring.dropped(), 6);
    }

    #[test]
    fn given_a_value_longer_than_the_preview_when_kept_then_it_is_cut_on_a_character() {
        let long = "é".repeat(RECORD_PREVIEW_CHARS + 10);
        let kept = message(1, &long);
        let value = kept.value.unwrap();
        assert!(value.truncated);
        assert_eq!(value.text.chars().count(), RECORD_PREVIEW_CHARS);
        assert_eq!(value.byte_length, long.len());
    }

    #[test]
    fn given_a_flood_of_records_when_pushed_then_memory_stays_within_the_ring_limits() {
        let mut ring = Ring::new(RingLimits::default());
        let value = "v".repeat(RECORD_PREVIEW_CHARS * 2);
        let total = 150_000_u64;
        for seq in 1..=total {
            ring.push(message(seq, &value));
            assert!(ring.len() <= CONSUME_RING_MESSAGES);
            assert!(ring.bytes() <= CONSUME_RING_BYTES);
        }
        assert_eq!(ring.dropped() + ring.len() as u64, total);
        assert_eq!(
            ring.messages().last().map(|message| message.seq),
            Some(total)
        );
    }
}
