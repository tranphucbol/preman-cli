//! The JS string operations the renderers lean on, in UTF-16 units as JS counts them.

use std::cmp::Ordering;

pub fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// `text.padEnd(width)`.
pub fn pad_end(text: &str, width: usize) -> String {
    let len = utf16_len(text);
    let mut out = text.to_string();
    out.extend(std::iter::repeat_n(' ', width.saturating_sub(len)));
    out
}

/// `text.padStart(width)`.
pub fn pad_start(text: &str, width: usize) -> String {
    let len = utf16_len(text);
    let mut out: String = std::iter::repeat_n(' ', width.saturating_sub(len)).collect();
    out.push_str(text);
    out
}

/// `Array.prototype.sort`'s default order: UTF-16 code units, not code points.
pub fn js_cmp(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

pub fn js_sorted<'a>(keys: impl IntoIterator<Item = &'a String>) -> Vec<&'a String> {
    let mut keys: Vec<&String> = keys.into_iter().collect();
    keys.sort_by(|a, b| js_cmp(a, b));
    keys
}

/// `text.slice(0, units)`; a pair cut in half keeps its high surrogate as U+FFFD, which is what
/// Node writes for a lone surrogate.
pub fn slice_utf16(text: &str, units: usize) -> String {
    let head: Vec<u16> = text.encode_utf16().take(units).collect();
    String::from_utf16_lossy(&head)
}

/// `JSON.stringify(text)` over UTF-16 units: lone surrogates escaped as `\udxxx`.
pub fn json_quote(units: &[u16]) -> String {
    let mut out = String::from("\"");
    for item in char::decode_utf16(units.iter().copied()) {
        match item {
            Ok('"') => out.push_str("\\\""),
            Ok('\\') => out.push_str("\\\\"),
            Ok('\u{8}') => out.push_str("\\b"),
            Ok('\u{c}') => out.push_str("\\f"),
            Ok('\n') => out.push_str("\\n"),
            Ok('\r') => out.push_str("\\r"),
            Ok('\t') => out.push_str("\\t"),
            Ok(c) if u32::from(c) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            Ok(c) => out.push(c),
            Err(lone) => out.push_str(&format!("\\u{:04x}", lone.unpaired_surrogate())),
        }
    }
    out.push('"');
    out
}

/// What Node writes for a JS string: lone surrogates become U+FFFD.
pub fn lossy(units: &[u16]) -> String {
    String::from_utf16_lossy(units)
}

pub fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_astral_text_when_padded_then_utf16_units_count() {
        assert_eq!(pad_end("👍", 4), "👍  ");
        assert_eq!(pad_start("5%", 4), "  5%");
        assert_eq!(slice_utf16("ab👍", 3), "ab\u{fffd}");
    }

    #[test]
    fn given_a_lone_surrogate_when_quoted_then_it_is_escaped() {
        assert_eq!(json_quote(&[0x2d, 0xd83d]), "\"-\\ud83d\"");
        assert_eq!(
            json_quote(&"a\"b".encode_utf16().collect::<Vec<_>>()),
            "\"a\\\"b\""
        );
    }

    #[test]
    fn given_bmp_and_astral_keys_when_sorted_then_utf16_order_wins() {
        let keys = ["\u{ffff}".to_string(), "\u{10000}".to_string()];
        assert_eq!(js_sorted(&keys), vec![&keys[1], &keys[0]]);
    }
}
