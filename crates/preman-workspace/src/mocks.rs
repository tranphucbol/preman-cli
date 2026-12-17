//! Postman 12's code mocks (record 126): a folder `postman/mocks/<slug>/` holding a `config.yaml`
//! manifest and one JavaScript file per scenario, and the same shape pulled in as a dependency
//! under `postman/.dependencies/mocks/`. Read the way Postman normalises them, and never written
//! back: Postman fills in a missing `id`, migrates legacy files and recreates handlers on load;
//! preman leaves the folder exactly as it found it.

use std::path::Path;

use preman_errors::PremanError;
use preman_yaml::Value;
use preman_yaml::parse::{Mode, parse};
use serde::Serialize;

use super::collections::read_dir;
use super::discover::Workspace;
use super::path;
use super::paths::{POSTMAN_DIR, node_id_for};
use super::text::{exists, read_utf8};

pub const MOCKS_DIR: &str = "mocks";
pub const DEPENDENCIES_DIR: &str = ".dependencies";
/// `config.yaml` first: Postman reads `config.yml` only when there is no `config.yaml`.
pub const MANIFESTS: [&str; 2] = ["config.yaml", "config.yml"];
pub const DEFAULT_SCENARIO: &str = "default";
pub const DEFAULT_HANDLER: &str = "./default.js";
pub const SCRIPT_SUFFIX: &str = ".js";
/// Where Postman starts looking for a free port when a manifest names none.
pub const FIRST_AUTO_PORT: u16 = 4500;
/// Postman's flat files from before mocks were folders: `<name>.mock.json` beside
/// `<name>.mock.js`, or `mock.json` beside `mock.js`.
const LEGACY_SUFFIX: &str = ".mock.json";
const LEGACY_MANIFEST: &str = "mock.json";
/// A dependency mock may sit a few folders down (owner, then name); deeper is not a mock.
const DEPENDENCY_DEPTH: usize = 3;
/// Postman's message when a manifest names one scenario twice; the second is dropped.
pub const DUPLICATE_SCENARIO: &str = "Scenario name should be unique for a mock.";
/// The methods Postman's `@endpoint` comment accepts.
const ENDPOINT_METHODS: [&str; 7] = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];
const ENDPOINT_TAG: &str = "@endpoint";
const REQUIRE: &str = "require";

/// One code mock as its manifest describes it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeMock {
    /// What the CLI and the page call it: `slug`, else the folder's name.
    pub name: String,
    /// `name` from the manifest, which Postman shows.
    pub title: String,
    pub id: Option<String>,
    /// What preman keys its own data by (state, settings, captures): `id`, else the folder
    /// relative to the root, so a mock Postman later gives an id is still found by its folder.
    pub key: String,
    /// The folder, relative to the workspace root (posix).
    pub folder: String,
    /// The manifest, relative to the workspace root (posix).
    pub manifest: String,
    pub port: Option<u16>,
    pub enable_session: bool,
    pub scenarios: Vec<Scenario>,
    /// From the default scenario's file; documentation, never routing.
    pub endpoints: Vec<Endpoint>,
    /// Every literal `require("…")` in the scenario files, in file then line order.
    pub requires: Vec<RequireSite>,
    /// Under `postman/.dependencies/mocks`: listed and run, never edited.
    pub dependency: bool,
    /// Manifest keys preman reads but does not run, such as `overrides.bypass`.
    pub ignored: Vec<String>,
    pub warnings: Vec<String>,
}

impl CodeMock {
    /// The scenario a call without `x-mock-scenario` gets.
    pub fn default_scenario(&self) -> &Scenario {
        self.scenarios
            .iter()
            .find(|s| s.default)
            .unwrap_or(&self.scenarios[0])
    }

