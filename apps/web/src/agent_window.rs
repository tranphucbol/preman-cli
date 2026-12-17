//! The window's side of the agents (record 099): what they are doing, pushed whole by the shell
//! as `McpLive`, and the requests they make of the window, answered one by one. A request acts on
//! the stores exactly as the reader's own clicks do, so a tab an agent opened is an ordinary tab.

use std::collections::{HashMap, HashSet};

use dioxus::core::spawn_forever;
use dioxus::prelude::*;
use protocol::mcp::{McpLive, McpUiAnswer, McpUiCall, McpUiRequest};
use protocol::scratch::{ScratchItem, ScratchList};
use serde_json::{Value, json};

use crate::bridge;
use crate::dom;
use crate::editor;
use crate::layout::LayoutStore;
use crate::model::agents::{self, apply_edits, revision};
use crate::session::{self, SessionStore};
use crate::workspace::WorkspaceStore;

/// How often the clock the durations and "8 min ago" read moves, while a call runs and while not.
const TICK_RUNNING_MS: u32 = 1_000;
const TICK_IDLE_MS: u32 = 15_000;
/// How long a read waits for a tab it just opened to load, in steps of `LOAD_STEP_MS`.
const LOAD_STEPS: u32 = 120;
const LOAD_STEP_MS: u32 = 25;

#[derive(Clone, Copy)]
pub struct AgentsStore {
    pub live: Signal<McpLive>,
    /// Epoch milliseconds, moved by a tick rather than read at render, so a row re-renders only
    /// when the clock its words depend on moves.
    pub now: Signal<u64>,
    /// The Agents section's folded agents and requests; open is the default, and a fold lasts
    /// as long as the window, as the calls under it do.
    pub folded: Signal<HashSet<String>>,
}

impl AgentsStore {
    pub fn chip(&self) -> Option<agents::Chip> {
        agents::chip(&self.live.read(), (self.now)())
    }

    pub fn is_folded(&self, key: &str) -> bool {
        self.folded.read().contains(key)
    }

    pub fn toggle(&self, key: &str) {
        let mut folded = self.folded;
        let mut folded = folded.write();
        if !folded.remove(key) {
            folded.insert(key.to_owned());
        }
    }
}

fn epoch() -> u64 {
    dom::epoch_ms() as u64
}

/// Installs the store and the listeners; called once, from `App`.
pub fn use_agents(workspace: WorkspaceStore, session: SessionStore, layout: LayoutStore) -> AgentsStore {
    let store = use_context_provider(|| AgentsStore {
        live: Signal::new(McpLive::default()),
        now: Signal::new(epoch()),
        folded: Signal::new(HashSet::new()),
    });
    use_future(move || async move {
        let mut live = store.live;
        match bridge::mcp_live().await {
            Ok(read) => live.set(read),
            Err(error) => web_sys::console::info_1(&format!("mcp live not read: {}", error.message).into()),
        }
        if let Err(error) = bridge::listen(bridge::MCP_LIVE_EVENT, move |pushed: McpLive| live.set(pushed)).await {
            web_sys::console::info_1(&format!("mcp live not followed: {error}").into());
        }
    });
    use_future(move || async move {
        let mut now = store.now;
        loop {
            let running = store.live.peek().calls.iter().any(|call| call.running());
            dom::sleep(if running { TICK_RUNNING_MS } else { TICK_IDLE_MS }).await;
            now.set(epoch());
        }
    });
    // A pushed call that is running moves the clock at once, so its row never starts stale.
    use_effect(move || {
        if store.live.read().calls.iter().any(|call| call.running()) {
            let mut now = store.now;
            now.set(epoch());
        }
    });
    // The drafts are the attached workspace's: read again whenever another one is attached.
    use_effect(move || {
        if (workspace.root)().is_some() {
            spawn(async move {
                match bridge::scratch_list().await {
                    Ok(list) => take_drafts(workspace, list),
                    Err(error) => web_sys::console::info_1(&format!("drafts not read: {}", error.message).into()),
                }
            });
        }
    });
    use_future(move || async move {
        let followed = bridge::listen(bridge::SCRATCH_EVENT, move |list: ScratchList| {
            take_drafts(workspace, list)
        })
        .await;
        if let Err(error) = followed {
            web_sys::console::info_1(&format!("drafts not followed: {error}").into());
        }
    });
    use_future(move || async move {
        let handled = bridge::listen(bridge::MCP_UI_EVENT, move |call: McpUiCall| {
            spawn_forever(async move {
                let answer = answer(workspace, session, layout, call.request).await;
                if let Err(error) = bridge::mcp_ui_answer(call.request_id, &answer).await {
                    web_sys::console::warn_1(&format!("mcp answer not delivered: {}", error.message).into());
                }
            });
        })
        .await;
        if let Err(error) = handled {
            web_sys::console::info_1(&format!("mcp requests not followed: {error}").into());
        }
    });
    store
}

