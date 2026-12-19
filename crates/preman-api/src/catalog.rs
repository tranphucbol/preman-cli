//! `api/catalog.ts`: the whole workspace in the flat, pre-ordered shape a virtualized sidebar
//! renders, and the partial re-read a watcher batch needs.

use std::collections::HashMap;

use preman_errors::PremanError;
use preman_workspace::collections::{
    RequestHeader, auth_type_of, compare_order_then_name, read_request_header,
};
use preman_workspace::definitions::{GroupDefinition, GroupKind, read_group_definition};
use preman_workspace::discover::{Workspace, require_workspace};
use preman_workspace::environments::list_environments;
use preman_workspace::js;
use preman_workspace::path;
use preman_workspace::paths::{
    COLLECTIONS_DIR, DEFINITION_FILE, ENVIRONMENTS_DIR, FLOW_SUFFIX, FLOWS_DIR, PERSONAL_ID_PREFIX,
    POSTMAN_DIR, REQUEST_SUFFIX, RESOURCES_DIR, RESOURCES_FILE, node_id_for,
};
use preman_workspace::request_file::{GRPC_KIND, HTTP_KIND, KAFKA_KIND, SQL_KIND};
use preman_workspace::resources::load_resources_file;
use preman_workspace::text::exists;
use serde::{Deserialize, Serialize, Serializer};

use crate::fs::read_dir;

/// `ORDER_ABSENT`: `Number.MAX_SAFE_INTEGER`, so an unordered node sorts last.
pub const ORDER_ABSENT: f64 = 9_007_199_254_740_991.0;
const FIRST_REVISION: u64 = 1;
const COLLECTION_DEPTH: u32 = 0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NodeKind {
    Collection,
    Folder,
    Request,
    /// A `postman/flows/*.flow` file, listed after the collections (decision 19 of plan 034).
    Flow,
    /// A plain directory under `postman/flows/`, holding flows and folders (decision 116).
    #[serde(rename = "flow-folder")]
    FlowFolder,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    Grpc,
    Http,
    Kafka,
    Sql,
    Unsupported,
}

impl Protocol {
    /// `PROTOCOL_BY_KIND[kind] ?? "unsupported"`.
    fn of(kind: &str) -> Protocol {
        match kind {
            GRPC_KIND => Protocol::Grpc,
            HTTP_KIND => Protocol::Http,
            KAFKA_KIND => Protocol::Kafka,
            SQL_KIND => Protocol::Sql,
            _ => Protocol::Unsupported,
        }
    }
}

/// One row of the tree (`CatalogNode`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogNode {
    pub id: String,
    pub kind: NodeKind,
    pub name: String,
    /// Absolute: the request file, or the group's directory.
    pub file: String,
    pub parent_id: Option<String>,
    pub depth: u32,
    #[serde(serialize_with = "js_number")]
    pub order: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<Protocol>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotEnvironment {
    pub id: String,
    pub name: String,
    pub file: String,
    pub keys: Vec<String>,
    pub personal: bool,
}

/// `Catalog`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Catalog {
    pub root: String,
    pub revision: u64,
    pub workspace_id: Option<String>,
    pub environments: Vec<SnapshotEnvironment>,
    pub specs: Vec<String>,
    pub nodes: Vec<CatalogNode>,
}

/// A number as `JSON.stringify` writes it: an integral one without a fraction.
pub(crate) fn js_number<S: Serializer>(n: &f64, s: S) -> Result<S::Ok, S::Error> {
    if n.is_finite() && n.fract() == 0.0 && n.abs() <= ORDER_ABSENT {
        s.serialize_i64(*n as i64)
    } else if n.is_finite() {
        s.serialize_f64(*n)
    } else {
        s.serialize_none()
    }
}

fn order_of(declared: Option<f64>) -> f64 {
    declared.unwrap_or(ORDER_ABSENT)
}

fn request_node(
    root: &str,
    file: &str,
    header: &RequestHeader,
    parent_id: &str,
    depth: u32,
) -> CatalogNode {
    CatalogNode {
        id: node_id_for(root, file),
        kind: NodeKind::Request,
        name: header.name.clone(),
        file: file.to_string(),
        parent_id: Some(parent_id.to_string()),
        depth,
        order: order_of(header.order),
        protocol: Some(Protocol::of(&header.kind)),
        label: header.label.clone(),
        auth: header.auth.clone(),
    }
}

/// One directory as listed, entries in `readdir` order. Headers are read afterwards, all at
/// once, so a failure is kept here and raised while emitting: the first broken entry of a
/// directory is still the one `readChildren` would have thrown on.
struct Listing(Vec<Entry>);

