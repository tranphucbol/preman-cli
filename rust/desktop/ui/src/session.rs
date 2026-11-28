//! What the window holds that is not the catalog: the runs and their console, the chosen
//! environment, the question a dialog is asking, and the last thing that failed. `stores/runs.ts`,
//! `stores/session.ts` and the half of `actions.ts` that talks to the engine.
//!
//! Every engine call here runs in `spawn_forever`: the menu or the row that asked for it may be
//! gone before the answer arrives, and a task owned by it would be dropped with it.

use std::rc::Rc;

use dioxus::core::spawn_forever;
use dioxus::prelude::*;
use protocol::{
    EngineCall, EngineError, EnginePush, Intent, MutateOp, MutateResult, NodeDocument, RequestKind, RunEvent,
    SnapshotEnvironment,
};

use crate::bridge;
use crate::dom;
use crate::editor;
use crate::model::destination::Destination;
use crate::model::request::project;
use crate::model::runs::Runs;
use crate::workspace::WorkspaceStore;

/// When the last response body reached the page, for the e2e budget on opening one.
const BODY_RECEIVED_KEY: &str = "bodyReceivedMs";

/// What the `+` can make: one of the two request kinds, or a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreateTarget {
    Request(RequestKind),
    Folder,
}

/// A name's refusal, decided by the shell: `None` accepts it.
pub type NameCheck = Rc<dyn Fn(String) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<String>>>>>;

/// `Ask` in `ui/Dialog.tsx`: a question the window waits on.
pub enum Ask {
    Name {
        title: String,
        label: String,
        initial: String,
        submit: String,
        on_confirm: Rc<dyn Fn(String)>,
        /// Asked before the dialog closes; `Some(message)` keeps it open showing why.
        check: Option<NameCheck>,
    },
    Confirm {
        title: String,
        body: String,
        submit: String,
        on_confirm: Rc<dyn Fn()>,
    },
    Create {
        title: String,
        initial_target: RequestKind,
        destinations: Vec<Destination>,
        initial_destination_id: String,
        root_destination_id: String,
        on_confirm: Rc<dyn Fn(String, String, CreateTarget)>,
    },
}

/// A question is the same question only when it is the same ask: its callbacks cannot compare.
impl PartialEq for Ask {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

impl Ask {
    pub fn title(&self) -> &str {
        match self {
            Self::Name { title, .. } | Self::Confirm { title, .. } | Self::Create { title, .. } => title,
        }
    }
}

/// What the window's banner says after an action failed.
#[derive(Debug, Clone, PartialEq)]
pub struct Failure {
    pub message: String,
    pub details: Vec<String>,
}

impl From<EngineError> for Failure {
    fn from(error: EngineError) -> Self {
        Self {
            message: error.message,
            details: error.details,
        }
    }
}

#[derive(Clone, Copy)]
pub struct SessionStore {
    pub runs: Signal<Runs>,
    /// `None` until someone chooses, so the engine still adopts a sole environment; `Some(None)`
    /// for "No environment", which core reads as an answer rather than a gap.
    pub environment: Signal<Option<Option<String>>>,
    pub console_open: Signal<bool>,
    pub ask: Signal<Option<Rc<Ask>>>,
    pub failure: Signal<Option<Failure>>,
    /// Bumped by every variable write, for the panes that show a resolved value to read again.
    pub variable_writes: Signal<u32>,
    /// `stores/overlay.ts`: the one pane over the editor area that is not a file, if any.
    pub overlay: Signal<Option<Overlay>>,
    /// `stores/aside.ts`: the command beside a request. It follows the active tab rather than
    /// belonging to one, and a group gets no aside.
    pub command_open: Signal<bool>,
}

/// The panes that are not a file, one at a time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Overlay {
    Variables,
    Protos,
    Runner { node_id: String },
    Settings,
}

impl SessionStore {
    pub fn new() -> Self {
        Self {
            runs: Signal::new(Runs::default()),
            environment: Signal::new(None),
            console_open: Signal::new(false),
            ask: Signal::new(None),
            failure: Signal::new(None),
            variable_writes: Signal::new(0),
            overlay: Signal::new(None),
            command_open: Signal::new(false),
        }
    }

