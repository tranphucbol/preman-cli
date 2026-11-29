//! What the window looked like in a workspace, kept in the app data so reopening it puts the tabs,
//! the drafts, the folds and the environment back. Port of `persist.ts`.
//!
//! The snapshot is written on a debounce: the first change starts the clock and later ones ride
//! it, so typing into a draft writes once per pause rather than once per key. Leaving a workspace
//! writes what is pending before its stores are cleared.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;

use dioxus::core::spawn_forever;
use dioxus::prelude::*;
use protocol::session::{SessionDraft, SessionSnapshot};
use protocol::{FieldEdit, SessionTab};

use crate::bridge;
use crate::dom;
use crate::model::tabs::SubTab;
use crate::session::SessionStore;
use crate::workspace::WorkspaceStore;

/// `DRAFT_PERSIST_DEBOUNCE_MS` in `persist.ts`.
pub const DRAFT_PERSIST_DEBOUNCE_MS: u32 = 800;

thread_local! {
    /// The workspace being persisted, and the snapshot last written for it.
    static PERSISTING: RefCell<Option<Persisting>> = const { RefCell::new(None) };
    /// Bumped by every change; a pending write only lands if no later one started a new clock.
    static GENERATION: Cell<u64> = const { Cell::new(0) };
}

struct Persisting {
    root: String,
    written: Option<SessionSnapshot>,
    pending: bool,
}

/// `snapshotOf`: the open tabs in order, the active one, the folds, the environment as chosen
/// (absent when nobody chose), and a draft for each dirty tab.
pub fn snapshot(workspace: WorkspaceStore, session: SessionStore) -> SessionSnapshot {
    let tabs = workspace.tabs.peek();
    let mut collapsed_ids: Vec<String> = workspace.collapsed.peek().iter().cloned().collect();
    collapsed_ids.sort();
    SessionSnapshot {
        active_environment: session.environment.peek().clone(),
        active_node_id: tabs.active.clone(),
        collapsed_ids,
        tabs: tabs
            .tabs
            .iter()
            .map(|tab| SessionTab {
                node_id: tab.node_id.clone(),
                sub_tab: Some(tab.sub_tab.id().to_owned()),
            })
            .collect(),
        drafts: tabs
            .tabs
            .iter()
            .filter(|tab| tab.dirty())
            .map(|tab| SessionDraft {
                node_id: tab.node_id.clone(),
                edits: serde_json::to_value(&tab.edits).unwrap_or_default(),
                text: tab.text.clone(),
            })
            .collect(),
    }
}

/// `restoreCollapse`: the folds go back before the first catalog paints, so no folded group ever
/// flashes open.
pub fn restore_collapse(workspace: WorkspaceStore, snapshot: &SessionSnapshot) {
    let mut collapsed = workspace.collapsed;
    collapsed.set(snapshot.collapsed_ids.iter().cloned().collect::<HashSet<_>>());
}

/// `restoreOpenState`: the environment when it still exists, each tab whose node still exists
/// with its sub-tab, the drafts of the tabs that opened, and the active tab. Returns the tabs that
/// opened, for the caller to load.
pub fn restore_open_state(workspace: WorkspaceStore, session: SessionStore, snapshot: &SessionSnapshot) -> Vec<String> {
    match &snapshot.active_environment {
        Some(None) => {
            let mut environment = session.environment;
            environment.set(Some(None));
        }
        Some(Some(name)) if workspace.environments.peek().iter().any(|known| &known.name == name) => {
            let mut environment = session.environment;
            environment.set(Some(Some(name.clone())));
        }
        _ => {}
    }
    let tree = workspace.tree.peek().clone();
    let mut tabs = workspace.tabs;
    let mut opened = Vec::new();
    {
        let mut tabs = tabs.write();
        for tab in &snapshot.tabs {
            let Some(node) = tree.get(&tab.node_id) else {
                continue;
            };
            if tabs.find(&node.id).is_some() {
                continue;
            }
            tabs.open(node);
            if let Some(sub_tab) = tab.sub_tab.as_deref().and_then(SubTab::from_id) {
                tabs.set_sub_tab(&node.id, sub_tab);
            }
            opened.push(node.id.clone());
        }
        for draft in &snapshot.drafts {
            if !opened.contains(&draft.node_id) {
                continue;
            }
            for edit in read_edits(&draft.edits) {
                tabs.set_field(&draft.node_id, edit);
            }
            if let Some(text) = &draft.text {
                tabs.set_text(&draft.node_id, text.clone());
            }
        }
        if let Some(active) = snapshot
            .active_node_id
            .as_deref()
            .filter(|id| opened.iter().any(|open| open == id))
        {
            tabs.activate(active);
        }
    }
    if let Some(active) = snapshot
        .active_node_id
        .as_deref()
        .filter(|id| opened.iter().any(|open| open == id))
    {
        workspace.select(active);
    }
    opened
}

