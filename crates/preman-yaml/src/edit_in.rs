//! `doc.setIn(path, doc.createNode(value))` and `doc.deleteIn(path)` followed by
//! `doc.toString()`, spliced into the text the way [`crate::edit`] splices (ADR-013).
//!
//! A block map or block sequence on the way takes the splice. Anything else on the path (a flow
//! collection, an alias, a sparse index, a removal that would leave a collection empty or start a
//! `- ` line) re-prints the whole document with [`emit::stringify`], as the `yaml` package always
//! does: the result reads back the same either way, only the untouched bytes differ.

use crate::edit::{NOT_A_COLLECTION, column, document, insert_line_after, spaces, splice};
use crate::emit::{self, Ctx};
use crate::parse::{self, Kind, Mode, Node};
use crate::value::{Map, Value};

/// One step of a path: a map key or a sequence index, as the window sends them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Key(String),
    Index(usize),
}

impl Step {
    /// `String(key)`.
    fn text(&self) -> String {
        match self {
            Step::Key(k) => k.clone(),
            Step::Index(i) => i.to_string(),
        }
    }

    /// `asItemIndex`: what a sequence makes of the step.
    fn index(&self) -> Option<usize> {
        match self {
            Step::Index(i) => Some(*i),
            Step::Key(k) => k.parse().ok().filter(|_| !k.starts_with('+')),
        }
    }
}

/// `Expected YAML collection at ${key}. Remaining path: ${rest}`.
fn not_a_collection_at(step: &Step, rest: &[Step]) -> String {
    let rest: Vec<String> = rest.iter().map(Step::text).collect();
    format!(
        "Expected YAML collection at {}. Remaining path: {}",
        step.text(),
        rest.join(",")
    )
}

fn invalid_index(step: &Step) -> String {
    format!("Expected a valid index, not {}.", step.text())
}

/// `collectionFromPath(schema, path, value)`: the value wrapped in one collection per step.
fn from_path(path: &[Step], value: &Value) -> Value {
    path.iter()
        .rev()
        .fold(value.clone(), |inner, step| match step {
            Step::Index(i) => {
                let mut items = vec![Value::Null; *i];
                items.push(inner);
                Value::Seq(items)
            }
            Step::Key(k) => {
                let mut map = Map::new();
                map.insert(k.clone(), inner);
                Value::Map(map)
            }
        })
}

/// `doc.setIn(path, value)`; `path` is not empty.
pub fn set_in(text: &str, path: &[Step], value: &Value) -> Result<String, String> {
    let doc = document(text)?;
    let Some(root) = &doc.root else {
        let body = emit::stringify(&from_path(path, value));
        return Ok(if text.trim().is_empty() {
            body
        } else {
            let sep = if text.ends_with('\n') { "" } else { "\n" };
            format!("{text}{sep}{body}")
        });
    };
    if !root.is_collection() {
        return Err(NOT_A_COLLECTION.into());
    }
    match set_node(text, root, path, value)? {
        Some(out) => Ok(out),
        None => {
            let mut whole = parse::parse(text, Mode::Strict)?;
            set_value(&mut whole, path, value)?;
            Ok(emit::stringify(&whole))
        }
    }
}

/// `doc.deleteIn(path)`; `path` is not empty. A path that names nothing leaves the text as is.
pub fn delete_in(text: &str, path: &[Step]) -> Result<String, String> {
    let doc = document(text)?;
    let Some(root) = doc.root.as_ref().filter(|r| r.is_collection()) else {
        return Err(NOT_A_COLLECTION.into());
    };
    match delete_node(text, root, path)? {
        Some(out) => Ok(out),
        None => {
            let mut whole = parse::parse(text, Mode::Strict)?;
            delete_value(&mut whole, path)?;
            Ok(emit::stringify(&whole))
        }
    }
}

