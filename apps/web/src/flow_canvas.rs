//! The flow canvas: one transformed layer of absolutely placed node cards over one SVG of edges,
//! on a dot grid, and the minimap at its bottom left. Every card's parts sit where
//! `geometry::Layout` puts them, so the handles the edges end on line up without a measurement.

use std::collections::{HashMap, HashSet};

use dioxus::prelude::*;
use protocol::flow::{
    FieldKind, FlowEditOp, FlowView, KindDescriptor, PortRole, PortSide, PortSource, Position, duration,
};
use serde_json::Value;

use crate::dom;
use crate::flow_editor::{
    CANVAS_SELECTOR, FlowState, InspectorTab, Panel, Selection, cancel_flow, group_glyph, shown_run,
};
use crate::icons::{self, ICON_SIZE, MARK_SIZE, glyph};
use crate::menu::{ContextMenu, Entry};
use crate::method::{Verb, method_class, verb};
use crate::model::flow::edit::{Draft, node_position};
use crate::model::flow::geometry::{
    GRID, HANDLE, HANDLE_HIT, NODE_WIDTH, NodeShape, Point, Rect, midpoint, path, route, snap,
};
use crate::model::flow::run::{Lineage, Look, NodeLook, Phase};
use crate::model::flow::view::{EdgeShape, Hit, Scene, Sections, Viewport};
use crate::model::response::{status_tone, tone_class};
use crate::model::tree::Tree;
use crate::popover::{Align, Anchor};
use crate::session::{FlowDrop, SessionStore, open_node};
use crate::shell::AppearanceStore;
use crate::workspace::WorkspaceStore;

/// Pointer travel before a press on a node becomes a move.
const DRAG_THRESHOLD_PX: f64 = 4.0;
/// One click of the zoom buttons.
pub const ZOOM_STEP: f64 = 1.25;
/// How far one wheel unit zooms, as an exponent.
const WHEEL_ZOOM: f64 = 0.01;
/// The room the edge layer keeps round the nodes, so a route that leaves them stays drawn.
const EDGE_PAD: f64 = 64.0;
/// A wire's width on screen, at every zoom.
const WIRE_WIDTH: f64 = 1.5;
/// A trigger's diamond is a pixel smaller than a data port's circle, so both read the same size.
const TRIGGER_HANDLE: f64 = HANDLE - 1.0;
const HANDLE_BORDER: f64 = 1.5;
/// How wide a line is to the pointer.
const EDGE_HIT: f64 = 8.0;
/// The gap between the flow and the ghosts of nodes an older run had.
const GHOST_GAP: f64 = 48.0;
/// The dot grid's pitch at zoom 1.
const DOT_PITCH: f64 = 16.0;
const MINIMAP_WIDTH: f64 = 180.0;
const MINIMAP_HEIGHT: f64 = 120.0;
/// The room the minimap keeps round what it shows.
const MINIMAP_PAD: f64 = 8.0;
/// Below this canvas width the minimap would sit under the toolbar, so it hides.
const MINIMAP_ROOM: f64 = 760.0;
/// Nor does it show while the run drawer leaves the canvas less than this much height: it
/// would cover the cards the run is about.
const MINIMAP_ROOM_Y: f64 = 560.0;
/// The floating surfaces' inset from the canvas's edges.
pub const INSET: f64 = 16.0;
/// The strip a floating bar takes at a canvas edge, its inset included.
const FLOAT_ROOM: f64 = 56.0;
const NONE_VALUE: &str = "—";
const GLYPH_TINT: &str = "text-glyph";
const NO_REQUEST: &str = "Pick a request";

/// A card is opaque and casts its own shadow: the one surface inside a pane that floats. Nothing
/// in it is boxed or banded; spacing parts its areas, a hairline its inputs from its outputs.
const NODE: &str = "absolute rounded-node bg-node shadow-node outline-none";
/// Selected or being dragged: lifted higher, and above its neighbours.
const NODE_LIFTED: &str = "absolute z-drag rounded-node bg-node shadow-node-lift outline-none";
/// Dragged: the lifted card rides two pixels up while it moves.
const NODE_DRAGGED: &str = "absolute z-drag -translate-y-0.5 rounded-node bg-node shadow-node-lift outline-none";
/// The border is drawn over the card, so a part's offset is the same with or without it.
const NODE_EDGE: &str = "pointer-events-none absolute inset-0 rounded-node border";
/// The header band: its own neutral tone over the body, square at the bottom where a `line`
/// hairline parts it from the body, the card's radius at the top so the card's border wraps both.
const HEADER: &str =
    "absolute inset-x-0 top-0 flex items-center gap-2 rounded-t-node border-b border-line bg-node-head px-3";
/// Only while editing: a run on the card makes the header a reading surface, not a handle.
const HEADER_EDITING: &str = "hover:bg-hover";
const SUMMARY: &str = "absolute inset-x-0 flex items-baseline gap-1.5 px-3 text-left text-xs";
const ERROR_LINE: &str = "pointer-events-none absolute inset-x-0 truncate px-3 text-xs text-danger";
const PORT_ROW: &str = "pointer-events-none absolute inset-x-0 flex items-center gap-3 px-3.5 text-xs text-ink-dim";
const PORT_LABEL: &str = "max-w-1/2 shrink-0 truncate";
const PORT_VALUE: &str = "min-w-0 truncate font-mono text-2xs text-ink-faint";
const SEPARATOR: &str = "pointer-events-none absolute inset-x-3.5 h-px bg-line";
/// A handle's hit square: invisible, centred on the card's edge, the visible mark in its middle.
const HANDLE_BOX: &str = "absolute flex items-center justify-center";
const FLOATING: &str = "absolute z-chrome rounded-md border border-line bg-panel shadow-float";
const MINI_BUTTON: &str =
    "flex size-control items-center justify-center rounded-sm text-glyph hover:bg-hover hover:text-ink";
/// The bar that floats over the selected card: the menus' surface.
const NODE_BAR: &str = "absolute z-menu flex items-center gap-0.5 rounded-popover border border-line-strong bg-panel p-0.5 whitespace-nowrap shadow-float";
const NODE_BAR_BUTTON: &str = "flex h-control shrink-0 items-center gap-1.5 rounded-sm px-2 text-xs text-ink hover:bg-hover disabled:text-ink-faint disabled:hover:bg-transparent";
const NODE_BAR_SPLIT: &str = "mx-0.5 h-4 w-px bg-line";
/// How high the bar is, and its gap above the card.
const NODE_BAR_HEIGHT: f64 = 34.0;
const NODE_BAR_GAP: f64 = 8.0;
const RUN_FROM_HERE: &str = "The engine starts a flow at its start node; starting from one node is not built yet.";
/// Where a duplicated node lands, from the original.
const DUPLICATE_OFFSET: f64 = 32.0;

