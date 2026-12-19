//! The open workspace as the sidebar and the tab strip read it: `stores/catalog.ts` and the list
//! half of `stores/tabs.ts`, as Dioxus signals. One signal per subscription, as there one store
//! per subscription, so typing in the filter repaints the tree and not the tab strip.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use dioxus::prelude::*;
use protocol::connection::ConnectionPlace;
use protocol::scratch::{self, ScratchItem, ScratchList};
use protocol::{Catalog, CatalogNode, GitFileStatus, GitStatus, Intent, SnapshotEnvironment};

use crate::bridge;
use crate::model::connection::Tested;
use crate::model::git::{self, GitDecoration};
use crate::model::tabs::Tabs;
use crate::model::tree::{Fold, Tree};

/// Where the workspace is between launch and its first catalog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// The catalog is on its way; the sidebar paints skeleton rows.
    Opening,
    /// A catalog arrived, or the answer was that no workspace is open.
    Ready,
}

#[derive(Clone, Copy)]
pub struct WorkspaceStore {
    pub status: Signal<Status>,
    pub root: Signal<Option<String>>,
    /// Shared so a memo can hold it without copying five thousand nodes.
    pub tree: Signal<Rc<Tree>>,
    pub collapsed: Signal<HashSet<String>>,
    pub selected: Signal<Option<String>>,
    pub filter: Signal<String>,
    pub git_files: Signal<BTreeMap<String, GitFileStatus>>,
    pub git: Signal<HashMap<String, GitDecoration>>,
    pub tabs: Signal<Tabs>,
    /// Bumped by Cmd+F: the filter box focuses and selects its text on each change.
    pub filter_focus: Signal<u32>,
    pub environments: Signal<Vec<SnapshotEnvironment>>,
    pub branch: Signal<Option<String>>,
    /// Bumped when something outside the tree (an agent, the Agents section) shows a row: the
    /// tree scrolls the selected row into view on each change.
    pub reveal: Signal<u32>,
    /// The Collections section's agent filter: only the rows agents hold, and their groups.
    pub held_only: Signal<bool>,
    /// The catalog's own rows, before the drafts' rows are laid in.
    pub base: Signal<Rc<Vec<CatalogNode>>>,
    /// What agents drafted in this workspace and nobody saved or threw away yet (record 100).
    pub scratch: Signal<Vec<ScratchItem>>,
    /// `.postman/connections.yaml` read in the active environment (record 134).
    pub connections: Signal<Vec<ConnectionPlace>>,
    /// Bumped by every write of a connection, for the lists that show them to read again.
    pub connection_writes: Signal<u32>,
    /// The last test of each connection tab, by tab id.
    pub connection_tests: Signal<HashMap<String, Tested>>,
    /// Numbers the tabs of connections not written yet.
    pub new_connections: Signal<u32>,
}

impl WorkspaceStore {
    pub fn new() -> Self {
        Self {
            status: Signal::new(Status::Opening),
            root: Signal::new(None),
            tree: Signal::new(Rc::new(Tree::default())),
            collapsed: Signal::new(HashSet::new()),
            selected: Signal::new(None),
            filter: Signal::new(String::new()),
            git_files: Signal::new(BTreeMap::new()),
            git: Signal::new(HashMap::new()),
            tabs: Signal::new(Tabs::default()),
            filter_focus: Signal::new(0),
            environments: Signal::new(Vec::new()),
            branch: Signal::new(None),
            reveal: Signal::new(0),
            held_only: Signal::new(false),
            base: Signal::new(Rc::new(Vec::new())),
            scratch: Signal::new(Vec::new()),
            connections: Signal::new(Vec::new()),
            connection_writes: Signal::new(0),
            connection_tests: Signal::new(HashMap::new()),
            new_connections: Signal::new(0),
        }
    }

    /// `replace`: the folds survive, the selection only while its node does, and a tab whose node
    /// is gone closes. A different root starts over, as Electron's `clear` before an open does.
    pub fn replace(mut self, catalog: Option<Catalog>) {
        let (root, nodes, environments) = catalog.map_or((None, Vec::new(), Vec::new()), |catalog| {
            (Some(catalog.root), catalog.nodes, catalog.environments)
        });
        if *self.environments.peek() != environments {
            self.environments.set(environments);
        }
        if *self.root.peek() != root {
            self.collapsed.set(HashSet::new());
            self.filter.set(String::new());
            self.tabs.set(Tabs::default());
            self.held_only.set(false);
            self.scratch.set(Vec::new());
            self.connections.set(Vec::new());
            self.connection_tests.set(HashMap::new());
            self.root.set(root);
        }
        self.base.set(Rc::new(nodes));
        self.rebuild();
    }

