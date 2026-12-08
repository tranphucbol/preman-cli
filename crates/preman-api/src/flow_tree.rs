//! Flows' folders (decision 116): plain directories under `postman/flows`, the way Postman's
//! Local View keeps them, with no file of their own. A flow or a folder renamed or moved keeps
//! what points at it by path: its setting in `.postman/preman.yaml`, its key in
//! `.postman/resources.yaml`, its entry in `postman/flows/flow-resources.json` and every module
//! `flowId` naming it. Each of those files changes only where it names the path (record 069).

use preman_errors::PremanError;
use preman_workspace::atomic::write_file_atomic;
use preman_workspace::path;
use preman_workspace::paths::{
    DOT_POSTMAN_DIR, FLOW_SUFFIX, RESOURCES_FILE, flows_dir_for, group_path_for, is_flow_file,
    is_flow_folder, node_id_for, sanitise_segment,
};
use preman_workspace::text::exists;
use preman_yaml::Value;
use preman_yaml::edit_in::{Step, rename_key_in};
use preman_yaml::parse::{Mode, parse};

use crate::flow_settings::move_flow_settings;
use crate::fs::{io_error, is_dir, read_dir, usage};

/// Where Postman's Local View lists each flow's cloud id and the requests it uses.
pub const FLOW_RESOURCES_FILE: &str = "flow-resources.json";
const FLOW_ID_KEY: &str = "flowId";
const CLASH_HINT: &str = "pick another name, or move or rename that one first";
const NOT_A_FOLDER_HINT: &str = "flows move between postman/flows and its folders";

/// A flow or a folder of flows after it was renamed or moved: where it is now, and every flow
/// and folder whose path changed, as (from, to) absolute paths, the folder itself first.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Placed {
    pub path: String,
    pub moved: Vec<(String, String)>,
}

/// Makes the folder `name` in `parent`, which is `postman/flows` or one of its folders, and
/// answers its path. A name taken already gets the ` (2)` a new folder of requests gets.
pub fn create_flow_folder(root: &str, parent: &str, name: &str) -> Result<String, PremanError> {
    require_flows_place(root, parent)?;
    std::fs::create_dir_all(parent).map_err(|e| io_error(&e, "mkdir", parent))?;
    let dir = group_path_for(parent, name)?;
    std::fs::create_dir(&dir).map_err(|e| io_error(&e, "mkdir", &dir))?;
    Ok(dir)
}

/// Renames the flow or folder at `target` in its own folder. A flow takes `name` into its file
/// too. A name another flow or folder there has is refused, never suffixed: a rename that
/// answered with another name than the one asked would be a guess.
pub fn rename_flow_node(root: &str, target: &str, name: &str) -> Result<Placed, PremanError> {
    let placed = if is_flow_file(root, target) {
        let next = crate::flow_file::rename_flow_file(root, target, name)?;
        moved_alone(target, next)
    } else {
        let clean = sanitise_segment(name)?;
        let next = path::join(&[&path::dirname(target), &clean]);
        place(root, target, &next)?
    };
    follow(root, &placed.moved)?;
    Ok(placed)
}

/// Moves the flow or folder at `target` into `into`, `postman/flows` or one of its folders.
pub fn move_flow_node(root: &str, target: &str, into: &str) -> Result<Placed, PremanError> {
    require_flows_place(root, into)?;
    let id = node_id_for(root, target);
    if into == target || into.starts_with(&format!("{target}{}", std::path::MAIN_SEPARATOR)) {
        return Err(usage(
            format!("cannot move {id} into itself or a folder inside it"),
            ["pick a folder outside it"],
        ));
    }
    if path::dirname(target) == into {
        return Ok(Placed {
            path: target.to_owned(),
            moved: Vec::new(),
        });
    }
    let next = path::join(&[into, &path::basename(target)]);
    let placed = place(root, target, &next)?;
    follow(root, &placed.moved)?;
    Ok(placed)
}

/// `postman/flows` or one of its folders, or the error that says what flows move between.
pub fn require_flows_place(root: &str, dir: &str) -> Result<(), PremanError> {
    if dir == flows_dir_for(root) || (is_flow_folder(root, dir) && is_dir(dir)) {
        return Ok(());
    }
    Err(usage(
        format!("\"{}\" is not a folder of flows", node_id_for(root, dir)),
        [NOT_A_FOLDER_HINT],
    ))
}

/// Refuses `next` when another flow or folder is there; the same entry by another case is the
/// rename it asks for.
pub(crate) fn refuse_taken(root: &str, target: &str, next: &str) -> Result<(), PremanError> {
    if next == target || !exists(next) || same_entry(target, next) {
        return Ok(());
    }
    let base = path::basename(next);
    let (what, name) = match base.strip_suffix(FLOW_SUFFIX) {
        Some(stem) if !is_dir(next) => ("flow", stem.to_owned()),
        _ => ("folder", base.clone()),
    };
    Err(usage(
        format!(
            "there is already a {what} named \"{name}\" in {}",
            node_id_for(root, &path::dirname(next))
        ),
        [CLASH_HINT],
    ))
}