    pub fn ask(mut self, ask: Ask) {
        self.ask.set(Some(Rc::new(ask)));
    }

    /// Another workspace: nothing of the last one's session stays on screen (`setClient`).
    pub fn reset(mut self) {
        self.runs.set(Runs::default());
        self.environment.set(None);
        self.ask.set(None);
        self.failure.set(None);
        self.overlay.set(None);
        self.command_open.set(false);
    }

    pub fn fail(mut self, failure: impl Into<Failure>) {
        self.failure.set(Some(failure.into()));
    }

    pub fn ask_name(self, title: String, submit: &str, initial: String, on_confirm: impl Fn(String) + 'static) {
        self.ask(Ask::Name {
            title,
            label: "Name".to_owned(),
            initial,
            submit: submit.to_owned(),
            on_confirm: Rc::new(on_confirm),
            check: None,
        });
    }

    /// A name the shell may refuse: the dialog stays open on the refusal's message until the
    /// reader changes the name or cancels (`createNewWorkspace`'s `{ ok: false, message }`).
    pub fn ask_checked_name(self, title: String, submit: &str, check: NameCheck) {
        self.ask(Ask::Name {
            title,
            label: "Name".to_owned(),
            initial: String::new(),
            submit: submit.to_owned(),
            on_confirm: Rc::new(|_| {}),
            check: Some(check),
        });
    }

    /// One push from the engine: run events land in the runs store, the run's end closes it, and
    /// `stores/session.ts`'s `route` for the rest. A catalog arrives as its own event.
    pub fn receive(mut self, workspace: WorkspaceStore, push: EnginePush) {
        match push {
            EnginePush::RunEvent { event } => {
                if matches!(event, RunEvent::ResponseBody { .. }) {
                    dom::record(BODY_RECEIVED_KEY, dom::now());
                }
                self.runs.write().apply(&event, dom::epoch_ms());
            }
            EnginePush::RunDone {
                run_id,
                warnings,
                cancelled,
                error,
            } => self
                .runs
                .write()
                .finish(&run_id, &warnings, cancelled, error.as_ref(), dom::epoch_ms()),
            EnginePush::ExternalChange { node_ids } => external_change(workspace, &node_ids),
            EnginePush::GitStatus { status } => workspace.apply_git(Some(status)),
            EnginePush::Degraded { message } => self.fail(Failure {
                message,
                details: Vec::new(),
            }),
            EnginePush::Catalog { .. } => {}
        }
    }

    /// `adoptSoleEnvironment`: core runs with the only environment a workspace has when none is
    /// named, so a picker reading "No environment" beside such a run would be untrue. Only while
    /// nobody has chosen: an explicit "No environment" is an answer. A choice the catalog no longer
    /// has counts as none, as `persist.ts` treats a remembered one.
    pub fn adopt_sole_environment(mut self, environments: &[SnapshotEnvironment]) {
        let chosen = self.environment.peek().clone();
        match chosen {
            Some(Some(name)) if !environments.iter().any(|environment| environment.name == name) => {
                self.environment.set(None);
            }
            Some(_) => return,
            None => {}
        }
        if let [sole] = environments {
            self.environment.set(Some(Some(sole.name.clone())));
        }
    }

    pub fn choose_environment(mut self, environment: Option<String>) {
        self.environment.set(Some(environment.clone()));
        bridge::intent(Intent::SelectEnvironment { environment });
    }

    /// `sendNode`: the clock starts at the click, a dirty tab is saved first (the engine runs
    /// files, so sending an unsaved draft would be sending something else), then the run.
    pub fn send(mut self, workspace: WorkspaceStore, node_id: &str) {
        self.runs.write().mark_send(node_id, dom::epoch_ms());
        let node_id = node_id.to_owned();
        let environment = self.environment.peek().clone();
        spawn_forever(async move {
            if !commit_and_save(self, workspace, &node_id).await {
                self.runs.write().drop_send(&node_id);
                return;
            }
            let sent = bridge::intent_answer::<()>(Intent::Send {
                node_id: node_id.clone(),
                environment,
            })
            .await;
            if let Err(error) = sent {
                self.runs.write().drop_send(&node_id);
                self.fail(error);
            }
        });
    }

