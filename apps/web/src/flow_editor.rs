//! The flow tab (plan 034, phase 3): a header, the canvas filling the rest, a floating toolbar
//! under it, a rail of side panels at its right edge, a minimap at its left and the run drawer
//! sliding up over it. Every coordinate comes from `model::flow`, a pure function of the kinds'
//! descriptors and the density tokens; nothing here is measured from the DOM except the canvas's
//! own box, which turns a pointer into a world point.

use std::collections::HashSet;
use std::rc::Rc;

use dioxus::core::spawn_forever;
use dioxus::prelude::*;
use protocol::flow::{
    FieldKind, FieldSpec, FlowDocument, FlowEditOp, FlowEdited, FlowRunRequest, Glyph, KindDescriptor, PaletteGroup,
    Position,
};
use protocol::history::{FlowRunQuery, FlowRunRow};
use protocol::{DocumentKind, EngineCall, EngineError, Intent, MutateOp, NodeDocument, RunAcknowledgement};
use serde_json::{Value, json};

use crate::bridge;
use crate::controls::{Banner, BannerTone, IconButton, notice, tone_tag};
use crate::dom;
use crate::flow_canvas::{FlowCanvas, Minimap, provide_scene};
use crate::flow_drawer::RunDrawer;
use crate::flow_inspector::Inspector;
use crate::flow_panels::{OutlinePanel, SettingsPanel, VariablesPanel};
use crate::flow_problems::{ProblemsPopover, try_run};
use crate::flow_toolbar::Toolbar;
use crate::icons::{self, ICON_SIZE, MARK_SIZE, glyph};
use crate::menu::{ContextMenu, Entry};
use crate::model::flow::edit::{Draft, new_id, starting};
use crate::model::flow::geometry::{Point, TASK_WIDTH, snap};
use crate::model::flow::problem::plural;
use crate::model::flow::run::{Lineage, Run, Runs};
use crate::model::flow::view::{Sections, Viewport};
use crate::model::response::{Tone, tone_tag_class};
use crate::model::tabs::Tabs;
use crate::popover::{Align, Anchor};
use crate::session::{Ask, SessionStore, load};
use crate::shell::Handle;
use crate::sidebar_flows::{FLOW_DELETE_WARNING, RenameField};
use crate::workspace::WorkspaceStore;

/// The canvas a request dragged from the sidebar is dropped on.
pub const CANVAS_SELECTOR: &str = "#flow-canvas";
const SIDEBAR_WIDTH: f64 = 320.0;
const MIN_SIDEBAR: f64 = 240.0;
/// The run drawer's height when it first opens: this share of the stage, but never less than
/// `DRAWER_LEAST`, which shows a header and a handful of log rows.
const DRAWER_SHARE: f64 = 0.3;
const DRAWER_LEAST: f64 = 220.0;
const MIN_DRAWER: f64 = 120.0;
/// How often a live run's `waiting` clocks tick.
/// The exit code of an edit the engine refuses: a usage error.
const EDIT_REFUSED: i32 = 1;
const TICK_MS: u32 = 250;
/// How many recorded runs of a flow the run picker lists.
const HISTORY_LIMIT: u32 = 20;
/// How long a run waits for the edits sent before it, at most; an engine that never answers
/// does not hold the run back for good.
const EDITS_WAIT_MS: u32 = 5_000;
/// How often a waiting run looks again.
const EDITS_POLL_MS: u32 = 20;
const HISTORY_ERROR: &str = "The run history could not be read.";
const FLOATING: &str = "absolute z-chrome rounded-popover border border-line bg-panel shadow-popover";
const RAIL_BUTTON: &str = "flex size-control items-center justify-center rounded-sm text-glyph hover:bg-hover hover:text-ink aria-pressed:bg-selected aria-pressed:text-ink";
/// The header's problem count: a status tag's shape, pressable.
const PROBLEMS_CHIP: &str = "inline-flex shrink-0 items-center gap-1 rounded-sm px-1.5 py-px text-2xs hover:bg-warn/20";

/// What is selected on the canvas.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Selection {
    #[default]
    None,
    Nodes(Vec<String>),
    Edge(String),
}

impl Selection {
    pub fn has(&self, node: &str) -> bool {
        matches!(self, Self::Nodes(nodes) if nodes.iter().any(|id| id == node))
    }
}

/// Which run the drawer and the canvas show.
#[derive(Debug, Clone, PartialEq)]
pub enum Pick {
    Session(String),
    History(i64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InspectorTab {
    Config,
    LastRun,
}

/// What the right sidebar holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Panel {
    Inspector,
    Settings,
    Variables,
    Outline,
}

/// What a card's attached panel shows of its last firing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Io {
    Input,
    Output,
}

/// The floating surfaces the toolbar opens above itself, and the problem list under the
/// header's chip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Popup {
    Blocks,
    /// The block menu opened from an empty canvas, under its own `+ Block`.
    StartBlocks,
    RunOptions,
    /// Opened from the header's chip.
    Problems,
    /// Opened by a Run the problems stopped.
    RunProblems,
}

/// A variable whose path is being picked from what its wire brings.
#[derive(Debug, Clone, PartialEq)]
pub struct Picking {
    pub node: String,
    /// The list entry the variable is.
    pub item: String,
    /// The edit that wired it was made for this pick: cancelling takes that edit back.
    pub fresh: bool,
    /// The variable was made by that edit: its name follows the picked key until one is typed.
    pub created: bool,
}