/// Lays the drafts into the tree, and into the open tabs they stand in for. A tab the reader has
/// typed into is not overwritten: the conflict banner asks which to keep, as it does when someone
/// else writes the file.
pub(crate) fn take_drafts(workspace: WorkspaceStore, list: ScratchList) {
    workspace.apply_scratch(list);
    let drafts = workspace.scratch.peek().clone();
    let mut tabs = workspace.tabs;
    for item in drafts {
        let (current, agents_own) = {
            let tabs = tabs.peek();
            let Some(tab) = tabs.get(&item.node_id) else { continue };
            if tab.saved.is_none() {
                // Still loading: the load lays the draft over what it reads.
                continue;
            }
            let agents_own =
                !tab.dirty() || (tab.edits.is_empty() && tab.agent.as_ref().is_some_and(|mark| mark.edited));
            (tab.current_text().map(str::to_owned), agents_own)
        };
        if current.as_deref() == Some(item.text.as_str()) {
            continue;
        }
        let mut tabs = tabs.write();
        if agents_own {
            tabs.set_text(&item.node_id, item.text.clone());
            tabs.mark_agent(&item.node_id, draft_author(&item), false, true);
        } else {
            tabs.conflict(&item.node_id);
        }
    }
}

/// Who wrote a draft, for the marks; an agent that gave no name is still an agent.
pub fn draft_author(item: &ScratchItem) -> &str {
    item.client.as_deref().unwrap_or(agents::UNNAMED_AGENT)
}

fn done(data: Value) -> McpUiAnswer {
    McpUiAnswer::Done { data }
}

fn refused(message: impl Into<String>, details: Vec<String>) -> McpUiAnswer {
    McpUiAnswer::Refused {
        message: message.into(),
        details,
    }
}

fn no_tab(node_id: &str) -> McpUiAnswer {
    refused(
        format!("no tab holds \"{node_id}\""),
        vec!["open_request opens it; list_tabs lists the tabs".to_owned()],
    )
}

async fn answer(
    workspace: WorkspaceStore,
    session: SessionStore,
    layout: LayoutStore,
    request: McpUiRequest,
) -> McpUiAnswer {
    match request {
        McpUiRequest::Open { node_id, client, show } => open(workspace, layout, &node_id, &client, show),
        McpUiRequest::Reveal { node_id } => {
            show_collections(layout);
            workspace.reveal_node(&node_id);
            done(json!({ "revealed": node_id }))
        }
        McpUiRequest::Tabs => done(tabs(workspace)),
        McpUiRequest::Read { node_id } => read(workspace, &node_id).await,
        McpUiRequest::Edit {
            node_id,
            client,
            edits,
            revision: expected,
        } => edit(workspace, &node_id, &client, &edits, expected.as_deref()).await,
        McpUiRequest::Save { node_id } => {
            if session::commit_and_save(session, workspace, &node_id).await {
                done(json!({ "saved": node_id }))
            } else {
                refused(
                    format!("\"{node_id}\" could not be saved"),
                    vec!["the window shows why on the tab".to_owned()],
                )
            }
        }
        McpUiRequest::SelectEnvironment { name } => {
            session.choose_environment(name.clone());
            done(json!({ "environment": name }))
        }
        McpUiRequest::Close { node_id, client } => close(workspace, &node_id, &client),
    }
}

/// The reader may have folded the collections away; a reveal is pointless behind a fold.
fn show_collections(layout: LayoutStore) {
    let mut open = layout.sidebar_open;
    if !*open.peek() {
        open.set(true);
    }
    let mut sections = layout.sections;
    if !sections.peek().collections {
        sections.write().collections = true;
    }
}

fn open(workspace: WorkspaceStore, layout: LayoutStore, node_id: &str, client: &str, show: bool) -> McpUiAnswer {
    let tree = workspace.tree.peek().clone();
    let Some(node) = tree.get(node_id) else {
        return refused(
            format!("the window has no \"{node_id}\" yet"),
            vec!["call again in a moment".to_owned()],
        );
    };
    let fresh = workspace.tabs.peek().find(node_id).is_none();
    if show {
        show_collections(layout);
        session::open_node(workspace, node_id);
        workspace.reveal_node(node_id);
    } else {
        let mut tabs = workspace.tabs;
        tabs.write().open_background(node);
        if fresh {
            session::load(workspace, node_id.to_owned());
        }
    }
    if fresh {
        let mut tabs = workspace.tabs;
        tabs.write().mark_agent(node_id, client, true, false);
    }
    done(json!({ "tab": node_id }))
}

fn tabs(workspace: WorkspaceStore) -> Value {
    let tabs = workspace.tabs.peek();
    Value::Array(
        tabs.tabs
            .iter()
            .map(|tab| {
                json!({
                    "tab": tab.node_id,
                    "title": tab.title,
                    "active": tabs.active.as_deref() == Some(tab.node_id.as_str()),
                    "dirty": tab.dirty(),
                    "agent": tab.agent.as_ref().map(|mark| mark.client.clone()),
                })
            })
            .collect(),
    )
}

