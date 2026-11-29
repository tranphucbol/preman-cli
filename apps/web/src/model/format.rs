//! Re-indenting a body somebody is authoring. Port of
//! `packages/desktop/src/renderer/model/format.ts`, plus the JavaScript number and string
//! formatting the other model modules print with (`String(n)`, `toFixed`, `toLocaleString`,
//! `JSON.stringify(v, null, 2)`, `trim`), so their output matches the TypeScript byte for byte.
//!
//! The beautifier never parses a value (ADR 031): a round trip through `JSON.parse` rewrites
//! `{{count}}`, `1.0`, `1e3` and twenty-digit ids, so strings, numbers, tokens and comments are
//! copied through verbatim and only the whitespace between them is rewritten.

#![allow(dead_code, reason = "the panes that read it land in the same round")]

use std::collections::HashMap;

use serde_json::{Number, Value};

use crate::model::comments::{MASK_LIMIT_CHARS, comment_spans, mask_authored, utf16_len};

/// `Ok` carries the re-indented text; `Err` the reason it was refused, said as what was checked.
pub type FormatOutcome = Result<String, String>;

/// Two, so the two formatters in the app agree about output shape.
const INDENT: &str = "  ";
const NEWLINE: char = '\n';
const KEY_SEPARATOR: &str = ": ";
const QUOTE: u8 = b'"';
const BACKSLASH: u8 = b'\\';
const OPEN_BRACE: u8 = b'{';
const COMMA: u8 = b',';
const COLON: u8 = b':';
const TOKEN_CLOSE: &str = "}}";

const UNPARSEABLE_REASON: &str = "Reading it as JSON, with every {{token}} stood in for, did not succeed. A token used as a \
                                  key, or two tokens with nothing between them, fails that check even when the body is \
                                  otherwise fine.";

fn too_long_reason() -> String {
    format!("Tokens stop being recognised past {MASK_LIMIT_CHARS} characters, and this body is longer than that.")
}

fn closer_of(byte: u8) -> Option<u8> {
    match byte {
        b'{' => Some(b'}'),
        b'[' => Some(b']'),
        _ => None,
    }
}

fn is_json_whitespace(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r')
}

/// Re-indents JSON that may contain `{{token}}`, without reserialising any value in it.
///
/// Well-formedness is `JSON.parse(maskAuthored(text))` (here `serde_json`), and its answer never
/// touches the output. The masker's two holes (a bare token as a key, two adjacent bare tokens)
/// are inherited as a refusal, the direction that cannot mangle anything.
pub fn format_json_template(text: &str) -> FormatOutcome {
    // Formatting nothing is not a failure; the caller's equality guard makes it a no-op.
    if js_trim(text).is_empty() {
        return Ok(text.to_owned());
    }
    if text.len() > MASK_LIMIT_CHARS && utf16_len(text) > MASK_LIMIT_CHARS {
        return Err(too_long_reason());
    }
    // Nothing but comments has no structure to re-derive, and sends as an empty message.
    let masked = mask_authored(text);
    if js_trim(&masked).is_empty() {
        return Ok(text.to_owned());
    }
    if serde_json::from_str::<serde::de::IgnoredAny>(&masked).is_err() {
        return Err(UNPARSEABLE_REASON.to_owned());
    }
    reindent(text)
}