/// A field of an output's value offered to the requests after it, from the Output panel.
#[derive(Debug, Clone, PartialEq)]
pub struct Using {
    pub node: String,
    pub port: String,
    pub path: String,
    /// The key nearest the field: what a variable made from it is named after.
    pub key: Option<String>,
    pub x: f64,
    pub y: f64,
}

/// One flow tab's state, shared by its panes.
#[derive(Clone, Copy, PartialEq)]
pub struct FlowState {
    pub node_id: Signal<String>,
    pub draft: Signal<Option<Draft>>,
    /// The engine's verdict when the file does not compile.
    pub error: Signal<Option<String>>,
    pending: Signal<u32>,
    /// The file text the engine last answered one of our edits with: a saved document that is
    /// not this came from outside, and the undo stacks no longer describe it.
    ours: Signal<Option<String>>,
    pub undo: Signal<Vec<Vec<FlowEditOp>>>,
    pub redo: Signal<Vec<Vec<FlowEditOp>>>,
    salt: Signal<usize>,
    pub viewport: Signal<Viewport>,
    pub size: Signal<(f64, f64)>,
    /// How much of the canvas's bottom the run drawer covers.
    pub covered: Signal<f64>,
    pub fitted: Signal<bool>,
    /// Panned or zoomed by hand: until then a resized canvas fits the flow again.
    pub touched: Signal<bool>,
    pub canvas: Signal<Option<web_sys::Element>>,
    pub selected: Signal<Selection>,
    pub pick: Signal<Option<Pick>>,
    pub replayed: Signal<Option<Run>>,
    /// The seq the timeline was scrubbed to; `None` is the run's end, or now while it streams.
    pub scrub: Signal<Option<u64>>,
    /// The log row picked, by its seq.
    pub row: Signal<Option<u64>>,
    pub lineage: Signal<Option<Lineage>>,
    pub tab: Signal<InspectorTab>,
    pub follow: Signal<bool>,
    /// A clock that ticks while a run streams, for the `waiting` texts.
    pub clock: Signal<f64>,
    pub panel: Signal<Option<Panel>>,
    pub drawer: Signal<bool>,
    pub popup: Signal<Option<Popup>>,
    /// The nodes whose additional settings are unfolded in the Config tab.
    pub expanded: Signal<HashSet<String>>,
    /// A card is being dragged: the selection rides a little higher while it moves.
    pub dragging: Signal<bool>,
    /// The cards whose variables the reader folded or opened, the other way from how they start.
    pub folded: Signal<HashSet<String>>,
    /// The card whose Input | Output panel stays open after it is deselected.
    pub pinned: Signal<Option<String>>,
    /// The side of a firing that panel shows.
    pub io: Signal<Io>,
    /// The wire under the pointer: it shows the button that removes it.
    pub hovered_wire: Signal<Option<String>>,
    /// The wire whose end is being dragged off its input: it is not drawn while it moves.
    pub detaching: Signal<Option<String>>,
    /// The variable the path picker is open on.
    pub picking: Signal<Option<Picking>>,
    /// The field whose Use menu is open.
    pub using: Signal<Option<Using>>,
    /// The field the inspector puts focus in when it opens.
    pub focus_field: Signal<Option<String>>,
    pub history: Resource<Vec<FlowRunRow>>,
}

impl FlowState {
    pub fn kinds(session: SessionStore) -> Rc<Vec<KindDescriptor>> {
        session.flow_kinds.peek().clone().unwrap_or_default()
    }

    /// Applies `ops` here at once and sends them; the inverse goes on the undo stack.
    pub fn edit(mut self, session: SessionStore, workspace: WorkspaceStore, mut ops: Vec<FlowEditOp>) {
        if let Some(draft) = self.draft.peek().as_ref() {
            ops.retain(|op| !draft.unchanged(op));
        }
        if ops.is_empty() {
            return;
        }
        let kinds = Self::kinds(session);
        let applied = self.draft.write().as_mut().map(|draft| draft.apply(&ops, &kinds));
        let inverse = match applied {
            Some(Ok(inverse)) => inverse,
            Some(Err(message)) => return refused(session, message),
            None => return,
        };
        self.undo.write().push(inverse);
        self.redo.write().clear();
        self.forget_removed(&ops);
        self.send(session, workspace, ops);
    }

    /// Sends ops already applied here, with the inverse the caller knows better than `apply`.
    pub fn commit(
        mut self,
        session: SessionStore,
        workspace: WorkspaceStore,
        ops: Vec<FlowEditOp>,
        inverse: Vec<FlowEditOp>,
    ) {
        if ops.is_empty() {
            return;
        }
        self.undo.write().push(inverse);
        self.redo.write().clear();
        self.send(session, workspace, ops);
    }

    /// Takes the newest batch off one stack, applies it and puts its inverse on the other.
    fn replay(mut self, session: SessionStore, workspace: WorkspaceStore, redo: bool) {
        let (mut from, mut to) = if redo {
            (self.redo, self.undo)
        } else {
            (self.undo, self.redo)
        };
        let Some(ops) = from.write().pop() else {
            return;
        };
        let kinds = Self::kinds(session);
        let applied = self.draft.write().as_mut().map(|draft| draft.apply(&ops, &kinds));
        let inverse = match applied {
            Some(Ok(inverse)) => inverse,
            Some(Err(message)) => {
                // The document moved under the stack: what is left of it would undo blindly.
                self.forget_history();
                return refused(session, message);
            }
            None => return,
        };
        to.write().push(inverse);
        self.forget_removed(&ops);
        self.send(session, workspace, ops);
    }

