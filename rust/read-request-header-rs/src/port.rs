//! The Rust port of `packages/core/src/workspace/collections.ts`.
//!
//! The original parses with the `yaml` package (YAML 1.2, core schema, unique keys). This port
//! reads the same events with `yaml_rust2` and composes them itself, so the scalar resolution,
//! explicit tags, aliases and the duplicate-key error follow `yaml` rather than `yaml_rust2`.

#![forbid(unsafe_code)]

use crate::js;
use serde_json::Value;
use std::collections::HashMap;
use std::io::ErrorKind;
use yaml_rust2::parser::{Event, Parser, Tag};
use yaml_rust2::scanner::TScalarStyle;

const REQUEST_SUFFIX_UNITS: usize = ".request.yaml".len();
const CORE: &str = "tag:yaml.org,2002:";
const TAB_AFTER_COLON: &str = "':' must be followed by a valid YAML whitespace";

/// A composed node, reduced to what a JS reader of `readRequestHeader`'s fields can tell apart.
#[derive(Clone, Debug)]
enum V {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Seq,
    Map(Vec<(String, V)>),
    /// An object that is neither an array nor a plain map (`!!binary`, `!!set`, `!!timestamp`).
    Other,
}

impl V {
    fn get(&self, key: &str) -> Option<&V> {
        let V::Map(entries) = self else { return None };
        entries.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    fn str(&self, key: &str) -> Option<&str> {
        match self.get(key) {
            Some(V::Str(s)) => Some(s),
            _ => None,
        }
    }

    /// `a.value === b.value`, the `yaml` package's unique-key test for two scalars.
    fn same(&self, other: &V) -> bool {
        match (self, other) {
            (V::Null, V::Null) => true,
            (V::Bool(a), V::Bool(b)) => a == b,
            (V::Num(a), V::Num(b)) => a == b,
            (V::Str(a), V::Str(b)) => a == b,
            _ => false,
        }
    }
}

fn digits(s: &str, radix: u32) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_digit(radix))
}

fn parse_radix(s: &str, radix: u32) -> f64 {
    u128::from_str_radix(s, radix).map_or_else(
        |_| {
            s.chars()
                .filter_map(|c| c.to_digit(radix))
                .fold(0.0, |acc, d| acc * f64::from(radix) + f64::from(d))
        },
        |n| n as f64,
    )
}

/// `[-+]?(?:\.D+|D+\.D*)` when `exp` is false, `[-+]?(?:\.D+|D+(?:\.D*)?)[eE][-+]?D+` when true.
fn is_float(s: &str, exp: bool) -> bool {
    let unsigned = s.strip_prefix(['-', '+']).unwrap_or(s);
    let (mantissa, exponent) = match unsigned.split_once(['e', 'E']) {
        Some((m, e)) if exp => (m, Some(e.strip_prefix(['-', '+']).unwrap_or(e))),
        _ if exp => return false,
        _ => (unsigned, None),
    };
    let mantissa_ok = match mantissa.split_once('.') {
        Some(("", frac)) => digits(frac, 10),
        Some((int, frac)) => digits(int, 10) && (frac.is_empty() || digits(frac, 10)),
        None => exp && digits(mantissa, 10),
    };
    mantissa_ok && exponent.is_none_or(|e| digits(e, 10))
}

