//! Writing values the way the `yaml` package's `stringify` does with `lineWidth: 0`: block
//! collections, two-space indent, sequences indented under their key, and each string in the
//! plainest style that reads back as the same string.
//!
//! `lineWidth: 0` turns folding off, so a long line stays one line. A caller of `stringify` that
//! keeps the default width (80) gets the same text here, unfolded: the value it reads back is the
//! same, the bytes are not (ADR-013 compares edits parsed).

use crate::parse::{Style, resolve_core};
use crate::value::{Value, number_to_string};

const INDENT_STEP: &str = "  ";
const MIN_MULTI_LINE_LENGTH: usize = 40;

/// Where a scalar is written.
#[derive(Clone, Debug, Default)]
pub struct Ctx {
    pub indent: String,
    pub implicit_key: bool,
    pub in_flow: bool,
    force_block_indent: bool,
}

impl Ctx {
    /// A value at `indent` in block context.
    pub fn block(indent: &str) -> Ctx {
        Ctx {
            indent: indent.into(),
            ..Ctx::default()
        }
    }

    /// A value inside a flow collection whose items sit at `indent`.
    pub fn flow(indent: &str) -> Ctx {
        Ctx {
            indent: indent.into(),
            in_flow: true,
            ..Ctx::default()
        }
    }

    /// A key at `indent`.
    pub fn key(indent: &str) -> Ctx {
        Ctx {
            indent: indent.into(),
            implicit_key: true,
            ..Ctx::default()
        }
    }
}

/// `stringify(value, { lineWidth: 0 })`: the document text, newline included.
pub fn stringify(value: &Value) -> String {
    let mut out = node(value, &Ctx::default());
    out.push('\n');
    out
}

/// A collection key as `toJS` names it: the collection in flow style.
pub fn flow(value: &Value) -> String {
    node(value, &Ctx::flow(""))
}

/// One value at `ctx`, without a trailing newline.
pub fn node(value: &Value, ctx: &Ctx) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Num(n) => number(*n),
        Value::Str(s) => string(s, None, ctx),
        Value::Seq(items) if items.is_empty() => "[]".into(),
        Value::Map(map) if map.is_empty() => "{}".into(),
        Value::Seq(items) if ctx.in_flow => {
            let inner = Ctx::flow(&format!("{}{INDENT_STEP}", ctx.indent));
            let parts: Vec<String> = items.iter().map(|v| node(v, &inner)).collect();
            format!("[ {} ]", parts.join(", "))
        }
        Value::Map(map) if ctx.in_flow => {
            let inner = format!("{}{INDENT_STEP}", ctx.indent);
            let parts: Vec<String> = map.iter().map(|(k, v)| pair(k, v, &inner, true)).collect();
            format!("{{ {} }}", parts.join(", "))
        }
        Value::Seq(items) => {
            let item_indent = format!("{}{INDENT_STEP}", ctx.indent);
            let lines: Vec<String> = items
                .iter()
                .map(|v| format!("- {}", node(v, &Ctx::block(&item_indent))))
                .collect();
            lines.join(&format!("\n{}", ctx.indent))
        }
        Value::Map(map) => {
            let lines: Vec<String> = map
                .iter()
                .map(|(k, v)| pair(k, v, &ctx.indent, false))
                .collect();
            lines.join(&format!("\n{}", ctx.indent))
        }
        Value::Other(_) => "{}".into(),
    }
}

/// `stringifyNumber`.
pub fn number(n: f64) -> String {
    if n.is_nan() {
        ".nan".into()
    } else if n.is_infinite() {
        if n < 0.0 { "-.inf" } else { ".inf" }.into()
    } else if n == 0.0 && n.is_sign_negative() {
        "-0".into()
    } else {
        number_to_string(n)
    }
}

