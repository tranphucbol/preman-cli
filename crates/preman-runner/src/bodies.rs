//! `api/bodies.ts`: response bodies, held where the run happened and handed out a window at a
//! time, so a 50MB response is paid for once and the viewer in front of it stays constant in
//! memory however large the body is.
//!
//! Supersedes the stub's copy in `apps/desktop/src/bodies.rs`; the shapes are `wire`'s
//! (re-exported by `preman-protocol`), and the errors are `PremanError`s as `bodies.ts` throws them.

use std::collections::VecDeque;

use crate::kafka_read::message_row;
pub use crate::wire::{
    BODY_FORMAT_LIMIT_BYTES as FORMAT_LIMIT_BYTES, BodyHead, BodyMatch, BodyWindow,
};
use crate::wire::{KafkaRows, ResponseBody};
use preman_errors::{Exit, PremanError};
use preman_kafka::consume::KeptRead;
use serde_json::Value;

/// How much of a body travels with the `response-body` event, unasked.
const PREVIEW_BYTES: u64 = 256 * 1024;
/// How many bodies one store keeps. LRU, so the oldest handle goes first.
const BODY_RETENTION: usize = 20;
/// A flow run's packets are kept whole, outside the LRU, up to this many bytes a run: a run with
/// more requests than [`BODY_RETENTION`] must not lose its first packets to its last ones.
pub const KEPT_RUN_BYTES: usize = 64 * 1024 * 1024;
/// How many runs' packets are kept; the oldest run goes first.
const KEPT_RUNS: usize = 4;
const SEARCH_MATCH_LIMIT: u64 = 500;
/// How much of a matching line comes back with a search hit, in UTF-16 units as `slice` counts.
const SEARCH_PREVIEW_UNITS: usize = 200;
/// The most bytes `SEARCH_PREVIEW_UNITS` can take: four per codepoint.
const SEARCH_PREVIEW_BYTES: usize = SEARCH_PREVIEW_UNITS * 4;
/// Context kept ahead of a hit whose line starts further back than a preview reaches.
const SEARCH_PREVIEW_LEAD_BYTES: usize = 80;
const HANDLE_PREFIX: &str = "body-";
const READ_HANDLE_PREFIX: &str = "kafka-read-";
/// How many Kafka reads' kept records one store holds; the oldest read goes first, and its spill
/// file with it.
const KAFKA_READS: usize = 4;
/// The most older kept records one page of [`BodyStore::kafka_rows`] carries (record 124).
pub const KAFKA_ROWS_PAGE: usize = 500;
const FIRST_LINE: u64 = 1;
const LINE_FEED: u8 = b'\n';
const JSON_INDENT: usize = 2;
/// A UTF-8 continuation byte is `10xxxxxx`; slicing on one splits a codepoint.
const CONTINUATION_MASK: u8 = 0b1100_0000;
const CONTINUATION_MARK: u8 = 0b1000_0000;

struct Entry {
    handle: String,
    bytes: Vec<u8>,
    content_type: Option<String>,
}

/// `BodyStore`. One per engine host, shared by every run it starts.
#[derive(Default)]
pub struct BodyStore {
    /// Oldest first; a read moves its entry to the back, which makes this the LRU order.
    entries: VecDeque<Entry>,
    /// Flow runs' packets, oldest run first; read in place, never reordered.
    kept: VecDeque<Kept>,
    /// Kafka reads, oldest first: each the ring and spill of one read, shared with the read
    /// while it runs.
    reads: VecDeque<(String, KeptRead)>,
    handles_issued: u64,
}

struct Kept {
    run: String,
    bytes: usize,
    entries: Vec<Entry>,
}

fn is_continuation(byte: Option<&u8>) -> bool {
    byte.is_some_and(|byte| byte & CONTINUATION_MASK == CONTINUATION_MARK)
}

/// Move forward off a continuation byte, so the window starts on a codepoint.
fn align_start(bytes: &[u8], at: usize) -> usize {
    let mut start = at;
    while start < bytes.len() && is_continuation(bytes.get(start)) {
        start += 1;
    }
    start
}

