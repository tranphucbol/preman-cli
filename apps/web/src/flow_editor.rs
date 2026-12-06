//! The flow tab (plan 034, phase 3): the breadcrumb, the run toolbar, the palette, the canvas,
//! the inspector and the run drawer. Every coordinate comes from `model::flow`, a pure function of
//! the kinds' descriptors and the density tokens; nothing here is measured from the DOM except
//! the canvas's own box, which turns a pointer into a world point.

use std::collections::HashSet;
use std::rc::Rc;

use dioxus::core::spawn_forever;
use dioxus::prelude::*;
use protocol::flow::{
    FieldKind, FlowDocument, FlowEditOp, FlowEdited, FlowRunRequest, KindDescriptor, PaletteGroup, PortRole, Position,
};
use protocol::{EngineCall, Intent, NodeDocument, RunAcknowledgement};
use serde_json::{Value, json};

use crate::bridge;
use crate::controls::{Banner, BannerTone, Button, Choice, Select, Variant, notice, status_tag, tone_tag};
use crate::dom;
use crate::flow_drawer::RunDrawer;
use crate::flow_inspector::Inspector;
use crate::icons::{self, ICON_SIZE, glyph};
use crate::method::method_class;
use crate::model::flow::edit::{Draft, new_id, node_position, summary as request_summary};
use crate::model::flow::geometry::{GRID, NODE_WIDTH, PORT_DOT, Point, path, route, snap};
use crate::model::flow::run::{Lineage, NodeLook, Phase, Run, Runs, waited};
use crate::model::flow::view::{Hit, Scene, Viewport};
use crate::model::response::Tone;
use crate::session::{FlowDrop, SessionStore, load};
use crate::shell::{AppearanceStore, Handle};
use crate::workspace::WorkspaceStore;

/// The canvas a request dragged from the sidebar is dropped on.
pub const CANVAS_SELECTOR: &str = "#flow-canvas";
const PALETTE_WIDTH: f64 = 200.0;
const INSPECTOR_WIDTH: f64 = 320.0;
const DRAWER_HEIGHT: f64 = 240.0;
const MIN_SIDE: f64 = 140.0;
const MIN_DRAWER: f64 = 96.0;
/// Pixels a press travels before it is a drag rather than a click.
const DRAG_THRESHOLD_PX: f64 = 4.0;
/// One notch of the zoom buttons.
const ZOOM_STEP: f64 = 1.25;
/// How fast a wheel or pinch zooms: the factor is `exp(-delta × this)`.
const WHEEL_ZOOM: f64 = 0.01;
/// The room the edge layer keeps past the nodes, for the routes that dip below them.
const EDGE_PAD: f64 = 64.0;
/// Where the ghosts of nodes the file no longer has stand, right of the flow.
const GHOST_GAP: f64 = 48.0;
/// How often a live run's `waiting` clocks tick.
const TICK_MS: u32 = 250;
const NODE: &str = "absolute flex flex-col rounded-md bg-panel outline-none";
const NODE_EDGE: &str = "pointer-events-none absolute inset-0 rounded-md border";
const PORT_ROW: &str = "flex h-row items-center justify-between gap-2 px-3 text-xs text-ink-dim";
const DOT: &str = "pointer-events-none absolute size-2 rounded-full";
const PALETTE_ROW: &str = "flex h-row w-full min-w-0 cursor-default items-center gap-1.5 px-2 text-left text-sm text-ink hover:bg-hover focus-visible:outline-1 focus-visible:-outline-offset-1 focus-visible:outline-accent";
const DRAG_PILL: &str = "pointer-events-none fixed z-drag flex h-row max-w-64 items-center gap-1.5 rounded-sm border border-accent bg-control px-2 text-xs text-ink shadow-float";
const OVERLAY: &str = "absolute right-gutter bottom-gutter z-chrome flex items-center gap-0.5 rounded-md border border-line bg-panel p-0.5";
const OVERLAY_BUTTON: &str =
    "flex size-control items-center justify-center rounded-sm text-glyph hover:bg-hover hover:text-ink";

/// What is selected on the canvas.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Selection {
    #[default]
    None,
    Nodes(Vec<String>),
    Edge(String),
}

