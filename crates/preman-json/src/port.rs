//! The Rust port of `packages/core/src/json/`.
//!
//! Removing comments from a document that is about to be parsed as JSON. It masks rather than
//! deletes (decisions 023 and 047): every comment character becomes a space and every line break
//! survives, so an offset into the masked text is an offset into the author's text. The walk is
//! over UTF-16 code units, as in the original, so a masked astral character becomes two spaces
//! and the masked text keeps the JavaScript length.

#![forbid(unsafe_code)]

use crate::utf16;

const QUOTE: u16 = b'"' as u16;
const BACKSLASH: u16 = b'\\' as u16;
const SLASH: u16 = b'/' as u16;
const STAR: u16 = b'*' as u16;
const LINE_BREAK: u16 = b'\n' as u16;
const SPACE: u16 = b' ' as u16;
/// `//`, the two block delimiters and a backslash escape are all two characters wide.
const PAIR: usize = 2;
const BLOCK_CLOSE: [u16; 2] = [STAR, SLASH];
/// What precedes the parser's position, when the engine bothers to give one.
const PARSER_POSITION: &str = "position ";
const FIRST_LINE: usize = 1;

/// Every unit of `text` except its line breaks, as spaces, so the mask keeps the line numbering.
fn blank(text: &[u16], into: &mut Vec<u16>) {
    into.extend(text.iter().map(|&unit| {
        if unit == LINE_BREAK {
            LINE_BREAK
        } else {
            SPACE
        }
    }));
}

/// Port of `maskComments` (`packages/core/src/json/comments.ts:45`).
pub fn mask_comments(raw: String) -> Result<String, String> {
    let raw = utf16::units(&raw);
    let mut masked: Vec<u16> = Vec::with_capacity(raw.len());
    let mut index = 0;
    let mut in_string = false;
    while index < raw.len() {
        let unit = raw[index];
        if in_string {
            if unit == BACKSLASH {
                let stop = (index + PAIR).min(raw.len());
                masked.extend_from_slice(&raw[index..stop]);
                index += PAIR;
                continue;
            }
            if unit == QUOTE {
                in_string = false;
            }
            masked.push(unit);
            index += 1;
            continue;
        }
        if unit == QUOTE {
            in_string = true;
            masked.push(unit);
            index += 1;
            continue;
        }
        let next = raw.get(index + 1).copied();
        if unit == SLASH && next == Some(SLASH) {
            let stop = utf16::index_of(&raw, &[LINE_BREAK], index).unwrap_or(raw.len());
            blank(&raw[index..stop], &mut masked);
            index = stop;
            continue;
        }
        if unit == SLASH && next == Some(STAR) {
            // An unterminated block comment runs to the end, which is what the author asked for
            // even though the parse that follows will fail on the truncation.
            let stop = utf16::index_of(&raw, &BLOCK_CLOSE, index + PAIR)
                .map_or(raw.len(), |end| end + PAIR);
            blank(&raw[index..stop], &mut masked);
            index = stop;
            continue;
        }
        masked.push(unit);
        index += 1;
    }
    Ok(String::from_utf16_lossy(&masked))
}

/// The digits of the first `position <digits>` in `message`, like `/position (\d+)/` (ASCII
/// digits: the pattern has no `u` flag).
fn parser_position(message: &str) -> Option<&str> {
    message.match_indices(PARSER_POSITION).find_map(|(at, _)| {
        let rest = &message[at + PARSER_POSITION.len()..];
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        (digits > 0).then(|| &rest[..digits])
    })
}