    /// Takes nodes and connections `ops` removed out of the selection, so the inspector never
    /// shows what is gone.
    fn forget_removed(self, ops: &[FlowEditOp]) {
        let selected = self.selected.peek().clone();
        let next = match selected {
            Selection::Nodes(nodes) => {
                let kept: Vec<String> = nodes
                    .into_iter()
                    .filter(|id| {
                        !ops.iter()
                            .any(|op| matches!(op, FlowEditOp::DeleteNode { node } if node == id))
                    })
                    .collect();
                if kept.is_empty() {
                    Selection::None
                } else {
                    Selection::Nodes(kept)
                }
            }
            Selection::Edge(edge)
                if ops
                    .iter()
                    .any(|op| matches!(op, FlowEditOp::Disconnect { connection } if *connection == edge)) =>
            {
                Selection::None
            }
            other => other,
        };
        if *self.selected.peek() != next {
            self.select(next);
        }
    }

    /// Drops both stacks: their inverses were made against a document that is not the one shown.
    fn forget_history(mut self) {
        self.undo.write().clear();
        self.redo.write().clear();
    }

    pub fn undo(self, session: SessionStore, workspace: WorkspaceStore) {
        self.replay(session, workspace, false);
    }

    pub fn redo(self, session: SessionStore, workspace: WorkspaceStore) {
        self.replay(session, workspace, true);
    }

    /// Undoes the newest edit as though it was never made: redo does not bring it back.
    pub fn retract(mut self, session: SessionStore, workspace: WorkspaceStore) {
        let before = self.redo.peek().len();
        self.undo(session, workspace);
        if self.redo.peek().len() > before {
            self.redo.write().pop();
        }
    }

    /// Makes the two newest edits one: undo takes both back at once.
    pub fn join_last(mut self) {
        let mut undo = self.undo.write();
        if undo.len() < 2 {
            return;
        }
        let (Some(newest), Some(older)) = (undo.pop(), undo.pop()) else {
            return;
        };
        undo.push(newest.into_iter().chain(older).collect());
    }

    pub fn new_id(mut self) -> String {
        let salt = *self.salt.peek();
        self.salt.set(salt + 1);
        self.draft
            .peek()
            .as_ref()
            .map_or_else(String::new, |draft| new_id(&draft.doc, salt))
    }

    /// The engine writes the file and answers with it; the stub answers nothing, and the edit
    /// stays the page's.
    fn send(mut self, session: SessionStore, mut workspace: WorkspaceStore, ops: Vec<FlowEditOp>) {
        let node_id = self.node_id.peek().clone();
        *self.pending.write() += 1;
        let mut sending = session.flow_sending;
        *sending.write().entry(node_id.clone()).or_default() += 1;
        // Sent from outside the component that asked, which may be a menu already gone.
        spawn_forever(async move {
            let answer = bridge::intent_answer::<FlowEdited>(Intent::FlowEdit {
                node_id: node_id.clone(),
                ops,
            })
            .await;
            if let Some(count) = sending.write().get_mut(&node_id) {
                *count = count.saturating_sub(1);
            }
            // The tab may have closed meanwhile; the file is written all the same.
            if let Ok(mut pending) = self.pending.try_write() {
                *pending = pending.saturating_sub(1);
            } else {
                return;
            }
            match answer {
                Ok(Some(edited)) => {
                    self.ours.set(Some(edited.document.text.clone()));
                    workspace.tabs.write().loaded(edited.document);
                }
                Ok(None) => {}
                Err(error) => {
                    self.forget_history();
                    session.fail(error);
                    // What the file holds now is the truth again.
                    load(workspace, node_id);
                }
            }
        });
    }

    /// A client point in the canvas's own coordinates.
    /// Whether the document the tab saved is the engine's answer to our own last edit.
    fn is_ours(self, text: &str) -> bool {
        self.ours.peek().as_deref() == Some(text)
    }

    pub fn local(self, client: Point) -> Point {
        self.canvas.peek().as_ref().map_or(client, |element| {
            let rect = element.get_bounding_client_rect();
            Point::new(client.x - rect.left(), client.y - rect.top())
        })
    }

    /// The world point at the canvas's centre, where a block picked from the menu lands.
    pub fn centre(self) -> Point {
        let (width, height) = *self.size.peek();
        self.viewport.peek().to_world(Point::new(width / 2.0, height / 2.0))
    }

    pub fn add_node(
        self,
        session: SessionStore,
        workspace: WorkspaceStore,
        type_id: &str,
        at: Point,
        config: Option<Value>,
    ) -> Option<String> {
        let id = self.new_id();
        if id.is_empty() {
            return None;
        }
        let pos = Position {
            x: snap(at.x - TASK_WIDTH / 2.0),
            y: snap(at.y),
        };
        let kinds = Self::kinds(session);
        let kind = kinds.iter().find(|kind| kind.reads(type_id));
        let op = FlowEditOp::AddNode {
            id: Some(id.clone()),
            type_id: type_id.to_owned(),
            pos,
            config: starting(kind, config),
        };
        self.edit(session, workspace, vec![op]);
        self.select(Selection::Nodes(vec![id.clone()]));
        Some(id)
    }