    /// The drafts the shell pushed; a list for another workspace is a late one and is dropped.
    pub fn apply_scratch(mut self, list: ScratchList) {
        if self.root.peek().as_deref() != Some(list.root.as_str()) || *self.scratch.peek() == list.items {
            return;
        }
        self.scratch.set(list.items);
        self.rebuild();
    }

    /// The draft that stands in for `node_id`, new request or edit of one.
    pub fn draft(self, node_id: &str) -> Option<ScratchItem> {
        self.scratch.peek().iter().find(|item| item.node_id == node_id).cloned()
    }

    /// Drops a draft the shell has thrown away, ahead of its push saying so.
    pub fn forget_draft(mut self, node_id: &str) {
        if self.scratch.peek().iter().any(|item| item.node_id == node_id) {
            self.scratch.write().retain(|item| item.node_id != node_id);
            self.rebuild();
        }
    }

    fn rebuild(mut self) {
        let mut nodes = self.base.peek().as_ref().clone();
        scratch::merge(&mut nodes, &self.scratch.peek());
        let tree = Tree::new(nodes);
        if self
            .selected
            .peek()
            .as_deref()
            .is_some_and(|id| tree.position(id).is_none())
        {
            self.selected.set(None);
        }
        self.tabs
            .write()
            .retain_known(|id| tree.get(id).map(|node| node.name.clone()));
        self.git.set(git::decorations(&tree.nodes, &self.git_files.peek()));
        self.tree.set(Rc::new(tree));
        self.status.set(Status::Ready);
    }

    pub fn apply_git(mut self, status: Option<GitStatus>) {
        let branch = status.as_ref().and_then(|status| status.branch.clone());
        if *self.branch.peek() != branch {
            self.branch.set(branch);
        }
        let files = status.map(|status| status.files).unwrap_or_default();
        self.git.set(git::decorations(&self.tree.peek().nodes, &files));
        self.git_files.set(files);
    }

    pub fn toggle(mut self, id: &str) {
        let mut collapsed = self.collapsed.write();
        if !collapsed.remove(id) {
            collapsed.insert(id.to_owned());
        }
    }

    pub fn expand(mut self, id: &str) {
        if self.collapsed.peek().contains(id) {
            self.collapsed.write().remove(id);
        }
    }

    pub fn fold_all(mut self, fold: Fold) {
        let next = match fold {
            Fold::Collapse => self.tree.peek().group_ids(),
            Fold::Expand => HashSet::new(),
        };
        self.collapsed.set(next);
    }

    pub fn select(mut self, id: &str) {
        if self.selected.peek().as_deref() != Some(id) {
            self.selected.set(Some(id.to_owned()));
        }
    }

    /// `openNode`: select it and open or activate its tab.
    pub fn open(mut self, id: &str) {
        self.select(id);
        let tree = self.tree.peek().clone();
        if let Some(node) = tree.get(id) {
            self.tabs.write().open(node);
        }
    }

    /// Unfolds the groups above `id`, selects it and scrolls its row into view.
    pub fn reveal_node(mut self, id: &str) {
        let tree = self.tree.peek().clone();
        if tree.get(id).is_none() {
            return;
        }
        for ancestor in tree.ancestors(id) {
            self.expand(&ancestor);
        }
        self.select(id);
        self.reveal += 1;
    }

    /// Flows and folders a rename or a move gave new ids: their tabs, folds and selection follow,
    /// and each tab reads its file again under the new id (decision 116).
    pub fn moved(mut self, moved: &[protocol::Moved]) {
        for pair in moved {
            if self.collapsed.peek().contains(&pair.from) {
                let mut collapsed = self.collapsed.write();
                collapsed.remove(&pair.from);
                collapsed.insert(pair.to.clone());
            }
            if self.selected.peek().as_deref() == Some(pair.from.as_str()) {
                self.selected.set(Some(pair.to.clone()));
            }
            let rekeyed = self.tabs.write().rekey(&pair.from, &pair.to);
            if rekeyed {
                // A catalog that arrived first left the tab its old title; a later one sets it.
                let name = self.tree.peek().get(&pair.to).map(|node| node.name.clone());
                if let Some(name) = name {
                    self.tabs.write().retitle(&pair.to, name);
                }
                crate::session::load(self, pair.to.clone());
            }
        }
    }

    /// Closes a tab without asking; the strip asks first for a dirty one.
    pub fn close(mut self, id: &str) {
        self.tabs.write().close(id);
    }

    /// Hands what needs an engine to the shell, which logs it this round.
    pub fn intent(self, intent: Intent) {
        bridge::intent(intent);
    }
}
