//! The read side of `packages/desktop/src/engine/host.ts`: one workspace's engine, framework
//! free. It answers lookups, applies edits and mutations, and pushes what the window must follow
//! on its own: a new catalog, which nodes changed outside the app, the git overlay, and a watcher
//! that could not watch. Runs are wave 5's.
//!
//! Every write holds one lock, so a mutation, a field edit and a watcher batch never interleave:
//! the TypeScript gets the same from its single thread and its chained `reconcile`. Reads that
//! only touch files (a document, variables, a preview, a grep, `git status`) take the lock long
//! enough to look at the state and do their I/O after it, so a slow git or a whole-workspace grep
//! never holds a save back. Files are replaced by an atomic rename, so a read outside the lock
//! sees the old bytes or the new ones, never half of each.
//!
//! Every push leaves while the lock is held, so the order the window hears them in is the order
//! the state changed in: the git overlay read after a batch cannot overtake that batch's catalog.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use indexmap::IndexMap;
use preman_errors::PremanError;
use preman_vars::interpolate::DynamicSource;
use preman_workspace::atomic::write_file_atomic;
use preman_workspace::js;
use preman_workspace::path;
use preman_workspace::paths::{
    ENVIRONMENT_SUFFIX, REQUEST_SUFFIX, definition_path_for, is_flow_file, is_flow_folder,
    node_id_for, path_for_personal_id, personal_environments_dir_for,
};
use preman_workspace::text::exists;
use preman_yaml::parse::{Mode, parse};
use serde::{Deserialize, Serialize};

use crate::catalog::{Catalog, NodeKind, build_catalog, refresh_catalog};
use crate::flow_file::{create_flow_file, duplicate_flow_file};
use crate::flow_tree::{create_flow_folder, move_flow_node, rename_flow_node, require_flows_place};
use crate::fs::{is_dir, usage};
use crate::git::{GitStatus, read_git_status};
use crate::grep::{GrepResult, grep_workspace};
use crate::import::{CommandFormat, ImportPlan, PlanImportArgs, apply_import_plan, plan_import};
use crate::mutate::{self, FieldEdit, RequestKind};
use crate::variables::{
    TextPreview, VariableView, preview_text, preview_texts, read_variables,
    remove_collection_variable, remove_environment_variable, remove_globals_value,
    write_collection_variable, write_environment_value, write_globals_value,
};
use crate::watch::{DEFAULT_DEBOUNCE, WorkspaceWatch, watch_workspace};

/// `GIT_STATUS_DEBOUNCE_MS`: a rebase is a burst of batches, and one status read follows it.
pub const GIT_STATUS_DEBOUNCE: Duration = Duration::from_millis(400);
const PARENT_SEGMENT: &str = "..";
/// Why a flow cannot go among the collections: the catalog finds flows in one place only.
const FLOW_STAYS: &str = "a flow lives in postman/flows or its folders, where preman finds it";

