//! Canvas edits, applied to the page's copy of the flow before the engine answers, and the ops
//! that undo each one. The engine (`preman_flow::edit`) owns the file; this mirrors only what the
//! canvas needs to draw the edit at once: node entries, positions, connections and config values.
//! A stub engine never answers, so this copy is also what the e2e suite sees.

use std::collections::{HashMap, HashSet};

use super::problem::{is_unwired, names_node, unwired};
use protocol::flow::{
    DynamicPorts, FieldKind, FlowEditOp, FlowView, KindDescriptor, NodeView, PortSource, PortSpec, PortView, Position,
};
use serde_json::{Map, Value, json};

/// A node or connection id: what `preman_flow::edit` writes.
const ID_LENGTH: usize = 8;
const ID_ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
/// Where Postman keeps a flow's configurations, and where it keeps their values.
const DEFINITIONS: [&str; 3] = ["flow", "config", "definitions"];
const LOCKBOX: &str = "lockbox";
/// A configuration field's value: `@global/` and the configuration's id, as Postman writes it.
pub const GLOBAL_PREFIX: &str = "@global/";
/// How the engine names the port of a variable a request uses that no entry names.
const USED_OPEN: &str = "{{";
const USED_CLOSE: &str = "}}";

/// The flow as the canvas holds it: the document, the engine's view of it, and the views of nodes
/// deleted since it last answered, so undoing a delete draws the node with the ports it had.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Draft {
    pub doc: Value,
    pub view: Option<FlowView>,
    removed: HashMap<String, NodeView>,
}

impl Draft {
    pub fn new(doc: Value, view: Option<FlowView>) -> Self {
        Self {
            doc,
            view,
            removed: HashMap::new(),
        }
    }

    /// Apply `ops` in order and answer the ops that undo them all, last edit first. An op the
    /// engine would refuse is refused here too, with nothing of the batch kept, so an undo never
    /// holds the inverse of an edit the file did not take.
    pub fn apply(&mut self, ops: &[FlowEditOp], kinds: &[KindDescriptor]) -> Result<Vec<FlowEditOp>, String> {
        let mut next = self.clone();
        let mut undo: Vec<Vec<FlowEditOp>> = Vec::with_capacity(ops.len());
        for op in ops {
            undo.push(next.apply_one(op, kinds)?);
        }
        next.restate_unwired();
        *self = next;
        Ok(undo.into_iter().rev().flatten().collect())
    }

    /// The engine's required-input problems, said again for the wires as the draft has them: a
    /// block just dropped or unwired says what it lacks before the engine's answer comes, and in
    /// the sample, where none comes. The engine's answer replaces them with its own.
    fn restate_unwired(&mut self) {
        let Some(flow) = self.view.as_mut() else {
            return;
        };
        let wired: HashSet<(String, String)> = connections(&self.doc)
            .values()
            .filter_map(|link| {
                Some((
                    link.get("target")?.as_str()?.to_owned(),
                    link.get("targetPort")?.as_str()?.to_owned(),
                ))
            })
            .collect();
        let flows: Vec<String> = flow
            .problems
            .iter()
            .filter(|problem| !names_node(problem))
            .cloned()
            .collect();
        for node in &mut flow.nodes {
            node.problems.retain(|problem| !is_unwired(problem));
            if !node.known {
                continue;
            }
            for port in &node.inputs {
                if port.required && !port.has_default && !wired.contains(&(node.id.clone(), port.id.clone())) {
                    node.problems.push(unwired(&node.id, &node.title, &port.label));
                }
            }
        }
        flow.problems = flow
            .nodes
            .iter()
            .flat_map(|node| node.problems.iter().cloned())
            .chain(flows)
            .collect();
    }

