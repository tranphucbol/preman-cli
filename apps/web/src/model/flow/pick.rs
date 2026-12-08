//! Picking what a variable reads: the paths of a packet as the engine parses them
//! (`body.user.email`, `headers["x-id"]`, `items[0].id`), the rows a picker lists, the name a
//! new variable gets, and the edits that add or change a list entry that reads a path.

use std::collections::HashSet;

use protocol::flow::{DynamicPorts, EntryModes, FlowEditOp, KindDescriptor, PortSide, PortSource};
use serde_json::{Map, Value};

/// Rows a picker lists at most; a bigger packet is cut, deepest last.
pub const ROW_LIMIT: usize = 2000;
/// Paths offered as the user types.
pub const COMPLETION_LIMIT: usize = 8;
/// The text of a scalar a row shows.
const PREVIEW_CHARS: usize = 48;
const ELLIPSIS: char = '…';
/// The entry key every config list names its entries by.
const ID: &str = "id";
/// A variable named after a key already taken gets this and a number.
const TAKEN_JOIN: char = '_';
const FIRST_COPY: usize = 2;
/// Where a `{{variable}}` opens and closes in a request, and the mark of a dynamic one.
const OPEN: &str = "{{";
const CLOSE: &str = "}}";
const DYNAMIC: char = '$';

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Key(String),
    Index(usize),
}

/// A key the engine reads after a dot; any other goes in quoted brackets.
fn plain(key: &str) -> bool {
    !key.is_empty() && !key.contains(['.', '[']) && key.trim() == key
}

/// The path text of these steps, as the engine's path parser reads it back.
#[must_use]
pub fn join(steps: &[Step]) -> String {
    let mut text = String::new();
    for step in steps {
        match step {
            Step::Key(key) if plain(key) => {
                if !text.is_empty() {
                    text.push('.');
                }
                text.push_str(key);
            }
            Step::Key(key) => {
                let quote = if key.contains('"') { '\'' } else { '"' };
                text.push_str(&format!("[{quote}{key}{quote}]"));
            }
            Step::Index(index) => text.push_str(&format!("[{index}]")),
        }
    }
    text
}

/// One line of a picker: a value somewhere in the packet.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub path: String,
    pub depth: usize,
    /// What the line says it is: its key, or its index in brackets.
    pub name: String,
    /// The key a variable reading it is named after: the nearest key on its path.
    pub key: Option<String>,
    /// A scalar's text, or how many entries a container holds.
    pub preview: String,
    pub leaf: bool,
}

fn preview(value: &Value) -> String {
    let text = match value {
        Value::Object(map) => return format!("{{{}}}", map.len()),
        Value::Array(items) => return format!("[{}]", items.len()),
        Value::String(text) => format!("\"{text}\""),
        other => other.to_string(),
    };
    if text.chars().count() <= PREVIEW_CHARS {
        return text;
    }
    let mut cut: String = text.chars().take(PREVIEW_CHARS).collect();
    cut.push(ELLIPSIS);
    cut
}

/// Every value in the packet, depth first, each with its path; the packet itself is not one.
#[must_use]
pub fn rows(value: &Value) -> Vec<Row> {
    fn walk(value: &Value, steps: &mut Vec<Step>, key: Option<&str>, out: &mut Vec<Row>) {
        let children: Vec<(Step, &Value)> = match value {
            Value::Object(map) => map.iter().map(|(key, value)| (Step::Key(key.clone()), value)).collect(),
            Value::Array(items) => items
                .iter()
                .enumerate()
                .map(|(index, value)| (Step::Index(index), value))
                .collect(),
            _ => return,
        };
        for (step, child) in children {
            if out.len() >= ROW_LIMIT {
                return;
            }
            let (name, own) = match &step {
                Step::Key(name) => (name.clone(), Some(name.clone())),
                Step::Index(index) => (format!("[{index}]"), None),
            };
            let nearest = own.or_else(|| key.map(str::to_owned));
            steps.push(step);
            out.push(Row {
                path: join(steps),
                depth: steps.len() - 1,
                name,
                key: nearest.clone(),
                preview: preview(child),
                leaf: !matches!(child, Value::Object(_) | Value::Array(_)),
            });
            walk(child, steps, nearest.as_deref(), out);
            steps.pop();
        }
    }
    let mut out = Vec::new();
    walk(value, &mut Vec::new(), None, &mut out);
    out
}