/// Move back off a partial trailing codepoint, so the window ends on a boundary.
fn align_end(bytes: &[u8], at: usize) -> usize {
    if at >= bytes.len() {
        return bytes.len();
    }
    let mut end = at;
    while end > 0 && is_continuation(bytes.get(end)) {
        end -= 1;
    }
    end
}

fn offset(value: usize) -> u64 {
    u64::try_from(value).unwrap_or(u64::MAX)
}

fn index(value: u64) -> usize {
    usize::try_from(value).unwrap_or(usize::MAX)
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// `text.slice(0, units)`: whole codepoints only, where JS could keep half a surrogate pair.
fn utf16_prefix(text: &str, units: usize) -> String {
    let mut taken = 0;
    text.chars()
        .take_while(|c| {
            taken += c.len_utf16();
            taken <= units
        })
        .collect()
}

impl BodyStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// How many bodies are currently retained.
    pub fn size(&self) -> usize {
        self.entries.len()
    }

    fn issue(&mut self) -> String {
        self.handles_issued += 1;
        format!("{HANDLE_PREFIX}{}", self.handles_issued)
    }

    /// Keep one of flow run `run`'s packets for as long as the run is among the last
    /// [`KEPT_RUNS`]; `None` once the run has kept [`KEPT_RUN_BYTES`], so the packet is cut.
    pub fn keep(
        &mut self,
        run: &str,
        bytes: Vec<u8>,
        content_type: Option<String>,
    ) -> Option<String> {
        let at = match self.kept.iter().position(|kept| kept.run == run) {
            Some(at) => at,
            None => {
                self.kept.push_back(Kept {
                    run: run.to_owned(),
                    bytes: 0,
                    entries: Vec::new(),
                });
                while self.kept.len() > KEPT_RUNS {
                    self.kept.pop_front();
                }
                self.kept.len() - 1
            }
        };
        let size = bytes.len();
        if self.kept[at].bytes.saturating_add(size) > KEPT_RUN_BYTES {
            return None;
        }
        let handle = self.issue();
        let kept = &mut self.kept[at];
        kept.bytes += size;
        kept.entries.push(Entry {
            handle: handle.clone(),
            bytes,
            content_type,
        });
        Some(handle)
    }

    pub fn put(&mut self, bytes: Vec<u8>, content_type: Option<String>) -> String {
        let handle = self.issue();
        self.entries.push_back(Entry {
            handle: handle.clone(),
            bytes,
            content_type,
        });
        while self.entries.len() > BODY_RETENTION {
            self.entries.pop_front();
        }
        handle
    }

    /// Store a body and describe it, which is exactly what one `response-body` needs.
    pub fn publish(&mut self, bytes: Vec<u8>, content_type: Option<String>) -> ResponseBody {
        let byte_length = offset(bytes.len());
        let preview_end = align_end(&bytes, index(PREVIEW_BYTES).min(bytes.len()));
        let preview = text(&bytes[..preview_end]);
        let truncated = preview_end < bytes.len();
        let handle = self.put(bytes, content_type.clone());
        ResponseBody {
            handle,
            byte_length,
            content_type,
            preview,
            truncated,
        }
    }

    pub fn head(&mut self, handle: &str) -> Result<BodyHead, PremanError> {
        let entry = self.require(handle)?;
        Ok(BodyHead {
            byte_length: offset(entry.bytes.len()),
            content_type: entry.content_type.clone(),
        })
    }

    pub fn window(
        &mut self,
        handle: &str,
        from: u64,
        length: u64,
    ) -> Result<BodyWindow, PremanError> {
        let bytes = &self.require(handle)?.bytes;
        let start = align_start(bytes, index(from).min(bytes.len()));
        let end = align_end(bytes, start.saturating_add(index(length)).min(bytes.len()));
        Ok(BodyWindow {
            text: text(&bytes[start..end]),
            offset: offset(start),
            next_offset: offset(end),
            byte_length: offset(bytes.len()),
            eof: end >= bytes.len(),
        })
    }

    /// Find `query` in the body and report byte offsets. Runs here rather than in the viewer
    /// because the viewer only ever holds one window, and searching what you can see is not
    /// searching.
    pub fn search(
        &mut self,
        handle: &str,
        query: &str,
        limit: Option<u64>,
    ) -> Result<Vec<BodyMatch>, PremanError> {
        let bytes = &self.require(handle)?.bytes;
        let limit = index(limit.unwrap_or(SEARCH_MATCH_LIMIT));
        let needle = query.as_bytes();
        let mut matches = Vec::new();
        if needle.is_empty() || limit == 0 {
            return Ok(matches);
        }
        let mut line = FIRST_LINE;
        let mut counted = 0;
        let mut from = 0;
        while matches.len() < limit {
            let Some(found) = bytes.get(from..).and_then(|rest| {
                rest.windows(needle.len())
                    .position(|window| window == needle)
            }) else {
                break;
            };
            let at = from + found;
            line += offset(
                bytes[counted..at]
                    .iter()
                    .filter(|&&byte| byte == LINE_FEED)
                    .count(),
            );
            counted = at;
            matches.push(BodyMatch {
                offset: offset(at),
                line,
                preview: line_at(bytes, at),
            });
            // Past this match, so an overlapping needle cannot loop.
            from = at + needle.len();
        }
        Ok(matches)
    }

    /// Pretty-print the body: JSON only. Anything else comes back unchanged rather than
    /// reformatted by a guess.
    pub fn format(&mut self, handle: &str) -> Result<String, PremanError> {
        let bytes = &self.require(handle)?.bytes;
        if offset(bytes.len()) > FORMAT_LIMIT_BYTES {
            return Err(PremanError::new(format!(
                "this response is too large to pretty-print ({} bytes)",
                bytes.len()
            ))
            .with_exit_code(Exit::Cli)
            .with_details([
                format!("the limit is {FORMAT_LIMIT_BYTES} bytes"),
                "view it as plain text, or search it instead".to_owned(),
            ]));
        }
        let raw = text(bytes);
        Ok(match preman_protobuf::json::parse(&raw) {
            Ok(value) => preman_protobuf::json::stringify(&value, JSON_INDENT),
            Err(_) => raw,
        })
    }

    /// A run's packets stay until newer runs push them out: closing a viewer on one does not
    /// take it from the run's history, which may still be reading it.
    pub fn release(&mut self, handle: &str) {
        self.entries.retain(|entry| entry.handle != handle);
        self.reads.retain(|(held, _)| held != handle);
    }

    /// Hold what a Kafka read keeps, for the window to page through: see [`Self::kafka_rows`]
    /// and [`Self::kafka_record`].
    pub fn publish_read(&mut self, kept: KeptRead) -> String {
        self.handles_issued += 1;
        let handle = format!("{READ_HANDLE_PREFIX}{}", self.handles_issued);
        self.reads.push_back((handle.clone(), kept));
        // A read still running is never dropped from under its window; the oldest finished one
        // goes, and with only running reads over the limit, all of them stay until one ends.
        while self.reads.len() > KAFKA_READS {
            let Some(at) = self.reads.iter().position(|(_, read)| !read.shared()) else {
                break;
            };
            self.reads.remove(at);
        }
        handle
    }

    /// Up to `limit` (at most [`KAFKA_ROWS_PAGE`]) kept records older than `before`, newest
    /// first.
    pub fn kafka_rows(
        &self,
        handle: &str,
        before: u64,
        limit: usize,
    ) -> Result<KafkaRows, PremanError> {
        let kept = self.read(handle)?.lock();
        let (messages, older) = kept.older(before, limit.min(KAFKA_ROWS_PAGE));
        Ok(KafkaRows {
            messages: messages.into_iter().map(message_row).collect(),
            older: offset(older),
            dropped: kept.ring.dropped(),
        })
    }

    /// One kept record whole, read back from the spill when memory holds only its preview.
    pub fn kafka_record(&self, handle: &str, seq: u64) -> Result<Value, PremanError> {
        let kept = self.read(handle)?.lock();
        let message = kept.find(seq).ok_or_else(|| {
            PremanError::new(format!("message {seq} is no longer held"))
                .with_exit_code(Exit::Cli)
                .with_details([
                    "a read keeps its newest messages; older ones drop out of memory".to_owned(),
                ])
        })?;
        Ok(kept.message_json(message))
    }

    fn read(&self, handle: &str) -> Result<&KeptRead, PremanError> {
        self.reads
            .iter()
            .find(|(held, _)| held == handle)
            .map(|(_, kept)| kept)
            .ok_or_else(|| {
                PremanError::new(format!("Kafka read {handle} is no longer available"))
                    .with_exit_code(Exit::Cli)
                    .with_details([
                        format!("the last {KAFKA_READS} reads are kept"),
                        "send the request again to read the topic again".to_owned(),
                    ])
            })
    }

    /// A handle the store no longer holds is a normal outcome: retention is bounded, so a
    /// viewer left open on an old response has to be told, not guessed for.
    fn require(&mut self, handle: &str) -> Result<&Entry, PremanError> {
        let Some(at) = self.entries.iter().position(|entry| entry.handle == handle) else {
            return self
                .kept
                .iter()
                .flat_map(|kept| &kept.entries)
                .find(|entry| entry.handle == handle)
                .ok_or_else(|| missing(handle));
        };
        let entry = self.entries.remove(at).ok_or_else(|| missing(handle))?;
        self.entries.push_back(entry);
        self.entries.back().ok_or_else(|| missing(handle))
    }
}

