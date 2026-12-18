//! Port of `convert.ts` and `plan.ts`: a fetched Postman workspace as the files preman would
//! write. Pure: nothing here touches the disk, so a dry run and the real one plan the same files.

use std::collections::{HashMap, HashSet};

use preman_errors::{Exit, PremanError};
use preman_workspace::paths::{
    COLLECTIONS_DIR, DEFINITION_FILE, DOT_POSTMAN_DIR, ENVIRONMENT_SUFFIX, ENVIRONMENTS_DIR,
    ORDER_STEP, POSTMAN_DIR, REQUEST_SUFFIX, RESOURCES_DIR, RESOURCES_FILE, resolve_collision_with,
    sanitise_segment,
};
use preman_workspace::schemas::{GROUP_DEFINITION, GRPC_REQUEST, HTTP_REQUEST};
use preman_yaml::emit::stringify;
use preman_yaml::value::{Map, Value};

use crate::model::{
    CLOUD_COLLECTION, CLOUD_ENVIRONMENT, PostmanSourceItem, PostmanWorkspaceSource, absent_nulls,
    items_of, parse_maybe, parse_response, text_of,
};

const GRPC_KIND: &str = "grpc-request";
const HTTP_KIND: &str = "http-request";
const COLLECTION_KIND: &str = "collection";
const FOLDER_KIND: &str = "folder";
const ENVIRONMENT_KIND: &str = "environment";
const WRITTEN_KINDS: [&str; 2] = [GRPC_KIND, HTTP_KIND];
const GROUP_KINDS: [&str; 2] = [FOLDER_KIND, COLLECTION_KIND];

pub const DROPPED_KEYS: [&str; 16] = [
    "id",
    "parentId",
    "collectionId",
    "workspaceId",
    "owner",
    "isPartial",
    "isStale",
    "examples",
    "__objectPoolBusterKey",
    "meta",
    "createdAt",
    "updatedAt",
    "createdBy",
    "updatedBy",
    "revision",
    "items",
];
const SCHEMA_KEY: &str = "schema";
const SOURCE_KEY: &str = "source";
const LOCATION_KEY: &str = "location";
const FILE_SOURCE: &str = "file";
const ENVIRONMENT_DROPPED_KEYS: [&str; 3] = ["team", "lastUpdatedBy", "lastRevision"];

const KIND_KEY: &str = "$kind";
const NAME_KEY: &str = "name";
const ORDER_KEY: &str = "order";
const RENAME_ADVICE: &str = "rename it in Postman and migrate again";

pub const GRPC_KEY_ORDER: [&str; 12] = [
    KIND_KEY,
    NAME_KEY,
    "description",
    "url",
    "methodPath",
    SCHEMA_KEY,
    "methodDescriptor",
    "message",
    "metadata",
    "auth",
    "settings",
    "scripts",
];
pub const HTTP_KEY_ORDER: [&str; 11] = [
    KIND_KEY,
    NAME_KEY,
    "description",
    "method",
    "url",
    "headers",
    "queryParams",
    "body",
    "auth",
    "settings",
    "scripts",
];
const DEFINITION_KEY_ORDER: [&str; 6] = [
    KIND_KEY,
    NAME_KEY,
    "description",
    "auth",
    "scripts",
    "variables",
];
const ENVIRONMENT_KEY_ORDER: [&str; 2] = [NAME_KEY, "values"];

/// One file a migration writes, relative to the target, `/`-separated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedFile {
    pub relative_path: String,
    pub contents: String,
}

/// An item preman has no file format for, reported rather than dropped silently.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkippedItem {
    pub path: String,
    pub kind: String,
}

/// `FilePlan`: `counts` in the order each kind was first counted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FilePlan {
    pub files: Vec<PlannedFile>,
    pub skipped: Vec<SkippedItem>,
    pub counts: Vec<(String, usize)>,
}