/// The rows whose path or value holds every word of the filter, case aside.
#[must_use]
pub fn filtered<'a>(rows: &'a [Row], filter: &str) -> Vec<&'a Row> {
    let words: Vec<String> = filter.split_whitespace().map(str::to_lowercase).collect();
    rows.iter()
        .filter(|row| {
            let text = format!("{} {}", row.path, row.preview).to_lowercase();
            words.iter().all(|word| text.contains(word))
        })
        .collect()
}

/// Paths that go on from what is typed, the nearest first.
#[must_use]
pub fn completions(rows: &[Row], typed: &str) -> Vec<String> {
    let typed = typed.trim();
    let lowered = typed.to_lowercase();
    let going_on: Vec<&Row> = rows
        .iter()
        .filter(|row| row.path != typed && row.path.to_lowercase().starts_with(&lowered))
        .collect();
    let Some(nearest) = going_on.iter().map(|row| row.depth).min() else {
        return Vec::new();
    };
    going_on
        .into_iter()
        .filter(|row| row.depth == nearest)
        .take(COMPLETION_LIMIT)
        .map(|row| row.path.clone())
        .collect()
}

/// The steps of a path as the engine's parser reads them; None when it would refuse it.
#[must_use]
pub fn steps(path: &str) -> Option<Vec<Step>> {
    let chars: Vec<char> = path.chars().collect();
    let mut steps = Vec::new();
    let mut at = 0;
    let mut expect_key = true;
    while at < chars.len() {
        match chars[at] {
            '.' if !expect_key && at + 1 < chars.len() => {
                at += 1;
                expect_key = true;
            }
            '[' if !expect_key || at == 0 => {
                let close = chars[at..].iter().position(|&c| c == ']')? + at;
                let inner: String = chars[at + 1..close].iter().collect();
                let inner = inner.trim();
                let quoted = inner.len() >= 2
                    && (inner.starts_with('"') && inner.ends_with('"')
                        || inner.starts_with('\'') && inner.ends_with('\''));
                steps.push(if quoted {
                    Step::Key(inner[1..inner.len() - 1].to_owned())
                } else {
                    Step::Index(inner.parse().ok()?)
                });
                at = close + 1;
                expect_key = false;
            }
            '.' | '[' => return None,
            _ if expect_key => {
                let end = chars[at..]
                    .iter()
                    .position(|&c| c == '.' || c == '[')
                    .map_or(chars.len(), |offset| at + offset);
                steps.push(Step::Key(chars[at..end].iter().collect()));
                at = end;
                expect_key = false;
            }
            _ => return None,
        }
    }
    Some(steps)
}

/// The last key a typed path names, to name its variable after.
#[must_use]
pub fn last_key(path: &str) -> Option<String> {
    steps(path)?.into_iter().rev().find_map(|step| match step {
        Step::Key(key) => Some(key),
        Step::Index(_) => None,
    })
}

