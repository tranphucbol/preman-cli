//! Where the comments are in an authored body, and the body with them (and its `{{tokens}}`)
//! masked out. Port of `packages/desktop/src/renderer/model/comments.ts`, plus `maskTemplates`,
//! `maskAuthored` and `MASK_LIMIT_CHARS` from `ui/template.ts`.
//!
//! A second copy of core's `json/comments.ts` because the renderer may not import the engine.
//! Not a JSON parser: `"` opens and closes a string and a backslash escapes what follows, which is
//! exactly enough to tell a comment from a `//` inside a URL.

#![allow(dead_code, reason = "the panes that read it land in the same round")]

use std::ops::Range;

/// Shared with the comment commands, so what `Cmd+/` writes is what this scanner recognises.
pub const LINE_COMMENT: &str = "//";
pub const BLOCK_OPEN: &str = "/*";
pub const BLOCK_CLOSE: &str = "*/";
const QUOTE: u8 = b'"';
const BACKSLASH: u8 = b'\\';
const LINE_BREAK: char = '\n';
const SPACE: char = ' ';

/// Past this many characters a document is not one somebody typed a token into, so masking (and
/// the beautifier, which validates through the mask) declines.
pub const MASK_LIMIT_CHARS: usize = 256 * 1024;
/// `{{}}` is the shortest match at four characters, so `0.` always has two digits to spare.
const MASK_LEAD: &str = "0.";
const MASK_DIGIT: char = '0';
const TOKEN_OPEN: &str = "{{";
const TOKEN_CLOSE: &str = "}}";

/// Half-open, in UTF-16 code units: CodeMirror's document positions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommentRange {
    pub from: usize,
    pub to: usize,
}

/// Every comment in `text` as byte ranges, in document order. A line comment stops before its
/// newline; an unterminated block comment runs to the end of the document.
pub(crate) fn comment_spans(text: &str) -> Vec<Range<usize>> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut at = 0;
    let mut in_string = false;
    while at < bytes.len() {
        let byte = bytes[at];
        if in_string {
            if byte == BACKSLASH {
                at = next_char(text, at + 1);
                continue;
            }
            if byte == QUOTE {
                in_string = false;
            }
            at += 1;
            continue;
        }
        if byte == QUOTE {
            in_string = true;
            at += 1;
            continue;
        }
        let rest = &text[at..];
        if rest.starts_with(LINE_COMMENT) {
            let to = rest.find(LINE_BREAK).map_or(text.len(), |end| at + end);
            found.push(at..to);
            at = to;
            continue;
        }
        if rest.starts_with(BLOCK_OPEN) {
            let to = text[at + BLOCK_OPEN.len()..]
                .find(BLOCK_CLOSE)
                .map_or(text.len(), |end| at + BLOCK_OPEN.len() + end + BLOCK_CLOSE.len());
            found.push(at..to);
            at = to;
            continue;
        }
        at += 1;
    }
    found
}

/// The boundary after the character starting at `at` (or `at` itself past the end).
fn next_char(text: &str, at: usize) -> usize {
    text.get(at..)
        .and_then(|rest| rest.chars().next())
        .map_or(at, |char| at + char.len_utf8())
}

/// Every comment in `text`, in document order, in UTF-16 positions.
pub fn comment_ranges(text: &str) -> Vec<CommentRange> {
    let spans = comment_spans(text);
    let mut ranges = Vec::with_capacity(spans.len());
    let mut byte = 0;
    let mut unit = 0;
    for span in spans {
        unit += utf16_len(&text[byte..span.start]);
        let from = unit;
        unit += utf16_len(&text[span.clone()]);
        ranges.push(CommentRange { from, to: unit });
        byte = span.end;
    }
    ranges
}

