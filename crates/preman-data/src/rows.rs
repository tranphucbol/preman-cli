//! The Rust port of `packages/core/src/data/rows.ts`: iteration data rows from a JSON or CSV file.

use preman_errors::PremanError;
use serde::Deserialize as _;
use serde_json::{Map, Value};
use std::path::{Component, Path, PathBuf};

const JSON_EXTENSION: &str = ".json";
const CSV_EXTENSION: &str = ".csv";
const QUOTE: u8 = b'"';
const DELIMITER: u8 = b',';
/// csv-parse's `timchars`: what `trim` drops before a field and after a closing quote.
const TRIMMABLE: [u8; 5] = [b'\r', b'\n', 0x0c, b' ', b'\t'];
/// csv-parse discovers the record delimiter; `\r\n` must come before `\r`.
const RECORD_DELIMITERS: [&[u8]; 3] = [b"\r\n", b"\n", b"\r"];
/// Assigning a string to `obj.__proto__` is a no-op in JS, so csv-parse drops that column.
const PROTO_KEY: &str = "__proto__";

type Row = Map<String, Value>;

/// Port of `loadIterationData` (`packages/core/src/data/rows.ts:68`): `{ path, rows }`.
pub fn load(input_path: &str) -> Result<Value, PremanError> {
    let path = resolve(input_path);
    let extension = Path::new(&path)
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()));
    let extension = extension.unwrap_or_default();
    let error = |text: &str| PremanError::new(format!("iteration data \"{path}\" {text}"));
    if extension != JSON_EXTENSION && extension != CSV_EXTENSION {
        return Err(error(&format!(
            "expects {JSON_EXTENSION} or {CSV_EXTENSION}"
        )));
    }
    let source = std::fs::read(&path).map_err(|cause| read_failure(&cause, &path))?;
    // `readFile(path, "utf8")` replaces malformed bytes and keeps a BOM.
    let source = String::from_utf8_lossy(&source);
    let format = if extension == JSON_EXTENSION {
        "JSON"
    } else {
        "CSV"
    };
    let not_parsed = |cause: String| {
        PremanError::new(format!(
            "could not parse iteration data \"{path}\" as {format}"
        ))
        .with_details([cause])
    };
    let rows = if extension == JSON_EXTENSION {
        json_rows(&source)
            .map_err(not_parsed)?
            .ok_or_else(|| error("expects an array of objects"))?
    } else {
        let rows = csv_rows(source.as_bytes()).map_err(not_parsed)?;
        let entries = |row: Row| {
            row.into_iter()
                .map(|(k, v)| (k, v.into()))
                .collect::<Vec<_>>()
        };
        rows.into_iter()
            .map(|row| normalise_row(&entries(row)))
            .collect()
    };
    if rows.is_empty() {
        return Err(error("contains no rows"));
    }
    let rows = rows.into_iter().map(Value::Object).collect();
    Ok(serde_json::json!({ "path": path, "rows": Value::Array(rows) }))
}

/// Port of `rowFor` (`packages/core/src/data/rows.ts:90`).
pub fn row_for(rows: Value, iteration: f64) -> Result<Value, String> {
    // `rows.length === 0 ? undefined : rows[iteration % rows.length]`, for whatever was passed.
    let length = match &rows {
        _ if crate::js::is_undefined(&rows) => return Err(no_length("undefined")),
        Value::Null => return Err(no_length("null")),
        Value::Array(items) => items.len() as f64,
        Value::String(s) => s.encode_utf16().count() as f64,
        Value::Object(map) => map
            .get("length")
            .and_then(Value::as_f64)
            .unwrap_or(f64::NAN),
        _ => f64::NAN,
    };
    if length == 0.0 {
        return Ok(crate::js::undefined());
    }
    // JS `%` keeps the dividend's sign, and the property key is the remainder printed as JS does.
    let key = js_string(iteration % length);
    let index = key.parse::<usize>().ok();
    let found = match &rows {
        Value::Array(items) => index.and_then(|i| items.get(i)).cloned(),
        Value::String(s) => index
            .and_then(|i| s.encode_utf16().nth(i))
            .map(|u| crate::js::utf16_string(&[u])),
        Value::Object(map) => map.get(&key).cloned(),
        _ => None,
    };
    Ok(found.unwrap_or_else(crate::js::undefined))
}

fn no_length(value: &str) -> String {
    format!("Cannot read properties of {value} (reading 'length')")
}