/// A key folded for comparing names: case and separators aside.
fn folded(name: &str) -> String {
    name.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// The request's variables to offer for a key: one named like it first, then the rest.
#[must_use]
pub fn similar(key: &str, unset: &[String]) -> Vec<String> {
    let wanted = folded(key);
    let mut alike: Vec<&String> = unset
        .iter()
        .filter(|name| {
            let name = folded(name);
            !wanted.is_empty() && (name.contains(&wanted) || wanted.contains(&name))
        })
        .collect();
    alike.sort_by_key(|name| usize::from(folded(name) != wanted));
    let mut offered: Vec<String> = alike.into_iter().cloned().collect();
    let rest: Vec<String> = unset.iter().filter(|name| !offered.contains(name)).cloned().collect();
    offered.extend(rest);
    offered
}

/// The name a new variable reading `key` gets: the request's variable named like it, else the
/// key, made unique among the names taken.
#[must_use]
pub fn suggest_name(key: &str, unset: &[String], taken: &[String]) -> String {
    let wanted = folded(key);
    let base = unset
        .iter()
        .find(|name| folded(name) == wanted)
        .cloned()
        .unwrap_or_else(|| key.to_owned());
    if !taken.contains(&base) {
        return base;
    }
    (FIRST_COPY..)
        .map(|number| format!("{base}{TAKEN_JOIN}{number}"))
        .find(|name| !taken.contains(name))
        .unwrap_or(base)
}

/// The `{{variables}}` a request's text uses, in order, without the dynamic ones.
#[must_use]
pub fn variables_of(text: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut names = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find(OPEN) {
        let after = &rest[start + OPEN.len()..];
        let Some(end) = after.find(CLOSE) else { break };
        let name = after[..end].trim();
        if !name.is_empty() && !name.starts_with(DYNAMIC) && !name.contains(['{', '}']) && seen.insert(name.to_owned())
        {
            names.push(name.to_owned());
        }
        rest = &after[end + CLOSE.len()..];
    }
    names
}

/// A config list whose entries each get an input port and read a path of what it receives, or
/// hold a value of their own.
#[derive(Debug, Clone, Copy)]
pub struct Reading<'a> {
    pub list: &'a str,
    /// The entry key naming the variable.
    pub label: &'a str,
    pub prefix: &'a str,
    pub modes: &'a EntryModes,
}

impl<'a> Reading<'a> {
    #[must_use]
    pub fn of(kind: &'a KindDescriptor) -> Option<Self> {
        kind.dynamic_ports.iter().find_map(Self::from_ports)
    }

    fn from_ports(ports: &'a DynamicPorts) -> Option<Self> {
        let (PortSource::ConfigList { list, label }, Some(modes), PortSide::Input) =
            (&ports.source, &ports.modes, ports.side)
        else {
            return None;
        };
        Some(Self {
            list,
            label,
            prefix: &ports.prefix,
            modes,
        })
    }

    #[must_use]
    pub fn entries(&self, config: &Value) -> Vec<Value> {
        config
            .get(self.list)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    }

    #[must_use]
    pub fn entry(&self, config: &Value, id: &str) -> Option<Value> {
        self.entries(config)
            .into_iter()
            .find(|entry| entry.get(ID).and_then(Value::as_str) == Some(id))
    }

    #[must_use]
    pub fn port(&self, id: &str) -> String {
        format!("{}{id}", self.prefix)
    }