#[cfg(unix)]
fn same_entry(a: &str, b: &str) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
        _ => false,
    }
}

#[cfg(not(unix))]
fn same_entry(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

fn moved_alone(target: &str, next: String) -> Placed {
    let moved = if next == target {
        Vec::new()
    } else {
        vec![(target.to_owned(), next.clone())]
    };
    Placed { path: next, moved }
}

/// Moves `target` to `next`, refusing a taken name, and lists what moved with it.
fn place(root: &str, target: &str, next: &str) -> Result<Placed, PremanError> {
    if next == target {
        return Ok(moved_alone(target, next.to_owned()));
    }
    refuse_taken(root, target, next)?;
    let mut moved = vec![(target.to_owned(), next.to_owned())];
    if is_dir(target) {
        for inside in inside(target)? {
            let rest = &inside[target.len()..];
            moved.push((inside.clone(), format!("{next}{rest}")));
        }
    }
    std::fs::rename(target, next).map_err(|e| io_error(&e, "rename", target))?;
    Ok(Placed {
        path: next.to_owned(),
        moved,
    })
}

/// Every flow and folder inside `dir`, at any depth, hidden ones left out.
fn inside(dir: &str) -> Result<Vec<String>, PremanError> {
    let mut out = Vec::new();
    for (name, kind) in read_dir(dir)? {
        if name.starts_with('.') {
            continue;
        }
        let at = path::join(&[dir, &name]);
        if kind.is_dir() {
            out.push(at.clone());
            out.extend(inside(&at)?);
        } else if name.ends_with(FLOW_SUFFIX) {
            out.push(at);
        }
    }
    Ok(out)
}

/// Every flow file in the workspace, at any depth.
fn every_flow(root: &str) -> Result<Vec<String>, PremanError> {
    let dir = flows_dir_for(root);
    if !is_dir(&dir) {
        return Ok(Vec::new());
    }
    Ok(inside(&dir)?
        .into_iter()
        .filter(|file| file.ends_with(FLOW_SUFFIX) && !is_dir(file))
        .collect())
}

/// What points at the moved flows by path, moved along with them.
fn follow(root: &str, moved: &[(String, String)]) -> Result<(), PremanError> {
    let flows: Vec<(String, String)> = moved
        .iter()
        .filter(|(from, _)| from.ends_with(FLOW_SUFFIX))
        .cloned()
        .collect();
    if flows.is_empty() {
        return Ok(());
    }
    let ids: Vec<(String, String)> = flows
        .iter()
        .map(|(from, to)| (node_id_for(root, from), node_id_for(root, to)))
        .collect();
    move_flow_settings(root, &ids)?;
    follow_cloud_keys(root, &flows)?;
    follow_flow_resources(root, &flows)?;
    follow_modules(root, moved)
}

/// `.postman/resources.yaml` names each flow by its path from `.postman`.
fn follow_cloud_keys(root: &str, flows: &[(String, String)]) -> Result<(), PremanError> {
    let dot = path::join(&[root, DOT_POSTMAN_DIR]);
    let file = path::join(&[&dot, RESOURCES_FILE]);
    if !exists(&file) {
        return Ok(());
    }
    let mut text = read(&file)?;
    let original = text.clone();
    for (from, to) in flows {
        let tree = parse(&text, Mode::Lenient).map_err(PremanError::new)?;
        let key = path::relative(&dot, from);
        if let Some(steps) = key_path(&tree, &key) {
            text = rename_key_in(&text, &steps, &path::relative(&dot, to))
                .map_err(PremanError::new)?;
        }
    }
    write_if_changed(&file, &original, &text)
}

/// The steps to the first map key that reads `key`, at any depth.
fn key_path(value: &Value, key: &str) -> Option<Vec<Step>> {
    match value {
        Value::Map(map) => map.iter().find_map(|(name, inner)| {
            if name == key {
                return Some(vec![Step::Key(name.clone())]);
            }
            let mut steps = key_path(inner, key)?;
            steps.insert(0, Step::Key(name.clone()));
            Some(steps)
        }),
        Value::Seq(items) => items.iter().enumerate().find_map(|(at, inner)| {
            let mut steps = key_path(inner, key)?;
            steps.insert(0, Step::Index(at));
            Some(steps)
        }),
        _ => None,
    }
}

/// `postman/flows/flow-resources.json` names each flow by its path, absolute or from the root.
/// A path another machine wrote reads no file here and stays as it is.
fn follow_flow_resources(root: &str, flows: &[(String, String)]) -> Result<(), PremanError> {
    let file = path::join(&[&flows_dir_for(root), FLOW_RESOURCES_FILE]);
    if !exists(&file) {
        return Ok(());
    }
    let original = read(&file)?;
    let text = replace_strings(&original, |_, literal| {
        flows.iter().find_map(|(from, to)| {
            if literal == from {
                Some(to.clone())
            } else if literal == node_id_for(root, from) {
                Some(node_id_for(root, to))
            } else {
                None
            }
        })
    });
    write_if_changed(&file, &original, &text)
}

/// A module's `flowId` is the flow it runs, absolute or from the module's own flow. Each is
/// read where its flow was before the move and written in the same form where it is now.
fn follow_modules(root: &str, moved: &[(String, String)]) -> Result<(), PremanError> {
    let was = |now: &str| {
        moved
            .iter()
            .find(|(_, to)| to == now)
            .map_or_else(|| now.to_owned(), |(from, _)| from.clone())
    };
    let now = |before: &str| {
        moved
            .iter()
            .find(|(from, _)| from == before)
            .map(|(_, to)| to.clone())
    };
    for file in every_flow(root)? {
        let original = read(&file)?;
        let old_dir = path::dirname(&was(&file));
        let new_dir = path::dirname(&file);
        let text = replace_strings(&original, |key, literal| {
            if key != Some(FLOW_ID_KEY) {
                return None;
            }
            let absolute = path::is_absolute(literal);
            let pointed = path::resolve(&[&old_dir, literal]);
            let target = now(&pointed).unwrap_or(pointed);
            let written = if absolute {
                target
            } else {
                path::relative(&new_dir, &target)
            };
            (written != literal).then_some(written)
        });
        write_if_changed(&file, &original, &text)?;
    }
    Ok(())
}

/// `text` with each JSON string value `replace` answers for swapped, every other byte as it was.
/// `replace` sees the key the string is the value of, when it is one.
fn replace_strings(text: &str, replace: impl Fn(Option<&str>, &str) -> Option<String>) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    let mut at = 0;
    let mut key: Option<String> = None;
    while at < bytes.len() {
        if bytes[at] != b'"' {
            if !bytes[at].is_ascii_whitespace() && bytes[at] != b':' {
                key = None;
            }
            at += 1;
            continue;
        }
        let end = string_end(bytes, at);
        let Ok(value) = serde_json::from_str::<String>(&text[at..end]) else {
            at = end;
            continue;
        };
        let mut after = end;
        while bytes.get(after).is_some_and(u8::is_ascii_whitespace) {
            after += 1;
        }
        if bytes.get(after) == Some(&b':') {
            key = Some(value);
            at = after + 1;
            continue;
        }
        if let Some(next) = replace(key.as_deref(), &value) {
            out.push_str(&text[copied..at]);
            out.push_str(&serde_json::to_string(&next).expect("a string always serializes"));
            copied = end;
        }
        key = None;
        at = end;
    }
    out.push_str(&text[copied..]);
    out
}

