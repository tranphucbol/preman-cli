//! `import/shell.ts`: POSIX word splitting, with no knowledge of curl.
//!
//! Works on `char`s; offsets that reach a message (`near: …`) are counted in UTF-16 units, as
//! the original slices them.

use core_errors_rs::{Exit, PremanError};

use super::text::is_js_whitespace;

const SINGLE_QUOTE: char = '\'';
const DOUBLE_QUOTE: char = '"';
const BACKSLASH: char = '\\';
const DOLLAR: char = '$';
const CARET: char = '^';
const BACKTICK: char = '`';
const NEWLINE: char = '\n';
const CARRIAGE_RETURN: char = '\r';
const ANSI_C_OPENER: &str = "$'";
/// `$(` and a backtick, in the order the original's `Set` iterates them.
const SUBSTITUTION_OPENERS: [&str; 2] = ["$(", "`"];
const HEX_ESCAPE: char = 'x';
const FRAGMENT_LENGTH: usize = 32;

fn ansi_c_escape(c: char) -> Option<char> {
    match c {
        'n' => Some('\n'),
        't' => Some('\t'),
        'r' => Some('\r'),
        '\\' => Some('\\'),
        '\'' => Some('\''),
        _ => None,
    }
}

fn double_quote_escape(c: char) -> bool {
    matches!(c, DOUBLE_QUOTE | BACKSLASH | DOLLAR | BACKTICK | NEWLINE)
}

struct Read {
    value: String,
    next: usize,
}

/// `text.slice(at, at + 32).split("\n")[0]`, with `at` a char index and the 32 in UTF-16 units.
fn fragment_at(text: &[char], at: usize) -> String {
    let mut out = String::new();
    let mut units = 0;
    for &c in text.iter().skip(at) {
        let width = c.len_utf16();
        if units + width > FRAGMENT_LENGTH {
            // The original cuts a surrogate pair in half here; a lone surrogate cannot be a Rust
            // string, so it becomes U+FFFD as `String::from_utf16_lossy` would make it.
            if units < FRAGMENT_LENGTH {
                out.push('\u{FFFD}');
            }
            break;
        }
        units += width;
        out.push(c);
    }
    out.split(NEWLINE).next().unwrap_or_default().to_string()
}

fn starts_with(text: &[char], at: usize, prefix: &str) -> bool {
    (at..)
        .zip(prefix.chars())
        .all(|(index, c)| text.get(index) == Some(&c))
}

fn substitution_at(text: &[char], at: usize) -> Option<&'static str> {
    SUBSTITUTION_OPENERS
        .into_iter()
        .find(|opener| starts_with(text, at, opener))
}

fn refuse_substitution(text: &[char], at: usize, opener: &str) -> PremanError {
    PremanError::new(format!("the command runs another command with {opener}"))
        .with_exit_code(Exit::Cli)
        .with_details([
            format!("near: {}", fragment_at(text, at)),
            "a request file has no way to say \u{201C}run this and use the output\u{201D}".into(),
            "replace the substitution with the value it produces, then paste it again".into(),
        ])
}

fn refuse_unterminated(text: &[char], at: usize, opener: &str) -> PremanError {
    PremanError::new(format!("the command has an unterminated {opener} quote"))
        .with_exit_code(Exit::Cli)
        .with_details([
            format!("near: {}", fragment_at(text, at)),
            "the paste may have been cut short".into(),
        ])
}

fn read_single_quoted(text: &[char], start: usize) -> Result<Read, PremanError> {
    match text[start..].iter().position(|&c| c == SINGLE_QUOTE) {
        Some(offset) => Ok(Read {
            value: text[start..start + offset].iter().collect(),
            next: start + offset + 1,
        }),
        None => Err(refuse_unterminated(text, start - 1, "'")),
    }
}

fn read_double_quoted(text: &[char], start: usize) -> Result<Read, PremanError> {
    let mut value = String::new();
    let mut at = start;
    while at < text.len() {
        let character = text[at];
        if character == DOUBLE_QUOTE {
            return Ok(Read {
                value,
                next: at + 1,
            });
        }
        if let Some(opener) = substitution_at(text, at) {
            return Err(refuse_substitution(text, at, opener));
        }
        if character == BACKSLASH {
            if let Some(&next) = text.get(at + 1)
                && double_quote_escape(next)
            {
                // A backslash-newline is a continuation even here: it contributes nothing.
                if next != NEWLINE {
                    value.push(next);
                }
                at += 2;
                continue;
            }
            value.push(BACKSLASH);
            at += 1;
            continue;
        }
        value.push(character);
        at += 1;
    }
    Err(refuse_unterminated(text, start - 1, "\""))
}

