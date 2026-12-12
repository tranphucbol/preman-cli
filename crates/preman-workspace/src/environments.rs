//! Port of `environments.ts`: shared and personal environments, globals, and writing values
//! back into a file in place.

use indexmap::IndexMap;
use preman_errors::PremanError;
use preman_yaml::Value;
use preman_yaml::check::safe_parse;
use preman_yaml::edit::{remove_keyed_value, set_keyed_values};
use preman_yaml::parse::{Mode, parse};

use super::discover::{ROOT_PATH, Workspace, or_empty};
use super::path;
use super::paths::{ENVIRONMENT_SUFFIX, ENVIRONMENTS_DIR, personal_environments_dir_for};
use super::schemas::ENVIRONMENT;
use super::text::{exists, io_message, locale_compare, read_utf8, trim, utf16_len};

const GLOBALS_DIR: &str = "globals";
const GLOBALS_FILE: &str = "workspace.globals.yaml";
const VALUES_FIELD: &str = "values";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvironmentEntry {
    pub file_path: String,
    /// `name` from the YAML, falling back to the filename stem.
    pub name: String,
    /// Enabled key/value pairs as strings, in JS object key order.
    pub values: IndexMap<String, String>,
    /// The file lives in the user's personal directory rather than the workspace.
    pub personal: bool,
}

/// `listEnvironments`: shared, then personal, sorted together when there are personal ones.
pub fn list_environments(ws: &Workspace) -> Result<Vec<EnvironmentEntry>, PremanError> {
    let mut shared = list_environments_in(&path::join(&[&ws.postman_dir, ENVIRONMENTS_DIR]))?;
    let personal = list_environments_in(&personal_environments_dir_for(&ws.root))?;
    if personal.is_empty() {
        return Ok(shared);
    }
    shared.extend(personal.into_iter().map(|entry| EnvironmentEntry {
        personal: true,
        ..entry
    }));
    shared.sort_by(|a, b| locale_compare(&a.name, &b.name));
    Ok(shared)
}

/// `listEnvironmentsIn`: every `*.environment.yaml` file directly in `dir`, by name.
pub fn list_environments_in(dir: &str) -> Result<Vec<EnvironmentEntry>, PremanError> {
    if !exists(dir) {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for (name, kind) in crate::collections::read_dir(dir)? {
        if kind.is_file() && name.ends_with(ENVIRONMENT_SUFFIX) {
            out.push(load_environment(&path::join(&[dir, &name]))?);
        }
    }
    out.sort_by(|a, b| locale_compare(&a.name, &b.name));
    Ok(out)
}

/// The filename stem, as `slice(0, -suffix.length)` cuts it in UTF-16 units.
fn stem_of(file_path: &str) -> String {
    let base: Vec<u16> = path::basename(file_path).encode_utf16().collect();
    let keep = base.len().saturating_sub(utf16_len(ENVIRONMENT_SUFFIX));
    String::from_utf16_lossy(&base[..keep])
}

pub fn globals_file(ws: &Workspace) -> String {
    path::join(&[&ws.postman_dir, GLOBALS_DIR, GLOBALS_FILE])
}

/// `loadGlobals`: the globals file's values, or none when there is no file.
pub fn load_globals(ws: &Workspace) -> Result<IndexMap<String, String>, PremanError> {
    let file = globals_file(ws);
    if !exists(&file) {
        return Ok(IndexMap::new());
    }
    Ok(load_environment(&file)?.values)
}

/// `loadEnvironment`. Read like `parseDocument().toJS()`: a repeated key keeps the last value.
///
/// A file that is not valid YAML loads as an environment with no values, silently (ADR-037):
/// `parseDocument` never throws on a syntax error, and on the broken files users write
/// (`values: [` left open) its recovery yields no values. Only a file that cannot be read fails.
pub fn load_environment(file_path: &str) -> Result<EnvironmentEntry, PremanError> {
    let text = read_utf8(file_path)
        .map_err(|message| PremanError::new(format!("failed to parse {file_path}: {message}")))?;
    let raw = parse(&text, Mode::Lenient).unwrap_or(Value::Null);
    let data = safe_parse(&ENVIRONMENT, &or_empty(raw)).map_err(|issues| {
        PremanError::new(format!("unexpected shape in {file_path}"))
            .with_details(issues.iter().map(|i| i.line(ROOT_PATH)))
    })?;

    let mut values = preman_yaml::Map::new();
    if let Some(Value::Seq(items)) = data.get(VALUES_FIELD) {
        for item in items {
            // `enabled: false` mirrors an unchecked row in the Postman UI.
            if item.get("enabled") == Some(&Value::Bool(false)) {
                continue;
            }
            let Some(key) = item.get("key").and_then(Value::as_str) else {
                continue;
            };
            let value = match item.get("value") {
                None | Some(Value::Null) => String::new(),
                Some(v) => v.js_string().unwrap_or_default(),
            };
            values.insert(key, Value::Str(value));
        }
    }
    let declared = data.get("name").and_then(Value::as_str).map(trim);
    let name = match declared {
        Some(name) if !name.is_empty() => name.to_string(),
        _ => stem_of(file_path),
    };
    Ok(EnvironmentEntry {
        file_path: file_path.into(),
        name,
        values: values
            .iter()
            .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string()))
            .collect(),
        personal: false,
    })
}

