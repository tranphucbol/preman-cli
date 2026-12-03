//! What the Manage protos overlay, the command aside and the runner's export read: core's
//! `api/specs.ts` views and plans, `api/command.ts`'s `CommandPlan`, and `RunReportText`. Their
//! JSON is core's, field for field; a plan travels back to the engine as it came.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// One `resources.yaml` declaration and where it lands on this machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeclaredSpec {
    /// Exactly as written in `resources.yaml`.
    pub declared: String,
    pub path: String,
    pub exists: bool,
    /// The shared link it is reached through, when it is on one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// Which root answered: `link`, `own-checkout` or `both`.
    pub via: String,
    /// The declaration it gets without its link, when its file is in the workspace's own
    /// checkout: what Unlink writes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relative: Option<String>,
}

/// An include dir `.postman/preman.yaml` declares and where it lands on this machine (record
/// 090).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncludeDir {
    /// Exactly as written in `preman.yaml`: what Remove names.
    pub declared: String,
    pub path: String,
    pub exists: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
}

/// A shared link: `target` absent for a real directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkView {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    pub resolves: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpecsView {
    pub root: String,
    pub resources_path: String,
    pub shared_root: String,
    pub specs: Vec<DeclaredSpec>,
    pub links: Vec<LinkView>,
    pub unresolved_links: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub own_checkout: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub include_dirs: Vec<IncludeDir>,
}

impl SpecsView {
    /// Core's `SpecsView::checkout`: the repository the workspace is in, or the workspace.
    pub fn checkout(&self) -> &str {
        self.own_checkout.as_deref().unwrap_or(&self.root)
    }

    /// Core's `SpecsView::in_workspace`: declared without a link, and in the workspace's own
    /// checkout, so a teammate's clone resolves it the same way (record 087).
    pub fn in_workspace(&self, spec: &DeclaredSpec) -> bool {
        let checkout = self.checkout().trim_end_matches(['/', '\\']);
        spec.link.is_none()
            && spec
                .path
                .strip_prefix(checkout)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/') || rest.starts_with('\\'))
    }
}

/// How a declared spec stands: core's `proto_health::SpecState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SpecState {
    Ok,
    Failed,
    Missing,
}

/// One directory a spec's imports resolve from; `bundled` for the google protos preman ships.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportRoot {
    pub path: String,
    pub bundled: bool,
    /// Not on disk: a declared include dir whose link this machine lacks.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub missing: bool,
}

/// A request whose `schema.location` reads the spec.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpecUser {
    pub node_id: String,
    pub name: String,
}

/// One declared spec's health: whether it compiles, what it gives and who reads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpecHealth {
    pub spec: String,
    pub state: SpecState,
    pub methods: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    /// The proto chip's failure: the same error, in the same shape, wherever a proto fails.
    pub failure: Option<crate::SchemaFailure>,
    pub import_roots: Vec<ImportRoot>,
    pub used_by: Vec<SpecUser>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LinkAction {
    Reuse,
    Create,
    Repoint,
    Conflict,
}

impl LinkAction {
    /// The word the review shows beside a link, as the TypeScript prints the action.
    pub fn label(self) -> &'static str {
        match self {
            Self::Reuse => "reuse",
            Self::Create => "create",
            Self::Repoint => "repoint",
            Self::Conflict => "conflict",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlannedLink {
    pub name: String,
    pub target: String,
    pub action: LinkAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub existing_target: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlannedSpec {
    pub source: String,
    pub declared: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaces: Option<String>,
    pub duplicate: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load_error: Option<String>,
    /// Declared relative to the workspace's own checkout, with no link (record 087).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub in_workspace: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpecPlan {
    pub shared_root: String,
    pub links: Vec<PlannedLink>,
    pub entries: Vec<PlannedSpec>,
    pub conflicts: Vec<String>,
}

/// A decision a plan cannot make: link under another name, or move the existing link.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkOverride {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub repoint: bool,
}

/// Overrides keyed by the link name the plan derived.
pub type LinkOverrides = BTreeMap<String, LinkOverride>;

/// A field the command cannot carry, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unexpressed {
    pub field: String,
    pub reason: String,
}

/// A secret the command spells out; `scope` is a variable scope or `auth`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Revealed {
    pub name: String,
    pub scope: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CommandFormat {
    Curl,
    Grpcurl,
}

/// One request as the `curl` or `grpcurl` that would send it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandPlan {
    pub format: CommandFormat,
    pub kind: String,
    pub words: Vec<String>,
    pub command: String,
    pub unexpressed: Vec<Unexpressed>,
    pub revealed: Vec<Revealed>,
    pub warnings: Vec<String>,
}

/// The formats a finished run exports as: core's reporters, nothing of the app's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReportFormat {
    Json,
    Junit,
}

impl ReportFormat {
    pub const ALL: [Self; 2] = [Self::Json, Self::Junit];

    /// The file extension a saved report gets.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Junit => "xml",
        }
    }
}

