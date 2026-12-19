//! The windowed view of one response body. Port of `packages/desktop/src/renderer/model/body.ts`.
//!
//! The page holds a handle, a byte count and contiguous byte ranges capped at
//! `VIEWER_RETAINED_BYTES`, never the body: a 500MB response costs what a 500KB one costs. Two
//! rules keep that safe. A window is appended only when its `offset` is exactly the previous
//! `next_offset` (anything else replaces the view), and byte offsets only ever come from the
//! engine, never re-derived from text.

#![allow(dead_code, reason = "the panes that read it land in the same round")]

use protocol::{BODY_FORMAT_LIMIT_BYTES, BODY_WINDOW_BYTES, BodyMatch, BodyWindow, ResponseBody};

use crate::model::comments::utf16_len;
use crate::model::format::{js_number, js_trim_start, to_fixed};
use crate::model::response::utf16_prefix;

/// How much of a body the viewer holds before it starts a new page: eight windows.
pub const VIEWER_RETAINED_BYTES: u64 = 512 * 1024;

/// How far before a search hit the window starts, so the match is not glued to the top edge.
const MATCH_LEAD_BYTES: u64 = 2 * 1024;

const START_OF_BODY: u64 = 0;

/// The languages the code editor highlights; `ui/CodeEditor.tsx`'s `CodeLanguage`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CodeLanguage {
    Json,
    JsonTemplate,
    Yaml,
    Javascript,
    /// A flow block's script: JavaScript with TypeScript's types.
    Typescript,
    /// A flow block's query: JSONata with Postman's functions.
    Fql,
    Xml,
    /// A SQL request's query, with its `{{tokens}}` painted (record 131).
    Sql,
    Shell,
    Text,
}

impl CodeLanguage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::JsonTemplate => "json-template",
            Self::Yaml => "yaml",
            Self::Javascript => "javascript",
            Self::Typescript => "typescript",
            Self::Fql => "fql",
            Self::Xml => "xml",
            Self::Sql => "sql",
            Self::Shell => "shell",
            Self::Text => "text",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BodyChunk {
    pub offset: u64,
    pub next_offset: u64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BodyView {
    pub handle: String,
    pub byte_length: u64,
    pub content_type: Option<String>,
    /// Contiguous and ascending: `chunks[n].next_offset == chunks[n + 1].offset`, always.
    pub chunks: Vec<BodyChunk>,
}

/// The view a `response-body` event alone supports. An untruncated preview is the body, so the
/// small case never calls the engine; a truncated one is dropped, since its byte length is
/// unknowable here and a view that cannot state its `next_offset` cannot be appended to.
pub fn seed_view(body: &ResponseBody) -> BodyView {
    let chunks = if body.truncated {
        Vec::new()
    } else {
        vec![BodyChunk {
            offset: START_OF_BODY,
            next_offset: body.byte_length,
            text: body.preview.clone(),
        }]
    };
    BodyView {
        handle: body.handle.clone(),
        byte_length: body.byte_length,
        content_type: body.content_type.clone(),
        chunks,
    }
}

/// Fold one window in: appended when it continues the last chunk exactly, otherwise it becomes the
/// whole view. An empty window (asking past the end) hands the view back untouched, so a reader
/// parked at the bottom cannot spin.
pub fn extend_view(mut view: BodyView, window: BodyWindow) -> BodyView {
    if window.next_offset <= window.offset {
        return view;
    }
    let appended = view.chunks.last().is_some_and(|last| window.offset == last.next_offset);
    let chunk = BodyChunk {
        offset: window.offset,
        next_offset: window.next_offset,
        text: window.text,
    };
    if appended {
        view.chunks.push(chunk);
        trim(&mut view.chunks);
    } else {
        view.chunks = vec![chunk];
    }
    // The head is the authority on the length, and the window carries it for free.
    view.byte_length = window.byte_length;
    view
}

/// Over the cap the view keeps only the newest window: a page turn resets the scroll, where text
/// vanishing off the top would silently move everything the reader is looking at.
fn trim(chunks: &mut Vec<BodyChunk>) {
    if span(chunks) > VIEWER_RETAINED_BYTES
        && let Some(last) = chunks.pop()
    {
        *chunks = vec![last];
    }
}

fn span(chunks: &[BodyChunk]) -> u64 {
    match (chunks.first(), chunks.last()) {
        (Some(first), Some(last)) => last.next_offset - first.offset,
        _ => 0,
    }
}

pub fn view_text(view: &BodyView) -> String {
    view.chunks.iter().map(|chunk| chunk.text.as_str()).collect()
}

pub fn view_start(view: &BodyView) -> u64 {
    view.chunks.first().map_or(START_OF_BODY, |chunk| chunk.offset)
}

pub fn view_end(view: &BodyView) -> u64 {
    view.chunks.last().map_or(START_OF_BODY, |chunk| chunk.next_offset)
}

/// How many bytes of the body the view is holding on to. The number the memory test watches.
pub fn retained_bytes(view: &BodyView) -> u64 {
    span(&view.chunks)
}

/// True when the view is the entire body, so no strip and no paging controls are needed.
pub fn is_whole(view: &BodyView) -> bool {
    view_start(view) == START_OF_BODY && view_end(view) >= view.byte_length
}

pub fn is_empty(view: &BodyView) -> bool {
    view.chunks.is_empty()
}

/// Where the reader can go. `Next` is the only one the viewport triggers on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BodyMove {
    Next,
    Previous,
    Start,
    End,
}