    fn apply_one(&mut self, op: &FlowEditOp, kinds: &[KindDescriptor]) -> Result<Vec<FlowEditOp>, String> {
        match op {
            FlowEditOp::MoveNode { node, pos } => {
                finite(node, *pos)?;
                let entry = node_mut(&mut self.doc, node).ok_or_else(|| no_node(node))?;
                let before = position(entry);
                entry.insert("pos".to_owned(), position_value(*pos));
                Ok(vec![FlowEditOp::MoveNode {
                    node: node.clone(),
                    pos: before,
                }])
            }
            FlowEditOp::Connect {
                id,
                source,
                source_port,
                target,
                target_port,
            } => {
                for end in [source, target] {
                    node_mut(&mut self.doc, end).ok_or_else(|| no_node(end))?;
                }
                let link =
                    json!({ "source": source, "sourcePort": source_port, "target": target, "targetPort": target_port });
                if connections(&self.doc).values().any(|existing| existing == &link) {
                    return Err(format!(
                        "{source} {source_port} is already connected to {target} {target_port}"
                    ));
                }
                let id = id
                    .clone()
                    .unwrap_or_else(|| new_id(&self.doc, connections(&self.doc).len()));
                section_mut(&mut self.doc, "connections").insert(id.clone(), link);
                Ok(vec![FlowEditOp::Disconnect { connection: id }])
            }
            FlowEditOp::Disconnect { connection } => {
                match section_mut(&mut self.doc, "connections").shift_remove(connection) {
                    Some(entry) => Ok(vec![reconnect(connection, &entry)]),
                    None => Err(format!("the flow file's /flow/connections has no \"{connection}\"")),
                }
            }
            FlowEditOp::AddNode {
                id,
                type_id,
                pos,
                config,
            } => {
                let id = id.clone().unwrap_or_else(|| new_id(&self.doc, nodes(&self.doc).len()));
                finite(&id, *pos)?;
                if nodes(&self.doc).contains_key(&id) {
                    return Err(format!("the flow file's /flow/nodes already has \"{id}\""));
                }
                let config = config.clone().unwrap_or_else(|| json!({}));
                section_mut(&mut self.doc, "nodes").insert(
                    id.clone(),
                    json!({
                        "type": type_id,
                        "pos": position_value(*pos),
                        "config": config,
                        "ui": { "data": {}, "namedInputsExpanded": false },
                    }),
                );
                let view = self
                    .removed
                    .remove(&id)
                    .unwrap_or_else(|| provisional(&id, type_id, &config, kinds));
                if let Some(flow) = self.view.as_mut() {
                    flow.nodes.push(view);
                }
                Ok(vec![FlowEditOp::DeleteNode { node: id }])
            }
            FlowEditOp::DeleteNode { node } => {
                let entry = section_mut(&mut self.doc, "nodes")
                    .shift_remove(node)
                    .ok_or_else(|| no_node(node))?;
                let mut undo = vec![FlowEditOp::AddNode {
                    id: Some(node.clone()),
                    type_id: entry.get("type").and_then(Value::as_str).unwrap_or_default().to_owned(),
                    pos: entry.as_object().map(position).unwrap_or(Position { x: 0.0, y: 0.0 }),
                    config: entry.get("config").cloned(),
                }];
                let links = section_mut(&mut self.doc, "connections");
                let attached: Vec<String> = links
                    .iter()
                    .filter(|(_, link)| ["source", "target"].iter().any(|end| link[end] == node.as_str()))
                    .map(|(id, _)| id.clone())
                    .collect();
                for id in attached {
                    if let Some(link) = links.shift_remove(&id) {
                        undo.push(reconnect(&id, &link));
                    }
                }
                if let Some(flow) = self.view.as_mut()
                    && let Some(at) = flow.nodes.iter().position(|view| &view.id == node)
                {
                    self.removed.insert(node.clone(), flow.nodes.remove(at));
                }
                Ok(undo)
            }
            FlowEditOp::SetField { node, path, value } => {
                if path.is_empty() {
                    return Err(format!("a field edit on node {node} names no field"));
                }
                let entry = node_mut(&mut self.doc, node).ok_or_else(|| no_node(node))?;
                if value.is_null() && !entry.contains_key("config") {
                    return Ok(Vec::new());
                }
                let config = entry.entry("config").or_insert_with(|| json!({}));
                // The undo clears the highest level this set creates, so no empty object stays.
                let present = path
                    .iter()
                    .scan(&*config, |at, key| {
                        *at = at.get(key)?;
                        Some(*at)
                    })
                    .count();
                let undo_path = path[..(present + 1).min(path.len())].to_vec();
                let before = path
                    .iter()
                    .try_fold(&*config, |at, key| at.get(key))
                    .cloned()
                    .unwrap_or(Value::Null);
                set_path(config, path, value.clone())?;
                let type_id = entry.get("type").and_then(Value::as_str).unwrap_or_default().to_owned();
                let config = entry.get("config").cloned().unwrap_or_default();
                if let Some(view) = self
                    .view
                    .as_mut()
                    .and_then(|flow| flow.nodes.iter_mut().find(|view| &view.id == node))
                    && kinds.iter().any(|kind| kind.reads(&type_id))
                {
                    let mut next = provisional(node, &type_id, &config, kinds);
                    keep_used(view, &mut next);
                    *view = next;
                }
                Ok(vec![FlowEditOp::SetField {
                    node: node.clone(),
                    path: undo_path,
                    value: before,
                }])
            }
            FlowEditOp::SetConfiguration { id, definition, value } => {
                let undo = FlowEditOp::SetConfiguration {
                    id: id.clone(),
                    definition: configuration(&self.doc, id).cloned().unwrap_or(Value::Null),
                    value: self
                        .doc
                        .get(LOCKBOX)
                        .and_then(|lockbox| lockbox.get(id))
                        .and_then(|kept| kept.get("value"))
                        .cloned()
                        .unwrap_or(Value::Null),
                };
                let defined: Vec<String> = DEFINITIONS
                    .iter()
                    .map(|key| (*key).to_owned())
                    .chain([id.clone()])
                    .collect();
                let kept = vec![LOCKBOX.to_owned(), id.clone()];
                if definition.is_null() {
                    set_path(&mut self.doc, &defined, Value::Null)?;
                    set_path(&mut self.doc, &kept, Value::Null)?;
                } else {
                    let def = definition.get("def").cloned().unwrap_or_else(|| json!({}));
                    set_path(&mut self.doc, &defined, definition.clone())?;
                    set_path(&mut self.doc, &kept, json!({ "def": def, "value": value }))?;
                }
                Ok(vec![undo])
            }
        }
    }
}

