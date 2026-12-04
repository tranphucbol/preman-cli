//! An agent's drafts (record 100): requests an agent created and edits it made to existing ones,
//! kept in the app's profile until the user saves them into the collection or discards them.

use serde::{Deserialize, Serialize};

use crate::CatalogNode;

/// The shell's push of one workspace's drafts, whole, after every change.
pub const SCRATCH_EVENT: &str = "scratch";

/// One draft: the YAML an agent wrote, held outside the workspace.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScratchItem {
    /// The request the draft stands in for, or the id a new request takes once saved.
    pub node_id: String,
    /// Set for a request no file holds yet: its row, under the group it will be saved to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<CatalogNode>,
    /// The agent that wrote it, as it named itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client: Option<String>,
    /// Milliseconds since the epoch of the last write.
    pub at: u64,
    pub text: String,
}

impl ScratchItem {
    /// A request no file holds yet, as opposed to an edit of one that exists.
    pub fn is_new(&self) -> bool {
        self.node.is_some()
    }
}

/// [`SCRATCH_EVENT`]'s payload.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScratchList {
    pub root: String,
    pub items: Vec<ScratchItem>,
}

/// The catalog's rows with each new draft's row put after the last row under its group, where
/// it will be saved. A draft whose group is gone has no place and is left out; one a file now
/// holds is the file's row.
pub fn merge(nodes: &mut Vec<CatalogNode>, items: &[ScratchItem]) {
    for item in items {
        let Some(node) = &item.node else { continue };
        if nodes.iter().any(|row| row.id == node.id) {
            continue;
        }
        let Some(parent) = node
            .parent_id
            .as_deref()
            .and_then(|parent| nodes.iter().position(|row| row.id == parent))
        else {
            continue;
        };
        let depth = nodes[parent].depth;
        let mut at = parent + 1;
        while at < nodes.len() && nodes[at].depth > depth {
            at += 1;
        }
        let mut node = node.clone();
        node.depth = depth + 1;
        nodes.insert(at, node);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CatalogNodeKind, ORDER_ABSENT};

    fn row(id: &str, kind: CatalogNodeKind, parent: Option<&str>, depth: u32) -> CatalogNode {
        CatalogNode {
            id: id.to_owned(),
            kind,
            name: id.rsplit('/').next().unwrap_or(id).to_owned(),
            file: format!("/ws/{id}"),
            parent_id: parent.map(str::to_owned),
            depth,
            order: ORDER_ABSENT,
            protocol: None,
            label: None,
            auth: None,
        }
    }

    fn draft(id: &str, parent: &str) -> ScratchItem {
        ScratchItem {
            node_id: id.to_owned(),
            node: Some(row(id, CatalogNodeKind::Request, Some(parent), 0)),
            client: None,
            at: 0,
            text: String::new(),
        }
    }

    #[test]
    fn given_a_new_draft_when_merged_then_it_is_the_last_row_under_its_group() {
        let mut nodes = vec![
            row("c", CatalogNodeKind::Collection, None, 0),
            row("c/f", CatalogNodeKind::Folder, Some("c"), 1),
            row("c/f/A", CatalogNodeKind::Request, Some("c/f"), 2),
            row("c/B", CatalogNodeKind::Request, Some("c"), 1),
            row("d", CatalogNodeKind::Collection, None, 0),
        ];
        merge(
            &mut nodes,
            &[draft("c/f/New", "c/f"), draft("gone/X", "gone"), draft("c/B", "c")],
        );
        let ids: Vec<(&str, u32)> = nodes.iter().map(|n| (n.id.as_str(), n.depth)).collect();
        assert_eq!(
            ids,
            [("c", 0), ("c/f", 1), ("c/f/A", 2), ("c/f/New", 2), ("c/B", 1), ("d", 0)]
        );
    }

    #[test]
    fn given_an_edit_when_serialized_then_it_carries_no_row() {
        let item = ScratchItem {
            node_id: "postman/collections/a/B.request.yaml".to_owned(),
            node: None,
            client: Some("Claude Code".to_owned()),
            at: 7,
            text: "$kind: http-request\n".to_owned(),
        };
        let text = serde_json::to_string(&item).unwrap();
        assert_eq!(
            text,
            r#"{"nodeId":"postman/collections/a/B.request.yaml","client":"Claude Code","at":7,"text":"$kind: http-request\n"}"#
        );
        assert_eq!(serde_json::from_str::<ScratchItem>(&text).unwrap(), item);
        assert!(!item.is_new());
    }
}
