//! What the window does with the connections of `.postman/connections.yaml` (record 134): read
//! them in the active environment, open one in a tab, write a tab back, test it, and rename,
//! duplicate or delete one. Every write is the engine's, which changes only the edited value.

use std::rc::Rc;

use dioxus::core::spawn_forever;
use dioxus::prelude::*;
use protocol::connection::{ConnectionDetail, ConnectionPlace, ConnectionTest, ConnectionUse, MovedPassword};
use protocol::{DocumentKind, EngineCall};

use crate::brand::brand_glyph;
use crate::bridge;
use crate::icons::ICON_SIZE;
use crate::model::connection::{
    self, Draft, NEW_TITLE, Tested, URL, delete_body, document, edit, is_new_tab, tab_id, use_path,
};
use crate::model::tabs::SubTab;
use crate::session::{Ask, Overlay, SessionStore};
use crate::workspace::WorkspaceStore;

/// A database's mark: the generic database glyph while the url names no database preman knows.
pub fn database_mark(database: Option<&str>) -> Element {
    brand_glyph(database, ICON_SIZE, "")
}

/// The environment the window sends with, which is the one a connection is read and tested in.
pub fn environment(session: SessionStore) -> Option<String> {
    session.environment.read().clone().flatten()
}

fn environment_now(session: SessionStore) -> Option<String> {
    session.environment.peek().clone().flatten()
}

/// Keeps `workspace.connections` read in the active environment: again after any catalog push
/// (the watcher sees `.postman/`), any write of a connection or of a variable.
pub fn use_connection_places(workspace: WorkspaceStore, session: SessionStore) {
    use_effect(move || {
        let root = workspace.root.read().clone();
        let _catalog = workspace.base.read();
        let _writes = workspace.connection_writes.read();
        let _variables = session.variable_writes.read();
        let environment = environment(session);
        if root.is_none() {
            return;
        }
        spawn(async move {
            if let Ok(places) =
                bridge::engine::<Vec<ConnectionPlace>>(EngineCall::SqlConnectionPlaces { environment }).await
            {
                let mut connections = workspace.connections;
                if *connections.peek() != places {
                    connections.set(places);
                }
            }
        });
    });
}

fn wrote(workspace: WorkspaceStore) {
    let mut writes = workspace.connection_writes;
    writes += 1;
}

/// Opens the connection `name` in its tab, reading it when the tab is new.
pub fn open(workspace: WorkspaceStore, session: SessionStore, name: &str) {
    let id = tab_id(name);
    let fresh = workspace.tabs.peek().find(&id).is_none();
    let mut tabs = workspace.tabs;
    tabs.write().open_document(&id, name, DocumentKind::Connection);
    let mut selected = workspace.selected;
    selected.set(None);
    if fresh {
        load(workspace, session, id, name.to_owned());
    }
}

fn load(workspace: WorkspaceStore, session: SessionStore, id: String, name: String) {
    let environment = environment_now(session);
    spawn_forever(async move {
        let answer = bridge::engine::<ConnectionDetail>(EngineCall::SqlConnectionRead { name, environment }).await;
        let mut tabs = workspace.tabs;
        match answer {
            Ok(detail) => tabs.write().loaded(document(
                &id,
                &Draft {
                    name: detail.name,
                    label: detail.label.unwrap_or_default(),
                    url: detail.url,
                },
            )),
            Err(error) => tabs.write().failed(&id, error),
        }
    });
}

/// A tab for a connection not written yet, on its Connection sub-tab.
pub fn create(workspace: WorkspaceStore) {
    let mut counter = workspace.new_connections;
    counter += 1;
    let id = connection::new_tab_id(counter());
    let mut tabs = workspace.tabs;
    let mut tabs = tabs.write();
    tabs.open_document(&id, NEW_TITLE, DocumentKind::Connection);
    tabs.loaded(document(&id, &Draft::default()));
    tabs.set_sub_tab(&id, SubTab::Connection);
    drop(tabs);
    let mut selected = workspace.selected;
    selected.set(None);
}

