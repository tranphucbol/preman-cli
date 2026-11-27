//! Reading a document as the `yaml` package does with its default options (YAML 1.2, core schema,
//! unique keys), keeping where each node sits in the source so an edit can splice one value.
//!
//! The events come from `saphyr_parser`; this module composes them, so scalar resolution,
//! explicit tags, aliases, key stringification and the duplicate-key check follow `yaml`.
//! The errors `yaml` raises itself (repeated keys, a second document, sets, aliases) keep its text
//! and position; a syntax error's text is the parser's, not `yaml`'s (ADR-003).

use crate::value::{Map, Other, Value, number_to_string};
use saphyr_parser::{Event, Parser, ScalarStyle, Span, Tag};
use std::collections::HashMap;

const CORE: &str = "tag:yaml.org,2002:";
const DUPLICATE_KEY: &str = "Map keys must be unique";
const MULTIPLE_DOCUMENTS: &str =
    "Source contains multiple documents; please use YAML.parseAllDocuments()";
const BAD_SET: &str = "Set items must all have null values";
const UNRESOLVED_ALIAS: &str = "Unresolved alias (the anchor must be set before the alias)";
const CONTEXT_WIDTH: usize = 80;
const DOCUMENT_MARKER: &str = "---";

/// `prettifyError`: the position and the source line `yaml` appends to the errors it raises
/// itself, for the error spanning `start..end` (byte offsets into `src`).
pub fn located(src: &str, message: &str, start: usize, end: usize) -> String {
    let units: Vec<u16> = src.encode_utf16().collect();
    let to_units = |byte: usize| src[..byte.min(src.len())].encode_utf16().count();
    let mut line_starts = vec![0];
    line_starts.extend(
        units
            .iter()
            .enumerate()
            .filter(|(_, u)| **u == 0x0a)
            .map(|(i, _)| i + 1),
    );
    let line_col = |pos: usize| {
        let line = line_starts.iter().filter(|s| **s <= pos).count();
        (line, pos - line_starts[line - 1] + 1)
    };
    let (line, col) = line_col(to_units(start));
    let (end_line, end_col) = line_col(to_units(end));
    let mut out = format!("{message} at line {line}, column {col}");
    let mut ci = col - 1;
    let line_end = line_starts.get(line).copied().unwrap_or(units.len());
    let mut text = units[line_starts[line - 1]..line_end].to_vec();
    while matches!(text.last(), Some(0x0a | 0x0d)) {
        text.pop();
    }
    let ellipsis = u16::try_from(u32::from('…')).unwrap_or(0x2026);
    if ci >= 60 && text.len() > CONTEXT_WIDTH {
        let trim = (ci - 39).min(text.len() - 79);
        text = std::iter::once(ellipsis)
            .chain(text[trim..].iter().copied())
            .collect();
        ci -= trim - 1;
    }
    if text.len() > CONTEXT_WIDTH {
        text.truncate(79);
        text.push(ellipsis);
    }
    if line > 1 && text.iter().take(ci).all(|u| *u == 0x20) {
        let mut prev = units[line_starts[line - 2]..line_starts[line - 1]].to_vec();
        if prev.len() > CONTEXT_WIDTH {
            prev.truncate(79);
            prev.extend("…\n".encode_utf16());
        }
        prev.extend(text);
        text = prev;
    }
    if text.iter().any(|u| *u != 0x20) {
        let count = if end_line == line && end_col > col {
            (end_col - col).min(CONTEXT_WIDTH.saturating_sub(ci)).max(1)
        } else {
            1
        };
        let pointer = format!("{}{}", " ".repeat(ci), "^".repeat(count));
        out.push_str(&format!(
            ":\n\n{}\n{pointer}\n",
            String::from_utf16_lossy(&text)
        ));
    }
    out
}

/// Where a node whose span starts at its anchor or tag starts its content.
fn after_properties(src: &str, mut at: usize) -> usize {
    while src[at..].starts_with(['&', '!']) {
        let token = src[at..]
            .find(char::is_whitespace)
            .unwrap_or(src.len() - at);
        let rest = &src[at + token..];
        at += token + (rest.len() - rest.trim_start_matches([' ', '\t']).len());
    }
    at
}