#[derive(Default)]
struct Accumulator {
    plan: FilePlan,
    /// Names already claimed, lowercased, keyed by the directory that holds them.
    taken: HashMap<String, HashSet<String>>,
    /// Every distinct `.proto` a request points at, for `localResources.specs`.
    specs: HashSet<String>,
}

impl Accumulator {
    fn count(&mut self, kind: &str) {
        match self.plan.counts.iter_mut().find(|(k, _)| k == kind) {
            Some((_, n)) => *n += 1,
            None => self.plan.counts.push((kind.to_owned(), 1)),
        }
    }

    fn push(&mut self, relative_path: String, contents: String) {
        self.plan.files.push(PlannedFile {
            relative_path,
            contents,
        });
    }

    /// `claim`: a name no other planned file in `dir` has, ignoring case.
    fn claim(&mut self, dir: &str, base: &str, suffix: &str) -> Result<String, PremanError> {
        let names = self.taken.entry(dir.to_owned()).or_default();
        let chosen = resolve_collision_with(
            |candidate| names.contains(&js_lower(candidate)),
            base,
            suffix,
        )?;
        names.insert(js_lower(&chosen));
        Ok(chosen)
    }
}

fn js_lower(text: &str) -> String {
    text.to_lowercase()
}

fn join_path(segments: &[&str]) -> String {
    segments.join("/")
}

/// `sanitiseSegment`, but the failure says which Postman item caused it.
fn segment_for(name: &str, tree_path: &str) -> Result<String, PremanError> {
    sanitise_segment(name).map_err(|cause| {
        PremanError::new(format!("\"{tree_path}\" cannot be written to a file"))
            .with_exit_code(Exit::Cli)
            .with_details([cause.message, RENAME_ADVICE.to_owned()])
    })
}

/// `shape`: drop Postman's bookkeeping, then order what is left; unknown keys keep their own
/// order, last. `None` values stand for `undefined` and are dropped too.
pub fn shape(raw: &[(String, Option<Value>)], order: &[&str], extra_dropped: &[&str]) -> Map {
    let mut kept: Vec<(&String, &Value)> = Vec::new();
    for (key, value) in raw {
        if DROPPED_KEYS.contains(&key.as_str()) || extra_dropped.contains(&key.as_str()) {
            continue;
        }
        if let Some(value) = value {
            kept.push((key, value));
        }
    }
    let mut out = Map::new();
    for key in order {
        if let Some(at) = kept.iter().position(|(k, _)| k == key) {
            let (k, v) = kept.remove(at);
            out.insert(k.clone(), v.clone());
        }
    }
    for (k, v) in kept {
        out.insert(k.clone(), v.clone());
    }
    out
}

/// `{...object, key: value}` as the entries `shape` reads, in JS order.
fn spread(object: &Value, extra: Vec<(&str, Option<Value>)>) -> Vec<(String, Option<Value>)> {
    let mut entries: Map = object.as_map().cloned().unwrap_or_default();
    let mut undefined: Vec<String> = Vec::new();
    for (key, value) in extra {
        match value {
            Some(value) => {
                undefined.retain(|k| k != key);
                entries.insert(key, value);
            }
            None => {
                // Keep the slot so a later key cannot move ahead of it; `shape` drops it.
                entries.insert(key, Value::Null);
                undefined.push(key.to_owned());
            }
        }
    }
    entries
        .iter()
        .map(|(k, v)| {
            let value = (!undefined.contains(k)).then(|| v.clone());
            (k.clone(), value)
        })
        .collect()
}

fn with_order(mut shaped: Map, order: f64) -> String {
    shaped.insert(ORDER_KEY, Value::Num(order));
    stringify(&Value::Map(shaped))
}