    pub fn scenario(&self, name: &str) -> Option<&Scenario> {
        self.scenarios.iter().find(|s| s.name == name)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Scenario {
    pub name: String,
    /// As the manifest writes it, `./slow.js`.
    pub path: String,
    /// Relative to the workspace root (posix).
    pub file: String,
    /// Absolute.
    #[serde(skip)]
    pub absolute: String,
    pub default: bool,
    /// The manifest's `conditions`, kept as written; the runtime reads the ones it knows.
    pub conditions: serde_json::Value,
    pub missing: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Endpoint {
    pub method: String,
    pub path: String,
    pub line: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequireSite {
    pub module: String,
    /// Relative to the workspace root (posix).
    pub file: String,
    pub line: u32,
}

/// What a mocks folder holds that is not a mock preman can list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MockProblem {
    pub file: String,
    pub kind: MockProblemKind,
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum MockProblemKind {
    /// A pre-folder mock Postman migrates on load.
    Legacy,
    /// A manifest that does not parse or names no mock.
    Manifest,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct MockListing {
    pub mocks: Vec<CodeMock>,
    pub problems: Vec<MockProblem>,
}

/// Every code mock of the workspace: its own first, by folder name, then its dependencies.
pub fn code_mocks(ws: &Workspace) -> Result<MockListing, PremanError> {
    let mut listing = MockListing::default();
    let own = path::join(&[&ws.root, POSTMAN_DIR, MOCKS_DIR]);
    if exists(&own) {
        for (name, kind) in read_dir(&own)? {
            let full = path::join(&[&own, &name]);
            if kind.is_dir() {
                if name.starts_with('.') {
                    continue;
                }
                match manifest_in(&full) {
                    Some(manifest) => read_into(&ws.root, &manifest, false, &mut listing),
                    None if exists(&path::join(&[&full, LEGACY_MANIFEST])) => {
                        listing.problems.push(legacy(&ws.root, &full));
                    }
                    None => {}
                }
            } else if kind.is_file() && (name.ends_with(LEGACY_SUFFIX) || name == LEGACY_MANIFEST) {
                listing.problems.push(legacy(&ws.root, &full));
            }
        }
    }
    let dependencies = path::join(&[&ws.root, POSTMAN_DIR, DEPENDENCIES_DIR, MOCKS_DIR]);
    if exists(&dependencies) {
        dependency_mocks(&ws.root, &dependencies, DEPENDENCY_DEPTH, &mut listing)?;
    }
    Ok(listing)
}

fn dependency_mocks(
    root: &str,
    dir: &str,
    depth: usize,
    listing: &mut MockListing,
) -> Result<(), PremanError> {
    if let Some(manifest) = manifest_in(dir) {
        read_into(root, &manifest, true, listing);
        return Ok(());
    }
    if depth == 0 {
        return Ok(());
    }
    for (name, kind) in read_dir(dir)? {
        if kind.is_dir() && !name.starts_with('.') {
            dependency_mocks(root, &path::join(&[dir, &name]), depth - 1, listing)?;
        }
    }
    Ok(())
}

fn manifest_in(folder: &str) -> Option<String> {
    MANIFESTS
        .iter()
        .map(|name| path::join(&[folder, name]))
        .find(|candidate| Path::new(candidate).is_file())
}

fn legacy(root: &str, full: &str) -> MockProblem {
    MockProblem {
        file: node_id_for(root, full),
        kind: MockProblemKind::Legacy,
        message: "a mock in Postman's old flat layout; open the workspace in Postman once to \
                  move it into a folder"
            .to_string(),
    }
}

fn read_into(root: &str, manifest: &str, dependency: bool, listing: &mut MockListing) {
    match read_mock(root, manifest, dependency) {
        Ok(mock) => listing.mocks.push(mock),
        Err(message) => listing.problems.push(MockProblem {
            file: node_id_for(root, manifest),
            kind: MockProblemKind::Manifest,
            message,
        }),
    }
}

/// One mock from its manifest. The `Err` is a problem with the manifest itself; anything a mock
/// can still be listed with is a warning on it.
pub fn read_mock(root: &str, manifest: &str, dependency: bool) -> Result<CodeMock, String> {
    let raw = read_utf8(manifest).and_then(|text| parse(&text, Mode::Strict))?;
    let Value::Map(map) = raw else {
        return Err("the manifest is not a mapping".to_string());
    };
    let title = map
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .ok_or("the manifest names no mock: `name` is missing")?
        .to_string();
    let folder_abs = path::dirname(manifest);
    let folder = node_id_for(root, &folder_abs);
    let folder_name = path::basename(&folder_abs);
    let text = |key: &str| {
        map.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    let id = text("id");
    let name = text("slug").unwrap_or(folder_name);
    let mut warnings = Vec::new();
    let port = match map.get("port") {
        None | Some(Value::Null) => None,
        Some(Value::Num(n)) if n.fract() == 0.0 && *n >= 1.0 && *n <= f64::from(u16::MAX) => {
            Some(*n as u16)
        }
        Some(other) => {
            warnings.push(format!(
                "port {} is not a port number; the mock takes a free one from {FIRST_AUTO_PORT}",
                other.js_string().unwrap_or_default()
            ));
            None
        }
    };
    let enable_session = matches!(map.get("enableSession"), Some(Value::Bool(true)));
    let scenarios = scenarios_of(
        root,
        &folder_abs,
        map.get("scenarios"),
        map.get("handlerSrc").and_then(Value::as_str),
        &mut warnings,
    );
    let mut ignored = Vec::new();
    if let Some(Value::Map(overrides)) = map.get("overrides")
        && overrides.contains_key("bypass")
    {
        ignored.push("overrides.bypass".to_string());
    }
    if matches!(map.get("origin"), Some(Value::Seq(list)) if !list.is_empty())
        || matches!(map.get("origin"), Some(Value::Str(s)) if !s.is_empty())
    {
        ignored.push("origin".to_string());
    }
    let mut requires = Vec::new();
    let mut endpoints = Vec::new();
    for scenario in &scenarios {
        if scenario.missing {
            warnings.push(format!(
                "scenario \"{}\" names {}, which does not exist",
                scenario.name, scenario.file
            ));
            continue;
        }
        let Ok(source) = read_utf8(&scenario.absolute) else {
            warnings.push(format!("{} cannot be read", scenario.file));
            continue;
        };
        if scenario.default {
            endpoints = endpoints_in(&source);
        }
        requires.extend(
            requires_in(&source)
                .into_iter()
                .map(|(module, line)| RequireSite {
                    module,
                    file: scenario.file.clone(),
                    line,
                }),
        );
    }
    Ok(CodeMock {
        key: id.clone().unwrap_or_else(|| folder.clone()),
        name,
        title,
        id,
        manifest: node_id_for(root, manifest),
        folder,
        port,
        enable_session,
        scenarios,
        endpoints,
        requires,
        dependency,
        ignored,
        warnings,
    })
}

/// Postman's normalisation: entries without a name or repeating one are dropped, a missing path
/// is `./default.js` for the default and `./<name>.js` for the rest, exactly one scenario is the
/// default (the first marked so, else the first), and no list is one `default` scenario.
fn scenarios_of(
    root: &str,
    folder: &str,
    raw: Option<&Value>,
    handler_src: Option<&str>,
    warnings: &mut Vec<String>,
) -> Vec<Scenario> {
    struct Raw {
        name: String,
        path: Option<String>,
        default: bool,
        conditions: serde_json::Value,
    }
    let mut entries: Vec<Raw> = Vec::new();
    if let Some(Value::Seq(list)) = raw {
        for item in list {
            let Value::Map(item) = item else { continue };
            let Some(name) = item
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|n| !n.is_empty())
            else {
                continue;
            };
            if entries.iter().any(|e| e.name == name) {
                warnings.push(format!("{DUPLICATE_SCENARIO} \"{name}\" is listed twice"));
                continue;
            }
            let path = ["path", "handler"]
                .iter()
                .find_map(|key| item.get(key).and_then(Value::as_str))
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .map(str::to_string);
            let conditions = item
                .get("conditions")
                .map_or(serde_json::Value::Null, |v| v.to_json(&crate::js::number));
            entries.push(Raw {
                name: name.to_string(),
                path,
                default: matches!(item.get("default"), Some(Value::Bool(true))),
                conditions,
            });
        }
    }
    if entries.is_empty() {
        entries.push(Raw {
            name: DEFAULT_SCENARIO.to_string(),
            path: handler_src.map(str::to_string),
            default: true,
            conditions: serde_json::Value::Null,
        });
    }
    let chosen = entries.iter().position(|e| e.default).unwrap_or(0);
    entries
        .into_iter()
        .enumerate()
        .map(|(index, entry)| {
            let default = index == chosen;
            let written = entry.path.unwrap_or_else(|| {
                if default {
                    DEFAULT_HANDLER.to_string()
                } else {
                    format!("./{}{SCRIPT_SUFFIX}", entry.name)
                }
            });
            let absolute = path::resolve(&[folder, &written]);
            let inside = absolute.starts_with(&format!("{root}/"));
            if !inside {
                warnings.push(format!(
                    "scenario \"{}\" names {written}, outside the workspace",
                    entry.name
                ));
            }
            Scenario {
                file: node_id_for(root, &absolute),
                missing: !inside || !Path::new(&absolute).is_file(),
                name: entry.name,
                path: written,
                absolute,
                default,
                conditions: entry.conditions,
            }
        })
        .collect()
}

/// Postman's `/(?:\/\/|\*)\s*@endpoint\s+(GET|…|OPTIONS)\s+(\/\S*)/i`, first match per line,
/// method upper-cased, repeated `METHOD path` pairs listed once.
pub fn endpoints_in(source: &str) -> Vec<Endpoint> {
    let mut out: Vec<Endpoint> = Vec::new();
    for (index, line) in source.lines().enumerate() {
        let Some((method, path)) = endpoint_on(line) else {
            continue;
        };
        if out.iter().any(|e| e.method == method && e.path == path) {
            continue;
        }
        out.push(Endpoint {
            method,
            path,
            line: u32::try_from(index + 1).unwrap_or(u32::MAX),
        });
    }
    out
}

fn endpoint_on(line: &str) -> Option<(String, String)> {
    let lower = line.to_ascii_lowercase();
    let mut from = 0;
    while let Some(found) = lower[from..].find(ENDPOINT_TAG) {
        let at = from + found;
        from = at + ENDPOINT_TAG.len();
        let before = line[..at].trim_end_matches(char::is_whitespace);
        if !(before.ends_with("//") || before.ends_with('*')) {
            continue;
        }
        let rest = &line[from..];
        let after = rest.trim_start_matches(char::is_whitespace);
        if after.len() == rest.len() {
            continue;
        }
        let word_end = after
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(after.len());
        let method = after[..word_end].to_ascii_uppercase();
        if !ENDPOINT_METHODS.contains(&method.as_str()) {
            continue;
        }
        let rest = &after[word_end..];
        let path = rest.trim_start_matches(char::is_whitespace);
        if path.len() == rest.len() || !path.starts_with('/') {
            continue;
        }
        let end = path.find(char::is_whitespace).unwrap_or(path.len());
        return Some((method, path[..end].to_string()));
    }
    None
}

/// The literal module names a script passes to `require`, with their lines. Comments and string
/// contents are skipped, so a commented-out `require("fs")` does not count; `obj.require(…)` and
/// a computed `require(name)` do not either.
pub fn requires_in(source: &str) -> Vec<(String, u32)> {
    let chars: Vec<char> = source.chars().collect();
    let mut out = Vec::new();
    let mut line = 1u32;
    let mut i = 0;
    let at = |i: usize| chars.get(i).copied();
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\n' => {
                line += 1;
                i += 1;
            }
            '/' if at(i + 1) == Some('/') => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            '/' if at(i + 1) == Some('*') => {
                i += 2;
                while i < chars.len() && !(chars[i] == '*' && at(i + 1) == Some('/')) {
                    if chars[i] == '\n' {
                        line += 1;
                    }
                    i += 1;
                }
                i += 2;
            }
            '"' | '\'' | '`' => {
                i = skip_string(&chars, i, &mut line);
            }
            _ if is_ident_start(c) => {
                let start = i;
                while i < chars.len() && is_ident_part(chars[i]) {
                    i += 1;
                }
                let word: String = chars[start..i].iter().collect();
                let after_dot = chars[..start]
                    .iter()
                    .rev()
                    .find(|c| !c.is_whitespace())
                    .is_some_and(|c| *c == '.');
                if word != REQUIRE || after_dot {
                    continue;
                }
                let mut j = i;
                while j < chars.len() && chars[j].is_whitespace() && chars[j] != '\n' {
                    j += 1;
                }
                if at(j) != Some('(') {
                    continue;
                }
                j += 1;
                while j < chars.len() && chars[j].is_whitespace() && chars[j] != '\n' {
                    j += 1;
                }
                let Some(quote @ ('"' | '\'' | '`')) = at(j) else {
                    continue;
                };
                let mut k = j + 1;
                let mut name = String::new();
                let mut plain = true;
                while k < chars.len() && chars[k] != quote && chars[k] != '\n' {
                    if chars[k] == '\\' || (quote == '`' && chars[k] == '$') {
                        plain = false;
                    }
                    name.push(chars[k]);
                    k += 1;
                }
                if plain && at(k) == Some(quote) && !name.is_empty() {
                    out.push((name, line));
                }
            }
            _ => i += 1,
        }
    }
    out
}

fn skip_string(chars: &[char], start: usize, line: &mut u32) -> usize {
    let quote = chars[start];
    let mut i = start + 1;
    while i < chars.len() {
        match chars[i] {
            '\\' => i += 2,
            '\n' if quote != '`' => return i,
            '\n' => {
                *line += 1;
                i += 1;
            }
            c if c == quote => return i + 1,
            _ => i += 1,
        }
    }
    i
}

fn is_ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_' || c == '$'
}

fn is_ident_part(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_postman_endpoint_comments_when_read_then_methods_paths_and_lines_match_postman() {
        let source = "const x = 1;\n// @endpoint POST /cart/items\n  /* @Endpoint get /cart */\n\
                      // @endpoint post /cart/items\n//@endpoint FETCH /nope\n * @endpoint DELETE /cart/:id extra\n";
        assert_eq!(
            endpoints_in(source),
            vec![
                Endpoint {
                    method: "POST".into(),
                    path: "/cart/items".into(),
                    line: 2
                },
                Endpoint {
                    method: "GET".into(),
                    path: "/cart".into(),
                    line: 3
                },
                Endpoint {
                    method: "DELETE".into(),
                    path: "/cart/:id".into(),
                    line: 6
                },
            ]
        );
    }

    #[test]
    fn given_requires_in_code_comments_and_strings_when_scanned_then_only_code_counts() {
        let source = "const http = require(\"http\");\n// require('fs')\n/* require('net')\n */\n\
                      const s = \"require('os')\";\nconst z = pm.require('zlib');\n\
                      const c = require ( 'node:crypto' );\nconst d = require(name);\n\
                      const t = require(`x${y}`);\n";
        assert_eq!(
            requires_in(source),
            vec![("http".to_string(), 1), ("node:crypto".to_string(), 7)]
        );
    }
}