impl Draft {
    /// Whether an op would leave the flow as it is: a field set to the value it holds, or a
    /// field cleared that is not there. A field committed twice (by the page, then by leaving
    /// it) is sent once.
    pub fn unchanged(&self, op: &FlowEditOp) -> bool {
        let FlowEditOp::SetField { node, path, value } = op else {
            return false;
        };
        let Some(entry) = self.doc.pointer("/flow/nodes").and_then(|nodes| nodes.get(node)) else {
            return false;
        };
        let held = entry
            .get("config")
            .and_then(|config| path.iter().try_fold(config, |at, key| at.get(key)));
        held.unwrap_or(&Value::Null) == value
    }
}

fn no_node(node: &str) -> String {
    format!("the flow has no node {node}")
}

/// JSON has no NaN or infinity: the engine refuses such a position, so the page does first.
fn finite(node: &str, pos: Position) -> Result<(), String> {
    if pos.x.is_finite() && pos.y.is_finite() {
        Ok(())
    } else {
        Err(format!(
            "node {node} cannot move to ({}, {}): a position is a finite number",
            pos.x, pos.y
        ))
    }
}

fn reconnect(id: &str, link: &Value) -> FlowEditOp {
    let end = |key: &str| link.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
    FlowEditOp::Connect {
        id: Some(id.to_owned()),
        source: end("source"),
        source_port: end("sourcePort"),
        target: end("target"),
        target_port: end("targetPort"),
    }
}

/// `value` set at `path` under `at`, creating every missing object on the way; a null clears the
/// key. A level that holds something other than an object is refused, as the engine refuses it.
fn set_path(at: &mut Value, path: &[String], value: Value) -> Result<(), String> {
    let Some((last, parents)) = path.split_last() else {
        return Err("a field edit names no field".to_owned());
    };
    let mut map = at.as_object_mut().ok_or_else(not_an_object)?;
    for key in parents {
        if value.is_null() && !map.contains_key(key) {
            return Ok(());
        }
        map = map
            .entry(key.clone())
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .ok_or_else(not_an_object)?;
    }
    if value.is_null() {
        map.shift_remove(last);
    } else {
        map.insert(last.clone(), value);
    }
    Ok(())
}

fn not_an_object() -> String {
    "the field sits under a value that is not an object".to_owned()
}

/// `value` as a map, replacing whatever else it held: an edit always lands somewhere.
fn object(value: &mut Value) -> &mut Map<String, Value> {
    if !value.is_object() {
        *value = Value::Object(Map::new());
    }
    match value {
        Value::Object(map) => map,
        _ => unreachable!("just made an object"),
    }
}

fn section_mut<'a>(doc: &'a mut Value, key: &str) -> &'a mut Map<String, Value> {
    let flow = object(object(doc).entry("flow").or_insert(Value::Null));
    object(flow.entry(key).or_insert(Value::Null))
}