/// Where the JSON string starting at the quote at `at` ends, past its closing quote.
fn string_end(bytes: &[u8], at: usize) -> usize {
    let mut escaped = false;
    let mut end = at + 1;
    while let Some(&byte) = bytes.get(end) {
        end += 1;
        match byte {
            _ if escaped => escaped = false,
            b'\\' => escaped = true,
            b'"' => return end,
            _ => {}
        }
    }
    end
}

fn read(file: &str) -> Result<String, PremanError> {
    std::fs::read_to_string(file).map_err(|e| io_error(&e, "read", file))
}

fn write_if_changed(file: &str, original: &str, text: &str) -> Result<(), PremanError> {
    if text == original {
        return Ok(());
    }
    write_file_atomic(file, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_json_when_strings_are_replaced_then_only_those_values_change() {
        let text =
            "{\n\t\"flowId\": \"a.flow\",\n\t\"name\": \"a.flow\",\n\t\"list\": [\"a.flow\"]\n}";
        let flow_ids = replace_strings(text, |key, value| {
            (key == Some("flowId") && value == "a.flow").then(|| "b/a.flow".to_owned())
        });
        assert_eq!(flow_ids, text.replacen("\"a.flow\"", "\"b/a.flow\"", 1));
        let every = replace_strings(text, |_, value| (value == "a.flow").then(|| "x".to_owned()));
        assert_eq!(every, text.replace("\"a.flow\"", "\"x\""));
    }

    #[test]
    fn given_escaped_quotes_when_strings_are_read_then_they_end_where_json_says() {
        let text = r#"{"a": "say \"hi\"", "flowId": "../x.flow"}"#;
        let swapped = replace_strings(text, |key, value| {
            (key == Some("flowId")).then(|| format!("{value}!"))
        });
        assert_eq!(swapped, r#"{"a": "say \"hi\"", "flowId": "../x.flow!"}"#);
    }
}
