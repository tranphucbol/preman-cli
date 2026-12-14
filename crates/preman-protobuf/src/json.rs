//! `JSON.parse` with V8's error messages, and `JSON.stringify` with JS key order and number text.
//!
//! Positions are UTF-16 code units, as V8 counts them. A string holding a lone surrogate keeps
//! U+FFFD in its place, which is what Node writes for it on the wire anyway.

use serde_json::{Map, Value};

use crate::jsval::{as_number, js_number, js_order, number_to_string};

const MAX_CONTEXT: usize = 10;
const MIN_LENGTH_FOR_CONTEXT: usize = MAX_CONTEXT * 2 + 1;
const SPECIAL_SOURCES: [&str; 4] = ["[object Object]", "undefined", "Infinity", "NaN"];
const UNEXPECTED_END: &str = "Unexpected end of JSON input";

const PROP_NAME_OR_RBRACE: &str = "Expected property name or '}'";
const COMMA_OR_RBRACK: &str = "Expected ',' or ']' after array element";
const COMMA_OR_RBRACE: &str = "Expected ',' or '}' after property value";
const COLON: &str = "Expected ':' after property name";
const DOUBLE_QUOTED_NAME: &str = "Expected double-quoted property name";
const UNTERMINATED_STRING: &str = "Unterminated string";
const BAD_CONTROL: &str = "Bad control character in string literal";
const BAD_UNICODE_ESCAPE: &str = "Bad Unicode escape";
const BAD_ESCAPE: &str = "Bad escaped character";
const NO_NUMBER_AFTER_MINUS: &str = "No number after minus sign";
const EXPONENT_MISSING: &str = "Exponent part is missing a number";
const UNTERMINATED_FRACTION: &str = "Unterminated fractional number";
const TRAILING: &str = "Unexpected non-whitespace character after JSON";
const UNEXPECTED_NUMBER: &str = "Unexpected number";
const UNEXPECTED_STRING: &str = "Unexpected string";

/// `JSON.parse(text)`; `Err` is the `SyntaxError` message.
pub fn parse(text: &str) -> Result<Value, String> {
    parse_located(text).map_err(|error| error.message)
}

/// Why `JSON.parse` refused a text, and the UTF-16 offset where it stopped. V8 names the position
/// in only some of its messages; this has it for all of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub message: String,
    pub position: usize,
}

/// [`parse`], keeping where it stopped.
pub fn parse_located(text: &str) -> Result<Value, ParseError> {
    let mut parser = Parser {
        src: text.encode_utf16().collect(),
        pos: 0,
    };
    let parsed = parser.value().and_then(|value| {
        parser.skip_space();
        if parser.pos < parser.src.len() {
            return Err(parser.at(TRAILING));
        }
        Ok(value)
    });
    parsed.map_err(|message| ParseError {
        message,
        position: parser.pos.min(parser.src.len()),
    })
}

struct Parser {
    src: Vec<u16>,
    pos: usize,
}

fn is_space(unit: u16) -> bool {
    matches!(unit, 0x20 | 0x09 | 0x0a | 0x0d)
}

fn is_digit(unit: Option<u16>) -> bool {
    unit.is_some_and(|u| (0x30..=0x39).contains(&u))
}

impl Parser {
    fn peek(&self) -> Option<u16> {
        self.src.get(self.pos).copied()
    }

    fn skip_space(&mut self) {
        while self.peek().is_some_and(is_space) {
            self.pos += 1;
        }
    }

    /// One of the messages that name their position.
    fn at(&self, message: &str) -> String {
        let (line, column) = self.location();
        // V8's one message that already ends in "JSON" drops the " in JSON".
        let joiner = if message == TRAILING { "" } else { " in JSON" };
        format!(
            "{message}{joiner} at position {} (line {line} column {column})",
            self.pos
        )
    }

    fn location(&self) -> (usize, usize) {
        let mut line = 1;
        let mut line_start = 0;
        let mut i = 0;
        let end = self.pos.min(self.src.len());
        while i < end {
            if self.src[i] == 0x0d && i + 1 < end && self.src[i + 1] == 0x0a {
                i += 1;
            }
            if self.src[i] == 0x0d || self.src[i] == 0x0a {
                line += 1;
                line_start = i + 1;
            }
            i += 1;
        }
        (line, 1 + i - line_start)
    }

