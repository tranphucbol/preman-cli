//! The messages between the engine and the window that the sidebar and the tab strip read, as
//! serde types whose JSON is byte for byte what `packages/desktop/src/engine/protocol.ts` and
//! `packages/core/src/api/catalog.ts` write: field names, field order, which optional fields are
//! left out rather than `null`, and numbers that print as the integers JavaScript prints.
//!
//! Mirrored: the catalog (`Catalog`, `CatalogNode`, `SnapshotEnvironment` and their enums), git
//! status, the mutations a sidebar plans (`MutateOp`, `MutateResult`), `EngineError`, a session's
//! tab (`SessionTab`) and the ordering constants. Not mirrored: requests, runs, documents and
//! streams, which nothing in front of an engine reads yet.

use serde::{Deserialize, Serialize, Serializer};
use std::collections::BTreeMap;

mod intent;
#[cfg(feature = "sample")]
pub mod sample;

pub use intent::Intent;

/// The gap left between neighbours, so a drop between two of them writes one file.
pub const ORDER_STEP: f64 = 1000.0;
/// What a node without an `order:` sorts as: JavaScript's `Number.MAX_SAFE_INTEGER`.
pub const ORDER_ABSENT: f64 = 9_007_199_254_740_991.0;
/// A group's own file, relative to its directory; git reports a group's change against it.
pub const GROUP_DEFINITION_SUFFIX: &str = "/.resources/definition.yaml";
/// The editor's sub-tabs, in the order the editor shows them.
pub const SUB_TABS: [&str; 8] = [
    "params",
    "auth",
    "headers",
    "body",
    "scripts",
    "settings",
    "variables",
    "yaml",
];
/// The sub-tab a request opens on.
pub const DEFAULT_SUB_TAB: &str = "body";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CatalogNodeKind {
    Collection,
    Folder,
    Request,
}

