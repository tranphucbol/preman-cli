//! What the window holds that is not the catalog: the runs and their console, the chosen
//! environment, the question a dialog is asking, and the last thing that failed. `stores/runs.ts`,
//! `stores/session.ts` and the half of `actions.ts` that talks to the engine.
//!
//! Every engine call here runs in `spawn_forever`: the menu or the row that asked for it may be
//! gone before the answer arrives, and a task owned by it would be dropped with it.

use std::collections::HashMap;
use std::rc::Rc;

use dioxus::core::spawn_forever;
use dioxus::prelude::*;
use protocol::flow::{KindDescriptor, PacketId};
use protocol::{
    EngineCall, EngineError, EnginePush, FieldEdit, Intent, MethodChoice, MutateOp, MutateResult, NodeDocument,
    RequestDraft, RequestKind, RunEvent, SchemaDescription, SnapshotEnvironment,
};
use serde_json::Value;

use crate::bridge;
use crate::dom;
use crate::editor;
use crate::model::command::draft_of;
use crate::model::destination::Destination;
use crate::model::flow::packet::Kept;
use crate::model::flow::run::Runs as FlowRuns;
use crate::model::order::plan_duplicate;
use crate::model::request::{edit, field, lacks_method, node_lacks_method, read_text, steps};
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

/// `Save as example` with the request, the name and the status the form holds: `Some(message)`
/// is the engine's refusal, shown in the form.
pub type ExampleSave =
    Rc<dyn Fn(String, String, Option<u16>) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<String>>>>>;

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
        /// The name, the destination, what to make, and for a gRPC request the method the form
        /// chose, if any.
        on_confirm: Rc<dyn Fn(String, String, CreateTarget, Option<MethodChoice>)>,
    },
    /// The sidebar's New request › gRPC: the name, and the `+` form's Method field.
    GrpcRequest {
        title: String,
        on_confirm: Rc<dyn Fn(String, Option<MethodChoice>)>,
    },
    /// `Save as example`: which request keeps it, under what name, answering with what status.
    /// One request shows as a fact; `status: None` keeps the response's own and hides the field.
    Example {
        title: String,
        /// Node id and the path the reader knows it by, in tree order.
        requests: Vec<(String, String)>,
        request: String,
        name: String,
        status: Option<u16>,
        on_save: ExampleSave,
    },
    /// A delete whose cost shows as a list: the SQL requests that stop running without the
    /// connection (record 134). `body` is absent when nothing is listed.
    Delete {
        title: String,
        body: Option<String>,
        items: Vec<String>,
        on_confirm: Rc<dyn Fn()>,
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
            Self::Name { title, .. }
            | Self::Confirm { title, .. }
            | Self::Create { title, .. }
            | Self::GrpcRequest { title, .. }
            | Self::Example { title, .. }
            | Self::Delete { title, .. } => title,
        }
    }
}

/// What the window's banner says after an action failed.
#[derive(Debug, Clone, PartialEq)]
pub struct Failure {
    pub message: String,
    pub details: Vec<String>,
    /// What raised it, when that source's next success makes it stale.
    pub source: Option<FailureSource>,
    /// The request it is about: a banner in that request's editor, floated only while the editor
    /// is off screen (record 097).
    pub request: Option<String>,
}

/// A banner a later success of the same kind takes down: a proto that failed to load and was
/// then fixed should not go on saying it failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureSource {
    Protos,
    /// A message the reader sent on an open stream: the next one that goes through clears it.
    StreamMessage,
}