    pub fn cancel(self, run_id: &str) {
        bridge::intent(Intent::Cancel {
            run_id: run_id.to_owned(),
        });
    }

    /// A structural change: the engine answers with a fresh catalog, or says why it refused.
    pub fn mutate(self, op: MutateOp) {
        spawn_forever(async move {
            let applied = bridge::intent_answer::<Option<MutateResult>>(Intent::Apply { ops: vec![op] }).await;
            if let Err(error) = applied {
                self.fail(error);
            }
        });
    }

    /// `saveTab` for Cmd+S and the Save button.
    pub fn save(self, workspace: WorkspaceStore, node_id: &str) {
        let node_id = node_id.to_owned();
        spawn_forever(async move {
            commit_and_save(self, workspace, &node_id).await;
        });
    }
}

/// `applyExternalChange`: a clean tab reads the file again, a dirty one asks which to keep. A tab
/// whose node went is closed by the catalog that came before this push.
fn external_change(workspace: WorkspaceStore, node_ids: &[String]) {
    let mut tabs = workspace.tabs;
    for node_id in node_ids {
        let dirty = match tabs.peek().get(node_id) {
            Some(tab) => tab.dirty(),
            None => continue,
        };
        if dirty {
            tabs.write().conflict(node_id);
        } else {
            load(workspace, node_id.clone());
        }
    }
}

/// The conflict banner's Take theirs: drop the draft and read what is on disk.
pub fn take_theirs(workspace: WorkspaceStore, node_id: &str) {
    let mut tabs = workspace.tabs;
    tabs.write().discard(node_id);
    load(workspace, node_id.to_owned());
}

/// `openNode`: select it, open its tab, and read it when the tab is new.
pub fn open_node(workspace: WorkspaceStore, node_id: &str) {
    let fresh = workspace.tabs.peek().find(node_id).is_none();
    workspace.open(node_id);
    if fresh && workspace.tabs.peek().find(node_id).is_some() {
        load(workspace, node_id.to_owned());
    }
}

pub(crate) fn load(workspace: WorkspaceStore, node_id: String) {
    spawn_forever(async move {
        let answer = bridge::engine::<NodeDocument>(EngineCall::ReadNode {
            node_id: node_id.clone(),
        })
        .await;
        let mut tabs = workspace.tabs;
        match answer {
            Ok(document) => tabs.write().loaded(document),
            Err(error) => tabs.write().failed(&node_id, error),
        }
    });
}

/// The focused editor commits first, so what is written includes the last keystroke. Its commit
/// reaches the tab from a task, so one turn of the event loop passes before the tab is read.
///
/// The real engine answers with the file as re-read, the new baseline. The stub writes no files
/// (ADR-030) and answers nothing, so the baseline is then the draft as projected, which is what
/// the engine's re-read would return. `false` when the engine refused: the draft stays.
async fn commit_and_save(session: SessionStore, workspace: WorkspaceStore, node_id: &str) -> bool {
    editor::flush();
    dom::sleep(0).await;
    let Some(tab) = workspace.tabs.peek().get(node_id).cloned() else {
        return true;
    };
    if !tab.dirty() {
        return true;
    }
    let projected = tab.saved.as_ref().map(|saved| NodeDocument {
        data: project(&saved.data, &tab.edits),
        text: tab.text.clone().unwrap_or_else(|| saved.text.clone()),
        ..saved.clone()
    });
    let written = bridge::intent_answer::<NodeDocument>(Intent::Save {
        node_id: node_id.to_owned(),
        edits: tab.edits,
        text: tab.text,
    })
    .await;
    let mut tabs = workspace.tabs;
    match written {
        Ok(document) => {
            tabs.write().saved(node_id, document.or(projected));
            true
        }
        Err(error) => {
            session.fail(error);
            false
        }
    }
}