/// The anchor name an alias at `at` names: `*name` up to a space or flow indicator.
fn alias_name(src: &str, at: usize) -> &str {
    let rest = src[at..].strip_prefix('*').unwrap_or(&src[at..]);
    let end = rest
        .find(|c: char| c.is_whitespace() || ",[]{}".contains(c))
        .unwrap_or(rest.len());
    &rest[..end]
}

/// How strictly to read: `yaml.parse` refuses a repeated key or a second document, while
/// `parseDocument(...).toJS()` records them as errors and goes on (last value wins, first
/// document only).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Strict,
    Lenient,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Plain,
    Single,
    Double,
    Literal,
    Folded,
}

/// A composed node with its byte range in the source text.
#[derive(Clone, Debug)]
pub struct Node {
    pub start: usize,
    pub end: usize,
    pub kind: Kind,
    /// What `toJS` gives for this node.
    pub value: Value,
}

#[derive(Clone, Debug)]
pub enum Kind {
    Scalar {
        style: Style,
    },
    Seq {
        flow: bool,
        items: Vec<Node>,
    },
    Map {
        flow: bool,
        pairs: Vec<(Node, Node)>,
    },
    Alias,
}

impl Node {
    pub fn is_collection(&self) -> bool {
        matches!(self.kind, Kind::Seq { .. } | Kind::Map { .. })
    }

    /// The value node under scalar key `key` of a map node, as `YAMLMap#get(key, true)` finds it.
    pub fn pair(&self, key: &str) -> Option<&(Node, Node)> {
        let Kind::Map { pairs, .. } = &self.kind else {
            return None;
        };
        pairs.iter().find(|(k, _)| {
            matches!(k.kind, Kind::Scalar { .. }) && k.value == Value::Str(key.into())
        })
    }
}

/// A parsed document: the source and its root node (`None` for an empty document).
#[derive(Clone, Debug)]
pub struct Document {
    pub text: String,
    pub root: Option<Node>,
}

impl Document {
    pub fn to_js(&self) -> Value {
        self.root.as_ref().map_or(Value::Null, |n| n.value.clone())
    }
}

/// `yaml.parse(text)`, or `parseDocument(text).toJS()` with `Mode::Lenient`.
pub fn parse(text: &str, mode: Mode) -> Result<Value, String> {
    Ok(parse_document(text, mode)?.to_js())
}

