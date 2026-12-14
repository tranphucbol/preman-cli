//! Masking `{{tokens}}` so a template can be judged as JSON without resolving it (record 057).
//!
//! Each run of adjacent tokens becomes filler of the same UTF-16 length, so an offset into the
//! masked text is an offset into the author's text, as with [`crate::mask_comments`]. Inside a
//! JSON string the filler is digits. Outside one, a run standing alone as a value or a key becomes
//! a quoted string, and a run touching other literal characters (`-{{n}}`, `{{a}}00`) becomes
//! digits. The digit is `1`, never `0`, so a masked number has no leading zero.

#![forbid(unsafe_code)]

use std::ops::Range;

use crate::utf16;

const QUOTE: u16 = b'"' as u16;
const BACKSLASH: u16 = b'\\' as u16;
const SLASH: u16 = b'/' as u16;
const STAR: u16 = b'*' as u16;
const LINE_BREAK: u16 = b'\n' as u16;
const FILLER: u16 = b'1' as u16;
/// An escape and the comment delimiters are two units wide.
const PAIR: usize = 2;
const BLOCK_CLOSE: [u16; 2] = [STAR, SLASH];
/// What may sit beside a token that stands alone as a JSON value or key.
const SEPARATORS: [u8; 10] = *b" \t\n\r,:[]{}";

/// A template with its tokens masked, and where the masked runs are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateMask {
    pub text: String,
    /// The masked runs, as UTF-16 ranges in document order.
    pub tokens: Vec<Range<usize>>,
}

/// `text` with every `{{token}}` the runner would interpolate replaced by filler of the same
/// length. Comments are kept as written and their tokens are left alone: whoever parses next
/// masks or reports the comment.
pub fn mask_templates(text: &str) -> TemplateMask {
    let units = utf16::units(text);
    let found = token_spans(text);
    let mut masked = units.clone();
    let mut tokens = Vec::new();
    let mut next = 0;
    let mut index = 0;
    let mut in_string = false;
    while index < units.len() {
        while found.get(next).is_some_and(|span| span.start < index) {
            next += 1;
        }
        if let Some(span) = found.get(next).filter(|span| span.start == index) {
            let mut run = span.clone();
            next += 1;
            if !in_string {
                while let Some(after) = found.get(next).filter(|after| after.start == run.end) {
                    run.end = after.end;
                    next += 1;
                }
            }
            fill(
                &mut masked[run.clone()],
                !in_string && stands_alone(&units, &run),
            );
            index = run.end;
            tokens.push(run);
            continue;
        }
        let unit = units[index];
        if in_string {
            if unit == BACKSLASH && found.get(next).is_none_or(|span| span.start != index + 1) {
                index += PAIR;
                continue;
            }
            if unit == QUOTE {
                in_string = false;
            }
            index += 1;
            continue;
        }
        if unit == QUOTE {
            in_string = true;
            index += 1;
            continue;
        }
        let after = units.get(index + 1).copied();
        if unit == SLASH && after == Some(SLASH) {
            index = utf16::index_of(&units, &[LINE_BREAK], index).unwrap_or(units.len());
            continue;
        }
        if unit == SLASH && after == Some(STAR) {
            index = utf16::index_of(&units, &BLOCK_CLOSE, index + PAIR)
                .map_or(units.len(), |end| end + PAIR);
            continue;
        }
        index += 1;
    }
    TemplateMask {
        text: String::from_utf16_lossy(&masked),
        tokens,
    }
}

/// The runner's tokens (`preman_vars::interpolate::next_token`) as UTF-16 ranges. Offsets are
/// counted on from the previous token, so a body with thousands of tokens stays linear.
fn token_spans(text: &str) -> Vec<Range<usize>> {
    let mut spans = Vec::new();
    let mut from = 0;
    let mut from_units = 0;
    while let Some((start, end, _)) = preman_vars::interpolate::next_token(&text[from..]) {
        let start_units = from_units + units_in(&text[from..from + start]);
        let end_units = start_units + units_in(&text[from + start..from + end]);
        spans.push(start_units..end_units);
        from += end;
        from_units = end_units;
    }
    spans
}

fn units_in(slice: &str) -> usize {
    slice.chars().map(char::len_utf16).sum()
}

fn is_separator(unit: Option<u16>) -> bool {
    unit.is_none_or(|unit| SEPARATORS.iter().any(|&s| u16::from(s) == unit))
}

fn stands_alone(units: &[u16], run: &Range<usize>) -> bool {
    let before = run.start.checked_sub(1).map(|at| units[at]);
    is_separator(before) && is_separator(units.get(run.end).copied())
}

fn fill(units: &mut [u16], quoted: bool) {
    units.fill(FILLER);
    if quoted && let [first, .., last] = units {
        *first = QUOTE;
        *last = QUOTE;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parses(text: &str) -> bool {
        serde_json::from_str::<serde_json::Value>(text).is_ok()
    }

    #[test]
    fn given_a_token_inside_a_string_when_masked_then_the_string_stays_valid() {
        let masked = mask_templates(r#"{"url": "https://{{host}}/x"}"#);
        assert_eq!(masked.text, r#"{"url": "https://11111111/x"}"#);
        assert!(parses(&masked.text));
        assert_eq!(masked.tokens, vec![17..25]);
    }

    #[test]
    fn given_a_bare_token_as_a_key_when_masked_then_it_parses() {
        let masked = mask_templates(r#"{ {{key}}: {{value}} }"#);
        assert_eq!(masked.text, r#"{ "11111": "1111111" }"#);
        assert!(parses(&masked.text));
    }

    #[test]
    fn given_two_adjacent_bare_tokens_when_masked_then_they_mask_as_one_value() {
        let masked = mask_templates(r#"{"a": {{x}}{{y}}}"#);
        assert_eq!(masked.text, r#"{"a": "11111111"}"#);
        assert_eq!(masked.tokens, vec![6..16]);
        assert!(parses(&masked.text));
    }

    #[test]
    fn given_a_negated_token_when_masked_then_it_masks_as_digits() {
        let masked = mask_templates(r#"{"a": -{{n}}, "b": {{m}}00, "c": [{{x}}]}"#);
        assert_eq!(masked.text, r#"{"a": -11111, "b": 1111100, "c": ["111"]}"#);
        assert!(parses(&masked.text));
    }

    #[test]
    fn given_non_ascii_in_a_token_a_comment_and_a_string_when_masked_then_the_utf16_length_is_kept()
    {
        let text =
            "{\n  // héllo 👍 {{ignored\n  \"naïve 👍\": \"{{ thé 👍 }}\",\n  \"b\": {{ü}}\n}";
        let masked = mask_templates(text);
        assert_eq!(utf16::units(&masked.text).len(), utf16::units(text).len());
        assert!(masked.text.contains("// héllo 👍 {{ignored"));
        let uncommented = crate::mask_comments(masked.text).unwrap_or_default();
        assert!(parses(&uncommented), "{uncommented}");
    }

    #[test]
    fn given_a_token_inside_a_comment_when_masked_then_it_is_left_to_the_comment() {
        let masked = mask_templates("{ /* {{x}} \" */ \"a\": {{y}} }");
        assert_eq!(masked.text, "{ /* {{x}} \" */ \"a\": \"111\" }");
        assert_eq!(masked.tokens, vec![21..26]);
    }
}
