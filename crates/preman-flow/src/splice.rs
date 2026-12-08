//! Writes to a `.flow` file as splices (decision 4, in the spirit of record 069): one value's
//! bytes are replaced, or one entry is added at the end of its map, and every other byte of the
//! file stays as it was. Postman rewrites the whole file when it saves; preman must not, or a
//! diff of a one-field edit would be the whole flow.

use preman_errors::PremanError;
use serde::Serialize;
use serde_json::Value;
use serde_json::ser::{PrettyFormatter, Serializer};

use crate::file::spans;

/// What a file with no indented line is assumed to use: Postman's exports indent with tabs.
const DEFAULT_INDENT: &str = "\t";
const LF: &str = "\n";
const CRLF: &str = "\r\n";

/// `text` with the value at `pointer` replaced by `value`, written at the indentation its line
/// already has.
pub fn replace_value(text: &str, pointer: &[&str], value: &Value) -> Result<String, PremanError> {
    let span = spans::locate(text, pointer).ok_or_else(|| missing(pointer))?;
    let indent = line_indent(text, span.start);
    let rendered = render(value, &indent_unit(text), indent, newline(text))?;
    Ok(format!(
        "{}{rendered}{}",
        &text[..span.start],
        &text[span.end..]
    ))
}

/// `text` with `key: value` added as the last entry of the object at `map_pointer`, indented like
/// its siblings. A key the map already has is an error: an insert never overwrites.
pub fn insert_entry(
    text: &str,
    map_pointer: &[&str],
    key: &str,
    value: &Value,
) -> Result<String, PremanError> {
    let span = spans::locate(text, map_pointer).ok_or_else(|| missing(map_pointer))?;
    let members = spans::object_members(text, span.start).ok_or_else(|| {
        PremanError::new(format!(
            "the flow file's {} is not an object",
            pointer_text(map_pointer)
        ))
    })?;
    if members.iter().any(|member| member.key == key) {
        return Err(PremanError::new(format!(
            "the flow file's {} already has \"{key}\"",
            pointer_text(map_pointer)
        )));
    }
    let unit = indent_unit(text);
    let eol = newline(text);
    let quoted_key = serde_json::to_string(key).map_err(serialize_error)?;
    let Some(last) = members.last() else {
        let parent = line_indent(text, span.start);
        let indent = format!("{parent}{unit}");
        let rendered = render(value, &unit, &indent, eol)?;
        return Ok(format!(
            "{}{{{eol}{indent}{quoted_key}: {rendered}{eol}{parent}}}{}",
            &text[..span.start],
            &text[span.end..]
        ));
    };
    let first = &members[0];
    let on_own_lines = text[span.start..first.key_start].contains('\n');
    let entry = if on_own_lines {
        let indent = line_indent(text, first.key_start);
        format!(
            ",{eol}{indent}{quoted_key}: {}",
            render(value, &unit, indent, eol)?
        )
    } else {
        let compact = serde_json::to_string(value).map_err(serialize_error)?;
        format!(", {quoted_key}: {compact}")
    };
    let at = last.value.end;
    Ok(format!("{}{entry}{}", &text[..at], &text[at..]))
}

/// `text` without the entry `key` of the object at `map_pointer`: the entry's bytes and one of
/// the separators around it go, the rest of the file stays. The map's last entry leaves `{}`.
pub fn remove_entry(text: &str, map_pointer: &[&str], key: &str) -> Result<String, PremanError> {
    let span = spans::locate(text, map_pointer).ok_or_else(|| missing(map_pointer))?;
    let members = spans::object_members(text, span.start).ok_or_else(|| {
        PremanError::new(format!(
            "the flow file's {} is not an object",
            pointer_text(map_pointer)
        ))
    })?;
    let index = members
        .iter()
        .position(|member| member.key == key)
        .ok_or_else(|| {
            PremanError::new(format!(
                "the flow file's {} has no \"{key}\"",
                pointer_text(map_pointer)
            ))
        })?;
    let cut = match index {
        _ if members.len() == 1 => {
            return Ok(format!("{}{{}}{}", &text[..span.start], &text[span.end..]));
        }
        0 => members[0].key_start..members[1].key_start,
        _ => members[index - 1].value.end..members[index].value.end,
    };
    Ok(format!("{}{}", &text[..cut.start], &text[cut.end..]))
}

/// The whitespace a line holds before its first character.
fn line_indent(text: &str, at: usize) -> &str {
    let line_start = text[..at].rfind('\n').map_or(0, |newline| newline + 1);
    let line = &text[line_start..];
    let width = line.len() - line.trim_start_matches([' ', '\t']).len();
    &line[..width]
}

/// The file's own indent unit: the leading whitespace of its first indented line.
fn indent_unit(text: &str) -> String {
    text.lines()
        .map(|line| &line[..line.len() - line.trim_start_matches([' ', '\t']).len()])
        .find(|indent| !indent.is_empty())
        .unwrap_or(DEFAULT_INDENT)
        .to_owned()
}

/// The line ending the file already uses: a file saved on Windows keeps its CRLF (record 069).
fn newline(text: &str) -> &'static str {
    if text.contains(CRLF) { CRLF } else { LF }
}

/// `value` pretty-printed with `unit`, its continuation lines shifted to `indent` and ended
/// with `eol`.
fn render(value: &Value, unit: &str, indent: &str, eol: &str) -> Result<String, PremanError> {
    let mut out = Vec::new();
    let mut serializer =
        Serializer::with_formatter(&mut out, PrettyFormatter::with_indent(unit.as_bytes()));
    value.serialize(&mut serializer).map_err(serialize_error)?;
    let pretty = String::from_utf8(out).map_err(|error| PremanError::new(error.to_string()))?;
    Ok(pretty.replace(LF, &format!("{eol}{indent}")))
}

fn pointer_text(pointer: &[&str]) -> String {
    format!("/{}", pointer.join("/"))
}

fn missing(pointer: &[&str]) -> PremanError {
    PremanError::new(format!(
        "the flow file has no value at {}",
        pointer_text(pointer)
    ))
}

fn serialize_error(error: serde_json::Error) -> PremanError {
    PremanError::new(format!("cannot write the flow value: {error}"))
}