fn named<'a>(
    entries: impl Iterator<Item = &'a EnvironmentEntry> + Clone,
    needle: &str,
) -> Option<&'a EnvironmentEntry> {
    entries
        .clone()
        .find(|e| e.name.to_lowercase() == needle)
        .or_else(|| {
            entries
                .clone()
                .find(|e| stem_of(&e.file_path).to_lowercase() == needle)
        })
}

/// `findEnvironment`: by name, then by filename stem, refusing a name both kinds answer to.
pub fn find_environment(
    ws: &Workspace,
    name: &str,
) -> Result<Option<EnvironmentEntry>, PremanError> {
    let needle = trim(name).to_lowercase();
    let all = list_environments(ws)?;
    let shared = named(all.iter().filter(|e| !e.personal), &needle);
    let personal = named(all.iter().filter(|e| e.personal), &needle);
    if let (Some(shared), Some(personal)) = (shared, personal) {
        return Err(PremanError::new(format!(
            "environment \"{name}\" is both a shared and a personal environment"
        ))
        .with_details([
            format!("shared: {}", shared.file_path),
            format!("personal: {}", personal.file_path),
            "rename or delete one of them".into(),
        ]));
    }
    Ok(shared.or(personal).cloned())
}

/// `existingEnvironmentName`.
pub fn existing_environment_name(dir: &str, name: &str) -> Result<Option<String>, PremanError> {
    let needle = trim(name).to_lowercase();
    Ok(list_environments_in(dir)?
        .into_iter()
        .find(|e| e.name.to_lowercase() == needle || stem_of(&e.file_path).to_lowercase() == needle)
        .map(|e| e.name))
}

/// `saveEnvironmentValues`: splices each value into the file, leaving every other byte alone
/// (ADR-013).
pub fn save_environment_values(
    file_path: &str,
    updates: &[(String, String)],
) -> Result<(), PremanError> {
    if updates.is_empty() {
        return Ok(());
    }
    let text = read_utf8(file_path).map_err(PremanError::new)?;
    let edited = set_keyed_values(&text, VALUES_FIELD, updates).map_err(PremanError::new)?;
    std::fs::write(file_path, edited)
        .map_err(|e| PremanError::new(io_message(&e, "open", file_path)))
}

/// The inverse of [`save_environment_values`]: `key`'s entry spliced out, every other byte left
/// alone. A file without the key is not rewritten.
pub fn remove_environment_value(file_path: &str, key: &str) -> Result<(), PremanError> {
    let text = read_utf8(file_path).map_err(PremanError::new)?;
    let edited = remove_keyed_value(&text, VALUES_FIELD, key).map_err(PremanError::new)?;
    if edited == text {
        return Ok(());
    }
    std::fs::write(file_path, edited)
        .map_err(|e| PremanError::new(io_message(&e, "open", file_path)))
}