/// A folder's definition, and its own listing (or why it could not be listed).
type ListedGroup = (GroupDefinition, Result<Listing, PremanError>);

enum Entry {
    Group(String, Box<Result<ListedGroup, PremanError>>),
    /// The request file and its index into the headers read in parallel.
    Request(String, usize),
}

fn list(dir: &str, parent_path: &str, files: &mut Vec<String>) -> Result<Listing, PremanError> {
    let mut entries = Vec::new();
    for (name, kind) in read_dir(dir)? {
        if name == RESOURCES_DIR || name.starts_with('.') {
            continue;
        }
        let full = path::join(&[dir, &name]);
        if kind.is_dir() {
            let group = read_group_definition(&full, Some(parent_path), GroupKind::Folder).map(
                |definition| {
                    let listing = list(&full, &definition.path, files);
                    (definition, listing)
                },
            );
            entries.push(Entry::Group(full, Box::new(group)));
        } else if kind.is_file() && name.ends_with(REQUEST_SUFFIX) {
            files.push(full.clone());
            entries.push(Entry::Request(full, files.len() - 1));
        }
    }
    Ok(Listing(entries))
}

/// Below this many requests a thread costs more than the reads it would share.
const PARALLEL_READ_MIN: usize = 64;
/// Opening small files stops scaling at about eight readers (5000 requests: 590 ms on one
/// thread, 200 ms on eight, 210 ms on sixteen).
const MAX_READERS: usize = 8;

type Header = Option<Result<RequestHeader, PremanError>>;

/// Every request header, in `files` order. `buildCatalog` reads them one by one; most of a big
/// catalog's time is opening files, which overlaps across threads.
fn read_headers(files: &[String]) -> Vec<Header> {
    let read = |part: &[String]| -> Vec<Header> {
        part.iter().map(|f| Some(read_request_header(f))).collect()
    };
    let readers = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(MAX_READERS);
    if readers < 2 || files.len() < PARALLEL_READ_MIN {
        return read(files);
    }
    std::thread::scope(|scope| {
        let parts: Vec<_> = files
            .chunks(files.len().div_ceil(readers))
            .map(|part| scope.spawn(move || read(part)))
            .collect();
        parts
            .into_iter()
            .flat_map(|part| part.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
            .collect()
    })
}

enum Child {
    Group(String, GroupDefinition, Result<Listing, PremanError>),
    Request(String, RequestHeader),
}

impl Child {
    fn key(&self) -> (Option<f64>, &str) {
        match self {
            Child::Group(_, d, _) => (d.order, &d.name),
            Child::Request(_, h) => (h.order, &h.name),
        }
    }
}

fn children(listing: Listing, headers: &mut [Header]) -> Result<Vec<Child>, PremanError> {
    let mut children = Vec::with_capacity(listing.0.len());
    for entry in listing.0 {
        children.push(match entry {
            Entry::Group(full, group) => {
                let (definition, listing) = (*group)?;
                Child::Group(full, definition, listing)
            }
            Entry::Request(full, index) => {
                let header = headers.get_mut(index).and_then(Option::take);
                let header = header.ok_or_else(|| PremanError::new(format!("{full} was not read")));
                Child::Request(full, header??)
            }
        });
    }
    js::sort(&mut children, |a, b| {
        compare_order_then_name(a.key(), b.key())
    });
    Ok(children)
}

struct Emit<'a> {
    root: &'a str,
    headers: Vec<Header>,
    out: Vec<CatalogNode>,
}

impl Emit<'_> {
    fn group(
        &mut self,
        dir: &str,
        definition: &GroupDefinition,
        listing: Result<Listing, PremanError>,
        kind: NodeKind,
        parent_id: Option<&str>,
        depth: u32,
    ) -> Result<(), PremanError> {
        let id = node_id_for(self.root, dir);
        self.out.push(CatalogNode {
            id: id.clone(),
            kind,
            name: definition.name.clone(),
            file: dir.to_string(),
            parent_id: parent_id.map(str::to_string),
            depth,
            order: order_of(definition.order),
            protocol: None,
            label: None,
            auth: auth_type_of(definition.auth.as_ref()),
        });
        for child in children(listing?, &mut self.headers)? {
            match child {
                Child::Group(full, folder, listing) => {
                    self.group(
                        &full,
                        &folder,
                        listing,
                        NodeKind::Folder,
                        Some(&id),
                        depth + 1,
                    )?;
                }
                Child::Request(full, header) => {
                    let node = request_node(self.root, &full, &header, &id, depth + 1);
                    self.out.push(node);
                }
            }
        }
        Ok(())
    }
}