impl Selection {
    fn has(&self, node: &str) -> bool {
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

/// A press on the canvas that became a drag.
#[derive(Debug, Clone, PartialEq)]
enum Gesture {
    Pan {
        from: Point,
        origin: Viewport,
    },
    Move {
        from: Point,
        origins: Vec<(String, Position)>,
        moved: bool,
    },
    Connect {
        node: String,
        port: String,
        from: Point,
        to: Point,
    },
    Band {
        a: Point,
        b: Point,
    },
}

/// A kind carried from the palette.
#[derive(Debug, Clone, PartialEq)]
struct Carried {
    type_id: String,
    title: String,
    start: (f64, f64),
    at: (f64, f64),
    active: bool,
}

/// One flow tab's state, shared by its panes.
#[derive(Clone, Copy, PartialEq)]
pub struct FlowState {
    pub node_id: Signal<String>,
    pub draft: Signal<Option<Draft>>,
    /// The engine's verdict when the file does not compile.
    pub error: Signal<Option<String>>,
    pending: Signal<u32>,
    undo: Signal<Vec<Vec<FlowEditOp>>>,
    salt: Signal<usize>,
    pub viewport: Signal<Viewport>,
    size: Signal<(f64, f64)>,
    fitted: Signal<bool>,
    /// Panned or zoomed by hand: until then a resized canvas fits the flow again.
    touched: Signal<bool>,
    canvas: Signal<Option<web_sys::Element>>,
    pub selected: Signal<Selection>,
    gesture: Signal<Option<Gesture>>,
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
}

impl FlowState {
    fn kinds(session: SessionStore) -> Rc<Vec<KindDescriptor>> {
        session.flow_kinds.peek().clone().unwrap_or_default()
    }

    /// Applies `ops` here at once and sends them; the inverse goes on the undo stack.
    pub fn edit(mut self, session: SessionStore, workspace: WorkspaceStore, ops: Vec<FlowEditOp>) {
        if ops.is_empty() {
            return;
        }
        let kinds = Self::kinds(session);
        let inverse = match self.draft.write().as_mut() {
            Some(draft) => draft.apply(&ops, &kinds),
            None => return,
        };
        self.undo.write().push(inverse);
        self.send(session, workspace, ops);
    }

    /// Sends ops already applied here, with the inverse the caller knows better than `apply`.
    fn commit(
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
        self.send(session, workspace, ops);
    }

    pub fn undo(mut self, session: SessionStore, workspace: WorkspaceStore) {
        let Some(ops) = self.undo.write().pop() else {
            return;
        };
        let kinds = Self::kinds(session);
        if let Some(draft) = self.draft.write().as_mut() {
            draft.apply(&ops, &kinds);
        }
        self.send(session, workspace, ops);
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
        spawn(async move {
            let answer = bridge::intent_answer::<FlowEdited>(Intent::FlowEdit {
                node_id: node_id.clone(),
                ops,
            })
            .await;
            let left = self.pending.peek().saturating_sub(1);
            self.pending.set(left);
            match answer {
                Ok(Some(edited)) => workspace.tabs.write().loaded(edited.document),
                Ok(None) => {}
                Err(error) => {
                    session.fail(error);
                    // What the file holds now is the truth again.
                    load(workspace, node_id);
                }
            }
        });
    }

    fn local(self, client: Point) -> Point {
        self.canvas.peek().as_ref().map_or(client, |element| {
            let rect = element.get_bounding_client_rect();
            Point::new(client.x - rect.left(), client.y - rect.top())
        })
    }

    /// The world point at the canvas's centre, where a click in the palette puts a node.
    fn centre(self) -> Point {
        let (width, height) = *self.size.peek();
        self.viewport.peek().to_world(Point::new(width / 2.0, height / 2.0))
    }

    fn add_node(
        self,
        session: SessionStore,
        workspace: WorkspaceStore,
        type_id: &str,
        at: Point,
        config: Option<Value>,
    ) {
        let id = self.new_id();
        if id.is_empty() {
            return;
        }
        let pos = Position {
            x: snap(at.x - NODE_WIDTH / 2.0),
            y: snap(at.y),
        };
        let op = FlowEditOp::AddNode {
            id: Some(id.clone()),
            type_id: type_id.to_owned(),
            pos,
            config,
        };
        self.edit(session, workspace, vec![op]);
        let mut selected = self.selected;
        selected.set(Selection::Nodes(vec![id]));
    }
}

/// The run shown: the picked one, else this launch's newest run of the flow.
pub fn shown_run<'a>(runs: &'a Runs, replayed: &'a Option<Run>, pick: &Option<Pick>, file: &'a str) -> Option<&'a Run> {
    match pick {
        Some(Pick::History(id)) => replayed.as_ref().filter(|run| run.history == Some(*id)),
        Some(Pick::Session(run_id)) => runs.find(run_id),
        None => runs.of(file).next(),
    }
}

/// Cmd+Enter and the Run button: starts the flow in the environment the tab bar picked.
pub fn run_flow(session: SessionStore, node_id: &str) {
    if session.flow_runs.peek().live(node_id).is_some() {
        return;
    }
    let mut args = FlowRunRequest::new(node_id.to_owned());
    args.environment = session.environment.peek().clone();
    args.scenario = session.flow_scenarios.peek().get(node_id).cloned();
    let node_id = node_id.to_owned();
    spawn_forever(async move {
        match bridge::engine::<RunAcknowledgement>(EngineCall::FlowRun { args }).await {
            Ok(ack) => {
                let mut runs = session.flow_runs;
                runs.write().acknowledged(&ack.run_id, &node_id, dom::epoch_ms());
            }
            Err(error) => session.fail(error),
        }
    });
}

fn cancel_flow(session: SessionStore, node_id: &str) {
    let Some(run_id) = session.flow_runs.peek().live(node_id).map(|run| run.id.clone()) else {
        return;
    };
    spawn_forever(async move {
        if let Err(error) = bridge::engine::<Value>(EngineCall::FlowCancel { run_id }).await {
            session.fail(error);
        }
    });
}

/// The palette group's glyph, the one tinted mark a node carries.
pub fn group_glyph(group: PaletteGroup) -> (&'static str, &'static str) {
    match group {
        PaletteGroup::Requests => (icons::REQUEST, "text-method-get"),
        PaletteGroup::Logic => (icons::LOGIC, "text-method-patch"),
        PaletteGroup::Data => (icons::DATA, "text-method-put"),
        PaletteGroup::Messaging => (icons::MESSAGING, "text-method-grpc"),
        PaletteGroup::Callbacks => (icons::CALLBACK, "text-method-post"),
        PaletteGroup::Output => (icons::OUTPUT, "text-ink-dim"),
    }
}

const GROUPS: [(PaletteGroup, &str); 6] = [
    (PaletteGroup::Requests, "Requests"),
    (PaletteGroup::Logic, "Logic"),
    (PaletteGroup::Data, "Data"),
    (PaletteGroup::Messaging, "Messaging"),
    (PaletteGroup::Callbacks, "Callbacks"),
    (PaletteGroup::Output, "Output"),
];