/// The offset to ask the engine for, or `None` when the move would not move. `Next` is
/// `view_end`, on a codepoint boundary by construction, so it appends; the rest are jumps.
pub fn request_offset(view: &BodyView, movement: BodyMove) -> Option<u64> {
    let start = view_start(view);
    let end = view_end(view);
    match movement {
        BodyMove::Next => (end < view.byte_length).then_some(end),
        BodyMove::Previous => (start > START_OF_BODY).then(|| start.saturating_sub(BODY_WINDOW_BYTES)),
        BodyMove::Start => (start > START_OF_BODY).then_some(START_OF_BODY),
        BodyMove::End => (end < view.byte_length).then(|| view.byte_length.saturating_sub(BODY_WINDOW_BYTES)),
    }
}

/// The window to fetch so a search hit lands in view with a little context above it.
pub fn offset_for_match(found: &BodyMatch) -> u64 {
    found.offset.saturating_sub(MATCH_LEAD_BYTES)
}

/// How many engine hits the find bar asks for: the engine's default, restated so the bar can ask
/// for one more and learn whether there were more than it will count.
pub const REMOTE_FIND_CAP: u64 = 500;

/// Where the find bar's hits come from: the document on screen, or the engine's copy of the body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FindSource {
    Local,
    Remote,
}

/// Only a window into a larger raw body asks the engine; a pretty-printed body is searched where
/// it is read, because the engine's offsets point into the raw bytes.
pub fn find_source(view: &BodyView, pretty: bool) -> FindSource {
    if pretty || is_whole(view) {
        FindSource::Local
    } else {
        FindSource::Remote
    }
}

/// How many bytes `text` is as UTF-8: the length of an engine hit on it.
pub fn utf8_length(text: &str) -> u64 {
    text.len() as u64
}

/// The document position, in UTF-16 code units, of a byte offset; `None` when no chunk holds it.
fn char_offset(view: &BodyView, byte: u64) -> Option<usize> {
    let mut before = 0;
    for chunk in &view.chunks {
        if (chunk.offset..=chunk.next_offset).contains(&byte) {
            let mut at = chunk.offset;
            let mut index = 0;
            for character in chunk.text.chars() {
                if at >= byte {
                    break;
                }
                at += character.len_utf8() as u64;
                index += character.len_utf16();
            }
            return Some(before + index);
        }
        before += utf16_len(&chunk.text);
    }
    None
}

