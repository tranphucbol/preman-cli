//! The surface the napi bindings exposed when `cases.jsonl` passed `rust-anything gate`: each
//! function takes and returns the JSON the TypeScript's arguments and results serialize to, and
//! calls the crate's Rust API.
//!
//! Errors cross as the `PremanError` message alone; the details are proven by the cargo tests
//! against what the TypeScript prints (`tests/golden.rs`).

use std::sync::Arc;

use preman_errors::PremanError;
use preman_yaml::{Map, Value as Yaml};
use serde_json::{Value, json};

use preman_golden as js;

pub mod big_workspace;
mod errors;

use preman_workspace::{
    atomic, collections, definitions, discover, environments, files, links, paths, request_file,
    resources,
};

use collections::{RequestEntry, RequestGroup, RunTarget};
use definitions::{GroupDefinition, GroupKind};
use discover::Workspace;

thread_local! {
    /// The last error `message` flattened, so the tests can check the details and exit code that
    /// the bridge does not carry.
    static LAST_ERROR: std::cell::RefCell<Option<PremanError>> = const { std::cell::RefCell::new(None) };
}

/// What the recorded cases write and then read back, made by the cases themselves in order.
const SCRATCH: &str = "fixtures/scratch";
/// The scratch workspace whose personal environments live under the home directory.
const SCRATCH_PERSONAL: &str = "fixtures/scratch/ws-personal";
/// Where personal workspace directories live under the home directory.
const PERSONAL_PARENT: &str = ".config/preman/workspaces";

/// Holds the scratch directory for one replay: both replays write it, so they take turns, and each
/// starts from none, as the recording did. The scratch workspace's personal directory goes too.
pub fn fresh_scratch() -> std::sync::MutexGuard<'static, ()> {
    static SCRATCH_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let guard = SCRATCH_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let crate_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    // Where the recording put it: `$USER_HOME/.config/preman/workspaces/ws-personal-$SHA8{..}`.
    let scratch_personal = preman_golden::path("crates/preman-workspace").join(SCRATCH_PERSONAL);
    let personal = std::path::Path::new(&preman_golden::home())
        .join(PERSONAL_PARENT)
        .join(format!(
            "ws-personal-{}",
            preman_golden::sha8(&scratch_personal.to_string_lossy())
        ));
    for dir in [crate_dir.join(SCRATCH), personal] {
        if let Err(error) = std::fs::remove_dir_all(&dir) {
            assert_eq!(
                error.kind(),
                std::io::ErrorKind::NotFound,
                "cannot clear {}: {error}",
                dir.display()
            );
        }
    }
    guard
}

fn message(error: PremanError) -> String {
    LAST_ERROR.with(|last| *last.borrow_mut() = Some(error.clone()));
    error.message
}

/// What `value.field` reads when `value` is not an object: a TypeError in JS.
fn type_error(what: &str, field: &str) -> String {
    format!("TypeError: Cannot read properties of {what} (reading '{field}')")
}

fn field<'a>(value: &'a Value, key: &str) -> Result<&'a Value, String> {
    match value {
        Value::Null => Err(type_error("null", key)),
        v if js::is_undefined(v) => Err(type_error("undefined", key)),
        Value::Object(o) => Ok(o.get(key).unwrap_or(&Value::Null)),
        _ => Ok(&Value::Null),
    }
}

fn text(value: &Value, key: &str) -> Result<String, String> {
    match field(value, key)? {
        Value::String(s) => Ok(s.clone()),
        other => js::string_units(other)
            .map(|u| String::from_utf16_lossy(&u))
            .ok_or_else(|| format!("TypeError: {key} is not a string")),
    }
}

fn optional_text(value: &Value, key: &str) -> Result<Option<String>, String> {
    Ok(field(value, key)?.as_str().map(str::to_string))
}

fn optional_number(value: &Value, key: &str) -> Result<Option<f64>, String> {
    Ok(js::as_number(field(value, key)?))
}

fn undefined_or<T>(value: Option<T>, f: impl FnOnce(T) -> Value) -> Value {
    value.map_or_else(js::undefined, f)
}