fn node_mut<'a>(doc: &'a mut Value, node: &str) -> Option<&'a mut Map<String, Value>> {
    doc.pointer_mut("/flow/nodes")?.get_mut(node)?.as_object_mut()
}

/// A whole coordinate is written as an integer, the way the engine and Postman write one.
fn position_value(pos: Position) -> Value {
    let coordinate = |value: f64| {
        #[allow(clippy::cast_possible_truncation)]
        let whole = value as i64;
        #[allow(clippy::cast_precision_loss)]
        if value.fract() == 0.0 && whole as f64 == value {
            return json!(whole);
        }
        json!(value)
    };
    json!({ "x": coordinate(pos.x), "y": coordinate(pos.y) })
}

fn position(entry: &Map<String, Value>) -> Position {
    let axis = |key: &str| {
        entry
            .get("pos")
            .and_then(|pos| pos.get(key))
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
    };
    Position {
        x: axis("x"),
        y: axis("y"),
    }
}

/// The document's nodes, in file order.
pub fn nodes(doc: &Value) -> Map<String, Value> {
    doc.pointer("/flow/nodes")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

/// The document's connections, in file order.
pub fn connections(doc: &Value) -> Map<String, Value> {
    doc.pointer("/flow/connections")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

/// A configuration's definition, as `flow.config.definitions` holds it.
pub fn configuration<'a>(doc: &'a Value, id: &str) -> Option<&'a Value> {
    DEFINITIONS.iter().try_fold(doc, |at, key| at.get(key))?.get(id)
}

/// The flow's configurations as `(id, name)`, in file order; one without a name reads as its id.
pub fn configurations(doc: &Value) -> Vec<(String, String)> {
    DEFINITIONS
        .iter()
        .try_fold(doc, |at, key| at.get(key))
        .and_then(Value::as_object)
        .map(|definitions| {
            definitions
                .iter()
                .map(|(id, definition)| {
                    let name = definition.pointer("/ui/name").and_then(Value::as_str).unwrap_or(id);
                    (id.clone(), name.to_owned())
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The config a new block of `kind` is added with: `config` with the kind's starting settings
/// under it, as Postman writes them into a new block (record 114). A key `config` has wins.
pub fn starting(kind: Option<&KindDescriptor>, config: Option<Value>) -> Option<Value> {
    let starts = kind
        .and_then(|kind| kind.starts.as_deref())
        .and_then(|text| serde_json::from_str::<Map<String, Value>>(text).ok());
    let Some(starts) = starts else {
        return config;
    };
    let mut config = match config {
        Some(Value::Object(config)) => config,
        None => Map::new(),
        other => return other,
    };
    for (key, value) in starts {
        config.entry(key).or_insert(value);
    }
    Some(Value::Object(config))
}

/// The nodes of `type_id` as `(id, name)`, in file order: named by their `name`, else their id.
pub fn named_nodes(doc: &Value, type_id: &str) -> Vec<(String, String)> {
    nodes(doc)
        .into_iter()
        .filter(|(_, node)| node.get("type").and_then(Value::as_str) == Some(type_id))
        .map(|(id, node)| {
            let name = node
                .pointer("/config/name")
                .and_then(Value::as_str)
                .filter(|name| !name.trim().is_empty())
                .map_or_else(|| id.clone(), str::to_owned);
            (id, name)
        })
        .collect()
}

/// A configuration's value, as the `lockbox` keeps it.
pub fn configuration_value<'a>(doc: &'a Value, id: &str) -> Option<&'a Value> {
    doc.get(LOCKBOX)?.get(id)?.get("value")
}

/// Where `node` sits in the document.
/// Whether a field's value leaves it empty: nothing set, an empty string or list, or a request
/// reference with no path. A required field says so only while it is empty.
pub fn unfilled(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.trim().is_empty(),
        Value::Array(items) => items.is_empty(),
        Value::Object(map) => {
            map.is_empty()
                || map
                    .get("path")
                    .is_some_and(|path| path.as_str().is_none_or(str::is_empty))
        }
        _ => false,
    }
}

pub fn node_position(doc: &Value, node: &str) -> Option<Position> {
    doc.pointer("/flow/nodes")?.get(node)?.as_object().map(position)
}

/// A fresh 8-character id no node or connection of `doc` has. `salt` varies it between calls
/// made before the document changes.
pub fn new_id(doc: &Value, salt: usize) -> String {
    let taken = |id: &str| {
        ["/flow/nodes", "/flow/connections"]
            .iter()
            .any(|at| doc.pointer(at).and_then(|map| map.get(id)).is_some())
    };
    let mut seed = (salt as u64).wrapping_add(0x9e37_79b9_7f4a_7c15);
    seed ^= doc.to_string().len() as u64;
    loop {
        let id: String = (0..ID_LENGTH)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                char::from(ID_ALPHABET[(seed % ID_ALPHABET.len() as u64) as usize])
            })
            .collect();
        if !taken(&id) {
            return id;
        }
    }
}

