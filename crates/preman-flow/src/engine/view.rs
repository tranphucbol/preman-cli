//! What a kind may ask of the workspace while it compiles: the requests (decision 15), other flow
//! files (decision 16), and a place to leave warnings.

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use preman_errors::PremanError;
use preman_workspace::collections::{RequestEntry, list_requests};
use preman_workspace::discover::{Workspace, load_preman_config};
use serde_json::Value;

use super::graph::{Compiled, compile_with};
use crate::file::read_flow;
use crate::kind::NodeKind;
use crate::wire::{FlowDefaults, ScriptsWrite};

const DOT_POSTMAN: &str = ".postman";
const RESOURCES_FILE: &str = "resources.yaml";
/// Where Postman keeps the cloud ids of local files; its shape is not documented, so every
/// `path: id` string pair under it is read, at any depth.
const CLOUD_RESOURCES_KEY: &str = "cloudResources";
const FLOWS_DIR: &str = "postman/flows";
const CONFIG_KEY: &str = "config";
const DEFINITIONS_KEY: &str = "definitions";
const CONSTANTS_KEY: &str = "constants";
const LOCKBOX_KEY: &str = "lockbox";
const STRING_TYPE: &str = "string";

/// A flow configuration: a named value the flow's settings keep, often a `{{variable}}` of the
/// environment.
#[derive(Debug, Clone, PartialEq)]
pub struct Configuration {
    pub id: String,
    pub name: String,
    /// The JSON Schema type its definition gives: `string`, `number`, `boolean`.
    pub schema_type: String,
    pub secret: bool,
    pub value: Option<Value>,
}

pub struct WorkspaceView<'a> {
    pub workspace: &'a Workspace,
    /// The flow being compiled; relative references start from its directory.
    pub flow_path: &'a Path,
    /// The flow file's document, for what a node reads beyond its own config: configurations.
    doc: &'a Value,
    kinds: &'a [&'a dyn NodeKind],
    /// The module chain that led here, outermost first, so flows that include each other fail.
    stack: Vec<PathBuf>,
    requests: OnceCell<Result<Vec<RequestEntry>, PremanError>>,
    cloud: OnceCell<Vec<(String, String)>>,
    scripts_write: OnceCell<Result<ScriptsWrite, PremanError>>,
    warnings: RefCell<Vec<String>>,
    /// Module flows compiled so far, by canonical path: two modules on one flow compile it once.
    modules: RefCell<HashMap<PathBuf, Arc<Compiled>>>,
}