/// A recorded JS value as a YAML value; `undefined` properties are dropped, as zod drops them.
fn yaml_of(value: &Value) -> Option<Yaml> {
    if js::is_undefined(value) {
        return None;
    }
    if let Some(n) = js::as_number(value) {
        return Some(Yaml::Num(n));
    }
    Some(match value {
        Value::Null => Yaml::Null,
        Value::Bool(b) => Yaml::Bool(*b),
        Value::Number(_) => Yaml::Null,
        Value::String(s) => Yaml::Str(s.clone()),
        Value::Array(items) => Yaml::Seq(
            items
                .iter()
                .map(|v| yaml_of(v).unwrap_or(Yaml::Null))
                .collect(),
        ),
        Value::Object(o) => Yaml::Map(
            o.iter()
                .filter_map(|(k, v)| Some((k.clone(), yaml_of(v)?)))
                .collect::<Map>(),
        ),
    })
}

fn json_of(value: &Yaml) -> Value {
    value.to_json(&js::number)
}

fn workspace_of(ws: &Value) -> Result<Workspace, String> {
    Ok(Workspace {
        root: text(ws, "root")?,
        resources_path: optional_text(ws, "resourcesPath")?,
        postman_dir: text(ws, "postmanDir")?,
    })
}

fn workspace_json(ws: &Workspace) -> Value {
    json!({
        "root": ws.root,
        "resourcesPath": undefined_or(ws.resources_path.as_ref(), |p| json!(p)),
        "postmanDir": ws.postman_dir,
    })
}

fn definition_of(value: &Value) -> Result<GroupDefinition, String> {
    let kind = text(value, "kind")?;
    Ok(GroupDefinition {
        path: text(value, "path")?,
        name: text(value, "name")?,
        kind: GroupKind::parse(&kind).unwrap_or(GroupKind::Folder),
        order: optional_number(value, "order")?,
        scripts: match field(value, "scripts")? {
            Value::Array(items) => items.iter().filter_map(yaml_of).collect(),
            _ => Vec::new(),
        },
        auth: yaml_of(field(value, "auth")?).filter(|a| *a != Yaml::Null),
        variables: match field(value, "variables")? {
            Value::Object(o) => o
                .iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string()))
                .collect(),
            _ => Default::default(),
        },
        file_path: optional_text(value, "filePath")?,
    })
}

fn definition_json(d: &GroupDefinition) -> Value {
    json!({
        "path": d.path,
        "name": d.name,
        "kind": d.kind.name(),
        "order": undefined_or(d.order, js::number),
        "scripts": d.scripts.iter().map(json_of).collect::<Vec<_>>(),
        "auth": undefined_or(d.auth.as_ref(), json_of),
        "variables": d.variables,
        "filePath": undefined_or(d.file_path.as_ref(), |p| json!(p)),
    })
}

fn entry_of(value: &Value) -> Result<RequestEntry, String> {
    let ancestors = match field(value, "ancestors")? {
        Value::Array(items) => items
            .iter()
            .map(|a| definition_of(a).map(Arc::new))
            .collect::<Result<_, _>>()?,
        _ => return Err("TypeError: entry.ancestors is not iterable".into()),
    };
    Ok(RequestEntry {
        file_path: text(value, "filePath")?,
        file: optional_text(value, "file")?.unwrap_or_default(),
        name: text(value, "name")?,
        kind: text(value, "kind")?,
        order: optional_number(value, "order")?,
        collection: optional_text(value, "collection")?.unwrap_or_default(),
        folders: match field(value, "folders")? {
            Value::Array(items) => items
                .iter()
                .filter_map(|f| f.as_str().map(str::to_string))
                .collect(),
            _ => Vec::new(),
        },
        path: text(value, "path")?,
        ancestors,
        label: optional_text(value, "label")?,
    })
}

fn entry_json(e: &RequestEntry) -> Value {
    json!({
        "filePath": e.file_path,
        "file": e.file,
        "name": e.name,
        "kind": e.kind,
        "order": undefined_or(e.order, js::number),
        "collection": e.collection,
        "folders": e.folders,
        "path": e.path,
        "ancestors": e.ancestors.iter().map(|a| definition_json(a)).collect::<Vec<_>>(),
        "label": undefined_or(e.label.as_ref(), |l| json!(l)),
    })
}