/// A flow's row: its `name`, or its file's stem when the file has none or does not parse, so
/// a broken flow still opens and shows why.
fn flow_node(root: &str, file: &str, parent_id: Option<String>, depth: u32) -> CatalogNode {
    let stem = path::basename(file)
        .strip_suffix(FLOW_SUFFIX)
        .unwrap_or_default()
        .to_owned();
    let name = std::fs::read_to_string(file)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|doc| doc.get("name")?.as_str().map(str::to_owned))
        .filter(|name| !name.is_empty())
        .unwrap_or(stem);
    CatalogNode {
        id: node_id_for(root, file),
        kind: NodeKind::Flow,
        name,
        file: file.to_owned(),
        parent_id,
        depth,
        order: ORDER_ABSENT,
        protocol: None,
        label: None,
        auth: None,
    }
}

/// Every `*.flow` in `postman/flows` and its folders, a folder's row before what it holds:
/// folders first, then flows, each by file name. A rename inside a file moves no row, so a change
/// to one flow re-reads only its own (decision 116).
fn flow_nodes(ws: &Workspace) -> Result<Vec<CatalogNode>, PremanError> {
    let dir = path::join(&[&ws.postman_dir, FLOWS_DIR]);
    let mut out = Vec::new();
    if exists(&dir) {
        flow_folder(&ws.root, &dir, None, COLLECTION_DEPTH, &mut out)?;
    }
    Ok(out)
}

fn flow_folder(
    root: &str,
    dir: &str,
    parent_id: Option<&str>,
    depth: u32,
    out: &mut Vec<CatalogNode>,
) -> Result<(), PremanError> {
    let mut folders = Vec::new();
    let mut files = Vec::new();
    for (name, kind) in read_dir(dir)? {
        if name.starts_with('.') {
            continue;
        }
        if kind.is_dir() {
            folders.push(path::join(&[dir, &name]));
        } else if kind.is_file() && name.ends_with(FLOW_SUFFIX) {
            files.push(path::join(&[dir, &name]));
        }
    }
    folders.sort();
    files.sort();
    for folder in folders {
        let id = node_id_for(root, &folder);
        out.push(CatalogNode {
            id: id.clone(),
            kind: NodeKind::FlowFolder,
            name: path::basename(&folder),
            file: folder.clone(),
            parent_id: parent_id.map(str::to_owned),
            depth,
            order: ORDER_ABSENT,
            protocol: None,
            label: None,
            auth: None,
        });
        flow_folder(root, &folder, Some(&id), depth + 1, out)?;
    }
    for file in files {
        out.push(flow_node(root, &file, parent_id.map(str::to_owned), depth));
    }
    Ok(())
}

fn is_flow_file(id: &str) -> bool {
    id.strip_prefix(&format!("{POSTMAN_DIR}/{FLOWS_DIR}/"))
        .is_some_and(|rest| {
            rest.ends_with(FLOW_SUFFIX) && !rest.split('/').any(|s| s.starts_with('.'))
        })
}

fn build_nodes(ws: &Workspace) -> Result<Vec<CatalogNode>, PremanError> {
    let mut nodes = build_collection_nodes(ws)?;
    nodes.extend(flow_nodes(ws)?);
    Ok(nodes)
}

fn build_collection_nodes(ws: &Workspace) -> Result<Vec<CatalogNode>, PremanError> {
    let collections_dir = path::join(&[&ws.postman_dir, COLLECTIONS_DIR]);
    if !exists(&collections_dir) {
        return Ok(Vec::new());
    }
    let mut collections = Vec::new();
    for (name, kind) in read_dir(&collections_dir)? {
        if kind.is_dir() && !name.starts_with('.') {
            let dir = path::join(&[&collections_dir, &name]);
            let definition = read_group_definition(&dir, None, GroupKind::Collection)?;
            collections.push((dir, definition));
        }
    }
    js::sort(&mut collections, |a, b| {
        compare_order_then_name((a.1.order, &a.1.name), (b.1.order, &b.1.name))
    });
    let mut files = Vec::new();
    let listed: Vec<_> = collections
        .into_iter()
        .map(|(dir, definition)| {
            let listing = list(&dir, &definition.path, &mut files);
            (dir, definition, listing)
        })
        .collect();
    let mut emit = Emit {
        root: &ws.root,
        headers: read_headers(&files),
        out: Vec::with_capacity(files.len()),
    };
    for (dir, definition, listing) in listed {
        emit.group(
            &dir,
            &definition,
            listing,
            NodeKind::Collection,
            None,
            COLLECTION_DEPTH,
        )?;
    }
    Ok(emit.out)
}