/// `stringifyPair` for a string key, its collection at `indent`.
fn pair(key: &str, value: &Value, indent: &str, in_flow: bool) -> String {
    let inner = format!("{indent}{INDENT_STEP}");
    let key_ctx = Ctx {
        in_flow,
        ..Ctx::key(&inner)
    };
    let key_str = string(key, None, &key_ctx);
    let explicit = !in_flow && key_str.chars().count() > 1024;
    let mut out = if explicit {
        format!("? {key_str}\n{indent}:")
    } else {
        format!("{key_str}:")
    };
    let value_ctx = Ctx {
        in_flow,
        ..Ctx::block(&inner)
    };
    let value_str = node(value, &value_ctx);
    let collection = matches!(value, Value::Seq(_) | Value::Map(_));
    let ws = if !explicit && collection {
        let empty = matches!(value, Value::Seq(v) if v.is_empty())
            || matches!(value, Value::Map(m) if m.is_empty());
        let flow = in_flow || empty;
        if value_str.contains('\n') || !flow {
            format!("\n{inner}")
        } else {
            " ".into()
        }
    } else if value_str.is_empty() || value_str.starts_with('\n') {
        String::new()
    } else {
        " ".into()
    };
    out.push_str(&ws);
    out.push_str(&value_str);
    out
}

/// `/^(%|---|\.\.\.)/m`.
fn contains_document_marker(s: &str) -> bool {
    s.split('\n')
        .any(|line| line.starts_with('%') || line.starts_with("---") || line.starts_with("..."))
}

fn forces_double(c: char) -> bool {
    matches!(c, '\u{0}'..='\u{8}' | '\u{b}'..='\u{1f}' | '\u{7f}'..='\u{9f}')
}

/// `stringifyString` for a string value; `style` is the scalar's own style when it has one.
pub fn string(value: &str, style: Option<Style>, ctx: &Ctx) -> String {
    let style = if style != Some(Style::Double) && value.chars().any(forces_double) {
        Some(Style::Double)
    } else {
        style
    };
    match style {
        Some(Style::Literal | Style::Folded) if ctx.implicit_key || ctx.in_flow => {
            quoted(value, ctx)
        }
        Some(Style::Literal | Style::Folded) => block(value, ctx),
        Some(Style::Double) => double_quoted(value, ctx),
        Some(Style::Single) => single_quoted(value, ctx),
        Some(Style::Plain) => plain(value, true, ctx),
        None => plain(value, false, ctx),
    }
}

fn quoted(value: &str, ctx: &Ctx) -> String {
    let (has_double, has_single) = (value.contains('"'), value.contains('\''));
    if has_double && !has_single {
        single_quoted(value, ctx)
    } else {
        double_quoted(value, ctx)
    }
}

fn doc_indent(value: &str, ctx: &Ctx) -> String {
    if !ctx.indent.is_empty() {
        ctx.indent.clone()
    } else if ctx.force_block_indent || contains_document_marker(value) {
        INDENT_STEP.into()
    } else {
        String::new()
    }
}

fn double_quoted(value: &str, ctx: &Ctx) -> String {
    let json = serde_json::to_string(value).unwrap_or_default();
    let units = json.encode_utf16().count();
    let j: Vec<char> = json.chars().collect();
    let at = |i: usize| j.get(i).copied().unwrap_or('\0');
    let slice = |a: usize, b: usize| j[a.min(j.len())..b.min(j.len())].iter().collect::<String>();
    let indent = if ctx.indent.is_empty() && contains_document_marker(value) {
        INDENT_STEP.to_string()
    } else {
        ctx.indent.clone()
    };
    let mut out = String::new();
    let mut start = 0;
    let mut i = 0;
    while i < j.len() {
        let mut ch = j[i];
        if ch == ' ' && at(i + 1) == '\\' && at(i + 2) == 'n' {
            out.push_str(&slice(start, i));
            out.push_str("\\ ");
            i += 1;
            start = i;
            ch = '\\';
        }
        if ch == '\\' {
            match at(i + 1) {
                'u' => {
                    out.push_str(&slice(start, i));
                    let code = slice(i + 2, i + 6);
                    match code.as_str() {
                        "0000" => out.push_str("\\0"),
                        "0007" => out.push_str("\\a"),
                        "000b" => out.push_str("\\v"),
                        "001b" => out.push_str("\\e"),
                        "0085" => out.push_str("\\N"),
                        "00a0" => out.push_str("\\_"),
                        "2028" => out.push_str("\\L"),
                        "2029" => out.push_str("\\P"),
                        _ if code.starts_with("00") => {
                            out.push_str("\\x");
                            out.push_str(&code[2..]);
                        }
                        _ => out.push_str(&slice(i, i + 6)),
                    }
                    i += 5;
                    start = i + 1;
                }
                'n' if ctx.implicit_key || at(i + 2) == '"' || units < MIN_MULTI_LINE_LENGTH => {
                    i += 1
                }
                'n' => {
                    out.push_str(&slice(start, i));
                    out.push_str("\n\n");
                    while at(i + 2) == '\\' && at(i + 3) == 'n' && at(i + 4) != '"' {
                        out.push('\n');
                        i += 2;
                    }
                    out.push_str(&indent);
                    if at(i + 2) == ' ' {
                        out.push('\\');
                    }
                    i += 1;
                    start = i + 1;
                }
                _ => i += 1,
            }
        }
        i += 1;
    }
    if start > 0 {
        out.push_str(&slice(start, j.len()));
        out
    } else {
        json
    }
}

