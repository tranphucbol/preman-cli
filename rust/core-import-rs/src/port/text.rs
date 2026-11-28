//! JavaScript's string rules where they differ from Rust's: `\s` and `trim()`.

/// JavaScript's `\s` (and what `String.prototype.trim` strips): ECMAScript WhiteSpace plus
/// LineTerminator. Rust's `char::is_whitespace` also takes U+0085 and leaves out U+FEFF.
pub fn is_js_whitespace(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{0B}' | '\u{0C}' | '\r' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200A}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
    )
}

/// `String.prototype.trim`.
pub fn js_trim(text: &str) -> &str {
    text.trim_matches(is_js_whitespace)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trims_what_javascript_trims() {
        assert_eq!(js_trim("\u{FEFF} a \u{85}"), "a \u{85}");
        assert!(!is_js_whitespace('\u{85}'));
    }
}