struct Surroundings {
    workspace_id: Option<String>,
    environments: Vec<SnapshotEnvironment>,
    specs: Vec<String>,
}

fn read_surroundings(ws: &Workspace) -> Result<Surroundings, PremanError> {
    let resources = load_resources_file(ws)?;
    let environments = list_environments(ws)?
        .into_iter()
        .map(|e| SnapshotEnvironment {
            id: node_id_for(&ws.root, &e.file_path),
            keys: e.values.keys().cloned().collect(),
            name: e.name,
            file: e.file_path,
            personal: e.personal,
        })
        .collect();
    Ok(Surroundings {
        workspace_id: resources.workspace_id,
        environments,
        specs: resources.specs,
    })
}

/// `buildCatalog`: read a whole workspace into the flat shape a virtualized sidebar renders.
pub fn build_catalog(dir: &str) -> Result<Catalog, PremanError> {
    let ws = require_workspace(dir)?;
    let surroundings = read_surroundings(&ws)?;
    Ok(Catalog {
        nodes: build_nodes(&ws)?,
        root: ws.root,
        revision: FIRST_REVISION,
        workspace_id: surroundings.workspace_id,
        environments: surroundings.environments,
        specs: surroundings.specs,
    })
}

#[derive(Default)]
struct Invalidation {
    surroundings: bool,
    requests: Vec<String>,
    flows: Vec<String>,
    structure: bool,
}

fn classify(prev: &Catalog, changed: &[String]) -> Invalidation {
    let by_file: HashMap<&str, &CatalogNode> = prev
        .nodes
        .iter()
        .filter(|n| matches!(n.kind, NodeKind::Request | NodeKind::Flow))
        .map(|n| (n.file.as_str(), n))
        .collect();
    let mut out = Invalidation::default();
    for changed_path in changed {
        let id = node_id_for(&prev.root, changed_path);
        if id.starts_with("..") {
            out.structure = true;
        } else if id.starts_with(PERSONAL_ID_PREFIX)
            || id.split('/').any(|s| s == ENVIRONMENTS_DIR)
            || id.ends_with(RESOURCES_FILE)
        {
            out.surroundings = true;
        } else if is_flow_file(&id) {
            if by_file.contains_key(changed_path.as_str()) && exists(changed_path) {
                out.flows.push(changed_path.clone());
            } else {
                out.structure = true;
            }
        } else if id.ends_with(&format!("{RESOURCES_DIR}/{DEFINITION_FILE}"))
            || !id.ends_with(REQUEST_SUFFIX)
        {
            out.structure = true;
        } else if by_file.contains_key(changed_path.as_str()) && exists(changed_path) {
            out.requests.push(changed_path.clone());
        } else {
            out.structure = true;
        }
    }
    out
}

/// `refreshCatalog`: re-read only what `changed` invalidated, and bump `revision`.
pub fn refresh_catalog(prev: &Catalog, changed: &[String]) -> Result<Catalog, PremanError> {
    let mut invalidation = classify(prev, changed);
    let revision = prev.revision + 1;
    let mut rewritten: HashMap<String, CatalogNode> = HashMap::new();
    for file in &invalidation.requests {
        let Some(previous) = prev.nodes.iter().find(|n| &n.file == file) else {
            invalidation.structure = true;
            break;
        };
        let header = read_request_header(file)?;
        if header.name != previous.name || order_of(header.order) != previous.order {
            invalidation.structure = true;
            break;
        }
        let mut node = previous.clone();
        node.protocol = Some(Protocol::of(&header.kind));
        node.label = header.label;
        rewritten.insert(file.clone(), node);
    }
    for file in &invalidation.flows {
        let Some(previous) = prev.nodes.iter().find(|n| &n.file == file) else {
            invalidation.structure = true;
            break;
        };
        let parent_id = previous.parent_id.clone();
        rewritten.insert(
            file.clone(),
            flow_node(&prev.root, file, parent_id, previous.depth),
        );
    }
    if invalidation.structure {
        let mut catalog = build_catalog(&prev.root)?;
        catalog.revision = revision;
        return Ok(catalog);
    }
    let mut next = prev.clone();
    if invalidation.surroundings {
        let s = read_surroundings(&require_workspace(&prev.root)?)?;
        next.workspace_id = s.workspace_id;
        next.environments = s.environments;
        next.specs = s.specs;
    }
    next.revision = revision;
    for node in &mut next.nodes {
        if let Some(fresh) = rewritten.remove(&node.file) {
            *node = fresh;
        }
    }
    Ok(next)
}