#[component]
pub fn FlowEditor(node_id: String) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let state = use_context_provider(|| FlowState {
        node_id: Signal::new(node_id.clone()),
        draft: Signal::new(None),
        error: Signal::new(None),
        pending: Signal::new(0),
        undo: Signal::new(Vec::new()),
        salt: Signal::new(0),
        viewport: Signal::new(Viewport::default()),
        size: Signal::new((0.0, 0.0)),
        fitted: Signal::new(false),
        touched: Signal::new(false),
        canvas: Signal::new(None),
        selected: Signal::new(Selection::None),
        gesture: Signal::new(None),
        pick: Signal::new(None),
        replayed: Signal::new(None),
        scrub: Signal::new(None),
        row: Signal::new(None),
        lineage: Signal::new(None),
        tab: Signal::new(InspectorTab::Config),
        follow: Signal::new(true),
        clock: Signal::new(0.0),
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
        if *state.pending.peek() > 0 {
            return;
        }
        let mut draft = state.draft;
        let mut error = state.error;
        match serde_json::from_value::<FlowDocument>(document.data) {
            Ok(flow) => {
                error.set(flow.error.clone());
                draft.set(Some(Draft::new(flow.doc, flow.view)));
            }
            Err(cause) => error.set(Some(cause.to_string())),
        }
    });

    // A new run of this flow takes the drawer and the canvas over from what was picked.
    let live_id = node_id.clone();
    let live = use_memo(move || session.flow_runs.read().live(&live_id).map(|run| run.id.clone()));
    use_effect(move || {
        if live().is_some() {
            let (mut pick, mut scrub, mut row, mut lineage, mut follow) =
                (state.pick, state.scrub, state.row, state.lineage, state.follow);
            pick.set(None);
            scrub.set(None);
            row.set(None);
            lineage.set(None);
            follow.set(true);
        }
    });
    use_future(move || async move {
        loop {
            dom::sleep(TICK_MS).await;
            if live.peek().is_some() {
                let mut clock = state.clock;
                clock.set(dom::epoch_ms());
            }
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
        let Some((kind, field)) = kinds.iter().find_map(|kind| {
            kind.fields
                .iter()
                .find(|field| field.kind == FieldKind::RequestRef)
                .map(|field| (kind, field))
        }) else {
            return;
        };
        let at = state.viewport.peek().to_world(state.local(Point::new(drop.x, drop.y)));
        let element = json!({ "name": drop.name, "method": drop.method, "path": drop.node_id });
        let config = json!({ field.key.as_ref(): element });
        state.add_node(session, workspace, &kind.type_id, at, Some(config));
    });

    let mut palette = use_signal(|| PALETTE_WIDTH);
    let mut inspector = use_signal(|| INSPECTOR_WIDTH);
    let mut drawer = use_signal(|| DRAWER_HEIGHT);

    let draft = state.draft.read();
    let Some(current) = draft.as_ref() else {
        let tab_error = workspace.tabs.read().get(&node_id).and_then(|tab| tab.error.clone());
        return match (tab_error, state.error.read().clone()) {
            (Some(error), _) => rsx! { {notice(&error.message)} },
            (None, Some(error)) => rsx! { {notice(&error)} },
            (None, None) => rsx! { {notice("Loading the flow…")} },
        };
    };
    let name = current
        .view
        .as_ref()
        .map(|view| view.name.clone())
        .or_else(|| current.doc.get("name").and_then(Value::as_str).map(str::to_owned))
        .unwrap_or_default();
    let problems: Vec<String> = current
        .view
        .as_ref()
        .map(|view| view.problems.clone())
        .unwrap_or_default();
    let warnings = current.view.as_ref().map_or(0, |view| view.warnings.len());
    let scenarios: Vec<(String, String)> = current
        .view
        .as_ref()
        .map(|view| {
            view.scenarios
                .iter()
                .map(|scenario| (scenario.id.clone(), scenario.name.clone()))
                .collect()
        })
        .unwrap_or_default();
    let compiles = current.view.is_some() && state.error.read().is_none();
    drop(draft);
    let error = state.error.read().clone();
    let running = live().is_some();
    let scenario = session.flow_scenarios.read().get(&node_id).cloned().unwrap_or_default();
    let tag = if !compiles {
        tone_tag("does not compile", Tone::Danger)
    } else if !problems.is_empty() {
        tone_tag(&format!("{} problems", problems.len()), Tone::Danger)
    } else if warnings > 0 {
        tone_tag(&format!("{warnings} warnings"), Tone::Warn)
    } else {
        tone_tag("compiles", Tone::Ok)
    };
    let run_id = node_id.clone();
    let cancel_id = node_id.clone();
    let scenario_id = node_id.clone();

    rsx! {
        div { id: "flow-editor", class: "flex min-h-0 flex-1 flex-col",
            nav { "aria-label": "Location", class: "flex h-tab shrink-0 items-center gap-1.5 border-b border-line px-gutter text-sm",
                span { class: "text-ink-dim", "Flows" }
                span { class: "text-ink-faint", "/" }
                span { id: "flow-name", class: "min-w-0 truncate text-ink", "{name}" }
                span { id: "flow-compile", {tag} }
            }
            div { class: "flex h-bar shrink-0 items-center gap-2 border-b border-line px-gutter",
                if !scenarios.is_empty() {
                    Select {
                        id: "flow-scenario",
                        label: "Scenario",
                        value: scenario.clone(),
                        choices: std::iter::once(Choice::new("", "No scenario"))
                            .chain(scenarios.iter().map(|(id, name)| Choice::new(id.clone(), name.clone())))
                            .collect::<Vec<_>>(),
                        on_change: move |value: String| {
                            let mut scenarios = session.flow_scenarios;
                            if value.is_empty() {
                                scenarios.write().remove(&scenario_id);
                            } else {
                                scenarios.write().insert(scenario_id.clone(), value);
                            }
                        },
                    }
                }
                div { class: "flex-1" }
                if running {
                    Button {
                        variant: Variant::Neutral,
                        id: "flow-cancel".to_owned(),
                        onclick: move |_| cancel_flow(session, &cancel_id),
                        "Cancel"
                    }
                }
                Button {
                    variant: Variant::Primary,
                    id: "flow-run".to_owned(),
                    disabled: running || !compiles,
                    onclick: move |_| run_flow(session, &run_id),
                    "Run"
                }
            }
            if let Some(error) = error {
                div { class: "shrink-0 p-gutter",
                    Banner { tone: BannerTone::Danger, message: "This flow does not compile.".to_owned(), detail: Some(error) }
                }
            } else if !problems.is_empty() {
                div { class: "shrink-0 p-gutter",
                    Banner { tone: BannerTone::Danger, message: "This flow cannot run yet.".to_owned(), details: problems.clone() }
                }
            }
            GhostBanner {}
            div { class: "flex min-h-0 flex-1",
                Palette { width: palette() }
                Handle {
                    column: true,
                    label: "Resize the palette",
                    on_drag: move |delta: f64| palette.set((palette() + delta).max(MIN_SIDE)),
                }
                FlowCanvas {}
                Handle {
                    column: true,
                    label: "Resize the inspector",
                    on_drag: move |delta: f64| inspector.set((inspector() - delta).max(MIN_SIDE)),
                }
                Inspector { width: inspector() }
            }
            Handle {
                label: "Resize the run drawer",
                on_drag: move |delta: f64| drawer.set((drawer() - delta).max(MIN_DRAWER)),
            }
            RunDrawer { height: drawer() }
        }
    }
}