/// What the host tells the window without being asked (`EnginePush`, minus the runs).
#[derive(Clone, Debug, PartialEq)]
pub enum HostPush {
    Catalog(Catalog),
    ExternalChange(Vec<String>),
    GitStatus(GitStatus),
    Degraded(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DocumentKind {
    Collection,
    Folder,
    Request,
    Environment,
    /// A `.flow` file: `text` is its JSON, `data` what the engine makes of it.
    Flow,
}

impl From<NodeKind> for DocumentKind {
    fn from(kind: NodeKind) -> Self {
        match kind {
            NodeKind::Collection => DocumentKind::Collection,
            NodeKind::Folder | NodeKind::FlowFolder => DocumentKind::Folder,
            NodeKind::Request => DocumentKind::Request,
            NodeKind::Flow => DocumentKind::Flow,
        }
    }
}

impl DocumentKind {
    fn is_group(self) -> bool {
        matches!(self, DocumentKind::Collection | DocumentKind::Folder)
    }
}

/// `NodeDocument`: a node's editable bytes and `yaml`'s parse of them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeDocument {
    pub node_id: String,
    pub file: String,
    pub kind: DocumentKind,
    pub text: String,
    pub data: serde_json::Value,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RequestKindTag {
    #[serde(rename = "http-request")]
    Http,
    #[serde(rename = "grpc-request")]
    Grpc,
    #[serde(rename = "kafka-producer")]
    KafkaProducer,
    #[serde(rename = "kafka-consumer")]
    KafkaConsumer,
    #[serde(rename = "sql-request")]
    Sql,
}

/// `MutateOp`: one change to the tree, addressed by node id.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum MutateOp {
    CreateRequest {
        parent_id: String,
        name: String,
        kind: RequestKindTag,
        #[serde(default)]
        order: Option<f64>,
    },
    CreateFolder {
        parent_id: String,
        name: String,
        #[serde(default)]
        order: Option<f64>,
    },
    CreateCollection {
        name: String,
        #[serde(default)]
        order: Option<f64>,
    },
    CreateEnvironment {
        name: String,
        #[serde(default)]
        personal: Option<bool>,
    },
    /// An empty flow in `postman/flows`, or in the folder of flows `parent_id` names, in
    /// Postman's own shape.
    CreateFlow {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent_id: Option<String>,
    },
    DuplicateEnvironment {
        target_id: String,
        name: String,
        #[serde(default)]
        personal: bool,
    },
    Duplicate {
        target_id: String,
        #[serde(default)]
        order: Option<f64>,
    },
    Rename {
        target_id: String,
        name: String,
    },
    Move {
        target_id: String,
        parent_id: String,
        #[serde(default)]
        order: Option<f64>,
    },
    Delete {
        target_id: String,
    },
    /// A planned paste, written into `parent_id`; `name` overrides the plan's.
    ImportRequest {
        parent_id: String,
        plan: Box<ImportPlan>,
        #[serde(default)]
        name: Option<String>,
    },
    Reorder {
        order_by_id: IndexMap<String, f64>,
    },
}

/// `MutateResult`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MutateResult {
    pub node_id: Option<String>,
    pub revision: u64,
    /// Every flow and folder of flows whose id the change gave a new one, so a window can follow
    /// its tabs there (decision 116).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub moved: Vec<Moved>,
}

/// A node's id before and after a rename or a move.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Moved {
    pub from: String,
    pub to: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VariableScope {
    Environment,
    Collection,
    Globals,
}

/// `VariableWrite`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VariableWrite {
    pub scope: VariableScope,
    pub environment: Option<String>,
    pub at: Option<String>,
    pub key: String,
    pub value: String,
}

type Post = Arc<dyn Fn(HostPush) + Send + Sync>;
/// How the host reads the git overlay: [`read_git_status`], or a stand-in for a test that needs
/// a slow or a scripted git.
pub type GitReader = Arc<dyn Fn(&str) -> GitStatus + Send + Sync>;

/// What a host is built with besides its root and its post.
#[derive(Clone)]
pub struct HostOptions {
    /// The watcher's quiet period.
    pub debounce: Duration,
    pub git: GitReader,
}

impl Default for HostOptions {
    fn default() -> Self {
        HostOptions {
            debounce: DEFAULT_DEBOUNCE,
            git: Arc::new(read_git_status),
        }
    }
}

#[derive(Default)]
struct State {
    /// Shared so a read can keep using the catalog it started with after the lock is gone.
    catalog: Option<Arc<Catalog>>,
    /// The bytes this host last wrote to a path, so a watcher batch can tell its own writes
    /// from someone else's. Cleared by every batch.
    written: HashMap<String, String>,
    watch: Option<WorkspaceWatch>,
    disposed: bool,
}

struct Inner {
    root: String,
    post: Post,
    debounce: Duration,
    git: GitReader,
    state: Mutex<State>,
    git_generation: AtomicU64,
}

/// One workspace's engine. Cheap to clone; every clone is the same engine.
#[derive(Clone)]
pub struct EngineHost {
    inner: Arc<Inner>,
}

/// `resolveWithinRoot`: a node id as an absolute path, refusing anything outside the root.
pub fn resolve_within_root(root: &str, node_id: &str) -> Result<String, PremanError> {
    if node_id.is_empty() {
        return Err(usage("a node id is required", Vec::<String>::new()));
    }
    if let Some(personal) = path_for_personal_id(root, node_id)? {
        return Ok(personal);
    }
    if path::is_absolute(node_id) {
        return Err(usage(
            format!("\"{node_id}\" is not a node id"),
            ["node ids are relative to the workspace root"],
        ));
    }
    let absolute = path::resolve(&[root, node_id]);
    let step = path::relative(root, &absolute);
    if step.is_empty() || step == PARENT_SEGMENT || step.starts_with(&format!("{PARENT_SEGMENT}/"))
    {
        return Err(usage(
            format!("\"{node_id}\" is outside the workspace"),
            [format!("workspace root: {root}")],
        ));
    }
    Ok(absolute)
}