fn missing(handle: &str) -> PremanError {
    PremanError::new(format!("response body {handle} is no longer available"))
        .with_exit_code(Exit::Cli)
        .with_details([
            format!("the last {BODY_RETENTION} response bodies are kept"),
            "send the request again to see it".to_owned(),
        ])
}

/// The line a hit sits on, as much of it as a preview shows. Both scans stop a preview's width
/// from the hit: a minified body is one line, and finding its ends for every hit would decode the
/// whole body once per hit.
fn line_at(bytes: &[u8], at: usize) -> String {
    let floor = at.saturating_sub(SEARCH_PREVIEW_BYTES);
    let before = bytes[floor..at].iter().rposition(|&byte| byte == LINE_FEED);
    let start = match before {
        Some(found) => floor + found + 1,
        None if floor > 0 => align_start(bytes, at - SEARCH_PREVIEW_LEAD_BYTES),
        None => floor,
    };
    let ceiling = (start + SEARCH_PREVIEW_BYTES).min(bytes.len());
    let end = match bytes[start..ceiling]
        .iter()
        .position(|&byte| byte == LINE_FEED)
    {
        Some(found) => start + found,
        None => align_end(bytes, ceiling),
    };
    utf16_prefix(&text(&bytes[start..end]), SEARCH_PREVIEW_UNITS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use preman_kafka::consume::Kept;
    use preman_kafka::decode::Decoder;
    use preman_kafka::ring::{Ring, RingLimits};

    fn read() -> KeptRead {
        KeptRead::new(Kept {
            ring: Ring::new(RingLimits::default()),
            spill: None,
            decoder: Decoder::default(),
        })
    }

    #[test]
    fn given_more_reads_than_kept_when_the_oldest_still_runs_then_the_oldest_finished_one_goes() {
        let mut store = BodyStore::default();
        let running = read();
        let first = store.publish_read(running.clone());
        let second = store.publish_read(read());
        for _ in 0..KAFKA_READS - 1 {
            store.publish_read(read());
        }
        assert!(store.kafka_rows(&first, u64::MAX, 1).is_ok());
        assert!(store.kafka_rows(&second, u64::MAX, 1).is_err());
        drop(running);
        store.publish_read(read());
        assert!(store.kafka_rows(&first, u64::MAX, 1).is_err());
    }
}
