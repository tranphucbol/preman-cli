//! Where in a text a parser stopped, in the units an editor counts: a 1-based line, a 1-based
//! column in UTF-16 code units, and the UTF-16 range of the character there. CodeMirror indexes in
//! UTF-16, as JavaScript does.

#![forbid(unsafe_code)]

use crate::utf16;

const LINE_BREAK: u16 = b'\n' as u16;
const FIRST: u32 = 1;

/// A place in a text. `from..to` covers the character there; it is empty at a line break or at
/// the end of the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextPosition {
    pub line: u32,
    pub column: u32,
    pub from: usize,
    pub to: usize,
}

/// The position of the UTF-16 offset `offset` in `text`, clamped to its end.
pub fn position_at(text: &str, offset: usize) -> TextPosition {
    let units = utf16::units(text);
    let from = offset.min(units.len());
    let before = &units[..from];
    let line = before.iter().filter(|&&unit| unit == LINE_BREAK).count();
    let line_start = before
        .iter()
        .rposition(|&unit| unit == LINE_BREAK)
        .map_or(0, |at| at + 1);
    let width = match units.get(from) {
        None | Some(&LINE_BREAK) => 0,
        Some(unit) if (0xD800..0xDC00).contains(unit) => 2,
        Some(_) => 1,
    };
    TextPosition {
        line: u32::try_from(line)
            .unwrap_or(u32::MAX)
            .saturating_add(FIRST),
        column: u32::try_from(from - line_start)
            .unwrap_or(u32::MAX)
            .saturating_add(FIRST),
        from,
        to: (from + width).min(units.len()),
    }
}

/// The UTF-16 offset of a line and a column counted in UTF-8 bytes, as `serde_json` and QuickJS
/// report them, clamped to the line's end.
pub fn offset_of_byte_column(text: &str, line: u32, column: u32) -> usize {
    let wanted = usize::try_from(line.max(FIRST) - FIRST).unwrap_or(usize::MAX);
    let mut line_start = 0;
    for _ in 0..wanted {
        match text[line_start..].find('\n') {
            Some(at) => line_start += at + 1,
            None => return utf16::units(text).len(),
        }
    }
    let line_end = text[line_start..]
        .find('\n')
        .map_or(text.len(), |at| line_start + at);
    let mut byte = line_start + usize::try_from(column.max(FIRST) - FIRST).unwrap_or(usize::MAX);
    byte = byte.min(line_end);
    while !text.is_char_boundary(byte) {
        byte -= 1;
    }
    utf16::utf16_offset(text, byte)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_an_offset_on_line_2_when_located_then_line_and_column_are_1_based() {
        let at = position_at("{\n  \"a\" 1\n}", 8);
        assert_eq!(
            at,
            TextPosition {
                line: 2,
                column: 7,
                from: 8,
                to: 9
            }
        );
    }

    #[test]
    fn given_an_astral_character_when_located_then_it_is_two_units_wide() {
        let at = position_at("👍x", 0);
        assert_eq!((at.from, at.to), (0, 2));
        assert_eq!(position_at("👍x", 2).column, 3);
    }

    #[test]
    fn given_the_end_or_a_line_break_when_located_then_the_range_is_empty() {
        assert_eq!(position_at("ab\n", 2).to, 2);
        let end = position_at("ab\n", 9);
        assert_eq!((end.line, end.column, end.from, end.to), (2, 1, 3, 3));
    }

    #[test]
    fn given_a_byte_column_after_non_ascii_when_converted_then_the_offset_is_utf16() {
        assert_eq!(offset_of_byte_column("a\n\"é\" x", 2, 5), 5);
        assert_eq!(offset_of_byte_column("a", 3, 1), 1);
    }
}
