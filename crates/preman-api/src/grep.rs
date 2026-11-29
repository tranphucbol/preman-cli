//! `api/grep.ts`: every place a query appears in the requests and group definitions of a
//! catalog, located by field path and line. Offsets and previews count UTF-16 units, as the
//! window's editor does.

use std::collections::HashSet;

use core_workspace_rs::port::paths::{definition_path_for, node_id_for};
use core_workspace_rs::port::text::{read_utf8, trim};
use core_yaml_rs::parse::{Kind, Mode, Node, parse_document};
use serde::Serialize;

use crate::catalog::{Catalog, CatalogNode, NodeKind};

pub const GREP_MATCH_LIMIT: usize = 200;
const PREVIEW_LIMIT: usize = 160;
const PREVIEW_LEAD: usize = 24;
const FIELD_SEPARATOR: &str = ".";
const SKIPPED_FIELDS: [&str; 1] = ["methodDescriptor"];

/// A field path step, written as the TypeScript's `(string | number)[]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum FieldStep {
    Key(String),
    Index(usize),
}

impl FieldStep {
    fn text(&self) -> String {
        match self {
            FieldStep::Key(k) => k.clone(),
            FieldStep::Index(i) => i.to_string(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Where {
    Key,
    Value,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GrepMatch {
    pub node_id: String,
    pub file: String,
    pub field_path: Vec<FieldStep>,
    #[serde(rename = "where")]
    pub place: Where,
    pub line: usize,
    pub preview: String,
    pub offset: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct GrepResult {
    pub matches: Vec<GrepMatch>,
    pub truncated: bool,
    pub warnings: Vec<String>,
}

struct Hit {
    path: Vec<FieldStep>,
    place: Where,
    /// UTF-16 offset into the file.
    start: usize,
}

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// Every place `needle` appears in one scalar's source, as `String#toLowerCase` lowers it.
fn hits_in_scalar(
    text: &str,
    needle: &str,
    node: &Node,
    path: &[FieldStep],
    place: Where,
    out: &mut Vec<Hit>,
) {
    if node.start >= node.end {
        return;
    }
    let base = utf16_len(&text[..node.start]);
    let source = text[node.start..node.end].to_lowercase();
    let mut from = 0;
    while let Some(at) = source[from..].find(needle) {
        let at = from + at;
        out.push(Hit {
            path: path.to_vec(),
            place,
            start: base + utf16_len(&source[..at]),
        });
        from = at + needle.len();
    }
}

fn walk(text: &str, needle: &str, node: &Node, path: &mut Vec<FieldStep>, out: &mut Vec<Hit>) {
    match &node.kind {
        Kind::Map { pairs, .. } => {
            for (key, value) in pairs {
                if !matches!(key.kind, Kind::Scalar { .. }) {
                    continue;
                }
                let name = key.value.js_string().unwrap_or_default();
                if SKIPPED_FIELDS.contains(&name.as_str()) {
                    continue;
                }
                path.push(FieldStep::Key(name));
                hits_in_scalar(text, needle, key, path, Where::Key, out);
                walk(text, needle, value, path, out);
                path.pop();
            }
        }
        Kind::Seq { items, .. } => {
            for (index, item) in items.iter().enumerate() {
                path.push(FieldStep::Index(index));
                walk(text, needle, item, path, out);
                path.pop();
            }
        }
        Kind::Scalar { .. } => hits_in_scalar(text, needle, node, path, Where::Value, out),
        Kind::Alias => {}
    }
}

/// The text as UTF-16 with where each line starts, as `LineCounter` keeps it.
struct Lines {
    units: Vec<u16>,
    starts: Vec<usize>,
}

impl Lines {
    fn new(text: &str) -> Lines {
        let units: Vec<u16> = text.encode_utf16().collect();
        let mut starts = vec![0];
        starts.extend(
            units
                .iter()
                .enumerate()
                .filter(|(_, u)| **u == u16::from(b'\n'))
                .map(|(i, _)| i + 1),
        );
        Lines { units, starts }
    }

    /// The 1-based line, the line's text without its newline, and the hit's column in it.
    fn locate(&self, at: usize) -> (usize, String, usize) {
        let line = self.starts.partition_point(|s| *s <= at).max(1);
        let start = self.starts[line - 1];
        let end = self.starts.get(line).copied().unwrap_or(self.units.len());
        let mut body = &self.units[start..end];
        if body.last() == Some(&u16::from(b'\n')) {
            body = &body[..body.len() - 1];
            if body.last() == Some(&u16::from(b'\r')) {
                body = &body[..body.len() - 1];
            }
        }
        let col = at - start;
        let from = col.saturating_sub(PREVIEW_LEAD);
        let window = &body[from.min(body.len())..(from + PREVIEW_LIMIT).min(body.len())];
        (line, String::from_utf16_lossy(window), col - from)
    }
}

fn search_file(
    root: &str,
    node: &CatalogNode,
    needle: &str,
    limit: usize,
    result: &mut GrepResult,
) {
    let file = if node.kind == NodeKind::Request {
        node.file.clone()
    } else {
        definition_path_for(&node.file)
    };
    // A group without a definition file is normal, and a file just deleted is a race with the
    // watcher: neither is worth a warning.
    let Ok(text) = read_utf8(&file) else {
        return;
    };
    let document = match parse_document(&text, Mode::Strict) {
        Ok(document) => document,
        Err(message) => {
            let id = node_id_for(root, &file);
            result
                .warnings
                .push(format!("cannot search {id}: {message}"));
            return;
        }
    };
    let mut hits = Vec::new();
    if let Some(root_node) = &document.root {
        walk(&text, needle, root_node, &mut Vec::new(), &mut hits);
    }
    let lines = Lines::new(&text);
    let mut seen = HashSet::new();
    for hit in hits {
        if result.matches.len() >= limit {
            return;
        }
        let (line, preview, offset) = lines.locate(hit.start);
        let path: Vec<String> = hit.path.iter().map(FieldStep::text).collect();
        let place = match hit.place {
            Where::Key => "key",
            Where::Value => "value",
        };
        if !seen.insert(format!("{place}:{}:{line}", path.join(FIELD_SEPARATOR))) {
            continue;
        }
        result.matches.push(GrepMatch {
            node_id: node.id.clone(),
            file: file.clone(),
            field_path: hit.path,
            place: hit.place,
            line,
            preview,
            offset,
        });
    }
}

/// `grepWorkspace`: searches the files the catalog names, without walking the tree again.
pub fn grep_workspace(catalog: &Catalog, query: &str, limit: Option<usize>) -> GrepResult {
    let needle = trim(query).to_lowercase();
    let mut result = GrepResult::default();
    if needle.is_empty() {
        return result;
    }
    let limit = limit.unwrap_or(GREP_MATCH_LIMIT);
    for node in &catalog.nodes {
        if result.matches.len() >= limit {
            break;
        }
        search_file(&catalog.root, node, &needle, limit, &mut result);
    }
    result.truncated = result.matches.len() >= limit;
    result
}