fn reindent(text: &str) -> FormatOutcome {
    let bytes = text.as_bytes();
    let comments: HashMap<usize, usize> = comment_spans(text)
        .into_iter()
        .map(|span| (span.start, span.end))
        .collect();
    let mut out = String::with_capacity(text.len() * 2);
    let mut depth = 0usize;
    let mut at = 0;

    while at < bytes.len() {
        let byte = bytes[at];

        if let Some(&end) = comments.get(&at) {
            // A comment gets a line to itself: `//` runs to the end of its line, so anything
            // after it on that line would be swallowed.
            truncate_end(&mut out);
            if !out.is_empty() {
                newline(&mut out, depth);
            }
            out.push_str(js_trim_end(&text[at..end]));
            newline(&mut out, depth);
            at = end;
            continue;
        }

        if byte == OPEN_BRACE && bytes.get(at + 1) == Some(&OPEN_BRACE) {
            // The masker accepts `{{}}` and the token pattern requires a name; refusing is
            // cheaper than deciding which of the two is right.
            let Some(end) = token_end(text, at) else {
                return Err(UNPARSEABLE_REASON.to_owned());
            };
            out.push_str(&text[at..end]);
            at = end;
            continue;
        }

        if byte == QUOTE {
            let end = end_of_string(bytes, at);
            out.push_str(&text[at..end]);
            at = end;
            continue;
        }

        if is_json_whitespace(byte) {
            at += 1;
            continue;
        }

        if let Some(closer) = closer_of(byte) {
            // Past whitespace, so `{ }` collapses the way `{}` does.
            let after = skip_whitespace(bytes, at + 1);
            if bytes.get(after) == Some(&closer) {
                out.push(char::from(byte));
                out.push(char::from(closer));
                at = after + 1;
                continue;
            }
            depth += 1;
            out.push(char::from(byte));
            newline(&mut out, depth);
            at += 1;
            continue;
        }

        if matches!(byte, b'}' | b']') {
            depth = depth.saturating_sub(1);
            // A comment above has already opened this line at the inner depth.
            truncate_end(&mut out);
            newline(&mut out, depth);
            out.push(char::from(byte));
            at += 1;
            continue;
        }

        if byte == COMMA {
            out.push(char::from(COMMA));
            newline(&mut out, depth);
            at += 1;
            continue;
        }

        if byte == COLON {
            out.push_str(KEY_SEPARATOR);
            at += 1;
            continue;
        }

        // A number, a keyword, or anything else the check accepted: copied, never read.
        let next = next_boundary(text, at);
        out.push_str(&text[at..next]);
        at = next;
    }

    // A comment after the last closer leaves the line it opened behind it.
    truncate_end(&mut out);
    Ok(out)
}

fn newline(out: &mut String, depth: usize) {
    out.push(NEWLINE);
    for _ in 0..depth {
        out.push_str(INDENT);
    }
}

fn truncate_end(out: &mut String) {
    let kept = js_trim_end(out).len();
    out.truncate(kept);
}

fn next_boundary(text: &str, at: usize) -> usize {
    text[at..]
        .chars()
        .next()
        .map_or(text.len(), |char| at + char.len_utf8())
}

/// `\{\{\s*([^{}]+?)\s*\}\}` at `at`: a non-empty run without braces, closed by `}}`.
fn token_end(text: &str, at: usize) -> Option<usize> {
    let inner = &text[at + 2..];
    let stop = inner.find(['{', '}']).unwrap_or(inner.len());
    (stop > 0 && inner[stop..].starts_with(TOKEN_CLOSE)).then_some(at + 2 + stop + TOKEN_CLOSE.len())
}

/// The index just past the closing quote of the string opening at `quote_at`.
fn end_of_string(bytes: &[u8], quote_at: usize) -> usize {
    let mut at = quote_at + 1;
    while at < bytes.len() {
        match bytes[at] {
            // A backslash and what it escapes are consumed together; an escaped byte is ASCII
            // in valid JSON, and a continuation byte is never a quote or a backslash.
            BACKSLASH => at += 2,
            QUOTE => return at + 1,
            _ => at += 1,
        }
    }
    bytes.len()
}

fn skip_whitespace(bytes: &[u8], from: usize) -> usize {
    let mut at = from;
    while at < bytes.len() && is_json_whitespace(bytes[at]) {
        at += 1;
    }
    at
}

/// JavaScript's `WhiteSpace` and `LineTerminator`: Unicode `White_Space` without U+0085, plus BOM.
pub(crate) fn is_js_whitespace(char: char) -> bool {
    (char.is_whitespace() && char != '\u{85}') || char == '\u{feff}'
}

/// `String.prototype.trim`.
pub fn js_trim(text: &str) -> &str {
    text.trim_matches(is_js_whitespace)
}

/// `String.prototype.trimStart`.
pub fn js_trim_start(text: &str) -> &str {
    text.trim_start_matches(is_js_whitespace)
}

/// `String.prototype.trimEnd`.
pub fn js_trim_end(text: &str) -> &str {
    text.trim_end_matches(is_js_whitespace)
}

/// JavaScript prints `1e21` and up, and below `1e-6`, in exponent form.
const EXPONENT_ABOVE: f64 = 1e21;
const EXPONENT_BELOW: f64 = 1e-6;
/// The largest integer a double holds exactly: past it JavaScript has already rounded.
const SAFE_INTEGER: u64 = 9_007_199_254_740_991;

