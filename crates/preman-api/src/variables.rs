//! `api/variables.ts`, `api/environments.ts` (the write) and `api/preview.ts`: the scope chain
//! behind a `{{token}}` for a reader, the three writes the variables view makes, and the
//! removals that let the token box move a value from one layer to another.

use std::collections::HashMap;

use indexmap::IndexMap;
use preman_errors::PremanError;
use preman_vars::dynamic::supported_names;
use preman_vars::interpolate::{DynamicSource, interpolate};
use preman_vars::store::{Scope, VariableStore};
use preman_workspace::atomic::write_file_atomic;
use preman_workspace::definitions::{GroupKind, read_group_definition};
use preman_workspace::discover::{Workspace, require_workspace};
use preman_workspace::environments::{
    EnvironmentEntry, find_environment, globals_file, list_environments, load_globals,
    remove_environment_value, save_environment_values,
};
use preman_workspace::paths::{collection_dir_of, definition_path_for};
use preman_workspace::text::{exists, locale_compare};
use preman_yaml::emit::stringify;
use preman_yaml::{Map, Value};
use serde::Serialize;

use crate::mutate::{remove_definition_variable, set_definition_variable};

const GLOBALS_LABEL: &str = "globals";
/// The `name` Postman gives its own globals file.
const GLOBALS_NAME: &str = "Globals";
const NAME_FIELD: &str = "name";
const VALUES_FIELD: &str = "values";
const KEY_FIELD: &str = "key";
const VALUE_FIELD: &str = "value";
/// The scopes a workspace persists, lowest precedence first; `data` and `local` live for a run.
const READER_SCOPES: [Scope; 3] = [Scope::Globals, Scope::Collection, Scope::Environment];

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct VariableLayer {
    pub scope: &'static str,
    pub label: String,
    pub file: String,
    pub writable: bool,
    pub values: IndexMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct VariableBinding {
    pub key: String,
    pub value: String,
    pub scope: &'static str,
    pub shadowed: Vec<&'static str>,
}

/// `VariableView`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct VariableView {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
    pub layers: Vec<VariableLayer>,
    pub bindings: Vec<VariableBinding>,
}

/// `TextPreview`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TextPreview {
    pub text: String,
    pub missing: Vec<String>,
    pub unsupported: Vec<String>,
}

struct ReaderCollection {
    name: String,
    file: String,
    values: IndexMap<String, String>,
}

struct ReaderScope {
    ws: Workspace,
    env: Option<EnvironmentEntry>,
    collection: Option<ReaderCollection>,
    globals: IndexMap<String, String>,
    store: VariableStore,
}

fn available(all: &[EnvironmentEntry]) -> Vec<String> {
    if all.is_empty() {
        return vec!["no environments exist".into()];
    }
    std::iter::once("available:".to_string())
        .chain(all.iter().map(|e| format!("  {}", e.name)))
        .collect()
}

/// `requireEnvironment`.
fn require_environment(ws: &Workspace, name: &str) -> Result<EnvironmentEntry, PremanError> {
    match find_environment(ws, name)? {
        Some(env) => Ok(env),
        None => Err(
            PremanError::new(format!("environment \"{name}\" not found"))
                .with_details(available(&list_environments(ws)?)),
        ),
    }
}

fn reader_collection(
    ws: &Workspace,
    at: Option<&str>,
) -> Result<Option<ReaderCollection>, PremanError> {
    let Some(dir) = at.and_then(|at| collection_dir_of(&ws.root, at)) else {
        return Ok(None);
    };
    let definition = read_group_definition(&dir, None, GroupKind::Collection)?;
    Ok(Some(ReaderCollection {
        name: definition.name,
        file: definition_path_for(&dir),
        values: definition.variables,
    }))
}

/// `readerScope`: globals, the collection holding `at`, and the chosen environment. No
/// environment is adopted when none is named: an inspection has no ambiguity to resolve.
fn reader_scope(
    dir: &str,
    name: Option<&str>,
    at: Option<&str>,
) -> Result<ReaderScope, PremanError> {
    let ws = require_workspace(dir)?;
    let env = name.map(|n| require_environment(&ws, n)).transpose()?;
    let collection = reader_collection(&ws, at)?;
    let globals = load_globals(&ws)?;
    let mut store = VariableStore::new().with_scope(Scope::Globals, globals.clone());
    if let Some(c) = &collection {
        store = store.with_scope(Scope::Collection, c.values.clone());
    }
    if let Some(e) = &env {
        store = store.with_scope(Scope::Environment, e.values.clone());
    }
    Ok(ReaderScope {
        ws,
        env,
        collection,
        globals,
        store,
    })
}

