//! The writes a person asks of a code mock's folder (record 126): its scripts saved whole, a new
//! mock, a new scenario. Each is a file Postman reads the same way; reading a mock writes nothing.

use preman_errors::{Exit, PremanError};
use preman_workspace::atomic::write_file_atomic;
use preman_workspace::discover::{Workspace, require_workspace};
use preman_workspace::mocks::{
    CodeMock, DEFAULT_HANDLER, DEFAULT_SCENARIO, DUPLICATE_SCENARIO, MANIFESTS, MOCKS_DIR,
    SCRIPT_SUFFIX,
};
use preman_workspace::path;
use preman_workspace::paths::POSTMAN_DIR;
use preman_workspace::text::{exists, read_utf8};
use preman_yaml::edit_in::{Step, set_in};
use preman_yaml::emit::stringify;
use preman_yaml::parse::{Mode, parse};
use preman_yaml::{Map, Value};

use crate::code_mocks::{MockSummary, report_of};

/// Postman keeps a slug to a few words.
const SLUG_MAX: usize = 32;
/// A taken folder gets `-2`, `-3`, … as Postman's migration does, up to this.
const FOLDER_SUFFIX_MAX: usize = 50;
const SCENARIO_NAME_MAX: usize = 64;
const SCENARIOS_KEY: &str = "scenarios";
const DEFAULT_SCRIPT_FILE: &str = "default.js";
const MANIFEST_VERSION: f64 = 1.0;
/// A new mock's script: Postman's shape, one endpoint, a 404 for the rest.
const NEW_MOCK_SCRIPT: &str = r#"const http = require("http");

const PORT = process.env.PORT || 4500;

const server = http.createServer(async (req, res) => {
  const { method, url } = req;

  // @endpoint GET /health
  if (method === "GET" && url === "/health") {
    res.writeHead(200, { "Content-Type": "application/json" });
    res.end(JSON.stringify({ ok: true }));
    return;
  }

  res.writeHead(404, { "Content-Type": "application/json" });
  res.end(JSON.stringify({ error: "Not found", path: url }));
});

server.listen(PORT, () => console.log(`Mock listening on ${PORT}`));
"#;

/// The mock whose key is `key`.
pub fn code_mock_by_key(ws: &Workspace, key: &str) -> Result<MockSummary, PremanError> {
    report_of(ws)?
        .mocks
        .into_iter()
        .find(|summary| summary.mock.key == key)
        .ok_or_else(|| {
            PremanError::new(format!("no code mock \"{key}\" in this workspace"))
                .with_exit_code(Exit::Cli)
                .with_details(["it was moved or deleted; the Mocks list shows the ones there are"])
        })
}

/// A scenario's script, the default's for `None`: its file from the root, and its text.
pub fn read_scenario(
    mock: &CodeMock,
    scenario: Option<&str>,
) -> Result<(String, String), PremanError> {
    let scenario = scenario_of(mock, scenario)?;
    let text = read_utf8(&scenario.absolute).map_err(|message| {
        PremanError::new(format!("{} cannot be read", scenario.file))
            .with_exit_code(Exit::Cli)
            .with_details([message])
    })?;
    Ok((scenario.file.clone(), text))
}

/// Writes a scenario's script whole; answers its file from the root.
pub fn write_scenario(
    mock: &CodeMock,
    scenario: Option<&str>,
    text: &str,
) -> Result<String, PremanError> {
    editable(mock)?;
    let scenario = scenario_of(mock, scenario)?;
    write_file_atomic(&scenario.absolute, text)?;
    Ok(scenario.file.clone())
}

/// Makes `postman/mocks/<slug>/` with a manifest and a `default.js`, as Postman's New mock does.
pub fn create_code_mock(dir: &str, title: &str) -> Result<MockSummary, PremanError> {
    let ws = require_workspace(dir)?;
    let title = title.trim();
    let slug = slug_of(title);
    if slug.is_empty() {
        return Err(
            PremanError::new("a mock needs a name with a letter or a digit")
                .with_exit_code(Exit::Cli),
        );
    }
    let mocks = path::join(&[&ws.root, POSTMAN_DIR, MOCKS_DIR]);
    let folder = (1..=FOLDER_SUFFIX_MAX)
        .map(|n| {
            if n == 1 {
                slug.clone()
            } else {
                format!("{slug}-{n}")
            }
        })
        .find(|name| !exists(&path::join(&[&mocks, name])))
        .ok_or_else(|| {
            PremanError::new(format!("postman/mocks has no free folder for \"{slug}\""))
                .with_exit_code(Exit::Cli)
        })?;
    let absolute = path::join(&[&mocks, &folder]);
    std::fs::create_dir_all(&absolute).map_err(|error| {
        PremanError::new(format!("postman/mocks/{folder} cannot be made"))
            .with_details([error.to_string()])
    })?;

    let mut default = Map::new();
    default.insert("name", Value::Str(DEFAULT_SCENARIO.into()));
    default.insert("path", Value::Str(DEFAULT_HANDLER.into()));
    default.insert("default", Value::Bool(true));
    let mut manifest = Map::new();
    manifest.insert("name", Value::Str(title.into()));
    manifest.insert("id", Value::Str(new_id()?));
    manifest.insert("slug", Value::Str(folder.clone()));
    manifest.insert("version", Value::Num(MANIFEST_VERSION));
    manifest.insert("enableSession", Value::Bool(true));
    manifest.insert(SCENARIOS_KEY, Value::Seq(vec![Value::Map(default)]));
    write_file_atomic(
        &path::join(&[&absolute, DEFAULT_SCRIPT_FILE]),
        NEW_MOCK_SCRIPT,
    )?;
    write_file_atomic(
        &path::join(&[&absolute, MANIFESTS[0]]),
        &stringify(&Value::Map(manifest)),
    )?;
    let made = format!("{POSTMAN_DIR}/{MOCKS_DIR}/{folder}");
    report_of(&ws)?
        .mocks
        .into_iter()
        .find(|summary| summary.mock.folder == made)
        .ok_or_else(|| PremanError::new(format!("{made} was written but does not read as a mock")))
}