/// The text with the edit spliced in, `None` for a path the splice does not take.
fn set_node(
    text: &str,
    node: &Node,
    path: &[Step],
    value: &Value,
) -> Result<Option<String>, String> {
    let Some((step, rest)) = path.split_first() else {
        return Ok(None);
    };
    match &node.kind {
        Kind::Map { flow: false, pairs } => {
            let key = step.text();
            match node.pair(&key) {
                Some((k, v)) if rest.is_empty() => Ok(Some(replace_pair(text, k, v, &key, value))),
                Some((_, v)) if v.is_collection() => set_node(text, v, rest, value),
                Some(_) => Err(not_a_collection_at(step, rest)),
                None => Ok(pairs.first().map(|(first, _)| {
                    insert_pair(text, node, first, &key, &from_path(rest, value))
                })),
            }
        }
        Kind::Seq { flow: false, items } => {
            let Some(i) = step.index() else {
                return Err(invalid_index(step));
            };
            match items.get(i) {
                Some(item) if rest.is_empty() => Ok(Some(replace_item(text, item, value))),
                Some(item) if item.is_collection() => set_node(text, item, rest, value),
                Some(_) => Err(not_a_collection_at(step, rest)),
                None if i == items.len() => Ok(append_item(text, node, &from_path(rest, value))),
                None => Ok(None),
            }
        }
        _ => Ok(None),
    }
}

/// Keeps the newline a block collection's range ends on.
fn closed(text: &str, end: usize, mut written: String) -> String {
    if text[..end].ends_with('\n') && !written.ends_with('\n') {
        written.push('\n');
    }
    written
}

fn replace_pair(text: &str, key: &Node, value: &Node, name: &str, with: &Value) -> String {
    let mut pair = Map::new();
    pair.insert(name, with.clone());
    let written = emit::node(
        &Value::Map(pair),
        &Ctx::block(&spaces(column(text, key.start))),
    );
    let end = value.end.max(key.end);
    splice(text, key.start, end, &closed(text, end, written))
}

fn insert_pair(text: &str, map: &Node, first: &Node, name: &str, with: &Value) -> String {
    let indent = spaces(column(text, first.start));
    let mut pair = Map::new();
    pair.insert(name, with.clone());
    let line = format!(
        "{indent}{}",
        emit::node(&Value::Map(pair), &Ctx::block(&indent))
    );
    insert_line_after(text, map.end, &line)
}

fn replace_item(text: &str, item: &Node, with: &Value) -> String {
    let mut written = emit::node(with, &Ctx::block(&spaces(column(text, item.start))));
    if item.start == item.end && text[..item.start].ends_with('-') {
        written.insert(0, ' ');
    }
    splice(text, item.start, item.end, &closed(text, item.end, written))
}

fn append_item(text: &str, seq: &Node, with: &Value) -> Option<String> {
    if !text[seq.start..].starts_with('-') {
        return None;
    }
    let dash = column(text, seq.start);
    let line = format!(
        "{}- {}",
        spaces(dash),
        emit::node(with, &Ctx::block(&spaces(dash + 2)))
    );
    Some(insert_line_after(text, seq.end, &line))
}

fn delete_node(text: &str, node: &Node, path: &[Step]) -> Result<Option<String>, String> {
    let Some((step, rest)) = path.split_first() else {
        return Ok(None);
    };
    let (found, count) = match &node.kind {
        Kind::Map { flow: false, pairs } => (
            node.pair(&step.text()).map(|(k, v)| (k.start, v)),
            pairs.len(),
        ),
        Kind::Seq { flow: false, items } => (
            step.index()
                .and_then(|i| items.get(i))
                .map(|item| (item.start, item)),
            items.len(),
        ),
        _ => return Ok(None),
    };
    match found {
        None if rest.is_empty() => Ok(Some(text.to_string())),
        None => Err(not_a_collection_at(step, rest)),
        Some((_, child)) if !rest.is_empty() => {
            if child.is_collection() {
                delete_node(text, child, rest)
            } else {
                Err(not_a_collection_at(step, rest))
            }
        }
        Some(_) if count == 1 => Ok(None),
        Some((start, child)) => {
            let is_item = matches!(node.kind, Kind::Seq { .. });
            Ok(remove_lines(text, start, child.end.max(start), is_item))
        }
    }
}