/// The core schema's scalar tags in their test order; `only` keeps those of one explicit tag.
fn resolve_core(s: &str, only: Option<&str>) -> Option<V> {
    let allow = |family: &str| only.is_none_or(|o| o == family);
    let number = |x: f64| Some(V::Num(x));
    if allow("null") && matches!(s, "" | "~" | "null" | "Null" | "NULL") {
        return Some(V::Null);
    }
    if allow("bool") && matches!(s, "true" | "True" | "TRUE" | "false" | "False" | "FALSE") {
        return Some(V::Bool(s.starts_with(['t', 'T'])));
    }
    if allow("int") {
        if let Some(oct) = s.strip_prefix("0o").filter(|d| digits(d, 8)) {
            return number(parse_radix(oct, 8));
        }
        if digits(s.strip_prefix(['-', '+']).unwrap_or(s), 10) {
            return s.parse().ok().and_then(number);
        }
        if let Some(hex) = s.strip_prefix("0x").filter(|d| digits(d, 16)) {
            return number(parse_radix(hex, 16));
        }
    }
    if allow("float") {
        let unsigned = s.strip_prefix(['-', '+']).unwrap_or(s);
        if matches!(unsigned, ".inf" | ".Inf" | ".INF") || matches!(s, ".nan" | ".NaN" | ".NAN") {
            let inf = if s.starts_with('-') {
                f64::NEG_INFINITY
            } else {
                f64::INFINITY
            };
            return number(if s.ends_with(['n', 'N']) {
                f64::NAN
            } else {
                inf
            });
        }
        if is_float(s, true) || is_float(s, false) {
            return s.parse().ok().and_then(number);
        }
    }
    None
}

fn scalar(text: String, style: TScalarStyle, tag: Option<&Tag>) -> V {
    let name = tag.map(|t| format!("{}{}", t.handle, t.suffix));
    match name.as_deref().map(|n| n.strip_prefix(CORE).unwrap_or(n)) {
        None if style == TScalarStyle::Plain => resolve_core(&text, None).unwrap_or(V::Str(text)),
        Some(family @ ("null" | "bool" | "int" | "float")) => {
            resolve_core(&text, Some(family)).unwrap_or(V::Str(text))
        }
        Some("binary" | "timestamp" | "merge")
            if name.as_deref().is_some_and(|n| n.starts_with(CORE)) =>
        {
            V::Other
        }
        _ => V::Str(text),
    }
}

struct Composer<'a> {
    parser: Parser<std::str::Chars<'a>>,
    anchors: HashMap<usize, V>,
    /// Where `yaml_rust2` refused a tab after `:`, which YAML 1.2 and the `yaml` package allow.
    tab_at: Option<usize>,
}

impl Composer<'_> {
    fn next(&mut self) -> Result<Event, String> {
        self.parser
            .next_token()
            .map(|(event, _)| event)
            .map_err(|e| {
                if e.info() == TAB_AFTER_COLON {
                    self.tab_at = Some(e.marker().index());
                }
                e.to_string()
            })
    }

    fn node(&mut self, event: Event) -> Result<(V, bool), String> {
        let (value, anchor, comparable) = match event {
            Event::Alias(id) => {
                let target = self
                    .anchors
                    .get(&id)
                    .cloned()
                    .ok_or("Aliased anchor not found")?;
                return Ok((target, false));
            }
            Event::Scalar(text, style, anchor, tag) => {
                (scalar(text, style, tag.as_ref()), anchor, true)
            }
            Event::SequenceStart(anchor, tag) => {
                loop {
                    match self.next()? {
                        Event::SequenceEnd => break,
                        event => self.node(event)?,
                    };
                }
                (
                    if tag_is(&tag, "omap") {
                        V::Other
                    } else {
                        V::Seq
                    },
                    anchor,
                    false,
                )
            }
            Event::MappingStart(anchor, tag) => (self.map(tag_is(&tag, "set"))?, anchor, false),
            other => return Err(format!("unexpected YAML event {other:?}")),
        };
        if anchor != 0 {
            self.anchors.insert(anchor, value.clone());
        }
        Ok((value, comparable))
    }

    fn map(&mut self, set: bool) -> Result<V, String> {
        let (mut keys, mut entries) = (Vec::<V>::new(), Vec::new());
        loop {
            let event = self.next()?;
            if matches!(event, Event::MappingEnd) {
                return Ok(if set { V::Other } else { V::Map(entries) });
            }
            let (key, comparable) = self.node(event)?;
            if comparable && keys.iter().any(|k| k.same(&key)) {
                return Err("Map keys must be unique".into());
            }
            let event = self.next()?;
            let (value, _) = self.node(event)?;
            if set && !matches!(value, V::Null) {
                return Err("Set items must all have null values".into());
            }
            if let V::Str(name) = &key {
                entries.push((name.clone(), value));
            }
            keys.push(key);
        }
    }
}