/// The scene every pane of a flow tab draws from, provided by the tab.
#[derive(Clone, Copy)]
pub struct SceneMemo(pub Memo<Scene>);

/// The run on show at the point shown (its end, or where the timeline was scrubbed to), with
/// whether it is live and when it started.
#[derive(Clone, Copy)]
pub struct LookMemo(pub Memo<Option<(Look, bool, f64)>>);

/// Lays the tab's flow out once per change of the draft, the kinds, the density or the nodes the
/// run on show failed (their cards carry an error line).
pub fn provide_scene(state: FlowState, session: SessionStore) -> Memo<Scene> {
    let appearance = use_context::<AppearanceStore>();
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
    let failed = use_memo(move || -> HashSet<String> {
        look.read()
            .as_ref()
            .map(|(look, ..)| {
                look.nodes
                    .iter()
                    .filter(|(_, node)| node.summary.as_ref().is_some_and(|summary| summary.failed))
                    .map(|(id, _)| id.clone())
                    .collect()
            })
            .unwrap_or_default()
    });
    let scene = use_memo(move || {
        let row = appearance.preferences.read().density.tokens().row;
        let draft = state.draft.read();
        let kinds = session.flow_kinds.read().clone().unwrap_or_default();
        let failed = failed.read();
        match draft.as_ref() {
            Some(Draft {
                doc, view: Some(view), ..
            }) => Scene::of(doc, view, &kinds, row, &failed),
            _ => Scene::default(),
        }
    });
    use_context_provider(|| SceneMemo(scene));
    use_context_provider(|| LookMemo(look));
    scene
}

/// The colour of a node's glyph: the data's own. A request's method colour (gRPC's for a gRPC
/// request), `glyph` for every other kind.
pub fn node_tint(kind: Option<&KindDescriptor>, config: &Value, tree: &Tree) -> &'static str {
    let Some(field) = kind.and_then(|kind| Sections::of(kind).request) else {
        return GLYPH_TINT;
    };
    let element = config.get(field.key.as_ref());
    let path = element.and_then(|element| element.get("path")).and_then(Value::as_str);
    if let Some(node) = path.and_then(|path| tree.get(path)) {
        return match verb(node) {
            Verb::Grpc => "text-method-grpc",
            Verb::Http { class, .. } => class,
            Verb::Unsupported => GLYPH_TINT,
        };
    }
    match element
        .and_then(|element| element.get("method"))
        .and_then(Value::as_str)
    {
        Some(method) => method_class(Some(method)),
        None => GLYPH_TINT,
    }
}

/// Shows the whole flow, and lets a resize fit it again until the user pans or zooms.
pub fn fit(mut state: FlowState, scene: Memo<Scene>) {
    if let Some(bounds) = scene.peek().bounds() {
        let (width, height) = clear_area(state);
        state.viewport.set(Viewport::fit(bounds, width, height));
    }
    state.touched.set(false);
}

/// The part of the canvas nothing floats over: the rail takes a strip at the right, the toolbar
/// one at the bottom and the run drawer what it covers.
fn clear_area(state: FlowState) -> (f64, f64) {
    let (width, height) = *state.size.peek();
    let covered = *state.covered.peek();
    ((width - FLOAT_ROOM).max(0.0), (height - covered - FLOAT_ROOM).max(0.0))
}

/// Zooms about the canvas's centre.
pub fn zoom_by(mut state: FlowState, factor: f64) {
    let (width, height) = *state.size.peek();
    let current = *state.viewport.peek();
    state
        .viewport
        .set(current.zoomed_at(Point::new(width / 2.0, height / 2.0), factor));
    state.touched.set(true);
}