    /// The entry a port belongs to.
    #[must_use]
    pub fn id_of<'p>(&self, port: &'p str) -> Option<&'p str> {
        port.strip_prefix(self.prefix)
    }

    /// The variable a port stands for when the request uses it and no entry names it yet: the
    /// engine gives it the port `<prefix>{{name}}`.
    #[must_use]
    pub fn used<'p>(&self, port: &'p str) -> Option<&'p str> {
        self.id_of(port)?.strip_prefix(OPEN)?.strip_suffix(CLOSE)
    }

    #[must_use]
    pub fn reads(&self, entry: &Value) -> bool {
        entry.get(self.modes.key.as_ref()).and_then(Value::as_str) == Some(self.modes.reference.as_ref())
    }

    #[must_use]
    pub fn name(&self, entry: &Value) -> String {
        text_of(entry, self.label)
            .or_else(|| text_of(entry, ID))
            .unwrap_or_default()
    }

    #[must_use]
    pub fn value(&self, entry: &Value) -> String {
        text_of(entry, &self.modes.value).unwrap_or_default()
    }

    #[must_use]
    pub fn names(&self, config: &Value) -> Vec<String> {
        self.entries(config).iter().map(|entry| self.name(entry)).collect()
    }

    /// The entry a new variable reading `path` is written as.
    #[must_use]
    pub fn reference(&self, id: &str, name: &str, path: &str) -> Value {
        let mut entry = Map::new();
        entry.insert(ID.to_owned(), Value::from(id));
        entry.insert("type".to_owned(), Value::from(self.modes.entry_type.as_ref()));
        entry.insert(self.modes.key.to_string(), Value::from(self.modes.reference.as_ref()));
        entry.insert(self.modes.value.to_string(), Value::from(path));
        entry.insert(self.label.to_owned(), Value::from(name));
        Value::Object(entry)
    }

    /// The edit adding a variable reading `path` to the node's list.
    #[must_use]
    pub fn add(&self, node: &str, config: &Value, id: &str, name: &str, path: &str) -> FlowEditOp {
        let mut entries = self.entries(config);
        entries.push(self.reference(id, name, path));
        self.write(node, entries)
    }

    /// The edit changing one entry; None when the node has no such entry.
    #[must_use]
    pub fn change(
        &self,
        node: &str,
        config: &Value,
        id: &str,
        change: impl FnOnce(&mut Map<String, Value>),
    ) -> Option<FlowEditOp> {
        let mut entries = self.entries(config);
        let entry = entries
            .iter_mut()
            .find(|entry| entry.get(ID).and_then(Value::as_str) == Some(id))?;
        change(entry.as_object_mut()?);
        Some(self.write(node, entries))
    }

    /// The edit setting what a variable reads, and its name when one is given.
    #[must_use]
    pub fn set_path(&self, node: &str, config: &Value, id: &str, path: &str, name: Option<&str>) -> Option<FlowEditOp> {
        self.change(node, config, id, |entry| {
            entry.insert(self.modes.value.to_string(), Value::from(path));
            if let Some(name) = name {
                entry.insert(self.label.to_owned(), Value::from(name));
            }
        })
    }

    /// The edit turning a variable into one that reads its port, or one holding a value. Its old
    /// value means nothing in the other mode, so it goes.
    #[must_use]
    pub fn set_reads(&self, node: &str, config: &Value, id: &str, reads: bool) -> Option<FlowEditOp> {
        let mode = if reads {
            &self.modes.reference
        } else {
            &self.modes.literal
        };
        self.change(node, config, id, |entry| {
            entry.insert(self.modes.key.to_string(), Value::from(mode.as_ref()));
            entry.insert(self.modes.value.to_string(), Value::from(""));
        })
    }

    fn write(&self, node: &str, entries: Vec<Value>) -> FlowEditOp {
        FlowEditOp::SetField {
            node: node.to_owned(),
            path: vec![self.list.to_owned()],
            value: Value::Array(entries),
        }
    }
}