    /// Adds a request block at the canvas's centre and opens the inspector's request picker on it.
    pub fn add_request(self, session: SessionStore, workspace: WorkspaceStore) {
        let kinds = Self::kinds(session);
        let Some((kind, field)) = request_kind(&kinds) else {
            return;
        };
        if let Some(id) = self.add_node(session, workspace, &kind.type_id, self.centre(), None) {
            self.inspect(&id, Some(field.key.to_string()));
        }
    }

    /// Selects, and opens the inspector on a single node or an edge or closes it on nothing; a side panel
    /// the user opened by hand stays.
    pub fn select(mut self, selection: Selection) {
        let single = matches!(&selection, Selection::Nodes(nodes) if nodes.len() == 1)
            || matches!(selection, Selection::Edge(_));
        if *self.selected.peek() != selection {
            self.selected.set(selection);
        }
        let panel = *self.panel.peek();
        if single && panel != Some(Panel::Inspector) && panel.is_none() {
            self.panel.set(Some(Panel::Inspector));
        } else if !single && panel == Some(Panel::Inspector) {
            self.panel.set(None);
        }
    }

    /// Opens the inspector on `node`, on its Config tab, with focus in `field` when given.
    pub fn inspect(mut self, node: &str, field: Option<String>) {
        if !self.selected.peek().has(node) {
            self.selected.set(Selection::Nodes(vec![node.to_owned()]));
        }
        self.panel.set(Some(Panel::Inspector));
        self.tab.set(InspectorTab::Config);
        self.focus_field.set(field);
    }

    pub fn toggle_panel(mut self, panel: Panel) {
        let open = *self.panel.peek();
        self.panel.set(if open == Some(panel) { None } else { Some(panel) });
    }

    /// Shows a recorded run: the drawer and the canvas replay it.
    pub fn open_history(mut self, session: SessionStore, id: i64) {
        // Asked from a picker's list, which is gone before the answer comes.
        spawn_forever(async move {
            match bridge::flow_run(id).await {
                Ok(Some(record)) => {
                    if self.replayed.try_peek().is_err() {
                        return;
                    }
                    let row = record.row;
                    let mut run = Run::recorded(row.run_id, row.file, row.started as f64, id, &record.events)
                        .with_kept(record.packets);
                    run.finish(None);
                    self.replayed.set(Some(run));
                    self.pick.set(Some(Pick::History(id)));
                    self.scrub.set(None);
                    self.row.set(None);
                    self.lineage.set(None);
                }
                Ok(None) => {}
                Err(error) => session.fail(error),
            }
        });
    }

    /// Shows a run of this launch.
    pub fn open_session_run(mut self, run_id: &str) {
        self.pick.set(Some(Pick::Session(run_id.to_owned())));
        self.replayed.set(None);
        self.scrub.set(None);
        self.row.set(None);
        self.lineage.set(None);
    }
}

/// An edit the page will not send because the engine would refuse it: said once, kept nowhere.
pub fn refused(session: SessionStore, message: String) {
    session.fail(EngineError {
        message,
        details: Vec::new(),
        exit_code: EDIT_REFUSED,
    });
}

/// The run shown: the picked one, else this launch's newest run of the flow.
pub fn shown_run<'a>(runs: &'a Runs, replayed: &'a Option<Run>, pick: &Option<Pick>, file: &'a str) -> Option<&'a Run> {
    match pick {
        Some(Pick::History(id)) => replayed.as_ref().filter(|run| run.history == Some(*id)),
        Some(Pick::Session(run_id)) => runs.find(run_id),
        None => runs.of(file).next(),
    }
}

/// Cmd+Enter and the Run button: starts the flow in the environment the tab bar picked, with the
/// scenario and timeout its run options hold.
pub fn run_flow(session: SessionStore, node_id: &str) {
    if session.flow_runs.peek().live(node_id).is_some() {
        return;
    }
    // A field still being typed in commits on blur; the run then waits for every edit the file
    // has not taken yet, so it runs what the canvas shows.
    dom::commit_active();
    let node_id = node_id.to_owned();
    spawn_forever(async move {
        dom::next_frame_within().await;
        let mut waited = 0;
        while waited < EDITS_WAIT_MS
            && session
                .flow_sending
                .peek()
                .get(&node_id)
                .is_some_and(|count| *count > 0)
        {
            dom::sleep(EDITS_POLL_MS).await;
            waited += EDITS_POLL_MS;
        }
        if session.flow_runs.peek().live(&node_id).is_some() {
            return;
        }
        let mut args = FlowRunRequest::new(node_id.clone());
        args.environment = session.environment.peek().clone();
        args.scenario = session.flow_scenarios.peek().get(&node_id).cloned();
        args.timeout_ms = session.flow_timeouts.peek().get(&node_id).copied();
        match bridge::engine::<RunAcknowledgement>(EngineCall::FlowRun { args }).await {
            Ok(ack) => {
                let mut runs = session.flow_runs;
                runs.write().acknowledged(&ack.run_id, &node_id, dom::epoch_ms());
            }
            Err(error) => session.fail(error),
        }
    });
}

pub fn cancel_flow(session: SessionStore, node_id: &str) {
    let Some(run_id) = session.flow_runs.peek().live(node_id).map(|run| run.id.clone()) else {
        return;
    };
    spawn_forever(async move {
        if let Err(error) = bridge::engine::<Value>(EngineCall::FlowCancel { run_id }).await {
            session.fail(error);
        }
    });
}