impl<'a> WorkspaceView<'a> {
    pub(crate) fn new(
        workspace: &'a Workspace,
        flow_path: &'a Path,
        doc: &'a Value,
        kinds: &'a [&'a dyn NodeKind],
        stack: Vec<PathBuf>,
    ) -> Self {
        Self {
            workspace,
            flow_path,
            doc,
            kinds,
            stack,
            requests: OnceCell::new(),
            cloud: OnceCell::new(),
            scripts_write: OnceCell::new(),
            warnings: RefCell::new(Vec::new()),
            modules: RefCell::new(HashMap::new()),
        }
    }

    /// One of the flow's configurations, by definition id: its name and type from
    /// `flow.config.definitions`, its value from the file's `lockbox`, else from
    /// `flow.config.constants`, as Postman keeps them.
    #[must_use]
    pub fn configuration(&self, id: &str) -> Option<Configuration> {
        let config = self.doc.get("flow").and_then(|flow| flow.get(CONFIG_KEY));
        let definition = config
            .and_then(|config| config.get(DEFINITIONS_KEY))
            .and_then(|definitions| definitions.get(id))?;
        let name = definition
            .pointer("/ui/name")
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty())
            .unwrap_or(id)
            .to_owned();
        let def = definition.get("def");
        let schema_type = def
            .and_then(|def| def.pointer("/schema/type"))
            .and_then(Value::as_str)
            .unwrap_or(STRING_TYPE)
            .to_owned();
        let secret = def
            .and_then(|def| def.get("secret"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let value = self
            .doc
            .get(LOCKBOX_KEY)
            .and_then(|lockbox| lockbox.get(id))
            .and_then(|entry| entry.get("value"))
            .or_else(|| {
                config
                    .and_then(|config| config.get(CONSTANTS_KEY))
                    .and_then(|constants| constants.get(id))
            })
            .cloned();
        Some(Configuration {
            id: id.to_owned(),
            name,
            schema_type,
            secret,
            value,
        })
    }

    /// What `.postman/preman.yaml` says request blocks of this flow do when they have no
    /// "Allow scripts to update environment variables" of their own (record 115).
    pub fn scripts_write(&self) -> Result<ScriptsWrite, PremanError> {
        self.scripts_write
            .get_or_init(|| scripts_write(self.workspace, self.flow_path))
            .clone()
    }

    pub fn warn(&self, warning: impl Into<String>) {
        self.warnings.borrow_mut().push(warning.into());
    }

    pub(crate) fn take_warnings(&self) -> Vec<String> {
        std::mem::take(&mut self.warnings.borrow_mut())
    }

    pub fn requests(&self) -> Result<&[RequestEntry], PremanError> {
        self.requests
            .get_or_init(|| list_requests(self.workspace))
            .as_ref()
            .map(Vec::as_slice)
            .map_err(Clone::clone)
    }

    /// A request element, as `task/http-request@2` writes it: by `path` first, then by its cloud
    /// `id`, then by `name` (narrowed by `collection` and `method`). The first that finds one
    /// wins; a name two requests share is an error listing both, never a guess.
    pub fn resolve_request(&self, element: &Value) -> Result<RequestEntry, PremanError> {
        let requests = self.requests()?;
        let text = |key: &str| {
            element
                .get(key)
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
        };
        if let Some(path) = text("path") {
            let wanted = self.relative(path);
            if let Some(entry) = requests.iter().find(|entry| entry.file == wanted) {
                return Ok(entry.clone());
            }
        }
        if let Some(id) = text("id")
            && let Some(file) = self.cloud_path(id)
            && let Some(entry) = requests.iter().find(|entry| entry.file == file)
        {
            return Ok(entry.clone());
        }
        if let Some(name) = text("name") {
            let mut candidates: Vec<&RequestEntry> =
                requests.iter().filter(|entry| entry.name == name).collect();
            if candidates.len() > 1
                && let Some(dir) = text("collection").and_then(|id| self.cloud_path(id))
            {
                let prefix = format!("{dir}/");
                candidates.retain(|entry| entry.file.starts_with(&prefix));
            }
            if candidates.len() > 1
                && let Some(method) = text("method")
            {
                candidates.retain(|entry| {
                    entry
                        .label
                        .as_deref()
                        .is_some_and(|label| label.eq_ignore_ascii_case(method))
                });
            }
            match candidates.as_slice() {
                [only] => return Ok((*only).clone()),
                [] => {}
                many => {
                    return Err(PremanError::new(format!(
                        "request \"{name}\" matches {} requests",
                        many.len()
                    ))
                    .with_details(many.iter().map(|entry| entry.file.clone())));
                }
            }
        }
        Err(PremanError::new(format!("no request matches {element}")))
    }

    /// A module's `flowId`: the path as written (relative to this flow), then the same place under
    /// this workspace's `postman/flows/`, then the one flow of that file name in it or its folders
    /// (decision 116), which Postman's absolute paths from another machine need.
    /// Only a file inside the workspace is read: a flow names its modules, not any file on disk.
    pub fn resolve_flow(&self, flow_id: &str) -> Result<PathBuf, PremanError> {
        let written = Path::new(flow_id);
        let as_given = if written.is_absolute() {
            written.to_path_buf()
        } else {
            self.flow_path
                .parent()
                .unwrap_or(Path::new(""))
                .join(written)
        };
        let outside = as_given.is_file() && !self.inside(&as_given);
        if as_given.is_file() && !outside {
            return Ok(as_given);
        }
        let root = Path::new(&self.workspace.root);
        let flows = root.join(FLOWS_DIR);
        // Another machine's absolute path still says which folder of flows it meant.
        let tail = flow_id.replace('\\', "/");
        if let Some((_, tail)) = tail.rsplit_once(&format!("{FLOWS_DIR}/"))
            && !tail
                .split('/')
                .any(|step| step.is_empty() || step.starts_with('.'))
            && flows.join(tail).is_file()
        {
            self.warn(format!(
                "module flow \"{flow_id}\" not found; using {FLOWS_DIR}/{tail}"
            ));
            return Ok(flows.join(tail));
        }
        if let Some(name) = written.file_name() {
            let mut found = Vec::new();
            flows_named(&flows, name, &mut found);
            found.sort();
            match found.as_slice() {
                [one] => {
                    let shown = one.strip_prefix(root).unwrap_or(one);
                    self.warn(format!(
                        "module flow \"{flow_id}\" not found; using {}",
                        shown.to_string_lossy().replace('\\', "/")
                    ));
                    return Ok(one.clone());
                }
                [] => {}
                many => {
                    return Err(PremanError::new(format!(
                        "module flow \"{flow_id}\" not found, and {} flows have its file name",
                        many.len()
                    ))
                    .with_details(many.iter().map(|path| {
                        path.strip_prefix(root)
                            .unwrap_or(path)
                            .to_string_lossy()
                            .replace('\\', "/")
                    })));
                }
            }
        }
        if outside {
            return Err(PremanError::new(format!(
                "module flow \"{flow_id}\" is outside the workspace"
            ))
            .with_details([format!("the workspace is {}", self.workspace.root)]));
        }
        Err(PremanError::new(format!(
            "module flow \"{flow_id}\" not found"
        )))
    }

    fn inside(&self, path: &Path) -> bool {
        let canonical = |path: &Path| path.canonicalize().unwrap_or_else(|_| normalize(path));
        canonical(path).starts_with(canonical(Path::new(&self.workspace.root)))
    }

    /// Reads and compiles another flow with the same kinds, for a module node; a flow two modules
    /// name compiles once.
    pub fn compile_flow(&self, path: &Path) -> Result<Arc<Compiled>, PremanError> {
        let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        if self.stack.contains(&canonical) {
            let chain: Vec<String> = self
                .stack
                .iter()
                .chain(std::iter::once(&canonical))
                .map(|step| {
                    step.file_name()
                        .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
                })
                .collect();
            return Err(PremanError::new(format!(
                "module flows include each other: {}",
                chain.join(" → ")
            )));
        }
        if let Some(compiled) = self.modules.borrow().get(&canonical) {
            return Ok(Arc::clone(compiled));
        }
        let raw = read_flow(path)?;
        let mut stack = self.stack.clone();
        stack.push(canonical.clone());
        let compiled = Arc::new(compile_with(&raw, self.workspace, self.kinds, stack)?);
        for warning in &compiled.warnings {
            self.warn(warning.clone());
        }
        self.modules
            .borrow_mut()
            .insert(canonical, Arc::clone(&compiled));
        Ok(compiled)
    }

    /// `path` as a workspace-relative posix path, the form [`RequestEntry::file`] has.
    fn relative(&self, path: &str) -> String {
        relative(self.workspace, path)
    }

    fn cloud_path(&self, id: &str) -> Option<String> {
        self.cloud
            .get_or_init(|| self.read_cloud_map())
            .iter()
            .find(|(cloud_id, _)| cloud_id == id)
            .map(|(_, path)| path.clone())
    }

    fn read_cloud_map(&self) -> Vec<(String, String)> {
        let dot_postman = Path::new(&self.workspace.root).join(DOT_POSTMAN);
        let Ok(text) = std::fs::read_to_string(dot_postman.join(RESOURCES_FILE)) else {
            return Vec::new();
        };
        let Ok(doc) = preman_yaml::parse::parse(&text, preman_yaml::parse::Mode::Strict) else {
            return Vec::new();
        };
        let mut pairs = Vec::new();
        if let Some(cloud) = doc.get(CLOUD_RESOURCES_KEY) {
            collect_pairs(cloud, &mut |key, id| {
                let file = self.relative(&dot_postman.join(key).to_string_lossy());
                pairs.push((id.to_owned(), file));
            });
        }
        pairs
    }
}