fn read_ansi_c_quoted(text: &[char], start: usize) -> Result<Read, PremanError> {
    let mut value = String::new();
    let mut at = start;
    while at < text.len() {
        let character = text[at];
        if character == SINGLE_QUOTE {
            return Ok(Read {
                value,
                next: at + 1,
            });
        }
        if character != BACKSLASH {
            value.push(character);
            at += 1;
            continue;
        }
        let Some(&next) = text.get(at + 1) else {
            value.push(BACKSLASH);
            at += 1;
            continue;
        };
        if let Some(mapped) = ansi_c_escape(next) {
            value.push(mapped);
            at += 2;
            continue;
        }
        if next == HEX_ESCAPE {
            let digits: String = text[at + 2..]
                .iter()
                .take(2)
                .take_while(|c| c.is_ascii_hexdigit())
                .collect();
            if !digits.is_empty() {
                let code = u32::from_str_radix(&digits, 16).unwrap_or_default();
                // INFALLIBLE: two hex digits are at most 0xFF, always a scalar value.
                value.push(char::from_u32(code).unwrap_or_default());
                at += 2 + digits.chars().count();
                continue;
            }
        }
        // Unknown escape: bash keeps the character and drops the backslash.
        value.push(next);
        at += 2;
    }
    Err(refuse_unterminated(text, start - 2, ANSI_C_OPENER))
}

fn line_break_at(text: &[char], at: usize) -> usize {
    match (text.get(at), text.get(at + 1)) {
        (Some(&NEWLINE), _) => 1,
        (Some(&CARRIAGE_RETURN), Some(&NEWLINE)) => 2,
        _ => 0,
    }
}

/// `splitWords`: the argv a shell would hand the program.
pub fn split_words(text: &str) -> Result<Vec<String>, PremanError> {
    let text: Vec<char> = text.chars().collect();
    let mut words = Vec::new();
    let mut current = String::new();
    let mut started = false;
    let mut at = 0;

    while at < text.len() {
        let character = text[at];

        if is_js_whitespace(character) {
            if started {
                words.push(std::mem::take(&mut current));
                started = false;
            }
            at += 1;
            continue;
        }

        if character == BACKSLASH || character == CARET {
            let skip = line_break_at(&text, at + 1);
            if skip > 0 {
                at += 1 + skip;
                continue;
            }
            if character == CARET {
                current.push(CARET);
                started = true;
                at += 1;
                continue;
            }
            match text.get(at + 1) {
                Some(&next) => {
                    current.push(next);
                    at += 2;
                }
                None => {
                    current.push(BACKSLASH);
                    at += 1;
                }
            }
            started = true;
            continue;
        }

        if let Some(opener) = substitution_at(&text, at) {
            return Err(refuse_substitution(&text, at, opener));
        }

        let read = if starts_with(&text, at, ANSI_C_OPENER) {
            Some(read_ansi_c_quoted(&text, at + 2)?)
        } else if character == SINGLE_QUOTE {
            Some(read_single_quoted(&text, at + 1)?)
        } else if character == DOUBLE_QUOTE {
            Some(read_double_quoted(&text, at + 1)?)
        } else {
            None
        };
        match read {
            Some(read) => {
                current.push_str(&read.value);
                at = read.next;
            }
            None => {
                current.push(character);
                at += 1;
            }
        }
        started = true;
    }

    if started {
        words.push(current);
    }
    Ok(words)
}

#[cfg(test)]
mod tests {
    use super::split_words;

    fn split(text: &str) -> Vec<String> {
        split_words(text).unwrap_or_else(|e| panic!("{}", e.message))
    }

    #[test]
    fn given_ansi_c_quoting_when_split_then_escapes_decode() {
        assert_eq!(split(r"curl $'a\nb\x41'"), ["curl", "a\nbA"]);
    }

    #[test]
    fn given_windows_caret_continuation_when_split_then_lines_join() {
        assert_eq!(
            split("curl ^\r\n  \"https://x.test\""),
            ["curl", "https://x.test"]
        );
    }

    #[test]
    fn given_backslash_newline_when_split_then_it_is_no_word() {
        assert_eq!(split("curl \\\n -k"), ["curl", "-k"]);
    }

    #[test]
    fn given_command_substitution_when_split_then_refused() {
        assert!(split_words("curl $(cat token)").is_err());
        assert!(split_words("curl 'unterminated").is_err());
    }
}
