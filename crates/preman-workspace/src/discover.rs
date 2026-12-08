//! Port of `discover.ts` and `config.ts`: finding the workspace, and its `.postman/preman.yaml`.

use preman_errors::PremanError;
use preman_yaml::check::safe_parse;
use preman_yaml::parse::{Mode, parse};
use preman_yaml::{Map, Value};

use super::path;
use super::paths::{COLLECTIONS_DIR, DOT_POSTMAN_DIR, POSTMAN_DIR, RESOURCES_FILE};
use super::schemas::PREMAN_CONFIG;
use super::text::{exists, read_utf8};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Workspace {
    /// Directory containing `postman/`, and usually `.postman/`.
    pub root: String,
    /// `<root>/.postman/resources.yaml`, or `None` when found through `postman/collections`.
    pub resources_path: Option<String>,
    /// `<root>/postman`.
    pub postman_dir: String,
}

/// `findWorkspace`: the nearest ancestor with `.postman/resources.yaml` or `postman/collections`.
pub fn find_workspace(start_dir: &str) -> Option<Workspace> {
    let mut dir = path::resolve1(start_dir);
    let stop_at = path::root_of(&dir);
    loop {
        let resources = path::join(&[&dir, DOT_POSTMAN_DIR, RESOURCES_FILE]);
        if exists(&resources) {
            return Some(Workspace {
                postman_dir: path::join(&[&dir, POSTMAN_DIR]),
                root: dir,
                resources_path: Some(resources),
            });
        }
        if exists(&path::join(&[&dir, POSTMAN_DIR, COLLECTIONS_DIR])) {
            return Some(Workspace {
                postman_dir: path::join(&[&dir, POSTMAN_DIR]),
                root: dir,
                resources_path: None,
            });
        }
        if dir == stop_at {
            return None;
        }
        let parent = path::dirname(&dir);
        if parent == dir {
            return None;
        }
        dir = parent;
    }
}

/// `requireWorkspace`.
pub fn require_workspace(start_dir: &str) -> Result<Workspace, PremanError> {
    find_workspace(start_dir).ok_or_else(|| {
        PremanError::new(format!(
            "no Postman workspace found in {} or any parent directory",
            path::resolve1(start_dir)
        ))
        .with_details([
            format!(
                "looked for {DOT_POSTMAN_DIR}/{RESOURCES_FILE} or {POSTMAN_DIR}/{COLLECTIONS_DIR}"
            ),
            "pass --dir <path> to point at the repo explicitly".into(),
        ])
    })
}

const PREMAN_CONFIG_FILE: &str = "preman.yaml";
/// Where `.postman/preman.yaml` lists the include dirs a workspace declares (record 090).
pub const PROTOS_KEY: &str = "protos";
pub const INCLUDE_DIRS_KEY: &str = "includeDirs";

/// Where `.postman/preman.yaml` keeps the flow settings of the workspace and of each flow
/// (record 115): `flows.scriptsModifyEnvVars`, and `flows.files.<flow path>.scriptsModifyEnvVars`.
pub const FLOWS_KEY: &str = "flows";
pub const FLOW_FILES_KEY: &str = "files";
/// Postman's name for a request block's "Allow scripts to update environment variables".
pub const SCRIPTS_WRITE_KEY: &str = "scriptsModifyEnvVars";

/// `tls/certs.ts`'s `TlsCertInput`: `config.ts` imports it from there, and so does this.
pub use preman_tls::certs::TlsCertInput;

#[derive(Clone, Debug, PartialEq)]
pub struct PremanConfig {
    /// The `tls:` block as written, unknown keys included; see [`PremanConfig::tls_input`].
    pub tls: Map,
    pub safe_eval: bool,
    /// `protos.includeDirs` exactly as written, nothing resolved (record 090).
    pub include_dirs: Vec<String>,
    /// Directory the config's relative paths resolve against: `<root>/.postman`.
    pub base_dir: String,
    /// The flow settings under `flows:` (record 115).
    pub flows: FlowSettings,
}

/// What a workspace says about its flows, and what it keeps for each flow, by the flow file's
/// path from the workspace root. They live here, not in the flow file, because Postman writes a
/// flow file from its own model and keeps no key it does not know (record 115).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FlowSettings {
    /// Whether request blocks' scripts may update the environment, for every flow.
    pub scripts_write: Option<bool>,
    /// The same, for one flow, by `postman/flows/<name>.flow`.
    pub files: Vec<(String, Option<bool>)>,
}

impl FlowSettings {
    /// What this workspace keeps for the flow at `flow` (a path from the workspace root).
    #[must_use]
    pub fn scripts_write_of(&self, flow: &str) -> Option<bool> {
        self.files
            .iter()
            .find(|(path, _)| path == flow)
            .and_then(|(_, value)| *value)
    }
}

impl PremanConfig {
    pub fn tls_input(&self) -> TlsCertInput {
        let text = |key: &str| {
            self.tls
                .get(key)
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        TlsCertInput {
            extra_ca_certs: text("extraCaCerts"),
            client_cert: text("clientCert"),
            client_key: text("clientKey"),
            client_passphrase: text("clientPassphrase"),
            insecure: match self.tls.get("insecure") {
                Some(Value::Bool(b)) => Some(*b),
                _ => None,
            },
        }
    }
}

pub fn preman_config_path(ws: &Workspace) -> String {
    path::join(&[&ws.root, DOT_POSTMAN_DIR, PREMAN_CONFIG_FILE])
}

/// `loadPremanConfig`.
pub fn load_preman_config(ws: &Workspace) -> Result<Option<PremanConfig>, PremanError> {
    let file = preman_config_path(ws);
    if !exists(&file) {
        return Ok(None);
    }
    let raw = read_utf8(&file)
        .and_then(|text| parse(&text, Mode::Strict))
        .map_err(|message| PremanError::new(format!("failed to parse {file}: {message}")))?;
    let data = safe_parse(&PREMAN_CONFIG, &or_empty(raw)).map_err(|issues| {
        PremanError::new(format!("unexpected shape in {file}"))
            .with_details(issues.iter().map(|i| i.line(ROOT_PATH)))
    })?;
    Ok(Some(PremanConfig {
        tls: data
            .get("tls")
            .and_then(Value::as_map)
            .cloned()
            .unwrap_or_default(),
        safe_eval: data.get("safeEval") == Some(&Value::Bool(true)),
        include_dirs: match data.get(PROTOS_KEY).and_then(|p| p.get(INCLUDE_DIRS_KEY)) {
            Some(Value::Seq(dirs)) => dirs
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
            _ => Vec::new(),
        },
        base_dir: path::dirname(&file),
        flows: flow_settings(data.get(FLOWS_KEY)),
    }))
}

fn flow_settings(flows: Option<&Value>) -> FlowSettings {
    let allowed = |settings: &Value| match settings.get(SCRIPTS_WRITE_KEY) {
        Some(Value::Bool(on)) => Some(*on),
        _ => None,
    };
    let Some(flows) = flows else {
        return FlowSettings::default();
    };
    FlowSettings {
        scripts_write: allowed(flows),
        files: match flows.get(FLOW_FILES_KEY).and_then(Value::as_map) {
            Some(files) => files
                .iter()
                .map(|(path, settings)| (path.clone(), allowed(settings)))
                .collect(),
            None => Vec::new(),
        },
    }
}

/// The `<root>` of every shape error but a group definition's.
pub const ROOT_PATH: &str = "<root>";

/// `raw ?? {}`.
pub fn or_empty(raw: Value) -> Value {
    if raw == Value::Null {
        Value::Map(Map::new())
    } else {
        raw
    }
}