impl CatalogNodeKind {
    /// A collection or a folder: something that holds other nodes.
    pub fn is_group(self) -> bool {
        self != Self::Request
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CatalogProtocol {
    Http,
    Grpc,
    /// A request kind preman does not run, such as a websocket; listed so the tree is complete.
    Unsupported,
}

/// One row of the tree: a collection, a folder or a request, in the order the tree shows them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogNode {
    /// The file or directory relative to the workspace root, with `/` separators.
    pub id: String,
    pub kind: CatalogNodeKind,
    pub name: String,
    /// Absolute.
    pub file: String,
    pub parent_id: Option<String>,
    pub depth: u32,
    /// `ORDER_ABSENT` when the file names none.
    #[serde(serialize_with = "number")]
    pub order: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<CatalogProtocol>,
    /// The HTTP method, or the gRPC method's last segment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// The declared `auth.type`, trimmed and lowercased; absent when the file declares none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotEnvironment {
    pub id: String,
    pub name: String,
    pub file: String,
    pub keys: Vec<String>,
    pub personal: bool,
}

/// Everything the sidebar shows, sent whole on open and after every change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Catalog {
    pub root: String,
    pub revision: u64,
    pub workspace_id: Option<String>,
    pub environments: Vec<SnapshotEnvironment>,
    pub specs: Vec<String>,
    pub nodes: Vec<CatalogNode>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GitFileStatus {
    Modified,
    Added,
    Deleted,
    Renamed,
    Untracked,
    Conflicted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitStatus {
    pub repository: bool,
    pub branch: Option<String>,
    /// Workspace-relative path to its status; a BTreeMap so the JSON is stable.
    pub files: BTreeMap<String, GitFileStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RequestKind {
    HttpRequest,
    GrpcRequest,
}

/// What a tab holds: a catalog node or an environment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DocumentKind {
    Collection,
    Folder,
    Request,
    Environment,
}

impl From<CatalogNodeKind> for DocumentKind {
    fn from(kind: CatalogNodeKind) -> Self {
        match kind {
            CatalogNodeKind::Collection => Self::Collection,
            CatalogNodeKind::Folder => Self::Folder,
            CatalogNodeKind::Request => Self::Request,
        }
    }
}

/// A change to the workspace's files the engine makes on the window's behalf.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum MutateOp {
    CreateRequest {
        parent_id: String,
        name: String,
        kind: RequestKind,
        #[serde(default, skip_serializing_if = "Option::is_none", with = "optional")]
        order: Option<f64>,
    },
    CreateFolder {
        parent_id: String,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none", with = "optional")]
        order: Option<f64>,
    },
    CreateCollection {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none", with = "optional")]
        order: Option<f64>,
    },
    Duplicate {
        target_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none", with = "optional")]
        order: Option<f64>,
    },
    Rename {
        target_id: String,
        name: String,
    },
    Move {
        target_id: String,
        parent_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none", with = "optional")]
        order: Option<f64>,
    },
    Delete {
        target_id: String,
    },
    /// New `order:` values, written in one pass; a BTreeMap so the JSON is stable.
    Reorder {
        #[serde(with = "orders")]
        order_by_id: BTreeMap<String, f64>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MutateResult {
    pub node_id: Option<String>,
    pub revision: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineError {
    pub message: String,
    pub details: Vec<String>,
    pub exit_code: i32,
}

/// A tab as the session file stores it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionTab {
    pub node_id: String,
    pub sub_tab: Option<String>,
}

/// JavaScript has one number type and prints `1000`, where serde_json prints an `f64` as
/// `1000.0`; an integral value goes out as an integer so the JSON matches.
fn number<S: Serializer>(value: &f64, serializer: S) -> Result<S::Ok, S::Error> {
    if value.fract() == 0.0 && value.abs() <= ORDER_ABSENT {
        #[expect(clippy::cast_possible_truncation, reason = "integral and within ±2^53, so exact")]
        serializer.serialize_i64(*value as i64)
    } else {
        serializer.serialize_f64(*value)
    }
}

mod optional {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(value: &Option<f64>, serializer: S) -> Result<S::Ok, S::Error> {
        match value {
            Some(value) => super::number(value, serializer),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<f64>, D::Error> {
        Option::<f64>::deserialize(deserializer)
    }
}

mod orders {
    use serde::ser::SerializeMap;
    use serde::{Deserialize, Deserializer, Serializer};
    use std::collections::BTreeMap;

    struct Number(f64);

    impl serde::Serialize for Number {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            super::number(&self.0, serializer)
        }
    }

    pub fn serialize<S: Serializer>(value: &BTreeMap<String, f64>, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(value.len()))?;
        for (id, order) in value {
            map.serialize_entry(id, &Number(*order))?;
        }
        map.end()
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<BTreeMap<String, f64>, D::Error> {
        BTreeMap::deserialize(deserializer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURES: [&str; 3] = [
        include_str!("../fixtures/ws.catalog.json"),
        include_str!("../fixtures/http-ws.catalog.json"),
        include_str!("../fixtures/big.catalog.json"),
    ];

    #[test]
    fn given_build_catalog_output_when_round_tripped_then_bytes_are_identical() {
        for text in FIXTURES {
            let catalog: Catalog = serde_json::from_str(text).unwrap();
            assert_eq!(serde_json::to_string(&catalog).unwrap(), text.trim_end());
        }
    }

    #[test]
    fn given_the_fixture_workspace_when_read_then_optional_fields_land() {
        let catalog: Catalog = serde_json::from_str(FIXTURES[0]).unwrap();
        let legacy = catalog.nodes.iter().find(|node| node.name == "Legacy Http").unwrap();
        assert_eq!(legacy.protocol, Some(CatalogProtocol::Unsupported));
        assert_eq!(legacy.label, None);
        assert_eq!(catalog.nodes[0].order, ORDER_ABSENT);
        assert_eq!(catalog.nodes[0].parent_id, None);
        let http: Catalog = serde_json::from_str(FIXTURES[1]).unwrap();
        assert!(http.nodes.iter().any(|node| node.auth.as_deref() == Some("bearer")));
    }

    #[test]
    fn given_mutations_when_serialized_then_they_match_the_typescript_shape() {
        let reorder = MutateOp::Reorder {
            order_by_id: BTreeMap::from([("a".to_owned(), 1500.0), ("b".to_owned(), 2.5)]),
        };
        assert_eq!(
            serde_json::to_string(&reorder).unwrap(),
            r#"{"op":"reorder","orderById":{"a":1500,"b":2.5}}"#
        );
        let moved = MutateOp::Move {
            target_id: "x".to_owned(),
            parent_id: "y".to_owned(),
            order: None,
        };
        assert_eq!(
            serde_json::to_string(&moved).unwrap(),
            r#"{"op":"move","targetId":"x","parentId":"y"}"#
        );
        let created = MutateOp::CreateRequest {
            parent_id: "p".to_owned(),
            name: "New".to_owned(),
            kind: RequestKind::GrpcRequest,
            order: Some(3000.0),
        };
        let text = serde_json::to_string(&created).unwrap();
        assert_eq!(
            text,
            r#"{"op":"create-request","parentId":"p","name":"New","kind":"grpc-request","order":3000}"#
        );
        assert_eq!(serde_json::from_str::<MutateOp>(&text).unwrap(), created);
    }

    #[test]
    fn given_git_status_when_read_then_statuses_parse() {
        let text = r#"{"repository":true,"branch":"main","files":{"a.request.yaml":"modified","b":"untracked"}}"#;
        let status: GitStatus = serde_json::from_str(text).unwrap();
        assert_eq!(status.files["a.request.yaml"], GitFileStatus::Modified);
        assert_eq!(serde_json::to_string(&status).unwrap(), text);
    }
}