/// `String(n)` for a finite double: the shortest round-trip digits, as JavaScript lays them out.
pub fn js_number(value: f64) -> String {
    if value == 0.0 {
        // `String(-0)` is "0".
        return "0".to_owned();
    }
    let magnitude = value.abs();
    if (EXPONENT_BELOW..EXPONENT_ABOVE).contains(&magnitude) {
        return format!("{value}");
    }
    let shown = format!("{value:e}");
    match shown.split_once('e') {
        Some((digits, exponent)) if !exponent.starts_with('-') => format!("{digits}e+{exponent}"),
        _ => shown,
    }
}

/// `String(n)` for a parsed JSON number. An integer past 2^53 is rounded to a double first, as
/// `JSON.parse` does, so `12345678901234567890` prints as `12345678901234567000`.
pub fn number_text(number: &Number) -> String {
    if let Some(unsigned) = number.as_u64()
        && unsigned <= SAFE_INTEGER
    {
        return unsigned.to_string();
    }
    if let Some(signed) = number.as_i64()
        && signed.unsigned_abs() <= SAFE_INTEGER
    {
        return signed.to_string();
    }
    number.as_f64().map_or_else(|| number.to_string(), js_number)
}

/// `Number.prototype.toFixed(digits)`: rounds the double's exact value, a tie going up in
/// magnitude. `format!` rounds an exact tie to even (`1.25` to `1.2`); JavaScript says `1.3`.
pub fn to_fixed(value: f64, digits: usize) -> String {
    let value = if value == 0.0 { 0.0 } else { value };
    let shown = format!("{value:.digits$}");
    // A tie is `k + 0.5` units of the last digit, a dyadic rational with exactly one more digit.
    let Some(scale) = i32::try_from(digits + 1).ok().map(|exponent| 2f64.powi(exponent)) else {
        return shown;
    };
    if (value * scale).fract() != 0.0 {
        return shown;
    }
    let longer = format!("{value:.*}", digits + 1);
    match longer.strip_suffix('5') {
        Some(cut) => round_up_magnitude(cut),
        None => shown,
    }
}

/// Add one unit in the last place to a decimal string, carrying, keeping its sign.
fn round_up_magnitude(decimal: &str) -> String {
    let (sign, digits) = decimal.strip_prefix('-').map_or(("", decimal), |rest| ("-", rest));
    let mut chars: Vec<char> = digits.chars().collect();
    let mut index = chars.len();
    let mut carry = true;
    while carry && index > 0 {
        index -= 1;
        match chars[index] {
            '9' => chars[index] = '0',
            '.' => {}
            digit => {
                chars[index] = char::from_digit(digit.to_digit(10).unwrap_or(0) + 1, 10).unwrap_or(digit);
                carry = false;
            }
        }
    }
    let body: String = chars.into_iter().collect();
    let body = body.strip_suffix('.').unwrap_or(&body).to_owned();
    if carry {
        format!("{sign}1{body}")
    } else {
        format!("{sign}{body}")
    }
}

/// `Math.round`: a tie goes toward positive infinity, so `-2.5` rounds to `-2`.
pub fn js_round(value: f64) -> f64 {
    let floor = value.floor();
    if value - floor >= 0.5 { floor + 1.0 } else { floor }
}

const GROUP_SIZE: usize = 3;
const GROUP_SEPARATOR: char = ',';

/// `toLocaleString()` of an integer in the en-US locale: thousands grouped with commas.
pub fn locale_integer(value: usize) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / GROUP_SIZE);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(GROUP_SIZE) {
            out.push(GROUP_SEPARATOR);
        }
        out.push(digit);
    }
    out
}

/// `JSON.stringify(value, null, 2)`. Numbers print as JavaScript prints them (`1.0` is `1`).
pub fn stringify_pretty(value: &Value) -> String {
    let mut out = String::new();
    write_pretty(&mut out, value, 0);
    out
}

fn write_pretty(out: &mut String, value: &Value, depth: usize) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
        Value::Number(number) => out.push_str(&number_text(number)),
        Value::String(text) => out.push_str(&quoted(text)),
        Value::Array(items) if items.is_empty() => out.push_str("[]"),
        Value::Object(map) if map.is_empty() => out.push_str("{}"),
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                newline(out, depth + 1);
                write_pretty(out, item, depth + 1);
            }
            newline(out, depth);
            out.push(']');
        }
        Value::Object(map) => {
            out.push('{');
            for (index, (key, item)) in map.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                newline(out, depth + 1);
                out.push_str(&quoted(key));
                out.push_str(KEY_SEPARATOR);
                write_pretty(out, item, depth + 1);
            }
            newline(out, depth);
            out.push('}');
        }
    }
}

