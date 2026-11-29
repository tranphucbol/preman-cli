//! Where a new request or folder goes when the click that asked for one named no folder: the `+`
//! in the tab row, which puts its guess in a picker where it can be corrected. Port of
//! `model/destination.ts`.

#![allow(dead_code, reason = "the panes that read it land in the same round")]

use protocol::CatalogNode;
use std::collections::HashMap;

/// One row of the destination picker: plain data, so the dialog learns nothing about a catalog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Destination {
    pub id: String,
    pub label: String,
}

/// The workspace root, a destination with no node behind it. Angle brackets so no node id, which
/// is a sanitised workspace-relative path, can ever spell it.
pub const ROOT_DESTINATION_ID: &str = "<root>";

/// The picker answers "inside what", and the workspace is the one answer inside nothing.
const ROOT_DESTINATION_LABEL: &str = "Workspace root";

/// Non-breaking spaces: leading ordinary spaces collapse to nothing in HTML text.
const DEPTH_INDENT: &str = "\u{a0}\u{a0}";

/// The root, then every collection and folder in tree order, with depth rendered into the label so
/// two folders named `v2` under different collections are not the same row twice.
pub fn group_destinations(nodes: &[CatalogNode]) -> Vec<Destination> {
    let root = Destination {
        id: ROOT_DESTINATION_ID.to_owned(),
        label: ROOT_DESTINATION_LABEL.to_owned(),
    };
    std::iter::once(root)
        .chain(
            nodes
                .iter()
                .filter(|node| node.kind.is_group())
                .map(|node| Destination {
                    id: node.id.clone(),
                    label: format!("{}{}", DEPTH_INDENT.repeat(node.depth as usize + 1), node.name),
                }),
        )
        .collect()
}

/// The folder a new request defaults into: the active tab's, then the selection's, then the root.
/// Never the first collection: that would invent a destination the user never looked at.
pub fn default_destination(
    nodes: &[CatalogNode],
    active_tab_node_id: Option<&str>,
    selected_id: Option<&str>,
) -> String {
    let by_id: HashMap<&str, &CatalogNode> = nodes.iter().map(|node| (node.id.as_str(), node)).collect();
    let folder_of = |node: &CatalogNode| {
        if node.kind.is_group() {
            Some(node.id.clone())
        } else {
            node.parent_id.clone()
        }
    };

    if let Some(folder) = active_tab_node_id
        .and_then(|id| by_id.get(id))
        .and_then(|tab| folder_of(tab))
    {
        return folder;
    }
    selected_id
        .and_then(|id| by_id.get(id))
        .and_then(|selected| folder_of(selected))
        .unwrap_or_else(|| ROOT_DESTINATION_ID.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::{collection, folder, request};
    use protocol::ORDER_STEP;

    const CHILD_DEPTH: u32 = 1;

    fn tree() -> Vec<CatalogNode> {
        vec![
            collection("alpha", ORDER_STEP),
            request("alpha/one", "alpha", ORDER_STEP, CHILD_DEPTH),
            folder("alpha/inner", "alpha", ORDER_STEP, CHILD_DEPTH),
            request("alpha/inner/deep", "alpha/inner", ORDER_STEP, CHILD_DEPTH),
        ]
    }

    fn destination(id: &str, label: &str) -> Destination {
        Destination {
            id: id.to_owned(),
            label: label.to_owned(),
        }
    }

    #[test]
    fn given_active_tab_when_default_destination_then_it_is_the_tabs_folder() {
        assert_eq!(
            default_destination(&tree(), Some("alpha/inner/deep"), Some("alpha")),
            "alpha/inner"
        );
    }

    #[test]
    fn given_no_tab_but_a_selected_folder_when_default_destination_then_it_is_the_selection() {
        assert_eq!(default_destination(&tree(), None, Some("alpha/inner")), "alpha/inner");
    }

    #[test]
    fn given_no_tab_but_a_selected_request_when_default_destination_then_it_is_that_requests_folder() {
        assert_eq!(default_destination(&tree(), None, Some("alpha/one")), "alpha");
    }

    #[test]
    fn given_no_tab_and_no_selection_when_default_destination_then_the_root() {
        assert_eq!(default_destination(&tree(), None, None), ROOT_DESTINATION_ID);
    }

    #[test]
    fn given_a_selected_collection_when_default_destination_then_it_is_that_collection_and_not_the_root() {
        assert_eq!(default_destination(&tree(), None, Some("alpha")), "alpha");
    }

    #[test]
    fn given_a_tab_on_a_node_the_catalog_no_longer_has_when_default_destination_then_the_selection_answers() {
        assert_eq!(
            default_destination(&tree(), Some("alpha/gone.request.yaml"), Some("alpha/inner")),
            "alpha/inner"
        );
    }

    #[test]
    fn given_a_catalog_when_group_destinations_then_the_root_leads_and_groups_follow_indented_by_depth() {
        assert_eq!(
            group_destinations(&tree()),
            vec![
                destination(ROOT_DESTINATION_ID, "Workspace root"),
                destination("alpha", "\u{a0}\u{a0}alpha"),
                destination("alpha/inner", "\u{a0}\u{a0}\u{a0}\u{a0}alpha/inner"),
            ]
        );
    }

    #[test]
    fn given_a_workspace_with_no_collections_when_group_destinations_then_only_the_root() {
        assert_eq!(
            group_destinations(&[]),
            vec![destination(ROOT_DESTINATION_ID, "Workspace root")]
        );
    }
}