/// Cancels the live run of every flow whose tab was open and has closed, so a run nobody can see
/// or stop is not left going; an agent's run on a flow never opened is the agent's. Answers the
/// flows open now.
pub fn cancel_closed(session: SessionStore, open: &HashSet<String>, tabs: &Tabs) -> HashSet<String> {
    let now: HashSet<String> = tabs
        .tabs
        .iter()
        .filter(|tab| tab.kind == DocumentKind::Flow)
        .map(|tab| tab.node_id.clone())
        .collect();
    for closed in open.difference(&now) {
        cancel_flow(session, closed);
    }
    now
}

/// The palette group's glyph, the one tinted mark a node carries.
pub fn group_glyph(group: PaletteGroup) -> (&'static str, &'static str) {
    match group {
        PaletteGroup::Requests => (icons::REQUEST, "text-method-get"),
        PaletteGroup::Logic => (icons::LOGIC, "text-method-patch"),
        PaletteGroup::Looping => (icons::REPEAT, "text-method-patch"),
        PaletteGroup::Data => (icons::DATA, "text-method-put"),
        PaletteGroup::Messaging => (icons::MESSAGING, "text-method-grpc"),
        PaletteGroup::Callbacks => (icons::CALLBACK, "text-method-post"),
        PaletteGroup::Output => (icons::OUTPUT, "text-ink-dim"),
    }
}

/// The kind a request becomes, and its field naming the request: the first with a request picker.
fn request_kind(kinds: &[KindDescriptor]) -> Option<(&KindDescriptor, &FieldSpec)> {
    kinds.iter().find_map(|kind| {
        kind.fields
            .iter()
            .find(|field| field.kind == FieldKind::RequestRef)
            .map(|field| (kind, field))
    })
}

/// A kind's glyph and colour in the block menu. A kind that names a request draws the HTTP globe
/// until a picked request says otherwise; the card reads that request (`flow_canvas::node_glyph`).
pub fn kind_glyph(kind: &KindDescriptor) -> (&'static str, &'static str) {
    let (path, tint) = group_glyph(kind.group);
    let own = match kind.glyph {
        Glyph::Group => path,
        Glyph::Split => icons::SPLIT,
        Glyph::Braces => icons::BRACES,
        Glyph::Code => icons::CODE,
        Glyph::Timer => icons::TIMER,
        Glyph::Merge => icons::MERGE,
        Glyph::Repeat => icons::REPEAT,
        Glyph::ListNumbers => icons::LIST_NUMBERS,
        Glyph::Tray => icons::TRAY,
        Glyph::Text => icons::TEXT_AA,
        Glyph::Toggle => icons::TOGGLE,
        Glyph::Hash => icons::HASH,
        Glyph::Null => icons::NULL,
        Glyph::Path => icons::PATH,
        Glyph::Clock => icons::CLOCK,
        Glyph::Calendar => icons::CALENDAR,
        Glyph::CalendarClock => icons::CALENDAR_CLOCK,
        Glyph::Brackets => icons::BRACKETS,
        Glyph::Parens => icons::PARENS,
        Glyph::VariableSet => icons::VARIABLE_SET,
        Glyph::VariableGet => icons::VARIABLE_GET,
        Glyph::Template => icons::TEMPLATE,
        Glyph::Sliders => icons::SLIDERS,
    };
    if Sections::of(kind).request.is_some() {
        (icons::HTTP_REQUEST, tint)
    } else {
        (own, tint)
    }
}

/// The flow's name, from the compiled view or else the file.
fn flow_name(draft: &Draft) -> String {
    draft
        .view
        .as_ref()
        .map(|view| view.name.clone())
        .or_else(|| draft.doc.get("name").and_then(Value::as_str).map(str::to_owned))
        .unwrap_or_default()
}

#[derive(Clone, Copy, PartialEq)]
enum More {
    Rename,
    Delete,
}

/// The flow's title as a field while it is renamed: the title's own size, so nothing moves.
const TITLE_FIELD: &str = "h-control min-w-0 max-w-96 flex-1 rounded-sm border border-accent bg-control px-1 text-lg font-semibold text-ink outline-none";
const RENAME_TITLE: &str = "Double-click to rename";