fn tag_is(tag: &Option<Tag>, suffix: &str) -> bool {
    tag.as_ref()
        .is_some_and(|t| t.handle == CORE && t.suffix == suffix)
}

/// Parses `text`; where only a tab after `:` was refused, again with that tab read as a space.
fn parse_yaml(text: &str) -> Result<V, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut c = Composer {
        parser: Parser::new_from_str(text),
        anchors: HashMap::new(),
        tab_at: None,
    };
    let result = compose(&mut c);
    let Some(at) = c.tab_at.filter(|_| result.is_err()) else {
        return result;
    };
    let mut chars: Vec<char> = text.chars().collect();
    let end = at.min(chars.len());
    let tabs = chars[..end]
        .iter_mut()
        .rev()
        .take_while(|c| matches!(c, ' ' | '\t'));
    let mut changed = false;
    for c in tabs.filter(|c| **c == '\t') {
        (*c, changed) = (' ', true);
    }
    if changed {
        parse_yaml(&chars.into_iter().collect::<String>())
    } else {
        result
    }
}

fn compose(c: &mut Composer<'_>) -> Result<V, String> {
    let mut root = None;
    loop {
        match c.next()? {
            Event::StreamEnd => return Ok(root.unwrap_or(V::Null)),
            Event::DocumentStart if root.is_some() => {
                return Err(
                    "Source contains multiple documents; please use YAML.parseAllDocuments()"
                        .into(),
                );
            }
            Event::DocumentStart => {
                let event = c.next()?;
                root = Some(c.node(event)?.0);
            }
            _ => {}
        }
    }
}

/// The message Node's `readFileSync` throws for `err`.
fn io_message(err: &std::io::Error, path: &str) -> String {
    let (code, text) = match err.kind() {
        ErrorKind::NotFound => ("ENOENT", "no such file or directory"),
        ErrorKind::PermissionDenied => ("EACCES", "permission denied"),
        ErrorKind::NotADirectory => ("ENOTDIR", "not a directory"),
        ErrorKind::InvalidFilename => ("ENAMETOOLONG", "name too long"),
        ErrorKind::IsADirectory => return "EISDIR: illegal operation on a directory, read".into(),
        _ => return err.to_string(),
    };
    format!("{code}: {text}, open '{path}'")
}