/// When the run shown ran another version of the flow: its nodes the file lacks are ghosts.
#[component]
fn GhostBanner() -> Element {
    let state = use_context::<FlowState>();
    let session = use_context::<SessionStore>();
    let runs = session.flow_runs.read();
    let replayed = state.replayed.read();
    let file = state.node_id.read();
    let Some(run) = shown_run(&runs, &replayed, &state.pick.read(), &file) else {
        return rsx! {};
    };
    let draft = state.draft.read();
    let Some(view) = draft.as_ref().and_then(|draft| draft.view.as_ref()) else {
        return rsx! {};
    };
    if run.graph_hash().is_none_or(|hash| hash == view.graph_hash) {
        return rsx! {};
    }
    rsx! {
        div { class: "shrink-0 p-gutter",
            Banner {
                tone: BannerTone::Warn,
                message: "This run ran an earlier version of the flow.".to_owned(),
                detail: Some("Nodes it ran that the file no longer has are drawn dashed.".to_owned()),
            }
        }
    }
}

#[component]
fn Palette(width: f64) -> Element {
    let state = use_context::<FlowState>();
    let session = use_context::<SessionStore>();
    let workspace = use_context::<WorkspaceStore>();
    let kinds = session.flow_kinds.read().clone().unwrap_or_default();
    let mut carried = use_signal(|| None::<Carried>);
    let pill = carried.read().clone().filter(|carried| carried.active);
    rsx! {
        aside {
            id: "flow-palette",
            "aria-label": "Nodes",
            class: "flex min-h-0 shrink-0 flex-col overflow-y-auto bg-panel pb-2",
            style: "width: {width}px",
            for (group, label) in GROUPS {
                if kinds.iter().any(|kind| kind.group == group) {
                    p { key: "{label}", class: "px-2 pt-3 pb-1 text-xs text-ink-dim", "{label}" }
                    for kind in kinds.iter().filter(|kind| kind.group == group).cloned() {
                        button {
                            key: "{kind.type_id}",
                            r#type: "button",
                            class: PALETTE_ROW,
                            "data-kind": "{kind.type_id}",
                            title: "{kind.type_id}",
                            onkeydown: {
                                let type_id = kind.type_id.to_string();
                                move |event: KeyboardEvent| {
                                    if matches!(event.key(), Key::Enter) || event.key() == Key::Character(" ".to_owned()) {
                                        event.prevent_default();
                                        state.add_node(session, workspace, &type_id, state.centre(), None);
                                    }
                                }
                            },
                            onpointerdown: {
                                let type_id = kind.type_id.to_string();
                                let title = kind.title.to_string();
                                move |event: PointerEvent| {
                                    if event.trigger_button() != Some(dioxus::html::input_data::MouseButton::Primary) {
                                        return;
                                    }
                                    dom::capture_pointer(&event);
                                    let point = event.client_coordinates();
                                    carried.set(Some(Carried {
                                        type_id: type_id.clone(),
                                        title: title.clone(),
                                        start: (point.x, point.y),
                                        at: (point.x, point.y),
                                        active: false,
                                    }));
                                }
                            },
                            onpointermove: move |event: PointerEvent| {
                                let point = event.client_coordinates();
                                if let Some(state) = carried.write().as_mut() {
                                    state.at = (point.x, point.y);
                                    if (point.x - state.start.0).hypot(point.y - state.start.1) >= DRAG_THRESHOLD_PX {
                                        state.active = true;
                                    }
                                }
                            },
                            onpointerup: move |_| {
                                let Some(taken) = carried.take() else {
                                    return;
                                };
                                let (x, y) = taken.at;
                                if !taken.active {
                                    state.add_node(session, workspace, &taken.type_id, state.centre(), None);
                                } else if dom::covers(CANVAS_SELECTOR, x, y) {
                                    let at = state.viewport.peek().to_world(state.local(Point::new(x, y)));
                                    state.add_node(session, workspace, &taken.type_id, at, None);
                                }
                            },
                            onpointercancel: move |_| carried.set(None),
                            {
                                let (path, tint) = group_glyph(kind.group);
                                glyph(path, ICON_SIZE, &format!("shrink-0 {tint}"))
                            }
                            span { class: "min-w-0 truncate", "{kind.title}" }
                        }
                    }
                }
            }
        }
        if let Some(pill) = pill {
            div {
                class: DRAG_PILL,
                style: "left: {pill.at.0 + 12.0}px; top: {pill.at.1 + 8.0}px",
                "{pill.title}"
            }
        }
    }
}