/// Adds `name` to the manifest's scenarios, its script a copy of the default's (Postman's own
/// way); a manifest without `scenarios` gets its default written out first.
pub fn add_scenario(
    ws: &Workspace,
    mock: &CodeMock,
    name: &str,
) -> Result<MockSummary, PremanError> {
    editable(mock)?;
    let name = name.trim();
    let valid = !name.is_empty()
        && name.len() <= SCENARIO_NAME_MAX
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !valid {
        return Err(
            PremanError::new(format!("\"{name}\" cannot name a scenario"))
                .with_exit_code(Exit::Cli)
                .with_details([
                    "use letters, digits, - and _: the name is also its script's file name",
                ]),
        );
    }
    if mock.scenario(name).is_some() {
        return Err(PremanError::new(DUPLICATE_SCENARIO)
            .with_exit_code(Exit::Cli)
            .with_details([format!("{} already has a scenario \"{name}\"", mock.name)]));
    }
    let manifest = path::join(&[&ws.root, &mock.manifest]);
    let text = read_utf8(&manifest).map_err(|message| {
        PremanError::new(format!("{} cannot be read", mock.manifest)).with_details([message])
    })?;
    let file = format!("./{name}{SCRIPT_SUFFIX}");
    let mut added = Map::new();
    added.insert("name", Value::Str(name.into()));
    added.insert("path", Value::Str(file.clone()));
    let listed = parse(&text, Mode::Strict)
        .ok()
        .and_then(|value| match value {
            Value::Map(map) => match map.get(SCENARIOS_KEY) {
                Some(Value::Seq(items)) => Some(items.len()),
                _ => None,
            },
            _ => None,
        });
    let written = match listed {
        Some(count) => set_in(
            &text,
            &[Step::Key(SCENARIOS_KEY.into()), Step::Index(count)],
            &Value::Map(added),
        ),
        None => {
            // The script the mock already runs, which need not be `default.js` (`handlerSrc`).
            let path = mock.default_scenario().path.clone();
            let mut default = Map::new();
            default.insert("name", Value::Str(DEFAULT_SCENARIO.into()));
            default.insert("path", Value::Str(path));
            default.insert("default", Value::Bool(true));
            set_in(
                &text,
                &[Step::Key(SCENARIOS_KEY.into())],
                &Value::Seq(vec![Value::Map(default), Value::Map(added)]),
            )
        }
    }
    .map_err(|message| {
        PremanError::new(format!("{} cannot take a scenario", mock.manifest))
            .with_exit_code(Exit::Cli)
            .with_details([message])
    })?;

    let script = path::join(&[&ws.root, &mock.folder, &format!("{name}{SCRIPT_SUFFIX}")]);
    if !exists(&script) {
        let source = read_utf8(&mock.default_scenario().absolute).unwrap_or_default();
        write_file_atomic(&script, &source)?;
    }
    write_file_atomic(&manifest, &written)?;
    code_mock_by_key(ws, &mock.key)
}

fn scenario_of<'a>(
    mock: &'a CodeMock,
    scenario: Option<&str>,
) -> Result<&'a preman_workspace::mocks::Scenario, PremanError> {
    match scenario {
        None => Ok(mock.default_scenario()),
        Some(name) => mock.scenario(name).ok_or_else(|| {
            let known: Vec<&str> = mock.scenarios.iter().map(|s| s.name.as_str()).collect();
            PremanError::new(format!("mock \"{}\" has no scenario \"{name}\"", mock.name))
                .with_exit_code(Exit::Cli)
                .with_details([format!("scenarios: {}", known.join(", "))])
        }),
    }
}

fn editable(mock: &CodeMock) -> Result<(), PremanError> {
    if mock.dependency {
        return Err(PremanError::new(format!(
            "mock \"{}\" is a dependency: preman does not edit postman/.dependencies",
            mock.name
        ))
        .with_exit_code(Exit::Cli)
        .with_details(["change it where it comes from, then pull the dependency again"]));
    }
    Ok(())
}

/// Lower case words joined by `-`, at most [`SLUG_MAX`] characters.
fn slug_of(title: &str) -> String {
    let mut slug = String::new();
    for c in title.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            slug.push(c);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let mut slug: String = slug.chars().take(SLUG_MAX).collect();
    while slug.ends_with('-') {
        slug.pop();
    }
    slug
}

/// A version 4 UUID, as Postman writes into a manifest that has none.
fn new_id() -> Result<String, PremanError> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|error| PremanError::new(format!("no random bytes for an id: {error}")))?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_titles_when_slugged_then_lower_case_words_joined_by_dashes() {
        assert_eq!(slug_of("Cart API"), "cart-api");
        assert_eq!(slug_of("  Payments / Sandbox!  "), "payments-sandbox");
        assert_eq!(slug_of("!!!"), "");
        assert_eq!(slug_of(&"a".repeat(40)).len(), SLUG_MAX);
    }

    #[test]
    fn given_random_bytes_when_an_id_is_made_then_it_is_a_version_4_uuid() {
        let id = new_id().unwrap();
        assert_eq!(id.len(), 36);
        assert_eq!(&id[14..15], "4");
    }
}