/// JavaScript's `String.prototype.trim` set: WhiteSpace and LineTerminator. Rust's
/// `char::is_whitespace` differs on U+0085 (not JS whitespace) and U+FEFF (JS whitespace).
fn is_js_whitespace(c: char) -> bool {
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

/// Port of `offendingLine` (`packages/core/src/json/comments.ts:98`).
pub fn offending_line(raw: String, message: String) -> Result<Vec<String>, String> {
    let Some(digits) = parser_position(&message) else {
        return Ok(Vec::new());
    };
    let units = utf16::units(&raw);
    // `Number(digits)`: a position too long for any integer is past the end either way.
    let position = match digits.parse::<usize>() {
        Ok(position) if position <= units.len() => position,
        _ => return Ok(Vec::new()),
    };
    let number = units[..position]
        .iter()
        .filter(|&&unit| unit == LINE_BREAK)
        .count()
        + FIRST_LINE;
    let Some(line) = units
        .split(|&unit| unit == LINE_BREAK)
        .nth(number - FIRST_LINE)
    else {
        return Ok(Vec::new());
    };
    let line = String::from_utf16_lossy(line);
    Ok(vec![format!(
        "  line {number}: {}",
        line.trim_matches(is_js_whitespace)
    )])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mask(raw: &str) -> String {
        mask_comments(raw.to_string()).unwrap_or_default()
    }

    fn line(raw: &str, message: &str) -> Vec<String> {
        offending_line(raw.to_string(), message.to_string()).unwrap_or_default()
    }

    #[test]
    fn given_a_line_comment_when_masked_then_it_becomes_spaces_of_the_same_width() {
        assert_eq!(mask("{\"a\":1} // gone"), "{\"a\":1}        ");
    }

    #[test]
    fn given_a_block_comment_when_masked_then_it_becomes_spaces() {
        assert_eq!(mask("{\"a\":/* two */2}"), "{\"a\":         2}");
    }

    #[test]
    fn given_any_comment_when_masked_then_length_and_line_count_survive() {
        let raw = [
            "{",
            "  // one",
            "  /* two",
            "     still two */",
            "  \"a\": 1",
            "}",
        ]
        .join("\n");
        let masked = mask(&raw);
        assert_eq!(masked.encode_utf16().count(), raw.encode_utf16().count());
        assert_eq!(masked.split('\n').count(), raw.split('\n').count());
    }

    #[test]
    fn given_comment_markers_inside_a_string_when_masked_then_they_are_left_alone() {
        let raw = "{\"url\": \"https://host//p\", \"note\": \"a /* b */ c\"}";
        assert_eq!(mask(raw), raw);
    }

    #[test]
    fn given_an_escaped_quote_when_masked_then_the_string_is_still_closed_after_it() {
        assert_eq!(
            mask("{\"q\": \"he said \\\"hi\\\"\" // gone\n}"),
            "{\"q\": \"he said \\\"hi\\\"\"        \n}"
        );
    }

    #[test]
    fn given_an_unterminated_block_comment_when_masked_then_it_runs_to_the_end() {
        assert_eq!(
            mask("{\"a\":1} /* never closed"),
            "{\"a\":1}                "
        );
    }

    #[test]
    fn given_no_comments_when_masked_then_the_text_is_untouched() {
        let raw = "{\n  \"a\": [1, 2],\n  \"b\": \"c\"\n}";
        assert_eq!(mask(raw), raw);
    }

    #[test]
    fn given_an_astral_character_in_a_comment_when_masked_then_it_takes_two_spaces() {
        assert_eq!(mask("1 // 😀"), "1      ");
    }

    #[test]
    fn given_a_positioned_message_when_asked_then_the_authors_line_comes_back() {
        let raw = ["{", "  // one", "  \"a\": 1,", "}"].join("\n");
        assert_eq!(
            line(&raw, "Expected property name in JSON at position 21"),
            vec!["  line 4: }".to_string()]
        );
    }

    #[test]
    fn given_no_position_in_the_message_when_asked_then_nothing_is_invented() {
        assert!(line("{\"a\":}", "JSON Parse error: Unexpected token '}'").is_empty());
    }

    #[test]
    fn given_a_position_past_the_end_when_asked_then_nothing_is_invented() {
        assert!(line("{}", "Unexpected end of JSON input at position 999").is_empty());
    }

    #[test]
    fn given_a_bom_and_nel_when_trimmed_then_js_rules_apply() {
        assert_eq!(
            line("\u{FEFF}x\u{85}", "at position 0"),
            vec!["  line 1: x\u{85}".to_string()]
        );
    }
}