/// `yaml.parse(text)` as JSON, the `data` of a `NodeDocument`.
pub fn parsed(text: &str) -> Result<serde_json::Value, PremanError> {
    parse(text, Mode::Strict)
        .map(|v| v.to_json(&js::number))
        .map_err(PremanError::new)
}

fn collection_at(write: &VariableWrite) -> Result<&str, PremanError> {
    write.at.as_deref().ok_or_else(|| {
        usage(
            "a collection variable needs a request, folder or collection to belong to",
            Vec::<String>::new(),
        )
    })
}

fn chosen_environment(write: &VariableWrite) -> Result<&str, PremanError> {
    write.environment.as_deref().ok_or_else(|| {
        usage(
            "pick an environment before writing to it",
            Vec::<String>::new(),
        )
    })
}

fn apply_write(root: &str, write: &VariableWrite) -> Result<(), PremanError> {
    let (key, value) = (&write.key, &write.value);
    match write.scope {
        VariableScope::Collection => {
            write_collection_variable(root, collection_at(write)?, key, value)
        }
        VariableScope::Environment => {
            write_environment_value(root, chosen_environment(write)?, key, value)
        }
        VariableScope::Globals => write_globals_value(root, key, value),
    }
}

/// `write.key` removed from `from`, the layer named by `write`'s environment and `at`.
fn apply_removal(
    root: &str,
    from: VariableScope,
    write: &VariableWrite,
) -> Result<(), PremanError> {
    let key = &write.key;
    match from {
        VariableScope::Collection => remove_collection_variable(root, collection_at(write)?, key),
        VariableScope::Environment => {
            remove_environment_variable(root, chosen_environment(write)?, key)
        }
        VariableScope::Globals => remove_globals_value(root, key),
    }
}

fn matches_own_write(written: &HashMap<String, String>, changed: &str) -> bool {
    written
        .get(changed)
        .is_some_and(|expected| std::fs::read_to_string(changed).is_ok_and(|t| &t == expected))
}

impl EngineHost {
    /// `createEngineHost({ root, post })`. Nothing is read until the first question.
    pub fn new(root: &str, post: impl Fn(HostPush) + Send + Sync + 'static) -> EngineHost {
        EngineHost::with_debounce(root, DEFAULT_DEBOUNCE, post)
    }

    /// [`EngineHost::new`] with the watcher's quiet period, for tests that wait on it.
    pub fn with_debounce(
        root: &str,
        debounce: Duration,
        post: impl Fn(HostPush) + Send + Sync + 'static,
    ) -> EngineHost {
        EngineHost::with_options(
            root,
            HostOptions {
                debounce,
                ..HostOptions::default()
            },
            post,
        )
    }

    /// [`EngineHost::new`] with every option spelled out.
    pub fn with_options(
        root: &str,
        options: HostOptions,
        post: impl Fn(HostPush) + Send + Sync + 'static,
    ) -> EngineHost {
        EngineHost {
            inner: Arc::new(Inner {
                root: root.to_string(),
                post: Arc::new(post),
                debounce: options.debounce,
                git: options.git,
                state: Mutex::new(State::default()),
                git_generation: AtomicU64::new(0),
            }),
        }
    }

    pub fn root(&self) -> &str {
        &self.inner.root
    }