fn single_quoted(value: &str, ctx: &Ctx) -> String {
    let around_newline = value.contains(" \n")
        || value.contains("\t\n")
        || value.contains("\n ")
        || value.contains("\n\t");
    if (ctx.implicit_key && value.contains('\n')) || around_newline {
        return double_quoted(value, ctx);
    }
    let indent = doc_indent(
        value,
        &Ctx {
            force_block_indent: false,
            ..ctx.clone()
        },
    );
    format!(
        "'{}'",
        newline_runs(&value.replace('\'', "''"), &format!("\n{indent}"))
    )
}

/// `s.replace(/\n+/g, "$&" + after)`.
fn newline_runs(s: &str, after: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        out.push(c);
        if c == '\n' && chars.peek() != Some(&'\n') {
            out.push_str(after);
        }
    }
    out
}

/// `/[\n\t ,[\]{}#&*!|>'"%@`]|^[?-]$|^[?-][ \t]|[\n:][ \t]|[ \t]\n|[\n\t ]#|[\n\t :]$/`, the
/// strings that cannot be written plain.
fn needs_quotes(v: &str) -> bool {
    let b = v.as_bytes();
    let first = b.first().copied();
    if first.is_some_and(|c| b"\n\t ,[]{}#&*!|>'\"%@`".contains(&c)) {
        return true;
    }
    if matches!(first, Some(b'?' | b'-')) && (b.len() == 1 || matches!(b[1], b' ' | b'\t')) {
        return true;
    }
    if b.windows(2).any(|w| {
        (matches!(w[0], b'\n' | b':') && matches!(w[1], b' ' | b'\t'))
            || (matches!(w[0], b' ' | b'\t') && w[1] == b'\n')
            || (matches!(w[0], b'\n' | b'\t' | b' ') && w[1] == b'#')
    }) {
        return true;
    }
    b.last()
        .is_some_and(|c| matches!(c, b'\n' | b'\t' | b' ' | b':'))
}

fn plain(value: &str, typed_plain: bool, ctx: &Ctx) -> String {
    if (ctx.implicit_key && value.contains('\n'))
        || (ctx.in_flow && value.contains(['[', ']', '{', '}', ',']))
    {
        return quoted(value, ctx);
    }
    if needs_quotes(value) {
        return if ctx.implicit_key || ctx.in_flow || !value.contains('\n') {
            quoted(value, ctx)
        } else {
            block(value, ctx)
        };
    }
    if !ctx.implicit_key && !ctx.in_flow && !typed_plain && value.contains('\n') {
        return block(value, ctx);
    }
    if contains_document_marker(value) {
        if ctx.indent.is_empty() {
            return block(
                value,
                &Ctx {
                    force_block_indent: true,
                    ..ctx.clone()
                },
            );
        } else if ctx.implicit_key && ctx.indent == INDENT_STEP {
            return quoted(value, ctx);
        }
    }
    let text = newline_runs(value, &format!("\n{}", ctx.indent));
    if resolve_core(&text, None).is_some() {
        return quoted(value, ctx);
    }
    text
}