/// The view the engine would answer for a node, from its descriptor: its static ports, the ones
/// its config lists add, and its title. Ports a referenced flow adds wait for the engine.
pub fn provisional(id: &str, type_id: &str, config: &Value, kinds: &[KindDescriptor]) -> NodeView {
    let Some(kind) = kinds.iter().find(|kind| kind.reads(type_id)) else {
        return NodeView {
            id: id.to_owned(),
            type_id: type_id.to_owned(),
            title: type_id.to_owned(),
            known: false,
            inputs: Vec::new(),
            outputs: Vec::new(),
            problems: Vec::new(),
        };
    };
    let fixed = |ports: &[PortSpec]| -> Vec<PortView> {
        ports
            .iter()
            .map(|port| PortView {
                id: port.id.to_string(),
                label: port.label.to_string(),
                role: port.role,
                required: port.required,
                has_default: false,
            })
            .collect()
    };
    let mut inputs = fixed(&kind.inputs);
    // Grown outputs come before the fixed ones, as the engine lists them: Condition's cases,
    // then its Default.
    let mut outputs = Vec::new();
    for dynamic in kind.dynamic_ports.iter() {
        let side = match dynamic.side {
            protocol::flow::PortSide::Input => &mut inputs,
            protocol::flow::PortSide::Output => &mut outputs,
        };
        side.extend(listed(dynamic, config));
    }
    outputs.extend(fixed(&kind.outputs));
    NodeView {
        id: id.to_owned(),
        type_id: type_id.to_owned(),
        title: summary(kind, config)
            .and_then(|(_, name, _)| name)
            .unwrap_or_else(|| kind.title.to_string()),
        known: true,
        inputs,
        outputs,
        problems: Vec::new(),
    }
}

/// Whether a port is one the engine adds for a `{{variable}}` the request uses that no entry
/// names: `requestVariables|{{name}}`.
fn is_used_port(port: &str) -> bool {
    port.split_once('|')
        .is_some_and(|(_, rest)| rest.starts_with(USED_OPEN) && rest.ends_with(USED_CLOSE))
}

/// The ports a provisional view cannot know, carried over from the engine's last answer: the
/// variables the request uses, but for one an entry now names.
fn keep_used(previous: &NodeView, next: &mut NodeView) {
    let kept: Vec<PortView> = previous
        .inputs
        .iter()
        .filter(|port| is_used_port(&port.id) && !next.inputs.iter().any(|listed| listed.label == port.label))
        .cloned()
        .collect();
    next.inputs.extend(kept);
}

fn listed(dynamic: &DynamicPorts, config: &Value) -> Vec<PortView> {
    let PortSource::ConfigList { list, label } = &dynamic.source else {
        return Vec::new();
    };
    config
        .get(list.as_ref())
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| {
            Some(PortView {
                id: format!("{}{}", dynamic.prefix, item.get("id")?.as_str()?),
                label: item
                    .get(label.as_ref())
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                role: protocol::flow::PortRole::Data,
                required: false,
                has_default: false,
            })
        })
        .collect()
}

/// What a node runs, when its kind names a request: the request's verb, name and path, from the
/// first request field of its config.
pub fn summary(kind: &KindDescriptor, config: &Value) -> Option<(Option<String>, Option<String>, String)> {
    let field = kind.fields.iter().find(|field| field.kind == FieldKind::RequestRef)?;
    let value = config.get(field.key.as_ref())?;
    let text = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    Some((text("method"), text("name"), text("path")?))
}

