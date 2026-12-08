//! The canvas's edits to a `.flow` file, each written as a splice (decision 4): a move rewrites
//! one `pos`, a connect appends one entry, a delete cuts one entry's span. Every byte the edit
//! does not name stays as it was.

use std::collections::HashSet;
use std::time::{SystemTime, UNIX_EPOCH};

use preman_errors::PremanError;
use serde_json::{Value, json};

use crate::file::spans;
use crate::splice::{insert_entry, remove_entry, replace_value};
use crate::wire::{FlowEditOp, FlowEditResult, Position};

const NODES: [&str; 2] = ["flow", "nodes"];
const CONNECTIONS: [&str; 2] = ["flow", "connections"];
/// Where Postman keeps a flow's configurations, and where it keeps their values.
const DEFINITIONS: [&str; 3] = ["flow", "config", "definitions"];
const LOCKBOX: &str = "lockbox";
/// Postman's node and connection ids are eight characters of this alphabet.
const ID_ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
const ID_LENGTH: usize = 8;
/// SplitMix64's increment and multipliers.
const MIX_GAMMA: u64 = 0x9E37_79B9_7F4A_7C15;
const MIX_FIRST: u64 = 0xBF58_476D_1CE4_E5B9;
const MIX_SECOND: u64 = 0x94D0_49BB_1331_11EB;

/// `text` with `ops` applied in order, and the ids the engine chose. The first op that cannot
/// apply is the error, and nothing of the batch is kept.
pub fn apply_edits(
    text: &str,
    ops: &[FlowEditOp],
) -> Result<(String, FlowEditResult), PremanError> {
    let mut text = text.to_owned();
    let mut result = FlowEditResult::default();
    let mut ids = Ids::new();
    for op in ops {
        text = apply(&text, op, &mut ids, &mut result)?;
    }
    Ok((text, result))
}

fn apply(
    text: &str,
    op: &FlowEditOp,
    ids: &mut Ids,
    result: &mut FlowEditResult,
) -> Result<String, PremanError> {
    match op {
        FlowEditOp::MoveNode { node, pos } => {
            require_node(text, node)?;
            require_finite(node, *pos)?;
            let pointer = [NODES[0], NODES[1], node.as_str(), "pos"];
            if spans::locate(text, &pointer).is_some() {
                replace_value(text, &pointer, &position(*pos))
            } else {
                insert_entry(text, &pointer[..3], "pos", &position(*pos))
            }
        }
        FlowEditOp::Connect {
            id,
            source,
            source_port,
            target,
            target_port,
        } => {
            require_node(text, source)?;
            require_node(text, target)?;
            if connections(text)?.iter().any(|(_, connection)| {
                connection["source"] == source.as_str()
                    && connection["sourcePort"] == source_port.as_str()
                    && connection["target"] == target.as_str()
                    && connection["targetPort"] == target_port.as_str()
            }) {
                return Err(PremanError::new(format!(
                    "{source} {source_port} is already connected to {target} {target_port}"
                )));
            }
            let id = chosen(id.as_deref(), ids, text, &CONNECTIONS)?;
            let entry = json!({
                "source": source,
                "sourcePort": source_port,
                "target": target,
                "targetPort": target_port,
            });
            let next = insert_entry(text, &CONNECTIONS, &id, &entry)?;
            result.created.push(id);
            Ok(next)
        }
        FlowEditOp::Disconnect { connection } => remove_entry(text, &CONNECTIONS, connection),
        FlowEditOp::AddNode {
            id,
            type_id,
            pos,
            config,
        } => {
            let id = chosen(id.as_deref(), ids, text, &NODES)?;
            require_finite(&id, *pos)?;
            let entry = json!({
                "type": type_id,
                "pos": position(*pos),
                "config": config.clone().unwrap_or_else(|| json!({})),
                "ui": { "data": {}, "namedInputsExpanded": false },
            });
            let next = insert_entry(text, &NODES, &id, &entry)?;
            result.created.push(id);
            Ok(next)
        }
        FlowEditOp::DeleteNode { node } => {
            require_node(text, node)?;
            let mut next = text.to_owned();
            for (id, connection) in connections(text)? {
                if connection["source"] == node.as_str() || connection["target"] == node.as_str() {
                    next = remove_entry(&next, &CONNECTIONS, &id)?;
                }
            }
            remove_entry(&next, &NODES, node)
        }
        FlowEditOp::SetField { node, path, value } => {
            require_node(text, node)?;
            if path.is_empty() {
                return Err(PremanError::new(format!(
                    "a field edit on node {node} names no field"
                )));
            }
            let mut pointer = vec![NODES[0], NODES[1], node.as_str(), "config"];
            pointer.extend(path.iter().map(String::as_str));
            let (key, parent) = pointer.split_last().expect("the pointer is never empty");
            let present = spans::locate(text, &pointer).is_some();
            // A null clears the field: the page's "unset" and the undo of a set on a field that
            // was absent both mean the key goes, never a `"key": null` written into the file.
            match (present, value.is_null()) {
                (true, true) => remove_entry(text, parent, key),
                (false, true) => Ok(text.to_owned()),
                (true, false) => replace_value(text, &pointer, value),
                (false, false) => insert_nested(text, &pointer, value, NODES.len() + 1),
            }
        }
        FlowEditOp::SetConfiguration {
            id,
            definition,
            value,
        } => {
            let defined = [DEFINITIONS[0], DEFINITIONS[1], DEFINITIONS[2], id.as_str()];
            let kept = [LOCKBOX, id.as_str()];
            if definition.is_null() {
                let mut next = text.to_owned();
                for pointer in [&defined[..], &kept[..]] {
                    if spans::locate(&next, pointer).is_some() {
                        let (key, parent) = pointer.split_last().expect("never empty");
                        next = remove_entry(&next, parent, key)?;
                    }
                }
                return Ok(next);
            }
            let def = definition.get("def").cloned().unwrap_or_else(|| json!({}));
            let next = put(text, &defined, definition)?;
            put(&next, &kept, &json!({ "def": def, "value": value }))
        }
    }
}