/// `readEdits`: each entry that is an edit; anything else a hand-edited file holds is skipped.
fn read_edits(edits: &serde_json::Value) -> Vec<FieldEdit> {
    edits
        .as_array()
        .map(|entries| {
            entries
                .iter()
                .filter_map(|entry| serde_json::from_value::<FieldEdit>(entry.clone()).ok())
                .collect()
        })
        .unwrap_or_default()
}

/// `startPersistence`: from now on, a change to the window's state writes it for `root`. `read` is
/// what the file held: whatever the window changed since (a tab opened while the catalog was still
/// painting) is written on the usual clock rather than taken as already saved.
pub fn start(root: String, read: Option<SessionSnapshot>, workspace: WorkspaceStore, session: SessionStore) {
    PERSISTING.with(|persisting| {
        persisting.replace(Some(Persisting {
            root,
            written: read,
            pending: false,
        }))
    });
    changed(workspace, session);
}

/// A change to the window's state: starts the clock unless one is running.
pub fn changed(workspace: WorkspaceStore, session: SessionStore) {
    let started = PERSISTING.with(|persisting| match persisting.borrow_mut().as_mut() {
        Some(state) if !state.pending => {
            state.pending = true;
            true
        }
        _ => false,
    });
    if !started {
        return;
    }
    let generation = GENERATION.with(|generation| {
        generation.set(generation.get() + 1);
        generation.get()
    });
    spawn_forever(async move {
        dom::sleep(DRAFT_PERSIST_DEBOUNCE_MS).await;
        if GENERATION.with(Cell::get) == generation {
            write(workspace, session).await;
        }
    });
}

/// `stopPersistence`: what is pending is written now, and nothing after. Awaited before the next
/// workspace's session is read, which may be this one's again (an engine restarted).
pub async fn stop(workspace: WorkspaceStore, session: SessionStore) {
    GENERATION.with(|generation| generation.set(generation.get() + 1));
    let pending = PERSISTING.with(|persisting| persisting.borrow().as_ref().is_some_and(|state| state.pending));
    let flush = pending.then(|| write(workspace, session));
    PERSISTING.with(|persisting| persisting.replace(None));
    if let Some(flush) = flush {
        flush.await;
    }
}

fn write(workspace: WorkspaceStore, session: SessionStore) -> impl Future<Output = ()> {
    let next = snapshot(workspace, session);
    let root = PERSISTING.with(|persisting| {
        let mut persisting = persisting.borrow_mut();
        let state = persisting.as_mut()?;
        state.pending = false;
        if state.written.as_ref() == Some(&next) {
            return None;
        }
        state.written = Some(next.clone());
        Some(state.root.clone())
    });
    async move {
        let Some(root) = root else {
            return;
        };
        if let Err(error) = bridge::save_session(&root, &next).await {
            web_sys::console::warn_1(&format!("session not saved: {}", error.message).into());
        }
    }
}

/// Watches what a snapshot is made of and calls `changed` when any of it moves.
#[component]
pub fn Persistence() -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    use_effect(move || {
        // Read to subscribe; the snapshot itself is taken when the clock runs out.
        let _ = workspace.tabs.read();
        let _ = workspace.collapsed.read();
        let _ = session.environment.read();
        changed(workspace, session);
    });
    rsx! {}
}
