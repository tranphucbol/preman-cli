//! Port of `collections.ts`: the request tree in Postman run order, groups, and selectors.

use std::cmp::Ordering;
use std::sync::Arc;

use indexmap::IndexMap;
use preman_errors::PremanError;
use preman_yaml::Value;
use preman_yaml::parse::{Mode, parse};

use super::definitions::{GroupDefinition, GroupKind, read_group_definition};
use super::discover::Workspace;
use super::path;
use super::paths::{COLLECTIONS_DIR, REQUEST_SUFFIX, RESOURCES_DIR, node_id_for};
use super::request_file::{GRPC_KIND, HTTP_KIND, KAFKA_KIND, SQL_KIND};
use super::text::{io_message, locale_compare, read_utf8, trim, utf16_len};

const DEFAULT_HTTP_METHOD: &str = "GET";
/// What core makes of a declared but empty `auth.type`; see `renderAuth`.
const NO_AUTH_TYPE: &str = "noauth";

#[derive(Clone, Debug, PartialEq)]
pub struct RequestEntry {
    /// Absolute path of the `*.request.yaml` file.
    pub file_path: String,
    /// Posix path relative to the workspace root; the only field guaranteed unique.
    pub file: String,
    pub name: String,
    pub kind: String,
    pub order: Option<f64>,
    pub collection: String,
    pub folders: Vec<String>,
    /// Slash-joined `collection/folders.../name`.
    pub path: String,
    /// Collection first, then each folder outermost to innermost. Never empty.
    pub ancestors: Vec<Arc<GroupDefinition>>,
    /// The HTTP verb, or the last segment of a gRPC `methodPath`.
    pub label: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RequestHeader {
    pub name: String,
    pub kind: String,
    pub order: Option<f64>,
    pub label: Option<String>,
    /// See [`auth_type_of`].
    pub auth: Option<String>,
}

const KAFKA_MODE_FIELD: &str = "mode";
const KAFKA_PRODUCER: &str = "producer";
const KAFKA_CONSUMER: &str = "consumer";
/// What the tree, the tabs and history show for a Kafka request, where a method would stand.
pub const KAFKA_PRODUCE_LABEL: &str = "PRODUCE";
pub const KAFKA_CONSUME_LABEL: &str = "CONSUME";
/// What a SQL request shows where a request shows its verb (record 131).
pub const SQL_LABEL: &str = "SQL";

fn read_label(kind: &str, raw: &Value) -> Option<String> {
    if kind == HTTP_KIND {
        let method = raw
            .get("method")
            .and_then(Value::as_str)
            .filter(|m| !m.is_empty())
            .unwrap_or(DEFAULT_HTTP_METHOD);
        return Some(method.to_uppercase());
    }
    if kind == GRPC_KIND {
        let method_path = raw.get("methodPath").and_then(Value::as_str)?;
        return method_path.rsplit('.').next().map(str::to_string);
    }
    if kind == KAFKA_KIND {
        return match raw.get(KAFKA_MODE_FIELD).and_then(Value::as_str) {
            Some(KAFKA_PRODUCER) => Some(KAFKA_PRODUCE_LABEL.into()),
            Some(KAFKA_CONSUMER) => Some(KAFKA_CONSUME_LABEL.into()),
            _ => None,
        };
    }
    if kind == SQL_KIND {
        return Some(SQL_LABEL.into());
    }
    None
}

/// `authTypeOf`: the declared `auth.type` normalised, `noauth` for an empty one, `None` when no
/// block is declared.
pub fn auth_type_of(raw: Option<&Value>) -> Option<String> {
    match raw {
        Some(Value::Map(_) | Value::Other(_)) => {
            let declared = raw.and_then(|r| r.get("type")).and_then(Value::as_str);
            let kind = declared.map(|t| trim(t).to_lowercase()).unwrap_or_default();
            Some(if kind.is_empty() {
                NO_AUTH_TYPE.into()
            } else {
                kind
            })
        }
        _ => None,
    }
}

/// `basename(filePath).slice(0, -suffix.length)` in UTF-16 units.
fn fallback_name(file_path: &str) -> String {
    let base: Vec<u16> = path::basename(file_path).encode_utf16().collect();
    let keep = base.len().saturating_sub(utf16_len(REQUEST_SUFFIX));
    String::from_utf16_lossy(&base[..keep])
}

/// `readRequestHeader`: the five fields that place and label a request.
pub fn read_request_header(file_path: &str) -> Result<RequestHeader, PremanError> {
    let raw = read_utf8(file_path)
        .and_then(|text| parse(&text, Mode::Strict))
        .map_err(|message| PremanError::new(format!("failed to parse {file_path}: {message}")))?;
    let kind = raw
        .get("$kind")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    Ok(RequestHeader {
        name: raw
            .get("name")
            .and_then(Value::as_str)
            .filter(|n| !n.is_empty())
            .map_or_else(|| fallback_name(file_path), str::to_string),
        order: match raw.get("order") {
            Some(Value::Num(n)) => Some(*n),
            _ => None,
        },
        label: read_label(&kind, &raw),
        auth: auth_type_of(raw.get("auth")),
        kind,
    })
}

/// `compareOrderThenName`: `order` ascending with missing last, then name. A NaN difference
/// is returned as is, for the sort to treat as JS does.
pub fn compare_order_then_name(a: (Option<f64>, &str), b: (Option<f64>, &str)) -> f64 {
    let ao = a.0.unwrap_or(f64::INFINITY);
    let bo = b.0.unwrap_or(f64::INFINITY);
    if ao != bo {
        return ao - bo;
    }
    match locale_compare(a.1, b.1) {
        Ordering::Less => -1.0,
        Ordering::Equal => 0.0,
        Ordering::Greater => 1.0,
    }
}

enum Sibling {
    Request(Box<RequestEntry>),
    Group(Arc<GroupDefinition>, String),
}

impl Sibling {
    fn key(&self) -> (Option<f64>, &str) {
        match self {
            Sibling::Request(r) => (r.order, &r.name),
            Sibling::Group(d, _) => (d.order, &d.name),
        }
    }
}

/// `readdirSync(dir, { withFileTypes: true })`. libuv's scandir sorts the names with `strcmp`,
/// so the order is the bytes', not the file system's.
pub(crate) fn read_dir(dir: &str) -> Result<Vec<(String, std::fs::FileType)>, PremanError> {
    let entries =
        std::fs::read_dir(dir).map_err(|e| PremanError::new(io_message(&e, "scandir", dir)))?;
    let mut out = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| PremanError::new(io_message(&e, "scandir", dir)))?;
        let kind = entry
            .file_type()
            .map_err(|e| PremanError::new(io_message(&e, "scandir", dir)))?;
        out.push((entry.file_name().to_string_lossy().into_owned(), kind));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

fn emit(
    root: &str,
    mut siblings: Vec<Sibling>,
    ancestors: &[Arc<GroupDefinition>],
    out: &mut Vec<RequestEntry>,
) -> Result<(), PremanError> {
    crate::js::sort(&mut siblings, |a, b| {
        compare_order_then_name(a.key(), b.key())
    });
    for sibling in siblings {
        match sibling {
            Sibling::Request(request) => out.push(*request),
            Sibling::Group(definition, dir) => {
                let mut chain = ancestors.to_vec();
                chain.push(definition);
                walk(root, &dir, &chain, out)?;
            }
        }
    }
    Ok(())
}

fn walk(
    root: &str,
    dir: &str,
    ancestors: &[Arc<GroupDefinition>],
    out: &mut Vec<RequestEntry>,
) -> Result<(), PremanError> {
    let parent = &ancestors[ancestors.len() - 1];
    let mut siblings = Vec::new();
    for (name, kind) in read_dir(dir)? {
        if name == RESOURCES_DIR || name.starts_with('.') {
            continue;
        }
        let full = path::join(&[dir, &name]);
        if kind.is_dir() {
            // Depth decides `kind`, not `$kind`: real workspaces write `$kind: collection` on
            // folders too.
            let definition = read_group_definition(&full, Some(&parent.path), GroupKind::Folder)?;
            siblings.push(Sibling::Group(Arc::new(definition), full));
            continue;
        }
        if !kind.is_file() || !name.ends_with(REQUEST_SUFFIX) {
            continue;
        }
        let header = read_request_header(&full)?;
        siblings.push(Sibling::Request(Box::new(RequestEntry {
            file: node_id_for(root, &full),
            collection: ancestors[0].name.clone(),
            folders: ancestors[1..].iter().map(|f| f.name.clone()).collect(),
            path: format!("{}/{}", parent.path, header.name),
            ancestors: ancestors.to_vec(),
            file_path: full,
            name: header.name,
            kind: header.kind,
            order: header.order,
            label: header.label,
        })));
    }
    emit(root, siblings, ancestors, out)
}

/// `listRequests`: every request in Postman run order, a tree walk in which requests and
/// folders interleave by `order` at every level.
pub fn list_requests(ws: &Workspace) -> Result<Vec<RequestEntry>, PremanError> {
    let collections_dir = path::join(&[&ws.postman_dir, COLLECTIONS_DIR]);
    if !super::text::exists(&collections_dir) {
        return Ok(Vec::new());
    }
    let mut collections = Vec::new();
    for (name, kind) in read_dir(&collections_dir)? {
        if !kind.is_dir() || name.starts_with('.') {
            continue;
        }
        let dir = path::join(&[&collections_dir, &name]);
        let definition = read_group_definition(&dir, None, GroupKind::Collection)?;
        collections.push(Sibling::Group(Arc::new(definition), dir));
    }
    let mut out = Vec::new();
    emit(&ws.root, collections, &[], &mut out)?;
    Ok(out)
}

/// The entry a request at `file_path` would have, read from `raw` rather than the file: a draft
/// the app keeps outside the workspace runs as if it were saved there, under the scripts, auth
/// and variables of the collection and folders above it. The file need not exist; the folders do.
pub fn entry_at(ws: &Workspace, file_path: &str, raw: &Value) -> Result<RequestEntry, PremanError> {
    let collections_dir = path::join(&[&ws.postman_dir, COLLECTIONS_DIR]);
    let rel = path::relative(&collections_dir, &path::dirname(file_path));
    if !path::inside(&rel) {
        return Err(
            PremanError::new(format!("{file_path} is not inside a collection"))
                .with_details([format!("a request lives under {collections_dir}")]),
        );
    }
    let mut ancestors: Vec<Arc<GroupDefinition>> = Vec::new();
    let mut dir = collections_dir;
    for step in rel.split('/') {
        dir = path::join(&[&dir, step]);
        let definition = match ancestors.last() {
            None => read_group_definition(&dir, None, GroupKind::Collection)?,
            Some(parent) => read_group_definition(&dir, Some(&parent.path), GroupKind::Folder)?,
        };
        ancestors.push(Arc::new(definition));
    }
    let kind = raw
        .get("$kind")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    let name = raw
        .get("name")
        .and_then(Value::as_str)
        .filter(|n| !n.is_empty())
        .map_or_else(|| fallback_name(file_path), str::to_string);
    let parent = &ancestors[ancestors.len() - 1];
    Ok(RequestEntry {
        file: node_id_for(&ws.root, file_path),
        file_path: file_path.to_string(),
        collection: ancestors[0].name.clone(),
        folders: ancestors[1..].iter().map(|f| f.name.clone()).collect(),
        path: format!("{}/{name}", parent.path),
        order: match raw.get("order") {
            Some(Value::Num(n)) => Some(*n),
            _ => None,
        },
        label: read_label(&kind, raw),
        ancestors,
        name,
        kind,
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct RequestGroup {
    pub path: String,
    pub name: String,
    pub kind: GroupKind,
    pub definition: Arc<GroupDefinition>,
    /// Every request beneath the group, nested folders included, in run order.
    pub requests: Vec<RequestEntry>,
}

/// `listGroups`: every collection and folder holding a request, by path.
pub fn list_groups(requests: &[RequestEntry]) -> Vec<RequestGroup> {
    let mut by_path: IndexMap<String, RequestGroup> = IndexMap::new();
    for request in requests {
        for ancestor in &request.ancestors {
            by_path
                .entry(ancestor.path.clone())
                .or_insert_with(|| RequestGroup {
                    path: ancestor.path.clone(),
                    name: ancestor.name.clone(),
                    kind: ancestor.kind,
                    definition: Arc::clone(ancestor),
                    requests: Vec::new(),
                })
                .requests
                .push(request.clone());
        }
    }
    let mut groups: Vec<RequestGroup> = by_path.into_values().collect();
    groups.sort_by(|a, b| locale_compare(&a.path, &b.path));
    groups
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResolveResult {
    pub matched: Option<RequestEntry>,
    /// Populated when the selector was ambiguous, or with the one match.
    pub candidates: Vec<RequestEntry>,
}

/// The first tier with any hit: one hit is the match, more are the candidates.
fn first_tier<T: Clone>(tiers: impl IntoIterator<Item = Vec<T>>) -> (Option<T>, Vec<T>) {
    for hits in tiers {
        match hits.len() {
            0 => continue,
            1 => return (hits.first().cloned(), hits),
            _ => return (None, hits),
        }
    }
    (None, Vec::new())
}

fn filtered<T: Clone>(items: &[T], keep: impl Fn(&T) -> bool) -> Vec<T> {
    items.iter().filter(|i| keep(i)).cloned().collect()
}

/// `resolveRequest`: exact path, exact name, path suffix, then substring, case-insensitive.
pub fn resolve_request(requests: &[RequestEntry], selector: &str) -> ResolveResult {
    let needle = trim(selector).to_lowercase();
    if needle.is_empty() {
        return ResolveResult {
            matched: None,
            candidates: Vec::new(),
        };
    }
    let suffix = format!("/{needle}");
    let tiers: [&dyn Fn(&RequestEntry) -> bool; 4] = [
        &|r| r.path.to_lowercase() == needle,
        &|r| r.name.to_lowercase() == needle,
        &|r| r.path.to_lowercase().ends_with(&suffix),
        &|r| r.path.to_lowercase().contains(&needle),
    ];
    let (matched, candidates) = first_tier(tiers.iter().map(|t| filtered(requests, t)));
    ResolveResult {
        matched,
        candidates,
    }
}

/// What a selector resolved to: one request, or a whole collection or folder.
#[derive(Clone, Debug, PartialEq)]
pub enum RunTarget {
    Request(RequestEntry),
    Group(RequestGroup),
}

pub fn target_path(target: &RunTarget) -> &str {
    match target {
        RunTarget::Request(entry) => &entry.path,
        RunTarget::Group(group) => &group.path,
    }
}

/// `targetLabel`: the human label of pickers and ambiguity errors.
pub fn target_label(target: &RunTarget) -> String {
    match target {
        RunTarget::Request(entry) if entry.kind == GRPC_KIND => entry.path.clone(),
        RunTarget::Request(entry) => format!("{} ({})", entry.path, entry.kind),
        RunTarget::Group(group) => {
            let count = group.requests.len();
            let noun = if count == 1 { "request" } else { "requests" };
            format!("{} ({}, {count} {noun})", group.path, group.kind.name())
        }
    }
}

/// `targetLabels`: labels every one of which is distinct; a request whose label repeats
/// carries its file.
pub fn target_labels(targets: &[RunTarget]) -> Vec<String> {
    let labels: Vec<String> = targets.iter().map(target_label).collect();
    let mut counts: IndexMap<&str, usize> = IndexMap::new();
    for label in &labels {
        *counts.entry(label).or_default() += 1;
    }
    labels
        .iter()
        .zip(targets)
        .map(|(label, target)| match target {
            RunTarget::Request(entry) if counts.get(label.as_str()) != Some(&1) => {
                format!("{label}  {}", entry.file)
            }
            _ => label.clone(),
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct SelectorResolution {
    pub target: Option<RunTarget>,
    pub candidates: Vec<RunTarget>,
}

fn names_file(entry: &RequestEntry, needle: &str) -> bool {
    let file = entry.file_path.replace('\\', "/").to_lowercase();
    file == needle || file.ends_with(&format!("/{needle}"))
}

/// `resolveSelector`: request file, exact request path, exact group path, exact request name,
/// exact group name, request path suffix, group path suffix, then request substring.
pub fn resolve_selector(requests: &[RequestEntry], selector: &str) -> SelectorResolution {
    let needle = trim(selector).to_lowercase();
    if needle.is_empty() {
        return SelectorResolution {
            target: None,
            candidates: Vec::new(),
        };
    }
    let groups = list_groups(requests);
    let file = needle.replace('\\', "/");
    let suffix = format!("/{needle}");
    let as_requests = |keep: &dyn Fn(&RequestEntry) -> bool| -> Vec<RunTarget> {
        requests
            .iter()
            .filter(|r| keep(r))
            .cloned()
            .map(RunTarget::Request)
            .collect()
    };
    let as_groups = |keep: &dyn Fn(&RequestGroup) -> bool| -> Vec<RunTarget> {
        groups
            .iter()
            .filter(|g| keep(g))
            .cloned()
            .map(RunTarget::Group)
            .collect()
    };
    let tiers: [&dyn Fn() -> Vec<RunTarget>; 8] = [
        &|| {
            if file.ends_with(REQUEST_SUFFIX) {
                as_requests(&|r| names_file(r, &file))
            } else {
                Vec::new()
            }
        },
        &|| as_requests(&|r| r.path.to_lowercase() == needle),
        &|| as_groups(&|g| g.path.to_lowercase() == needle),
        &|| as_requests(&|r| r.name.to_lowercase() == needle),
        &|| as_groups(&|g| g.name.to_lowercase() == needle),
        &|| as_requests(&|r| r.path.to_lowercase().ends_with(&suffix)),
        &|| as_groups(&|g| g.path.to_lowercase().ends_with(&suffix)),
        &|| as_requests(&|r| r.path.to_lowercase().contains(&needle)),
    ];
    let (target, candidates) = first_tier(tiers.iter().map(|tier| tier()));
    SelectorResolution { target, candidates }
}