/// The document with source positions, for reading and for splicing.
pub fn parse_document(text: &str, mode: Mode) -> Result<Document, String> {
    let bom = if text.starts_with('\u{feff}') {
        '\u{feff}'.len_utf8()
    } else {
        0
    };
    let body = &text[bom..];
    let mut offsets: Vec<usize> = body.char_indices().map(|(i, _)| i + bom).collect();
    offsets.push(text.len());
    let mut c = Composer {
        parser: Parser::new_from_str(body),
        source: text,
        offsets,
        anchors: HashMap::new(),
        mode,
    };
    let root = c.document()?;
    Ok(Document {
        text: text.to_owned(),
        root,
    })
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
pub fn resolve_core(s: &str, only: Option<&str>) -> Option<Value> {
    let allow = |family: &str| only.is_none_or(|o| o == family);
    if allow("null") && matches!(s, "" | "~" | "null" | "Null" | "NULL") {
        return Some(Value::Null);
    }
    if allow("bool") && matches!(s, "true" | "True" | "TRUE" | "false" | "False" | "FALSE") {
        return Some(Value::Bool(s.starts_with(['t', 'T'])));
    }
    if allow("int") {
        if let Some(oct) = s.strip_prefix("0o").filter(|d| digits(d, 8)) {
            return Some(Value::Num(parse_radix(oct, 8)));
        }
        if digits(s.strip_prefix(['-', '+']).unwrap_or(s), 10) {
            return s.parse().ok().map(Value::Num);
        }
        if let Some(hex) = s.strip_prefix("0x").filter(|d| digits(d, 16)) {
            return Some(Value::Num(parse_radix(hex, 16)));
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
            return Some(Value::Num(if s.ends_with(['n', 'N']) {
                f64::NAN
            } else {
                inf
            }));
        }
        if is_float(s, true) || is_float(s, false) {
            return s.parse().ok().map(Value::Num);
        }
    }
    None
}

fn tag_name(tag: Option<&Tag>) -> Option<String> {
    tag.map(|t| format!("{}{}", t.handle, t.suffix))
}

fn scalar_value(text: &str, style: ScalarStyle, tag: Option<&Tag>) -> Value {
    let name = tag_name(tag);
    let core = name.as_deref().and_then(|n| n.strip_prefix(CORE));
    match (name.as_deref(), core) {
        (None, _) if style == ScalarStyle::Plain => {
            resolve_core(text, None).unwrap_or_else(|| Value::Str(text.into()))
        }
        (_, Some(family @ ("null" | "bool" | "int" | "float"))) => {
            resolve_core(text, Some(family)).unwrap_or_else(|| Value::Str(text.into()))
        }
        (_, Some("binary")) => Value::Other(Other::Binary),
        (_, Some("timestamp")) => Value::Other(Other::Date),
        _ => Value::Str(text.into()),
    }
}

/// The JS property name `toJS` gives a key (`stringifyKey`).
fn js_key(key: &Value) -> String {
    match key {
        Value::Null => String::new(),
        Value::Str(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Num(n) => number_to_string(*n),
        Value::Seq(_) | Value::Map(_) => crate::emit::flow(key),
        Value::Other(_) => "[object Object]".into(),
    }
}

/// `a.value === b.value`, the unique-key test for two scalar keys.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(a), Value::Bool(b)) => a == b,
        (Value::Num(a), Value::Num(b)) => a == b,
        (Value::Str(a), Value::Str(b)) => a == b,
        _ => false,
    }
}

struct Composer<'a> {
    parser: Parser<'a, saphyr_parser::StrInput<'a>>,
    source: &'a str,
    /// Byte offset of each character of the body, then the text length.
    offsets: Vec<usize>,
    anchors: HashMap<usize, Value>,
    mode: Mode,
}

impl<'a> Composer<'a> {
    fn next(&mut self) -> Result<(Event<'a>, Span), String> {
        match self.parser.next_event() {
            Some(Ok(event)) => Ok(event),
            // `yaml` reads an alias to a missing anchor and fails on it when it builds the value.
            Some(Err(e)) if e.info().contains("unknown anchor") => {
                let at = self.at(e.marker().index());
                Err(format!(
                    "{UNRESOLVED_ALIAS}: {}",
                    alias_name(self.source, at)
                ))
            }
            Some(Err(e)) => Err(e.to_string()),
            None => Ok((Event::StreamEnd, Span::default())),
        }
    }

    /// `yaml` points a second document's error at its start, and spans the `---` of an empty one.
    fn second_document(&mut self, span: Span) -> String {
        let start = self.at(span.start.index());
        let explicit = self.source[start..].starts_with(DOCUMENT_MARKER);
        let empty = matches!(self.next(), Ok((Event::Scalar(text, ..), _)) if text.is_empty());
        let end = if explicit && empty {
            start + DOCUMENT_MARKER.len()
        } else {
            start
        };
        located(self.source, MULTIPLE_DOCUMENTS, start, end)
    }

    fn at(&self, index: usize) -> usize {
        self.offsets[index.min(self.offsets.len() - 1)]
    }

    fn document(&mut self) -> Result<Option<Node>, String> {
        let mut root: Option<Option<Node>> = None;
        loop {
            let (event, span) = self.next()?;
            match event {
                Event::StreamEnd => return Ok(root.flatten()),
                Event::DocumentStart(_) if root.is_some() => {
                    if self.mode == Mode::Strict {
                        return Err(self.second_document(span));
                    }
                    return Ok(root.flatten());
                }
                Event::DocumentStart(_) => {
                    let (event, span) = self.next()?;
                    let node = self.node(event, span)?;
                    let empty = matches!(node.kind, Kind::Scalar { .. })
                        && node.value == Value::Null
                        && node.start == node.end;
                    root = Some((!empty).then_some(node));
                }
                _ => {}
            }
        }
    }