#[component]
fn FlowCanvas() -> Element {
    let mut state = use_context::<FlowState>();
    let session = use_context::<SessionStore>();
    let workspace = use_context::<WorkspaceStore>();
    let appearance = use_context::<AppearanceStore>();
    let row = appearance.preferences.read().density.tokens().row;
    let scene = use_memo(move || {
        let row = appearance.preferences.read().density.tokens().row;
        let draft = state.draft.read();
        let kinds = session.flow_kinds.read().clone().unwrap_or_default();
        match draft.as_ref() {
            Some(Draft {
                doc, view: Some(view), ..
            }) => Scene::of(doc, view, &kinds, row),
            _ => Scene::default(),
        }
    });

    // The canvas fits the flow once it has nodes, and again on every resize until it is panned
    // or zoomed by hand. Edits after the first fit never move the view.
    use_effect(move || {
        let (width, height) = (state.size)();
        if *state.touched.peek() || width <= 0.0 {
            return;
        }
        let bounds = if *state.fitted.peek() {
            scene.peek().bounds()
        } else {
            scene.read().bounds()
        };
        let Some(bounds) = bounds else {
            return;
        };
        state.viewport.set(Viewport::fit(bounds, width, height));
        state.fitted.set(true);
        dom::record("flow-fitted", 1.0);
    });

    let viewport = (state.viewport)();
    let gesture = state.gesture.read().clone();
    let empty = scene.read().nodes.is_empty();
    let zoom = (viewport.zoom * 100.0).round();
    let preview = match &gesture {
        Some(Gesture::Connect { from, to, .. }) => {
            let screen = |p: &Point| Point::new(p.x * viewport.zoom + viewport.x, p.y * viewport.zoom + viewport.y);
            Some(path(&route(
                screen(from),
                screen(to),
                screen(from).y.max(screen(to).y),
                &[],
                0.0,
            )))
        }
        _ => None,
    };
    let band = match &gesture {
        Some(Gesture::Band { a, b }) => {
            let (x, y) = (
                a.x.min(b.x) * viewport.zoom + viewport.x,
                a.y.min(b.y) * viewport.zoom + viewport.y,
            );
            let (w, h) = ((a.x - b.x).abs() * viewport.zoom, (a.y - b.y).abs() * viewport.zoom);
            Some(format!("left: {x}px; top: {y}px; width: {w}px; height: {h}px"))
        }
        _ => None,
    };

    let key_workspace = workspace;
    rsx! {
        div {
            id: "flow-canvas",
            role: "application",
            "aria-label": "Flow canvas",
            "aria-roledescription": "canvas",
            tabindex: "0",
            class: "relative min-h-0 min-w-0 flex-1 touch-none overflow-hidden bg-canvas outline-none select-none",
            "data-zoom": "{viewport.zoom}",
            onmounted: move |event| state.canvas.set(dom::element_of(&event.data())),
            onresize: move |event| {
                if let Ok(size) = event.data().get_content_box_size() {
                    state.size.set((size.width, size.height));
                }
            },
            onwheel: move |event: WheelEvent| {
                event.prevent_default();
                let delta = event.delta().strip_units();
                let modifiers = event.modifiers();
                let current = *state.viewport.peek();
                if modifiers.ctrl() || modifiers.meta() {
                    let at = event.client_coordinates();
                    let at = state.local(Point::new(at.x, at.y));
                    state.viewport.set(current.zoomed_at(at, (-delta.y * WHEEL_ZOOM).exp()));
                    state.touched.set(true);
                } else {
                    state.viewport.set(current.panned(-delta.x, -delta.y));
                    state.touched.set(true);
                }
            },
            onpointerdown: move |event: PointerEvent| {
                let mut carried = session.flow_carried;
                carried.set(None);
                if event.trigger_button() != Some(dioxus::html::input_data::MouseButton::Primary) {
                    return;
                }
                let client = event.client_coordinates();
                let screen = state.local(Point::new(client.x, client.y));
                let viewport = *state.viewport.peek();
                let world = viewport.to_world(screen);
                let shift = event.modifiers().shift();
                let hit = scene.peek().hit(world, viewport.zoom);
                dom::capture_pointer(&event);
                let gesture = match hit {
                    Some(Hit::Output(node, port)) => Gesture::Connect { node, port, from: world, to: world },
                    Some(Hit::Node(node) | Hit::Input(node, _)) => {
                        let mut selected = state.selected.peek().clone();
                        if shift {
                            selected = match selected {
                                Selection::Nodes(mut nodes) => {
                                    if let Some(at) = nodes.iter().position(|id| *id == node) {
                                        nodes.remove(at);
                                    } else {
                                        nodes.push(node.clone());
                                    }
                                    Selection::Nodes(nodes)
                                }
                                _ => Selection::Nodes(vec![node.clone()]),
                            };
                        } else if !selected.has(&node) {
                            selected = Selection::Nodes(vec![node.clone()]);
                        }
                        let origins = match &selected {
                            Selection::Nodes(nodes) => {
                                let draft = state.draft.peek();
                                nodes
                                    .iter()
                                    .filter_map(|id| {
                                        let doc = &draft.as_ref()?.doc;
                                        Some((id.clone(), node_position(doc, id)?))
                                    })
                                    .collect()
                            }
                            _ => Vec::new(),
                        };
                        if *state.selected.peek() != selected {
                            state.selected.set(selected);
                        }
                        Gesture::Move { from: world, origins, moved: false }
                    }
                    // Ports and nodes win over a line drawn under them: a line takes only a
                    // press nothing else claims.
                    None if let Some(edge) = dom::target_attribute(&event, "data-edge-hit") => {
                        state.selected.set(Selection::Edge(edge));
                        state.lineage.set(None);
                        dom::focus(CANVAS_SELECTOR);
                        return;
                    }
                    None if shift => Gesture::Band { a: world, b: world },
                    None => {
                        if *state.selected.peek() != Selection::None {
                            state.selected.set(Selection::None);
                        }
                        state.lineage.set(None);
                        Gesture::Pan { from: screen, origin: viewport }
                    }
                };
                state.gesture.set(Some(gesture));
            },
            onpointermove: move |event: PointerEvent| {
                let Some(gesture) = state.gesture.peek().clone() else {
                    return;
                };
                let client = event.client_coordinates();
                let screen = state.local(Point::new(client.x, client.y));
                let world = state.viewport.peek().to_world(screen);
                match gesture {
                    Gesture::Pan { from, origin } => {
                        state.viewport.set(origin.panned(screen.x - from.x, screen.y - from.y));
                        state.touched.set(true);
                    }
                    Gesture::Move { from, origins, moved } => {
                        let (dx, dy) = (world.x - from.x, world.y - from.y);
                        let zoom = state.viewport.peek().zoom;
                        if !moved && dx.hypot(dy) * zoom < DRAG_THRESHOLD_PX {
                            return;
                        }
                        let ops: Vec<FlowEditOp> = origins
                            .iter()
                            .map(|(node, origin)| FlowEditOp::MoveNode {
                                node: node.clone(),
                                pos: Position { x: snap(origin.x + dx), y: snap(origin.y + dy) },
                            })
                            .collect();
                        let kinds = FlowState::kinds(session);
                        if let Some(draft) = state.draft.write().as_mut() {
                            draft.apply(&ops, &kinds);
                        }
                        state.gesture.set(Some(Gesture::Move { from, origins, moved: true }));
                    }
                    Gesture::Connect { node, port, from, .. } => {
                        state.gesture.set(Some(Gesture::Connect { node, port, from, to: world }));
                    }
                    Gesture::Band { a, .. } => state.gesture.set(Some(Gesture::Band { a, b: world })),
                }
            },
            onpointerup: move |event: PointerEvent| {
                let Some(gesture) = state.gesture.take() else {
                    // A press that began elsewhere: a request carried out of the sidebar.
                    let mut carried = session.flow_carried;
                    if let Some(request) = carried.take() {
                        let client = event.client_coordinates();
                        let mut flow_drop = session.flow_drop;
                        flow_drop.set(Some(FlowDrop { x: client.x, y: client.y, ..request }));
                    }
                    return;
                };
                match gesture {
                    Gesture::Move { origins, moved: true, .. } => {
                        let draft = state.draft.peek();
                        let Some(doc) = draft.as_ref().map(|draft| &draft.doc) else {
                            return;
                        };
                        let ops = origins
                            .iter()
                            .filter_map(|(node, _)| Some(FlowEditOp::MoveNode { node: node.clone(), pos: node_position(doc, node)? }))
                            .collect();
                        let inverse = origins
                            .iter()
                            .map(|(node, pos)| FlowEditOp::MoveNode { node: node.clone(), pos: *pos })
                            .collect();
                        drop(draft);
                        state.commit(session, workspace, ops, inverse);
                    }
                    Gesture::Connect { node, port, to, .. } => {
                        let hit = scene.peek().hit(to, state.viewport.peek().zoom);
                        if let Some(Hit::Input(target, target_port)) = hit
                            && target != node
                        {
                            let id = state.new_id();
                            state.edit(session, workspace, vec![FlowEditOp::Connect {
                                id: Some(id),
                                source: node,
                                source_port: port,
                                target,
                                target_port,
                            }]);
                        }
                    }
                    Gesture::Band { a, b } => {
                        let nodes = scene.peek().within(a, b);
                        state.selected.set(if nodes.is_empty() { Selection::None } else { Selection::Nodes(nodes) });
                    }
                    _ => {}
                }
            },
            onpointercancel: move |_| state.gesture.set(None),
            onkeydown: move |event: KeyboardEvent| canvas_key(state, session, key_workspace, &event),
            div {
                class: "absolute top-0 left-0 origin-top-left",
                style: "transform: translate({viewport.x}px, {viewport.y}px) scale({viewport.zoom})",
                SceneLayer { scene, row }
            }
            if let Some(d) = preview {
                svg { class: "pointer-events-none absolute inset-0 size-full overflow-visible",
                    path { d, fill: "none", class: "stroke-accent", stroke_width: "1" }
                }
            }
            if let Some(style) = band {
                div { class: "pointer-events-none absolute rounded-xs border border-accent", style }
            }
            if empty {
                div { class: "pointer-events-none absolute inset-0 flex items-center justify-center",
                    p { class: "text-xs text-ink-faint", "Drag a node from the palette, or a request from the sidebar." }
                }
            }
            div { class: OVERLAY,
                button {
                    r#type: "button",
                    class: OVERLAY_BUTTON,
                    "aria-label": "Zoom out",
                    title: "Zoom out",
                    onpointerdown: move |event| event.stop_propagation(),
                    onclick: move |_| {
                        let (width, height) = *state.size.peek();
                        let current = *state.viewport.peek();
                        state.viewport.set(current.zoomed_at(Point::new(width / 2.0, height / 2.0), 1.0 / ZOOM_STEP));
                        state.touched.set(true);
                    },
                    {glyph(icons::ZOOM_OUT, ICON_SIZE, "")}
                }
                span { id: "flow-zoom", class: "w-10 text-center font-mono text-2xs text-ink-dim tabular-nums", "{zoom}%" }
                button {
                    r#type: "button",
                    class: OVERLAY_BUTTON,
                    "aria-label": "Zoom in",
                    title: "Zoom in",
                    onpointerdown: move |event| event.stop_propagation(),
                    onclick: move |_| {
                        let (width, height) = *state.size.peek();
                        let current = *state.viewport.peek();
                        state.viewport.set(current.zoomed_at(Point::new(width / 2.0, height / 2.0), ZOOM_STEP));
                        state.touched.set(true);
                    },
                    {glyph(icons::ZOOM_IN, ICON_SIZE, "")}
                }
                button {
                    id: "flow-fit",
                    r#type: "button",
                    class: OVERLAY_BUTTON,
                    "aria-label": "Fit the flow",
                    title: "Fit the flow",
                    onpointerdown: move |event| event.stop_propagation(),
                    onclick: move |_| {
                        let (width, height) = *state.size.peek();
                        if let Some(bounds) = scene.peek().bounds() {
                            state.viewport.set(Viewport::fit(bounds, width, height));
                        }
                        state.touched.set(false);
                    },
                    {glyph(icons::FIT, ICON_SIZE, "")}
                }
            }
        }
    }
}