/// The store [`reader_scope`] builds for each of `ats`, from one read of the globals and the
/// environment; a collection's definition is read once however many targets sit in it.
pub(crate) fn reader_stores(
    dir: &str,
    name: Option<&str>,
    ats: &[&str],
) -> Result<Vec<VariableStore>, PremanError> {
    let ws = require_workspace(dir)?;
    let env = name.map(|n| require_environment(&ws, n)).transpose()?;
    let globals = load_globals(&ws)?;
    let mut collections: HashMap<String, Option<IndexMap<String, String>>> = HashMap::new();
    ats.iter()
        .map(|at| {
            let dir = collection_dir_of(&ws.root, at).unwrap_or_default();
            let values = match collections.get(&dir) {
                Some(values) => values.clone(),
                None => {
                    let values = reader_collection(&ws, Some(at))?.map(|c| c.values);
                    collections.insert(dir, values.clone());
                    values
                }
            };
            let mut store = VariableStore::new().with_scope(Scope::Globals, globals.clone());
            if let Some(values) = values {
                store = store.with_scope(Scope::Collection, values);
            }
            if let Some(e) = &env {
                store = store.with_scope(Scope::Environment, e.values.clone());
            }
            Ok(store)
        })
        .collect()
}

/// The layer `key` resolves from: the last of the reader's scopes holding it.
pub(crate) fn scope_holding(store: &VariableStore, key: &str) -> Option<&'static str> {
    READER_SCOPES
        .iter()
        .rev()
        .find(|scope| store.get_in(**scope, key).is_some())
        .map(|scope| scope.name())
}

/// `readVariables`.
pub fn read_variables(
    dir: &str,
    name: Option<&str>,
    at: Option<&str>,
) -> Result<VariableView, PremanError> {
    let ReaderScope {
        ws,
        env,
        collection,
        globals,
        store,
    } = reader_scope(dir, name, at)?;
    let mut layers = vec![VariableLayer {
        scope: Scope::Globals.name(),
        label: GLOBALS_LABEL.into(),
        file: globals_file(&ws),
        writable: true,
        values: globals,
    }];
    if let Some(c) = collection {
        layers.push(VariableLayer {
            scope: Scope::Collection.name(),
            label: c.name,
            file: c.file,
            writable: true,
            values: c.values,
        });
    }
    if let Some(e) = &env {
        layers.push(VariableLayer {
            scope: Scope::Environment.name(),
            label: e.name.clone(),
            file: e.file_path.clone(),
            writable: true,
            values: e.values.clone(),
        });
    }
    let mut keys: Vec<String> = Vec::new();
    for layer in &layers {
        for key in layer.values.keys() {
            if !keys.contains(key) {
                keys.push(key.clone());
            }
        }
    }
    keys.sort_by(|a, b| locale_compare(a, b));
    let bindings = keys
        .into_iter()
        .map(|key| {
            let mut chain: Vec<&'static str> = READER_SCOPES
                .iter()
                .filter(|s| store.get_in(**s, &key).is_some())
                .map(|s| s.name())
                .collect();
            let scope = chain.pop().unwrap_or(GLOBALS_LABEL);
            VariableBinding {
                value: store.get(&key).unwrap_or_default().to_string(),
                key,
                scope,
                shadowed: chain,
            }
        })
        .collect();
    Ok(VariableView {
        environment: env.map(|e| e.name),
        layers,
        bindings,
    })
}

/// `writeCollectionVariable`: one variable in the definition of the collection holding `at`.
pub fn write_collection_variable(
    dir: &str,
    at: &str,
    key: &str,
    value: &str,
) -> Result<(), PremanError> {
    set_definition_variable(&collection_file(dir, at)?, key, value)
}

/// The definition file of the collection holding `at`.
fn collection_file(dir: &str, at: &str) -> Result<String, PremanError> {
    let ws = require_workspace(dir)?;
    match reader_collection(&ws, Some(at))? {
        Some(collection) => Ok(collection.file),
        None => Err(
            PremanError::new(format!("\"{at}\" is not inside a collection")).with_details([
                "collection variables belong to a collection under postman/collections",
            ]),
        ),
    }
}