/// `JSON.parse`, then `None` unless it is an array of objects; each row normalised.
fn json_rows(source: &str) -> Result<Option<Vec<Row>>, String> {
    let Json::Array(rows) = parse_json(source)? else {
        return Ok(None);
    };
    Ok(rows
        .into_iter()
        .map(|row| match row {
            Json::Object(entries) => Some(normalise_row(&entries)),
            _ => None,
        })
        .collect())
}

/// A value as `JSON.parse` returns it: every number a double. serde_json's `Number` cannot hold
/// the infinity an out-of-range literal (`1e400`) reads as without `arbitrary_precision`, a
/// feature this crate may not force on the crates that depend on it.
#[derive(Debug, Clone, PartialEq)]
enum Json {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Json>),
    /// Entries in insertion order, a repeated key keeping its first place and its last value.
    Object(Vec<(String, Json)>),
}

impl From<Value> for Json {
    fn from(value: Value) -> Self {
        match value {
            Value::Null => Json::Null,
            Value::Bool(b) => Json::Bool(b),
            // `to_string` then `parse`: the nearest double to the literal, `-0` kept.
            Value::Number(n) => Json::Number(n.to_string().parse().unwrap_or(f64::NAN)),
            Value::String(s) => Json::String(s),
            Value::Array(items) => Json::Array(items.into_iter().map(Json::from).collect()),
            Value::Object(map) => {
                Json::Object(map.into_iter().map(|(k, v)| (k, v.into())).collect())
            }
        }
    }
}

/// `JSON.parse`. serde_json parses and words the errors; only a document it rejects for an
/// out-of-range number, which JS reads as `Infinity`, is parsed again by [`JsonParser`].
fn parse_json(source: &str) -> Result<Json, String> {
    let mut parser = serde_json::Deserializer::from_str(source);
    parser.disable_recursion_limit();
    match Value::deserialize(&mut parser).and_then(|v| parser.end().map(|()| v)) {
        Ok(value) => Ok(value.into()),
        Err(cause) if cause.to_string().starts_with(OUT_OF_RANGE) => JsonParser::new(source)
            .document()
            .ok_or_else(|| cause.to_string()),
        Err(cause) => Err(cause.to_string()),
    }
}

/// How serde_json words its error for a number literal no `f64` holds.
const OUT_OF_RANGE: &str = "number out of range";
/// The whitespace JSON allows between tokens.
const JSON_WHITESPACE: &[u8] = b" \t\n\r";

/// A JSON parser for the documents serde_json rejects only for an out-of-range number. It answers
/// `None` for anything else it cannot read, and the caller reports serde_json's error.
struct JsonParser<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> JsonParser<'a> {
    fn new(text: &'a str) -> Self {
        Self { text, at: 0 }
    }

    fn document(mut self) -> Option<Json> {
        let value = self.value()?;
        self.skip_whitespace();
        (self.at == self.text.len()).then_some(value)
    }

    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }

    fn skip_whitespace(&mut self) {
        while self.peek().is_some_and(|b| JSON_WHITESPACE.contains(&b)) {
            self.at += 1;
        }
    }

    fn eat(&mut self, byte: u8) -> bool {
        self.skip_whitespace();
        let found = self.peek() == Some(byte);
        if found {
            self.at += 1;
        }
        found
    }

    fn keyword(&mut self, word: &str, value: Json) -> Option<Json> {
        self.text[self.at..].starts_with(word).then(|| {
            self.at += word.len();
            value
        })
    }

    fn value(&mut self) -> Option<Json> {
        self.skip_whitespace();
        match self.peek()? {
            b'n' => self.keyword("null", Json::Null),
            b't' => self.keyword("true", Json::Bool(true)),
            b'f' => self.keyword("false", Json::Bool(false)),
            b'"' => self.string().map(Json::String),
            b'[' => self.array(),
            b'{' => self.object(),
            _ => self.number(),
        }
    }

    fn array(&mut self) -> Option<Json> {
        self.at += 1;
        let mut items = Vec::new();
        if self.eat(b']') {
            return Some(Json::Array(items));
        }
        loop {
            items.push(self.value()?);
            if self.eat(b']') {
                return Some(Json::Array(items));
            }
            self.eat(b',').then_some(())?;
        }
    }

    fn object(&mut self) -> Option<Json> {
        self.at += 1;
        let mut entries = indexmap::IndexMap::new();
        if self.eat(b'}') {
            return Some(Json::Object(Vec::new()));
        }
        loop {
            self.skip_whitespace();
            (self.peek() == Some(b'"')).then_some(())?;
            let key = self.string()?;
            self.eat(b':').then_some(())?;
            entries.insert(key, self.value()?);
            if self.eat(b'}') {
                return Some(Json::Object(entries.into_iter().collect()));
            }
            self.eat(b',').then_some(())?;
        }
    }

    /// The JSON number grammar; Rust's `f64` parse rounds as JS does and overflows to infinity.
    fn number(&mut self) -> Option<Json> {
        let start = self.at;
        let digits = |p: &mut Self| {
            let from = p.at;
            while p.peek().is_some_and(|b| b.is_ascii_digit()) {
                p.at += 1;
            }
            p.at > from
        };
        if self.peek() == Some(b'-') {
            self.at += 1;
        }
        if self.peek() == Some(b'0') {
            self.at += 1;
        } else {
            digits(self).then_some(())?;
        }
        if self.peek() == Some(b'.') {
            self.at += 1;
            digits(self).then_some(())?;
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.at += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.at += 1;
            }
            digits(self).then_some(())?;
        }
        self.text[start..self.at].parse().ok().map(Json::Number)
    }

    /// A string literal, decoded by serde_json, which reads escapes as `JSON.parse` does.
    fn string(&mut self) -> Option<String> {
        let start = self.at;
        self.at += 1;
        loop {
            match self.peek()? {
                b'"' => break,
                b'\\' => self.at += 2,
                _ => self.at += 1,
            }
        }
        self.at += 1;
        serde_json::from_str(self.text.get(start..self.at)?).ok()
    }
}