    /// `ReportUnexpectedToken` for the character under the cursor.
    fn unexpected(&self) -> String {
        let Some(unit) = self.peek() else {
            return UNEXPECTED_END.to_string();
        };
        if unit == u16::from(b'"') {
            return self.at(UNEXPECTED_STRING);
        }
        if unit == u16::from(b'-') || is_digit(Some(unit)) {
            return self.at(UNEXPECTED_NUMBER);
        }
        let source = String::from_utf16_lossy(&self.src);
        if SPECIAL_SOURCES.contains(&source.as_str()) {
            return format!("\"{source}\" is not valid JSON");
        }
        let token = String::from_utf16_lossy(&[unit]);
        let length = self.src.len();
        let pos = self.pos;
        if length < MIN_LENGTH_FOR_CONTEXT {
            return format!("Unexpected token '{token}', \"{source}\" is not valid JSON");
        }
        let slice =
            |start: usize, end: usize| String::from_utf16_lossy(&self.src[start..end.min(length)]);
        if pos < MAX_CONTEXT {
            format!(
                "Unexpected token '{token}', \"{}\"... is not valid JSON",
                slice(0, pos + MAX_CONTEXT)
            )
        } else if pos < length - MAX_CONTEXT {
            format!(
                "Unexpected token '{token}', ...\"{}\"... is not valid JSON",
                slice(pos - MAX_CONTEXT, pos + MAX_CONTEXT)
            )
        } else {
            format!(
                "Unexpected token '{token}', ...\"{}\" is not valid JSON",
                slice(pos - MAX_CONTEXT, length)
            )
        }
    }

    fn value(&mut self) -> Result<Value, String> {
        self.skip_space();
        match self.peek().and_then(|u| u8::try_from(u).ok()) {
            Some(b'"') => self.string().map(Value::String),
            Some(b'{') => self.object(),
            Some(b'[') => self.array(),
            Some(b'-' | b'0'..=b'9') => self.number(),
            Some(b't') => self.literal("true", Value::Bool(true)),
            Some(b'f') => self.literal("false", Value::Bool(false)),
            Some(b'n') => self.literal("null", Value::Null),
            _ => Err(self.unexpected()),
        }
    }

    fn literal(&mut self, word: &str, value: Value) -> Result<Value, String> {
        for expected in word.bytes() {
            match self.peek() {
                Some(unit) if unit == u16::from(expected) => self.pos += 1,
                _ => return Err(self.unexpected()),
            }
        }
        Ok(value)
    }

    fn object(&mut self) -> Result<Value, String> {
        self.pos += 1;
        let mut map = Map::new();
        self.skip_space();
        match self.peek() {
            Some(0x7d) => {
                self.pos += 1;
                return Ok(Value::Object(map));
            }
            Some(0x22) => {}
            _ => return Err(self.error_or_end(PROP_NAME_OR_RBRACE)),
        }
        loop {
            let key = self.string()?;
            self.skip_space();
            if self.peek() != Some(u16::from(b':')) {
                return Err(self.error_or_end(COLON));
            }
            self.pos += 1;
            let value = self.value()?;
            map.insert(key, value);
            self.skip_space();
            match self.peek() {
                Some(0x2c) => {
                    self.pos += 1;
                    self.skip_space();
                    if self.peek() != Some(0x22) {
                        return Err(self.error_or_end(DOUBLE_QUOTED_NAME));
                    }
                }
                Some(0x7d) => {
                    self.pos += 1;
                    return Ok(Value::Object(js_order(map)));
                }
                _ => return Err(self.error_or_end(COMMA_OR_RBRACE)),
            }
        }
    }

    fn array(&mut self) -> Result<Value, String> {
        self.pos += 1;
        let mut items = Vec::new();
        self.skip_space();
        if self.peek() == Some(0x5d) {
            self.pos += 1;
            return Ok(Value::Array(items));
        }
        loop {
            items.push(self.value()?);
            self.skip_space();
            match self.peek() {
                Some(0x2c) => self.pos += 1,
                Some(0x5d) => {
                    self.pos += 1;
                    return Ok(Value::Array(items));
                }
                _ => return Err(self.error_or_end(COMMA_OR_RBRACK)),
            }
        }
    }

    /// A message with a position, which V8 also uses at the end of the input.
    fn error_or_end(&self, message: &str) -> String {
        self.at(message)
    }

    fn string(&mut self) -> Result<String, String> {
        self.pos += 1;
        let mut units: Vec<u16> = Vec::new();
        loop {
            let Some(unit) = self.peek() else {
                return Err(self.at(UNTERMINATED_STRING));
            };
            match unit {
                0x22 => {
                    self.pos += 1;
                    return Ok(String::from_utf16_lossy(&units));
                }
                0x5c => {
                    self.pos += 1;
                    let Some(escape) = self.peek() else {
                        return Err(UNEXPECTED_END.to_string());
                    };
                    let decoded = match u8::try_from(escape).unwrap_or(0) {
                        b'"' => 0x22,
                        b'\\' => 0x5c,
                        b'/' => 0x2f,
                        b'b' => 0x08,
                        b'f' => 0x0c,
                        b'n' => 0x0a,
                        b'r' => 0x0d,
                        b't' => 0x09,
                        b'u' => {
                            let mut code = 0u16;
                            for _ in 0..4 {
                                self.pos += 1;
                                let digit = self
                                    .peek()
                                    .and_then(|u| char::from_u32(u32::from(u)))
                                    .and_then(|c| c.to_digit(16));
                                match digit {
                                    // INFALLIBLE: a hex digit is below 16.
                                    Some(d) => code = code * 16 + d as u16,
                                    None => return Err(self.at(BAD_UNICODE_ESCAPE)),
                                }
                            }
                            code
                        }
                        _ => return Err(self.at(BAD_ESCAPE)),
                    };
                    units.push(decoded);
                    self.pos += 1;
                }
                u if u < 0x20 => return Err(self.at(BAD_CONTROL)),
                u => {
                    units.push(u);
                    self.pos += 1;
                }
            }
        }
    }