fn entries_of(values: &[Value]) -> Result<Vec<RequestEntry>, String> {
    values.iter().map(entry_of).collect()
}

fn group_json(g: &RequestGroup) -> Value {
    json!({
        "path": g.path,
        "name": g.name,
        "kind": g.kind.name(),
        "definition": definition_json(&g.definition),
        "requests": g.requests.iter().map(entry_json).collect::<Vec<_>>(),
    })
}

fn group_of(value: &Value) -> Result<RequestGroup, String> {
    let kind = text(value, "kind")?;
    Ok(RequestGroup {
        path: text(value, "path")?,
        name: text(value, "name")?,
        kind: GroupKind::parse(&kind).unwrap_or(GroupKind::Folder),
        definition: Arc::new(definition_of(field(value, "definition")?)?),
        requests: match field(value, "requests")? {
            Value::Array(items) => entries_of(items)?,
            _ => return Err(type_error("undefined", "length")),
        },
    })
}

fn target_of(value: &Value) -> Result<RunTarget, String> {
    match field(value, "kind")?.as_str() {
        Some("request") => Ok(RunTarget::Request(entry_of(field(value, "entry")?)?)),
        _ => Ok(RunTarget::Group(group_of(field(value, "group")?)?)),
    }
}

fn target_json(t: &RunTarget) -> Value {
    match t {
        RunTarget::Request(entry) => json!({ "kind": "request", "entry": entry_json(entry) }),
        RunTarget::Group(group) => json!({ "kind": "group", "group": group_json(group) }),
    }
}

fn environment_json(e: &environments::EnvironmentEntry) -> Value {
    let mut out = json!({ "filePath": e.file_path, "name": e.name, "values": e.values });
    if e.personal {
        out["personal"] = json!(true);
    }
    out
}

fn link_json(link: &links::SharedLink) -> Value {
    json!({
        "name": link.name,
        "target": undefined_or(link.target.as_ref(), |t| json!(t)),
        "resolves": link.resolves,
    })
}

fn string_map(value: &Value) -> Vec<(String, String)> {
    match value {
        Value::Object(o) => o
            .iter()
            .map(|(k, v)| {
                let v = match v {
                    Value::String(s) => s.clone(),
                    other => yaml_of(other)
                        .and_then(|y| y.js_string())
                        .unwrap_or_default(),
                };
                (k.clone(), v)
            })
            .collect(),
        _ => Vec::new(),
    }
}

pub fn write_file_atomic(file: String, contents: String) -> Result<(), String> {
    atomic::write_file_atomic(&file, &contents).map_err(message)
}

pub fn bundled_proto_root() -> Result<Option<String>, String> {
    Ok(atomic::bundled_proto_root().map(str::to_string))
}

pub fn with_bundled_proto_root(dirs: Vec<String>) -> Result<Vec<String>, String> {
    Ok(atomic::with_bundled_proto_root(&dirs))
}

pub fn auth_type_of(raw: serde_json::Value) -> Result<Option<String>, String> {
    Ok(collections::auth_type_of(yaml_of(&raw).as_ref()))
}

pub fn read_request_header(file_path: String) -> Result<serde_json::Value, String> {
    let header = collections::read_request_header(&file_path).map_err(message)?;
    Ok(json!({
        "name": header.name,
        "kind": header.kind,
        "order": undefined_or(header.order, js::number),
        "label": undefined_or(header.label.as_ref(), |l| json!(l)),
        "auth": undefined_or(header.auth.as_ref(), |a| json!(a)),
    }))
}

pub fn compare_order_then_name(a: serde_json::Value, b: serde_json::Value) -> Result<f64, String> {
    let (an, bn) = (text(&a, "name")?, text(&b, "name")?);
    Ok(collections::compare_order_then_name(
        (optional_number(&a, "order")?, &an),
        (optional_number(&b, "order")?, &bn),
    ))
}

