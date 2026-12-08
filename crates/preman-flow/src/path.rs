//! Value paths into a packet (decision 14): `body.user.email`, `headers["x-id"]`, `items[0].id`.
//! An empty path is the packet itself.

use preman_errors::PremanError;
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Segment {
    Key(String),
    Index(usize),
}

/// A parsed path, kept with the text it came from for messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValuePath {
    pub text: String,
    pub segments: Vec<Segment>,
}

fn bad_path(text: &str, why: &str) -> PremanError {
    PremanError::new(format!("invalid value path \"{text}\": {why}"))
}

/// The step in the brackets opening at `open`, and where they close. A quoted key ends at its
/// own closing quote, so it may hold `]`.
fn bracket(text: &str, chars: &[char], open: usize) -> Result<(Segment, usize), PremanError> {
    let unclosed = || bad_path(text, "an unclosed [");
    let first = (open + 1..chars.len())
        .find(|&at| !chars[at].is_whitespace())
        .ok_or_else(unclosed)?;
    if let quote @ ('"' | '\'') = chars[first] {
        let end = (first + 1..chars.len())
            .find(|&at| chars[at] == quote)
            .ok_or_else(unclosed)?;
        let close = (end + 1..chars.len())
            .find(|&at| !chars[at].is_whitespace())
            .filter(|&at| chars[at] == ']')
            .ok_or_else(unclosed)?;
        return Ok((Segment::Key(chars[first + 1..end].iter().collect()), close));
    }
    let close = (open..chars.len())
        .find(|&at| chars[at] == ']')
        .ok_or_else(unclosed)?;
    let inner: String = chars[open + 1..close].iter().collect();
    let inner = inner.trim();
    let index = inner.parse().map_err(|_| {
        bad_path(
            text,
            &format!("[{inner}] is neither an index nor a quoted key"),
        )
    })?;
    Ok((Segment::Index(index), close))
}

impl ValuePath {
    pub fn parse(text: &str) -> Result<Self, PremanError> {
        let chars: Vec<char> = text.chars().collect();
        let mut segments = Vec::new();
        let mut at = 0;
        let mut expect_key = true;
        while at < chars.len() {
            match chars[at] {
                '.' => {
                    if expect_key {
                        return Err(bad_path(text, "an empty key"));
                    }
                    at += 1;
                    expect_key = true;
                    if at == chars.len() {
                        return Err(bad_path(text, "it ends with a dot"));
                    }
                }
                '[' => {
                    if expect_key && at > 0 {
                        return Err(bad_path(text, "a key must follow a dot"));
                    }
                    let (segment, close) = bracket(text, &chars, at)?;
                    segments.push(segment);
                    at = close + 1;
                    expect_key = false;
                }
                _ => {
                    if !expect_key {
                        return Err(bad_path(text, "a key must follow a dot"));
                    }
                    let end = chars[at..]
                        .iter()
                        .position(|&c| c == '.' || c == '[')
                        .map_or(chars.len(), |offset| at + offset);
                    segments.push(Segment::Key(chars[at..end].iter().collect()));
                    at = end;
                    expect_key = false;
                }
            }
        }
        Ok(Self {
            text: text.to_owned(),
            segments,
        })
    }

    /// The value at this path, if every step exists.
    #[must_use]
    pub fn lookup<'v>(&self, value: &'v Value) -> Option<&'v Value> {
        self.segments
            .iter()
            .try_fold(value, |current, segment| match segment {
                Segment::Key(key) => current.get(key.as_str()),
                Segment::Index(index) => current.get(*index),
            })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn given_the_three_shapes_when_parsed_then_each_step_is_a_key_or_an_index() {
        let packet = json!({
            "body": { "user": { "email": "a@b.c" } },
            "headers": { "x-id": "42" },
            "items": [{ "id": 7 }],
        });
        let lookup = |text: &str| {
            ValuePath::parse(text)
                .ok()
                .and_then(|path| path.lookup(&packet).cloned())
        };
        assert_eq!(lookup("body.user.email"), Some(json!("a@b.c")));
        assert_eq!(lookup("headers[\"x-id\"]"), Some(json!("42")));
        assert_eq!(lookup("items[0].id"), Some(json!(7)));
        assert_eq!(lookup(""), Some(packet.clone()));
        assert_eq!(lookup("body.nobody"), None);
    }

    #[test]
    fn given_a_broken_path_when_parsed_then_the_error_quotes_it() {
        let error = ValuePath::parse("items[x").err().map(|error| error.message);
        assert_eq!(
            error.as_deref(),
            Some("invalid value path \"items[x\": an unclosed [")
        );
        assert!(ValuePath::parse("a..b").is_err());
        assert!(ValuePath::parse("a.").is_err());
    }

    #[test]
    fn given_a_quoted_key_holding_a_bracket_when_parsed_then_the_key_is_whole() {
        let path = ValuePath::parse("headers[\"a]b\"].x").map(|path| path.segments);
        assert_eq!(
            path.ok(),
            Some(vec![
                Segment::Key("headers".to_owned()),
                Segment::Key("a]b".to_owned()),
                Segment::Key("x".to_owned()),
            ])
        );
        assert!(ValuePath::parse("a[\"b\"x]").is_err());
    }

    #[test]
    fn given_a_dot_before_a_bracket_when_parsed_then_it_is_an_empty_key() {
        let error = ValuePath::parse("a.[0]").err().map(|error| error.message);
        assert_eq!(
            error.as_deref(),
            Some("invalid value path \"a.[0]\": a key must follow a dot")
        );
        assert!(ValuePath::parse("[0].id").is_ok());
    }
}