#[cfg(test)]
mod tests {
    #[test]
    fn given_an_empty_or_pathless_value_when_checked_then_it_is_unfilled() {
        assert!(unfilled(&Value::Null));
        assert!(unfilled(&json!("  ")));
        assert!(unfilled(&json!([])));
        assert!(unfilled(&json!({ "path": "" })));
        assert!(!unfilled(
            &json!({ "path": "postman/collections/admin/Login.request.yaml" })
        ));
        assert!(!unfilled(&json!("QC")));
        assert!(!unfilled(&json!(0)));
    }

    use protocol::sample;

    use super::*;

    fn fixture() -> Draft {
        let catalog = sample::named("flows").unwrap_or_else(|| unreachable!());
        let document = sample::document(&catalog, sample::SAMPLE_FLOW_ID).unwrap_or_else(|| unreachable!());
        let data: protocol::flow::FlowDocument =
            serde_json::from_value(document.data).unwrap_or_else(|_| unreachable!());
        Draft::new(data.doc, data.view)
    }

    fn undone(ops: &[FlowEditOp]) -> (Draft, Draft) {
        let kinds = sample::flow_kinds();
        let before = fixture();
        let mut draft = before.clone();
        let undo = draft.apply(ops, &kinds).expect("the edit");
        draft.apply(&undo, &kinds).expect("its undo");
        (before, draft)
    }

    #[test]
    fn given_a_move_when_undone_then_the_node_is_back_where_it_was() {
        let (before, after) = undone(&[FlowEditOp::MoveNode {
            node: "l0gin001".to_owned(),
            pos: Position { x: 8.0, y: 16.0 },
        }]);

        assert_eq!(
            node_position(&after.doc, "l0gin001"),
            node_position(&before.doc, "l0gin001")
        );
    }

    #[test]
    fn given_a_disconnect_when_undone_then_the_connection_comes_back_under_its_id() {
        let (before, after) = undone(&[FlowEditOp::Disconnect {
            connection: "c0nn0001".to_owned(),
        }]);

        assert_eq!(
            connections(&after.doc).get("c0nn0001"),
            connections(&before.doc).get("c0nn0001")
        );
    }

    #[test]
    fn given_a_deleted_node_when_undone_then_its_entry_view_and_connections_return() {
        let (before, after) = undone(&[FlowEditOp::DeleteNode {
            node: "pr0f1le1".to_owned(),
        }]);

        let entry = |draft: &Draft| {
            nodes(&draft.doc)
                .get("pr0f1le1")
                .map(|node| (node["type"].clone(), node["pos"].clone(), node["config"].clone()))
        };
        assert_eq!(entry(&after), entry(&before));
        assert_eq!(connections(&after.doc).len(), connections(&before.doc).len());
        let ports = |draft: &Draft| {
            draft
                .view
                .as_ref()
                .and_then(|view| view.nodes.iter().find(|node| node.id == "pr0f1le1"))
                .map(|node| node.inputs.len())
        };
        assert_eq!(ports(&after), ports(&before));
    }

    #[test]
    fn given_a_deleted_node_when_applied_then_its_connections_go_with_it() {
        let mut draft = fixture();
        draft
            .apply(
                &[FlowEditOp::DeleteNode {
                    node: "pr0f1le1".to_owned(),
                }],
                &sample::flow_kinds(),
            )
            .expect("the edit");

        assert!(
            connections(&draft.doc)
                .values()
                .all(|link| link["source"] != "pr0f1le1" && link["target"] != "pr0f1le1")
        );
        assert!(
            draft
                .view
                .iter()
                .flat_map(|view| &view.nodes)
                .all(|node| node.id != "pr0f1le1")
        );
    }

    #[test]
    fn given_a_new_request_block_when_added_then_it_starts_with_postmans_settings_under_its_own() {
        let kinds = sample::flow_kinds();
        let request = kinds.iter().find(|kind| kind.type_id == "task/http-request@2");
        let element = json!({ "element": { "name": "Orders" }, "parseBody": false });
        assert_eq!(
            starting(request, Some(element)),
            Some(json!({
                "element": { "name": "Orders" },
                "parseBody": false,
                "trackGlobalEnvironment": true
            }))
        );
        // No "Allow scripts to update environment variables" of its own: it takes the flow's,
        // the workspace's, then on (record 115).
        assert_eq!(starting(request, None), Some(json!({ "trackGlobalEnvironment": true })));
        let delay = kinds.iter().find(|kind| kind.type_id == "preman/delay@1");
        assert_eq!(starting(delay, None), None);
    }

