//! `command/shell.ts`: words joined into one line a POSIX shell splits back into the same words.

const QUOTE: &str = "'";
const ESCAPED_QUOTE: &str = r"'\''";
const WORD_SEPARATOR: &str = " ";
const EMPTY_WORD: &str = "''";
/// `SHELL_SAFE` less the letters and digits: `/^[A-Za-z0-9_@%+=:,./-]+$/`.
const SHELL_SAFE_PUNCTUATION: &str = "_@%+=:,./-";

fn shell_safe(word: &str) -> bool {
    word.chars()
        .all(|c| c.is_ascii_alphanumeric() || SHELL_SAFE_PUNCTUATION.contains(c))
}

fn quote_word(word: &str) -> String {
    if word.is_empty() {
        return EMPTY_WORD.to_owned();
    }
    if shell_safe(word) {
        return word.to_owned();
    }
    format!("{QUOTE}{}{QUOTE}", word.replace(QUOTE, ESCAPED_QUOTE))
}

/// `quoteWords`: single quotes wherever a word holds anything a shell would read.
pub fn quote_words<S: AsRef<str>>(words: &[S]) -> String {
    words
        .iter()
        .map(|word| quote_word(word.as_ref()))
        .collect::<Vec<_>>()
        .join(WORD_SEPARATOR)
}

#[cfg(test)]
mod tests {
    use super::quote_words;

    #[test]
    fn given_words_when_quoted_then_only_unsafe_ones_are_wrapped() {
        assert_eq!(
            quote_words(&["curl", "", "a b", "it's", "x=1,y/2@h:3%+-_."]),
            r"curl '' 'a b' 'it'\''s' x=1,y/2@h:3%+-_."
        );
        assert_eq!(quote_words(&["é"]), "'é'");
    }
}