pub fn list_requests(ws: serde_json::Value) -> Result<Vec<serde_json::Value>, String> {
    let requests = collections::list_requests(&workspace_of(&ws)?).map_err(message)?;
    Ok(requests.iter().map(entry_json).collect())
}

pub fn list_groups(requests: Vec<serde_json::Value>) -> Result<Vec<serde_json::Value>, String> {
    let requests = entries_of(&requests)?;
    Ok(collections::list_groups(&requests)
        .iter()
        .map(group_json)
        .collect())
}

pub fn resolve_request(
    requests: Vec<serde_json::Value>,
    selector: String,
) -> Result<serde_json::Value, String> {
    let result = collections::resolve_request(&entries_of(&requests)?, &selector);
    Ok(json!({
        "match": undefined_or(result.matched.as_ref(), entry_json),
        "candidates": result.candidates.iter().map(entry_json).collect::<Vec<_>>(),
    }))
}

pub fn target_path(target: serde_json::Value) -> Result<String, String> {
    Ok(collections::target_path(&target_of(&target)?).to_string())
}

pub fn target_label(target: serde_json::Value) -> Result<String, String> {
    Ok(collections::target_label(&target_of(&target)?))
}

pub fn target_labels(targets: Vec<serde_json::Value>) -> Result<Vec<String>, String> {
    let targets = targets
        .iter()
        .map(target_of)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(collections::target_labels(&targets))
}

pub fn resolve_selector(
    requests: Vec<serde_json::Value>,
    selector: String,
) -> Result<serde_json::Value, String> {
    let result = collections::resolve_selector(&entries_of(&requests)?, &selector);
    Ok(json!({
        "target": undefined_or(result.target.as_ref(), target_json),
        "candidates": result.candidates.iter().map(target_json).collect::<Vec<_>>(),
    }))
}

pub fn preman_config_path(ws: serde_json::Value) -> Result<String, String> {
    Ok(discover::preman_config_path(&workspace_of(&ws)?))
}

pub fn load_preman_config(ws: serde_json::Value) -> Result<Option<serde_json::Value>, String> {
    let config = discover::load_preman_config(&workspace_of(&ws)?).map_err(message)?;
    Ok(config.map(|c| {
        json!({
            "tls": json_of(&Yaml::Map(c.tls.clone())),
            "safeEval": c.safe_eval,
            "baseDir": c.base_dir,
        })
    }))
}

pub fn read_group_definition(
    dir: String,
    parent_path: Option<String>,
    kind: String,
) -> Result<serde_json::Value, String> {
    let kind = GroupKind::parse(&kind).unwrap_or(GroupKind::Folder);
    let definition =
        definitions::read_group_definition(&dir, parent_path.as_deref(), kind).map_err(message)?;
    Ok(definition_json(&definition))
}

pub fn collection_variables_of(
    ancestors: Vec<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    match ancestors.first() {
        None => Ok(json!({})),
        Some(first) => Ok(field(first, "variables")?.clone()),
    }
}

pub fn find_workspace(start_dir: String) -> Result<Option<serde_json::Value>, String> {
    Ok(discover::find_workspace(&start_dir).map(|ws| workspace_json(&ws)))
}

pub fn require_workspace(start_dir: String) -> Result<serde_json::Value, String> {
    discover::require_workspace(&start_dir)
        .map(|ws| workspace_json(&ws))
        .map_err(message)
}

pub fn list_environments(ws: serde_json::Value) -> Result<Vec<serde_json::Value>, String> {
    let all = environments::list_environments(&workspace_of(&ws)?).map_err(message)?;
    Ok(all.iter().map(environment_json).collect())
}

pub fn list_environments_in(dir: String) -> Result<Vec<serde_json::Value>, String> {
    let all = environments::list_environments_in(&dir).map_err(message)?;
    Ok(all.iter().map(environment_json).collect())
}

pub fn globals_file(ws: serde_json::Value) -> Result<String, String> {
    Ok(environments::globals_file(&workspace_of(&ws)?))
}

pub fn load_globals(ws: serde_json::Value) -> Result<serde_json::Value, String> {
    let values = environments::load_globals(&workspace_of(&ws)?).map_err(message)?;
    Ok(json!(values))
}