/// The tab's text once it has loaded; `Err` with the answer when it has no tab or cannot load.
async fn loaded_text(workspace: WorkspaceStore, node_id: &str) -> Result<String, McpUiAnswer> {
    for _ in 0..LOAD_STEPS {
        {
            let tabs = workspace.tabs.peek();
            let Some(tab) = tabs.get(node_id) else {
                return Err(no_tab(node_id));
            };
            if let Some(error) = &tab.error {
                return Err(refused(
                    format!("\"{node_id}\" did not load: {}", error.message),
                    error.details.clone(),
                ));
            }
            if let Some(text) = tab.current_text() {
                return Ok(text.to_owned());
            }
        }
        dom::sleep(LOAD_STEP_MS).await;
    }
    Err(refused(
        format!("\"{node_id}\" is still loading"),
        vec!["call again in a moment".to_owned()],
    ))
}

async fn read(workspace: WorkspaceStore, node_id: &str) -> McpUiAnswer {
    // What the reader typed a moment ago is part of the draft the agent reads.
    editor::flush();
    dom::sleep(0).await;
    let text = match loaded_text(workspace, node_id).await {
        Ok(text) => text,
        Err(answer) => return answer,
    };
    let tabs = workspace.tabs.peek();
    let Some(tab) = tabs.get(node_id) else {
        return no_tab(node_id);
    };
    done(json!({
        "tab": node_id,
        "active": tabs.active.as_deref() == Some(node_id),
        "dirty": tab.dirty(),
        "agent": tab.agent.as_ref().map(|mark| mark.client.clone()),
        "revision": revision(&text),
        "text": text,
    }))
}

async fn edit(
    workspace: WorkspaceStore,
    node_id: &str,
    client: &str,
    edits: &[protocol::mcp::McpTextEdit],
    expected: Option<&str>,
) -> McpUiAnswer {
    editor::flush();
    dom::sleep(0).await;
    let text = match loaded_text(workspace, node_id).await {
        Ok(text) => text,
        Err(answer) => return answer,
    };
    if workspace
        .tabs
        .peek()
        .get(node_id)
        .is_some_and(|tab| !tab.edits.is_empty())
    {
        return refused(
            format!("\"{node_id}\" has unsaved form edits"),
            vec!["the user saves or discards them first".to_owned()],
        );
    }
    let now = revision(&text);
    if let Some(expected) = expected
        && expected != now
    {
        return refused(
            format!("\"{node_id}\" changed since revision {expected}"),
            vec![format!("read_tab shows it at revision {now}")],
        );
    }
    let next = match apply_edits(&text, edits) {
        Ok(next) => next,
        Err(refusal) => return refused(refusal.message, refusal.details),
    };
    let mut tabs = workspace.tabs;
    {
        let mut tabs = tabs.write();
        tabs.set_text(node_id, next.clone());
        tabs.mark_agent(node_id, client, false, true);
    }
    // The shell keeps `text` as the draft and takes it out of what the agent is told.
    done(json!({ "tab": node_id, "revision": revision(&next), "dirty": true, "text": next }))
}

fn close(workspace: WorkspaceStore, node_id: &str, client: &str) -> McpUiAnswer {
    let (owned, dirty) = {
        let tabs = workspace.tabs.peek();
        let Some(tab) = tabs.get(node_id) else {
            return no_tab(node_id);
        };
        let owned = tab
            .agent
            .as_ref()
            .is_some_and(|mark| mark.opened && mark.client == client);
        // A tab that shows only its draft loses nothing by closing: the draft stays in the tree.
        let drafted = workspace
            .draft(node_id)
            .is_some_and(|item| tab.edits.is_empty() && tab.current_text() == Some(item.text.as_str()));
        (owned, tab.dirty() && !drafted)
    };
    if !owned {
        return refused(
            format!("\"{node_id}\" is the user's tab"),
            vec!["close_tab closes only tabs this agent opened".to_owned()],
        );
    }
    if dirty {
        return refused(
            format!("\"{node_id}\" has unsaved changes"),
            vec!["the user saves or discards them".to_owned()],
        );
    }
    workspace.close(node_id);
    done(json!({ "closed": node_id }))
}

/// What an agent holds now and why, by request id: a tab it opened or edited, a draft it keeps,
/// or a run of its still in flight. `true` while it runs, so the mark can say so.
pub fn held(
    tabs: &crate::model::tabs::Tabs,
    scratch: &[ScratchItem],
    live: &McpLive,
    tree: &crate::model::tree::Tree,
) -> HashMap<String, (String, bool)> {
    let mut held: HashMap<String, (String, bool)> = tabs
        .tabs
        .iter()
        .filter_map(|tab| {
            tab.agent
                .as_ref()
                .map(|mark| (tab.node_id.clone(), (mark.title(), false)))
        })
        .collect();
    for item in scratch {
        let title = if item.is_new() {
            format!("Drafted by {}; not in the collection until saved", draft_author(item))
        } else {
            format!("Edited by {}; the file is unchanged until saved", draft_author(item))
        };
        held.insert(item.node_id.clone(), (title, false));
    }
    for call in live.calls.iter().filter(|call| call.running()) {
        let Some(node) = call.target.as_deref().and_then(|target| tree.get(target)) else {
            continue;
        };
        held.insert(
            node.id.clone(),
            (format!("{} is running it", agents::agent_name(call)), true),
        );
    }
    held
}