fn canvas_key(mut state: FlowState, session: SessionStore, workspace: WorkspaceStore, event: &KeyboardEvent) {
    let modifiers = event.modifiers();
    let command = modifiers.meta() || modifiers.ctrl();
    let key = event.key();
    if command && key == Key::Character("z".to_owned()) {
        event.prevent_default();
        state.undo(session, workspace);
        return;
    }
    let selected = state.selected.peek().clone();
    let nudge = match key {
        Key::ArrowLeft => Some((-GRID, 0.0)),
        Key::ArrowRight => Some((GRID, 0.0)),
        Key::ArrowUp => Some((0.0, -GRID)),
        Key::ArrowDown => Some((0.0, GRID)),
        _ => None,
    };
    match (key, &selected) {
        (Key::Delete | Key::Backspace, Selection::Nodes(nodes)) => {
            event.prevent_default();
            let ops = nodes
                .iter()
                .map(|node| FlowEditOp::DeleteNode { node: node.clone() })
                .collect();
            state.selected.set(Selection::None);
            state.edit(session, workspace, ops);
        }
        (Key::Delete | Key::Backspace, Selection::Edge(edge)) => {
            event.prevent_default();
            let op = FlowEditOp::Disconnect {
                connection: edge.clone(),
            };
            state.selected.set(Selection::None);
            state.edit(session, workspace, vec![op]);
        }
        (Key::Escape, _) => {
            let file = state.node_id.peek().clone();
            if session.flow_runs.peek().live(&file).is_some() {
                cancel_flow(session, &file);
            } else {
                state.selected.set(Selection::None);
                state.lineage.set(None);
            }
        }
        (Key::Enter, Selection::Nodes(nodes)) if nodes.len() == 1 => {
            event.prevent_default();
            dom::focus("#flow-inspector");
        }
        (_, Selection::Nodes(nodes)) if nudge.is_some() => {
            event.prevent_default();
            let (dx, dy) = nudge.unwrap_or_default();
            let draft = state.draft.peek();
            let Some(doc) = draft.as_ref().map(|draft| &draft.doc) else {
                return;
            };
            let ops = nodes
                .iter()
                .filter_map(|node| {
                    let pos = node_position(doc, node)?;
                    Some(FlowEditOp::MoveNode {
                        node: node.clone(),
                        pos: Position {
                            x: pos.x + dx,
                            y: pos.y + dy,
                        },
                    })
                })
                .collect();
            drop(draft);
            state.edit(session, workspace, ops);
        }
        _ => {}
    }
}

