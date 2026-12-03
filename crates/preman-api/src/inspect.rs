//! Port of `api/inspect.ts`: a workspace read once and returned as data, behind the CLI `list`.

use preman_errors::PremanError;
use preman_workspace::collections::list_requests;
use preman_workspace::discover::require_workspace;
use preman_workspace::environments::list_environments;
use preman_workspace::paths::node_id_for;
use preman_workspace::resources::load_resources;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SnapshotRequest {
    pub path: String,
    pub name: String,
    pub kind: String,
    pub file: String,
    /// Kept separate from `path` so a caller can group without re-parsing it.
    pub collection: String,
    pub folders: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SnapshotEnvironment {
    /// The environment's `node_id_for` path, the same string a mutation reports having created.
    pub id: String,
    pub name: String,
    pub file: String,
    pub keys: Vec<String>,
    /// Kept outside the checkout, under the user's config directory, and never committed.
    pub personal: bool,
}

/// Everything an interface needs to describe a workspace without reading it again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSnapshot {
    pub root: String,
    pub workspace_id: Option<String>,
    pub requests: Vec<SnapshotRequest>,
    pub environments: Vec<SnapshotEnvironment>,
    pub specs: Vec<String>,
    pub include_dirs: Vec<String>,
}

/// `describeWorkspace`.
pub fn describe_workspace(dir: &str) -> Result<WorkspaceSnapshot, PremanError> {
    let ws = require_workspace(dir)?;
    let resources = load_resources(&ws)?;
    let requests = list_requests(&ws)?
        .into_iter()
        .map(|request| SnapshotRequest {
            path: request.path,
            name: request.name,
            kind: request.kind,
            file: request.file_path,
            collection: request.collection,
            folders: request.folders,
        })
        .collect();
    let environments = list_environments(&ws)?
        .into_iter()
        .map(|environment| SnapshotEnvironment {
            id: node_id_for(&ws.root, &environment.file_path),
            keys: environment.values.keys().cloned().collect(),
            name: environment.name,
            file: environment.file_path,
            personal: environment.personal,
        })
        .collect();
    Ok(WorkspaceSnapshot {
        root: ws.root,
        workspace_id: resources.workspace_id,
        requests,
        environments,
        specs: resources.specs,
        // The derived dirs, then the declared ones that are not among them, in the order a
        // proto is compiled with them.
        include_dirs: resources
            .include_dirs
            .into_iter()
            .chain(resources.declared_include_dirs)
            .collect::<indexmap::IndexSet<_>>()
            .into_iter()
            .collect(),
    })
}