/// Removes the lines from the one `start` is on through the one `end` is on, when `start` opens
/// its line (after the item's `- ` for a sequence item).
fn remove_lines(text: &str, start: usize, end: usize, item: bool) -> Option<String> {
    let line = text[..start].rfind('\n').map_or(0, |i| i + 1);
    let lead = &text[line..start];
    let opens = if item {
        lead.trim_start_matches(' ')
            .strip_prefix('-')
            .is_some_and(|after| after.chars().all(|c| c == ' '))
    } else {
        lead.chars().all(|c| c == ' ')
    };
    if !opens {
        return None;
    }
    let to = if text[..end].ends_with('\n') {
        end
    } else {
        text[end..].find('\n').map_or(text.len(), |i| end + i + 1)
    };
    Some(splice(text, line, to, ""))
}

fn set_value(target: &mut Value, path: &[Step], value: &Value) -> Result<(), String> {
    let Some((step, rest)) = path.split_first() else {
        *target = value.clone();
        return Ok(());
    };
    match target {
        Value::Map(map) => {
            let key = step.text();
            match map.get_mut(&key) {
                Some(child) if rest.is_empty() => *child = value.clone(),
                Some(child @ (Value::Map(_) | Value::Seq(_))) => set_value(child, rest, value)?,
                Some(_) => return Err(not_a_collection_at(step, rest)),
                None => map.insert(key, from_path(rest, value)),
            }
            Ok(())
        }
        Value::Seq(items) => {
            let i = step.index().ok_or_else(|| invalid_index(step))?;
            if i >= items.len() {
                items.resize(i, Value::Null);
                items.push(from_path(rest, value));
                return Ok(());
            }
            match &mut items[i] {
                child if rest.is_empty() => *child = value.clone(),
                child @ (Value::Map(_) | Value::Seq(_)) => set_value(child, rest, value)?,
                _ => return Err(not_a_collection_at(step, rest)),
            }
            Ok(())
        }
        _ => Err(NOT_A_COLLECTION.into()),
    }
}

fn delete_value(target: &mut Value, path: &[Step]) -> Result<(), String> {
    let Some((step, rest)) = path.split_first() else {
        return Ok(());
    };
    let child = match target {
        Value::Map(map) if rest.is_empty() => {
            map.remove(&step.text());
            return Ok(());
        }
        Value::Seq(items) if rest.is_empty() => {
            if let Some(i) = step.index().filter(|i| *i < items.len()) {
                items.remove(i);
            }
            return Ok(());
        }
        Value::Map(map) => map.get_mut(&step.text()),
        Value::Seq(items) => step.index().and_then(|i| items.get_mut(i)),
        _ => return Err(NOT_A_COLLECTION.into()),
    };
    match child {
        Some(child @ (Value::Map(_) | Value::Seq(_))) => delete_value(child, rest),
        _ => Err(not_a_collection_at(step, rest)),
    }
}