/// A document range in UTF-16 code units, which is what CodeMirror positions are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CharRange {
    pub from: usize,
    pub to: usize,
}

/// Where an engine hit sits in the document on screen, or `None` when its window is not loaded.
/// Counts UTF-8 widths from the chunk's engine-given start, exact for any body that decodes
/// cleanly; past an invalid byte (decoded to a three-byte U+FFFD) a hit lands a little late.
pub fn char_range(view: &BodyView, byte_offset: u64, byte_length: u64) -> Option<CharRange> {
    let from = char_offset(view, byte_offset)?;
    let to = char_offset(view, byte_offset + byte_length)?;
    Some(CharRange { from, to })
}

/// Above the format limit the viewer drops to plain text: a syntax tree over 50MB is what freezes
/// a renderer, not the bytes.
pub fn is_highlightable(view: &BodyView) -> bool {
    view.byte_length <= BODY_FORMAT_LIMIT_BYTES
}

/// Substring rather than exact match, because a content type carries a charset and a suffix.
const CONTENT_TYPE_LANGUAGE: [(&str, CodeLanguage); 7] = [
    ("json", CodeLanguage::Json),
    ("yaml", CodeLanguage::Yaml),
    ("yml", CodeLanguage::Yaml),
    ("xml", CodeLanguage::Xml),
    ("html", CodeLanguage::Xml),
    ("javascript", CodeLanguage::Javascript),
    ("ecmascript", CodeLanguage::Javascript),
];

/// UTF-16 code units of the sample the sniff reads.
const SNIFF_CHARS: usize = 64;
const JSON_OPENERS: [char; 2] = ['{', '['];
const XML_OPENER: char = '<';
const PLAIN_TEXT: CodeLanguage = CodeLanguage::Text;

/// What language to hand the editor. The content type decides when it says anything useful; a
/// body with none is sniffed off its first characters.
pub fn language_for(content_type: Option<&str>, sample: &str) -> CodeLanguage {
    if let Some(content_type) = content_type {
        let lowered = content_type.to_lowercase();
        if let Some((_, language)) = CONTENT_TYPE_LANGUAGE.iter().find(|(hint, _)| lowered.contains(hint)) {
            return *language;
        }
    }
    match js_trim_start(utf16_prefix(sample, SNIFF_CHARS)).chars().next() {
        Some(first) if JSON_OPENERS.contains(&first) => CodeLanguage::Json,
        Some(XML_OPENER) => CodeLanguage::Xml,
        _ => PLAIN_TEXT,
    }
}

