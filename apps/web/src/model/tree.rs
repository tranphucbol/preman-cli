//! The catalog as the sidebar walks it: which rows show under a set of folded groups, which way
//! the fold-everything button goes, the name filter and the keyboard. Port of the pure half of
//! `stores/catalog.ts` and of `model/treeFilter.ts`.

use protocol::{CatalogNode, CatalogNodeKind};
use std::collections::{HashMap, HashSet};

/// The catalog's nodes with an id-to-position index; rows refer to nodes by position.
#[derive(Debug, Default, PartialEq)]
pub struct Tree {
    pub nodes: Vec<CatalogNode>,
    by_id: HashMap<String, usize>,
}

/// Which way the fold-everything button goes next. `Expand` only once every group is folded, so a
/// tree with one folder closed by hand still offers "Collapse all".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fold {
    Collapse,
    Expand,
}

/// What the tree shows while a filter is typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filtered {
    /// The rows to paint, in catalog order.
    pub rows: Vec<usize>,
    /// The rows whose own name matched, as opposed to rows kept for their ancestors or descendants.
    pub matched: HashSet<usize>,
}

impl Tree {
    pub fn new(nodes: Vec<CatalogNode>) -> Self {
        let by_id = nodes
            .iter()
            .enumerate()
            .map(|(at, node)| (node.id.clone(), at))
            .collect();
        Self { nodes, by_id }
    }

    pub fn position(&self, id: &str) -> Option<usize> {
        self.by_id.get(id).copied()
    }

    pub fn get(&self, id: &str) -> Option<&CatalogNode> {
        self.position(id).map(|at| &self.nodes[at])
    }

    /// Whether the group holds a node with this name, so a new one can be named around it.
    pub fn has_child(&self, parent_id: &str, name: &str) -> bool {
        self.nodes
            .iter()
            .any(|node| node.parent_id.as_deref() == Some(parent_id) && node.name == name)
    }

    /// `computeVisible`: one pass, skipping everything deeper than a folded group.
    pub fn visible(&self, collapsed: &HashSet<String>) -> Vec<usize> {
        let mut rows = Vec::with_capacity(self.nodes.len());
        let mut hidden_below: Option<u32> = None;
        for (at, node) in self.nodes.iter().enumerate() {
            // Flows and their folders have a section of their own; the tree keeps them so tabs
            // find them by id.
            if is_flows(node.kind) {
                continue;
            }
            if hidden_below.is_some_and(|depth| node.depth > depth) {
                continue;
            }
            hidden_below = None;
            rows.push(at);
            if collapsed.contains(&node.id) {
                hidden_below = Some(node.depth);
            }
        }
        rows
    }

    /// `computeFold`: `None` when there is no group to fold.
    pub fn fold(&self, collapsed: &HashSet<String>) -> Option<Fold> {
        let mut groups = 0usize;
        let mut folded = 0usize;
        for node in self.nodes.iter().filter(|node| node.kind.is_group()) {
            groups += 1;
            folded += usize::from(collapsed.contains(&node.id));
        }
        match groups {
            0 => None,
            _ if groups == folded => Some(Fold::Expand),
            _ => Some(Fold::Collapse),
        }
    }

    pub fn group_ids(&self) -> HashSet<String> {
        self.nodes
            .iter()
            .filter(|node| node.kind.is_group())
            .map(|node| node.id.clone())
            .collect()
    }

    pub fn parent(&self, at: usize) -> Option<usize> {
        self.nodes[at].parent_id.as_deref().and_then(|id| self.position(id))
    }

    /// `filterTree`: rows whose name contains the fragment, their ancestors, and everything under
    /// a matching group. `None` when the fragment is blank, which leaves the tree alone.
    pub fn filter(&self, text: &str) -> Option<Filtered> {
        let needle = normalize_filter(text);
        if needle.is_empty() {
            return None;
        }
        let mut keep = vec![false; self.nodes.len()];
        let mut matched = HashSet::new();
        // (position, depth, covered): the open ancestors of the node being read.
        let mut chain: Vec<(usize, u32, bool)> = Vec::new();
        for (at, node) in self.nodes.iter().enumerate() {
            if is_flows(node.kind) {
                continue;
            }
            while chain.last().is_some_and(|open| open.1 >= node.depth) {
                chain.pop();
            }
            let own = node.name.to_lowercase().contains(&needle);
            let covered = own || chain.last().is_some_and(|open| open.2);
            if own {
                matched.insert(at);
            }
            if covered {
                keep[at] = true;
                for open in chain.iter().rev() {
                    if keep[open.0] {
                        break;
                    }
                    keep[open.0] = true;
                }
            }
            chain.push((at, node.depth, covered));
        }
        let rows = keep
            .iter()
            .enumerate()
            .filter_map(|(at, kept)| kept.then_some(at))
            .collect();
        Some(Filtered { rows, matched })
    }