impl From<EngineError> for Failure {
    fn from(error: EngineError) -> Self {
        Self {
            message: error.message,
            details: error.details,
            source: None,
            request: None,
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
    /// `ImportPane`'s `importAsk`: open, and the group the import was asked from, if any.
    pub import: Signal<Option<ImportAsk>>,
    /// `MigratePane`: open or not. Its stages are its own.
    pub migrate: Signal<bool>,
    /// `CommandPalette`: open or not.
    pub palette: Signal<bool>,
    /// Settings opens on Diagnostics, where Updates is, rather than on Appearance: set by Check
    /// for Updates… and read once by the pane. Electron opens Appearance, hiding the check it
    /// just started.
    pub settings_on_updates: Signal<bool>,
    /// Settings opens on History: set by the History pane's "history is off", read once by the pane.
    pub settings_on_history: Signal<bool>,
    /// Set by the MCP chip when the server failed: Settings opens on MCP.
    pub settings_on_mcp: Signal<bool>,
    /// Set by a flow's "Workspace default" link: Settings opens on Flows.
    pub settings_on_flows: Signal<bool>,
    /// The workspace's flow defaults as Settings > Flows last wrote them, for the open flows to
    /// take in without reading their files again, beside the root of the workspace they are for.
    /// `None` until it writes.
    pub flow_defaults: Signal<Option<(String, protocol::flow::FlowDefaults)>>,
    /// Each flow's own say on scripts updating the environment, as its Flow settings last wrote
    /// it: an open tab's saved document still carries the view it was read with.
    pub flow_scripts_write: Signal<HashMap<String, Option<bool>>>,
    /// The server a SQL connection answered as in an environment, by the connection as the
    /// request writes it and the environment's name (record 133). A run's answer beats the
    /// scheme's guess until the window reloads: it is never written anywhere.
    pub sql_servers: Signal<HashMap<(String, Option<String>), String>>,
    /// The brand each SQL request reaches in the session's environment, by node id, as the
    /// engine last read it. Asked only while the sidebar and tabs draw logos (record 133).
    pub sql_brands: Signal<HashMap<String, Option<String>>>,
    /// The workspace's engine stopped for good; Settings > Diagnostics reads it too.
    pub host_failure: Signal<Option<protocol::session::HostFailure>>,
    /// The watcher gave up: files still open and save, but outside edits go unseen. A warning,
    /// not a failure, so it neither replaces nor is replaced by the failure banner.
    pub degraded: Signal<Option<String>>,
    /// The gRPC request a Send found without a method, so its bar says "Pick a method first"
    /// rather than the engine's parse error for an empty `methodPath`.
    pub pick_method: Signal<Option<String>>,
    /// The flow runs of this launch and the ones read back from history (plan 034).
    pub flow_runs: Signal<FlowRuns>,
    /// The node kinds the engine knows, asked once: the palette and the inspector are built
    /// from them alone.
    pub flow_kinds: Signal<Option<Rc<Vec<KindDescriptor>>>>,
    /// What was read of each long packet beyond its preview, by run id and packet id.
    pub flow_packets: Signal<HashMap<(String, PacketId), Kept>>,
    /// A request dragged from the sidebar and let go over a flow's canvas.
    pub flow_drop: Signal<Option<FlowDrop>>,
    /// A request being dragged out of the sidebar. The canvas takes a release over it too, for
    /// a pointer the sidebar could not capture.
    pub flow_carried: Signal<Option<FlowDrop>>,
    /// The scenario each flow runs with, by its node id; absent runs the flow's own inputs.
    pub flow_scenarios: Signal<HashMap<String, String>>,
    /// The timeout each flow's runs get, in milliseconds, by flow; none is the engine's default.
    pub flow_timeouts: Signal<HashMap<String, u64>>,
    /// Edits sent to each flow and not yet answered, by flow: a run waits for them.
    pub flow_sending: Signal<HashMap<String, u32>>,
    /// A flow Cmd+Enter or the palette asked to run: its tab decides, since it knows whether a
    /// problem stands in the way.
    pub flow_run_asked: Signal<Option<String>>,
}

/// A request let go over the canvas, at a point on the screen.
#[derive(Clone, Debug, PartialEq)]
pub struct FlowDrop {
    pub node_id: String,
    pub name: String,
    pub method: Option<String>,
    pub x: f64,
    pub y: f64,
}

/// The import dialog was asked for, from a group's menu (`parent_id`) or from anywhere else.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportAsk {
    pub parent_id: Option<String>,
}

/// The panes that are not a file, one at a time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Overlay {
    /// `environment` is the one the table shows: `None` follows the one the window sends with,
    /// a sidebar row names its own and shows it without choosing it.
    Variables {
        environment: Option<String>,
    },
    /// `declare` is protos to stage for review on opening: the ones a request reads that the
    /// workspace does not declare (record 084).
    /// `focus` is the proto file a request reads, opened and scrolled to: the proto chip's
    /// "Manage protos".
    Protos {
        declare: Vec<String>,
        focus: Option<String>,
    },
    Runner {
        node_id: String,
    },
    Settings,
    /// `focus` is the entry to select on opening: a previous response's "Open in History".
    History {
        focus: Option<i64>,
    },
    /// `focus` is the received call to select on opening.
    Mock {
        focus: Option<u64>,
    },
    /// A code mock under `postman/mocks/`, by its key (record 126).
    CodeMock {
        key: String,
    },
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
            import: Signal::new(None),
            migrate: Signal::new(false),
            palette: Signal::new(false),
            settings_on_updates: Signal::new(false),
            settings_on_history: Signal::new(false),
            settings_on_mcp: Signal::new(false),
            settings_on_flows: Signal::new(false),
            flow_defaults: Signal::new(None),
            flow_scripts_write: Signal::new(HashMap::new()),
            sql_servers: Signal::new(HashMap::new()),
            sql_brands: Signal::new(HashMap::new()),
            host_failure: Signal::new(None),
            degraded: Signal::new(None),
            pick_method: Signal::new(None),
            flow_runs: Signal::new(FlowRuns::default()),
            flow_kinds: Signal::new(None),
            flow_packets: Signal::new(HashMap::new()),
            flow_drop: Signal::new(None),
            flow_carried: Signal::new(None),
            flow_scenarios: Signal::new(HashMap::new()),
            flow_timeouts: Signal::new(HashMap::new()),
            flow_sending: Signal::new(HashMap::new()),
            flow_run_asked: Signal::new(None),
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
        self.import.set(None);
        self.palette.set(false);
        self.degraded.set(None);
        self.pick_method.set(None);
        self.flow_runs.set(FlowRuns::default());
        self.flow_kinds.set(None);
        self.flow_packets.write().clear();
        self.flow_drop.set(None);
        self.flow_carried.set(None);
        self.flow_scenarios.write().clear();
        self.flow_timeouts.write().clear();
        self.flow_sending.write().clear();
    }

    pub fn fail(mut self, failure: impl Into<Failure>) {
        self.failure.set(Some(failure.into()));
    }

    /// A failure of the request `node_id`: its editor shows it where the work is.
    pub fn fail_on(self, node_id: &str, failure: impl Into<Failure>) {
        let mut failure = failure.into();
        failure.request = Some(node_id.to_owned());
        self.fail(failure);
    }

    /// `source` succeeded: a banner it raised earlier no longer holds. Any other banner stays.
    pub fn settle(mut self, source: FailureSource) {
        let stale = self
            .failure
            .peek()
            .as_ref()
            .is_some_and(|failure| failure.source == Some(source));
        if stale {
            self.failure.set(None);
        }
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
    pub fn ask_checked_name(self, title: String, submit: &str, initial: String, check: NameCheck) {
        self.ask(Ask::Name {
            title,
            label: "Name".to_owned(),
            initial,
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
            EnginePush::Degraded { message } => self.degraded.set(Some(message)),
            EnginePush::FlowEvent { events } => self.flow_runs.write().events(&events, dom::epoch_ms()),
            EnginePush::FlowDone { run_id, error } => {
                self.flow_runs.write().done(&run_id, error.map(|error| error.message))
            }
            // The shell's own: the mock store takes them before they come here.
            EnginePush::Catalog { .. }
            | EnginePush::MockState { .. }
            | EnginePush::MockCalls { .. }
            | EnginePush::CodeMocks { .. }
            | EnginePush::CodeMockState { .. }
            | EnginePush::CodeMockCalls { .. }
            | EnginePush::CodeMockLogs { .. }
            | EnginePush::CodeMockStateChanged { .. } => {}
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
    /// files, so sending an unsaved draft would be sending something else), then the run. A tab an
    /// agent drafted is sent as it shows, and nothing is written: the draft reaches the collection
    /// only when the reader saves it (record 100).
    pub fn send(self, workspace: WorkspaceStore, node_id: &str) {
        self.send_as(workspace, node_id, false);
    }

    /// [`SessionStore::send`] from the request editor, which has a Send message button: a client
    /// or bidi stream stays open for it (plan 037, decision 13).
    pub fn send_from_editor(self, workspace: WorkspaceStore, node_id: &str) {
        self.send_as(workspace, node_id, true);
    }

    fn send_as(mut self, workspace: WorkspaceStore, node_id: &str, interactive: bool) {
        {
            let mut runs = self.runs.write();
            runs.mark_send(node_id, dom::epoch_ms());
            if interactive {
                runs.mark_interactive(node_id);
            }
        }
        let node_id = node_id.to_owned();
        let environment = self.environment.peek().clone();
        spawn_forever(async move {
            let draft = match workspace.draft(&node_id) {
                Some(item) => {
                    editor::flush();
                    dom::sleep(0).await;
                    let shown = workspace.tabs.peek().get(&node_id).and_then(draft_of);
                    Some(shown.unwrap_or(RequestDraft::Text { text: item.text }))
                }
                None => None,
            };
            if draft.is_none() && !commit_and_save(self, workspace, &node_id).await {
                self.runs.write().drop_send(&node_id);
                return;
            }
            if lacks_method_to_send(workspace, &node_id) {
                self.runs.write().drop_send(&node_id);
                // Sent from the tree, the request may not be open, and the bar that says what to
                // do is the request's own.
                open_node(workspace, &node_id);
                self.pick_method.set(Some(node_id));
                return;
            }
            let sent = bridge::intent_answer::<()>(Intent::Send {
                node_id: node_id.clone(),
                environment,
                draft,
                interactive,
            })
            .await;
            if let Err(error) = sent {
                self.runs.write().drop_send(&node_id);
                self.fail_on(&node_id, error);
            }
        });
    }

    pub fn cancel(self, run_id: &str) {
        bridge::intent(Intent::Cancel {
            run_id: run_id.to_owned(),
        });
    }

    /// Send message on an open stream: the message editor's text as it shows, so the editor is
    /// flushed first. The engine checks it, and a bad message fails this send, not the stream.
    pub fn stream_send(self, workspace: WorkspaceStore, node_id: &str, run_id: &str) {
        let node_id = node_id.to_owned();
        let run_id = run_id.to_owned();
        spawn_forever(async move {
            editor::flush();
            dom::sleep(0).await;
            let Some(data) = workspace.tabs.peek().get(&node_id).and_then(|tab| tab.data()) else {
                return;
            };
            let message = read_text(&data, field::MESSAGE);
            match bridge::engine::<Value>(EngineCall::StreamSend { run_id, message }).await {
                Ok(_) => self.settle(FailureSource::StreamMessage),
                Err(error) => {
                    let mut failure = Failure::from(error);
                    failure.source = Some(FailureSource::StreamMessage);
                    self.fail_on(&node_id, failure);
                }
            }
        });
    }

    /// End streaming: half-closes the stream, which then ends when the server does.
    pub fn stream_close(mut self, node_id: &str, run_id: &str) {
        self.runs.write().end_stream(run_id);
        let node_id = node_id.to_owned();
        let run_id = run_id.to_owned();
        spawn_forever(async move {
            if let Err(error) = bridge::engine::<Value>(EngineCall::StreamClose { run_id }).await {
                self.fail_on(&node_id, error);
            }
        });
    }

    /// A structural change: the engine answers with a fresh catalog, or says why it refused.
    pub fn mutate(self, op: MutateOp) {
        spawn_forever(async move {
            self.mutated(op).await;
        });
    }

    /// One mutation, its refusal on the failure banner; whether it was carried out.
    pub async fn mutated(self, op: MutateOp) -> bool {
        match apply(vec![op]).await {
            Ok(_) => true,
            Err(error) => {
                self.fail(error);
                false
            }
        }
    }

    /// `mutate(op, { open: true })`: and then follow the result, because creating a request and
    /// then having to find it in the sidebar is a tool making you do its filing.
    pub fn mutate_and_open(self, workspace: WorkspaceStore, op: MutateOp) {
        spawn_forever(async move {
            match apply(vec![op]).await {
                Ok(node_id) => open_created(workspace, node_id).await,
                Err(error) => self.fail(error),
            }
        });
    }

    /// `mutate_and_open` for the create form: a gRPC request made with a method is written with
    /// it, and its `schema.location` relative to where it landed, before it opens (record 088).
    pub fn create_and_open(self, workspace: WorkspaceStore, op: MutateOp, method: Option<MethodChoice>) {
        spawn_forever(async move {
            let node_id = match apply(vec![op]).await {
                Ok(node_id) => node_id,
                Err(error) => {
                    self.fail(error);
                    return;
                }
            };
            if let (Some(node_id), Some(method)) = (node_id.as_deref(), method)
                && let Err(error) = write_method(node_id, method).await
            {
                self.fail(error);
            }
            open_created(workspace, node_id).await;
        });
    }

    /// A request made, then saved with `edits` before it opens, so it is ready to send: "Read
    /// from this offset" makes a consumer this way.
    pub fn create_saved_and_open(self, workspace: WorkspaceStore, op: MutateOp, edits: Vec<FieldEdit>) {
        spawn_forever(async move {
            let node_id = match apply(vec![op]).await {
                Ok(node_id) => node_id,
                Err(error) => {
                    self.fail(error);
                    return;
                }
            };
            if let Some(node_id) = node_id.as_deref()
                && !edits.is_empty()
                && let Err(error) = bridge::intent_answer::<NodeDocument>(Intent::Save {
                    node_id: node_id.to_owned(),
                    edits,
                    text: None,
                })
                .await
            {
                self.fail(error);
            }
            open_created(workspace, node_id).await;
        });
    }

    /// `mutate` that answers instead of raising a banner: `Some(message)` on a refusal, for a
    /// dialog that shows it beside the field (`createNewWorkspace`'s `{ ok: false, message }`).
    pub async fn mutate_checked(self, workspace: WorkspaceStore, op: MutateOp, open: bool) -> Option<String> {
        match apply(vec![op]).await {
            Ok(node_id) => {
                if open {
                    open_created(workspace, node_id).await;
                }
                None
            }
            Err(error) => Some(error.message),
        }
    }

    /// `duplicateNode`: the copy lands directly below the original and opens. What is copied is
    /// the file on disk, not the tab's draft.
    pub fn duplicate(self, workspace: WorkspaceStore, node_id: &str) {
        let plan = plan_duplicate(&workspace.tree.peek().nodes, node_id);
        let target_id = node_id.to_owned();
        spawn_forever(async move {
            if !plan.reorder.is_empty()
                && let Err(error) = apply(plan.reorder).await
            {
                return self.fail(error);
            }
            match apply(vec![MutateOp::Duplicate {
                target_id,
                order: plan.order,
            }])
            .await
            {
                Ok(node_id) => open_created(workspace, node_id).await,
                Err(error) => self.fail(error),
            }
        });
    }

    /// `makeEnvironment`: create (or copy) an environment and make it the active one, found by
    /// node id and not by the typed name, which creation sanitises. A refusal comes back for the
    /// name dialog to show.
    pub async fn make_environment(self, workspace: WorkspaceStore, op: MutateOp) -> Option<String> {
        let node_id = match apply(vec![op]).await {
            Ok(node_id) => node_id,
            Err(error) => return Some(error.message),
        };
        let node_id = node_id?;
        // The catalog is a separate event in Tauri, so it may land a little after the answer.
        for _ in 0..CREATED_FRAMES {
            let name = workspace
                .environments
                .peek()
                .iter()
                .find(|environment| environment.id == node_id)
                .map(|environment| environment.name.clone());
            if let Some(name) = name {
                self.choose_environment(Some(name));
                return None;
            }
            dom::next_frame_within().await;
        }
        None
    }
}

/// Frames to wait for the catalog that holds a node the engine just made. Electron's port orders
/// the catalog before the answer; Tauri's event and invoke answer are separate channels.
const CREATED_FRAMES: u32 = 60;

/// Each change in order, stopping at the first refusal; the node the last one made or moved.
async fn apply(ops: Vec<MutateOp>) -> Result<Option<String>, EngineError> {
    Ok(applied(ops).await?.and_then(|result| result.node_id))
}

async fn applied(ops: Vec<MutateOp>) -> Result<Option<MutateResult>, EngineError> {
    let applied = bridge::intent_answer::<Option<MutateResult>>(Intent::Apply { ops }).await?;
    Ok(applied.flatten())
}

impl SessionStore {
    /// A rename or a move of flows and their folders: what it gave a new id is followed by the
    /// open tabs, the folds and what this launch keeps per flow (decision 116). `Some(message)`
    /// on a refusal, for the row or the title that asked to show it.
    pub async fn move_flows(self, workspace: WorkspaceStore, op: MutateOp) -> Option<String> {
        match applied(vec![op]).await {
            Ok(result) => {
                let moved = result.map(|result| result.moved).unwrap_or_default();
                self.follow_moved(workspace, &moved);
                None
            }
            Err(error) => Some(error.message),
        }
    }

    fn follow_moved(mut self, workspace: WorkspaceStore, moved: &[protocol::Moved]) {
        if moved.is_empty() {
            return;
        }
        workspace.moved(moved);
        for pair in moved {
            rekey(&mut self.flow_scenarios, &pair.from, &pair.to);
            rekey(&mut self.flow_timeouts, &pair.from, &pair.to);
            rekey(&mut self.flow_scripts_write, &pair.from, &pair.to);
        }
    }
}

/// Moves what a map keeps under a flow's old id to its new one.
fn rekey<V: 'static>(map: &mut Signal<HashMap<String, V>>, from: &str, to: &str) {
    if map.peek().contains_key(from) {
        let mut map = map.write();
        if let Some(value) = map.remove(from) {
            map.insert(to.to_owned(), value);
        }
    }
}

/// The method a new request was made with, saved as Save writes any edit: only the two values
/// change (record 069). The location is asked of the engine because only it knows where the new
/// file landed and how a link reaches the spec from there (record 084).
async fn write_method(node_id: &str, method: MethodChoice) -> Result<(), EngineError> {
    let described = bridge::engine::<SchemaDescription>(EngineCall::DescribeSchema {
        node_id: node_id.to_owned(),
        draft: None,
        proto: Some(method.spec),
    })
    .await?;
    let mut edits = vec![edit(steps(field::METHOD_PATH), Some(Value::String(method.method_path)))];
    if let Some(location) = described.location {
        edits.push(edit(steps(field::SCHEMA_LOCATION), Some(Value::String(location))));
    }
    bridge::intent_answer::<NodeDocument>(Intent::Save {
        node_id: node_id.to_owned(),
        edits,
        text: None,
    })
    .await?;
    Ok(())
}

/// Selects, opens and reads what a mutation made, once its catalog is in.
async fn open_created(workspace: WorkspaceStore, node_id: Option<String>) {
    let Some(node_id) = node_id else {
        return;
    };
    for _ in 0..CREATED_FRAMES {
        if workspace.tree.peek().get(&node_id).is_some() {
            open_node(workspace, &node_id);
            return;
        }
        dom::next_frame_within().await;
    }
}

impl SessionStore {
    /// `saveTab` for Cmd+S and the Save button.
    pub fn save(self, workspace: WorkspaceStore, node_id: &str) {
        let node_id = node_id.to_owned();
        spawn_forever(async move {
            commit_and_save(self, workspace, &node_id).await;
        });
    }

    /// An agent's draft into the collection: what its tab shows when one is open, else the draft
    /// as the agent left it. The shell writes the file and drops the draft (record 100).
    pub fn save_draft(self, workspace: WorkspaceStore, node_id: &str) {
        let node_id = node_id.to_owned();
        spawn_forever(async move {
            let open = workspace.tabs.peek().get(&node_id).is_some_and(|tab| tab.dirty());
            if open {
                commit_and_save(self, workspace, &node_id).await;
                return;
            }
            let Some(item) = workspace.draft(&node_id) else {
                return;
            };
            let written = bridge::intent_answer::<NodeDocument>(Intent::Save {
                node_id: node_id.clone(),
                edits: Vec::new(),
                text: Some(item.text),
            })
            .await;
            if let Err(error) = written {
                self.fail_on(&node_id, error);
            }
        });
    }

    /// Throws an agent's draft away. A request no file holds goes with it; an edited one shows
    /// its file again.
    pub fn discard_draft(self, workspace: WorkspaceStore, node_id: &str) {
        let node_id = node_id.to_owned();
        let Some(item) = workspace.draft(&node_id) else {
            return;
        };
        spawn_forever(async move {
            if let Err(error) = bridge::scratch_discard(&node_id).await {
                self.fail(error);
                return;
            }
            // Not waiting for the shell's push, so the read below cannot lay the draft over again.
            workspace.forget_draft(&node_id);
            let mut tabs = workspace.tabs;
            if item.is_new() {
                workspace.close(&node_id);
            } else if tabs.peek().get(&node_id).is_some() {
                tabs.write().discard(&node_id);
                load(workspace, node_id);
            }
        });
    }
}

/// `applyExternalChange`: a clean tab reads the file again, a dirty one asks which to keep. A tab
/// whose node the catalog before this push no longer has is orphaned, not read: the read could
/// only fail, and its error would paint over the banner written for exactly this.
fn external_change(workspace: WorkspaceStore, node_ids: &[String]) {
    let mut tabs = workspace.tabs;
    for node_id in node_ids {
        let dirty = match tabs.peek().get(node_id) {
            Some(tab) => tab.dirty(),
            None => continue,
        };
        if workspace.tree.peek().get(node_id).is_none() {
            tabs.write().orphan(node_id);
        } else if dirty {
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
            Ok(document) => {
                let mut tabs = tabs.write();
                tabs.loaded(document);
                // An agent's draft shows over the file as unsaved work: Save writes it, the file
                // stays as it was until then (record 100).
                if let Some(item) = workspace.draft(&node_id)
                    && tabs.get(&node_id).is_some_and(|tab| tab.text.is_none())
                {
                    tabs.set_text(&node_id, item.text.clone());
                    tabs.mark_agent(&node_id, crate::agent_window::draft_author(&item), false, true);
                }
            }
            Err(error) => tabs.write().failed(&node_id, error),
        }
    });
}

/// Parses each tab's YAML draft the form panes cannot show yet, so a draft typed on the YAML tab
/// or written by an agent shows in the fields too. Each text is asked once: a draft that is not
/// valid YAML is asked again only once it changes.
pub fn use_draft_parsing(workspace: WorkspaceStore) {
    let asked = use_hook(|| {
        Rc::new(std::cell::RefCell::new(
            std::collections::HashMap::<String, String>::new(),
        ))
    });
    use_effect(move || {
        let wanted: Vec<(String, String)> = workspace
            .tabs
            .read()
            .tabs
            .iter()
            .filter_map(|tab| tab.unparsed_text().map(|text| (tab.node_id.clone(), text.to_owned())))
            .collect();
        for (node_id, text) in wanted {
            if asked.borrow().get(&node_id) == Some(&text) {
                continue;
            }
            asked.borrow_mut().insert(node_id.clone(), text.clone());
            let asked = asked.clone();
            spawn_forever(async move {
                if let Ok(Some(data)) = bridge::parse_draft(&text).await {
                    // Typed back to this text later, the draft is parsed afresh.
                    asked.borrow_mut().remove(&node_id);
                    let mut tabs = workspace.tabs;
                    tabs.write().parsed_text(&node_id, &text, data);
                }
            });
        }
    });
}

/// Read after the save, so a method typed and not yet committed counts. A request no tab holds is
/// judged by its catalog row, whose label is the method's last segment.
fn lacks_method_to_send(workspace: WorkspaceStore, node_id: &str) -> bool {
    let tabs = workspace.tabs.peek();
    match tabs
        .get(node_id)
        .and_then(|tab| tab.saved.as_ref().map(|saved| (tab, saved)))
    {
        Some((tab, _)) => tab.data().is_some_and(|data| lacks_method(&data)),
        None => workspace.tree.peek().get(node_id).is_some_and(node_lacks_method),
    }
}

/// The focused editor commits first, so what is written includes the last keystroke. Its commit
/// reaches the tab from a task, so one turn of the event loop passes before the tab is read.
///
/// The real engine answers with the file as re-read, the new baseline. The stub writes no files
/// (ADR-030) and answers nothing, so the baseline is then the draft as projected, which is what
/// the engine's re-read would return. `false` when the engine refused: the draft stays.
pub(crate) async fn commit_and_save(session: SessionStore, workspace: WorkspaceStore, node_id: &str) -> bool {
    editor::flush();
    dom::sleep(0).await;
    let Some(tab) = workspace.tabs.peek().get(node_id).cloned() else {
        return true;
    };
    if tab.kind == protocol::DocumentKind::Connection {
        // A new connection is written even untouched: Save is what creates its entry.
        if !tab.dirty() && !crate::model::connection::is_new_tab(node_id) {
            return true;
        }
        return crate::connections::save(session, workspace, node_id).await;
    }
    if !tab.dirty() {
        return true;
    }
    let projected = tab.saved.as_ref().map(|saved| NodeDocument {
        data: tab.data().unwrap_or_else(|| saved.data.clone()),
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
            session.fail_on(node_id, error);
            false
        }
    }
}