#[component]
pub fn FlowEditor(node_id: String) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let history_file = node_id.clone();
    // History is read again each time a run of this launch ends, so it lists that run too.
    let ended = use_memo(move || {
        session
            .flow_runs
            .read()
            .of(&history_file)
            .filter(|run| !run.live)
            .count()
    });
    let history_id = node_id.clone();
    let history = use_resource(move || {
        let _ = ended();
        let root = workspace.root.read().clone();
        let file = history_id.clone();
        async move {
            let Some(root) = root else {
                return Vec::new();
            };
            let query = FlowRunQuery {
                root,
                file: Some(file),
                limit: Some(HISTORY_LIMIT),
            };
            match bridge::flow_runs(&query).await {
                Ok(rows) => rows,
                Err(error) => {
                    web_sys::console::warn_1(&format!("{HISTORY_ERROR} {}", error.message).into());
                    Vec::new()
                }
            }
        }
    });
    let mut state = use_context_provider(|| FlowState {
        node_id: Signal::new(node_id.clone()),
        draft: Signal::new(None),
        error: Signal::new(None),
        pending: Signal::new(0),
        ours: Signal::new(None),
        undo: Signal::new(Vec::new()),
        redo: Signal::new(Vec::new()),
        salt: Signal::new(0),
        viewport: Signal::new(Viewport::default()),
        size: Signal::new((0.0, 0.0)),
        covered: Signal::new(0.0),
        fitted: Signal::new(false),
        touched: Signal::new(false),
        canvas: Signal::new(None),
        selected: Signal::new(Selection::None),
        pick: Signal::new(None),
        replayed: Signal::new(None),
        scrub: Signal::new(None),
        row: Signal::new(None),
        lineage: Signal::new(None),
        tab: Signal::new(InspectorTab::Config),
        follow: Signal::new(true),
        clock: Signal::new(0.0),
        panel: Signal::new(None),
        drawer: Signal::new(false),
        popup: Signal::new(None),
        expanded: Signal::new(HashSet::new()),
        dragging: Signal::new(false),
        folded: Signal::new(HashSet::new()),
        pinned: Signal::new(None),
        io: Signal::new(Io::Output),
        hovered_wire: Signal::new(None),
        detaching: Signal::new(None),
        picking: Signal::new(None),
        using: Signal::new(None),
        focus_field: Signal::new(None),
        history,
    });
    let scene = provide_scene(state, session);
    // Cmd+Enter and the palette's Send ask through the session; this tab answers for its file.
    use_effect(move || {
        let asked = session.flow_run_asked.read().clone();
        if asked.is_some_and(|file| file == *state.node_id.peek()) {
            let mut store = session.flow_run_asked;
            store.set(None);
            try_run(state, session, &scene.peek());
        }
    });
    // Settings > Flows wrote the workspace's default while this flow was open: its blocks read it
    // at once.
    use_effect(move || {
        session.flow_defaults.read();
        let mut draft = state.draft;
        if let Some(view) = draft.write().as_mut().and_then(|draft| draft.view.as_mut()) {
            fresh_layers(session, workspace, &state.node_id.peek(), view);
        }
    });

    use_hook(move || {
        if session.flow_kinds.peek().is_none() {
            spawn(async move {
                match bridge::engine::<Vec<KindDescriptor>>(EngineCall::FlowKinds).await {
                    Ok(kinds) => {
                        let mut store = session.flow_kinds;
                        store.set(Some(Rc::new(kinds)));
                    }
                    Err(error) => session.fail(error),
                }
            });
        }
    });

    // The saved document is the truth whenever no edit of ours is still on its way.
    let saved_id = node_id.clone();
    let saved = use_memo(move || -> Option<NodeDocument> {
        workspace.tabs.read().get(&saved_id).and_then(|tab| tab.saved.clone())
    });
    use_effect(move || {
        let Some(document) = saved() else {
            return;
        };
        // Nor while a card is dragged: the drop sends its move, and the answer to that lands after.
        if *state.pending.peek() > 0 || *state.dragging.read() {
            return;
        }
        if state.draft.peek().is_some() && !state.is_ours(&document.text) {
            state.forget_history();
        }
        match serde_json::from_value::<FlowDocument>(document.data) {
            Ok(mut flow) => {
                state.error.set(flow.error.clone());
                if let Some(view) = flow.view.as_mut() {
                    fresh_layers(session, workspace, &state.node_id.peek(), view);
                }
                state.draft.set(Some(Draft::new(flow.doc, flow.view)));
            }
            Err(cause) => state.error.set(Some(cause.to_string())),
        }
    });

    // A new run of this flow takes the drawer and the canvas over from what was picked, and
    // opens the drawer.
    let live_id = node_id.clone();
    let live = use_memo(move || session.flow_runs.read().live(&live_id).map(|run| run.id.clone()));
    use_effect(move || {
        if live().is_some() {
            state.pick.set(None);
            state.scrub.set(None);
            state.row.set(None);
            state.lineage.set(None);
            state.follow.set(true);
            state.drawer.set(true);
        }
    });
    // The clock ticks only while a run is live; the resource starts again when one begins.
    use_resource(move || async move {
        if live().is_none() {
            return;
        }
        loop {
            dom::sleep(TICK_MS).await;
            if live.peek().is_none() {
                break;
            }
            state.clock.set(dom::epoch_ms());
        }
    });

    // Reopened after a relaunch, the flow shows its newest recorded run.
    use_effect(move || {
        let rows = history.read();
        let Some(newest) = rows.as_ref().and_then(|rows| rows.first()) else {
            return;
        };
        let file = state.node_id.peek().clone();
        if state.pick.peek().is_none() && session.flow_runs.peek().of(&file).next().is_none() {
            state.open_history(session, newest.id);
        }
    });

    // A request dropped here from the sidebar becomes a request node where it fell.
    use_effect(move || {
        let Some(drop) = session.flow_drop.read().clone() else {
            return;
        };
        let mut pending_drop = session.flow_drop;
        pending_drop.set(None);
        let kinds = FlowState::kinds(session);
        let Some((kind, field)) = request_kind(&kinds) else {
            return;
        };
        let at = state.viewport.peek().to_world(state.local(Point::new(drop.x, drop.y)));
        let element = json!({ "name": drop.name, "method": drop.method, "path": drop.node_id });
        let config = json!({ field.key.as_ref(): element });
        state.add_node(session, workspace, &kind.type_id, at, Some(config));
    });

    let mut sidebar = use_signal(|| SIDEBAR_WIDTH);
    let mut stage = use_signal(|| 0.0_f64);
    let mut drawer_height = use_signal(|| None::<f64>);
    let mut more = use_signal(|| None::<Anchor>);
    let mut title_renaming = use_signal(|| None::<String>);
    let mut title_refused = use_signal(|| None::<(String, String)>);
    let drawer_px = move || {
        drawer_height()
            .unwrap_or((stage() * DRAWER_SHARE).max(DRAWER_LEAST))
            .clamp(MIN_DRAWER.min(stage()), (stage() - MIN_DRAWER).max(MIN_DRAWER))
    };
    use_effect(move || {
        let covered = if (state.drawer)() { drawer_px() } else { 0.0 };
        if *state.covered.peek() != covered {
            state.covered.set(covered);
        }
    });

    let draft = state.draft.read();
    let Some(current) = draft.as_ref() else {
        let tab_error = workspace.tabs.read().get(&node_id).and_then(|tab| tab.error.clone());
        return match (tab_error, state.error.read().clone()) {
            (Some(error), _) => rsx! { {notice(&error.message)} },
            (None, Some(error)) => rsx! { {notice(&error)} },
            (None, None) => rsx! { {notice("Loading the flow…")} },
        };
    };
    let name = flow_name(current);
    let problems = current.view.as_ref().map_or(0, |view| view.problems.len());
    let warnings = current.view.as_ref().map_or(0, |view| view.warnings.len());
    let compiles = current.view.is_some() && state.error.read().is_none();
    drop(draft);
    let error = state.error.read().clone();
    let popup = (state.popup)();
    // A problem is not an error while the flow is being built: the chip says how many in the
    // warning tone and lists them; nothing is red until a run is asked for.
    let tag = if !compiles {
        tone_tag("does not compile", Tone::Danger)
    } else if problems > 0 {
        rsx! {
            div { class: "relative flex",
                button {
                    id: "flow-problems",
                    r#type: "button",
                    class: "{PROBLEMS_CHIP} {tone_tag_class(Tone::Warn)}",
                    "aria-haspopup": "dialog",
                    "aria-expanded": "{popup == Some(Popup::Problems)}",
                    onclick: move |_| {
                        let open = *state.popup.peek() == Some(Popup::Problems);
                        state.popup.set(if open { None } else { Some(Popup::Problems) });
                    },
                    {glyph(icons::WARNING_FILL, MARK_SIZE, "shrink-0")}
                    {plural(problems, "problem")}
                }
                if popup == Some(Popup::Problems) {
                    ProblemsPopover { over_run: false }
                }
            }
        }
    } else if warnings > 0 {
        tone_tag(&plural(warnings, "warning"), Tone::Warn)
    } else {
        // A flow that compiles is the normal case, and says nothing.
        rsx! {}
    };
    let panel = (state.panel)();
    let drawer_open = (state.drawer)();
    let drawer_px = drawer_px();
    let duplicate_id = node_id.clone();
    let delete_id = node_id.clone();
    let delete_name = name.clone();
    let rename_id = node_id.clone();

    rsx! {
        div {
            id: "flow-editor",
            class: "flex min-h-0 flex-1 flex-col",
            onkeydown: move |event: KeyboardEvent| {
                let modifiers = event.modifiers();
                let backslash = event.code() == Code::Backslash
                    || matches!(event.key(), Key::Character(key) if key == "\\" || key == "«");
                if modifiers.alt() && (modifiers.meta() || modifiers.ctrl()) && backslash {
                    event.prevent_default();
                    let open = state.panel.peek().is_some();
                    state.panel.set(if open { None } else { Some(Panel::Inspector) });
                }
            },
            header { class: "flex h-tab shrink-0 items-center gap-2 border-b border-line px-gutter",
                if title_renaming.read().as_deref() == Some(node_id.as_str()) {
                    RenameField {
                        id: node_id.clone(),
                        name: name.clone(),
                        renaming: title_renaming,
                        refused: title_refused,
                        field_id: "flow-name-field".to_owned(),
                        class: TITLE_FIELD.to_owned(),
                    }
                    if let Some((_, message)) = title_refused() {
                        span { id: "flow-name-refused", class: "min-w-0 truncate text-2xs text-danger", title: "{message}", "{message}" }
                    }
                } else {
                    h1 {
                        id: "flow-name",
                        class: "min-w-0 truncate text-lg font-semibold text-ink",
                        title: RENAME_TITLE,
                        ondoubleclick: {
                            let id = node_id.clone();
                            move |_| title_renaming.set(Some(id.clone()))
                        },
                        "{name}"
                    }
                }
                span { id: "flow-compile", class: "shrink-0", {tag} }
                div { class: "flex-1" }
                IconButton {
                    id: "flow-duplicate".to_owned(),
                    label: "Duplicate flow".to_owned(),
                    onclick: move |_| session.mutate_and_open(workspace, MutateOp::Duplicate { target_id: duplicate_id.clone(), order: None }),
                    {glyph(icons::DUPLICATE, ICON_SIZE, "")}
                }
                IconButton {
                    id: "flow-more".to_owned(),
                    label: "More".to_owned(),
                    active: Some(more.read().is_some()),
                    onclick: move |_| more.set(Anchor::below_element("#flow-more", Align::End)),
                    {glyph(icons::MORE, ICON_SIZE, "")}
                }
            }
            if let Some(anchor) = more() {
                ContextMenu {
                    anchor,
                    entries: vec![
                        Entry::item("Rename flow", glyph(icons::RENAME, ICON_SIZE, ""), More::Rename),
                        Entry::Separator,
                        Entry::item("Delete flow", glyph(icons::DELETE, ICON_SIZE, ""), More::Delete).danger(),
                    ],
                    on_pick: move |action| match action {
                        More::Rename => {
                            title_refused.set(None);
                            title_renaming.set(Some(rename_id.clone()));
                        }
                        More::Delete => {
                            let target = delete_id.clone();
                            session.ask(Ask::Confirm {
                                title: format!("Delete {delete_name}?"),
                                body: FLOW_DELETE_WARNING.to_owned(),
                                submit: "Delete".to_owned(),
                                on_confirm: Rc::new(move || {
                                    let target = target.clone();
                                    spawn_forever(async move {
                                        if session.mutated(MutateOp::Delete { target_id: target.clone() }).await {
                                            let mut tabs = workspace.tabs;
                                            tabs.write().close(&target);
                                        }
                                    });
                                }),
                            });
                        }
                    },
                    on_dismiss: move |()| more.set(None),
                }
            }
            // A file the engine cannot read at all has no cards to mark: that one stays a bar.
            if let Some(error) = error {
                div { class: "shrink-0 px-gutter pt-gutter",
                    Banner { tone: BannerTone::Danger, message: "This flow does not compile.".to_owned(), details: vec![error] }
                }
            }
            div { class: "flex min-h-0 flex-1",
                div {
                    class: "relative min-h-0 min-w-0 flex-1 overflow-hidden",
                    onresize: move |event| {
                        if let Ok(size) = event.data().get_content_box_size() {
                            stage.set(size.height);
                        }
                    },
                    FlowCanvas {}
                    Rail { panel }
                    Minimap { bottom: if drawer_open { drawer_px } else { 0.0 } }
                    Toolbar { bottom: if drawer_open { drawer_px } else { 0.0 } }
                    if drawer_open {
                        div {
                            // Clips: nothing of the drawer may draw over the canvas above it.
                            id: "flow-drawer-pane",
                            class: "absolute inset-x-0 bottom-0 z-chrome flex min-w-0 flex-col overflow-hidden border-t border-line bg-panel",
                            style: "height: {drawer_px}px",
                            Handle {
                                label: "Resize the run drawer",
                                on_drag: move |delta: f64| drawer_height.set(Some(drawer_px - delta)),
                            }
                            RunDrawer {}
                        }
                    }
                }
                if let Some(panel) = panel {
                    Handle {
                        column: true,
                        label: "Resize the side panel",
                        on_drag: move |delta: f64| sidebar.set((sidebar() - delta).max(MIN_SIDEBAR)),
                    }
                    aside {
                        id: "flow-sidebar",
                        "aria-label": "Side panel",
                        class: "flex min-h-0 shrink-0 flex-col bg-panel",
                        style: "width: {sidebar()}px",
                        match panel {
                            Panel::Inspector => rsx! { Inspector {} },
                            Panel::Settings => rsx! { SettingsPanel {} },
                            Panel::Variables => rsx! { VariablesPanel {} },
                            Panel::Outline => rsx! { OutlinePanel {} },
                        }
                    }
                }
            }
        }
    }
}

