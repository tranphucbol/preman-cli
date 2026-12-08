//! The Flows section's tree: where a flow or a folder of flows may move, and what deleting a
//! folder takes with it (decision 116). Folders of flows are plain directories under
//! `postman/flows`, as Postman's Local View writes them.

use protocol::{CatalogNode, CatalogNodeKind};

use super::tree::Tree;

/// The id of `postman/flows` itself: where a flow without a folder lives.
pub const FLOWS_ROOT: &str = "postman/flows";
/// What the destination list calls `postman/flows`.
pub const ROOT_LABEL: &str = "Flows";
/// How many of a folder's contents the delete question names before it counts the rest.
const NAMED_CONTENTS: usize = 8;
const PATH_JOIN: &str = " / ";

/// A place a flow or a folder can move to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Destination {
    pub id: String,
    pub label: String,
}

/// The folder that holds `id`: its parent's id, or `postman/flows` at the top.
pub fn parent_of(tree: &Tree, id: &str) -> String {
    tree.get(id)
        .and_then(|node| node.parent_id.clone())
        .unwrap_or_else(|| FLOWS_ROOT.to_owned())
}

/// Whether `into` holds `moving` already or lies inside it: neither is a move.
fn refused(tree: &Tree, moving: &str, into: &str) -> bool {
    into == moving || is_inside(into, moving) || parent_of(tree, moving) == into
}

/// Whether `id` lies somewhere under the folder `folder`.
pub fn is_inside(id: &str, folder: &str) -> bool {
    id.strip_prefix(folder).is_some_and(|rest| rest.starts_with('/'))
}

/// Whether `moving` may be dropped into `into`, a folder of flows or `postman/flows`.
pub fn can_drop(tree: &Tree, moving: &str, into: &str) -> bool {
    let place = into == FLOWS_ROOT
        || tree
            .get(into)
            .is_some_and(|node| node.kind == CatalogNodeKind::FlowFolder);
    place && tree.get(moving).is_some() && !refused(tree, moving, into)
}

/// The places `moving` can go, `postman/flows` first, then every folder in tree order: never
/// the one that holds it, itself, or a folder inside it.
pub fn destinations(tree: &Tree, moving: &str) -> Vec<Destination> {
    let root = Destination {
        id: FLOWS_ROOT.to_owned(),
        label: ROOT_LABEL.to_owned(),
    };
    std::iter::once(root)
        .chain(
            tree.nodes
                .iter()
                .filter(|node| node.kind == CatalogNodeKind::FlowFolder)
                .map(|node| Destination {
                    id: node.id.clone(),
                    label: path_label(tree, node),
                }),
        )
        .filter(|destination| can_drop(tree, moving, &destination.id))
        .collect()
}

/// `Flows / Refunds / Admin`: a folder by the names above it.
fn path_label(tree: &Tree, node: &CatalogNode) -> String {
    let mut names: Vec<String> = tree
        .ancestors(&node.id)
        .iter()
        .filter_map(|id| tree.get(id).map(|above| above.name.clone()))
        .collect();
    names.insert(0, ROOT_LABEL.to_owned());
    names.push(node.name.clone());
    names.join(PATH_JOIN)
}

/// What deleting `folder` removes, said before it is asked: the flows and folders inside it by
/// their path under it, the first few named and the rest counted.
pub fn delete_body(tree: &Tree, folder: &str) -> String {
    let inside: Vec<String> = tree
        .nodes
        .iter()
        .filter(|node| is_inside(&node.id, folder))
        .map(|node| {
            let below = node.id.strip_prefix(folder).unwrap_or(&node.id).trim_start_matches('/');
            match node.kind {
                CatalogNodeKind::FlowFolder => format!("{below}/"),
                _ => below.strip_suffix(".flow").unwrap_or(below).to_owned(),
            }
        })
        .collect();
    const UNDO: &str = "preman has no undo for this, so recover it with git if you need to.";
    if inside.is_empty() {
        return format!("The folder is empty. Its directory is removed from disk. {UNDO}");
    }
    let mut named = inside
        .iter()
        .take(NAMED_CONTENTS)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if inside.len() > NAMED_CONTENTS {
        named.push_str(&format!(" and {} more", inside.len() - NAMED_CONTENTS));
    }
    format!("It holds {named}. They are removed from disk with it. {UNDO}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::{collection, folder, request};

    fn flows() -> Tree {
        let kinded = |mut node: CatalogNode, kind: CatalogNodeKind, name: &str, parent: Option<&str>| {
            node.kind = kind;
            node.name = name.to_owned();
            node.parent_id = parent.map(str::to_owned);
            node
        };
        Tree::new(vec![
            kinded(
                collection("postman/flows/Refunds", 0.0),
                CatalogNodeKind::FlowFolder,
                "Refunds",
                None,
            ),
            kinded(
                folder("postman/flows/Refunds/Admin", "", 0.0, 1),
                CatalogNodeKind::FlowFolder,
                "Admin",
                Some("postman/flows/Refunds"),
            ),
            kinded(
                request("postman/flows/Refunds/Admin/Pay.flow", "", 0.0, 2),
                CatalogNodeKind::Flow,
                "Pay",
                Some("postman/flows/Refunds/Admin"),
            ),
            kinded(
                request("postman/flows/Refunds/Refund.flow", "", 0.0, 1),
                CatalogNodeKind::Flow,
                "Refund",
                Some("postman/flows/Refunds"),
            ),
            kinded(
                collection("postman/flows/Login.flow", 0.0),
                CatalogNodeKind::Flow,
                "Login",
                None,
            ),
        ])
    }

    fn ids(destinations: &[Destination]) -> Vec<&str> {
        destinations.iter().map(|destination| destination.id.as_str()).collect()
    }

    #[test]
    fn given_a_flow_when_its_destinations_are_listed_then_the_folder_holding_it_is_not_one() {
        let tree = flows();
        let found = destinations(&tree, "postman/flows/Login.flow");
        assert_eq!(ids(&found), ["postman/flows/Refunds", "postman/flows/Refunds/Admin"]);
        assert_eq!(found[1].label, "Flows / Refunds / Admin");
        assert_eq!(
            ids(&destinations(&tree, "postman/flows/Refunds/Admin/Pay.flow")),
            ["postman/flows", "postman/flows/Refunds"]
        );
    }

    #[test]
    fn given_a_folder_when_dropped_then_never_into_itself_or_a_folder_inside_it() {
        let tree = flows();
        assert!(!can_drop(&tree, "postman/flows/Refunds", "postman/flows/Refunds/Admin"));
        assert!(!can_drop(&tree, "postman/flows/Refunds", "postman/flows/Refunds"));
        assert!(!can_drop(&tree, "postman/flows/Refunds", FLOWS_ROOT));
        assert!(can_drop(&tree, "postman/flows/Refunds/Admin", FLOWS_ROOT));
        assert!(!can_drop(&tree, "postman/flows/Login.flow", "postman/flows/Login.flow"));
        assert!(ids(&destinations(&tree, "postman/flows/Refunds")).is_empty());
    }

    #[test]
    fn given_a_folder_when_its_deletion_is_asked_then_it_names_what_goes_with_it() {
        let tree = flows();
        assert_eq!(
            delete_body(&tree, "postman/flows/Refunds"),
            "It holds Admin/, Admin/Pay, Refund. They are removed from disk with it. preman has no undo for this, so recover it with git if you need to."
        );
        assert!(delete_body(&tree, "postman/flows/Refunds/Admin").starts_with("It holds Pay."));
        assert_eq!(parent_of(&tree, "postman/flows/Login.flow"), FLOWS_ROOT);
    }
}
