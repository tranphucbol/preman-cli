//! The open tabs, which one is active, and each one's unsaved work. Port of `stores/tabs.ts`.
//!
//! Saving is explicit: what is in `edits` and `text` is not on disk yet.

use protocol::{CatalogNode, DocumentKind, EngineError, FieldEdit, NodeDocument};
use serde_json::Value;

use super::request::project;

/// Every editor sub-tab; gRPC and HTTP show different subsets of these.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SubTab {
    Params,
    Auth,
    Headers,
    Body,
    Scripts,
    Settings,
    Variables,
    Yaml,
    /// A connection's fields (record 133).
    Connection,
    /// The requests that reach a connection.
    UsedBy,
}

pub const DEFAULT_SUB_TAB: SubTab = SubTab::Body;

/// Every sub-tab under the id it persists as (`SUB_TABS` in `persist.ts`).
const SUB_TAB_IDS: [(SubTab, &str); 10] = [
    (SubTab::Params, "params"),
    (SubTab::Auth, "auth"),
    (SubTab::Headers, "headers"),
    (SubTab::Body, "body"),
    (SubTab::Scripts, "scripts"),
    (SubTab::Settings, "settings"),
    (SubTab::Variables, "variables"),
    (SubTab::Yaml, "yaml"),
    (SubTab::Connection, "connection"),
    (SubTab::UsedBy, "used-by"),
];

impl SubTab {
    /// The id a sub-tab persists as, and is reachable by in e2e: `request-tab-<id>`.
    pub fn id(self) -> &'static str {
        SUB_TAB_IDS
            .iter()
            .find(|(tab, _)| *tab == self)
            .map_or("body", |(_, id)| id)
    }

    pub fn from_id(id: &str) -> Option<SubTab> {
        SUB_TAB_IDS.iter().find(|(_, known)| *known == id).map(|(tab, _)| *tab)
    }
}

/// One entry of an editor's sub-tab row: the id it persists as, and how it is read out loud.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubTabEntry {
    pub id: SubTab,
    pub label: &'static str,
}

/// Which sub-tab to draw, given the one this tab remembers: the remembered one when this list
/// has it, else the list's first, because a remembered id routinely names a tab the open
/// document does not have.
pub fn resolve_sub_tab(entries: &[SubTabEntry], remembered: SubTab) -> SubTab {
    if entries.iter().any(|entry| entry.id == remembered) {
        remembered
    } else {
        entries.first().map_or(remembered, |entry| entry.id)
    }
}

/// Whether the Body sub-tab shows the text as authored or as it would be sent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BodyView {
    #[default]
    Edit,
    Preview,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tab {
    pub node_id: String,
    pub title: String,
    pub kind: DocumentKind,
    pub sub_tab: SubTab,
    /// Which script phase the Scripts sub-tab shows; resolved against the slots it has.
    pub script_phase: Option<String>,
    /// Not kept across a reopen: a preview is a question, not a place to leave the editor in.
    pub body_view: BodyView,
    /// The Params sub-tab's view, apart from the body's: each pane keeps the one it was left in.
    pub params_view: BodyView,
    /// The document as the engine last read it, or `None` while loading.
    pub saved: Option<NodeDocument>,
    /// Field edits not yet written, one per path: retyping one cell does not grow this.
    pub edits: Vec<FieldEdit>,
    /// A raw-YAML draft, set only once the YAML tab was edited.
    pub text: Option<String>,
    /// `text` as the shell parsed it, so the form panes show the draft and not the file. `None`
    /// until the parse answers, and while the draft is not valid YAML.
    pub text_data: Option<Value>,
    pub loading: bool,
    pub error: Option<EngineError>,
    /// The file changed on disk while this tab had unsaved work: the editor asks which to keep.
    pub conflicted: bool,
    /// The file went from disk under this tab. The tab stays, unsaved work and all, and a save
    /// writes the file back: a `git checkout` must not cost an afternoon's edits.
    pub orphaned: bool,
    /// The agent that opened or edited this tab, while that is still news: the robot mark.
    pub agent: Option<AgentMark>,
}

/// Who touched a tab and how; the mark the tab and its tree row carry (record 099).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentMark {
    pub client: String,
    /// Opened by the agent; it may close it again while it is clean.
    pub opened: bool,
    /// Its draft holds the agent's edits, until they are saved or thrown away.
    pub edited: bool,
}

impl AgentMark {
    pub fn title(&self) -> String {
        if self.edited {
            format!("Edited by {}", self.client)
        } else {
            format!("Opened by {}", self.client)
        }
    }
}