pub fn load_environment(file_path: String) -> Result<serde_json::Value, String> {
    let entry = environments::load_environment(&file_path).map_err(message)?;
    Ok(environment_json(&entry))
}

pub fn find_environment(
    ws: serde_json::Value,
    name: String,
) -> Result<Option<serde_json::Value>, String> {
    let found = environments::find_environment(&workspace_of(&ws)?, &name).map_err(message)?;
    Ok(found.as_ref().map(environment_json))
}

pub fn existing_environment_name(dir: String, name: String) -> Result<Option<String>, String> {
    environments::existing_environment_name(&dir, &name).map_err(message)
}

pub fn save_environment_values(
    file_path: String,
    updates: serde_json::Value,
) -> Result<(), String> {
    environments::save_environment_values(&file_path, &string_map(&updates)).map_err(message)
}

/// `setKeyedValues` takes a `yaml` Document, which crosses as its JS value (`toJSON`). The
/// edit itself is `preman_yaml::edit::set_keyed_values` on text; across the bridge only its
/// refusals can be observed, so this runs the edit on the value written out and reports those.
pub fn set_keyed_values(
    doc: serde_json::Value,
    field: String,
    updates: serde_json::Value,
    file_path: String,
) -> Result<(), String> {
    let _ = file_path;
    let text = match yaml_of(&doc) {
        None | Some(Yaml::Null) => String::new(),
        Some(value) => preman_yaml::emit::stringify(&value),
    };
    preman_yaml::edit::set_keyed_values(&text, &field, &string_map(&updates)).map(|_| ())
}

pub fn resolve_auth(
    entry: serde_json::Value,
    request_auth: serde_json::Value,
) -> Result<Option<serde_json::Value>, String> {
    // The request's own block wins before the entry is read, as in the TypeScript: `null` is a
    // block (`!== undefined`), only `undefined` inherits.
    let resolved = if js::is_undefined(&request_auth) {
        files::resolve_auth(&entry_of(&entry)?, None)
    } else {
        Some(files::ResolvedAuth {
            auth: yaml_of(&request_auth).unwrap_or(Yaml::Null),
            origin: files::request_origin(),
        })
    };
    Ok(resolved.map(|r| {
        json!({
            "auth": json_of(&r.auth),
            "origin": { "level": r.origin.level.name(), "label": r.origin.label },
        })
    }))
}

pub fn shared_proto_root() -> Result<String, String> {
    Ok(links::shared_proto_root())
}

pub fn link_root_for(path: String, shared_root: String) -> Result<Option<String>, String> {
    Ok(links::link_root_for(&path, &shared_root))
}

pub fn link_name_for(path: String, shared_root: String) -> Result<Option<String>, String> {
    Ok(links::link_name_for(&path, &shared_root))
}

pub fn resolve_shared_path(declared: String, shared_root: String) -> Result<String, String> {
    Ok(links::resolve_shared_path(&declared, &shared_root))
}

pub fn declared_shared_path(name: String, rest: String) -> Result<String, String> {
    Ok(links::declared_shared_path(&name, &rest))
}

pub fn own_checkout_path(
    declared: String,
    shared_root: String,
    repo_root: String,
) -> Result<Option<String>, String> {
    Ok(links::own_checkout_path(
        &declared,
        &shared_root,
        &repo_root,
    ))
}

pub fn canonical_shared_path(
    path: String,
    shared_root: String,
    repo_root: Option<String>,
) -> Result<Option<String>, String> {
    Ok(links::canonical_shared_path(
        &path,
        &shared_root,
        repo_root.as_deref(),
    ))
}

pub fn repo_root_for(path: String) -> Result<Option<String>, String> {
    Ok(links::repo_root_for(&path))
}

pub fn read_shared_link(
    shared_root: String,
    name: String,
) -> Result<Option<serde_json::Value>, String> {
    Ok(links::read_shared_link(&shared_root, &name)
        .as_ref()
        .map(link_json))
}

pub fn list_shared_links(shared_root: String) -> Result<Vec<serde_json::Value>, String> {
    Ok(links::list_shared_links(&shared_root)
        .iter()
        .map(link_json)
        .collect())
}

