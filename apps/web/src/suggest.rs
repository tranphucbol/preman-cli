//! The page's one cache of what the completion lists offer (record 117).
//!
//! Asked for on an editor's first focus and never on mount: a window with ten panes open must not
//! read the variables ten times for lists nobody opened. The answer is kept per environment, active
//! request, catalog revision and variable write, the question `variables_pane.rs` asks, so a
//! script's writeback or a switched environment is a new question and anything else is not.

use std::rc::Rc;

use dioxus::prelude::*;
use protocol::{EngineCall, VariableView};

use crate::model::suggest::{VariableNames, variable_names};
use crate::session::SessionStore;
use crate::token_box::session_environment;
use crate::workspace::WorkspaceStore;

/// Environment, active request, catalog revision, variable writes.
type NamesKey = (Option<String>, Option<String>, usize, u32);

#[derive(Clone, Copy)]
pub struct SuggestStore {
    names: Signal<Option<VariableNames>>,
    /// The question the held or pending answer is for.
    asked: Signal<Option<NamesKey>>,
    /// The generators never change while the app runs, so they are read once.
    dynamic: Signal<Option<Rc<[String]>>>,
}

impl SuggestStore {
    pub fn new() -> Self {
        Self {
            names: Signal::new(None),
            asked: Signal::new(None),
            dynamic: Signal::new(None),
        }
    }
}

fn names_key(session: SessionStore, workspace: WorkspaceStore) -> NamesKey {
    (
        session_environment(session),
        workspace.tabs.peek().active.clone(),
        Rc::as_ptr(&workspace.tree.peek()) as usize,
        *session.variable_writes.peek(),
    )
}

/// What an editor reads and asks with: take it in render, call [`Suggest::want`] from a handler.
#[derive(Clone, Copy)]
pub struct Suggest {
    store: SuggestStore,
    session: SessionStore,
    workspace: WorkspaceStore,
}

pub fn use_suggest() -> Suggest {
    Suggest {
        store: use_context::<SuggestStore>(),
        session: use_context::<SessionStore>(),
        workspace: use_context::<WorkspaceStore>(),
    }
}

impl Suggest {
    /// The names last read; `None` before the first answer.
    pub fn names(self) -> Option<VariableNames> {
        (self.store.names)()
    }

    /// Read the names unless the held answer is already for this question.
    pub fn want(self) {
        want(self.store, self.session, self.workspace);
    }
}

/// A failed read offers no names and is not reported: a list is a convenience, and the Variables
/// pane is where a broken environment file says so. The names held from an earlier question are
/// dropped rather than offered for this one, and the question is forgotten, so the next focus asks
/// again.
fn want(mut store: SuggestStore, session: SessionStore, workspace: WorkspaceStore) {
    let key = names_key(session, workspace);
    if store.asked.peek().as_ref() == Some(&key) {
        return;
    }
    store.asked.set(Some(key.clone()));
    spawn(async move {
        let cached = store.dynamic.peek().clone();
        let dynamic = match cached {
            Some(dynamic) => dynamic,
            None => match crate::bridge::engine::<Vec<String>>(EngineCall::DynamicVariables).await {
                Ok(read) => {
                    let dynamic: Rc<[String]> = Rc::from(read);
                    store.dynamic.set(Some(dynamic.clone()));
                    dynamic
                }
                // Not kept, so the next question reads them again; until then `{{$` offers nothing
                // while the persisted names still work.
                Err(_) => Rc::from(Vec::new()),
            },
        };
        let (environment, at, _, _) = key.clone();
        let answer = crate::bridge::engine::<VariableView>(EngineCall::Variables { environment, at }).await;
        // A newer question may have been asked while this one was in flight.
        if store.asked.peek().as_ref() != Some(&key) {
            return;
        }
        match answer {
            Ok(view) => store.names.set(Some(variable_names(&view, dynamic))),
            Err(_) => {
                store.names.set(Some(VariableNames {
                    entries: Rc::from([]),
                    dynamic,
                }));
                store.asked.set(None);
            }
        }
    });
}
