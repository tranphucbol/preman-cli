//! `http/sse.ts`: the incremental `text/event-stream` reader.

/// `SseFrame`: one dispatched server-sent event.
#[derive(Debug, Clone, PartialEq)]
pub struct SseFrame {
    /// 1-based, in dispatch order.
    pub seq: u64,
    /// Wall clock at the chunk that completed the frame, supplied by the caller.
    pub at: f64,
    /// The `event:` field, empty when the stream did not send one.
    pub event: String,
    /// The `data:` lines, joined by newlines.
    pub data: String,
    /// The last `id:` seen at or before this frame.
    pub id: String,
}

const EVENT_STREAM_TYPE: &str = "text/event-stream";
const BOM: char = '\u{FEFF}';
const REPLACEMENT: char = '\u{FFFD}';

/// `isEventStream`: parameters ignored, the media type compared case-insensitively.
pub fn is_event_stream(content_type: Option<&str>) -> bool {
    let media = content_type.unwrap_or("").split(';').next().unwrap_or("");
    super::headers::js_trim(media).to_lowercase() == EVENT_STREAM_TYPE
}

/// Node's `StringDecoder("utf8")`: holds an incomplete trailing sequence until the next
/// chunk, and replaces each maximal invalid subpart with U+FFFD.
#[derive(Debug, Default, Clone)]
pub struct Utf8Decoder {
    held: Vec<u8>,
}

impl Utf8Decoder {
    pub fn write(&mut self, chunk: &[u8]) -> String {
        self.held.extend_from_slice(chunk);
        let bytes = std::mem::take(&mut self.held);
        let mut out = String::with_capacity(bytes.len());
        let mut rest = bytes.as_slice();
        loop {
            match std::str::from_utf8(rest) {
                Ok(text) => {
                    out.push_str(text);
                    break;
                }
                Err(error) => {
                    let (valid, after) = rest.split_at(error.valid_up_to());
                    out.push_str(std::str::from_utf8(valid).unwrap_or_default());
                    match error.error_len() {
                        Some(len) => {
                            out.push(REPLACEMENT);
                            rest = &after[len..];
                        }
                        None => {
                            self.held = after.to_vec();
                            break;
                        }
                    }
                }
            }
        }
        out
    }

    pub fn end(&mut self) -> String {
        if self.held.is_empty() {
            String::new()
        } else {
            self.held.clear();
            REPLACEMENT.to_string()
        }
    }
}

/// `SseParser`: survives every chunk boundary - mid-frame, mid-line, mid-CRLF, mid-codepoint.
#[derive(Debug, Default, Clone)]
pub struct SseParser {
    decoder: Utf8Decoder,
    pending: String,
    /// How much of `pending` is known to hold no line terminator.
    scanned: usize,
    started: bool,
    event: String,
    data: Vec<String>,
    id: String,
    seq: u64,
}

impl SseParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Read one chunk, returning whatever frames it completed.
    pub fn push(&mut self, chunk: &[u8], at: f64) -> Vec<SseFrame> {
        let text = self.decoder.write(chunk);
        self.consume(&text, at, false)
    }

    /// A chunk that is already text: `StringDecoder.write` hands a string back untouched,
    /// leaving any bytes it holds for the next buffer.
    pub fn push_text(&mut self, text: &str, at: f64) -> Vec<SseFrame> {
        self.consume(text, at, false)
    }

    /// Close the stream. An unterminated last block is dispatched, not discarded: nothing
    /// reconnects here to see it again.
    pub fn end(&mut self, at: f64) -> Vec<SseFrame> {
        let text = self.decoder.end();
        let mut frames = self.consume(&text, at, true);
        if !self.pending.is_empty() {
            let line = std::mem::take(&mut self.pending);
            frames.extend(self.line(&line, at));
            self.scanned = 0;
        }
        frames.extend(self.dispatch(at));
        frames
    }

    fn consume(&mut self, text: &str, at: f64, last: bool) -> Vec<SseFrame> {
        let text = self.trim_bom(text);
        self.pending.push_str(text);
        let mut frames = Vec::new();
        for line in self.lines(last) {
            frames.extend(self.line(&line, at));
        }
        frames
    }

    /// Only the very first character of the whole stream can be a byte order mark.
    fn trim_bom<'a>(&mut self, text: &'a str) -> &'a str {
        if self.started || text.is_empty() {
            return text;
        }
        self.started = true;
        text.strip_prefix(BOM).unwrap_or(text)
    }

    fn lines(&mut self, last: bool) -> Vec<String> {
        let bytes = self.pending.as_bytes();
        let mut lines = Vec::new();
        let mut start = 0;
        let mut index = self.scanned;
        while index < bytes.len() {
            let byte = bytes[index];
            if byte != b'\r' && byte != b'\n' {
                index += 1;
                continue;
            }
            // A CR at the very end may be the first half of a CRLF still in flight.
            if byte == b'\r' && index == bytes.len() - 1 && !last {
                break;
            }
            let width = if byte == b'\r' && bytes.get(index + 1) == Some(&b'\n') {
                2
            } else {
                1
            };
            lines.push(self.pending[start..index].to_string());
            index += width;
            start = index;
        }
        self.pending.drain(..start);
        self.scanned = index - start;
        lines
    }

    fn line(&mut self, line: &str, at: f64) -> Option<SseFrame> {
        if line.is_empty() {
            return self.dispatch(at);
        }
        // A comment: keep-alives arrive as `: ping`.
        if line.starts_with(':') {
            return None;
        }
        let (field, raw) = line.split_once(':').unwrap_or((line, ""));
        let value = raw.strip_prefix(' ').unwrap_or(raw);
        match field {
            "event" => self.event = value.to_string(),
            "data" => self.data.push(value.to_string()),
            "id" if !value.contains('\u{0}') => self.id = value.to_string(),
            // `retry` sets a reconnection delay, and preman never reconnects.
            _ => {}
        }
        None
    }

    fn dispatch(&mut self, at: f64) -> Option<SseFrame> {
        if self.data.is_empty() {
            // A block with no data dispatches nothing, but still spends the type it named.
            self.event.clear();
            return None;
        }
        self.seq += 1;
        let frame = SseFrame {
            seq: self.seq,
            at,
            event: std::mem::take(&mut self.event),
            data: std::mem::take(&mut self.data).join("\n"),
            id: self.id.clone(),
        };
        Some(frame)
    }
}