/// The language the viewer actually uses: plain text once the body is too large.
pub fn viewer_language(view: &BodyView, sample: &str) -> CodeLanguage {
    if is_highlightable(view) {
        language_for(view.content_type.as_deref(), sample)
    } else {
        PLAIN_TEXT
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormatAvailability {
    pub allowed: bool,
    /// Empty when allowed. Otherwise the tooltip on the disabled toggle.
    pub reason: String,
}

/// Whether preman pretty-prints this body, and what to say when it does not. One predicate for
/// both the format-on-arrival and the toggle, so the toggle is never offered yet unlit.
pub fn format_availability(view: &BodyView, sample: &str) -> FormatAvailability {
    if view.byte_length > BODY_FORMAT_LIMIT_BYTES {
        return FormatAvailability {
            allowed: false,
            reason: format!(
                "Too large to pretty-print ({}). The limit is {}. Search it instead.",
                format_bytes(view.byte_length),
                format_bytes(BODY_FORMAT_LIMIT_BYTES)
            ),
        };
    }
    if language_for(view.content_type.as_deref(), sample) != CodeLanguage::Json {
        return FormatAvailability {
            allowed: false,
            reason: "Only JSON is pretty-printed.".to_owned(),
        };
    }
    FormatAvailability {
        allowed: true,
        reason: String::new(),
    }
}

/// The largest body Copy fetches whole; past it the reader wants a file, not the clipboard.
pub const BODY_COPY_LIMIT_BYTES: u64 = 16 * 1024 * 1024;

/// Where the text Copy writes comes from: what is already in the editor, every byte fetched from
/// the engine, or a refusal whose reason is the tooltip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CopySource {
    Held { text: String },
    Fetch { length: u64 },
    Refused { reason: String },
}

pub fn copy_source(view: &BodyView, formatted: Option<&str>) -> CopySource {
    if let Some(formatted) = formatted {
        return CopySource::Held {
            text: formatted.to_owned(),
        };
    }
    if is_whole(view) {
        return CopySource::Held { text: view_text(view) };
    }
    if view.byte_length > BODY_COPY_LIMIT_BYTES {
        return CopySource::Refused {
            reason: format!(
                "Too large to copy ({}). The limit is {}.",
                format_bytes(view.byte_length),
                format_bytes(BODY_COPY_LIMIT_BYTES)
            ),
        };
    }
    CopySource::Fetch {
        length: view.byte_length,
    }
}

const BYTE_UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
const BYTES_PER_UNIT: f64 = 1024.0;
const BYTE_PRECISION: usize = 1;
const FIRST_UNIT: usize = 0;
const LAST_UNIT: usize = BYTE_UNITS.len() - 1;

pub fn format_bytes(bytes: u64) -> String {
    let mut value = bytes as f64;
    let mut unit = FIRST_UNIT;
    while value >= BYTES_PER_UNIT && unit < LAST_UNIT {
        value /= BYTES_PER_UNIT;
        unit += 1;
    }
    let shown = if unit == FIRST_UNIT {
        js_number(value)
    } else {
        to_fixed(value, BYTE_PRECISION)
    };
    format!("{shown} {}", BYTE_UNITS[unit])
}

#[cfg(test)]
mod tests {
    //! The engine's `BodyStore` is TypeScript; `TestStore` ports the parts these tests drive
    //! (`publish`, `window`, `search`, `format`) so windows are aligned the way the engine aligns
    //! them rather than written by hand.

    use super::*;
    use crate::model::format::stringify_pretty;

    const MEGABYTE: u64 = 1024 * 1024;
    const HUGE_BODY_BYTES: u64 = 50 * MEGABYTE;
    const COPIED_BODY_BYTES: u64 = 2 * MEGABYTE;
    /// Multi-byte on purpose: a window that split a codepoint would decode to replacement characters.
    const ITEM: &str = r#"{"id":1,"name":"café"}"#;
    const TRUNCATED_JSON_ITEMS: usize = 20_000;
    const JSON_TYPE: &str = "application/json";
    const TEXT_TYPE: &str = "text/plain";
    const START: u64 = 0;
    const MAX_ALIGNMENT_SHORTFALL: u64 = 3;
    const SMALL_BODY: &str = r#"{"ok":true}"#;
    const ONE_REQUEST: u64 = 1;
    const SEARCHED_ASCII: &str = r#""name""#;
    const SEARCHED_MULTI_BYTE: &str = r#"café"}"#;
    const LINED_BODY_BYTES: u64 = 2 * MEGABYTE;
    const LATER_HIT: usize = 300;

    /// Core's constants, restated for the double.
    const PREVIEW_BYTES: u64 = 256 * 1024;
    const HANDLE: &str = "body-1";

    struct TestStore {
        bytes: Vec<u8>,
        content_type: String,
    }

    fn is_continuation(byte: Option<&u8>) -> bool {
        byte.is_some_and(|byte| byte & 0b1100_0000 == 0b1000_0000)
    }

    impl TestStore {
        /// `Buffer.alloc(bytes, fill)`: the fill repeated, cut at the length wherever it falls.
        fn filled(bytes: u64, fill: &str, content_type: &str) -> Self {
            Self {
                bytes: fill.bytes().cycle().take(bytes as usize).collect(),
                content_type: content_type.to_owned(),
            }
        }

        fn from(text: &str, content_type: &str) -> Self {
            Self {
                bytes: text.as_bytes().to_vec(),
                content_type: content_type.to_owned(),
            }
        }

        fn length(&self) -> u64 {
            self.bytes.len() as u64
        }

        fn publish(&self) -> ResponseBody {
            let first = self.window(0, PREVIEW_BYTES);
            ResponseBody {
                handle: HANDLE.to_owned(),
                byte_length: self.length(),
                content_type: Some(self.content_type.clone()),
                preview: first.text,
                truncated: !first.eof,
            }
        }

        fn window(&self, offset: u64, length: u64) -> BodyWindow {
            let total = self.bytes.len();
            let mut start = (offset as usize).min(total);
            while start < total && is_continuation(self.bytes.get(start)) {
                start += 1;
            }
            let wanted = (start + length as usize).min(total);
            let mut end = wanted;
            if end < total {
                while end > 0 && is_continuation(self.bytes.get(end)) {
                    end -= 1;
                }
            }
            BodyWindow {
                text: String::from_utf8_lossy(&self.bytes[start..end]).into_owned(),
                offset: start as u64,
                next_offset: end as u64,
                byte_length: total as u64,
                eof: end >= total,
            }
        }

        fn search(&self, query: &str, limit: usize) -> Vec<BodyMatch> {
            let needle = query.as_bytes();
            let mut matches = Vec::new();
            let mut from = 0;
            while matches.len() < limit {
                let Some(at) = self.bytes[from..]
                    .windows(needle.len())
                    .position(|candidate| candidate == needle)
                else {
                    break;
                };
                let at = from + at;
                matches.push(BodyMatch {
                    offset: at as u64,
                    line: 0,
                    preview: String::new(),
                });
                from = at + needle.len().max(1);
            }
            matches
        }

        fn format(&self) -> Result<String, String> {
            if self.length() > BODY_FORMAT_LIMIT_BYTES {
                return Err(format!(
                    "this response is too large to pretty-print ({} bytes)",
                    self.length()
                ));
            }
            let text = String::from_utf8_lossy(&self.bytes).into_owned();
            Ok(serde_json::from_str(&text).map_or(text, |value| stringify_pretty(&value)))
        }
    }

    struct Walked {
        view: BodyView,
        windows: u64,
        peak_bytes: u64,
        peak_chars: usize,
        limit: u64,
    }

    /// Walk the whole body the way the pane does: ask for `Next`, fold it in, repeat.
    fn walk(view: BodyView, store: &TestStore) -> Walked {
        let mut current = view;
        let mut windows = 0;
        let mut peak_bytes = 0;
        let mut peak_chars = 0;
        let limit = current
            .byte_length
            .div_ceil(BODY_WINDOW_BYTES - MAX_ALIGNMENT_SHORTFALL);
        while let Some(offset) = request_offset(&current, BodyMove::Next) {
            current = extend_view(current, store.window(offset, BODY_WINDOW_BYTES));
            windows += 1;
            peak_bytes = peak_bytes.max(retained_bytes(&current));
            peak_chars = peak_chars.max(current.chunks.iter().map(|chunk| utf16_len(&chunk.text)).sum());
            assert!(windows <= limit, "the walk did not terminate after {windows} windows");
        }
        Walked {
            view: current,
            windows,
            peak_bytes,
            peak_chars,
            limit,
        }
    }

    fn utf16_slice(text: &str, range: CharRange) -> String {
        let units: Vec<u16> = text.encode_utf16().collect();
        String::from_utf16_lossy(&units[range.from..range.to])
    }

    #[test]
    fn given_fifty_megabyte_body_when_viewed_then_renderer_memory_stays_flat() {
        let store = TestStore::filled(HUGE_BODY_BYTES, &format!("{ITEM},"), JSON_TYPE);
        let publication = store.publish();
        assert!(publication.truncated);

        let seed = seed_view(&publication);
        assert!(is_empty(&seed));
        assert!(!is_whole(&seed));

        let walked = walk(seed, &store);
        assert_eq!(view_end(&walked.view), HUGE_BODY_BYTES);
        assert!(walked.windows > HUGE_BODY_BYTES / BODY_WINDOW_BYTES - ONE_REQUEST);
        assert!(walked.windows <= walked.limit);
        assert!(walked.peak_bytes <= VIEWER_RETAINED_BYTES);
        assert!(walked.peak_chars as u64 <= VIEWER_RETAINED_BYTES);
        assert!(retained_bytes(&walked.view) <= VIEWER_RETAINED_BYTES);
    }

    #[test]
    fn given_untruncated_preview_when_seeded_then_the_view_is_the_whole_body_without_asking_the_engine() {
        let publication = TestStore::from(SMALL_BODY, JSON_TYPE).publish();
        let view = seed_view(&publication);
        assert!(!publication.truncated);
        assert!(is_whole(&view));
        assert_eq!(request_offset(&view, BodyMove::Next), None);
        assert_eq!(request_offset(&view, BodyMove::Previous), None);
    }

    #[test]
    fn given_window_that_does_not_continue_the_view_when_folded_then_it_replaces_rather_than_splices() {
        let store = TestStore::filled(HUGE_BODY_BYTES, &format!("{ITEM},"), JSON_TYPE);
        let publication = store.publish();
        let first = extend_view(seed_view(&publication), store.window(START, BODY_WINDOW_BYTES));
        let next = view_end(&first);
        let appended = extend_view(first, store.window(next, BODY_WINDOW_BYTES));
        assert_eq!(appended.chunks.len(), 2);
        for pair in appended.chunks.windows(2) {
            assert_eq!(pair[1].offset, pair[0].next_offset);
        }

        let jumped = extend_view(appended, store.window(HUGE_BODY_BYTES / 2, BODY_WINDOW_BYTES));
        assert_eq!(jumped.chunks.len(), 1);
        assert!(jumped.chunks[0].offset >= HUGE_BODY_BYTES / 2);
    }

    #[test]
    fn given_offset_past_the_end_when_folded_then_the_empty_window_changes_nothing() {
        let store = TestStore::from(SMALL_BODY, JSON_TYPE);
        let publication = store.publish();
        let view = seed_view(&publication);
        let again = extend_view(view.clone(), store.window(publication.byte_length, BODY_WINDOW_BYTES));
        assert_eq!(again, view);
    }

    #[test]
    fn given_search_hit_when_jumping_to_it_then_the_window_starts_before_the_match() {
        let store = TestStore::filled(HUGE_BODY_BYTES, &format!("{ITEM},"), JSON_TYPE);
        let matches = store.search("café", 1);
        let found = &matches[0];
        let offset = offset_for_match(found);
        let window = store.window(offset, BODY_WINDOW_BYTES);
        assert!(offset <= found.offset);
        assert!(window.offset <= found.offset);
        assert!(window.next_offset > found.offset);
    }

    /// Jump to a hit the way the find bar does, and say where it landed on screen.
    fn land_on(query: &str, hit: usize) -> (BodyView, Option<CharRange>) {
        let store = TestStore::filled(LINED_BODY_BYTES, &format!("{ITEM},\n"), JSON_TYPE);
        let publication = store.publish();
        let matches = store.search(query, hit + 1);
        let found = &matches[hit];
        let view = extend_view(
            seed_view(&publication),
            store.window(offset_for_match(found), BODY_WINDOW_BYTES),
        );
        let range = char_range(&view, found.offset, utf8_length(query));
        (view, range)
    }

    #[test]
    fn given_ascii_hit_when_mapped_onto_the_window_then_the_range_covers_the_query() {
        let (view, range) = land_on(SEARCHED_ASCII, LATER_HIT);
        let range = range.expect("a range");
        assert_eq!(utf16_slice(&view_text(&view), range), SEARCHED_ASCII);
    }

    #[test]
    fn given_hit_after_multi_byte_text_when_mapped_onto_the_window_then_bytes_and_characters_do_not_drift() {
        let (view, range) = land_on(SEARCHED_MULTI_BYTE, LATER_HIT);
        let range = range.expect("a range");
        assert_eq!(utf16_slice(&view_text(&view), range), SEARCHED_MULTI_BYTE);
    }

    #[test]
    fn given_astral_text_when_mapped_then_positions_are_utf16_units() {
        let view = BodyView {
            handle: HANDLE.to_owned(),
            byte_length: 9,
            content_type: None,
            chunks: vec![BodyChunk {
                offset: 0,
                next_offset: 9,
                text: "😀a😀".to_owned(),
            }],
        };
        assert_eq!(char_range(&view, 4, 1), Some(CharRange { from: 2, to: 3 }));
        assert_eq!(utf8_length("😀a"), 5);
    }

    #[test]
    fn given_hit_outside_the_retained_window_when_mapped_then_there_is_no_range() {
        let (view, _) = land_on(SEARCHED_ASCII, LATER_HIT);
        assert_eq!(char_range(&view, LINED_BODY_BYTES - ONE_REQUEST, ONE_REQUEST), None);
    }

    #[test]
    fn given_pretty_printed_body_when_choosing_where_to_find_then_the_document_on_screen_is_searched() {
        let (view, _) = land_on(SEARCHED_ASCII, LATER_HIT);
        assert_eq!(find_source(&view, true), FindSource::Local);
    }

    #[test]
    fn given_windowed_raw_body_when_choosing_where_to_find_then_the_engine_is_searched() {
        let (view, _) = land_on(SEARCHED_ASCII, LATER_HIT);
        let publication = TestStore::from(SMALL_BODY, JSON_TYPE).publish();
        assert_eq!(find_source(&view, false), FindSource::Remote);
        assert_eq!(find_source(&seed_view(&publication), false), FindSource::Local);
    }

    #[test]
    fn given_whole_raw_body_when_copied_then_the_held_text_is_the_body() {
        let publication = TestStore::from(SMALL_BODY, JSON_TYPE).publish();
        assert_eq!(
            copy_source(&seed_view(&publication), None),
            CopySource::Held {
                text: SMALL_BODY.to_owned()
            }
        );
    }

    #[test]
    fn given_pretty_printed_body_when_copied_then_what_is_on_screen_is_copied() {
        let store = TestStore::from(SMALL_BODY, JSON_TYPE);
        let pretty = store.format().expect("small enough to format");
        assert_eq!(
            copy_source(&seed_view(&store.publish()), Some(&pretty)),
            CopySource::Held { text: pretty.clone() }
        );
    }

    #[test]
    fn given_windowed_body_when_copied_then_every_byte_is_fetched_and_not_just_the_window() {
        let store = TestStore::filled(COPIED_BODY_BYTES, &format!("{ITEM},"), TEXT_TYPE);
        let view = extend_view(seed_view(&store.publish()), store.window(START, BODY_WINDOW_BYTES));
        assert!(!is_whole(&view));

        let source = copy_source(&view, None);
        assert_eq!(
            source,
            CopySource::Fetch {
                length: COPIED_BODY_BYTES
            }
        );
        let CopySource::Fetch { length } = source else {
            unreachable!("asserted above");
        };
        let whole = store.window(START, length);
        assert!(whole.eof);
        assert_eq!(whole.text.len() as u64, COPIED_BODY_BYTES);
    }

    #[test]
    fn given_body_above_copy_limit_when_copied_then_it_is_refused_with_reason() {
        let publication = TestStore::filled(HUGE_BODY_BYTES, &format!("{ITEM},"), TEXT_TYPE).publish();
        const { assert!(HUGE_BODY_BYTES > BODY_COPY_LIMIT_BYTES) };
        match copy_source(&seed_view(&publication), None) {
            CopySource::Refused { reason } => {
                assert!(reason.contains("Too large to copy"));
                assert_eq!(reason, "Too large to copy (50.0 MB). The limit is 16.0 MB.");
            }
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    #[test]
    fn given_body_above_format_limit_when_pretty_print_requested_then_toggle_is_disabled_with_reason() {
        let store = TestStore::filled(HUGE_BODY_BYTES, &format!("{ITEM},"), JSON_TYPE);
        let view = seed_view(&store.publish());
        let availability = format_availability(&view, SMALL_BODY);
        assert!(!availability.allowed);
        assert!(availability.reason.contains("Too large"));
        assert!(availability.reason.contains("MB"));
        assert!(store.format().is_err());
        assert!(view.byte_length > BODY_FORMAT_LIMIT_BYTES);
        assert!(!is_highlightable(&view));
        assert_eq!(viewer_language(&view, SMALL_BODY), CodeLanguage::Text);
    }

    #[test]
    fn given_small_json_body_when_asked_then_the_toggle_is_offered_and_the_engine_agrees() {
        let store = TestStore::from(SMALL_BODY, JSON_TYPE);
        let view = seed_view(&store.publish());
        assert!(format_availability(&view, &view_text(&view)).allowed);
        assert!(store.format().expect("formats").contains('\n'));
    }

    #[test]
    fn given_truncated_json_body_when_seeded_then_it_is_formatted_on_arrival_without_waiting_for_bytes() {
        let json = format!("[{}]", vec![ITEM; TRUNCATED_JSON_ITEMS].join(","));
        let store = TestStore::from(&json, JSON_TYPE);
        let publication = store.publish();
        let view = seed_view(&publication);
        assert!(publication.truncated);
        assert!(publication.byte_length < BODY_FORMAT_LIMIT_BYTES);
        assert!(is_empty(&view));
        assert_eq!(view_text(&view), "");
        assert!(format_availability(&view, &view_text(&view)).allowed);
        assert!(store.format().expect("formats").contains('\n'));
    }

    #[test]
    fn given_non_json_body_when_asked_then_the_toggle_says_why_it_is_not_offered() {
        let publication = TestStore::from(SMALL_BODY, TEXT_TYPE).publish();
        let availability = format_availability(&seed_view(&publication), "plain words");
        assert!(!availability.allowed);
        assert!(availability.reason.contains("JSON"));
    }

    #[test]
    fn given_no_content_type_when_choosing_a_language_then_the_body_is_sniffed() {
        assert_eq!(language_for(None, r#"  {"ok":true}"#), CodeLanguage::Json);
        assert_eq!(language_for(None, "<html></html>"), CodeLanguage::Xml);
        assert_eq!(language_for(None, "just words"), CodeLanguage::Text);
        assert_eq!(
            language_for(Some("application/vnd.acme+json; charset=utf-8"), ""),
            CodeLanguage::Json
        );
    }

    #[test]
    fn given_byte_counts_when_formatted_then_they_read_as_the_typescript_prints_them() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(1023), "1023 B");
        assert_eq!(format_bytes(1024), "1.0 KB");
        assert_eq!(format_bytes(1536), "1.5 KB");
        assert_eq!(format_bytes(2 * MEGABYTE), "2.0 MB");
        assert_eq!(format_bytes(5 * 1024 * MEGABYTE * 1024), "5120.0 GB");
    }

    #[test]
    fn given_a_view_mid_body_when_moving_then_each_move_names_its_offset() {
        let store = TestStore::filled(COPIED_BODY_BYTES, "abcd", TEXT_TYPE);
        let middle = COPIED_BODY_BYTES / 2;
        let view = extend_view(seed_view(&store.publish()), store.window(middle, BODY_WINDOW_BYTES));
        assert_eq!(request_offset(&view, BodyMove::Next), Some(middle + BODY_WINDOW_BYTES));
        assert_eq!(
            request_offset(&view, BodyMove::Previous),
            Some(middle - BODY_WINDOW_BYTES)
        );
        assert_eq!(request_offset(&view, BodyMove::Start), Some(START));
        assert_eq!(
            request_offset(&view, BodyMove::End),
            Some(COPIED_BODY_BYTES - BODY_WINDOW_BYTES)
        );
    }
}