/// csv-parse's sync `parse` with `{ columns: true, skip_empty_lines: true, trim: true }`.
fn csv_rows(buf: &[u8]) -> Result<Vec<Row>, String> {
    let mut csv = Csv::default();
    let mut record_delimiter: Option<&[u8]> = None;
    let at = |pos: usize, d: &[u8]| buf.get(pos..).is_some_and(|rest| rest.starts_with(d));
    let discover = |pos: usize| RECORD_DELIMITERS.into_iter().find(|d| at(pos, d));
    let mut pos = 0;
    while let Some(&chr) = buf.get(pos) {
        pos += 1;
        if !csv.quoting && record_delimiter.is_none() {
            record_delimiter = discover(pos - 1);
        }
        if std::mem::take(&mut csv.escaping) {
        } else if chr == QUOTE && csv.quoting && buf.get(pos) == Some(&QUOTE) {
            csv.escaping = true;
            continue;
        } else if chr == QUOTE && csv.quoting {
            record_delimiter = record_delimiter.or_else(|| discover(pos));
            let next = buf.get(pos);
            let delimits = next.is_none_or(|c| *c == DELIMITER || TRIMMABLE.contains(c));
            if !delimits && !record_delimiter.is_some_and(|d| at(pos, d)) {
                let got = next.map(|c| char::from(*c));
                return Err(format!(
                    "Invalid Closing Quote: got {got:?} instead of a delimiter or trimable character"
                ));
            }
            (csv.quoting, csv.was_quoting) = (false, true);
            continue;
        } else if chr == QUOTE && !csv.field.is_empty() {
            let value = String::from_utf8_lossy(&csv.field);
            return Err(format!(
                "Invalid Opening Quote: a quote is found in field {value:?}"
            ));
        } else if chr == QUOTE {
            csv.quoting = true;
            continue;
        } else if !csv.quoting {
            if let Some(d) = record_delimiter.filter(|d| at(pos - 1, d)) {
                csv.flush()?;
                pos += d.len() - 1;
                continue;
            }
            if chr == DELIMITER {
                csv.on_field();
                continue;
            }
        }
        let trimmable = TRIMMABLE.contains(&chr);
        if (csv.quoting || !csv.field.is_empty() || !trimmable) && !csv.was_quoting {
            csv.field.push(chr);
        } else if !trimmable {
            return Err("Invalid Closing Quote: found non trimable byte after quote".to_string());
        }
    }
    if csv.quoting {
        return Err("Quote Not Closed: the parsing is finished with an opening quote".to_string());
    }
    csv.flush()?;
    Ok(csv.rows)
}