    fn node(&mut self, event: Event<'a>, span: Span) -> Result<Node, String> {
        let start = self.at(span.start.index());
        let (node, anchor) = match event {
            Event::Alias(id) => {
                let value = self.anchors.get(&id).cloned().ok_or_else(|| {
                    format!("{UNRESOLVED_ALIAS}: {}", alias_name(self.source, start))
                })?;
                let end = self.at(span.end.index()).max(start);
                (
                    Node {
                        start,
                        end,
                        kind: Kind::Alias,
                        value,
                    },
                    0,
                )
            }
            Event::Scalar(text, style, anchor, tag) => {
                let value = scalar_value(&text, style, tag.as_deref());
                let style = match style {
                    ScalarStyle::Plain => Style::Plain,
                    ScalarStyle::SingleQuoted => Style::Single,
                    ScalarStyle::DoubleQuoted => Style::Double,
                    ScalarStyle::Literal => Style::Literal,
                    ScalarStyle::Folded => Style::Folded,
                };
                let end = self.scalar_end(start, self.at(span.end.index()), style, text.is_empty());
                (
                    Node {
                        start,
                        end,
                        kind: Kind::Scalar { style },
                        value,
                    },
                    anchor,
                )
            }
            Event::SequenceStart(anchor, tag) => {
                let flow = self.source[start..].starts_with('[');
                let mut items = Vec::new();
                let end = loop {
                    let (event, span) = self.next()?;
                    if matches!(event, Event::SequenceEnd) {
                        break self.at(span.end.index());
                    }
                    items.push(self.node(event, span)?);
                };
                let start = if flow {
                    start
                } else {
                    self.dash_before(start, items.first())
                };
                let end = if flow {
                    end.max(start)
                } else {
                    items.last().map_or(start, |n| n.end)
                };
                let value = if tag_is(tag.as_deref(), "omap") {
                    Value::Other(Other::OrderedMap)
                } else {
                    Value::Seq(items.iter().map(|n| n.value.clone()).collect())
                };
                (
                    Node {
                        start,
                        end,
                        kind: Kind::Seq { flow, items },
                        value,
                    },
                    anchor,
                )
            }
            Event::MappingStart(anchor, tag) => {
                let flow = self.source[start..].starts_with('{');
                let set = tag_is(tag.as_deref(), "set");
                let (pairs, end) = self.pairs()?;
                let mut map = Map::new();
                let mut keys: Vec<&Value> = Vec::new();
                for (k, v) in &pairs {
                    if self.mode == Mode::Strict
                        && matches!(k.kind, Kind::Scalar { .. })
                        && keys.iter().any(|seen| same(seen, &k.value))
                    {
                        let at = after_properties(self.source, k.start);
                        return Err(located(self.source, DUPLICATE_KEY, at, at));
                    }
                    if self.mode == Mode::Strict && set && v.value != Value::Null {
                        let tag = self.source[..start].rfind("!!set").unwrap_or(start);
                        let end = tag + "!!set".len();
                        return Err(located(self.source, BAD_SET, tag, end));
                    }
                    keys.push(&k.value);
                    map.insert(js_key(&k.value), v.value.clone());
                }
                let start = pairs
                    .first()
                    .map_or(start, |(k, _)| if flow { start } else { k.start });
                let end = if flow {
                    end.max(start)
                } else {
                    pairs.last().map_or(start, |(_, v)| v.end)
                };
                let value = if set {
                    Value::Other(Other::Set)
                } else {
                    Value::Map(map)
                };
                (
                    Node {
                        start,
                        end,
                        kind: Kind::Map { flow, pairs },
                        value,
                    },
                    anchor,
                )
            }
            other => return Err(format!("unexpected YAML event {other:?}")),
        };
        if anchor != 0 {
            self.anchors.insert(anchor, node.value.clone());
        }
        Ok(node)
    }