/// Writes the tab `node_id` back: a new entry, or the one it was read from under its new name.
/// The tab takes the saved name's id. `false` when the engine refused, and the draft stays.
pub async fn save(session: SessionStore, workspace: WorkspaceStore, node_id: &str) -> bool {
    let Some(tab) = workspace.tabs.peek().get(node_id).cloned() else {
        return true;
    };
    let Some(data) = tab.data() else {
        return true;
    };
    let draft = Draft::of(&data);
    let previous = tab
        .saved
        .as_ref()
        .map(|saved| Draft::of(&saved.data).name)
        .filter(|name| !name.is_empty() && !is_new_tab(node_id));
    let label = draft.label.trim().to_owned();
    let written = bridge::engine::<serde_json::Value>(EngineCall::SqlConnectionSave {
        previous,
        name: draft.name.clone(),
        url: draft.url.clone(),
        label: (!label.is_empty()).then(|| label.clone()),
    })
    .await;
    if let Err(error) = written {
        session.fail_on(node_id, error);
        return false;
    }
    let id = tab_id(&draft.name);
    let mut tabs = workspace.tabs;
    {
        let mut tabs = tabs.write();
        tabs.rekey(node_id, &id);
        tabs.retitle(&id, draft.name.clone());
        tabs.saved(&id, Some(document(&id, &Draft { label, ..draft })));
    }
    if id != node_id {
        let mut tests = workspace.connection_tests;
        let moved = tests.write().remove(node_id);
        if let Some(moved) = moved {
            tests.write().insert(id, moved);
        }
    }
    wrote(workspace);
    true
}

/// Tests the url the tab holds now, saved or not, in the active environment.
pub fn test(workspace: WorkspaceStore, session: SessionStore, node_id: &str) {
    let Some(url) = workspace
        .tabs
        .peek()
        .get(node_id)
        .and_then(|tab| tab.data())
        .map(|data| Draft::of(&data).url)
    else {
        return;
    };
    let environment = environment_now(session);
    let node_id = node_id.to_owned();
    let mut tests = workspace.connection_tests;
    tests.write().insert(
        node_id.clone(),
        Tested {
            url: url.clone(),
            environment: environment.clone(),
            outcome: None,
        },
    );
    spawn_forever(async move {
        let answer = bridge::engine::<ConnectionTest>(EngineCall::SqlConnectionTest {
            url: url.clone(),
            environment: environment.clone(),
        })
        .await;
        let mut tests = workspace.connection_tests;
        // A later test of the same tab owns the pane; this answer is stale.
        if tests
            .peek()
            .get(&node_id)
            .is_some_and(|tested| tested.url != url || tested.outcome.is_some())
        {
            return;
        }
        tests.write().insert(
            node_id,
            Tested {
                url,
                environment,
                outcome: Some(answer.map_err(|error| error.message)),
            },
        );
    });
}

/// Moves the literal password of the tab's url into the active personal environment. A tab that
/// was clean is written straight away, so the file stops holding the password; a draft stays a
/// draft for its Save.
pub fn move_password(workspace: WorkspaceStore, session: SessionStore, node_id: &str) {
    let Some(tab) = workspace.tabs.peek().get(node_id).cloned() else {
        return;
    };
    let Some(environment) = environment_now(session) else {
        return;
    };
    let Some(draft) = tab.data().map(|data| Draft::of(&data)) else {
        return;
    };
    let clean = !tab.dirty();
    let node_id = node_id.to_owned();
    spawn_forever(async move {
        let moved = bridge::engine::<MovedPassword>(EngineCall::SqlConnectionMovePassword {
            name: draft.name,
            url: draft.url,
            environment,
        })
        .await;
        match moved {
            Ok(moved) => {
                let mut tabs = workspace.tabs;
                tabs.write().set_field(&node_id, edit(URL, &moved.url));
                let mut variables = session.variable_writes;
                variables += 1;
                if clean {
                    save(session, workspace, &node_id).await;
                }
            }
            Err(error) => session.fail_on(&node_id, error),
        }
    });
}

