//! The one sentence the breadcrumb row is: where the open document lives, written out, which is
//! what the clipboard gets. Port of `model/breadcrumb.ts`.

#![allow(dead_code, reason = "the panes that read it land in the same round")]

use crate::model::tree::Tree;
use protocol::CatalogNode;

/// ` > ` and not `/`: a request's file is not named after the request, so a slash path would look
/// runnable in a terminal and is not. The arrow is what the row draws.
pub const BREADCRUMB_SEPARATOR: &str = " > ";

/// The crumbs and the name they lead to, as one line. The final name is included: four requests
/// called `Create` in four collections are why the row exists.
pub fn breadcrumb_path<'a>(ancestors: impl IntoIterator<Item = &'a CatalogNode>, name: &str) -> String {
    ancestors
        .into_iter()
        .map(|crumb| crumb.name.as_str())
        .chain(std::iter::once(name))
        .collect::<Vec<_>>()
        .join(BREADCRUMB_SEPARATOR)
}

/// The nodes above `id`, outermost first; empty for a collection or an id the catalog lacks.
pub fn ancestors<'a>(tree: &'a Tree, id: &str) -> Vec<&'a CatalogNode> {
    let mut chain = Vec::new();
    let mut at = tree.position(id).and_then(|position| tree.parent(position));
    while let Some(position) = at {
        if let Some(node) = tree.nodes.get(position) {
            chain.push(node);
        }
        at = tree.parent(position);
    }
    chain.reverse();
    chain
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::{collection, folder, request};

    fn crumb(name: &str) -> CatalogNode {
        collection(name, 0.0)
    }

    #[test]
    fn given_a_request_in_a_folder_when_the_row_is_copied_then_the_whole_location_is_one_line() {
        assert_eq!(
            breadcrumb_path(&[crumb("Payments"), crumb("Cards")], "Authorise"),
            "Payments > Cards > Authorise"
        );
    }

    #[test]
    fn given_a_collections_own_request_when_the_row_is_copied_then_there_is_no_leading_separator() {
        assert_eq!(breadcrumb_path(&[crumb("Payments")], "Health"), "Payments > Health");
    }

    #[test]
    fn given_no_ancestors_at_all_when_the_row_is_copied_then_it_is_just_the_name() {
        assert_eq!(breadcrumb_path(&[], "Payments"), "Payments");
    }

    #[test]
    fn given_the_copied_path_when_it_is_pasted_then_it_is_not_mistakable_for_a_path_on_disk() {
        assert_eq!(BREADCRUMB_SEPARATOR, " > ");
        assert!(!breadcrumb_path(&[crumb("Payments")], "Authorise").contains('/'));
    }

    #[test]
    fn given_the_final_name_when_the_row_is_copied_then_it_is_included_rather_than_the_folder_path() {
        assert!(breadcrumb_path(&[crumb("Payments")], "Create").contains("Create"));
    }

    #[test]
    fn given_a_nested_request_when_its_ancestors_are_walked_then_they_run_outermost_first() {
        let tree = Tree::new(vec![
            collection("alpha", 1.0),
            folder("alpha/inner", "alpha", 1.0, 1),
            request("alpha/inner/deep", "alpha/inner", 1.0, 2),
        ]);

        let chain = ancestors(&tree, "alpha/inner/deep");

        assert_eq!(breadcrumb_path(chain, "deep"), "alpha > alpha/inner > deep");
        assert!(ancestors(&tree, "alpha").is_empty());
        assert!(ancestors(&tree, "missing").is_empty());
    }
}