/// `util.inspect` of a string, as Node quotes the path it refuses for a null byte.
fn inspect(s: &str) -> String {
    let quote = match (s.contains('\''), s.contains('"'), s.contains('`')) {
        (true, false, _) => '"',
        (true, true, false) => '`',
        _ => '\'',
    };
    let mut out = String::from(quote);
    for c in s.chars() {
        match c {
            '\u{8}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            '\\' => out.push_str("\\\\"),
            c if c == quote => out.extend(['\\', c]),
            c if c < ' ' || ('\u{7f}'..='\u{9f}').contains(&c) => {
                out.push_str(&format!("\\x{:02X}", u32::from(c)))
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// JS `String.prototype.trim`'s whitespace: Rust's, less U+0085, plus U+FEFF.
fn is_js_space(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}'
}

fn string_or_undefined(s: Option<&str>) -> Value {
    s.map_or_else(js::undefined, |s| Value::String(s.to_owned()))
}

/// Port of `readRequestHeader` (`packages/core/src/workspace/collections.ts:96`).
pub fn read_request_header(file_path: String) -> Result<Value, String> {
    let fail = |message: String| format!("failed to parse {file_path}: {message}");
    if file_path.contains('\0') {
        let what = "The argument 'path' must be a string, Uint8Array, or URL without null bytes.";
        return Err(fail(format!("{what} Received {}", inspect(&file_path))));
    }
    let base = file_path.trim_end_matches('/');
    let units = crate::utf16::units(base.rsplit('/').next().unwrap_or(base));
    let fallback_name =
        js::utf16_string(&units[..units.len().saturating_sub(REQUEST_SUFFIX_UNITS)]);
    let bytes = std::fs::read(&file_path).map_err(|e| fail(io_message(&e, &file_path)))?;
    let raw = match parse_yaml(&String::from_utf8_lossy(&bytes)).map_err(fail)? {
        V::Null => V::Map(Vec::new()),
        raw => raw,
    };
    let kind = raw.str("$kind").unwrap_or("unknown");
    let label = match kind {
        "http-request" => Some(
            raw.str("method")
                .filter(|m| !m.is_empty())
                .unwrap_or("GET")
                .to_uppercase(),
        ),
        "grpc-request" => raw
            .str("methodPath")
            .and_then(|p| p.rsplit('.').next())
            .map(str::to_owned),
        _ => None,
    };
    let auth = match raw.get("auth") {
        Some(auth @ V::Map(_)) => Some(
            auth.str("type")
                .map(|t| t.trim_matches(is_js_space).to_lowercase()),
        ),
        Some(V::Other) => Some(None),
        _ => None,
    };
    let auth = auth.map(|t| {
        t.filter(|t| !t.is_empty())
            .unwrap_or_else(|| "noauth".into())
    });
    Ok(serde_json::json!({
        "name": raw.str("name").filter(|n| !n.is_empty()).map_or(fallback_name, |n| Value::String(n.into())),
        "kind": kind,
        "order": match raw.get("order") { Some(V::Num(x)) => js::number(*x), _ => js::undefined() },
        "label": string_or_undefined(label.as_deref()),
        "auth": string_or_undefined(auth.as_deref()),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolved(s: &str) -> String {
        format!("{:?}", resolve_core(s, None))
    }

    #[test]
    fn resolves_plain_scalars_with_the_core_schema() {
        assert_eq!(resolved("~"), "Some(Null)");
        assert_eq!(resolved("True"), "Some(Bool(true))");
        assert_eq!(resolved("yes"), "None");
        assert_eq!(resolved("0o17"), "Some(Num(15.0))");
        assert_eq!(resolved("0x1F"), "Some(Num(31.0))");
        assert_eq!(resolved("-.inf"), "Some(Num(-inf))");
        assert_eq!(resolved("+1.5e3"), "Some(Num(1500.0))");
        assert_eq!(resolved("1."), "Some(Num(1.0))");
        assert_eq!(resolved("0b1"), "None");
        assert_eq!(resolved("1_000"), "None");
    }

    #[test]
    fn rejects_duplicate_keys_and_multiple_documents() {
        assert!(parse_yaml("a: 1\na: 2").is_err());
        assert!(parse_yaml("1: a\n0x1: b").is_err());
        assert!(parse_yaml("1: a\n\"1\": b").is_ok());
        assert!(parse_yaml("a: 1\n---\nb: 2").is_err());
    }

    #[test]
    fn follows_aliases_and_tags() {
        let raw =
            parse_yaml("x: &a {type: ' Bearer '}\nauth: *a\nname: !!str 12\norder: !!int '7'")
                .unwrap_or(V::Null);
        assert!(matches!(raw.get("auth"), Some(V::Map(_))));
        assert_eq!(raw.str("name"), Some("12"));
        assert!(matches!(raw.get("order"), Some(V::Num(n)) if *n == 7.0));
    }

    #[test]
    fn reads_a_tab_after_a_colon_and_a_byte_order_mark() {
        let raw = parse_yaml("\u{feff}name:\tTabbed\nauth: !!set {a: ~}").unwrap_or(V::Null);
        assert_eq!(raw.str("name"), Some("Tabbed"));
        assert!(matches!(raw.get("auth"), Some(V::Other)));
        assert!(parse_yaml("auth: !!set {a: 1}").is_err());
    }

    #[test]
    fn quotes_like_util_inspect() {
        assert_eq!(inspect("a\0b"), "'a\\x00b'");
        assert_eq!(inspect("it's"), "\"it's\"");
    }
}