    fn number(&mut self) -> Result<Value, String> {
        let start = self.pos;
        if self.peek() == Some(u16::from(b'-')) {
            self.pos += 1;
            if !is_digit(self.peek()) {
                return Err(self.at(NO_NUMBER_AFTER_MINUS));
            }
        }
        if self.peek() == Some(u16::from(b'0')) {
            self.pos += 1;
            if is_digit(self.peek()) {
                return Err(self.at(UNEXPECTED_NUMBER));
            }
        } else {
            self.digits();
        }
        if self.peek() == Some(u16::from(b'.')) {
            self.pos += 1;
            if !is_digit(self.peek()) {
                return Err(self.at(UNTERMINATED_FRACTION));
            }
            self.digits();
        }
        if matches!(self.peek(), Some(0x65 | 0x45)) {
            self.pos += 1;
            if matches!(self.peek(), Some(0x2b | 0x2d)) {
                self.pos += 1;
            }
            if !is_digit(self.peek()) {
                return Err(self.at(EXPONENT_MISSING));
            }
            self.digits();
        }
        let text = String::from_utf16_lossy(&self.src[start..self.pos]);
        Ok(js_number(text.parse::<f64>().unwrap_or(f64::NAN)))
    }

    fn digits(&mut self) {
        while is_digit(self.peek()) {
            self.pos += 1;
        }
    }
}

/// `JSON.stringify(value)`, or `JSON.stringify(value, null, indent)` with `indent` spaces.
pub fn stringify(value: &Value, indent: usize) -> String {
    let mut out = String::new();
    write(value, indent, 0, &mut out);
    out
}

fn write(value: &Value, indent: usize, depth: usize, out: &mut String) {
    if let Some(n) = as_number(value) {
        out.push_str(&if n.is_finite() {
            number_to_string(n)
        } else {
            "null".to_string()
        });
        return;
    }
    let newline = |out: &mut String, depth: usize| {
        if indent > 0 {
            out.push('\n');
            out.push_str(&" ".repeat(indent * depth));
        }
    };
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(_) => {}
        Value::String(s) => out.push_str(&quote(s)),
        Value::Array(items) if items.is_empty() => out.push_str("[]"),
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                newline(out, depth + 1);
                write(item, indent, depth + 1, out);
            }
            newline(out, depth);
            out.push(']');
        }
        Value::Object(map) if map.is_empty() => out.push_str("{}"),
        Value::Object(map) => {
            out.push('{');
            let ordered = js_order(map.clone());
            for (i, (key, item)) in ordered.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                newline(out, depth + 1);
                out.push_str(&quote(key));
                out.push(':');
                if indent > 0 {
                    out.push(' ');
                }
                write(item, indent, depth + 1, out);
            }
            newline(out, depth);
            out.push('}');
        }
    }
}

fn quote(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_reports_what_v8_reports() {
        let cases = [
            (
                "{not json",
                "Expected property name or '}' in JSON at position 1 (line 1 column 2)",
            ),
            ("x", "Unexpected token 'x', \"x\" is not valid JSON"),
            ("tru", UNEXPECTED_END),
            ("NaN", "\"NaN\" is not valid JSON"),
            (
                "01",
                "Unexpected number in JSON at position 1 (line 1 column 2)",
            ),
            (
                "{\"a\":1}\n\n  x",
                "Unexpected non-whitespace character after JSON at position 11 (line 3 column 3)",
            ),
            (
                "[1,2,3,4,5,6,7,8,9,10,11,12,x]",
                "Unexpected token 'x', ...\",10,11,12,x]\" is not valid JSON",
            ),
        ];
        for (text, message) in cases {
            assert_eq!(parse(text), Err(message.to_string()), "{text}");
        }
    }

    #[test]
    fn parse_orders_keys_like_js() {
        let value = parse(r#"{"b":1,"2":2,"a":3,"1":4,"b":5}"#).unwrap_or_default();
        assert_eq!(stringify(&value, 0), r#"{"1":4,"2":2,"b":5,"a":3}"#);
    }

    #[test]
    fn stringify_indents_and_prints_js_numbers() {
        let value = parse(r#"{"a":[1e21,-0,{}],"b":[]}"#).unwrap_or_default();
        assert_eq!(
            stringify(&value, 2),
            "{\n  \"a\": [\n    1e+21,\n    0,\n    {}\n  ],\n  \"b\": []\n}"
        );
    }
}