/// Renames the map key `path` ends on to `to`, its value and every other byte as they were. A
/// path that names nothing leaves the text as is. A key in a flow collection, which the splice
/// does not take, is deleted and set again, so it moves to its map's end.
pub fn rename_key_in(text: &str, path: &[Step], to: &str) -> Result<String, String> {
    let doc = document(text)?;
    let Some(root) = doc.root.as_ref().filter(|r| r.is_collection()) else {
        return Err(NOT_A_COLLECTION.into());
    };
    let mut node = root;
    let Some((last, steps)) = path.split_last() else {
        return Ok(text.to_string());
    };
    for step in steps {
        let next = match &node.kind {
            Kind::Map { flow: false, .. } => node.pair(&step.text()).map(|(_, v)| v),
            Kind::Seq { flow: false, items } => step.index().and_then(|i| items.get(i)),
            _ => return rename_whole(text, path, to),
        };
        match next {
            Some(child) => node = child,
            None => return Ok(text.to_string()),
        }
    }
    match &node.kind {
        Kind::Map { flow: false, .. } => Ok(match node.pair(&last.text()) {
            Some((key, _)) => {
                let written = emit::node(
                    &Value::Str(to.to_owned()),
                    &Ctx::key(&spaces(column(text, key.start))),
                );
                splice(text, key.start, key.end, &written)
            }
            None => text.to_string(),
        }),
        _ => rename_whole(text, path, to),
    }
}

