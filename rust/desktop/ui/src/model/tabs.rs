//! The open tabs and which one is active. Port of the list half of `stores/tabs.ts`; a tab's
//! document, edits and sub-tab state stay with the editor, which this round does not port.

use protocol::{CatalogNode, DocumentKind};

#[derive(Debug, Clone, PartialEq)]
pub struct Tab {
    pub node_id: String,
    pub title: String,
    pub kind: DocumentKind,
    /// Edits not yet written; the strip draws a dot and closing asks first.
    pub dirty: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tabs {
    pub tabs: Vec<Tab>,
    pub active: Option<String>,
}

impl Tabs {
    pub fn find(&self, node_id: &str) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.node_id == node_id)
    }

    pub fn active_tab(&self) -> Option<&Tab> {
        self.active
            .as_deref()
            .and_then(|id| self.find(id))
            .map(|at| &self.tabs[at])
    }

    /// An open tab is only activated; a new one goes last and becomes active.
    pub fn open(&mut self, node: &CatalogNode) {
        if self.find(&node.id).is_none() {
            self.tabs.push(Tab {
                node_id: node.id.clone(),
                title: node.name.clone(),
                kind: node.kind.into(),
                dirty: false,
            });
        }
        self.active = Some(node.id.clone());
    }

    /// Closing the active tab activates the one that takes its place: the next, or else the last.
    pub fn close(&mut self, node_id: &str) {
        let Some(was_at) = self.find(node_id) else {
            return;
        };
        self.tabs.remove(was_at);
        if self.active.as_deref() == Some(node_id) {
            self.active = self
                .tabs
                .get(was_at)
                .or(self.tabs.last())
                .map(|tab| tab.node_id.clone());
        }
    }

    pub fn activate(&mut self, node_id: &str) {
        if self.find(node_id).is_some() {
            self.active = Some(node_id.to_owned());
        }
    }

    /// Moves a tab to `to`, counted in the list without it. Electron's strip cannot reorder; the
    /// Rust one can, by dragging or with Cmd+Shift+[ and ].
    pub fn reorder(&mut self, node_id: &str, to: usize) {
        if let Some(from) = self.find(node_id) {
            let tab = self.tabs.remove(from);
            self.tabs.insert(to.min(self.tabs.len()), tab);
        }
    }

    /// The tab `step` places from the active one, wrapping, for Ctrl+Tab and Ctrl+Shift+Tab.
    pub fn neighbour(&self, step: isize) -> Option<&Tab> {
        let at = self.active.as_deref().and_then(|id| self.find(id))?;
        let len = self.tabs.len().cast_signed();
        let next = (at.cast_signed() + step).rem_euclid(len);
        self.tabs.get(next.cast_unsigned())
    }

    pub fn set_dirty(&mut self, node_id: &str, dirty: bool) {
        if let Some(at) = self.find(node_id) {
            self.tabs[at].dirty = dirty;
        }
    }

    /// A catalog arrived: tabs whose node is gone close, the rest take the node's current name.
    pub fn retain_known(&mut self, find: impl Fn(&str) -> Option<String>) {
        let gone: Vec<String> = self
            .tabs
            .iter_mut()
            .filter_map(|tab| match find(&tab.node_id) {
                Some(name) => {
                    tab.title = name;
                    None
                }
                None => Some(tab.node_id.clone()),
            })
            .collect();
        for id in gone {
            self.close(&id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::request;

    fn three() -> Tabs {
        let mut tabs = Tabs::default();
        for name in ["a", "b", "c"] {
            tabs.open(&request(name, "p", 1000.0, 1));
        }
        tabs
    }

    fn ids(tabs: &Tabs) -> Vec<&str> {
        tabs.tabs.iter().map(|tab| tab.node_id.as_str()).collect()
    }

    #[test]
    fn given_an_open_tab_when_opened_again_then_it_is_only_activated() {
        let mut tabs = three();
        tabs.open(&request("a", "p", 1000.0, 1));
        assert_eq!(ids(&tabs), ["a", "b", "c"]);
        assert_eq!(tabs.active.as_deref(), Some("a"));
    }

    #[test]
    fn given_the_active_tab_when_closed_then_its_right_neighbour_takes_over() {
        let mut tabs = three();
        tabs.activate("b");
        tabs.close("b");
        assert_eq!(tabs.active.as_deref(), Some("c"));
        tabs.close("c");
        assert_eq!(tabs.active.as_deref(), Some("a"));
        tabs.close("a");
        assert_eq!(tabs.active, None);
    }

    #[test]
    fn given_an_inactive_tab_when_closed_then_the_active_one_stays() {
        let mut tabs = three();
        tabs.close("a");
        assert_eq!(tabs.active.as_deref(), Some("c"));
    }

    #[test]
    fn given_tabs_when_reordered_then_the_order_changes_and_the_active_tab_stays() {
        let mut tabs = three();
        tabs.reorder("c", 0);
        assert_eq!(ids(&tabs), ["c", "a", "b"]);
        tabs.reorder("c", 9);
        assert_eq!(ids(&tabs), ["a", "b", "c"]);
        assert_eq!(tabs.active.as_deref(), Some("c"));
        assert_eq!(tabs.neighbour(1).unwrap().node_id, "a");
        assert_eq!(tabs.neighbour(-1).unwrap().node_id, "b");
    }

    #[test]
    fn given_a_new_catalog_when_retained_then_missing_tabs_close_and_names_follow() {
        let mut tabs = three();
        tabs.retain_known(|id| (id != "b").then(|| format!("{id}!")));
        assert_eq!(ids(&tabs), ["a", "c"]);
        assert_eq!(tabs.tabs[0].title, "a!");
    }
}