/// `protoSchemaOf`: the `.proto` a gRPC request was built from, when Postman recorded a path to
/// one. An `api`-sourced schema has no local counterpart and is dropped.
fn proto_schema_of(detail: &Value) -> Option<(String, String)> {
    let schema = detail.get(SCHEMA_KEY)?;
    let location = schema
        .get(LOCATION_KEY)?
        .as_str()
        .filter(|l| !l.is_empty())?;
    let source = schema
        .get(SOURCE_KEY)
        .and_then(Value::as_str)
        .unwrap_or(FILE_SOURCE);
    Some((source.to_owned(), location.to_owned()))
}

/// `requestContents`: the file's text and the `.proto` it points at, if any.
fn request_contents(
    item: &PostmanSourceItem,
    tree_path: &str,
    order: f64,
) -> Result<(String, Option<String>), PremanError> {
    let grpc = item.kind == GRPC_KIND;
    let schema = if grpc { &GRPC_REQUEST } else { &HTTP_REQUEST };
    let parsed = parse_maybe(schema, item.detail.as_ref(), tree_path)?;
    let proto = if grpc { proto_schema_of(&parsed) } else { None };
    let mut extra = vec![
        (KIND_KEY, Some(Value::Str(item.kind.clone()))),
        (NAME_KEY, Some(Value::Str(item.name.clone()))),
    ];
    if grpc {
        let schema = proto.as_ref().map(|(source, location)| {
            let mut map = Map::new();
            map.insert(SOURCE_KEY, Value::Str(source.clone()));
            map.insert(LOCATION_KEY, Value::Str(location.clone()));
            Value::Map(map)
        });
        extra.push((SCHEMA_KEY, schema));
    }
    let order_keys: &[&str] = if grpc {
        &GRPC_KEY_ORDER
    } else {
        &HTTP_KEY_ORDER
    };
    let mut shaped = shape(&spread(&parsed, extra), order_keys, &[]);
    // A field the request schema does not model (a gRPC `description`) kept Postman's `null`
    // through the check; none of preman's own request fields means anything by one.
    for key in order_keys {
        if shaped.get(key) == Some(&Value::Null) {
            shaped.remove(key);
        }
    }
    Ok((
        with_order(shaped, order),
        proto.map(|(_, location)| location),
    ))
}

/// `definitionContents`: a collection's or folder's `.resources/definition.yaml`. Folders say
/// `$kind: collection` too, as real workspaces do; the first `auth` entry is the one kept.
fn definition_contents(
    detail: Option<&Value>,
    name: &str,
    tree_path: &str,
    order: f64,
) -> Result<String, PremanError> {
    let parsed = parse_maybe(&CLOUD_COLLECTION, detail, tree_path)?;
    let auth = items_of(&parsed, "auth").first().cloned();
    let extra = vec![
        ("auth", auth),
        (KIND_KEY, Some(Value::Str(COLLECTION_KIND.to_owned()))),
        (NAME_KEY, Some(Value::Str(name.to_owned()))),
    ];
    let shaped = shape(&spread(&parsed, extra), &DEFINITION_KEY_ORDER, &[]);
    // CLOUD_COLLECTION checks only an auth entry's `type`; the file is loaded with the group
    // schema, which reads a `null` such as `credentials: null` as a wrong type.
    let loadable = match absent_nulls(&GROUP_DEFINITION, &Value::Map(shaped)) {
        Value::Map(map) => map,
        _ => Map::new(),
    };
    Ok(with_order(loadable, order))
}

fn environment_contents(detail: &Value, source: &str) -> Result<String, PremanError> {
    let parsed = parse_response(&CLOUD_ENVIRONMENT, detail, source)?;
    let shaped = shape(
        &spread(&parsed, Vec::new()),
        &ENVIRONMENT_KEY_ORDER,
        &ENVIRONMENT_DROPPED_KEYS,
    );
    Ok(stringify(&Value::Map(shaped)))
}