/// Shows the variables of the environment a variable comes from, for its `Edit` button.
pub fn edit_variable(session: SessionStore, environment: Option<String>) {
    let mut overlay = session.overlay;
    overlay.set(Some(Overlay::Variables { environment }));
}

/// Asks before deleting `name`, naming the requests that stop running without it.
pub fn ask_delete(workspace: WorkspaceStore, session: SessionStore, name: &str) {
    let name = name.to_owned();
    let environment = environment_now(session);
    spawn_forever(async move {
        let uses = bridge::engine::<Vec<ConnectionUse>>(EngineCall::SqlConnectionUsedBy {
            name: name.clone(),
            environment,
        })
        .await
        .unwrap_or_default();
        let deleting = name.clone();
        session.ask(Ask::Delete {
            title: format!("Delete {name}?"),
            body: delete_body(uses.len()),
            items: uses.iter().map(use_path).collect(),
            on_confirm: Rc::new(move || delete(workspace, session, deleting.clone())),
        });
    });
}

fn delete(workspace: WorkspaceStore, session: SessionStore, name: String) {
    spawn_forever(async move {
        match bridge::engine::<serde_json::Value>(EngineCall::SqlConnectionDelete { name: name.clone() }).await {
            Ok(_) => {
                let id = tab_id(&name);
                workspace.close(&id);
                let mut tests = workspace.connection_tests;
                tests.write().remove(&id);
                wrote(workspace);
            }
            Err(error) => session.fail(error),
        }
    });
}

/// A copy of `name` under a free name, opened.
pub fn duplicate(workspace: WorkspaceStore, session: SessionStore, name: &str) {
    let name = name.to_owned();
    spawn_forever(async move {
        match bridge::engine::<String>(EngineCall::SqlConnectionDuplicate { name }).await {
            Ok(copy) => {
                wrote(workspace);
                open(workspace, session, &copy);
            }
            Err(error) => session.fail(error),
        }
    });
}

/// Renames `name` in the file; its open tab follows, keeping a draft it holds.
pub fn ask_rename(workspace: WorkspaceStore, session: SessionStore, name: &str) {
    let from = name.to_owned();
    session.ask_checked_name(
        format!("Rename {name}"),
        "Rename",
        name.to_owned(),
        Rc::new(move |to: String| {
            let from = from.clone();
            Box::pin(async move {
                let environment = environment_now(session);
                let detail = match bridge::engine::<ConnectionDetail>(EngineCall::SqlConnectionRead {
                    name: from.clone(),
                    environment,
                })
                .await
                {
                    Ok(detail) => detail,
                    Err(error) => return Some(error.message),
                };
                let saved = bridge::engine::<serde_json::Value>(EngineCall::SqlConnectionSave {
                    previous: Some(from.clone()),
                    name: to.clone(),
                    url: detail.url.clone(),
                    label: detail.label.clone(),
                })
                .await;
                if let Err(error) = saved {
                    return Some(error.message);
                }
                let (old, new) = (tab_id(&from), tab_id(&to));
                let mut tabs = workspace.tabs;
                let open = tabs.peek().find(&old).is_some();
                if open {
                    let mut tabs = tabs.write();
                    tabs.rekey(&old, &new);
                    tabs.retitle(&new, to.clone());
                    let draft = Draft {
                        name: to.clone(),
                        label: detail.label.unwrap_or_default(),
                        url: detail.url,
                    };
                    let dirty = tabs.get(&new).is_some_and(crate::model::tabs::Tab::dirty);
                    if dirty {
                        // The baseline takes the new name; the draft's own name edit, if any, stays.
                        if let Some(tab) = tabs.tabs.iter_mut().find(|tab| tab.node_id == new) {
                            tab.saved = Some(document(&new, &draft));
                        }
                    } else {
                        tabs.saved(&new, Some(document(&new, &draft)));
                    }
                }
                wrote(workspace);
                None
            })
        }),
    );
}
