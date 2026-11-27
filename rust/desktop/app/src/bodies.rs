//! Response bodies held where the run happened and handed out a window at a time: a port of
//! `packages/core/src/api/bodies.ts`, so the stub engine answers `body-*` requests the way the
//! engine host does and the viewer in front of it can be measured on a real 5 MB body.

use std::collections::VecDeque;

use protocol::run::EXIT_CLI;
use protocol::{BODY_FORMAT_LIMIT_BYTES, BodyHead, BodyMatch, BodyWindow, EngineError, ResponseBody};

/// How much of a body travels with the `response-body` event, unasked.
const PREVIEW_BYTES: u64 = 256 * 1024;
/// How many bodies one store keeps. LRU, so the oldest handle goes first.
const BODY_RETENTION: usize = 20;
const SEARCH_MATCH_LIMIT: u64 = 500;
const SEARCH_PREVIEW_CHARS: usize = 200;
const SEARCH_PREVIEW_BYTES: usize = SEARCH_PREVIEW_CHARS * 4;
const SEARCH_PREVIEW_LEAD_BYTES: usize = 80;
const HANDLE_PREFIX: &str = "body-";
const LINE_FEED: u8 = b'\n';
const CONTINUATION_MASK: u8 = 0b1100_0000;
const CONTINUATION_MARK: u8 = 0b1000_0000;

struct Entry {
    handle: String,
    bytes: Vec<u8>,
    content_type: Option<String>,
}

#[derive(Default)]
pub struct BodyStore {
    /// Oldest first; a read moves its entry to the back.
    entries: VecDeque<Entry>,
    next_handle: u64,
}

fn is_continuation(byte: Option<&u8>) -> bool {
    byte.is_some_and(|byte| byte & CONTINUATION_MASK == CONTINUATION_MARK)
}

fn align_start(bytes: &[u8], at: usize) -> usize {
    let mut start = at;
    while start < bytes.len() && is_continuation(bytes.get(start)) {
        start += 1;
    }
    start
}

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

impl BodyStore {
    pub fn put(&mut self, bytes: Vec<u8>, content_type: Option<String>) -> String {
        self.next_handle += 1;
        let handle = format!("{HANDLE_PREFIX}{}", self.next_handle);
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
        let handle = self.put(bytes, content_type.clone());
        let first = self.window(&handle, 0, PREVIEW_BYTES).unwrap_or_else(|_| BodyWindow {
            text: String::new(),
            offset: 0,
            next_offset: 0,
            byte_length,
            eof: true,
        });
        ResponseBody {
            handle,
            byte_length,
            content_type,
            preview: first.text,
            truncated: !first.eof,
        }
    }

    pub fn head(&mut self, handle: &str) -> Result<BodyHead, EngineError> {
        let entry = self.require(handle)?;
        Ok(BodyHead {
            byte_length: offset(entry.bytes.len()),
            content_type: entry.content_type.clone(),
        })
    }