/// The world layer's contents: edges under nodes. It reads no viewport, so a pan repaints only
/// the transform above it.
#[component]
fn SceneLayer(scene: Memo<Scene>, row: f64) -> Element {
    let state = use_context::<FlowState>();
    let session = use_context::<SessionStore>();
    let kinds = session.flow_kinds.read().clone().unwrap_or_default();
    let look = use_memo(move || {
        let runs = session.flow_runs.read();
        let replayed = state.replayed.read();
        let file = state.node_id.read();
        let run = shown_run(&runs, &replayed, &state.pick.read(), &file)?;
        let look = match *state.scrub.read() {
            Some(seq) => run.at(seq).look(),
            None => run.fold.look(),
        };
        Some((look, run.live, run.started))
    });
    let scene = scene.read();
    let draft = state.draft.read();
    let Some(Draft {
        doc, view: Some(view), ..
    }) = draft.as_ref()
    else {
        return rsx! {};
    };
    let selected = state.selected.read().clone();
    let lineage = state.lineage.read();
    let look = look.read();
    let clock = (state.clock)();
    let (look, live, started) = match look.as_ref() {
        Some((look, live, started)) => (Some(look), *live, *started),
        None => (None, false, 0.0),
    };
    let now = if live {
        (clock - started).max(look.map_or(0.0, |look| look.t_ms))
    } else {
        look.map_or(0.0, |look| look.t_ms)
    };
    let order = scene.reading_order(row);

    // The edge layer is as large as what it draws, so a click on a line lands on it.
    let bounds = scene.bounds().unwrap_or_default();
    let (left, top) = (bounds.x - EDGE_PAD, bounds.y - EDGE_PAD);
    let (width, height) = (bounds.width + EDGE_PAD * 2.0, bounds.height + EDGE_PAD * 2.0);

    let present: HashSet<&str> = view.nodes.iter().map(|node| node.id.as_str()).collect();
    let ghosts: Vec<String> = {
        let runs = session.flow_runs.read();
        let replayed = state.replayed.read();
        let file = state.node_id.read();
        shown_run(&runs, &replayed, &state.pick.read(), &file)
            .filter(|run| run.graph_hash().is_some_and(|hash| hash != view.graph_hash))
            .map(|run| run.ghosts(&present))
            .unwrap_or_default()
    };

    rsx! {
        svg {
            class: "pointer-events-none absolute overflow-visible",
            style: "left: {left}px; top: {top}px",
            width: "{width}",
            height: "{height}",
            view_box: "{left} {top} {width} {height}",
            for edge in scene.edges.iter() {
                {
                    let d = path(&edge.points);
                    let lit = lineage.as_ref().is_some_and(|lineage| lineage.lights(&edge.source, &edge.source_port, &edge.target));
                    let chosen = selected == Selection::Edge(edge.id.clone());
                    let carried_last = look
                        .and_then(|look| look.last_emit.as_ref())
                        .is_some_and(|(node, port)| *node == edge.source && *port == edge.source_port);
                    let stroke = if chosen || lit {
                        "stroke-accent"
                    } else if lineage.is_some() {
                        "stroke-line"
                    } else if carried_last {
                        "stroke-ink-dim"
                    } else {
                        "stroke-line-strong"
                    };
                    rsx! {
                        g { key: "{edge.id}",
                            path {
                                d: "{d}",
                                fill: "none",
                                class: "{stroke}",
                                stroke_width: "1",
                                vector_effect: "non-scaling-stroke",
                                "data-edge": "{edge.id}",
                            }
                            path {
                                d: "{d}",
                                fill: "none",
                                stroke: "transparent",
                                stroke_width: "{PORT_DOT}",
                                pointer_events: "stroke",
                                "data-edge-hit": "{edge.id}",
                            }
                        }
                    }
                }
            }
        }
        for edge in scene.edges.iter() {
            if let Some(count) = look.and_then(|look| look.carried.get(&(edge.source.clone(), edge.source_port.clone()))).filter(|count| **count > 1) {
                {
                    let at = crate::model::flow::geometry::midpoint(&edge.points);
                    rsx! {
                        span {
                            key: "count-{edge.id}",
                            class: "pointer-events-none absolute -translate-x-1/2 -translate-y-1/2 bg-canvas px-0.5 font-mono text-2xs text-ink-faint tabular-nums",
                            style: "left: {at.x}px; top: {at.y}px",
                            "{count}"
                        }
                    }
                }
            }
        }
        for id in order {
            {
                let Some(shape) = scene.node(&id) else {
                    return rsx! {};
                };
                let Some(node) = view.nodes.iter().find(|node| node.id == id) else {
                    return rsx! {};
                };
                let kind = kinds.iter().find(|kind| kind.type_id == node.type_id);
                let config = doc.pointer(&format!("/flow/nodes/{id}/config")).cloned().unwrap_or(Value::Null);
                let request = kind.and_then(|kind| request_summary(kind, &config));
                let node_look = look.and_then(|look| look.nodes.get(&id));
                let dim = lineage.as_ref().is_some_and(|lineage| !lineage.nodes.contains(&id))
                    || (look.is_some() && node_look.is_none());
                let is_selected = selected.has(&id);
                let failed = node_look.and_then(|look| look.summary.as_ref()).is_some_and(|summary| summary.failed);
                let edge_class = if is_selected {
                    "border-accent"
                } else if !node.known {
                    "border-dashed border-line-strong"
                } else {
                    "border-line"
                };
                let rect = shape.rect;
                let rows = node.inputs.len().max(node.outputs.len());
                let state_name = match node_look.map(|look| &look.phase) {
                    _ if failed => "failed",
                    Some(Phase::Running { .. }) => "running",
                    Some(Phase::Waiting { .. }) => "waiting",
                    Some(Phase::Done { .. }) => "done",
                    _ => "idle",
                };
                let status = match node_look {
                    Some(NodeLook { phase: Phase::Running { .. }, .. }) => rsx! { span { class: "shrink-0 text-xs text-ink-dim", "running" } },
                    Some(NodeLook { phase: Phase::Waiting { since, .. }, .. }) => {
                        let text = waited(*since, now);
                        rsx! { span { class: "shrink-0 font-mono text-2xs text-ink-faint", "{text}" } }
                    }
                    Some(NodeLook { summary: Some(summary), .. }) => match (&summary.status, summary.failed) {
                        (_, true) => tone_tag(&summary.text, Tone::Danger),
                        (Some(status), false) => rsx! {
                            span { class: "flex shrink-0 items-center gap-1",
                                {status_tag(status)}
                            }
                        },
                        (None, false) => rsx! { span { class: "shrink-0 font-mono text-2xs text-ink-dim", "{summary.text}" } },
                    },
                    _ => rsx! {},
                };
                let took = node_look
                    .and_then(|look| look.summary.as_ref())
                    .filter(|summary| summary.status.is_some() && !summary.failed)
                    .and_then(|summary| summary.text.split_once(" · ").map(|(_, took)| took.to_owned()));
                let (glyph_path, tint) = kind.map_or((icons::REQUEST, "text-ink-faint"), |kind| group_glyph(kind.group));
                let title = if node.known { node.title.clone() } else { node.type_id.clone() };
                let mut select = state.selected;
                let focus_id = id.clone();
                rsx! {
                    div {
                        key: "{id}",
                        class: if dim { format!("{NODE} opacity-40") } else { NODE.to_owned() },
                        style: "left: {rect.x}px; top: {rect.y}px; width: {rect.width}px; height: {rect.height}px",
                        tabindex: "0",
                        role: "group",
                        "aria-label": "{title}",
                        "data-node": "{id}",
                        "data-state": state_name,
                        "data-selected": "{is_selected}",
                        onfocus: move |_| {
                            if !select.peek().has(&focus_id) {
                                select.set(Selection::Nodes(vec![focus_id.clone()]));
                            }
                        },
                        div { class: "flex h-row shrink-0 items-center gap-1.5 px-2",
                            {glyph(glyph_path, ICON_SIZE, &format!("shrink-0 {tint}"))}
                            if node.known {
                                span { class: "min-w-0 flex-1 truncate text-sm text-ink", "{title}" }
                            } else {
                                span { class: "min-w-0 flex-1 truncate font-mono text-xs text-ink-dim", "{title}" }
                            }
                            {status}
                            if let Some(took) = took {
                                span { class: "shrink-0 font-mono text-2xs text-ink-faint tabular-nums", "{took}" }
                            }
                        }
                        if shape.summary {
                            div { class: "flex h-row shrink-0 items-center gap-1.5 px-2 font-mono text-2xs",
                                if let Some((method, _, path)) = request.clone() {
                                    span { class: "shrink-0 uppercase {method_class(method.as_deref())}", "{method.clone().unwrap_or_default()}" }
                                    span { class: "min-w-0 truncate text-ink-faint", title: "{path}", "{path}" }
                                }
                            }
                        }
                        for index in 0..rows {
                            div { key: "{index}", class: PORT_ROW,
                                span { class: "min-w-0 truncate", {node.inputs.get(index).map(|port| port.label.clone()).unwrap_or_default()} }
                                span { class: "min-w-0 truncate text-right", {node.outputs.get(index).map(|port| port.label.clone()).unwrap_or_default()} }
                            }
                        }
                        for (index, port) in node.inputs.iter().enumerate() {
                            {
                                let (_, at) = &shape.inputs[index];
                                let top = at.y - rect.y - PORT_DOT / 2.0;
                                let fill = if port.role == PortRole::Trigger { "border border-glyph bg-panel" } else { "bg-glyph" };
                                rsx! {
                                    span {
                                        key: "in-{port.id}",
                                        class: "{DOT} {fill}",
                                        style: "left: -4px; top: {top}px",
                                        "data-port": "{port.id}",
                                        "data-side": "input",
                                    }
                                }
                            }
                        }
                        for (index, port) in node.outputs.iter().enumerate() {
                            {
                                let (_, at) = &shape.outputs[index];
                                let top = at.y - rect.y - PORT_DOT / 2.0;
                                let fill = if port.role == PortRole::Trigger { "border border-glyph bg-panel" } else { "bg-glyph" };
                                rsx! {
                                    span {
                                        key: "out-{port.id}",
                                        class: "{DOT} {fill}",
                                        style: "right: -4px; top: {top}px",
                                        "data-port": "{port.id}",
                                        "data-side": "output",
                                    }
                                }
                            }
                        }
                        span { class: "{NODE_EDGE} {edge_class}" }
                    }
                }
            }
        }
        for (index, ghost) in ghosts.iter().enumerate() {
            {
                let x = bounds.right() + GHOST_GAP;
                let y = bounds.y + index as f64 * (row + GHOST_GAP / 2.0);
                rsx! {
                    div {
                        key: "ghost-{ghost}",
                        class: "pointer-events-none absolute flex h-row items-center rounded-md border border-dashed border-line-strong px-2 font-mono text-xs text-ink-faint",
                        style: "left: {x}px; top: {y}px; width: {NODE_WIDTH}px",
                        "data-ghost": "{ghost}",
                        "{ghost}"
                    }
                }
            }
        }
    }
}