    fn pairs(&mut self) -> Result<(Vec<(Node, Node)>, usize), String> {
        let mut pairs = Vec::new();
        loop {
            let (event, span) = self.next()?;
            if matches!(event, Event::MappingEnd) {
                return Ok((pairs, self.at(span.end.index())));
            }
            let key = self.node(event, span)?;
            let (event, span) = self.next()?;
            let mut value = self.node(event, span)?;
            if value.start == value.end
                && matches!(
                    value.kind,
                    Kind::Scalar {
                        style: Style::Plain
                    }
                )
            {
                // An empty value sits right after its key's `:`, wherever the parser points.
                if let Some(i) = self.source[key.end..].find(':') {
                    let at = key.end + i + 1;
                    if self.source[key.end..key.end + i].trim().is_empty() {
                        (value.start, value.end) = (at, at);
                    }
                }
            }
            pairs.push((key, value));
        }
    }

    /// Where a block sequence starts: the `-` of its first item, which the parser does not
    /// always point at.
    fn dash_before(&self, start: usize, first: Option<&Node>) -> usize {
        let from = first.map_or(start, |n| n.start);
        let before = &self.source[..from];
        match before
            .trim_end_matches([' ', '\t', '\n', '\r'])
            .strip_suffix('-')
        {
            Some(rest) => rest.len(),
            None => from,
        }
    }

    /// The end of a scalar's source. The parser's own end is right for plain and double-quoted
    /// scalars; single-quoted and block scalars are measured here.
    fn scalar_end(&self, start: usize, end: usize, style: Style, empty: bool) -> usize {
        let src = self.source;
        match style {
            Style::Single => {
                let bytes = src.as_bytes();
                let mut i = start + 1;
                while i < bytes.len() {
                    if bytes[i] == b'\'' {
                        if bytes.get(i + 1) == Some(&b'\'') {
                            i += 2;
                            continue;
                        }
                        return i + 1;
                    }
                    i += 1;
                }
                bytes.len()
            }
            Style::Literal | Style::Folded => block_scalar_end(src, start),
            Style::Plain if empty => start,
            _ => end.max(start),
        }
    }
}

fn tag_is(tag: Option<&Tag>, suffix: &str) -> bool {
    tag.is_some_and(|t| t.handle == CORE && t.suffix == suffix)
}