fn text_of(entry: &Value, key: &str) -> Option<String> {
    entry
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use protocol::sample;
    use serde_json::json;

    use super::*;
    use crate::model::flow::edit::Draft;

    const REQUEST: &str = "task/http-request@2";

    fn kinds() -> Vec<KindDescriptor> {
        sample::flow_kinds()
    }

    fn draft() -> Draft {
        let catalog = sample::named("flows").unwrap_or_else(|| unreachable!());
        let document = sample::document(&catalog, sample::SAMPLE_FLOW_ID).unwrap_or_else(|| unreachable!());
        let flow: protocol::flow::FlowDocument =
            serde_json::from_value(document.data).unwrap_or_else(|_| unreachable!());
        Draft::new(flow.doc, flow.view)
    }

    fn config(draft: &Draft, node: &str) -> Value {
        draft.doc["flow"]["nodes"][node]["config"].clone()
    }

    #[test]
    fn given_a_click_on_a_tree_when_its_path_is_joined_then_the_engine_reads_it_back() {
        let packet = json!({
            "body": {"order_no": "o-1", "items": [{"id": 7}], "x.y": 1, "say \"hi\"": 2, "a.\"b": 3},
            "headers": {"x-id": "abc"}
        });
        let paths: Vec<String> = rows(&packet).into_iter().map(|row| row.path).collect();
        for wanted in [
            "body.order_no",
            "body.items[0].id",
            "body[\"x.y\"]",
            "body.say \"hi\"",
            "body['a.\"b']",
            "headers.x-id",
        ] {
            assert!(paths.iter().any(|path| path == wanted), "{wanted} in {paths:?}");
            assert!(steps(wanted).is_some(), "{wanted} reads back");
        }
    }

    #[test]
    fn given_a_value_inside_a_list_when_listed_then_it_is_named_after_its_nearest_key() {
        let rows = rows(&json!({"items": [{"id": 7}, 8]}));
        let id = rows.iter().find(|row| row.path == "items[0].id");
        assert_eq!(id.and_then(|row| row.key.as_deref()), Some("id"));
        let eight = rows.iter().find(|row| row.path == "items[1]");
        assert_eq!(eight.and_then(|row| row.key.as_deref()), Some("items"));
        assert_eq!(eight.map(|row| row.depth), Some(1));
    }

    #[test]
    fn given_a_typed_path_when_completed_then_the_next_steps_are_offered() {
        let rows = rows(&json!({"body": {"order_no": 1, "order": {"id": 2}}, "bytes": 3}));
        assert_eq!(completions(&rows, "body."), vec!["body.order_no", "body.order"]);
        assert_eq!(completions(&rows, "b"), vec!["body", "bytes"]);
        assert_eq!(completions(&rows, "body.order_no"), Vec::<String>::new());
    }

    #[test]
    fn given_a_filter_when_rows_are_filtered_then_every_word_is_in_the_path_or_value() {
        let rows = rows(&json!({"body": {"order_no": "o-17", "status": "paid"}}));
        let found: Vec<&str> = filtered(&rows, "order 17")
            .into_iter()
            .map(|row| row.path.as_str())
            .collect();
        assert_eq!(found, vec!["body.order_no"]);
    }

    #[test]
    fn given_a_picked_key_when_named_then_an_unset_request_variable_like_it_wins() {
        let unset = vec!["orderNo".to_owned(), "token".to_owned()];
        assert_eq!(suggest_name("order_no", &unset, &[]), "orderNo");
        assert_eq!(suggest_name("id", &unset, &[]), "id");
        assert_eq!(
            suggest_name("id", &unset, &["id".to_owned(), "id_2".to_owned()]),
            "id_3"
        );
        assert_eq!(similar("order", &unset), vec!["orderNo", "token"]);
        assert_eq!(last_key("body.items[0].order_no"), Some("order_no".to_owned()));
        assert_eq!(last_key("body[\"x.y\"]"), Some("x.y".to_owned()));
        assert_eq!(last_key("body.a.[0]"), None);
    }

    #[test]
    fn given_a_request_text_when_its_variables_are_read_then_each_shows_once_without_dynamics() {
        let text = "url: '{{http_url}}/orders/{{ order_no }}?t={{$timestamp}}&again={{http_url}}'";
        assert_eq!(variables_of(text), vec!["http_url", "order_no"]);
    }

    #[test]
    fn given_a_port_for_a_variable_the_request_uses_when_read_then_it_names_that_variable() {
        let kinds = kinds();
        let request = kinds
            .iter()
            .find(|kind| kind.type_id == REQUEST)
            .unwrap_or_else(|| unreachable!());
        let reading = Reading::of(request).unwrap_or_else(|| unreachable!());

        assert_eq!(reading.used("requestVariables|{{ac_app_id}}"), Some("ac_app_id"));
        assert_eq!(reading.used("requestVariables|v0url001"), None);
        assert_eq!(reading.used("success"), None);
    }

    #[test]
    fn given_a_new_reference_variable_when_added_with_its_wire_then_the_port_is_fed_and_undo_takes_both_away() {
        let kinds = kinds();
        let request = kinds
            .iter()
            .find(|kind| kind.type_id == REQUEST)
            .unwrap_or_else(|| unreachable!());
        let reading = Reading::of(request).unwrap_or_else(|| unreachable!());
        let mut draft = draft();
        let before = draft.doc.clone();
        let add = reading.add("pr0f1le1", &config(&draft, "pr0f1le1"), "v0new001", "user", "body.user");
        let wire = FlowEditOp::Connect {
            id: Some("c0new001".to_owned()),
            source: "l0gin001".to_owned(),
            source_port: "success".to_owned(),
            target: "pr0f1le1".to_owned(),
            target_port: reading.port("v0new001"),
        };
        let undo = draft
            .apply(&[add, wire], &kinds)
            .unwrap_or_else(|error| unreachable!("{error}"));
        let entry = reading
            .entry(&config(&draft, "pr0f1le1"), "v0new001")
            .unwrap_or_else(|| unreachable!());
        assert_eq!(
            entry,
            json!({"id": "v0new001", "type": "value/reference@2", "kind": "reference", "value": "body.user", "key": "user"})
        );
        let view = draft.view.as_ref().unwrap_or_else(|| unreachable!());
        let profile = view.nodes.iter().find(|node| node.id == "pr0f1le1");
        assert!(profile.is_some_and(|node| {
            node.inputs
                .iter()
                .any(|port| port.id == "requestVariables|v0new001" && port.label == "user")
        }));
        assert_eq!(
            draft.doc["flow"]["connections"]["c0new001"]["targetPort"],
            "requestVariables|v0new001"
        );
        draft
            .apply(&undo, &kinds)
            .unwrap_or_else(|error| unreachable!("{error}"));
        assert_eq!(draft.doc, before);
    }

    #[test]
    fn given_a_variable_when_its_mode_and_path_change_then_only_that_entry_changes() {
        let kinds = kinds();
        let request = kinds
            .iter()
            .find(|kind| kind.type_id == REQUEST)
            .unwrap_or_else(|| unreachable!());
        let reading = Reading::of(request).unwrap_or_else(|| unreachable!());
        let mut draft = draft();
        let to_value = reading
            .set_reads("pr0f1le1", &config(&draft, "pr0f1le1"), "v0tok001", false)
            .unwrap_or_else(|| unreachable!());
        draft
            .apply(&[to_value], &kinds)
            .unwrap_or_else(|error| unreachable!("{error}"));
        let token = reading.entry(&config(&draft, "pr0f1le1"), "v0tok001");
        assert_eq!(token.as_ref().map(|entry| reading.reads(entry)), Some(false));
        assert_eq!(token.as_ref().map(|entry| reading.value(entry)), Some(String::new()));
        let path = reading
            .set_path(
                "pr0f1le1",
                &config(&draft, "pr0f1le1"),
                "v0url002",
                "body.url",
                Some("url"),
            )
            .unwrap_or_else(|| unreachable!());
        draft
            .apply(&[path], &kinds)
            .unwrap_or_else(|error| unreachable!("{error}"));
        let url = reading
            .entry(&config(&draft, "pr0f1le1"), "v0url002")
            .unwrap_or_else(|| unreachable!());
        assert_eq!(
            (reading.name(&url), reading.value(&url)),
            ("url".to_owned(), "body.url".to_owned())
        );
        assert!(
            reading
                .set_path("pr0f1le1", &config(&draft, "pr0f1le1"), "nope", "a", None)
                .is_none()
        );
    }
}