    /// The flows, in catalog order: the Flows section's rows.
    pub fn flows(&self) -> impl Iterator<Item = &CatalogNode> {
        self.nodes.iter().filter(|node| node.kind == CatalogNodeKind::Flow)
    }

    /// The Flows section's rows, folders and flows in catalog order, skipping what a folded folder
    /// holds (decision 116).
    pub fn flow_rows(&self, collapsed: &HashSet<String>) -> Vec<usize> {
        let mut rows = Vec::new();
        let mut hidden_below: Option<u32> = None;
        for (at, node) in self.nodes.iter().enumerate() {
            if !is_flows(node.kind) || hidden_below.is_some_and(|depth| node.depth > depth) {
                continue;
            }
            hidden_below =
                (node.kind == CatalogNodeKind::FlowFolder && collapsed.contains(&node.id)).then_some(node.depth);
            rows.push(at);
        }
        rows
    }

    /// The groups above `id`, outermost first: what must be unfolded for its row to show.
    pub fn ancestors(&self, id: &str) -> Vec<String> {
        let mut chain = Vec::new();
        let mut at = self.position(id).and_then(|at| self.parent(at));
        while let Some(parent) = at {
            chain.push(self.nodes[parent].id.clone());
            at = self.parent(parent);
        }
        chain.reverse();
        chain
    }

    /// The rows an agent holds and the groups above them, in catalog order and unfolded: the
    /// Collections section's agent filter. `matched` is the held rows themselves.
    pub fn held(&self, ids: &HashSet<String>) -> Filtered {
        let mut keep = vec![false; self.nodes.len()];
        let mut matched = HashSet::new();
        for id in ids {
            let Some(at) = self.position(id) else {
                continue;
            };
            matched.insert(at);
            keep[at] = true;
            let mut up = self.parent(at);
            while let Some(parent) = up {
                keep[parent] = true;
                up = self.parent(parent);
            }
        }
        let rows = keep
            .iter()
            .enumerate()
            .filter_map(|(at, kept)| kept.then_some(at))
            .collect();
        Filtered { rows, matched }
    }

    /// The groups that hold a held row somewhere below them: a folded one shows the mark too, so
    /// an agent's tab is never hidden behind a fold.
    pub fn holding(&self, ids: &HashSet<String>) -> HashSet<usize> {
        let mut groups = HashSet::new();
        for id in ids {
            let mut up = self.position(id).and_then(|at| self.parent(at));
            while let Some(parent) = up {
                if !groups.insert(parent) {
                    break;
                }
                up = self.parent(parent);
            }
        }
        groups
    }
}

/// A flow or a folder of flows: rows of the Flows section, not of Collections.
pub fn is_flows(kind: CatalogNodeKind) -> bool {
    matches!(kind, CatalogNodeKind::Flow | CatalogNodeKind::FlowFolder)
}

/// Trimmed and case-folded; empty when there is nothing to filter by.
pub fn normalize_filter(text: &str) -> String {
    text.trim().to_lowercase()
}

/// A name cut around its first match: before, match, after. `None` without a match.
///
/// JavaScript slices the original name at the index found in its lowercased copy; where lowercasing
/// changes a name's length the two disagree, and this returns `None` (a plain row) rather than cut
/// inside a character.
pub fn split_name<'a>(name: &'a str, text: &str) -> Option<(&'a str, &'a str, &'a str)> {
    let needle = normalize_filter(text);
    if needle.is_empty() {
        return None;
    }
    let lower = name.to_lowercase();
    if lower.len() != name.len() {
        return None;
    }
    let at = lower.find(&needle)?;
    let end = at + needle.len();
    Some((name.get(..at)?, name.get(at..end)?, name.get(end..)?))
}

/// A key the tree answers when a row has focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeKey {
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
}

/// What a key does: select another row, or fold or unfold the selected group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    Select(usize),
    Toggle(usize),
}