impl Tab {
    /// `edits` and `text` are the only unsaved state, so this is the whole definition of dirty.
    pub fn dirty(&self) -> bool {
        !self.edits.is_empty() || self.text.is_some()
    }

    /// What the YAML tab shows now: the draft, else the file; `None` while it loads.
    pub fn current_text(&self) -> Option<&str> {
        self.text
            .as_deref()
            .or_else(|| self.saved.as_ref().map(|saved| saved.text.as_str()))
    }

    /// What the form panes show: the YAML draft once parsed, else the file, with the field edits
    /// laid over it. `None` while it loads.
    pub fn data(&self) -> Option<Value> {
        let saved = self.saved.as_ref()?;
        let base = self
            .text_data
            .as_ref()
            .filter(|_| self.text.is_some())
            .unwrap_or(&saved.data);
        Some(project(base, &self.edits))
    }

    /// A YAML draft the form panes cannot show yet: the shell is asked to parse it.
    pub fn unparsed_text(&self) -> Option<&str> {
        self.text.as_deref().filter(|_| self.text_data.is_none())
    }
}

/// A draft that reads the same as the file is no draft, so its dot goes: undoing a Format, a
/// Beautify or a keystroke commits the file's own text again, and only Save used to clear it.
fn drop_draft_matching_file(tab: &mut Tab) {
    let Some(saved) = &tab.saved else {
        return;
    };
    if tab.text.as_ref() == Some(&saved.text) {
        tab.text = None;
        tab.text_data = None;
    }
    if tab.text.is_none() && !tab.edits.is_empty() && project(&saved.data, &tab.edits) == saved.data {
        tab.edits.clear();
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tabs {
    pub tabs: Vec<Tab>,
    pub active: Option<String>,
    /// Bumped by every request to look at a tab, the active one included: `revealEditor` in
    /// `stores/tabs.ts`, which is what dismisses an overlay covering the editor.
    pub activations: u64,
}

impl Tabs {
    pub fn find(&self, node_id: &str) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.node_id == node_id)
    }

    /// An open tab is only activated; a new one goes last and becomes active.
    pub fn open(&mut self, node: &CatalogNode) {
        self.push(node);
        self.active = Some(node.id.clone());
        self.activations += 1;
    }

    /// An agent's open that does not take the reader's place: the tab goes last, or stays where
    /// it is, and the active tab, the selection and the focus stay with the reader.
    pub fn open_background(&mut self, node: &CatalogNode) {
        self.push(node);
        if self.active.is_none() {
            self.active = Some(node.id.clone());
        }
    }

    /// Marks a tab as an agent's doing. An agent that edits a tab the reader opened does not
    /// thereby own it: only `opened` lets it close the tab again.
    pub fn mark_agent(&mut self, node_id: &str, client: &str, opened: bool, edited: bool) {
        self.update(node_id, |tab| {
            let same = tab.agent.as_ref().is_some_and(|mark| mark.client == client);
            let was = tab.agent.take().filter(|_| same);
            tab.agent = Some(AgentMark {
                client: client.to_owned(),
                opened: opened || was.as_ref().is_some_and(|mark| mark.opened),
                edited: edited || was.as_ref().is_some_and(|mark| mark.edited),
            });
        });
    }

    /// A tab no catalog node holds, a connection's (record 133): opened and activated like a
    /// node's, and kept by a catalog that does not list it.
    pub fn open_document(&mut self, node_id: &str, title: &str, kind: DocumentKind) {
        self.push_tab(node_id, title, kind);
        self.active = Some(node_id.to_owned());
        self.activations += 1;
    }

    fn push(&mut self, node: &CatalogNode) {
        self.push_tab(&node.id, &node.name, node.kind.into());
    }

    fn push_tab(&mut self, node_id: &str, title: &str, kind: DocumentKind) {
        if self.find(node_id).is_none() {
            self.tabs.push(Tab {
                node_id: node_id.to_owned(),
                title: title.to_owned(),
                kind,
                sub_tab: DEFAULT_SUB_TAB,
                script_phase: None,
                body_view: BodyView::Edit,
                params_view: BodyView::Edit,
                saved: None,
                edits: Vec::new(),
                text: None,
                text_data: None,
                loading: true,
                error: None,
                conflicted: false,
                orphaned: false,
                agent: None,
            });
        }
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

    /// Closes every tab but `node_id`, which becomes the active one.
    pub fn close_others(&mut self, node_id: &str) {
        if self.find(node_id).is_none() {
            return;
        }
        self.tabs.retain(|tab| tab.node_id == node_id);
        self.activate(node_id);
    }

    pub fn close_all(&mut self) {
        self.tabs.clear();
        self.active = None;
    }

    pub fn activate(&mut self, node_id: &str) {
        if self.find(node_id).is_some() {
            self.active = Some(node_id.to_owned());
            self.activations += 1;
        }
    }

    /// Moves a tab to `to`, counted in the list without it. Electron's strip cannot reorder; the
    /// Rust one can, by dragging or with Alt+Left and Alt+Right on a focused tab.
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

    pub fn get(&self, node_id: &str) -> Option<&Tab> {
        self.tabs.iter().find(|tab| tab.node_id == node_id)
    }

    fn update(&mut self, node_id: &str, change: impl FnOnce(&mut Tab)) {
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.node_id == node_id) {
            change(tab);
        }
    }

    pub fn set_sub_tab(&mut self, node_id: &str, sub_tab: SubTab) {
        self.update(node_id, |tab| tab.sub_tab = sub_tab);
    }

    pub fn set_script_phase(&mut self, node_id: &str, phase: &str) {
        self.update(node_id, |tab| tab.script_phase = Some(phase.to_owned()));
    }

    pub fn set_body_view(&mut self, node_id: &str, view: BodyView) {
        self.update(node_id, |tab| tab.body_view = view);
    }

    pub fn set_params_view(&mut self, node_id: &str, view: BodyView) {
        self.update(node_id, |tab| tab.params_view = view);
    }

    pub fn loaded(&mut self, document: NodeDocument) {
        let node_id = document.node_id.clone();
        self.update(&node_id, |tab| {
            tab.saved = Some(document);
            tab.loading = false;
            tab.error = None;
            tab.orphaned = false;
        });
    }

    /// A read that failed. On an orphaned tab with a copy in hand the failure is only the gone
    /// file, which the banner already says, so the copy stays on screen.
    pub fn failed(&mut self, node_id: &str, error: EngineError) {
        self.update(node_id, |tab| {
            tab.loading = false;
            if !(tab.orphaned && tab.saved.is_some()) {
                tab.error = Some(error);
            }
        });
    }

    /// Last write wins per field path, so a cell typed into twenty times contributes one edit.
    pub fn set_field(&mut self, node_id: &str, edit: FieldEdit) {
        self.update(node_id, |tab| {
            tab.edits.retain(|existing| existing.path != edit.path);
            tab.edits.push(edit);
            drop_draft_matching_file(tab);
        });
    }

    pub fn set_text(&mut self, node_id: &str, text: String) {
        self.update(node_id, |tab| {
            if tab.text.as_ref() != Some(&text) {
                tab.text = Some(text);
                tab.text_data = None;
            }
            drop_draft_matching_file(tab);
        });
    }

    /// The shell's parse of a draft, kept only while the tab still holds that very text: a
    /// keystroke made while the parse was on its way makes it stale.
    pub fn parsed_text(&mut self, node_id: &str, text: &str, data: Value) {
        self.update(node_id, |tab| {
            if tab.text.as_deref() == Some(text) {
                tab.text_data = Some(data);
            }
        });
    }

    /// The engine wrote the draft: what it read back is the new baseline.
    pub fn saved(&mut self, node_id: &str, document: Option<NodeDocument>) {
        self.update(node_id, |tab| {
            if let Some(document) = document {
                tab.saved = Some(document);
            }
            tab.edits.clear();
            tab.text = None;
            tab.text_data = None;
            tab.conflicted = false;
            tab.orphaned = false;
            // Saved or thrown away, the agent's edits are no longer news; an agent's open still is.
            if let Some(mark) = &mut tab.agent {
                mark.edited = false;
            }
            tab.agent = tab.agent.take().filter(|mark| mark.opened);
        });
    }

    /// The conflict banner's Take theirs: the draft goes, and the caller reads the file again.
    pub fn discard(&mut self, node_id: &str) {
        self.saved(node_id, None);
    }

    /// `markConflicted`: someone else wrote the file under unsaved work.
    pub fn conflict(&mut self, node_id: &str) {
        self.update(node_id, |tab| tab.conflicted = true);
    }

    /// `markOrphaned`: the file is gone from under the tab.
    pub fn orphan(&mut self, node_id: &str) {
        self.update(node_id, |tab| tab.orphaned = true);
    }

    /// A renamed or moved flow's tab takes the node's new id and stays where it is, active if it
    /// was; the caller reads the file again under that id (decision 116).
    pub fn rekey(&mut self, from: &str, to: &str) -> bool {
        if from == to || self.find(to).is_some() {
            return false;
        }
        let Some(at) = self.find(from) else {
            return false;
        };
        let tab = &mut self.tabs[at];
        tab.node_id = to.to_owned();
        tab.orphaned = false;
        tab.error = None;
        if let Some(saved) = &mut tab.saved {
            saved.node_id = to.to_owned();
        }
        if self.active.as_deref() == Some(from) {
            self.active = Some(to.to_owned());
        }
        true
    }

    pub fn retitle(&mut self, node_id: &str, title: String) {
        self.update(node_id, |tab| tab.title = title);
    }

    /// The conflict banner's Keep mine: the draft stays, and the next save overwrites the file.
    pub fn keep_mine(&mut self, node_id: &str) {
        self.update(node_id, |tab| tab.conflicted = false);
    }

    /// A catalog arrived (`orphanMissingTabs`): tabs whose node is gone stay open, orphaned, and
    /// the rest take the node's current name. Only a delete from inside the app closes a tab. A
    /// clean orphan whose node is back is whole again: a saved agent draft leaves its row a moment
    /// before the catalog brings the file's (record 100).
    pub fn retain_known(&mut self, find: impl Fn(&str) -> Option<String>) {
        for tab in &mut self.tabs {
            if tab.kind == DocumentKind::Connection {
                continue;
            }
            match find(&tab.node_id) {
                Some(name) => {
                    tab.title = name;
                    if tab.orphaned && !tab.dirty() {
                        tab.orphaned = false;
                    }
                }
                None => {
                    tab.orphaned = true;
                    // A read raced the catalog to the deletion and lost: its "cannot read" is the
                    // gone file, which the orphan banner says properly over the last good copy.
                    if tab.saved.is_some() {
                        tab.error = None;
                        tab.loading = false;
                    }
                }
            }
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
    fn given_an_agent_open_in_the_background_when_opened_then_the_reader_keeps_their_tab() {
        let mut tabs = three();
        let before = tabs.activations;
        tabs.open_background(&request("d", "p", 1000.0, 1));
        assert_eq!(ids(&tabs), ["a", "b", "c", "d"]);
        assert_eq!(tabs.active.as_deref(), Some("c"));
        assert_eq!(tabs.activations, before);
        let mut empty = Tabs::default();
        empty.open_background(&request("d", "p", 1000.0, 1));
        assert_eq!(empty.active.as_deref(), Some("d"));
    }

    #[test]
    fn given_an_agent_edit_when_saved_then_the_edit_mark_goes_and_the_open_mark_stays() {
        let mut tabs = three();
        tabs.mark_agent("a", "Claude Code", true, false);
        tabs.mark_agent("a", "Claude Code", false, true);
        let mark = tabs.get("a").unwrap().agent.clone().unwrap();
        assert!(mark.opened && mark.edited);
        assert_eq!(mark.title(), "Edited by Claude Code");
        tabs.saved("a", None);
        let mark = tabs.get("a").unwrap().agent.clone().unwrap();
        assert!(mark.opened && !mark.edited);
        tabs.mark_agent("b", "Claude Code", false, true);
        tabs.discard("b");
        assert_eq!(tabs.get("b").unwrap().agent, None);
    }

    #[test]
    fn given_a_second_agent_when_it_edits_then_it_does_not_inherit_the_first_ones_open() {
        let mut tabs = three();
        tabs.mark_agent("a", "Claude Code", true, false);
        tabs.mark_agent("a", "OpenCode", false, true);
        let mark = tabs.get("a").unwrap().agent.clone().unwrap();
        assert_eq!(mark.client, "OpenCode");
        assert!(!mark.opened);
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
    fn given_three_tabs_when_the_others_are_closed_then_only_that_one_stays_and_is_active() {
        let mut tabs = three();
        tabs.close_others("a");
        assert_eq!(ids(&tabs), ["a"]);
        assert_eq!(tabs.active.as_deref(), Some("a"));
        tabs.close_others("missing");
        assert_eq!(ids(&tabs), ["a"]);
    }

    #[test]
    fn given_three_tabs_when_all_are_closed_then_none_is_left_or_active() {
        let mut tabs = three();
        tabs.close_all();
        assert!(tabs.tabs.is_empty());
        assert_eq!(tabs.active, None);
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
    fn given_a_conflicted_tab_when_kept_or_discarded_then_the_draft_follows_the_choice() {
        let mut tabs = three();
        let edit = FieldEdit {
            path: vec![protocol::PathStep::Key("url".to_owned())],
            value: Some(serde_json::json!("x")),
        };
        tabs.set_field("a", edit.clone());
        tabs.conflict("a");
        assert!(tabs.get("a").unwrap().conflicted);
        tabs.keep_mine("a");
        let kept = tabs.get("a").unwrap();
        assert!(!kept.conflicted && kept.dirty());
        tabs.conflict("a");
        tabs.discard("a");
        let discarded = tabs.get("a").unwrap();
        assert!(!discarded.conflicted && !discarded.dirty());
        tabs.set_field("b", edit);
        tabs.conflict("b");
        tabs.saved("b", None);
        assert!(!tabs.get("b").unwrap().conflicted);
    }

    #[test]
    fn given_a_new_catalog_when_retained_then_missing_tabs_are_orphaned_and_names_follow() {
        let mut tabs = three();
        tabs.retain_known(|id| (id != "b").then(|| format!("{id}!")));
        assert_eq!(ids(&tabs), ["a", "b", "c"]);
        assert_eq!(tabs.tabs[0].title, "a!");
        assert!(tabs.get("b").unwrap().orphaned && !tabs.get("a").unwrap().orphaned);
        tabs.saved("b", None);
        assert!(!tabs.get("b").unwrap().orphaned);
    }

    #[test]
    fn given_an_orphan_whose_node_is_back_when_retained_then_only_a_clean_one_is_whole_again() {
        let mut tabs = three();
        tabs.retain_known(|id| (id == "a").then(|| id.to_owned()));
        tabs.set_text("c", "edited".to_owned());
        tabs.retain_known(|id| Some(id.to_owned()));
        assert!(!tabs.get("b").unwrap().orphaned);
        assert!(tabs.get("c").unwrap().orphaned);
    }

    fn edit(path: &str, value: &str) -> FieldEdit {
        FieldEdit {
            path: vec![path.into()],
            value: Some(value.into()),
        }
    }

    #[test]
    fn given_one_cell_typed_into_repeatedly_when_edited_then_one_edit_is_pending() {
        let mut tabs = three();
        for value in ["h", "ho", "host"] {
            tabs.set_field("a", edit("url", value));
        }
        tabs.set_field("a", edit("method", "POST"));
        tabs.set_field("a", edit("url", "host:1"));
        let tab = tabs.get("a").unwrap();
        assert_eq!(tab.edits, [edit("method", "POST"), edit("url", "host:1")]);
        assert!(tab.dirty());
        assert!(!tabs.get("b").unwrap().dirty());
    }

    #[test]
    fn given_a_query_formatted_when_undone_back_to_the_file_then_the_tab_is_clean_again() {
        let mut tabs = three();
        let one_line = "UPDATE orders SET status = 'cancelled' WHERE status = 'pending'";
        loaded(&mut tabs, "b", serde_json::json!({ "query": one_line }));
        tabs.set_field("b", edit("query", "UPDATE\n  orders\nSET\n  status = 'cancelled'"));
        assert!(tabs.get("b").unwrap().dirty());
        tabs.set_field("b", edit("query", one_line));
        assert!(!tabs.get("b").unwrap().dirty());
    }

    #[test]
    fn given_two_fields_edited_when_one_is_put_back_then_the_tab_stays_dirty_until_both_are() {
        let mut tabs = three();
        loaded(&mut tabs, "b", serde_json::json!({"url": "file", "method": "GET"}));
        tabs.set_field("b", edit("url", "draft"));
        tabs.set_field("b", edit("method", "POST"));
        tabs.set_field("b", edit("url", "file"));
        assert!(tabs.get("b").unwrap().dirty());
        tabs.set_field("b", edit("method", "GET"));
        let tab = tabs.get("b").unwrap();
        assert!(!tab.dirty());
        assert!(tab.edits.is_empty());
    }

    #[test]
    fn given_a_yaml_draft_when_typed_back_to_the_file_then_the_tab_is_clean_again() {
        let mut tabs = three();
        tabs.loaded(NodeDocument {
            node_id: "b".to_owned(),
            file: "/ws/b".to_owned(),
            kind: DocumentKind::Request,
            text: "url: file\n".to_owned(),
            data: serde_json::json!({"url": "file"}),
        });
        tabs.set_text("b", "url: draft\n".into());
        tabs.parsed_text("b", "url: draft\n", serde_json::json!({"url": "draft"}));
        tabs.set_field("b", edit("url", "file"));
        assert!(tabs.get("b").unwrap().dirty());
        tabs.set_text("b", "url: file\n".into());
        let tab = tabs.get("b").unwrap();
        assert!(!tab.dirty());
        assert_eq!(tab.text_data, None);
    }

    #[test]
    fn given_a_yaml_draft_when_saved_then_the_tab_is_clean_again() {
        let mut tabs = three();
        tabs.set_text("b", "x: 1".into());
        assert!(tabs.get("b").unwrap().dirty());
        tabs.saved("b", None);
        assert!(!tabs.get("b").unwrap().dirty());
    }

    fn loaded(tabs: &mut Tabs, node_id: &str, data: Value) {
        tabs.loaded(NodeDocument {
            node_id: node_id.to_owned(),
            file: format!("/ws/{node_id}"),
            kind: DocumentKind::Request,
            text: String::new(),
            data,
        });
    }

    #[test]
    fn given_a_parsed_yaml_draft_when_the_form_reads_the_tab_then_it_shows_the_draft() {
        let mut tabs = three();
        loaded(&mut tabs, "b", serde_json::json!({"url": "file", "method": "GET"}));
        tabs.set_text("b", "url: draft".into());
        assert_eq!(tabs.get("b").unwrap().unparsed_text(), Some("url: draft"));
        assert_eq!(tabs.get("b").unwrap().data().unwrap()["url"], "file");
        tabs.parsed_text("b", "url: draft", serde_json::json!({"url": "draft"}));
        tabs.set_field("b", edit("method", "POST"));
        let tab = tabs.get("b").unwrap();
        assert_eq!(tab.unparsed_text(), None);
        assert_eq!(
            tab.data().unwrap(),
            serde_json::json!({"url": "draft", "method": "POST"})
        );
    }

    #[test]
    fn given_a_draft_typed_on_when_an_old_parse_arrives_then_it_is_dropped() {
        let mut tabs = three();
        loaded(&mut tabs, "b", serde_json::json!({"url": "file"}));
        tabs.set_text("b", "url: one".into());
        tabs.set_text("b", "url: two".into());
        tabs.parsed_text("b", "url: one", serde_json::json!({"url": "one"}));
        assert_eq!(tabs.get("b").unwrap().data().unwrap()["url"], "file");
        tabs.parsed_text("b", "url: two", serde_json::json!({"url": "two"}));
        tabs.set_text("b", "url: three".into());
        assert_eq!(tabs.get("b").unwrap().data().unwrap()["url"], "file");
        tabs.saved("b", None);
        assert_eq!(tabs.get("b").unwrap().text_data, None);
    }

    #[test]
    fn given_a_tab_in_preview_when_reopened_then_its_view_is_edit() {
        let mut tabs = three();
        tabs.set_body_view("a", BodyView::Preview);
        tabs.close("a");
        tabs.open(&request("a", "p", 1000.0, 1));
        assert_eq!(tabs.get("a").unwrap().body_view, BodyView::Edit);
        assert_eq!(tabs.get("b").unwrap().body_view, BodyView::Edit);
    }

    #[test]
    fn given_two_tabs_when_one_previews_its_params_then_only_that_tab_changes() {
        let mut tabs = three();
        tabs.set_params_view("a", BodyView::Preview);
        assert_eq!(tabs.get("a").unwrap().params_view, BodyView::Preview);
        assert_eq!(tabs.get("a").unwrap().body_view, BodyView::Edit);
        assert_eq!(tabs.get("b").unwrap().params_view, BodyView::Edit);
        tabs.close("a");
        tabs.open(&request("a", "p", 1000.0, 1));
        assert_eq!(tabs.get("a").unwrap().params_view, BodyView::Edit);
    }

    #[test]
    fn given_a_remembered_sub_tab_the_list_lacks_when_resolved_then_the_first_entry_wins() {
        let entries = [
            SubTabEntry {
                id: SubTab::Params,
                label: "Metadata",
            },
            SubTabEntry {
                id: SubTab::Body,
                label: "Message",
            },
        ];
        assert_eq!(resolve_sub_tab(&entries, SubTab::Body), SubTab::Body);
        assert_eq!(resolve_sub_tab(&entries, SubTab::Auth), SubTab::Params);
    }
}
