//! Changing a document by splicing the edited value into its text, so everything else stays
//! byte for byte (ADR-013). The `yaml` package re-prints the whole document instead; the two
//! agree on what the result reads back as, which is how edits are compared.

use crate::edit_in::{Step, delete_in};
use crate::emit::{self, Ctx};
use crate::parse::{self, Kind, Mode, Node};
use crate::value::{Map, Value};

/// What `Document#toString()` throws for a document that did not parse cleanly.
pub const DOCUMENT_WITH_ERRORS: &str = "Document with errors cannot be stringified";
pub(crate) const NOT_A_COLLECTION: &str = "Expected a YAML collection as document contents";

/// `setKeyedValues(doc, field, updates)` and `doc.toString()`: set `value` on the item of the
/// `{ key, value }` list under `field` whose `key` matches, or append a new item, creating the
/// list when the document has none.
pub fn set_keyed_values(
    text: &str,
    field: &str,
    updates: &[(String, String)],
) -> Result<String, String> {
    let mut text = ensure_list(text, field, updates)?;
    for (key, value) in updates {
        text = set_keyed_value(&text, field, key, value)?;
    }
    Ok(text)
}

/// The inverse of [`set_keyed_values`]: every item of the `{ key, value }` list under `field`
/// whose `key` matches is removed, the rest spliced around byte for byte. A document without
/// the key is returned as it is.
pub fn remove_keyed_value(text: &str, field: &str, key: &str) -> Result<String, String> {
    let mut text = text.to_string();
    while let Some(index) = keyed_index(&text, field, key)? {
        text = delete_in(&text, &[Step::Key(field.into()), Step::Index(index)])?;
    }
    Ok(text)
}

/// Where the first item keyed `key` sits in the list under `field`.
fn keyed_index(text: &str, field: &str, key: &str) -> Result<Option<usize>, String> {
    let doc = document(text)?;
    let Some((_, list)) = doc.root.as_ref().and_then(|r| r.pair(field)) else {
        return Ok(None);
    };
    let Kind::Seq { items, .. } = &list.kind else {
        return Ok(None);
    };
    Ok(items.iter().position(|item| is_keyed(item, key)))
}

fn is_keyed(item: &Node, key: &str) -> bool {
    matches!(item.kind, Kind::Map { .. })
        && item.pair("key").is_some_and(|(_, v)| {
            matches!(v.kind, Kind::Scalar { .. }) && v.value == Value::Str(key.into())
        })
}

pub(crate) fn document(text: &str) -> Result<parse::Document, String> {
    parse::parse_document(text, Mode::Strict).map_err(|_| DOCUMENT_WITH_ERRORS.to_string())
}

fn item(key: &str, value: &str) -> Value {
    let mut map = Map::new();
    map.insert("key", Value::Str(key.into()));
    map.insert("value", Value::Str(value.into()));
    Value::Map(map)
}

pub(crate) fn column(text: &str, at: usize) -> usize {
    at - text[..at].rfind('\n').map_or(0, |i| i + 1)
}

pub(crate) fn spaces(n: usize) -> String {
    " ".repeat(n)
}

pub(crate) fn splice(text: &str, start: usize, end: usize, with: &str) -> String {
    format!("{}{with}{}", &text[..start], &text[end..])
}

/// Puts `line` on a line of its own right after `at`, the end of a node.
pub(crate) fn insert_line_after(text: &str, at: usize, line: &str) -> String {
    if at == 0 || text[..at].ends_with('\n') {
        splice(text, at, at, &format!("{line}\n"))
    } else {
        splice(text, at, at, &format!("\n{line}"))
    }
}

/// Puts `entry` last in the flow collection that closes at `end` (just past its bracket).
fn insert_in_flow(text: &str, end: usize, entry: &str, empty: bool) -> String {
    let close = end - 1;
    let before = text[..close].trim_end();
    let sep = if empty || before.ends_with(',') {
        " "
    } else {
        ", "
    };
    splice(text, before.len(), close, &format!("{sep}{entry} "))
}

/// Where the value of the pair with key node `key` may be rewritten from: just after its `:`.
fn after_colon(text: &str, key: &Node) -> usize {
    text[key.end..]
        .find(':')
        .map_or(key.end, |i| key.end + i + 1)
}

/// A block list of `items` under a key at column `key_column`, starting on the next line.
fn block_list(items: &[Value], key_column: usize) -> String {
    let dash = spaces(key_column + 2);
    let ctx = Ctx::block(&spaces(key_column + 4));
    items
        .iter()
        .map(|v| format!("\n{dash}- {}", emit::node(v, &ctx)))
        .collect()
}

fn ensure_list(text: &str, field: &str, updates: &[(String, String)]) -> Result<String, String> {
    let doc = document(text)?;
    let items: Vec<Value> = updates.iter().map(|(k, v)| item(k, v)).collect();
    let Some(root) = &doc.root else {
        let list = format!("{field}:{}", block_list(&items, 0));
        let sep = if text.is_empty() {
            ""
        } else if text.ends_with('\n') {
            "\n"
        } else {
            "\n\n"
        };
        return Ok(format!("{text}{sep}{list}\n"));
    };
    match &root.kind {
        Kind::Map { flow, pairs } => match root.pair(field) {
            Some((_, value)) if matches!(value.kind, Kind::Seq { .. }) => Ok(text.to_string()),
            Some((key, value)) => {
                let from = if *flow {
                    value.start
                } else {
                    after_colon(text, key)
                };
                let list = if *flow {
                    emit::node(&Value::Seq(items), &Ctx::flow(""))
                } else {
                    block_list(&items, column(text, key.start))
                };
                Ok(splice(text, from, value.end.max(from), &list))
            }
            None if *flow => {
                let entry = format!(
                    "{field}: {}",
                    emit::node(&Value::Seq(items), &Ctx::flow(""))
                );
                Ok(insert_in_flow(text, root.end, &entry, pairs.is_empty()))
            }
            None => {
                let indent = column(text, root.start);
                let line = format!("{}{field}:{}", spaces(indent), block_list(&items, indent));
                Ok(insert_line_after(text, root.end, &line))
            }
        },
        Kind::Seq { .. } => Err(format!("Expected a valid index, not {field}.")),
        _ => Err(NOT_A_COLLECTION.into()),
    }
}