fn indent_of(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

/// The end of a block scalar whose header starts at `start`: past the last line indented at
/// least as far as its first content line, trailing blank lines excluded.
pub fn block_scalar_end(src: &str, start: usize) -> usize {
    let header_end = src[start..].find('\n').map_or(src.len(), |i| start + i + 1);
    let header = &src[start..header_end];
    let explicit = header
        .trim_start_matches(['|', '>'])
        .chars()
        .take_while(|c| !c.is_whitespace())
        .find_map(|c| c.to_digit(10));
    let line_start = src[..start].rfind('\n').map_or(0, |i| i + 1);
    let parent = indent_of(&src[line_start..]);
    let mut content: Option<usize> = explicit.map(|d| parent + d as usize);
    let mut end = header_end;
    let mut pos = header_end;
    while pos < src.len() {
        let next = src[pos..].find('\n').map_or(src.len(), |i| pos + i + 1);
        let line = src[pos..next].trim_end_matches(['\n', '\r']);
        if line.trim().is_empty() {
            pos = next;
            continue;
        }
        let indent = indent_of(line);
        match content {
            None if indent <= parent => break,
            None => content = Some(indent),
            Some(need) if indent < need => break,
            Some(_) => {}
        }
        end = next;
        pos = next;
    }
    end
}

#[cfg(test)]
mod tests {
    use super::*;

    fn js(text: &str) -> Value {
        parse(text, Mode::Strict).unwrap_or(Value::Str("ERR".into()))
    }

    #[test]
    fn resolves_plain_scalars_with_the_core_schema() {
        let r = |s: &str| format!("{:?}", resolve_core(s, None));
        assert_eq!(r("~"), "Some(Null)");
        assert_eq!(r("True"), "Some(Bool(true))");
        assert_eq!(r("yes"), "None");
        assert_eq!(r("0o17"), "Some(Num(15.0))");
        assert_eq!(r("0x1F"), "Some(Num(31.0))");
        assert_eq!(r("-.inf"), "Some(Num(-inf))");
        assert_eq!(r("+1.5e3"), "Some(Num(1500.0))");
        assert_eq!(r("1."), "Some(Num(1.0))");
        assert_eq!(r("0b1"), "None");
        assert_eq!(r("1_000"), "None");
    }

    #[test]
    fn refuses_repeated_keys_only_when_strict() {
        assert!(parse("a: 1\na: 2", Mode::Strict).is_err());
        assert!(parse("1: a\n0x1: b", Mode::Strict).is_err());
        assert!(parse("1: a\n\"1\": b", Mode::Strict).is_ok());
        assert!(parse("a: 1\n---\nb: 2", Mode::Strict).is_err());
        let lenient = parse("a: 1\na: 2\n---\nb: 3", Mode::Lenient).unwrap_or(Value::Null);
        assert_eq!(lenient.get("a"), Some(&Value::Num(2.0)));
        assert_eq!(lenient.get("b"), None);
    }

    #[test]
    fn stringifies_keys_like_to_js() {
        let v = js("1: a\n~: b\ntrue: c\n1.50: d\n");
        let keys: Vec<String> = v
            .as_map()
            .map(|m| m.iter().map(|(k, _)| k.clone()).collect())
            .unwrap_or_default();
        assert_eq!(keys, ["1", "", "true", "1.5"]);
    }

    #[test]
    fn follows_aliases_tags_tabs_and_byte_order_marks() {
        let v = js(
            "\u{feff}x: &a {type: ' Bearer '}\nauth: *a\nname: !!str 12\norder: !!int '7'\nt:\tTabbed\n",
        );
        assert!(matches!(v.get("auth"), Some(Value::Map(_))));
        assert_eq!(v.get("name"), Some(&Value::Str("12".into())));
        assert_eq!(v.get("order"), Some(&Value::Num(7.0)));
        assert_eq!(v.get("t"), Some(&Value::Str("Tabbed".into())));
        assert_eq!(
            js("s: !!set {a: ~}").get("s"),
            Some(&Value::Other(Other::Set))
        );
        assert!(parse("s: !!set {a: 1}", Mode::Strict).is_err());
        assert_eq!(js(""), Value::Null);
        assert_eq!(js("# only a comment\n"), Value::Null);
    }

    #[test]
    fn measures_each_node_in_the_source() {
        let text = "name: x\nvalues:\n- key: a\n  value: 'b' # c\n- key: q\n  value: |\n    one\n\n    two\n\n# tail\nother: [1, 2]\n";
        let doc = parse_document(text, Mode::Strict).unwrap_or(Document {
            text: String::new(),
            root: None,
        });
        let root = doc.root.as_ref();
        let slice = |n: &Node| text[n.start..n.end].to_string();
        let values = root.and_then(|r| r.pair("values")).map(|(_, v)| v);
        assert_eq!(
            values.map(slice).as_deref(),
            Some("- key: a\n  value: 'b' # c\n- key: q\n  value: |\n    one\n\n    two\n")
        );
        let Some(Kind::Seq { items, .. }) = values.map(|v| &v.kind) else {
            panic!("not a sequence")
        };
        assert_eq!(
            items[0].pair("value").map(|(_, v)| slice(v)).as_deref(),
            Some("'b'")
        );
        assert_eq!(
            items[1].pair("value").map(|(_, v)| slice(v)).as_deref(),
            Some("|\n    one\n\n    two\n")
        );
        let other = root.and_then(|r| r.pair("other")).map(|(_, v)| slice(v));
        assert_eq!(other.as_deref(), Some("[1, 2]"));
    }
}