/// The bytes a reporter would have written, with a file name to offer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunReportText {
    pub format: ReportFormat,
    pub text: String,
    pub suggested_name: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_core_shaped_json_when_read_then_it_writes_back_the_same_bytes() {
        let plan = r#"{"sharedRoot":"/s","links":[{"name":"a","target":"/x","action":"conflict","existingTarget":"/y"}],"entries":[{"source":"/x/a.proto","declared":"/s/a/a.proto","link":"a","duplicate":false}],"conflicts":["a"]}"#;
        let read: SpecPlan = serde_json::from_str(plan).unwrap();
        assert_eq!(serde_json::to_string(&read).unwrap(), plan);
        let view = r#"{"root":"/w","resourcesPath":"/w/.postman/resources.yaml","sharedRoot":"/s","specs":[{"declared":"a.proto","path":"/w/a.proto","exists":true,"via":"own-checkout"}],"links":[{"name":"a","resolves":false}],"unresolvedLinks":["a"]}"#;
        let read: SpecsView = serde_json::from_str(view).unwrap();
        assert_eq!(serde_json::to_string(&read).unwrap(), view);
    }

    #[test]
    fn given_core_shaped_health_when_read_then_it_writes_back_the_same_bytes() {
        let health = r#"[{"spec":"/w/a.proto","state":"failed","methods":0,"failure":{"message":"failed to load /w/a.proto: line 4, column 22: expected a field","details":[],"location":{"file":"/w/a.proto","line":4,"column":22}},"importRoots":[{"path":"/w","bundled":false},{"path":"/b","bundled":true}],"usedBy":[{"nodeId":"n1","name":"Echo"}]},{"spec":"/w/b.proto","state":"ok","methods":2,"importRoots":[],"usedBy":[]}]"#;
        let read: Vec<SpecHealth> = serde_json::from_str(health).unwrap();
        assert_eq!(read[0].state, SpecState::Failed);
        assert_eq!(serde_json::to_string(&read).unwrap(), health);
    }

    #[test]
    fn given_declared_include_dirs_when_read_then_they_and_a_missing_root_write_back_the_same_bytes() {
        let view = r#"{"root":"/w","resourcesPath":"/w/.postman/resources.yaml","sharedRoot":"/s","specs":[],"links":[],"unresolvedLinks":["x"],"includeDirs":[{"declared":"../vendor/protos","path":"/w/vendor/protos","exists":true},{"declared":"/s/x/proto","path":"/s/x/proto","exists":false,"link":"x"}]}"#;
        let read: SpecsView = serde_json::from_str(view).unwrap();
        assert_eq!(read.include_dirs.len(), 2);
        assert_eq!(serde_json::to_string(&read).unwrap(), view);
        let health = r#"[{"spec":"/w/a.proto","state":"ok","methods":1,"importRoots":[{"path":"/s/x/proto","bundled":false,"missing":true}],"usedBy":[]}]"#;
        let read: Vec<SpecHealth> = serde_json::from_str(health).unwrap();
        assert!(read[0].import_roots[0].missing);
        assert_eq!(serde_json::to_string(&read).unwrap(), health);
    }

    #[test]
    fn given_an_override_when_written_then_an_unset_repoint_is_left_out() {
        let name = LinkOverride {
            name: Some("a-2".into()),
            repoint: false,
        };
        assert_eq!(serde_json::to_string(&name).unwrap(), r#"{"name":"a-2"}"#);
        let repoint = LinkOverride {
            name: None,
            repoint: true,
        };
        assert_eq!(serde_json::to_string(&repoint).unwrap(), r#"{"repoint":true}"#);
    }

    #[test]
    fn given_an_in_workspace_entry_when_read_then_it_writes_back_the_same_bytes() {
        let plan = r#"{"sharedRoot":"/s","links":[],"entries":[{"source":"/w/p/a.proto","declared":"../p/a.proto","duplicate":false,"inWorkspace":true}],"conflicts":[]}"#;
        let read: SpecPlan = serde_json::from_str(plan).unwrap();
        assert!(read.entries[0].in_workspace);
        assert_eq!(serde_json::to_string(&read).unwrap(), plan);
    }

    #[test]
    fn given_specs_with_and_without_links_when_asked_then_only_unlinked_ones_in_the_checkout_are_in_the_workspace() {
        let view = r#"{"root":"/w","resourcesPath":"/w/.postman/resources.yaml","sharedRoot":"/s","specs":[{"declared":"../p/a.proto","path":"/w/p/a.proto","exists":true,"via":"link"},{"declared":"/s/x/b.proto","path":"/w/p/b.proto","exists":true,"link":"x","via":"link"},{"declared":"../../wx/c.proto","path":"/wx/c.proto","exists":true,"via":"link"}],"links":[],"unresolvedLinks":[]}"#;
        let view: SpecsView = serde_json::from_str(view).unwrap();
        let places: Vec<bool> = view.specs.iter().map(|s| view.in_workspace(s)).collect();
        assert_eq!(places, [true, false, false]);
    }
}