    pub fn window(&mut self, handle: &str, from: u64, length: u64) -> Result<BodyWindow, EngineError> {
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

    /// Find `query` in the body and report byte offsets, as the engine does: the viewer holds one
    /// window, and searching what you can see is not searching.
    pub fn search(&mut self, handle: &str, query: &str, limit: Option<u64>) -> Result<Vec<BodyMatch>, EngineError> {
        let bytes = &self.require(handle)?.bytes;
        let limit = index(limit.unwrap_or(SEARCH_MATCH_LIMIT));
        let needle = query.as_bytes();
        let mut matches = Vec::new();
        if needle.is_empty() || limit == 0 {
            return Ok(matches);
        }
        let mut line = 1;
        let mut counted = 0;
        let mut from = 0;
        while matches.len() < limit {
            let Some(found) = bytes
                .get(from..)
                .and_then(|rest| rest.windows(needle.len()).position(|window| window == needle))
            else {
                break;
            };
            let at = from + found;
            line += bytes[counted..at].iter().filter(|&&byte| byte == LINE_FEED).count();
            counted = at;
            matches.push(BodyMatch {
                offset: offset(at),
                line: offset(line),
                preview: line_at(bytes, at),
            });
            from = at + needle.len().max(1);
        }
        Ok(matches)
    }

    /// Pretty-print the body: JSON only, anything else comes back unchanged.
    pub fn format(&mut self, handle: &str) -> Result<String, EngineError> {
        let bytes = &self.require(handle)?.bytes;
        if offset(bytes.len()) > BODY_FORMAT_LIMIT_BYTES {
            return Err(EngineError {
                message: format!("this response is too large to pretty-print ({} bytes)", bytes.len()),
                details: vec![
                    format!("the limit is {BODY_FORMAT_LIMIT_BYTES} bytes"),
                    "view it as plain text, or search it instead".to_owned(),
                ],
                exit_code: i32::from(EXIT_CLI),
            });
        }
        let raw = text(bytes);
        Ok(serde_json::from_str::<serde_json::Value>(&raw)
            .ok()
            .and_then(|value| serde_json::to_string_pretty(&value).ok())
            .unwrap_or(raw))
    }

    pub fn release(&mut self, handle: &str) {
        self.entries.retain(|entry| entry.handle != handle);
    }

    /// A handle the store no longer holds is a normal outcome: retention is bounded, so a viewer
    /// left open on an old response has to be told, not guessed for.
    fn require(&mut self, handle: &str) -> Result<&Entry, EngineError> {
        let entry = self
            .entries
            .iter()
            .position(|entry| entry.handle == handle)
            .and_then(|at| self.entries.remove(at))
            .ok_or_else(|| missing(handle))?;
        self.entries.push_back(entry);
        self.entries.back().ok_or_else(|| missing(handle))
    }
}

fn missing(handle: &str) -> EngineError {
    EngineError {
        message: format!("response body {handle} is no longer available"),
        details: vec![
            format!("the last {BODY_RETENTION} response bodies are kept"),
            "send the request again to see it".to_owned(),
        ],
        exit_code: i32::from(EXIT_CLI),
    }
}

/// The line a hit sits on, as much of it as a preview shows; see `lineAt` in `bodies.ts`.
fn line_at(bytes: &[u8], at: usize) -> String {
    let floor = at.saturating_sub(SEARCH_PREVIEW_BYTES);
    let before = bytes[floor..at].iter().rposition(|&byte| byte == LINE_FEED);
    let start = match before {
        Some(found) => floor + found + 1,
        None if floor > 0 => align_start(bytes, at.saturating_sub(SEARCH_PREVIEW_LEAD_BYTES)),
        None => floor,
    };
    let ceiling = (start + SEARCH_PREVIEW_BYTES).min(bytes.len());
    let end = match bytes[start..ceiling].iter().position(|&byte| byte == LINE_FEED) {
        Some(found) => start + found,
        None => align_end(bytes, ceiling),
    };
    text(&bytes[start..end]).chars().take(SEARCH_PREVIEW_CHARS).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_a_body_when_windowed_then_both_ends_land_on_codepoints() {
        let mut store = BodyStore::default();
        let handle = store.put("aé€b".as_bytes().to_vec(), None);
        let first = store.window(&handle, 0, 2).unwrap();
        assert_eq!((first.text.as_str(), first.next_offset, first.eof), ("a", 1, false));
        let middle = store.window(&handle, 2, 3).unwrap();
        assert_eq!((middle.text.as_str(), middle.offset), ("€", 3));
        let rest = store.window(&handle, 6, 64).unwrap();
        assert_eq!((rest.text.as_str(), rest.eof, rest.byte_length), ("b", true, 7));
    }

    #[test]
    fn given_a_large_body_when_published_then_only_the_preview_travels() {
        let mut store = BodyStore::default();
        let body = store.publish(vec![b'x'; 300 * 1024], Some("text/plain".to_owned()));
        assert_eq!(body.preview.len(), 256 * 1024);
        assert!(body.truncated);
        assert_eq!(body.handle, "body-1");
    }

    #[test]
    fn given_a_query_when_searched_then_offsets_lines_and_previews_come_back() {
        let mut store = BodyStore::default();
        let handle = store.put(b"one\ntwo two\nthree".to_vec(), None);
        let found = store.search(&handle, "two", None).unwrap();
        assert_eq!(
            found.iter().map(|hit| (hit.offset, hit.line)).collect::<Vec<_>>(),
            [(4, 2), (8, 2)]
        );
        assert_eq!(found[0].preview, "two two");
        assert!(store.search(&handle, "", None).unwrap().is_empty());
    }

    #[test]
    fn given_json_when_formatted_then_it_is_indented_and_anything_else_is_kept() {
        let mut store = BodyStore::default();
        let json = store.put(br#"{"a":[1]}"#.to_vec(), None);
        assert_eq!(store.format(&json).unwrap(), "{\n  \"a\": [\n    1\n  ]\n}");
        let plain = store.put(b"<a/>".to_vec(), None);
        assert_eq!(store.format(&plain).unwrap(), "<a/>");
        let huge = store.put(vec![b' '; 3 * 1024 * 1024], None);
        assert!(store.format(&huge).unwrap_err().message.contains("too large"));
    }

    #[test]
    fn given_more_bodies_than_kept_when_the_oldest_is_read_then_it_is_gone() {
        let mut store = BodyStore::default();
        let first = store.put(b"a".to_vec(), None);
        for _ in 0..BODY_RETENTION {
            store.put(b"b".to_vec(), None);
        }
        assert!(store.head(&first).unwrap_err().message.contains("no longer available"));
        store.release("body-2");
        assert!(store.head("body-2").is_err());
    }
}