    #[test]
    fn given_a_for_block_dropped_when_applied_then_its_list_is_a_problem_until_wired() {
        let kinds = sample::flow_kinds();
        let mut draft = fixture();
        let unwired = |draft: &Draft| {
            draft
                .view
                .iter()
                .flat_map(|view| &view.problems)
                .filter(|problem| problem.starts_with("node f0r00001 (For)"))
                .count()
        };
        draft
            .apply(
                &[FlowEditOp::AddNode {
                    id: Some("f0r00001".to_owned()),
                    type_id: "preman/for@1".to_owned(),
                    pos: Position { x: 0.0, y: 300.0 },
                    config: None,
                }],
                &kinds,
            )
            .expect("the drop");
        assert_eq!(unwired(&draft), 1);

        draft
            .apply(
                &[FlowEditOp::Connect {
                    id: None,
                    source: "l0gin001".to_owned(),
                    source_port: "success".to_owned(),
                    target: "f0r00001".to_owned(),
                    target_port: "list".to_owned(),
                }],
                &kinds,
            )
            .expect("the wire");
        assert_eq!(unwired(&draft), 0);
    }

    #[test]
    fn given_an_added_request_node_when_applied_then_its_view_comes_from_the_descriptor() {
        let mut draft = fixture();
        let undo = draft.apply(
            &[FlowEditOp::AddNode {
                id: Some("n3wn0de1".to_owned()),
                type_id: "task/http-request@2".to_owned(),
                pos: Position { x: 0.0, y: 300.0 },
                config: Some(json!({ "element": { "name": "Orders", "method": "GET", "path": "postman/collections/a/Orders.request.yaml" } })),
            }],
            &sample::flow_kinds(),
        )
        .expect("the edit");

        let view = draft
            .view
            .as_ref()
            .and_then(|view| view.nodes.iter().find(|node| node.id == "n3wn0de1"));
        assert_eq!(view.map(|node| node.title.as_str()), Some("Orders"));
        assert_eq!(view.map(|node| node.inputs[0].id.as_str()), Some("@"));
        assert_eq!(
            undo,
            vec![FlowEditOp::DeleteNode {
                node: "n3wn0de1".to_owned()
            }]
        );
    }

    #[test]
    fn given_a_set_field_on_a_list_when_applied_then_the_dynamic_ports_follow() {
        let mut draft = fixture();
        draft
            .apply(
                &[FlowEditOp::SetField {
                    node: "0utput01".to_owned(),
                    path: vec!["outputs".to_owned()],
                    value: json!([{ "id": "o0one001", "key": "one" }]),
                }],
                &sample::flow_kinds(),
            )
            .expect("the edit");

        let view = draft
            .view
            .as_ref()
            .and_then(|view| view.nodes.iter().find(|node| node.id == "0utput01"));
        assert_eq!(
            view.map(|node| node.inputs.iter().map(|port| port.id.clone()).collect::<Vec<_>>()),
            Some(vec!["outputs|o0one001".to_owned()])
        );
    }

    #[test]
    fn given_a_variable_the_request_uses_when_its_list_changes_then_its_port_stays_until_an_entry_names_it() {
        const USED: &str = "requestVariables|{{tenant}}";
        let kinds = sample::flow_kinds();
        let mut draft = fixture();
        let login = |draft: &mut Draft| {
            draft
                .view
                .as_mut()
                .and_then(|view| view.nodes.iter_mut().find(|node| node.id == "l0gin001"))
                .map(|node| &mut node.inputs)
                .unwrap_or_else(|| unreachable!())
                .clone()
        };
        if let Some(node) = draft
            .view
            .as_mut()
            .and_then(|view| view.nodes.iter_mut().find(|node| node.id == "l0gin001"))
        {
            node.inputs.push(PortView {
                id: USED.to_owned(),
                label: "tenant".to_owned(),
                role: protocol::flow::PortRole::Data,
                required: false,
                has_default: false,
            });
        }
        let entry = |id: &str, key: &str| json!({ "id": id, "type": "value/reference@2", "kind": "reference", "value": "", "key": key });
        let mut set = |entries: Value| {
            draft
                .apply(
                    &[FlowEditOp::SetField {
                        node: "l0gin001".to_owned(),
                        path: vec!["requestVariables".to_owned()],
                        value: entries,
                    }],
                    &kinds,
                )
                .expect("the edit");
            login(&mut draft).into_iter().map(|port| port.id).collect::<Vec<_>>()
        };

        let kept = set(json!([entry("v0url001", "http_url"), entry("v0usr001", "user")]));
        let named = set(json!([entry("v0url001", "http_url"), entry("v0tnt001", "tenant")]));

        assert!(kept.iter().any(|id| id == USED));
        assert!(kept.iter().any(|id| id == "requestVariables|v0usr001"));
        assert!(!named.iter().any(|id| id == USED));
        assert!(named.iter().any(|id| id == "requestVariables|v0tnt001"));
    }