fn plan_items(
    acc: &mut Accumulator,
    items: &[PostmanSourceItem],
    dir: &str,
    tree_dir: &str,
) -> Result<(), PremanError> {
    for (index, item) in items.iter().enumerate() {
        let order = index as f64 * ORDER_STEP;
        let tree_path = join_path(&[tree_dir, &item.name]);
        if GROUP_KINDS.contains(&item.kind.as_str()) {
            let segment = acc.claim(dir, &segment_for(&item.name, &tree_path)?, "")?;
            let child = join_path(&[dir, &segment]);
            let contents =
                definition_contents(item.detail.as_ref(), &item.name, &tree_path, order)?;
            acc.push(
                join_path(&[&child, RESOURCES_DIR, DEFINITION_FILE]),
                contents,
            );
            acc.count(FOLDER_KIND);
            plan_items(acc, &item.children, &child, &tree_path)?;
        } else if !WRITTEN_KINDS.contains(&item.kind.as_str()) {
            acc.plan.skipped.push(SkippedItem {
                path: tree_path,
                kind: item.kind.clone(),
            });
        } else {
            let file = acc.claim(dir, &segment_for(&item.name, &tree_path)?, REQUEST_SUFFIX)?;
            let (contents, spec) = request_contents(item, &tree_path, order)?;
            acc.push(join_path(&[dir, &file]), contents);
            acc.specs.extend(spec);
            acc.count(&item.kind);
        }
    }
    Ok(())
}

/// `planWorkspace`: everything a migration would write, as a value. One Postman workspace
/// becomes one preman workspace (ADR 033).
pub fn plan_workspace(source: &PostmanWorkspaceSource) -> Result<FilePlan, PremanError> {
    let mut acc = Accumulator::default();
    let collections_dir = join_path(&[POSTMAN_DIR, COLLECTIONS_DIR]);
    for (index, collection) in source.collections.iter().enumerate() {
        let parsed = parse_response(
            &CLOUD_COLLECTION,
            &collection.detail,
            &format!("collection {}", collection.id),
        )?;
        let name = text_of(&parsed, NAME_KEY);
        let segment = acc.claim(&collections_dir, &segment_for(&name, &name)?, "")?;
        let dir = join_path(&[&collections_dir, &segment]);
        let order = index as f64 * ORDER_STEP;
        let contents = definition_contents(Some(&collection.detail), &name, &name, order)?;
        acc.push(join_path(&[&dir, RESOURCES_DIR, DEFINITION_FILE]), contents);
        acc.count(COLLECTION_KIND);
        plan_items(&mut acc, &collection.items, &dir, &name)?;
    }

    let environments_dir = join_path(&[POSTMAN_DIR, ENVIRONMENTS_DIR]);
    for environment in &source.environments {
        let parsed = parse_response(&CLOUD_ENVIRONMENT, environment, "an environment")?;
        let name = text_of(&parsed, NAME_KEY);
        let file = acc.claim(
            &environments_dir,
            &segment_for(&name, &name)?,
            ENVIRONMENT_SUFFIX,
        )?;
        let contents = environment_contents(environment, &name)?;
        acc.push(join_path(&[&environments_dir, &file]), contents);
        acc.count(ENVIRONMENT_KIND);
    }

    // Listed first because it is the file a reader opens first; omitted `localResources` when
    // nothing points at a `.proto`. JS's default sort compares UTF-16 units.
    let mut specs: Vec<String> = acc.specs.iter().cloned().collect();
    specs.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    let mut workspace = Map::new();
    workspace.insert("id", Value::Str(source.workspace_id.clone()));
    let mut resources = Map::new();
    resources.insert("workspace", Value::Map(workspace));
    if !specs.is_empty() {
        let mut local = Map::new();
        local.insert(
            "specs",
            Value::Seq(specs.into_iter().map(Value::Str).collect()),
        );
        resources.insert("localResources", Value::Map(local));
    }
    acc.plan.files.insert(
        0,
        PlannedFile {
            relative_path: join_path(&[DOT_POSTMAN_DIR, RESOURCES_FILE]),
            contents: stringify(&Value::Map(resources)),
        },
    );
    Ok(acc.plan)
}