pub(crate) fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// The document with every comment blanked to spaces, line breaks kept. Length-preserving in
/// UTF-16 units (decision 023), so a position in the mask is the same position in the text.
pub fn mask_comments(text: &str) -> String {
    let spans = comment_spans(text);
    if spans.is_empty() {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for span in spans {
        out.push_str(&text[at..span.start]);
        for char in text[span.clone()].chars() {
            if char == LINE_BREAK {
                out.push(char);
            } else {
                out.extend(std::iter::repeat_n(SPACE, char.len_utf16()));
            }
        }
        at = span.end;
    }
    out.push_str(&text[at..]);
    out
}

/// Every `{{…}}` (no braces inside, empty allowed) replaced by a number as long as it is.
pub fn mask_templates(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find(TOKEN_OPEN) {
        out.push_str(&rest[..open]);
        let inner = &rest[open + TOKEN_OPEN.len()..];
        let stop = inner.find(['{', '}']).unwrap_or(inner.len());
        if inner[stop..].starts_with(TOKEN_CLOSE) {
            let token = &rest[open..open + TOKEN_OPEN.len() + stop + TOKEN_CLOSE.len()];
            out.push_str(MASK_LEAD);
            out.extend(std::iter::repeat_n(MASK_DIGIT, utf16_len(token) - MASK_LEAD.len()));
            rest = &rest[open + token.len()..];
        } else {
            // No match starting here: the scan resumes one character on, as a global regex does.
            out.push('{');
            rest = &rest[open + 1..];
        }
    }
    out.push_str(rest);
    out
}

/// Tokens first, so the slashes in `{{a//b}}` are digits before the comment scan can see them.
pub fn mask_authored(text: &str) -> String {
    mask_comments(&mask_templates(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    /// A body of the shape that opened all of this: a field commented out of a real request.
    const AUTHORED: &str = "{\n  \"amount\": \"100\",\n  // \"request_time\": \"\",\n  \"type\": \"BT_FREEZE\"\n}";

    fn parse(text: &str) -> Value {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn given_a_line_comment_when_scanned_then_the_range_stops_before_the_newline() {
        let ranges = comment_ranges(AUTHORED);
        assert_eq!(ranges.len(), 1);
        assert_eq!(&AUTHORED[ranges[0].from..ranges[0].to], "// \"request_time\": \"\",");
    }

    #[test]
    fn given_a_block_comment_when_scanned_then_the_closer_is_included() {
        assert_eq!(
            comment_ranges("{/* why */ \"a\": 1}"),
            [CommentRange { from: 1, to: 10 }]
        );
    }

    #[test]
    fn given_comment_markers_inside_a_string_when_scanned_then_nothing_is_found() {
        assert_eq!(comment_ranges(r#"{"url": "https://h//p", "note": "a /* b"}"#), []);
    }

    #[test]
    fn given_an_escaped_quote_when_scanned_then_the_string_is_still_closed() {
        let ranges = comment_ranges("{\"q\": \"say \\\"hi\\\"\",\n// dropped\n\"n\": 1}");
        assert_eq!(ranges.len(), 1);
    }

    #[test]
    fn given_an_unterminated_block_comment_when_scanned_then_it_runs_to_the_end() {
        let text = r#"{"a": 1 /* forever"#;
        assert_eq!(
            comment_ranges(text),
            [CommentRange {
                from: 8,
                to: text.len()
            }]
        );
    }

    #[test]
    fn given_no_comments_when_scanned_then_nothing_is_found() {
        assert_eq!(comment_ranges(r#"{"a": 1}"#), []);
    }

    #[test]
    fn given_comments_when_masked_then_length_and_lines_survive() {
        let masked = mask_comments(AUTHORED);
        assert_eq!(utf16_len(&masked), utf16_len(AUTHORED));
        assert_eq!(masked.split('\n').count(), AUTHORED.split('\n').count());
    }

    #[test]
    fn given_comments_when_masked_then_what_is_left_is_parseable_json() {
        assert_eq!(
            parse(&mask_comments(AUTHORED)),
            json!({ "amount": "100", "type": "BT_FREEZE" })
        );
    }

    #[test]
    fn given_no_comments_when_masked_then_the_text_is_returned_unchanged() {
        let text = r#"{"a": 1}"#;
        assert_eq!(mask_comments(text), text);
    }

    #[test]
    fn given_a_token_and_a_comment_when_masked_then_both_are_gone_and_the_rest_parses() {
        let text = "{\"id\": {{app_id}},\n// \"t\": \"\",\n\"s\": \"{{name}}\"}";
        let masked = mask_authored(text);
        assert_eq!(utf16_len(&masked), utf16_len(text));
        assert!(serde_json::from_str::<Value>(&masked).is_ok());
    }

    #[test]
    fn given_slashes_inside_a_token_when_masked_then_the_token_is_not_read_as_a_comment() {
        assert_eq!(parse(&mask_authored(r#"{"a": {{x//y}}}"#)), json!({ "a": 0.0 }));
    }

    #[test]
    fn given_a_token_inside_a_comment_when_masked_then_the_whole_line_is_blank() {
        assert_eq!(
            parse(&mask_authored("{\n// \"a\": {{x}},\n\"b\": 1}")),
            json!({ "b": 1 })
        );
    }

    // Not in the Vitest suite: UTF-16 positions past a non-ASCII character, and the regex's
    // retry one character on after a `{{` that does not close.

    #[test]
    fn given_non_ascii_before_a_comment_when_scanned_then_positions_are_utf16_units() {
        let text = "{\"é😀\": 1 // x\n}";
        assert_eq!(comment_ranges(text), [CommentRange { from: 10, to: 14 }]);
        assert_eq!(mask_comments("// 😀").encode_utf16().count(), 5);
    }

    #[test]
    fn given_an_unclosed_brace_run_when_masked_then_the_next_token_is_still_found() {
        assert_eq!(mask_templates("{{{a}}"), "{0.000");
        assert_eq!(mask_templates("{{}} {{a{b}}"), "0.00 {{a{b}}");
    }
}