/// `writeEnvironmentValue`: one value spliced into the named environment's file.
pub fn write_environment_value(
    dir: &str,
    name: &str,
    key: &str,
    value: &str,
) -> Result<(), PremanError> {
    save_environment_values(&environment_file(dir, name)?, &[(key.into(), value.into())])
}

/// The file of the environment named `name`.
fn environment_file(dir: &str, name: &str) -> Result<String, PremanError> {
    let ws = require_workspace(dir)?;
    let all = list_environments(&ws)?;
    if all.is_empty() {
        return Err(PremanError::new(
            "no environments found under postman/environments",
        ));
    }
    match find_environment(&ws, name)? {
        Some(env) => Ok(env.file_path),
        None => Err(
            PremanError::new(format!("environment \"{name}\" not found"))
                .with_details(available(&all)),
        ),
    }
}

/// One variable taken out of the definition of the collection holding `at`.
pub fn remove_collection_variable(dir: &str, at: &str, key: &str) -> Result<(), PremanError> {
    remove_definition_variable(&collection_file(dir, at)?, key)
}

/// One value taken out of the named environment's file.
pub fn remove_environment_variable(dir: &str, name: &str, key: &str) -> Result<(), PremanError> {
    remove_environment_value(&environment_file(dir, name)?, key)
}

/// One value taken out of the globals file; with no file there is nothing to take.
pub fn remove_globals_value(dir: &str, key: &str) -> Result<(), PremanError> {
    let file = globals_file(&require_workspace(dir)?);
    if !exists(&file) {
        return Ok(());
    }
    remove_environment_value(&file, key)
}

/// One value spliced into the workspace's globals file. Postman's Local View writes that file
/// only once a global exists, so the first write creates it, holding that one value.
pub fn write_globals_value(dir: &str, key: &str, value: &str) -> Result<(), PremanError> {
    let ws = require_workspace(dir)?;
    let file = globals_file(&ws);
    if exists(&file) {
        return save_environment_values(&file, &[(key.into(), value.into())]);
    }
    let mut entry = Map::new();
    entry.insert(KEY_FIELD, Value::Str(key.into()));
    entry.insert(VALUE_FIELD, Value::Str(value.into()));
    let mut document = Map::new();
    document.insert(NAME_FIELD, Value::Str(GLOBALS_NAME.into()));
    document.insert(VALUES_FIELD, Value::Seq(vec![Value::Map(entry)]));
    write_file_atomic(&file, &stringify(&Value::Map(document)))
}

/// Every `{{$name}}` generator the runner resolves, for a template's completion list (record 121).
/// Here so a front end reaches the names through `preman-api`, the one engine crate it depends on.
pub fn dynamic_variable_names() -> Vec<String> {
    supported_names()
        .iter()
        .map(|name| (*name).to_owned())
        .collect()
}

/// `previewText`: what `text` would become on the next run, resolved by the runner's own
/// interpolation against the layers on disk. Missing and unsupported names are reported, not
/// thrown.
pub fn preview_text(
    dir: &str,
    name: Option<&str>,
    text: &str,
    at: Option<&str>,
    source: &mut dyn DynamicSource,
) -> Result<TextPreview, PremanError> {
    let scope = reader_scope(dir, name, at)?;
    preview_in(&scope, text, source)
}

/// [`preview_text`] for each of `texts`, in order, from one read of the layers: a list of
/// values (a request's params) previews in one round trip.
pub fn preview_texts(
    dir: &str,
    name: Option<&str>,
    texts: &[String],
    at: Option<&str>,
    source: &mut dyn DynamicSource,
) -> Result<Vec<TextPreview>, PremanError> {
    let scope = reader_scope(dir, name, at)?;
    texts
        .iter()
        .map(|text| preview_in(&scope, text, source))
        .collect()
}

fn preview_in(
    scope: &ReaderScope,
    text: &str,
    source: &mut dyn DynamicSource,
) -> Result<TextPreview, PremanError> {
    let result = interpolate(text, &scope.store, &mut Vec::new(), source)?;
    Ok(TextPreview {
        text: result.text,
        missing: result.missing,
        unsupported: result.unsupported,
    })
}