    #[test]
    fn given_a_set_field_when_undone_then_the_old_value_returns() {
        let path = vec!["element".to_owned(), "name".to_owned()];
        let (before, after) = undone(&[FlowEditOp::SetField {
            node: "l0gin001".to_owned(),
            path: path.clone(),
            value: json!("Sign in"),
        }]);

        assert_eq!(
            after.doc.pointer("/flow/nodes/l0gin001/config/element/name"),
            before.doc.pointer("/flow/nodes/l0gin001/config/element/name")
        );
    }

    #[test]
    fn given_a_field_set_to_what_it_holds_when_asked_then_the_edit_is_unchanged() {
        let draft = fixture();
        let set = |path: &[&str], value: Value| FlowEditOp::SetField {
            node: "l0gin001".to_owned(),
            path: path.iter().map(|key| (*key).to_owned()).collect(),
            value,
        };

        assert!(draft.unchanged(&set(&["element", "name"], json!("Login"))));
        assert!(draft.unchanged(&set(&["nothing"], Value::Null)));
        assert!(!draft.unchanged(&set(&["element", "name"], json!("Sign in"))));
        assert!(!draft.unchanged(&FlowEditOp::SetField {
            node: "n0where1".to_owned(),
            path: vec!["nothing".to_owned()],
            value: Value::Null,
        }));
    }

    #[test]
    fn given_a_batch_when_undone_then_the_inverses_run_last_edit_first() {
        let (before, after) = undone(&[
            FlowEditOp::Connect {
                id: Some("c0nnnew1".to_owned()),
                source: "st4rt001".to_owned(),
                source_port: "success".to_owned(),
                target: "v1ewer01".to_owned(),
                target_port: "value".to_owned(),
            },
            FlowEditOp::DeleteNode {
                node: "v1ewer01".to_owned(),
            },
        ]);

        assert_eq!(connections(&after.doc), connections(&before.doc));
        assert!(nodes(&after.doc).contains_key("v1ewer01"));
    }

    /// The cases the engine's own test applies to the same file, with what it wrote or refused.
    const SHARED_CASES: &str = include_str!("../../../../../crates/preman-protocol/fixtures/flow-edits.jsonl");

    #[derive(serde::Deserialize)]
    struct SharedCase {
        name: String,
        ops: Vec<FlowEditOp>,
        after: Option<Value>,
        error: Option<String>,
    }

    #[test]
    fn given_the_engines_edit_cases_when_the_page_applies_them_then_it_agrees_and_undo_returns() {
        let kinds = sample::flow_kinds();
        for line in SHARED_CASES.lines() {
            let case: SharedCase = serde_json::from_str(line).expect("a case");
            let before = fixture();
            let mut draft = before.clone();
            match (draft.apply(&case.ops, &kinds), case.after, case.error) {
                (Ok(undo), Some(after), None) => {
                    assert_eq!(draft.doc, after, "{}", case.name);
                    draft.apply(&undo, &kinds).expect("its undo");
                    assert_eq!(draft.doc, before.doc, "{} undone", case.name);
                }
                (Err(error), None, Some(engine)) => {
                    assert_eq!(error, engine, "{}", case.name);
                    assert_eq!(draft, before, "{} refused, nothing kept", case.name);
                }
                (page, after, engine) => {
                    panic!("{}: the page said {page:?}, the engine {after:?} {engine:?}", case.name)
                }
            }
        }
    }

    #[test]
    fn given_a_document_when_an_id_is_made_then_it_is_eight_free_characters() {
        let doc = fixture().doc;
        let id = new_id(&doc, 0);

        assert_eq!(id.len(), ID_LENGTH);
        assert!(id.bytes().all(|byte| ID_ALPHABET.contains(&byte)));
        assert!(!nodes(&doc).contains_key(&id));
        assert_ne!(new_id(&doc, 1), id);
    }
}