    fn lock(&self) -> Result<MutexGuard<'_, State>, PremanError> {
        let state = self.inner.state.lock().unwrap_or_else(|p| p.into_inner());
        if state.disposed {
            return Err(usage(
                format!("the engine for {} is closed", self.inner.root),
                Vec::<String>::new(),
            ));
        }
        Ok(state)
    }

    fn post(&self, push: HostPush) {
        (self.inner.post)(push);
    }

    fn start_watching(&self, state: &mut State) {
        let weak: Weak<Inner> = Arc::downgrade(&self.inner);
        let degraded = self.inner.post.clone();
        state.watch = Some(watch_workspace(
            &self.inner.root,
            &[personal_environments_dir_for(&self.inner.root)],
            self.inner.debounce,
            move |paths| {
                if let Some(inner) = weak.upgrade() {
                    let _ = EngineHost { inner }.reconcile(&paths);
                }
            },
            move |message| degraded(HostPush::Degraded(message)),
        ));
    }

    /// A personal environments directory made by this host is watched from then on.
    fn rewatch(&self, state: &mut State) {
        if state.watch.take().is_some() {
            self.start_watching(state);
        }
    }

    fn ensure_catalog(&self, state: &mut State) -> Result<Arc<Catalog>, PremanError> {
        if state.catalog.is_none() {
            state.catalog = Some(Arc::new(build_catalog(&self.inner.root)?));
            if state.watch.is_none() {
                self.start_watching(state);
            }
        }
        state
            .catalog
            .clone()
            .ok_or_else(|| PremanError::new("the catalog was not built"))
    }

    fn publish(&self, state: &mut State, next: Catalog) -> u64 {
        let revision = next.revision;
        state.catalog = Some(Arc::new(next.clone()));
        self.post(HostPush::Catalog(next));
        revision
    }

    /// `catalog`: built on the first call, which also starts the watcher.
    pub fn catalog(&self) -> Result<Catalog, PremanError> {
        self.shared_catalog().map(|catalog| (*catalog).clone())
    }

    /// The catalog in hand without copying it: what a run or a serializer reads.
    pub fn shared_catalog(&self) -> Result<Arc<Catalog>, PremanError> {
        let mut state = self.lock()?;
        self.ensure_catalog(&mut state)
    }

    /// `reconcile`: a watcher batch. The catalog and the git overlay follow every change; only
    /// `external-change` leaves out the files whose bytes are still what this host wrote.
    pub fn reconcile(&self, paths: &[String]) -> Result<(), PremanError> {
        let mut state = self.lock()?;
        let Some(prev) = state.catalog.clone() else {
            return Ok(());
        };
        let next = refresh_catalog(&prev, paths);
        let external: Vec<String> = paths
            .iter()
            .filter(|p| !matches_own_write(&state.written, p))
            .map(|p| node_id_for(&self.inner.root, p))
            .collect();
        state.written.clear();
        let next = next?;
        self.publish(&mut state, next);
        self.post(HostPush::ExternalChange(external));
        drop(state);
        self.schedule_git_status();
        Ok(())
    }

    fn schedule_git_status(&self) {
        let generation = self.inner.git_generation.fetch_add(1, Ordering::SeqCst) + 1;
        let weak = Arc::downgrade(&self.inner);
        std::thread::spawn(move || {
            std::thread::sleep(GIT_STATUS_DEBOUNCE);
            let Some(inner) = weak.upgrade() else { return };
            let current = || inner.git_generation.load(Ordering::SeqCst) == generation;
            if !current() {
                return;
            }
            // Read without the lock: git can take seconds, and a save must not wait on it.
            let status = (inner.git)(&inner.root);
            let state = inner.state.lock().unwrap_or_else(|p| p.into_inner());
            // A later batch scheduled a later read, whose answer is the one to show: this one
            // could land after it and paint an older tree.
            if !state.disposed && current() {
                (inner.post)(HostPush::GitStatus(status));
            }
        });
    }

    fn document_kind_for(
        &self,
        state: &mut State,
        node_id: &str,
        target: &str,
    ) -> Result<DocumentKind, PremanError> {
        if target.ends_with(REQUEST_SUFFIX) {
            return Ok(DocumentKind::Request);
        }
        if target.ends_with(ENVIRONMENT_SUFFIX) {
            return Ok(DocumentKind::Environment);
        }
        if is_flow_file(&self.inner.root, target) {
            return Ok(DocumentKind::Flow);
        }
        match self
            .ensure_catalog(state)?
            .nodes
            .iter()
            .find(|n| n.id == node_id)
        {
            Some(node) => Ok(node.kind.into()),
            None => Err(usage(
                format!("\"{node_id}\" is not a request, a group or an environment"),
                Vec::<String>::new(),
            )),
        }
    }

    fn locate(
        &self,
        state: &mut State,
        node_id: &str,
    ) -> Result<(String, DocumentKind), PremanError> {
        let target = resolve_within_root(&self.inner.root, node_id)?;
        let kind = self.document_kind_for(state, node_id, &target)?;
        let file = if kind.is_group() {
            definition_path_for(&target)
        } else {
            target
        };
        Ok((file, kind))
    }

    fn read_located(
        node_id: &str,
        file: String,
        kind: DocumentKind,
    ) -> Result<NodeDocument, PremanError> {
        let text = if kind.is_group() && !exists(&file) {
            String::new()
        } else {
            std::fs::read_to_string(&file)
                .map_err(|e| usage(format!("cannot read {node_id}"), [format!("Error: {e}")]))?
        };
        // A flow is JSON, which the engine reads itself: `data` is its parse, or null when it
        // does not parse, so the tab still opens on the text and says why.
        let data = if kind == DocumentKind::Flow {
            serde_json::from_str(&text).unwrap_or(serde_json::Value::Null)
        } else {
            parsed(&text)?
        };
        Ok(NodeDocument {
            node_id: node_id.to_string(),
            data,
            file,
            kind,
            text,
        })
    }

    /// `readNode`.
    pub fn read_node(&self, node_id: &str) -> Result<NodeDocument, PremanError> {
        let (file, kind) = self.locate(&mut *self.lock()?, node_id)?;
        Self::read_located(node_id, file, kind)
    }

    /// `writeNode`: field edits to a request or a group definition, answered with the re-read.
    pub fn write_node(
        &self,
        node_id: &str,
        edits: &[FieldEdit],
    ) -> Result<NodeDocument, PremanError> {
        let mut state = self.lock()?;
        let (file, kind) = self.locate(&mut state, node_id)?;
        match kind {
            DocumentKind::Environment => {
                return Err(usage(
                    "an environment is edited through its values, not through field edits",
                    Vec::<String>::new(),
                ));
            }
            DocumentKind::Flow => {
                return Err(usage(
                    "a flow is edited through flow edits, not through field edits",
                    Vec::<String>::new(),
                ));
            }
            DocumentKind::Request => mutate::edit_request_file(&file, edits)?,
            _ => mutate::edit_definition_file(&file, edits)?,
        }
        let document = Self::read_located(node_id, file.clone(), kind)?;
        state.written.insert(file, document.text.clone());
        Ok(document)
    }

    /// `writeText`: the raw YAML tab, refused when the result would not read.
    pub fn write_text(&self, node_id: &str, text: &str) -> Result<NodeDocument, PremanError> {
        let mut state = self.lock()?;
        let (file, kind) = self.locate(&mut state, node_id)?;
        mutate::replace_file_text(&file, text)?;
        let document = Self::read_located(node_id, file.clone(), kind)?;
        state.written.insert(file, document.text.clone());
        Ok(document)
    }

    /// A flow's text rewritten by `edit` under the write lock, answered with the re-read: the
    /// caller owns what the edit is (the canvas's splices), the host owns when and how it lands.
    pub fn edit_flow(
        &self,
        node_id: &str,
        edit: impl FnOnce(&str) -> Result<String, PremanError>,
    ) -> Result<NodeDocument, PremanError> {
        let mut state = self.lock()?;
        let (file, kind) = self.locate(&mut state, node_id)?;
        if kind != DocumentKind::Flow {
            return Err(usage(
                format!("\"{node_id}\" is not a flow"),
                ["flow edits apply to postman/flows/*.flow files"],
            ));
        }
        let text = std::fs::read_to_string(&file)
            .map_err(|e| usage(format!("cannot read {node_id}"), [format!("Error: {e}")]))?;
        let next = edit(&text)?;
        if next != text {
            write_file_atomic(&file, &next)?;
        }
        let document = Self::read_located(node_id, file.clone(), kind)?;
        state.written.insert(file, document.text.clone());
        Ok(document)
    }

    fn require_directory(&self, node_id: &str) -> Result<String, PremanError> {
        let target = resolve_within_root(&self.inner.root, node_id)?;
        if !is_dir(&target) {
            return Err(usage(
                format!("\"{node_id}\" is not a collection or folder"),
                Vec::<String>::new(),
            ));
        }
        Ok(target)
    }

    /// `postman/flows` or one of its folders (decision 116).
    fn holds_flows(&self, dir: &str) -> bool {
        require_flows_place(&self.inner.root, dir).is_ok()
    }

    /// Applies `op`, answering the file or directory it made or moved, and adding to `moved`
    /// every flow and folder of flows whose path it changed.
    fn apply_mutation(
        &self,
        state: &mut State,
        op: &MutateOp,
        moved: &mut Vec<(String, String)>,
    ) -> Result<Option<String>, PremanError> {
        let root = &self.inner.root;
        let within = |id: &str| resolve_within_root(root, id);
        Ok(match op {
            MutateOp::CreateRequest {
                parent_id,
                name,
                kind,
                order,
            } => {
                let kind = match kind {
                    RequestKindTag::Http => RequestKind::Http,
                    RequestKindTag::Grpc => RequestKind::Grpc,
                    RequestKindTag::KafkaProducer => RequestKind::KafkaProducer,
                    RequestKindTag::KafkaConsumer => RequestKind::KafkaConsumer,
                    RequestKindTag::Sql => RequestKind::Sql,
                };
                Some(mutate::create_request_file(
                    &self.require_directory(parent_id)?,
                    name,
                    kind,
                    *order,
                )?)
            }
            MutateOp::CreateFolder {
                parent_id, name, ..
            } if self.holds_flows(&within(parent_id)?) => {
                Some(create_flow_folder(root, &within(parent_id)?, name)?)
            }
            MutateOp::CreateFolder {
                parent_id,
                name,
                order,
            } => Some(mutate::create_folder(
                &self.require_directory(parent_id)?,
                name,
                *order,
            )?),
            MutateOp::CreateCollection { name, order } => {
                Some(mutate::create_collection(root, name, *order)?)
            }
            MutateOp::CreateEnvironment { name, personal } => {
                let personal = *personal == Some(true);
                let created = mutate::create_environment_file(root, name, personal)?;
                if personal {
                    self.rewatch(state);
                }
                Some(created)
            }
            MutateOp::CreateFlow { name, parent_id } => {
                let dir = match parent_id {
                    Some(parent_id) => {
                        let dir = within(parent_id)?;
                        require_flows_place(root, &dir)?;
                        Some(dir)
                    }
                    None => None,
                };
                Some(create_flow_file(root, dir.as_deref(), name)?)
            }
            MutateOp::DuplicateEnvironment {
                target_id,
                name,
                personal,
            } => {
                let created =
                    mutate::duplicate_environment_file(root, &within(target_id)?, name, *personal)?;
                if *personal {
                    self.rewatch(state);
                }
                Some(created)
            }
            MutateOp::Duplicate { target_id, order } => {
                let target = within(target_id)?;
                if is_flow_file(root, &target) {
                    Some(duplicate_flow_file(&target)?)
                } else {
                    Some(mutate::duplicate_request_file(&target, *order)?)
                }
            }
            MutateOp::Rename { target_id, name } => {
                let target = within(target_id)?;
                if is_flow_file(root, &target) || is_flow_folder(root, &target) {
                    let placed = rename_flow_node(root, &target, name)?;
                    moved.extend(placed.moved);
                    Some(placed.path)
                } else {
                    Some(mutate::rename_node(&target, name)?)
                }
            }
            MutateOp::Move {
                target_id,
                parent_id,
                ..
            } if is_flow_file(root, &within(target_id)?)
                || is_flow_folder(root, &within(target_id)?) =>
            {
                let target = within(target_id)?;
                let into = within(parent_id)?;
                if !self.holds_flows(&into) {
                    let what = if is_flow_file(root, &target) {
                        "a flow"
                    } else {
                        "a folder of flows"
                    };
                    return Err(PremanError::new(format!("{target_id} is {what}"))
                        .with_details([FLOW_STAYS]));
                }
                let placed = move_flow_node(root, &target, &into)?;
                moved.extend(placed.moved);
                Some(placed.path)
            }
            MutateOp::Move { parent_id, .. } if self.holds_flows(&within(parent_id)?) => {
                return Err(usage(
                    format!("\"{parent_id}\" holds flows"),
                    ["only flows and their folders go in postman/flows"],
                ));
            }
            MutateOp::Move {
                target_id,
                parent_id,
                order,
            } => Some(mutate::move_node(
                &within(target_id)?,
                &self.require_directory(parent_id)?,
                *order,
            )?),
            MutateOp::Delete { target_id } => {
                mutate::delete_node(&within(target_id)?)?;
                None
            }
            MutateOp::ImportRequest {
                parent_id,
                plan,
                name,
            } => Some(apply_import_plan(
                root,
                &self.require_directory(parent_id)?,
                plan,
                name.as_deref(),
            )?),
            MutateOp::Reorder { order_by_id } => {
                // `reorderSiblings` takes a group by its directory and finds the definition
                // itself. The TypeScript host hands it the definition's path instead, which
                // `reorderSiblings` then nests a second time; the port passes the directory.
                let order_by_file = order_by_id
                    .iter()
                    .map(|(id, order)| Ok((within(id)?, *order)))
                    .collect::<Result<Vec<_>, PremanError>>()?;
                mutate::reorder_siblings(&order_by_file)?;
                None
            }
        })
    }

    /// `planImport`: what importing `text` into `parent_id` would write, without writing it.
    pub fn plan_import(
        &self,
        text: &str,
        format: Option<CommandFormat>,
        parent_id: Option<&str>,
    ) -> Result<ImportPlan, PremanError> {
        let parent_dir = parent_id.map(|id| self.require_directory(id)).transpose()?;
        plan_import(&PlanImportArgs {
            root: self.inner.root.clone(),
            text: text.to_owned(),
            format,
            parent_dir,
        })
    }

    /// `mutate`: apply one tree change, then rebuild and push the catalog.
    pub fn mutate(&self, op: &MutateOp) -> Result<MutateResult, PremanError> {
        let mut state = self.lock()?;
        let mut moved = Vec::new();
        let created = self.apply_mutation(&mut state, op, &mut moved)?;
        let next = build_catalog(&self.inner.root)?;
        let revision = self.publish(&mut state, next);
        let root = &self.inner.root;
        Ok(MutateResult {
            node_id: created.map(|c| node_id_for(root, &c)),
            revision,
            moved: moved
                .iter()
                .map(|(from, to)| Moved {
                    from: node_id_for(root, from),
                    to: node_id_for(root, to),
                })
                .collect(),
        })
    }

    /// `writeVariable`: one value written, answered with the re-read view.
    pub fn write_variable(&self, write: &VariableWrite) -> Result<VariableView, PremanError> {
        let _state = self.lock()?;
        let root = &self.inner.root;
        apply_write(root, write)?;
        read_variables(root, write.environment.as_deref(), write.at.as_deref())
    }

    /// A write outside the catalog (`.postman/connections.yaml`, an environment's file), made
    /// under the same lock as every other write so two never interleave.
    pub fn locked_write<T>(
        &self,
        write: impl FnOnce(&str) -> Result<T, PremanError>,
    ) -> Result<T, PremanError> {
        let _state = self.lock()?;
        write(&self.inner.root)
    }

    /// `write` applied, then its key removed from `from`, answered with the re-read view. The
    /// write goes first: a removal that fails leaves the value in both layers, never in none.
    pub fn move_variable(
        &self,
        write: &VariableWrite,
        from: VariableScope,
    ) -> Result<VariableView, PremanError> {
        let _state = self.lock()?;
        let root = &self.inner.root;
        apply_write(root, write)?;
        apply_removal(root, from, write)?;
        read_variables(root, write.environment.as_deref(), write.at.as_deref())
    }

    /// `variables`.
    pub fn variables(
        &self,
        environment: Option<&str>,
        at: Option<&str>,
    ) -> Result<VariableView, PremanError> {
        drop(self.lock()?);
        read_variables(&self.inner.root, environment, at)
    }

    /// `preview`.
    pub fn preview(
        &self,
        text: &str,
        environment: Option<&str>,
        at: Option<&str>,
        source: &mut dyn DynamicSource,
    ) -> Result<TextPreview, PremanError> {
        drop(self.lock()?);
        preview_text(&self.inner.root, environment, text, at, source)
    }

    /// `preview` for each of `texts`, in order.
    pub fn preview_many(
        &self,
        texts: &[String],
        environment: Option<&str>,
        at: Option<&str>,
        source: &mut dyn DynamicSource,
    ) -> Result<Vec<TextPreview>, PremanError> {
        drop(self.lock()?);
        preview_texts(&self.inner.root, environment, texts, at, source)
    }

    /// `grep`, over the catalog in hand when it started.
    pub fn grep(&self, query: &str, limit: Option<usize>) -> Result<GrepResult, PremanError> {
        let catalog = self.shared_catalog()?;
        Ok(grep_workspace(&catalog, query, limit))
    }

    /// `git-status`, read outside the lock.
    pub fn git_status(&self) -> Result<GitStatus, PremanError> {
        drop(self.lock()?);
        Ok((self.inner.git)(&self.inner.root))
    }

    /// `dispose`: stops the watcher; every later call is refused.
    pub fn dispose(&self) {
        let mut state = self.inner.state.lock().unwrap_or_else(|p| p.into_inner());
        state.disposed = true;
        state.watch = None;
    }
}