fn set_keyed_value(text: &str, field: &str, key: &str, value: &str) -> Result<String, String> {
    let doc = document(text)?;
    let Some((_, list)) = doc.root.as_ref().and_then(|r| r.pair(field)) else {
        return Ok(text.to_string());
    };
    let Kind::Seq { flow, items } = &list.kind else {
        return Ok(text.to_string());
    };
    let existing = items.iter().find(|item| is_keyed(item, key));
    let Some(existing) = existing else {
        if *flow {
            let entry = emit::node(&item(key, value), &Ctx::flow(""));
            return Ok(insert_in_flow(text, list.end, &entry, items.is_empty()));
        }
        let dash = column(text, list.start);
        let line = format!(
            "{}- {}",
            spaces(dash),
            emit::node(&item(key, value), &Ctx::block(&spaces(dash + 2)))
        );
        return Ok(insert_line_after(text, list.end, &line));
    };
    let Kind::Map { flow: flow_map, .. } = existing.kind else {
        return Ok(text.to_string());
    };
    let key_column = existing
        .pair("key")
        .map_or(0, |(k, _)| column(text, k.start));
    let ctx = if flow_map || *flow {
        Ctx::flow(&spaces(key_column + 2))
    } else {
        Ctx::block(&spaces(key_column + 2))
    };
    match existing.pair("value") {
        Some((k, node)) if matches!(node.kind, Kind::Scalar { .. }) => {
            let Kind::Scalar { style } = node.kind else {
                return Ok(text.to_string());
            };
            let mut written = emit::string(value, Some(style), &ctx);
            if node.start == node.end {
                let at = after_colon(text, k);
                return Ok(splice(text, at, at, &format!(" {written}")));
            }
            if text[..node.end].ends_with('\n') && !written.ends_with('\n') {
                written.push('\n');
            }
            Ok(splice(text, node.start, node.end, &written))
        }
        Some((k, node)) => {
            let from = after_colon(text, k);
            let mut written = format!(" {}", emit::string(value, None, &ctx));
            if text[..node.end].ends_with('\n') && !written.ends_with('\n') {
                written.push('\n');
            }
            Ok(splice(text, from, node.end, &written))
        }
        None if flow_map || *flow => {
            let Kind::Map { pairs, .. } = &existing.kind else {
                return Ok(text.to_string());
            };
            let entry = format!("value: {}", emit::string(value, None, &ctx));
            Ok(insert_in_flow(text, existing.end, &entry, pairs.is_empty()))
        }
        None => {
            let line = format!(
                "{}value: {}",
                spaces(key_column),
                emit::string(value, None, &ctx)
            );
            Ok(insert_line_after(text, existing.end, &line))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(text: &str, updates: &[(&str, &str)]) -> String {
        let updates: Vec<(String, String)> = updates
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        set_keyed_values(text, "values", &updates).unwrap_or_else(|e| format!("ERR {e}"))
    }

    #[test]
    fn keeps_the_style_and_comment_of_a_value_it_replaces() {
        let text = "name: Dev # the env\nvalues:\n  - key: host\n    value: 'old' # note\n    enabled: true\n";
        assert_eq!(
            set(text, &[("host", "new")]),
            "name: Dev # the env\nvalues:\n  - key: host\n    value: 'new' # note\n    enabled: true\n"
        );
        assert_eq!(
            set("values:\n- key: n\n  value: 5\n", &[("n", "6")]),
            "values:\n- key: n\n  value: \"6\"\n"
        );
        assert_eq!(
            set("values:\n- key: n\n  value:\n", &[("n", "x")]),
            "values:\n- key: n\n  value: x\n"
        );
    }

    #[test]
    fn appends_items_and_creates_the_list() {
        assert_eq!(
            set("values:\n  - key: a\n    value: b\n# tail\n", &[("c", "1")]),
            "values:\n  - key: a\n    value: b\n  - key: c\n    value: \"1\"\n# tail\n"
        );
        assert_eq!(
            set("", &[("a", "b")]),
            "values:\n  - key: a\n    value: b\n"
        );
        assert_eq!(
            set("name: x\n", &[("a", "b")]),
            "name: x\nvalues:\n  - key: a\n    value: b\n"
        );
        assert_eq!(
            set("values: 3\nname: x\n", &[("a", "b")]),
            "values:\n  - key: a\n    value: b\nname: x\n"
        );
        assert_eq!(
            set("values: []\n", &[("a", "b")]),
            "values: [ { key: a, value: b } ]\n"
        );
        assert_eq!(
            set("values: [{key: a}]\n", &[("a", "b")]),
            "values: [{key: a, value: b }]\n"
        );
    }

    #[test]
    fn refuses_what_the_yaml_package_refuses() {
        assert_eq!(
            set("- a\n", &[("a", "b")]),
            "ERR Expected a valid index, not values."
        );
        assert_eq!(
            set("hello\n", &[("a", "b")]),
            "ERR Expected a YAML collection as document contents"
        );
        assert_eq!(
            set("a: 1\na: 2\n", &[("a", "b")]),
            "ERR Document with errors cannot be stringified"
        );
    }
}