/// The WAI-ARIA tree pattern over the painted rows. Electron's sidebar has no keyboard navigation
/// yet; this is the one the Rust sidebar adds. `folded` says whether a group is shown closed.
pub fn navigate(
    tree: &Tree,
    rows: &[usize],
    selected: Option<usize>,
    key: TreeKey,
    folded: impl Fn(usize) -> bool,
) -> Option<Move> {
    let last = rows.len().checked_sub(1)?;
    let Some(current) = selected.and_then(|node| rows.iter().position(|row| *row == node)) else {
        return Some(Move::Select(rows[if key == TreeKey::End { last } else { 0 }]));
    };
    let node = rows[current];
    let group = tree.nodes[node].kind.is_group();
    match key {
        TreeKey::Up => current.checked_sub(1).map(|at| Move::Select(rows[at])),
        TreeKey::Down => (current < last).then(|| Move::Select(rows[current + 1])),
        TreeKey::Home => Some(Move::Select(rows[0])),
        TreeKey::End => Some(Move::Select(rows[last])),
        TreeKey::Right if group && folded(node) => Some(Move::Toggle(node)),
        TreeKey::Right => rows
            .get(current + 1)
            .filter(|next| group && tree.nodes[**next].depth > tree.nodes[node].depth)
            .map(|next| Move::Select(*next)),
        TreeKey::Left if group && !folded(node) => Some(Move::Toggle(node)),
        TreeKey::Left => tree.parent(node).map(Move::Select),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::{collection, folder, request};

    fn sample() -> Tree {
        Tree::new(vec![
            collection("payments", 1000.0),
            folder("payments/refunds", "payments", 1000.0, 1),
            request("payments/refunds/Create refund", "payments/refunds", 1000.0, 2),
            request("payments/Capture", "payments", 2000.0, 1),
            collection("users", 2000.0),
            request("users/Get user", "users", 1000.0, 1),
        ])
    }

    fn names(tree: &Tree, rows: &[usize]) -> Vec<String> {
        rows.iter().map(|at| tree.nodes[*at].name.clone()).collect()
    }

    #[test]
    fn given_a_nested_request_when_its_ancestors_are_asked_then_they_come_outermost_first() {
        let tree = sample();
        assert_eq!(
            tree.ancestors("payments/refunds/Create refund"),
            ["payments", "payments/refunds"]
        );
        assert!(tree.ancestors("users").is_empty());
        assert!(tree.ancestors("missing").is_empty());
    }

    #[test]
    fn given_held_requests_when_filtered_then_only_they_and_their_groups_show() {
        let tree = sample();
        let held = HashSet::from(["payments/refunds/Create refund".to_owned(), "gone".to_owned()]);
        let filtered = tree.held(&held);
        assert_eq!(
            names(&tree, &filtered.rows),
            ["payments", "payments/refunds", "payments/refunds/Create refund"]
        );
        assert_eq!(filtered.matched, HashSet::from([2]));
        assert_eq!(tree.holding(&held), HashSet::from([0, 1]));
    }

    #[test]
    fn given_a_flow_row_when_visible_or_filtered_then_only_the_flows_section_lists_it() {
        let mut nodes = sample().nodes;
        let mut flow = collection("postman/flows/login.flow", 3000.0);
        flow.kind = CatalogNodeKind::Flow;
        flow.name = "Get login".to_owned();
        nodes.push(flow);
        let tree = Tree::new(nodes);
        assert_eq!(tree.visible(&HashSet::new()).len(), 6);
        assert_eq!(tree.filter("get").map(|filtered| filtered.rows), Some(vec![4, 5]));
        assert_eq!(tree.flows().count(), 1);
        assert!(tree.get("postman/flows/login.flow").is_some());
    }

    #[test]
    fn given_flows_in_folders_when_the_flows_rows_are_asked_then_a_folded_folder_hides_what_it_holds() {
        let mut nodes = sample().nodes;
        let mut refunds = folder("postman/flows/Refunds", "", 0.0, 0);
        refunds.kind = CatalogNodeKind::FlowFolder;
        refunds.parent_id = None;
        let mut pay = request("postman/flows/Refunds/Pay.flow", "postman/flows/Refunds", 0.0, 1);
        pay.kind = CatalogNodeKind::Flow;
        let mut login = collection("postman/flows/login.flow", 0.0);
        login.kind = CatalogNodeKind::Flow;
        nodes.extend([refunds, pay, login]);
        let tree = Tree::new(nodes);
        assert_eq!(tree.visible(&HashSet::new()).len(), 6);
        assert_eq!(tree.filter("refunds").map(|filtered| filtered.rows.len()), Some(3));
        let ids = |rows: Vec<usize>| -> Vec<String> { rows.iter().map(|at| tree.nodes[*at].id.clone()).collect() };
        assert_eq!(
            ids(tree.flow_rows(&HashSet::new())),
            [
                "postman/flows/Refunds",
                "postman/flows/Refunds/Pay.flow",
                "postman/flows/login.flow"
            ]
        );
        let folded = HashSet::from(["postman/flows/Refunds".to_owned()]);
        assert_eq!(
            ids(tree.flow_rows(&folded)),
            ["postman/flows/Refunds", "postman/flows/login.flow"]
        );
    }

    #[test]
    fn given_folded_groups_when_visible_then_their_subtrees_hide() {
        let tree = sample();
        assert_eq!(tree.visible(&HashSet::new()).len(), 6);
        let folded = HashSet::from(["payments/refunds".to_owned()]);
        assert_eq!(
            names(&tree, &tree.visible(&folded)),
            [
                "payments",
                "payments/refunds",
                "payments/Capture",
                "users",
                "users/Get user"
            ]
        );
        let all = tree.group_ids();
        assert_eq!(names(&tree, &tree.visible(&all)), ["payments", "users"]);
    }

    #[test]
    fn given_fold_states_when_asked_then_expand_only_once_all_are_folded() {
        let tree = sample();
        assert_eq!(tree.fold(&HashSet::new()), Some(Fold::Collapse));
        assert_eq!(tree.fold(&HashSet::from(["users".to_owned()])), Some(Fold::Collapse));
        assert_eq!(tree.fold(&tree.group_ids()), Some(Fold::Expand));
        assert_eq!(Tree::new(vec![]).fold(&HashSet::new()), None);
    }

    #[test]
    fn given_filters_when_applied_then_ancestors_and_covered_subtrees_stay() {
        let tree = sample();
        assert_eq!(tree.filter("  "), None);
        let refund = tree.filter("REFUND").unwrap();
        assert_eq!(
            names(&tree, &refund.rows),
            ["payments", "payments/refunds", "payments/refunds/Create refund"]
        );
        assert_eq!(refund.matched.len(), 2);
        let user = tree.filter("user").unwrap();
        assert_eq!(names(&tree, &user.rows), ["users", "users/Get user"]);
        assert!(tree.filter("zzz").unwrap().rows.is_empty());
    }

    #[test]
    fn given_names_when_split_then_the_original_case_is_kept() {
        assert_eq!(split_name("Get User", " user"), Some(("Get ", "User", "")));
        assert_eq!(split_name("Get User", "nope"), None);
        assert_eq!(split_name("Get User", ""), None);
    }

    #[test]
    fn given_keys_when_navigating_then_the_aria_tree_pattern_holds() {
        let tree = sample();
        let mut folded = HashSet::new();
        let rows = tree.visible(&folded);
        let is_folded = |folded: &HashSet<String>| {
            let folded = folded.clone();
            let ids: Vec<String> = tree.nodes.iter().map(|node| node.id.clone()).collect();
            move |at: usize| folded.contains(&ids[at])
        };
        assert_eq!(
            navigate(&tree, &rows, None, TreeKey::Down, is_folded(&folded)),
            Some(Move::Select(0))
        );
        assert_eq!(
            navigate(&tree, &rows, Some(0), TreeKey::Down, is_folded(&folded)),
            Some(Move::Select(1))
        );
        assert_eq!(navigate(&tree, &rows, Some(0), TreeKey::Up, is_folded(&folded)), None);
        assert_eq!(
            navigate(&tree, &rows, Some(0), TreeKey::End, is_folded(&folded)),
            Some(Move::Select(5))
        );
        assert_eq!(
            navigate(&tree, &rows, Some(1), TreeKey::Right, is_folded(&folded)),
            Some(Move::Select(2))
        );
        assert_eq!(
            navigate(&tree, &rows, Some(2), TreeKey::Right, is_folded(&folded)),
            None
        );
        assert_eq!(
            navigate(&tree, &rows, Some(2), TreeKey::Left, is_folded(&folded)),
            Some(Move::Select(1))
        );
        assert_eq!(
            navigate(&tree, &rows, Some(1), TreeKey::Left, is_folded(&folded)),
            Some(Move::Toggle(1))
        );
        folded.insert("payments/refunds".to_owned());
        let rows = tree.visible(&folded);
        assert_eq!(
            navigate(&tree, &rows, Some(1), TreeKey::Right, is_folded(&folded)),
            Some(Move::Toggle(1))
        );
        assert_eq!(
            navigate(&tree, &rows, Some(1), TreeKey::Down, is_folded(&folded)),
            Some(Move::Select(3))
        );
    }
}