pub fn write_shared_link(
    shared_root: String,
    name: String,
    target: String,
    options: Option<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    let repoint = options
        .as_ref()
        .and_then(|o| o.get("repoint"))
        .is_some_and(|r| *r == Value::Bool(true));
    links::write_shared_link(&shared_root, &name, &target, repoint)
        .map(|link| link_json(&link))
        .map_err(message)
}

pub fn link_name_for_repo(repo_root: String) -> Result<String, String> {
    Ok(links::link_name_for_repo(&repo_root))
}

pub fn node_id_for(root: String, absolute: String) -> Result<String, String> {
    Ok(paths::node_id_for(&root, &absolute))
}

pub fn path_for_personal_id(root: String, id: String) -> Result<Option<String>, String> {
    paths::path_for_personal_id(&root, &id).map_err(message)
}

pub fn personal_dir_for(root: String) -> Result<String, String> {
    Ok(paths::personal_dir_for(&root))
}

pub fn personal_environments_dir_for(root: String) -> Result<String, String> {
    Ok(paths::personal_environments_dir_for(&root))
}

pub fn sanitise_segment(name: String) -> Result<String, String> {
    paths::sanitise_segment(&name).map_err(message)
}

pub fn resolve_collision(dir: String, base: String, suffix: String) -> Result<String, String> {
    paths::resolve_collision(&dir, &base, &suffix).map_err(message)
}

pub fn request_path_for(dir: String, name: String) -> Result<String, String> {
    paths::request_path_for(&dir, &name).map_err(message)
}

pub fn group_path_for(dir: String, name: String) -> Result<String, String> {
    paths::group_path_for(&dir, &name).map_err(message)
}

pub fn environment_path_for(dir: String, name: String) -> Result<String, String> {
    paths::environment_path_for(&dir, &name).map_err(message)
}

pub fn definition_path_for(dir: String) -> Result<String, String> {
    Ok(paths::definition_path_for(&dir))
}

pub fn collections_dir_for(root: String) -> Result<String, String> {
    Ok(paths::collections_dir_for(&root))
}

pub fn collection_dir_of(root: String, path: String) -> Result<Option<String>, String> {
    Ok(paths::collection_dir_of(&root, &path))
}

pub fn environments_dir_for(root: String) -> Result<String, String> {
    Ok(paths::environments_dir_for(&root))
}

pub fn next_order(existing: Vec<Option<f64>>) -> Result<f64, String> {
    Ok(paths::next_order(&existing))
}

fn parsed_json(parsed: &request_file::ParsedRequest) -> Value {
    json!({ "protocol": parsed.protocol.name(), "request": json_of(&parsed.request) })
}

pub fn parse_request_document(
    raw: serde_json::Value,
    entry: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let raw = match yaml_of(&raw) {
        None => return Err(type_error("undefined", "$kind")),
        Some(Yaml::Null) => return Err(type_error("null", "$kind")),
        Some(raw) => raw,
    };
    let entry = entry_of(&entry)?;
    request_file::parse_request_document(&raw, &entry)
        .map(|parsed| parsed_json(&parsed))
        .map_err(message)
}

pub fn parse_request_file(entry: serde_json::Value) -> Result<serde_json::Value, String> {
    request_file::parse_request_file(&entry_of(&entry)?)
        .map(|parsed| parsed_json(&parsed))
        .map_err(message)
}

pub fn resolve_declared_spec(
    declared: String,
    shared_root: String,
    repo_root: Option<String>,
) -> Result<serde_json::Value, String> {
    let spec = resources::resolve_declared_spec(&declared, &shared_root, repo_root.as_deref());
    Ok(json!({ "path": spec.path, "via": spec.via.name() }))
}

pub fn derive_include_dirs(
    spec_paths: Vec<String>,
    root: String,
    shared_root: Option<String>,
    repo_root: Option<String>,
) -> Result<Vec<String>, String> {
    let shared_root = shared_root.unwrap_or_else(links::shared_proto_root);
    Ok(resources::derive_include_dirs(
        &spec_paths,
        &root,
        &shared_root,
        repo_root.as_deref(),
    ))
}