#[derive(Default)]
struct Csv {
    quoting: bool,
    was_quoting: bool,
    escaping: bool,
    field: Vec<u8>,
    record: Vec<String>,
    columns: Option<Vec<String>>,
    rows: Vec<Row>,
}

impl Csv {
    fn on_field(&mut self) {
        let field = String::from_utf8_lossy(&self.field);
        let field = if self.was_quoting {
            &field
        } else {
            field.trim_end_matches(is_js_whitespace)
        };
        self.record.push(field.to_string());
        self.field.clear();
        self.was_quoting = false;
    }

    /// Ends a record, unless the line is empty (`skip_empty_lines`); the first names the columns.
    fn flush(&mut self) -> Result<(), String> {
        if !self.was_quoting && self.record.is_empty() && self.field.is_empty() {
            return Ok(());
        }
        self.on_field();
        let record = std::mem::take(&mut self.record);
        let Some(columns) = &self.columns else {
            self.columns = Some(record);
            return Ok(());
        };
        if record.len() != columns.len() {
            return Err(format!(
                "Invalid Record Length: columns length is {}, got {}",
                columns.len(),
                record.len()
            ));
        }
        let row = columns
            .iter()
            .zip(record)
            .filter(|(name, _)| *name != PROTO_KEY);
        self.rows.push(
            row.map(|(name, value)| (name.clone(), Value::String(value)))
                .collect(),
        );
        Ok(())
    }
}

/// `normaliseRow`: every value to a string, keys in JS property order.
fn normalise_row(row: &[(String, Json)]) -> Row {
    let normalise = |value: &Json| match value {
        Json::Null => String::new(),
        Json::String(s) => s.clone(),
        Json::Number(n) => js_string(*n),
        other => stringify(other),
    };
    js_entries(row)
        .into_iter()
        .map(|(key, value)| (key.clone(), Value::String(normalise(value))))
        .collect()
}

/// `Object.entries` order: array-index keys ascending, then the rest as inserted.
fn js_entries<'a, V>(entries: impl IntoIterator<Item = &'a (String, V)>) -> Vec<&'a (String, V)> {
    let index = |key: &str| {
        key.parse::<u32>()
            .ok()
            .filter(|i| *i != u32::MAX && i.to_string() == key)
    };
    let mut entries: Vec<_> = entries.into_iter().collect();
    entries.sort_by_key(|(key, _)| index(key).map_or((1, 0), |i| (0, i)));
    entries
}

/// `JSON.stringify` of a parsed JSON value.
fn stringify(value: &Json) -> String {
    let join = |items: Vec<String>| items.join(",");
    match value {
        Json::Number(n) if n.is_finite() => js_string(*n),
        Json::Null | Json::Number(_) => Value::Null.to_string(),
        Json::Bool(b) => b.to_string(),
        Json::String(s) => Value::from(s.as_str()).to_string(),
        Json::Array(items) => format!("[{}]", join(items.iter().map(stringify).collect())),
        Json::Object(entries) => {
            let entries = js_entries(entries)
                .into_iter()
                .map(|(k, v)| format!("{}:{}", Value::from(k.as_str()), stringify(v)));
            format!("{{{}}}", join(entries.collect()))
        }
    }
}

/// `String(number)`.
fn js_string(value: f64) -> String {
    ryu_js::Buffer::new().format(value).to_string()
}

/// JS `WhiteSpace` and `LineTerminator`, what `trimEnd` removes.
fn is_js_whitespace(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}'
}

/// Node's `readFile` rejection text is preman's detail: libuv's `<code>: <text>, open '<path>'`.
fn read_failure(cause: &std::io::Error, path: &str) -> PremanError {
    let missing = cause.kind() == std::io::ErrorKind::NotFound;
    let detail = if missing {
        format!("ENOENT: no such file or directory, open '{path}'")
    } else {
        cause.to_string()
    };
    PremanError::new(format!("could not read iteration data \"{path}\"")).with_details([detail])
}

/// `path.resolve(p)`: against the working directory, `.` and `..` folded, no trailing slash.
fn resolve(input: &str) -> String {
    let absolute =
        std::path::absolute(if input.is_empty() { "." } else { input }).unwrap_or_default();
    let mut out = PathBuf::new();
    for part in absolute.components() {
        if part == Component::ParentDir {
            out.pop();
        } else {
            out.push(part);
        }
    }
    out.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests;