/// What a press on a card's part does when it does not become a move.
#[derive(Debug, Clone, PartialEq)]
enum Click {
    Field(String),
    /// The request a card's summary names.
    Open(String),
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
        node: String,
        origins: Vec<(String, Position)>,
        moved: bool,
        click: Option<Click>,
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

#[component]
pub fn FlowCanvas() -> Element {
    let mut state = use_context::<FlowState>();
    let session = use_context::<SessionStore>();
    let workspace = use_context::<WorkspaceStore>();
    let SceneMemo(scene) = use_context::<SceneMemo>();
    let appearance = use_context::<AppearanceStore>();
    let row = appearance.preferences.read().density.tokens().row;
    let mut gesture = use_signal(|| None::<Gesture>);

    // The canvas fits the flow once it has nodes, and again on every resize or drawer change
    // until it is panned or zoomed by hand. Edits after the first fit never move the view.
    use_effect(move || {
        let (width, _) = (state.size)();
        let _ = (state.covered)();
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
        let (width, height) = clear_area(state);
        state.viewport.set(Viewport::fit(bounds, width, height));
        state.fitted.set(true);
        dom::record("flow-fitted", 1.0);
    });

    let viewport = (state.viewport)();
    let current = gesture.read().clone();
    let empty = scene.read().nodes.is_empty();
    let screen = |p: &Point| Point::new(p.x * viewport.zoom + viewport.x, p.y * viewport.zoom + viewport.y);
    let preview = match &current {
        Some(Gesture::Connect { from, to, .. }) => {
            let (a, b) = (screen(from), screen(to));
            Some(path(&route(a, b, a.y.max(b.y), &[], 0.0)))
        }
        _ => None,
    };
    let band = match &current {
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
    // The bar rides over one selected card, and steps aside while anything is being dragged.
    let toolbar = match (&*state.selected.read(), &current) {
        (Selection::Nodes(nodes), None | Some(Gesture::Move { moved: false, .. })) if nodes.len() == 1 => {
            Some(nodes[0].clone())
        }
        _ => None,
    };
    let pitch = DOT_PITCH * viewport.zoom;
    let grid = format!(
        "background-image: radial-gradient(circle, var(--color-flow-dot) 1px, transparent 1px); background-size: {pitch}px {pitch}px; background-position: {}px {}px",
        viewport.x, viewport.y
    );

    rsx! {
        div {
            id: "flow-canvas",
            role: "application",
            "aria-label": "Flow canvas",
            "aria-roledescription": "canvas",
            tabindex: "0",
            class: "absolute inset-0 touch-none overflow-hidden bg-flow-ground outline-none select-none",
            style: grid,
            "data-zoom": "{viewport.zoom}",
            "data-width": "{state.size.read().0}",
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
                } else {
                    state.viewport.set(current.panned(-delta.x, -delta.y));
                }
                state.touched.set(true);
            },
            onpointerdown: move |event: PointerEvent| {
                let mut carried = session.flow_carried;
                carried.set(None);
                state.popup.set(None);
                if event.trigger_button() != Some(dioxus::html::input_data::MouseButton::Primary) {
                    return;
                }
                let client = event.client_coordinates();
                let at = state.local(Point::new(client.x, client.y));
                let viewport = *state.viewport.peek();
                let world = viewport.to_world(at);
                let shift = event.modifiers().shift();
                let hit = scene.peek().hit(world, viewport.zoom);
                dom::capture_pointer(&event);
                // Keys act on what a press picked, so the canvas takes focus with it.
                dom::focus(CANVAS_SELECTOR);
                // A press on a line beside a dot means the line: a dot pressed itself is the
                // target, and the reach around dots only helps when nothing else is under the hand.
                let line = dom::target_attribute(&event, "data-edge-hit");
                let hit = match hit {
                    Some(Hit::Output(..) | Hit::Input(..)) if line.is_some() => None,
                    hit => hit,
                };
                let next = match hit {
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
                        let click = dom::target_attribute(&event, "data-open-field")
                            .map(Click::Field)
                            .or_else(|| dom::target_attribute(&event, "data-open-request").map(Click::Open));
                        state.select(selected);
                        Gesture::Move { from: world, node, origins, moved: false, click }
                    }
                    // Nodes win over a line drawn under them.
                    None if let Some(edge) = line => {
                        state.select(Selection::Edge(edge));
                        state.lineage.set(None);
                        dom::focus(CANVAS_SELECTOR);
                        return;
                    }
                    None if shift => Gesture::Band { a: world, b: world },
                    None => {
                        state.select(Selection::None);
                        state.lineage.set(None);
                        Gesture::Pan { from: at, origin: viewport }
                    }
                };
                gesture.set(Some(next));
            },
            onpointermove: move |event: PointerEvent| {
                let Some(current) = gesture.peek().clone() else {
                    return;
                };
                let client = event.client_coordinates();
                let at = state.local(Point::new(client.x, client.y));
                let world = state.viewport.peek().to_world(at);
                match current {
                    Gesture::Pan { from, origin } => {
                        state.viewport.set(origin.panned(at.x - from.x, at.y - from.y));
                        state.touched.set(true);
                    }
                    Gesture::Move { from, node, origins, moved, .. } => {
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
                        if !moved {
                            state.dragging.set(true);
                        }
                        gesture.set(Some(Gesture::Move { from, node, origins, moved: true, click: None }));
                    }
                    Gesture::Connect { node, port, from, .. } => {
                        gesture.set(Some(Gesture::Connect { node, port, from, to: world }));
                    }
                    Gesture::Band { a, .. } => gesture.set(Some(Gesture::Band { a, b: world })),
                }
            },
            onpointerup: move |event: PointerEvent| {
                if *state.dragging.peek() {
                    state.dragging.set(false);
                }
                let Some(current) = gesture.take() else {
                    // A press that began elsewhere: a request carried out of the sidebar.
                    let mut carried = session.flow_carried;
                    if let Some(request) = carried.take() {
                        let client = event.client_coordinates();
                        let mut flow_drop = session.flow_drop;
                        flow_drop.set(Some(FlowDrop { x: client.x, y: client.y, ..request }));
                    }
                    return;
                };
                match current {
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
                    Gesture::Move { node, moved: false, click: Some(Click::Field(field)), .. } => {
                        state.inspect(&node, Some(field));
                    }
                    Gesture::Move { moved: false, click: Some(Click::Open(request)), .. } => {
                        open_node(workspace, &request);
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
                        state.select(if nodes.is_empty() { Selection::None } else { Selection::Nodes(nodes) });
                    }
                    _ => {}
                }
            },
            onpointercancel: move |_| {
                gesture.set(None);
                state.dragging.set(false);
            },
            onkeydown: move |event: KeyboardEvent| canvas_key(state, session, workspace, &event),
            div {
                class: "absolute top-0 left-0 origin-top-left",
                style: "transform: translate({viewport.x}px, {viewport.y}px) scale({viewport.zoom})",
                SceneLayer { row }
            }
            if let Some(d) = preview {
                svg { class: "pointer-events-none absolute inset-0 size-full overflow-visible",
                    path { d, fill: "none", class: "stroke-accent", stroke_width: "1" }
                }
            }
            if let Some(style) = band {
                div { class: "pointer-events-none absolute rounded-xs border border-accent", style }
            }
            if let Some(node) = toolbar {
                for node in std::iter::once(node) {
                    NodeToolbar { key: "{node}", node }
                }
            }
            if empty {
                div { class: "pointer-events-none absolute inset-0 flex items-center justify-center",
                    p { class: "text-sm text-ink-faint", "Add a block with + Block, or drag a request in from the sidebar." }
                }
            }
        }
    }
}

