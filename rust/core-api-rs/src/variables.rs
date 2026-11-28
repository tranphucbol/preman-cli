//! `api/variables.ts`, `api/environments.ts` (the write) and `api/preview.ts`: the scope chain
//! behind a `{{token}}` for a reader, and the two writes the variables view makes.

use core_errors_rs::PremanError;
use core_vars_rs::port::interpolate::{DynamicSource, interpolate};
use core_vars_rs::port::store::{Scope, VariableStore};
use core_workspace_rs::port::definitions::{GroupKind, read_group_definition};
use core_workspace_rs::port::discover::{Workspace, require_workspace};
use core_workspace_rs::port::environments::{
    EnvironmentEntry, find_environment, globals_file, list_environments, load_globals,
    save_environment_values,
};
use core_workspace_rs::port::paths::{collection_dir_of, definition_path_for};
use core_workspace_rs::port::text::locale_compare;
use indexmap::IndexMap;
use serde::Serialize;

use crate::mutate::set_definition_variable;

const GLOBALS_LABEL: &str = "globals";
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
        writable: false,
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
    let ws = require_workspace(dir)?;
    let Some(collection) = reader_collection(&ws, Some(at))? else {
        return Err(
            PremanError::new(format!("\"{at}\" is not inside a collection")).with_details([
                "collection variables belong to a collection under postman/collections",
            ]),
        );
    };
    set_definition_variable(&collection.file, key, value)
}

/// `writeEnvironmentValue`: one value spliced into the named environment's file.
pub fn write_environment_value(
    dir: &str,
    name: &str,
    key: &str,
    value: &str,
) -> Result<(), PremanError> {
    let ws = require_workspace(dir)?;
    let all = list_environments(&ws)?;
    if all.is_empty() {
        return Err(PremanError::new(
            "no environments found under postman/environments",
        ));
    }
    let Some(env) = find_environment(&ws, name)? else {
        return Err(
            PremanError::new(format!("environment \"{name}\" not found"))
                .with_details(available(&all)),
        );
    };
    save_environment_values(&env.file_path, &[(key.into(), value.into())])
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
    let result = interpolate(text, &scope.store, &mut Vec::new(), source)?;
    Ok(TextPreview {
        text: result.text,
        missing: result.missing,
        unsupported: result.unsupported,
    })
}
