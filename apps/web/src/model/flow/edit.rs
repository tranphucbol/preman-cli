//! Canvas edits, applied to the page's copy of the flow before the engine answers, and the ops
//! that undo each one. The engine (`preman_flow::edit`) owns the file; this mirrors only what the
//! canvas needs to draw the edit at once: node entries, positions, connections and config values.
//! A stub engine never answers, so this copy is also what the e2e suite sees.

use std::collections::HashMap;

use protocol::flow::{
    DynamicPorts, FieldKind, FlowEditOp, FlowView, KindDescriptor, NodeView, PortSource, PortSpec, PortView, Position,
};
use serde_json::{Map, Value, json};

/// A node or connection id: what `preman_flow::edit` writes.
const ID_LENGTH: usize = 8;
const ID_ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";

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

    /// Apply `ops` in order and answer the ops that undo them all, last edit first.
    pub fn apply(&mut self, ops: &[FlowEditOp], kinds: &[KindDescriptor]) -> Vec<FlowEditOp> {
        let mut undo: Vec<Vec<FlowEditOp>> = Vec::with_capacity(ops.len());
        for op in ops {
            undo.push(self.apply_one(op, kinds));
        }
        undo.into_iter().rev().flatten().collect()
    }

    fn apply_one(&mut self, op: &FlowEditOp, kinds: &[KindDescriptor]) -> Vec<FlowEditOp> {
        match op {
            FlowEditOp::MoveNode { node, pos } => {
                let Some(entry) = node_mut(&mut self.doc, node) else {
                    return Vec::new();
                };
                let before = position(entry);
                entry.insert("pos".to_owned(), position_value(*pos));
                vec![FlowEditOp::MoveNode {
                    node: node.clone(),
                    pos: before,
                }]
            }
            FlowEditOp::Connect {
                id,
                source,
                source_port,
                target,
                target_port,
            } => {
                let id = id
                    .clone()
                    .unwrap_or_else(|| new_id(&self.doc, connections(&self.doc).len()));
                section_mut(&mut self.doc, "connections").insert(
                    id.clone(),
                    json!({ "source": source, "sourcePort": source_port, "target": target, "targetPort": target_port }),
                );
                vec![FlowEditOp::Disconnect { connection: id }]
            }
            FlowEditOp::Disconnect { connection } => {
                match section_mut(&mut self.doc, "connections").shift_remove(connection) {
                    Some(entry) => vec![reconnect(connection, &entry)],
                    None => Vec::new(),
                }
            }
            FlowEditOp::AddNode {
                id,
                type_id,
                pos,
                config,
            } => {
                let id = id.clone().unwrap_or_else(|| new_id(&self.doc, nodes(&self.doc).len()));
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
                vec![FlowEditOp::DeleteNode { node: id }]
            }
            FlowEditOp::DeleteNode { node } => {
                let Some(entry) = section_mut(&mut self.doc, "nodes").shift_remove(node) else {
                    return Vec::new();
                };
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
                undo
            }
            FlowEditOp::SetField { node, path, value } => {
                let Some(entry) = node_mut(&mut self.doc, node) else {
                    return Vec::new();
                };
                let config = entry.entry("config").or_insert_with(|| json!({}));
                let before = path
                    .iter()
                    .try_fold(&*config, |at, key| at.get(key))
                    .cloned()
                    .unwrap_or(Value::Null);
                set_path(config, path, value.clone());
                let type_id = entry.get("type").and_then(Value::as_str).unwrap_or_default().to_owned();
                let config = entry.get("config").cloned().unwrap_or_default();
                if let Some(view) = self
                    .view
                    .as_mut()
                    .and_then(|flow| flow.nodes.iter_mut().find(|view| &view.id == node))
                    && kinds.iter().any(|kind| kind.type_id == type_id)
                {
                    *view = provisional(node, &type_id, &config, kinds);
                }
                vec![FlowEditOp::SetField {
                    node: node.clone(),
                    path: path.clone(),
                    value: before,
                }]
            }
        }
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

fn set_path(at: &mut Value, path: &[String], value: Value) {
    let Some((last, parents)) = path.split_last() else {
        *at = value;
        return;
    };
    let map = parents.iter().fold(object(at), |map, key| {
        object(map.entry(key.clone()).or_insert(Value::Null))
    });
    if value.is_null() {
        map.shift_remove(last);
    } else {
        map.insert(last.clone(), value);
    }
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

/// Where `node` sits in the document.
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
    let Some(kind) = kinds.iter().find(|kind| kind.type_id == type_id) else {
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
    let mut outputs = fixed(&kind.outputs);
    for dynamic in kind.dynamic_ports.iter() {
        let side = match dynamic.side {
            protocol::flow::PortSide::Input => &mut inputs,
            protocol::flow::PortSide::Output => &mut outputs,
        };
        side.extend(listed(dynamic, config));
    }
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
        let undo = draft.apply(ops, &kinds);
        draft.apply(&undo, &kinds);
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
        draft.apply(
            &[FlowEditOp::DeleteNode {
                node: "pr0f1le1".to_owned(),
            }],
            &sample::flow_kinds(),
        );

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
        );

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
        draft.apply(
            &[FlowEditOp::SetField {
                node: "0utput01".to_owned(),
                path: vec!["outputs".to_owned()],
                value: json!([{ "id": "o0one001", "key": "one" }]),
            }],
            &sample::flow_kinds(),
        );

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