fn canvas_key(mut state: FlowState, session: SessionStore, workspace: WorkspaceStore, event: &KeyboardEvent) {
    let modifiers = event.modifiers();
    let command = modifiers.meta() || modifiers.ctrl();
    let key = event.key();
    if command && matches!(&key, Key::Character(text) if text.eq_ignore_ascii_case("z")) {
        event.prevent_default();
        if modifiers.shift() {
            state.redo(session, workspace);
        } else {
            state.undo(session, workspace);
        }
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
            state.select(Selection::None);
            state.edit(session, workspace, ops);
        }
        (Key::Delete | Key::Backspace, Selection::Edge(edge)) => {
            event.prevent_default();
            let op = FlowEditOp::Disconnect {
                connection: edge.clone(),
            };
            state.select(Selection::None);
            state.edit(session, workspace, vec![op]);
        }
        (Key::Escape, _) => {
            let file = state.node_id.peek().clone();
            if state.popup.peek().is_some() {
                state.popup.set(None);
            } else if session.flow_runs.peek().live(&file).is_some() {
                cancel_flow(session, &file);
            } else {
                state.select(Selection::None);
                state.lineage.set(None);
            }
        }
        (Key::Enter, Selection::Nodes(nodes)) if nodes.len() == 1 => {
            event.prevent_default();
            state.inspect(&nodes[0], None);
            spawn(async move {
                dom::next_frame_within().await;
                dom::focus("#flow-inspector");
            });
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

/// The collection a request belongs to, from the tree, or else from its path.
fn collection_of(tree: &Tree, id: &str) -> String {
    let mut node = tree.get(id);
    while let Some(parent) = node
        .and_then(|node| node.parent_id.as_deref())
        .and_then(|parent| tree.get(parent))
    {
        node = Some(parent);
    }
    match node {
        Some(top) if top.id != id => top.name.clone(),
        _ => id.split('/').nth(2).unwrap_or_default().to_owned(),
    }
}

/// A field's value as the card shows it in its additional settings.
fn shown(value: Option<&Value>) -> (String, bool) {
    match value {
        None | Some(Value::Null) => (NONE_VALUE.to_owned(), false),
        Some(Value::String(text)) if text.is_empty() => (NONE_VALUE.to_owned(), false),
        Some(Value::String(text)) => (text.clone(), true),
        Some(Value::Bool(on)) => ((if *on { "On" } else { "Off" }).to_owned(), true),
        Some(Value::Number(number)) => (number.to_string(), true),
        Some(Value::Array(items)) => (format!("{} items", items.len()), true),
        Some(Value::Object(object)) => match object.get("name").and_then(Value::as_str) {
            Some(name) => (name.to_owned(), true),
            None => (format!("{} keys", object.len()), true),
        },
    }
}

/// The world layer's contents: edges under nodes. It reads no viewport, so a pan repaints only
/// the transform above it.
#[component]
fn SceneLayer(row: f64) -> Element {
    let state = use_context::<FlowState>();
    let session = use_context::<SessionStore>();
    let workspace = use_context::<WorkspaceStore>();
    let SceneMemo(scene) = use_context::<SceneMemo>();
    let LookMemo(look) = use_context::<LookMemo>();
    let ghosts = use_memo(move || {
        let draft = state.draft.read();
        let Some(view) = draft.as_ref().and_then(|draft| draft.view.as_ref()) else {
            return Vec::new();
        };
        let present: HashSet<&str> = view.nodes.iter().map(|node| node.id.as_str()).collect();
        let runs = session.flow_runs.read();
        let replayed = state.replayed.read();
        let file = state.node_id.read();
        shown_run(&runs, &replayed, &state.pick.read(), &file)
            .filter(|run| run.graph_hash().is_some_and(|hash| hash != view.graph_hash))
            .map(|run| run.ghosts(&present))
            .unwrap_or_default()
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
    let dragging = (state.dragging)();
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
    let lit_edge = |edge: &EdgeShape| {
        selected == Selection::Edge(edge.id.clone())
            || lineage
                .as_ref()
                .is_some_and(|lineage| lineage.lights(&edge.source, &edge.source_port, &edge.target))
    };
    // Each port's wires: whether it has one, whether one is lit, and what feeds an input.
    let mut wired: HashMap<(&str, &str), Wired> = HashMap::new();
    for edge in &scene.edges {
        let lit = lit_edge(edge);
        let out = wired
            .entry((edge.source.as_str(), edge.source_port.as_str()))
            .or_default();
        out.0 |= lit;
        let into = wired
            .entry((edge.target.as_str(), edge.target_port.as_str()))
            .or_default();
        into.0 |= lit;
        into.1 = Some((edge.source.as_str(), edge.source_port.as_str()));
    }
    let kinds = session.flow_kinds.read().clone().unwrap_or_default();
    let tree = workspace.tree.read().clone();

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
                    let carried_last = look
                        .and_then(|look| look.last_emit.as_ref())
                        .is_some_and(|(node, port)| *node == edge.source && *port == edge.source_port);
                    let stroke = if lit_edge(edge) {
                        "stroke-accent"
                    } else if lineage.is_some() {
                        "stroke-line"
                    } else if carried_last {
                        "stroke-ink-dim"
                    } else {
                        "stroke-wire"
                    };
                    rsx! {
                        g { key: "{edge.id}",
                            path {
                                d: "{d}",
                                fill: "none",
                                class: "{stroke}",
                                stroke_width: "{WIRE_WIDTH}",
                                vector_effect: "non-scaling-stroke",
                                "data-edge": "{edge.id}",
                            }
                            path {
                                d: "{d}",
                                fill: "none",
                                stroke: "transparent",
                                stroke_width: "{EDGE_HIT}",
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
                    let at = midpoint(&edge.points);
                    rsx! {
                        span {
                            key: "count-{edge.id}",
                            class: "pointer-events-none absolute -translate-x-1/2 -translate-y-1/2 bg-flow-ground px-0.5 font-mono text-xs text-ink-faint tabular-nums",
                            style: "left: {at.x}px; top: {at.y}px",
                            "{count}"
                        }
                    }
                }
            }
        }
        for id in order {
            if let (Some(shape), Some(node)) = (scene.node(&id), view.nodes.iter().find(|node| node.id == id)) {
                {
                    let kind = kinds.iter().find(|kind| kind.type_id == node.type_id);
                    let config = doc.pointer(&format!("/flow/nodes/{id}/config")).cloned().unwrap_or(Value::Null);
                    let paths = input_paths(kind, &config);
                    let packet = |node: &str, port: &str| {
                        look.map(|look| look.packets.get(&(node.to_owned(), port.to_owned())).cloned().unwrap_or_else(|| NONE_VALUE.to_owned()))
                    };
                    let inputs = node
                        .inputs
                        .iter()
                        .map(|port| {
                            let (lit, from) = wired.get(&(id.as_str(), port.id.as_str())).copied().unwrap_or_default();
                            let path = paths.iter().find(|(port_id, _)| *port_id == port.id).map(|(_, path)| path.clone());
                            PortLook {
                                joined: from.is_some(),
                                lit,
                                path: path.is_some(),
                                value: path.or_else(|| from.and_then(|(node, port)| packet(node, port)).or_else(|| look.map(|_| NONE_VALUE.to_owned()))),
                            }
                        })
                        .collect::<Vec<_>>();
                    let outputs = node
                        .outputs
                        .iter()
                        .map(|port| {
                            let wire = wired.get(&(id.as_str(), port.id.as_str())).copied();
                            PortLook {
                                joined: wire.is_some(),
                                lit: wire.is_some_and(|(lit, _)| lit),
                                path: false,
                                value: packet(&id, &port.id),
                            }
                        })
                        .collect::<Vec<_>>();
                    let collection = kind
                        .and_then(|kind| Sections::of(kind).request)
                        .and_then(|field| config.get(field.key.as_ref())?.get("path")?.as_str().map(|path| collection_of(&tree, path)))
                        .unwrap_or_default();
                    let tint = node_tint(kind, &config, &tree);
                    rsx! {
                        Card {
                            key: "{id}",
                            shape: shape.clone(),
                            node: node.clone(),
                            kind: kind.cloned(),
                            config,
                            look: look.and_then(|look| look.nodes.get(&id)).cloned(),
                            ran: look.is_some(),
                            ended: look.is_some() && !live,
                            now,
                            selected: selected.has(&id),
                            dragging: dragging && selected.has(&id),
                            dim: lineage.as_ref().is_some_and(|lineage: &Lineage| !lineage.nodes.contains(&id)),
                            inputs,
                            outputs,
                            collection,
                            tint,
                        }
                    }
                }
            }
        }
        for (index, ghost) in ghosts.read().iter().enumerate() {
            {
                let x = bounds.right() + GHOST_GAP;
                let y = bounds.y + index as f64 * (row + GHOST_GAP / 2.0);
                rsx! {
                    div {
                        key: "ghost-{ghost}",
                        class: "pointer-events-none absolute flex h-row items-center rounded-node border border-dashed border-line-strong px-3 font-mono text-xs text-ink-faint",
                        style: "left: {x}px; top: {y}px; width: {NODE_WIDTH}px",
                        "data-ghost": "{ghost}",
                        "{ghost}"
                    }
                }
            }
        }
    }
}

/// A port's wires: whether one is lit, and the output that feeds an input.
type Wired<'a> = (bool, Option<(&'a str, &'a str)>);

/// The inputs a kind takes from a config list whose item names a path into what arrives (a
/// request variable read from `body.token`): the path stands in that input's row.
fn input_paths(kind: Option<&KindDescriptor>, config: &Value) -> Vec<(String, String)> {
    let Some(kind) = kind else {
        return Vec::new();
    };
    kind.dynamic_ports
        .iter()
        .filter(|ports| ports.side == PortSide::Input)
        .filter_map(|ports| match &ports.source {
            PortSource::ConfigList { list, .. } => {
                Some((ports.prefix.as_ref(), config.get(list.as_ref())?.as_array()?))
            }
            _ => None,
        })
        .flat_map(|(prefix, items)| {
            items.iter().filter_map(move |item| {
                let id = item.get("id")?.as_str()?;
                let path = item.get("value")?.as_str().filter(|path| !path.is_empty())?;
                Some((format!("{prefix}{id}"), path.to_owned()))
            })
        })
        .collect()
}

/// One port as its row and handle draw it.
#[derive(Debug, Clone, PartialEq, Default)]
struct PortLook {
    joined: bool,
    lit: bool,
    /// The value shows a path the input reads, not a packet.
    path: bool,
    /// What the row previews: the path, the latest packet, or `—`; nothing while no run shows.
    value: Option<String>,
}

/// One node card, drawn from its kind's descriptor and the run on show alone: a header, the one
/// field the kind summarises, the error a failed firing ended with, then a row per input and a
/// row per output. Every other field lives in the side panel's Config tab.
#[component]
fn Card(
    shape: NodeShape,
    node: protocol::flow::NodeView,
    kind: Option<KindDescriptor>,
    config: Value,
    look: Option<NodeLook>,
    ran: bool,
    ended: bool,
    now: f64,
    selected: bool,
    dragging: bool,
    dim: bool,
    inputs: Vec<PortLook>,
    outputs: Vec<PortLook>,
    collection: String,
    tint: &'static str,
) -> Element {
    let state = use_context::<FlowState>();
    let id = node.id.clone();
    let layout = shape.layout;
    let rect = shape.rect;
    let summary = look.as_ref().and_then(|look| look.summary.as_ref());
    let failed = summary.is_some_and(|summary| summary.failed);
    // A node still waiting when its run ended never fired either.
    let fired = look
        .as_ref()
        .is_some_and(|look| look.summary.is_some() || matches!(look.phase, Phase::Running { .. } | Phase::Done { .. }));
    let never = ran && (look.is_none() || (ended && !fired));
    let state_name = match look.as_ref().map(|look| &look.phase) {
        _ if failed => "failed",
        Some(Phase::Running { .. }) => "running",
        Some(Phase::Waiting { .. }) => "waiting",
        Some(Phase::Done { .. }) => "done",
        _ => "idle",
    };
    let sections = kind.as_ref().map(Sections::of).unwrap_or_default();
    let label_of = |port: &str| {
        node.inputs
            .iter()
            .find(|candidate| candidate.id == port)
            .map_or_else(|| port.to_owned(), |port| port.label.clone())
    };
    let status = match look.as_ref() {
        _ if never => rsx! { span { class: "shrink-0 text-xs text-ink-faint", "never ran" } },
        Some(NodeLook {
            phase: Phase::Running { since },
            ..
        }) => {
            let took = duration((now - since).max(0.0));
            rsx! { span { class: "shrink-0 text-xs text-accent tabular-nums", "running {took}" } }
        }
        Some(NodeLook {
            phase: Phase::Waiting { missing, .. },
            ..
        }) => {
            let missing = missing.iter().map(|port| label_of(port)).collect::<Vec<_>>().join(", ");
            rsx! { span { class: "min-w-0 shrink truncate text-xs text-ink-faint", "waiting for {missing}" } }
        }
        Some(NodeLook {
            summary: Some(summary), ..
        }) => {
            let tone = if summary.failed {
                "text-danger"
            } else {
                match &summary.status {
                    Some(status) => tone_class(status_tone(status)),
                    None if summary.verdict == "stopped" => "text-ink-dim",
                    None => "text-ok",
                }
            };
            rsx! {
                span { class: "shrink-0 text-xs text-ink-dim tabular-nums",
                    b { class: "font-semibold {tone}", "{summary.verdict}" }
                    " · {summary.took}"
                }
            }
        }
        _ if node.inputs.is_empty() && !ran => match sections.list {
            Some(field) => {
                let count = config
                    .get(field.key.as_ref())
                    .and_then(Value::as_array)
                    .map_or(0, Vec::len);
                let noun = field.label.to_lowercase();
                rsx! { span { class: "shrink-0 text-xs text-ink-faint tabular-nums", "{count} {noun}" } }
            }
            None => rsx! {},
        },
        _ => rsx! {},
    };
    let edge_class = if selected {
        "border-accent"
    } else if failed {
        "border-danger"
    } else if !node.known {
        "border-dashed border-line-strong"
    } else {
        "border-node-border"
    };
    let glyph_path = kind.as_ref().map_or(icons::REQUEST, |kind| group_glyph(kind.group).0);
    let title = if node.known {
        node.title.clone()
    } else {
        node.type_id.clone()
    };
    let error = summary.and_then(|summary| summary.error.clone());
    let line = sections.summary.map(|field| {
        let value = config.get(field.key.as_ref());
        match field.kind {
            FieldKind::RequestRef => {
                let text = |key: &str| {
                    value
                        .and_then(|value| value.get(key))
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned()
                };
                Line::Request {
                    path: text("path"),
                    method: text("method"),
                    name: text("name"),
                }
            }
            _ => Line::Field {
                key: field.key.to_string(),
                label: field.label.to_string(),
                text: shown(value).0,
            },
        }
    });
    let focus_id = id.clone();
    let class = match (selected, dragging) {
        (true, true) => NODE_DRAGGED,
        (true, false) => NODE_LIFTED,
        _ => NODE,
    };
    let opacity = if dim || never { "opacity-42" } else { "" };

    rsx! {
        div {
            class: "{class} {opacity}",
            style: "left: {rect.x}px; top: {rect.y}px; width: {rect.width}px; height: {rect.height}px",
            tabindex: "0",
            role: "group",
            "aria-label": "{title}",
            "data-node": "{id}",
            "data-state": state_name,
            "data-selected": "{selected}",
            onfocus: move |_| {
                if !state.selected.peek().has(&focus_id) {
                    state.select(Selection::Nodes(vec![focus_id.clone()]));
                }
            },
            div {
                class: if ran { HEADER.to_owned() } else { format!("{HEADER} {HEADER_EDITING}") },
                style: "height: {layout.header}px",
                {glyph(glyph_path, ICON_SIZE, &format!("shrink-0 {tint}"))}
                if node.known {
                    span { class: "min-w-0 flex-1 truncate text-sm font-semibold text-ink", "{title}" }
                } else {
                    span { class: "min-w-0 flex-1 truncate font-mono text-xs text-ink-dim", "{title}" }
                }
                {status}
            }
            if let (Some(top), Some(line)) = (layout.summary, line) {
                match line {
                    Line::Request { path, method, name } => rsx! {
                        button {
                            r#type: "button",
                            tabindex: "-1",
                            class: "{SUMMARY} hover:underline",
                            style: "top: {top}px; height: {shape.layout.port + 2.0}px",
                            title: "Open the request",
                            "data-open-request": "{path}",
                            if name.is_empty() {
                                span { class: "truncate text-ink-faint", "{NO_REQUEST}" }
                            } else {
                                if !method.is_empty() {
                                    span { class: "shrink-0 font-mono text-2xs font-semibold uppercase {method_class(Some(method.as_str()))}", "{method}" }
                                }
                                span { class: "min-w-0 truncate text-ink-dim", "{name}" }
                                span { class: "ml-auto max-w-1/3 shrink-0 truncate text-ink-faint", "{collection}" }
                            }
                        }
                    },
                    Line::Field { key, label, text } => rsx! {
                        button {
                            r#type: "button",
                            tabindex: "-1",
                            class: SUMMARY,
                            style: "top: {top}px; height: {shape.layout.port + 2.0}px",
                            "data-open-field": "{key}",
                            span { class: "shrink-0 text-ink-faint", "{label}" }
                            span { class: "min-w-0 truncate font-mono text-2xs text-ink-dim", "{text}" }
                        }
                    },
                }
            }
            if let (Some(top), Some(error)) = (layout.error, error) {
                p { class: ERROR_LINE, style: "top: {top}px", title: "{error}", "data-error": "{id}", "{error}" }
            }
            for (index, (port, look)) in node.inputs.iter().zip(&inputs).enumerate() {
                div {
                    key: "in-row-{port.id}",
                    class: PORT_ROW,
                    style: "top: {layout.inputs + layout.port * index as f64}px; height: {layout.port}px",
                    span { class: PORT_LABEL, "{port.label}" }
                    if let Some(value) = &look.value {
                        span { class: "{PORT_VALUE} ml-auto", "data-value": if look.path { "path" } else { "packet" }, "{value}" }
                    }
                }
            }
            if let Some(top) = layout.separator {
                div { class: SEPARATOR, style: "top: {top}px" }
            }
            for (index, (port, look)) in node.outputs.iter().zip(&outputs).enumerate() {
                div {
                    key: "out-row-{port.id}",
                    class: PORT_ROW,
                    style: "top: {layout.outputs + layout.port * index as f64}px; height: {layout.port}px",
                    if let Some(value) = &look.value {
                        span { class: PORT_VALUE, "data-value": "packet", "{value}" }
                    }
                    span { class: "{PORT_LABEL} ml-auto text-right", "{port.label}" }
                }
            }
            for (index, (port, look)) in node.inputs.iter().zip(&inputs).enumerate() {
                Handle {
                    key: "in-{port.id}",
                    port: port.id.clone(),
                    label: port.label.clone(),
                    side: PortSide::Input,
                    role: port.role,
                    centre: layout.inputs + layout.port * index as f64 + layout.port / 2.0,
                    joined: look.joined,
                    lit: look.lit,
                }
            }
            for (index, (port, look)) in node.outputs.iter().zip(&outputs).enumerate() {
                Handle {
                    key: "out-{port.id}",
                    port: port.id.clone(),
                    label: port.label.clone(),
                    side: PortSide::Output,
                    role: port.role,
                    centre: layout.outputs + layout.port * index as f64 + layout.port / 2.0,
                    joined: look.joined,
                    lit: look.lit,
                }
            }
            span { class: "{NODE_EDGE} {edge_class}" }
        }
    }
}

/// What a card writes under its title.
#[derive(Debug, Clone, PartialEq)]
enum Line {
    Request { path: String, method: String, name: String },
    Field { key: String, label: String, text: String },
}

/// A port's handle on the card's edge: a data port a circle, a trigger a diamond; hollow while
/// free, filled with the wire's colour once wired, accent on a lit path. Its box is the hit area.
#[component]
fn Handle(
    port: String,
    label: String,
    side: PortSide,
    role: PortRole,
    centre: f64,
    joined: bool,
    lit: bool,
) -> Element {
    let (edge, side_name) = match side {
        PortSide::Input => ("left", "input"),
        PortSide::Output => ("right", "output"),
    };
    let paint = match (lit, joined) {
        (true, _) => "border-accent bg-accent",
        (false, true) => "border-wire bg-wire",
        (false, false) => "border-wire bg-node hover:border-accent",
    };
    let (size, shape) = match role {
        PortRole::Trigger => (TRIGGER_HANDLE, "rotate-45 rounded-xs"),
        _ => (HANDLE, "rounded-full"),
    };
    let reach = HANDLE_HIT / 2.0;
    rsx! {
        span {
            class: HANDLE_BOX,
            style: "{edge}: {-reach}px; top: {centre - reach}px; width: {HANDLE_HIT}px; height: {HANDLE_HIT}px",
            title: "{label}",
            "data-port": "{port}",
            "data-side": side_name,
            "data-joined": "{joined}",
            span {
                class: "pointer-events-none {shape} {paint}",
                style: "width: {size}px; height: {size}px; border-width: {HANDLE_BORDER}px",
            }
        }
    }
}

/// The bar over the selected card: what a node can do next, from its descriptor.
#[component]
fn NodeToolbar(node: String) -> Element {
    let mut state = use_context::<FlowState>();
    let session = use_context::<SessionStore>();
    let workspace = use_context::<WorkspaceStore>();
    let SceneMemo(scene) = use_context::<SceneMemo>();
    let mut more = use_signal(|| None::<Anchor>);
    let viewport = (state.viewport)();
    let Some(rect) = scene.read().node(&node).map(|shape| shape.rect) else {
        return rsx! {};
    };
    let draft = state.draft.read();
    let Some(draft) = draft.as_ref() else {
        return rsx! {};
    };
    let type_id = draft
        .doc
        .pointer(&format!("/flow/nodes/{node}/type"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let config = draft
        .doc
        .pointer(&format!("/flow/nodes/{node}/config"))
        .cloned()
        .unwrap_or(Value::Null);
    let kinds = session.flow_kinds.read().clone().unwrap_or_default();
    let kind = kinds.iter().find(|kind| kind.type_id == type_id);
    let request = kind
        .and_then(|kind| Sections::of(kind).request)
        .and_then(|field| config.get(field.key.as_ref())?.get("path")?.as_str().map(str::to_owned));
    let has_request = kind.is_some_and(|kind| Sections::of(kind).request.is_some());
    // Left-aligned with the card, but never past the canvas: a card running off the right edge
    // gets its bar pinned to that edge, and one near the top gets it at the top.
    let left = rect.x * viewport.zoom + viewport.x;
    let right = rect.right() * viewport.zoom + viewport.x;
    let across = if right > state.size.read().0 - INSET {
        format!("left: auto; right: {INSET}px")
    } else {
        format!("left: {}px; right: auto", left.max(INSET))
    };
    let top = (rect.y * viewport.zoom + viewport.y - NODE_BAR_GAP - NODE_BAR_HEIGHT).max(INSET);
    let (response_node, more_node) = (node.clone(), node.clone());
    rsx! {
        div {
            id: "flow-node-toolbar",
            role: "toolbar",
            "aria-label": "Node actions",
            class: NODE_BAR,
            style: "{across}; top: {top}px; height: {NODE_BAR_HEIGHT}px",
            onpointerdown: move |event| event.stop_propagation(),
            button {
                id: "flow-node-run",
                r#type: "button",
                class: NODE_BAR_BUTTON,
                disabled: true,
                title: RUN_FROM_HERE,
                {glyph(icons::PLAY, MARK_SIZE, "shrink-0")}
                "Run from here"
            }
            span { class: NODE_BAR_SPLIT }
            if has_request {
                button {
                    id: "flow-node-open",
                    r#type: "button",
                    class: NODE_BAR_BUTTON,
                    disabled: request.is_none(),
                    onclick: move |_| {
                        if let Some(request) = &request {
                            open_node(workspace, request);
                        }
                    },
                    "Open request"
                }
            }
            button {
                id: "flow-node-response",
                r#type: "button",
                class: NODE_BAR_BUTTON,
                onclick: move |_| {
                    state.select(Selection::Nodes(vec![response_node.clone()]));
                    state.panel.set(Some(Panel::Inspector));
                    state.tab.set(InspectorTab::LastRun);
                },
                if has_request { "Response" } else { "Last run" }
            }
            span { class: NODE_BAR_SPLIT }
            button {
                id: "flow-node-more",
                r#type: "button",
                class: "{NODE_BAR_BUTTON} px-1.5",
                "aria-label": "More actions",
                "aria-haspopup": "menu",
                onclick: move |_| more.set(Anchor::below_element("#flow-node-more", Align::Start)),
                {glyph(icons::MORE, ICON_SIZE, "shrink-0 text-glyph")}
            }
            if let Some(anchor) = more() {
                ContextMenu {
                    anchor,
                    entries: vec![
                        Entry::item("Duplicate", glyph(icons::DUPLICATE, ICON_SIZE, ""), NodeAction::Duplicate),
                        Entry::item("Copy node id", glyph(icons::COPY, ICON_SIZE, ""), NodeAction::CopyId),
                        Entry::item("Delete", glyph(icons::DELETE, ICON_SIZE, ""), NodeAction::Delete).danger(),
                    ],
                    on_pick: move |action: NodeAction| {
                        more.set(None);
                        node_action(state, session, workspace, &more_node, action);
                    },
                    on_dismiss: move |_| more.set(None),
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum NodeAction {
    Duplicate,
    CopyId,
    Delete,
}

fn node_action(state: FlowState, session: SessionStore, workspace: WorkspaceStore, node: &str, action: NodeAction) {
    match action {
        NodeAction::Duplicate => {
            let draft = state.draft.peek();
            let Some(doc) = draft.as_ref().map(|draft| &draft.doc) else {
                return;
            };
            let entry = doc.pointer(&format!("/flow/nodes/{node}"));
            let type_id = entry
                .and_then(|entry| entry.get("type"))
                .and_then(Value::as_str)
                .map(str::to_owned);
            let config = entry.and_then(|entry| entry.get("config")).cloned();
            let at = node_position(doc, node);
            drop(draft);
            let (Some(type_id), Some(at)) = (type_id, at) else {
                return;
            };
            let id = state.new_id();
            let pos = Position {
                x: at.x + DUPLICATE_OFFSET,
                y: at.y + DUPLICATE_OFFSET,
            };
            state.edit(
                session,
                workspace,
                vec![FlowEditOp::AddNode {
                    id: Some(id.clone()),
                    type_id,
                    pos,
                    config,
                }],
            );
            state.select(Selection::Nodes(vec![id]));
        }
        NodeAction::CopyId => {
            let id = node.to_owned();
            spawn(async move {
                dom::copy_text(&id).await;
            });
        }
        NodeAction::Delete => {
            state.select(Selection::None);
            state.edit(
                session,
                workspace,
                vec![FlowEditOp::DeleteNode { node: node.to_owned() }],
            );
        }
    }
}

/// The whole flow small, with the part the canvas shows outlined; a press or a drag on it moves
/// the view there. Zoom buttons and the zoom level sit under it.
#[component]
pub fn Minimap(bottom: f64) -> Element {
    let state = use_context::<FlowState>();
    let SceneMemo(scene) = use_context::<SceneMemo>();
    let mut dragging = use_signal(|| false);
    let mut map = use_signal(|| None::<web_sys::Element>);
    let viewport = (state.viewport)();
    let (width, height) = (state.size)();
    let scene = scene.read();
    let Some(bounds) = scene.bounds() else {
        return rsx! {};
    };
    if width < MINIMAP_ROOM || height - (state.covered)() < MINIMAP_ROOM_Y {
        return rsx! {};
    }
    let seen = Rect::spanning(
        viewport.to_world(Point::new(0.0, 0.0)),
        viewport.to_world(Point::new(width, height)),
    );
    let world = bounds.union(&seen);
    let scale = ((MINIMAP_WIDTH - MINIMAP_PAD * 2.0) / world.width.max(1.0))
        .min((MINIMAP_HEIGHT - MINIMAP_PAD * 2.0) / world.height.max(1.0));
    let (ox, oy) = (
        (MINIMAP_WIDTH - world.width * scale) / 2.0 - world.x * scale,
        (MINIMAP_HEIGHT - world.height * scale) / 2.0 - world.y * scale,
    );
    let to_map = move |rect: Rect| {
        (
            rect.x * scale + ox,
            rect.y * scale + oy,
            rect.width * scale,
            rect.height * scale,
        )
    };
    let centre_on = move |event: &PointerEvent, mut state: FlowState| {
        let Some(element) = map.peek().clone() else {
            return;
        };
        let box_ = element.get_bounding_client_rect();
        let client = event.client_coordinates();
        let at = Point::new(
            ((client.x - box_.left()) - ox) / scale,
            ((client.y - box_.top()) - oy) / scale,
        );
        let current = *state.viewport.peek();
        let (width, height) = *state.size.peek();
        state.viewport.set(Viewport {
            x: width / 2.0 - at.x * current.zoom,
            y: height / 2.0 - at.y * current.zoom,
            zoom: current.zoom,
        });
        state.touched.set(true);
    };
    let zoom = (viewport.zoom * 100.0).round();
    let (vx, vy, vw, vh) = to_map(seen);

    rsx! {
        div {
            id: "flow-minimap",
            class: "{FLOATING} left-4 flex flex-col overflow-hidden",
            style: "bottom: {bottom + INSET}px",
            onpointerdown: move |event| event.stop_propagation(),
            svg {
                class: "touch-none bg-flow-ground",
                width: "{MINIMAP_WIDTH}",
                height: "{MINIMAP_HEIGHT}",
                "aria-label": "Minimap",
                role: "img",
                onmounted: move |event| map.set(dom::element_of(&event.data())),
                onpointerdown: move |event: PointerEvent| {
                    dom::capture_pointer(&event);
                    dragging.set(true);
                    centre_on(&event, state);
                },
                onpointermove: move |event: PointerEvent| {
                    if dragging() {
                        centre_on(&event, state);
                    }
                },
                onpointerup: move |_| dragging.set(false),
                onpointercancel: move |_| dragging.set(false),
                for shape in scene.nodes.iter() {
                    {
                        let (x, y, w, h) = to_map(shape.rect);
                        rsx! {
                            rect { key: "{shape.id}", x: "{x}", y: "{y}", width: "{w}", height: "{h}", rx: "1", class: "fill-node-border" }
                        }
                    }
                }
                rect {
                    x: "{vx}",
                    y: "{vy}",
                    width: "{vw}",
                    height: "{vh}",
                    rx: "2",
                    fill: "none",
                    class: "stroke-ink-dim",
                    stroke_width: "1",
                }
            }
            div { class: "flex items-center justify-between border-t border-line p-0.5",
                button {
                    r#type: "button",
                    class: MINI_BUTTON,
                    "aria-label": "Zoom out",
                    title: "Zoom out",
                    onclick: move |_| zoom_by(state, 1.0 / ZOOM_STEP),
                    {glyph(icons::ZOOM_OUT, ICON_SIZE, "")}
                }
                span { id: "flow-zoom", class: "font-mono text-2xs text-ink-dim tabular-nums", "{zoom}%" }
                button {
                    r#type: "button",
                    class: MINI_BUTTON,
                    "aria-label": "Zoom in",
                    title: "Zoom in",
                    onclick: move |_| zoom_by(state, ZOOM_STEP),
                    {glyph(icons::ZOOM_IN, ICON_SIZE, "")}
                }
            }
        }
    }
}

/// The node list in reading order, with titles, for the Outline panel.
pub fn outline(scene: &Scene, view: &FlowView, row: f64) -> Vec<(String, String)> {
    scene
        .reading_order(row)
        .into_iter()
        .filter_map(|id| {
            let node = view.nodes.iter().find(|node| node.id == id)?;
            let title = if node.known {
                node.title.clone()
            } else {
                node.type_id.clone()
            };
            Some((id, title))
        })
        .collect()
}

/// Pans so `node` sits in the canvas's middle, at the zoom it has.
pub fn centre_node(mut state: FlowState, scene: &Scene, node: &str) {
    let Some(shape) = scene.node(node) else {
        return;
    };
    let current = *state.viewport.peek();
    let (width, height) = *state.size.peek();
    let (cx, cy) = (
        shape.rect.x + shape.rect.width / 2.0,
        shape.rect.y + shape.rect.height / 2.0,
    );
    state.viewport.set(Viewport {
        x: width / 2.0 - cx * current.zoom,
        y: height / 2.0 - cy * current.zoom,
        zoom: current.zoom,
    });
    state.touched.set(true);
}