/// `blockString`, always literal: with folding off a folded scalar reads back the same written
/// literal, so `>` is kept only by the caller that splices it untouched.
fn block(value: &str, ctx: &Ctx) -> String {
    let trailing_space_line = value.rfind('\n').is_some_and(|i| {
        i + 1 < value.len() && value[i + 1..].bytes().all(|b| b == b' ' || b == b'\t')
    });
    if trailing_space_line {
        return quoted(value, ctx);
    }
    let indent = doc_indent(value, ctx);
    if value.is_empty() {
        return "|\n".into();
    }
    let end_start = value.trim_end_matches(['\n', '\t', ' ']).len();
    let mut end = value[end_start..].to_string();
    let chomp = match end.find('\n') {
        None => "-",
        Some(nl) if end_start == 0 || nl != end.len() - 1 => "+",
        Some(_) => "",
    };
    let mut body = value.to_string();
    if !end.is_empty() {
        body.truncate(end_start);
        if end.ends_with('\n') {
            end.pop();
        }
        end = inner_newline_runs(&end, &indent);
    }
    let mut start_with_space = false;
    let mut start_nl: Option<usize> = None;
    for (i, c) in body.char_indices() {
        match c {
            ' ' => start_with_space = true,
            '\n' => start_nl = Some(i),
            _ => break,
        }
    }
    let mut start = String::new();
    if let Some(nl) = start_nl {
        start = body[..=nl].to_string();
        body = body[nl + 1..].to_string();
        start = newline_runs(&start, &indent);
    }
    let size = if indent.is_empty() { "1" } else { "2" };
    let header = format!("{}{chomp}", if start_with_space { size } else { "" });
    let body = newline_runs(&body, &indent);
    format!("|{header}\n{indent}{start}{body}{end}")
}

/// `s.replace(/(^|(?<!\n))\n+(?!\n|$)/g, "$&" + indent)`: each run of newlines that does not
/// end the string gets the indent after it.
fn inner_newline_runs(s: &str, indent: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        out.push(c);
        if c == '\n' && chars.peek().is_some_and(|n| *n != '\n') {
            out.push_str(indent);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::Map;

    fn s(v: &str) -> String {
        string(v, None, &Ctx::block(""))
    }

    #[test]
    fn writes_each_string_in_the_plainest_style() {
        assert_eq!(s("hello"), "hello");
        assert_eq!(s("1"), "\"1\"");
        assert_eq!(s("true"), "\"true\"");
        assert_eq!(s("yes"), "yes");
        assert_eq!(s(""), "\"\"");
        assert_eq!(s("a: b"), "\"a: b\"");
        assert_eq!(s("say \"hi\""), "say \"hi\"");
        assert_eq!(s("\"hi\" there"), "'\"hi\" there'");
        assert_eq!(s("it's: x"), "\"it's: x\"");
        assert_eq!(s("- x"), "\"- x\"");
        assert_eq!(s("a\u{1}b"), "\"a\\x01b\"");
        assert_eq!(s(".inf"), "\".inf\"");
        assert_eq!(s("2020-01-01"), "2020-01-01");
    }

    #[test]
    fn writes_multi_line_strings_as_literal_blocks() {
        assert_eq!(s("a\nb"), "|-\na\nb");
        assert_eq!(s("a\nb\n"), "|\na\nb");
        assert_eq!(string("a\nb", None, &Ctx::block("  ")), "|-\n  a\n  b");
        assert_eq!(string(" a\nb", None, &Ctx::block("  ")), "|2-\n   a\n  b");
        assert_eq!(string("a\n", None, &Ctx::key("  ")), "\"a\\n\"");
    }

    #[test]
    fn stringifies_a_document() {
        let item: Map = [
            ("key".to_string(), Value::Str("a".into())),
            ("value".to_string(), Value::Num(1.0)),
        ]
        .into_iter()
        .collect();
        let doc: Map = [
            ("name".to_string(), Value::Str("x".into())),
            (
                "values".to_string(),
                Value::Seq(vec![Value::Map(item), Value::Seq(vec![])]),
            ),
            ("empty".to_string(), Value::Map(Map::new())),
            (
                "nested".to_string(),
                Value::Map([("n".to_string(), Value::Null)].into_iter().collect()),
            ),
            ("text".to_string(), Value::Str("one\ntwo".into())),
        ]
        .into_iter()
        .collect();
        assert_eq!(
            stringify(&Value::Map(doc)),
            "name: x\nvalues:\n  - key: a\n    value: 1\n  - []\nempty: {}\nnested:\n  n: null\ntext: |-\n  one\n  two\n"
        );
        assert_eq!(number(f64::NAN), ".nan");
        assert_eq!(number(-0.0), "-0");
    }
}