/// `text` with `value` at `pointer`: replaced where it is, else inserted.
fn put(text: &str, pointer: &[&str], value: &Value) -> Result<String, PremanError> {
    if spans::locate(text, pointer).is_some() {
        replace_value(text, pointer, value)
    } else {
        insert_nested(text, pointer, value, 0)
    }
}

/// `text` with `value` at `pointer`, every missing object below the first `floor` keys created
/// with it, so a field two levels under a config that has neither lands in one insert.
fn insert_nested(
    text: &str,
    pointer: &[&str],
    value: &Value,
    floor: usize,
) -> Result<String, PremanError> {
    let mut existing = pointer.len() - 1;
    while existing > floor && spans::locate(text, &pointer[..existing]).is_none() {
        existing -= 1;
    }
    let nested = pointer[existing + 1..]
        .iter()
        .rev()
        .fold(value.clone(), |inner, key| json!({ *key: inner }));
    insert_entry(text, &pointer[..existing], pointer[existing], &nested)
}

/// A position the file can hold: JSON has no NaN or infinity, and serde would write `null`.
fn require_finite(node: &str, pos: Position) -> Result<(), PremanError> {
    if pos.x.is_finite() && pos.y.is_finite() {
        Ok(())
    } else {
        Err(PremanError::new(format!(
            "node {node} cannot move to ({}, {}): a position is a finite number",
            pos.x, pos.y
        )))
    }
}

fn position(pos: Position) -> Value {
    json!({ "x": coordinate(pos.x), "y": coordinate(pos.y) })
}

/// A whole coordinate is written as an integer, the way Postman writes one.
fn coordinate(value: f64) -> Value {
    #[allow(clippy::cast_possible_truncation)]
    let whole = value as i64;
    #[allow(clippy::cast_precision_loss)]
    if value.fract() == 0.0 && whole as f64 == value {
        return json!(whole);
    }
    json!(value)
}

fn require_node(text: &str, node: &str) -> Result<(), PremanError> {
    if spans::locate(text, &[NODES[0], NODES[1], node]).is_some() {
        Ok(())
    } else {
        Err(PremanError::new(format!("the flow has no node {node}")))
    }
}

/// Every connection as `(id, value)`, in file order. One that does not parse is an error: a
/// delete that skipped it would leave it pointing at a node that is gone.
fn connections(text: &str) -> Result<Vec<(String, Value)>, PremanError> {
    spans::members(text, &CONNECTIONS)
        .into_iter()
        .map(|member| {
            serde_json::from_str(&text[member.value.clone()])
                .map(|value| (member.key.clone(), value))
                .map_err(|error| {
                    PremanError::new(format!(
                        "the flow's connection {} cannot be read: {error}",
                        member.key
                    ))
                })
        })
        .collect()
}

/// The id an add uses: the one asked for, or a fresh one no entry of the map has.
fn chosen(
    asked: Option<&str>,
    ids: &mut Ids,
    text: &str,
    map: &[&str],
) -> Result<String, PremanError> {
    if let Some(id) = asked {
        return Ok(id.to_owned());
    }
    let taken: HashSet<String> = spans::members(text, map)
        .into_iter()
        .map(|member| member.key)
        .collect();
    loop {
        let id = ids.next();
        if !taken.contains(&id) {
            return Ok(id);
        }
    }
}

/// Fresh ids: a counter mixed into the clock, so two adds in one batch never collide.
struct Ids {
    seed: u64,
}

impl Ids {
    fn new() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        #[allow(clippy::cast_possible_truncation)]
        Self { seed: nanos as u64 }
    }

    fn next(&mut self) -> String {
        // SplitMix64: cheap, and enough spread that consecutive ids look unrelated.
        self.seed = self.seed.wrapping_add(MIX_GAMMA);
        let mut mixed = self.seed;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(MIX_FIRST);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(MIX_SECOND);
        mixed ^= mixed >> 31;
        let base = ID_ALPHABET.len() as u64;
        let mut id = String::with_capacity(ID_LENGTH);
        for _ in 0..ID_LENGTH {
            let digit = usize::try_from(mixed % base).unwrap_or(0);
            id.push(char::from(ID_ALPHABET[digit]));
            mixed /= base;
        }
        id
    }
}