fn rename_whole(text: &str, path: &[Step], to: &str) -> Result<String, String> {
    let whole = parse::parse(text, Mode::Strict)?;
    let mut at = &whole;
    for step in path {
        let next = match at {
            Value::Map(map) => map.get(&step.text()),
            Value::Seq(items) => step.index().and_then(|i| items.get(i)),
            _ => None,
        };
        match next {
            Some(child) => at = child,
            None => return Ok(text.to_string()),
        }
    }
    let value = at.clone();
    let mut renamed = path.to_vec();
    if let Some(last) = renamed.last_mut() {
        *last = Step::Key(to.to_owned());
    }
    set_in(&delete_in(text, path)?, &renamed, &value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(k: &str) -> Step {
        Step::Key(k.into())
    }

    fn set(text: &str, path: &[Step], value: Value) -> String {
        set_in(text, path, &value).unwrap_or_else(|e| format!("ERR {e}"))
    }

    fn delete(text: &str, path: &[Step]) -> String {
        delete_in(text, path).unwrap_or_else(|e| format!("ERR {e}"))
    }

    fn reads_as(text: &str) -> Value {
        parse::parse(text, Mode::Strict).unwrap_or(Value::Other(crate::Other::Date))
    }

    #[test]
    fn given_a_key_when_renamed_then_only_the_key_changes() {
        let text = "flows:\n  files:\n    postman/flows/a.flow: # old\n      on: true\n    b: 1\n";
        assert_eq!(
            rename_key_in(
                text,
                &[key("flows"), key("files"), key("postman/flows/a.flow")],
                "postman/flows/x/a b.flow"
            )
            .unwrap(),
            "flows:\n  files:\n    postman/flows/x/a b.flow: # old\n      on: true\n    b: 1\n"
        );
        assert_eq!(
            rename_key_in(text, &[key("flows"), key("nothing")], "z").unwrap(),
            text
        );
        let flow = "a: { b: 1, c: 2 }\n";
        assert_eq!(
            reads_as(&rename_key_in(flow, &[key("a"), key("b")], "d").unwrap()),
            reads_as("a: { c: 2, d: 1 }\n")
        );
    }

    #[test]
    fn replaces_a_value_and_keeps_the_rest_byte_for_byte() {
        let text = "# top\n$kind: http-request\nurl: 'http://a' # host\nmethod: GET\n";
        assert_eq!(
            set(text, &[key("url")], Value::Str("http://b".into())),
            "# top\n$kind: http-request\nurl: http://b # host\nmethod: GET\n"
        );
        assert_eq!(
            set(
                "a:\n  b: 1\n  c: 2\nd: 3\n",
                &[key("a"), key("c")],
                Value::Num(5.0)
            ),
            "a:\n  b: 1\n  c: 5\nd: 3\n"
        );
    }

    #[test]
    fn adds_keys_and_builds_the_collections_on_the_way() {
        assert_eq!(
            set(
                "name: x\n",
                &[key("auth"), key("type")],
                Value::Str("bearer".into())
            ),
            "name: x\nauth:\n  type: bearer\n"
        );
        assert_eq!(
            set(
                "a:\n  b: 1\n# tail\n",
                &[key("a"), key("c")],
                Value::Bool(true)
            ),
            "a:\n  b: 1\n  c: true\n# tail\n"
        );
        assert_eq!(set("", &[key("a")], Value::Num(1.0)), "a: 1\n");
    }

    #[test]
    fn replaces_and_appends_sequence_items() {
        let text = "headers:\n  - key: a\n    value: b\n  - key: c\n    value: d\n";
        assert_eq!(
            set(
                text,
                &[key("headers"), Step::Index(1), key("value")],
                Value::Str("e".into())
            ),
            "headers:\n  - key: a\n    value: b\n  - key: c\n    value: e\n"
        );
        let mut item = Map::new();
        item.insert("key", Value::Str("f".into()));
        item.insert("value", Value::Str("g".into()));
        assert_eq!(
            set(
                text,
                &[key("headers"), Step::Index(2)],
                Value::Map(item.clone())
            ),
            format!("{text}  - key: f\n    value: g\n")
        );
        assert_eq!(
            set(text, &[key("headers"), Step::Index(0)], Value::Map(item)),
            "headers:\n  - key: f\n    value: g\n  - key: c\n    value: d\n"
        );
    }

    #[test]
    fn replaces_a_scalar_with_a_block_collection() {
        let mut body = Map::new();
        body.insert("mode", Value::Str("raw".into()));
        body.insert("raw", Value::Str("{\n  \"a\": 1\n}".into()));
        let text = "url: x\nbody: null\norder: 1\n";
        let out = set(text, &[key("body")], Value::Map(body.clone()));
        let mut expected = reads_as(text);
        if let Value::Map(map) = &mut expected {
            map.insert("body", Value::Map(body));
        }
        assert_eq!(reads_as(&out), expected);
        assert!(out.starts_with("url: x\nbody:\n  mode: raw\n"), "{out}");
        assert!(out.ends_with("order: 1\n"), "{out}");
    }

    #[test]
    fn falls_back_to_reprinting_a_flow_collection() {
        let out = set("a: {b: 1}\n", &[key("a"), key("c")], Value::Num(2.0));
        assert_eq!(out, "a:\n  b: 1\n  c: 2\n");
    }

    #[test]
    fn deletes_whole_lines() {
        let text = "a: 1 # one\nb:\n  c: 2\n  d: 3\ne: 4\n";
        assert_eq!(delete(text, &[key("a")]), "b:\n  c: 2\n  d: 3\ne: 4\n");
        assert_eq!(delete(text, &[key("b")]), "a: 1 # one\ne: 4\n");
        assert_eq!(
            delete(text, &[key("b"), key("d")]),
            "a: 1 # one\nb:\n  c: 2\ne: 4\n"
        );
        assert_eq!(delete(text, &[key("z")]), text);
        let list = "h:\n  - key: a\n    value: b\n  - key: c\n";
        assert_eq!(
            delete(list, &[key("h"), Step::Index(0)]),
            "h:\n  - key: c\n"
        );
        assert_eq!(
            delete("h:\n  - x\n", &[key("h"), Step::Index(0)]),
            "h: []\n"
        );
    }

    #[test]
    fn refuses_what_the_yaml_package_refuses() {
        assert_eq!(
            set("a: 1\n", &[key("a"), key("b")], Value::Null),
            "ERR Expected YAML collection at a. Remaining path: b"
        );
        assert_eq!(
            delete("a: 1\n", &[key("z"), key("b"), key("c")]),
            "ERR Expected YAML collection at z. Remaining path: b,c"
        );
        assert_eq!(
            set("- a\n", &[key("x")], Value::Null),
            "ERR Expected a valid index, not x."
        );
        assert_eq!(
            set("hello\n", &[key("x")], Value::Null),
            "ERR Expected a YAML collection as document contents"
        );
    }
}