/// The side panels' switches, floating at the canvas's top right.
#[component]
fn Rail(panel: Option<Panel>) -> Element {
    let state = use_context::<FlowState>();
    let buttons = [
        (Panel::Inspector, "flow-rail-inspector", "Inspector", icons::SLIDERS),
        (Panel::Settings, "flow-rail-settings", "Flow settings", icons::SETTINGS),
        (
            Panel::Variables,
            "flow-rail-variables",
            "Inputs and scenarios",
            icons::DATA,
        ),
        (Panel::Outline, "flow-rail-outline", "Outline", icons::OUTLINE),
    ];
    rsx! {
        div {
            id: "flow-rail",
            class: "{FLOATING} top-4 right-4 flex flex-col gap-0.5 p-1",
            role: "toolbar",
            "aria-label": "Side panels",
            "aria-orientation": "vertical",
            onpointerdown: move |event| event.stop_propagation(),
            for (which, id, label, path) in buttons {
                button {
                    key: "{id}",
                    id,
                    r#type: "button",
                    class: RAIL_BUTTON,
                    title: label,
                    "aria-label": label,
                    "aria-pressed": "{panel == Some(which)}",
                    onclick: move |_| state.toggle_panel(which),
                    {glyph(path, ICON_SIZE, "")}
                }
            }
        }
    }
}

/// What this session wrote to `.postman/preman.yaml` since the flow's saved document was read:
/// the flow's own say from its Flow settings, the workspace's from Settings > Flows (record 115).
fn fresh_layers(session: SessionStore, workspace: WorkspaceStore, flow: &str, view: &mut protocol::flow::FlowView) {
    if let Some(said) = session.flow_scripts_write.peek().get(flow) {
        view.scripts_write.flow = *said;
    }
    if let Some((root, defaults)) = session.flow_defaults.peek().as_ref()
        && workspace.root.peek().as_deref() == Some(root.as_str())
    {
        view.scripts_write.workspace = defaults.scripts_write;
    }
}