/// serde_json escapes exactly what `JSON.stringify` does: `"`, `\`, and controls below U+0020.
fn quoted(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A real gRPC message: a token bare in a numeric field, quoted in a string one.
    const AUTHORED: &str = r#"{"app_id": {{app_id}}, "dest": {"merchant": {"app_id": {{app_id}}}}}"#;
    const LITERALS: &str = r#"{"big":12345678901234567890,"f":1.0,"e":1e3,"neg":-0.0}"#;

    fn formatted(text: &str) -> String {
        format_json_template(text).unwrap_or_else(|reason| panic!("expected a format, got: {reason}"))
    }

    fn refused(text: &str) -> String {
        match format_json_template(text) {
            Ok(text) => panic!("expected a refusal, got: {text}"),
            Err(reason) => reason,
        }
    }

    #[test]
    fn given_nested_object_when_formatted_then_two_space_indented() {
        assert_eq!(
            formatted(r#"{"a":{"b":[1,2]}}"#),
            [
                "{",
                r#"  "a": {"#,
                r#"    "b": ["#,
                "      1,",
                "      2",
                "    ]",
                "  }",
                "}"
            ]
            .join("\n")
        );
    }

    #[test]
    fn given_bare_token_when_formatted_then_the_token_is_byte_identical() {
        let out = formatted(AUTHORED);
        assert!(out.contains(r#""app_id": {{app_id}}"#));
        assert_eq!(out.matches("{{app_id}}").count(), 2);
    }

    #[test]
    fn given_quoted_token_when_formatted_then_the_string_is_untouched() {
        assert_eq!(
            formatted(r#"{ "id" : "{{app_trans_id}}" }"#),
            "{\n  \"id\": \"{{app_trans_id}}\"\n}"
        );
    }

    #[test]
    fn given_twenty_digit_integer_when_formatted_then_every_digit_survives() {
        assert!(formatted(LITERALS).contains(r#""big": 12345678901234567890"#));
    }

    #[test]
    fn given_exponent_and_trailing_zero_literals_when_formatted_then_the_bytes_are_unchanged() {
        let out = formatted(LITERALS);
        assert!(out.contains(r#""f": 1.0"#));
        assert!(out.contains(r#""e": 1e3"#));
        assert!(out.contains(r#""neg": -0.0"#));
    }

    #[test]
    fn given_string_containing_braces_and_escaped_quote_when_formatted_then_the_string_is_untouched() {
        assert_eq!(
            formatted(r#"{"s":"a{\"b\",[c]}"}"#),
            "{\n  \"s\": \"a{\\\"b\\\",[c]}\"\n}"
        );
    }

    #[test]
    fn given_empty_object_and_array_when_formatted_then_they_stay_compact() {
        assert_eq!(
            formatted(r#"{"o":{},"a":[ ],"n":[{}]}"#),
            [
                "{",
                r#"  "o": {},"#,
                r#"  "a": [],"#,
                r#"  "n": ["#,
                "    {}",
                "  ]",
                "}"
            ]
            .join("\n")
        );
    }

    #[test]
    fn given_formatted_text_when_formatted_again_then_unchanged() {
        let once = formatted(AUTHORED);
        assert_eq!(formatted(&once), once);
    }

    #[test]
    fn given_whitespace_only_when_formatted_then_ok_and_unchanged() {
        assert_eq!(format_json_template("  \n "), Ok("  \n ".to_owned()));
        assert_eq!(format_json_template(""), Ok(String::new()));
    }

    #[test]
    fn given_malformed_json_when_formatted_then_not_ok_with_a_reason() {
        assert!(refused(r#"{"a": }"#).contains("JSON"));
    }

    #[test]
    fn given_adjacent_bare_tokens_when_formatted_then_not_ok() {
        assert!(refused(r#"{"a": {{one}}{{two}}}"#).contains("two tokens with nothing between them"));
    }

    #[test]
    fn given_bare_token_as_key_when_formatted_then_not_ok() {
        assert!(refused("{{{name}}: 1}").contains("a key"));
    }

    #[test]
    fn given_text_longer_than_the_mask_limit_when_formatted_then_not_ok_naming_the_limit() {
        let oversize = format!(r#"{{"a":"{}"}}"#, "x".repeat(MASK_LIMIT_CHARS));
        assert!(refused(&oversize).contains(&MASK_LIMIT_CHARS.to_string()));
    }

    #[test]
    fn given_commented_body_when_formatted_then_it_is_indented_rather_than_refused() {
        let authored = [
            r#"{ "id": "7","#,
            r#"// "request_time": "","#,
            r#""type": "BT_FREEZE" }"#,
        ]
        .join("\n");
        assert_eq!(
            formatted(&authored),
            [
                "{",
                r#"  "id": "7","#,
                r#"  // "request_time": "","#,
                r#"  "type": "BT_FREEZE""#,
                "}"
            ]
            .join("\n")
        );
    }

    #[test]
    fn given_comment_above_a_closer_when_formatted_then_the_closer_keeps_the_outer_indent() {
        assert_eq!(
            formatted("{\"a\": 1\n// last word\n}"),
            ["{", r#"  "a": 1"#, "  // last word", "}"].join("\n")
        );
    }

    #[test]
    fn given_block_comment_and_trailing_comment_when_formatted_then_both_survive() {
        assert_eq!(
            formatted(r#"{/* why */ "a": 1} // after"#),
            ["{", "  /* why */", r#"  "a": 1"#, "}", "// after"].join("\n")
        );
    }

    #[test]
    fn given_comment_markers_inside_a_string_when_formatted_then_they_are_not_treated_as_comments() {
        assert_eq!(
            formatted(r#"{"url":"https://h//p"}"#),
            "{\n  \"url\": \"https://h//p\"\n}"
        );
    }

    #[test]
    fn given_nothing_but_comments_when_formatted_then_ok_and_unchanged() {
        assert_eq!(
            format_json_template("// nothing yet\n"),
            Ok("// nothing yet\n".to_owned())
        );
    }

    #[test]
    fn given_formatted_commented_body_when_formatted_again_then_unchanged() {
        let once = formatted("{\"a\": 1\n// note\n}");
        assert_eq!(formatted(&once), once);
    }

    // Not in the Vitest suite: the JavaScript formatting this crate prints numbers with.

    #[test]
    fn given_doubles_when_fixed_then_javascript_rounding_is_matched() {
        // Not a tie in binary: 1.005 is 1.00499999999999989...
        assert_eq!(to_fixed(1.005, 2), "1.00");
        // Exact ties round up in magnitude, where `format!` rounds to even.
        assert_eq!(to_fixed(1.25, 1), "1.3");
        assert_eq!(to_fixed(2.5, 0), "3");
        assert_eq!(to_fixed(0.125, 2), "0.13");
        assert_eq!(to_fixed(-1.25, 1), "-1.3");
        assert_eq!(to_fixed(9.95, 1), "9.9");
        assert_eq!(to_fixed(0.5, 0), "1");
        assert_eq!(to_fixed(9.5, 0), "10");
        assert_eq!(to_fixed(99.75, 1), "99.8");
        assert_eq!(to_fixed(1.234, 2), "1.23");
        assert_eq!(to_fixed(-0.0, 1), "0.0");
    }

    #[test]
    fn given_numbers_when_printed_then_they_read_as_javascript_prints_them() {
        assert_eq!(js_number(1.0), "1");
        assert_eq!(js_number(-0.0), "0");
        assert_eq!(js_number(0.1), "0.1");
        assert_eq!(js_number(1e21), "1e+21");
        assert_eq!(js_number(1.5e-7), "1.5e-7");
        assert_eq!(js_number(0.000_001), "0.000001");
        assert_eq!(js_number(123_456_789_012_345_680_000.0), "123456789012345680000");
        assert_eq!(js_round(-2.5), -2.0);
        assert_eq!(js_round(2.5), 3.0);
        assert_eq!(js_round(0.499_999_999_999_999_94), 0.0);
        assert_eq!(locale_integer(1_234_567), "1,234,567");
        assert_eq!(locale_integer(17), "17");
        assert_eq!(locale_integer(1000), "1,000");
    }

    #[test]
    fn given_parsed_json_when_stringified_then_it_matches_json_stringify() {
        let value: Value =
            serde_json::from_str(r#"{"a":1.0,"b":[],"c":{},"d":[1,"x\n"],"big":12345678901234567890}"#).unwrap();
        assert_eq!(
            stringify_pretty(&value),
            "{\n  \"a\": 1,\n  \"b\": [],\n  \"c\": {},\n  \"d\": [\n    1,\n    \"x\\n\"\n  ],\n  \"big\": 12345678901234567000\n}"
        );
        assert_eq!(stringify_pretty(&json!("\u{1}")), r#""\u0001""#);
    }
}
