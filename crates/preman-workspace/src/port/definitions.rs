//! Port of `definitions.ts`: a collection's or folder's `.resources/definition.yaml`.

use core_errors_rs::PremanError;
use core_yaml_rs::Value;
use core_yaml_rs::check::safe_parse;
use core_yaml_rs::parse::{Mode, parse};
use indexmap::IndexMap;

use super::path;
use super::paths::{DEFINITION_FILE, RESOURCES_DIR};
use super::schemas::GROUP_DEFINITION;
use super::text::{exists, read_utf8};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupKind {
    Collection,
    Folder,
}

impl GroupKind {
    pub fn name(self) -> &'static str {
        match self {
            GroupKind::Collection => "collection",
            GroupKind::Folder => "folder",
        }
    }

    pub fn parse(name: &str) -> Option<GroupKind> {
        match name {
            "collection" => Some(GroupKind::Collection),
            "folder" => Some(GroupKind::Folder),
            _ => None,
        }
    }
}

/// A group's definition, parsed in full. `scripts` and `auth` stay values: their shape was
/// checked, and the runner reads them the way the TypeScript does, extra keys included.
#[derive(Clone, Debug, PartialEq)]
pub struct GroupDefinition {
    pub path: String,
    pub name: String,
    pub kind: GroupKind,
    pub order: Option<f64>,
    pub scripts: Vec<Value>,
    pub auth: Option<Value>,
    /// The enabled `variables:` rows as strings, in JS object key order.
    pub variables: IndexMap<String, String>,
    pub file_path: Option<String>,
}

/// The `issue.path.join(".") || "(root)"` of this one file; the others say `<root>`.
const ROOT_PATH: &str = "(root)";

/// `readGroupDefinition`.
pub fn read_group_definition(
    dir: &str,
    parent_path: Option<&str>,
    kind: GroupKind,
) -> Result<GroupDefinition, PremanError> {
    let fallback_name = path::basename(dir);
    let file_path = path::join(&[dir, RESOURCES_DIR, DEFINITION_FILE]);
    let path_of = |name: &str| match parent_path {
        None => name.to_string(),
        Some(parent) => format!("{parent}/{name}"),
    };
    if !exists(&file_path) {
        return Ok(GroupDefinition {
            path: path_of(&fallback_name),
            name: fallback_name,
            kind,
            order: None,
            scripts: Vec::new(),
            auth: None,
            variables: IndexMap::new(),
            file_path: None,
        });
    }

    let raw = read_utf8(&file_path)
        .and_then(|text| parse(&text, Mode::Strict))
        .map_err(|message| PremanError::new(format!("failed to parse {file_path}: {message}")))?;
    let raw = if raw == Value::Null {
        Value::Map(Default::default())
    } else {
        raw
    };
    let data = safe_parse(&GROUP_DEFINITION, &raw).map_err(|issues| {
        PremanError::new(format!("failed to read {file_path}"))
            .with_details(issues.iter().map(|issue| issue.line(ROOT_PATH)))
    })?;

    let name = match data.get("name").and_then(Value::as_str) {
        Some(declared) if !declared.is_empty() => declared.to_string(),
        _ => fallback_name,
    };
    let rows = match data.get("variables") {
        Some(Value::Seq(rows)) => rows.as_slice(),
        _ => &[],
    };
    Ok(GroupDefinition {
        path: path_of(&name),
        name,
        kind,
        order: match data.get("order") {
            Some(Value::Num(n)) => Some(*n),
            _ => None,
        },
        scripts: match data.get("scripts") {
            Some(Value::Seq(scripts)) => scripts.clone(),
            _ => Vec::new(),
        },
        auth: data.get("auth").cloned(),
        variables: enabled_variables(rows),
        file_path: Some(file_path),
    })
}

fn enabled_variables(rows: &[Value]) -> IndexMap<String, String> {
    let mut values = core_yaml_rs::Map::new();
    for row in rows {
        if row.get("enabled") == Some(&Value::Bool(false))
            || row.get("disabled") == Some(&Value::Bool(true))
        {
            continue;
        }
        let Some(key) = row.get("key").and_then(Value::as_str) else {
            continue;
        };
        values.insert(key, Value::Str(stringify(row.get("value"))));
    }
    values
        .iter()
        .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string()))
        .collect()
}

/// An object value is kept as JSON, the way Postman's own UI shows one.
fn stringify(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(v) => v.js_string().unwrap_or_else(|| v.json_stringify()),
    }
}

/// `collectionVariablesOf`: the first ancestor's variables, or none.
pub fn collection_variables_of(ancestors: &[GroupDefinition]) -> IndexMap<String, String> {
    ancestors
        .first()
        .map(|a| a.variables.clone())
        .unwrap_or_default()
}