/// `path` as a workspace-relative posix path, the form [`RequestEntry::file`] has.
pub(crate) fn relative(workspace: &Workspace, path: &str) -> String {
    let posix = path.replace('\\', "/");
    let root = Path::new(&workspace.root);
    let written = Path::new(&posix);
    let absolute = if written.is_absolute() {
        written.to_path_buf()
    } else {
        root.join(written)
    };
    let normal = normalize(&absolute);
    normal
        .strip_prefix(normalize(root))
        .map_or(posix.clone(), |rest| {
            rest.to_string_lossy().replace('\\', "/")
        })
}

/// The flow's and the workspace's say on request blocks' scripts updating the environment, read
/// from `.postman/preman.yaml` by the flow file's path from the workspace root (record 115).
pub fn scripts_write(workspace: &Workspace, flow_path: &Path) -> Result<ScriptsWrite, PremanError> {
    let Some(config) = load_preman_config(workspace)? else {
        return Ok(ScriptsWrite::default());
    };
    let flow = relative(workspace, &flow_path.to_string_lossy());
    Ok(ScriptsWrite {
        flow: config.flows.scripts_write_of(&flow),
        workspace: config.flows.scripts_write,
    })
}

/// What `.postman/preman.yaml` says for every flow of the workspace (record 115).
pub fn flow_defaults(workspace: &Workspace) -> Result<FlowDefaults, PremanError> {
    Ok(FlowDefaults {
        scripts_write: load_preman_config(workspace)?.and_then(|config| config.flows.scripts_write),
    })
}

fn collect_pairs(value: &preman_yaml::Value, found: &mut dyn FnMut(&str, &str)) {
    if let preman_yaml::Value::Map(map) = value {
        for (key, inner) in map.iter() {
            match inner.as_str() {
                Some(id) => found(key, id),
                None => collect_pairs(inner, found),
            }
        }
    }
}

/// Every flow file called `name` in `dir` and its folders, hidden directories left out.
fn flows_named(dir: &Path, name: &std::ffi::OsStr, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        if path.is_dir() {
            flows_named(&path, name, found);
        } else if entry.file_name() == name {
            found.push(path);
        }
    }
}

/// `a/./b/../c` as `a/c`, without touching the disk.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}
