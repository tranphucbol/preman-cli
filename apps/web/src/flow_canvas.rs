//! The flow canvas: one transformed layer of absolutely placed node cards over one SVG of edges,
//! on a dot grid, and the minimap at its bottom left. Every card's parts sit where
//! `geometry::Layout` puts them, so the handles the edges end on line up without a measurement.

use std::collections::HashSet;

use dioxus::prelude::*;
use protocol::flow::{FlowEditOp, FlowView, KindDescriptor, PortRole, Position};
use serde_json::Value;

use crate::controls::{status_tag, tone_tag};
use crate::dom;
use crate::flow_editor::{CANVAS_SELECTOR, FlowState, Selection, cancel_flow, group_glyph, shown_run};
use crate::icons::{self, ICON_SIZE, MARK_SIZE, glyph};
use crate::method::method_class;
use crate::model::flow::edit::{Draft, node_position};
use crate::model::flow::geometry::{
    GRID, HANDLE_HEIGHT, HANDLE_WIDTH, NODE_WIDTH, NodeShape, PAD, Point, Rect, midpoint, path, route, snap,
};
use crate::model::flow::run::{Lineage, NodeLook, Phase, waited};
use crate::model::flow::view::{Hit, Scene, Sections, Viewport};
use crate::model::response::Tone;
use crate::model::tree::Tree;
use crate::session::{FlowDrop, SessionStore};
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
/// The floating surfaces' inset from the canvas's edges.
pub const INSET: f64 = 16.0;
/// The strip a floating bar takes at a canvas edge, its inset included.
const FLOAT_ROOM: f64 = 56.0;
const NONE_VALUE: &str = "—";
const NO_REQUEST: &str = "Pick a request";
const ANY_ENVIRONMENT: &str = "Default";

const NODE: &str = "absolute rounded-md bg-panel outline-none";
/// The border is drawn over the card, so a part's offset is the same with or without it.
const NODE_EDGE: &str = "pointer-events-none absolute inset-0 rounded-md border";
const HEADER: &str =
    "absolute inset-x-0 top-0 flex items-center gap-2 rounded-t-md border-b border-line bg-control px-3";
const SELECTOR: &str = "absolute flex flex-col justify-center gap-0.5 rounded-sm border border-line bg-control px-2.5 text-left hover:border-line-strong";
const PORT_ROW: &str =
    "pointer-events-none absolute inset-x-0 flex items-center justify-between gap-3 px-3 text-xs text-ink-dim";
const STRIP: &str = "absolute inset-x-0 flex items-center gap-2 border-t border-line px-3 text-xs text-ink-dim";
const STRIP_BUTTON: &str = "flex min-w-0 items-center gap-1 rounded-xs hover:text-ink";
const SETTING_ROW: &str =
    "absolute inset-x-0 flex items-center justify-between gap-3 px-3 text-left text-xs hover:bg-hover";
const FLOATING: &str = "absolute z-chrome rounded-md border border-line bg-panel shadow-float";
const MINI_BUTTON: &str =
    "flex size-control items-center justify-center rounded-sm text-glyph hover:bg-hover hover:text-ink";

/// The scene every pane of a flow tab draws from, provided by the tab.
#[derive(Clone, Copy)]
pub struct SceneMemo(pub Memo<Scene>);

/// Lays the tab's flow out once per change of the draft, the kinds, the density or a fold.
pub fn provide_scene(state: FlowState, session: SessionStore) -> Memo<Scene> {
    let appearance = use_context::<AppearanceStore>();
    let scene = use_memo(move || {
        let row = appearance.preferences.read().density.tokens().row;
        let draft = state.draft.read();
        let kinds = session.flow_kinds.read().clone().unwrap_or_default();
        let expanded = state.expanded.read();
        match draft.as_ref() {
            Some(Draft {
                doc, view: Some(view), ..
            }) => Scene::of(doc, view, &kinds, row, &expanded),
            _ => Scene::default(),
        }
    });
    use_context_provider(|| SceneMemo(scene));
    scene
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
    Fold,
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
    let pitch = DOT_PITCH * viewport.zoom;
    let grid = format!(
        "background-image: radial-gradient(circle, var(--color-line) 1px, transparent 1px); background-size: {pitch}px {pitch}px; background-position: {}px {}px",
        viewport.x, viewport.y
    );

    rsx! {
        div {
            id: "flow-canvas",
            role: "application",
            "aria-label": "Flow canvas",
            "aria-roledescription": "canvas",
            tabindex: "0",
            class: "absolute inset-0 touch-none overflow-hidden bg-canvas outline-none select-none",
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
                            .or_else(|| dom::target_attribute(&event, "data-fold").map(|_| Click::Fold));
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
                        gesture.set(Some(Gesture::Move { from, node, origins, moved: true, click: None }));
                    }
                    Gesture::Connect { node, port, from, .. } => {
                        gesture.set(Some(Gesture::Connect { node, port, from, to: world }));
                    }
                    Gesture::Band { a, .. } => gesture.set(Some(Gesture::Band { a, b: world })),
                }
            },
            onpointerup: move |event: PointerEvent| {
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
                    Gesture::Move { node, moved: false, click: Some(Click::Fold), .. } => {
                        let mut expanded = state.expanded;
                        let mut open = expanded.write();
                        if !open.remove(&node) {
                            open.insert(node);
                        }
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
            onpointercancel: move |_| gesture.set(None),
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
    let SceneMemo(scene) = use_context::<SceneMemo>();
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
    let joined: HashSet<(&str, &str)> = scene
        .edges
        .iter()
        .flat_map(|edge| {
            [
                (edge.source.as_str(), edge.source_port.as_str()),
                (edge.target.as_str(), edge.target_port.as_str()),
            ]
        })
        .collect();
    let kinds = session.flow_kinds.read().clone().unwrap_or_default();
    let tree = workspace_tree();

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
                            class: "pointer-events-none absolute -translate-x-1/2 -translate-y-1/2 bg-canvas px-0.5 font-mono text-2xs text-ink-faint tabular-nums",
                            style: "left: {at.x}px; top: {at.y}px",
                            "{count}"
                        }
                    }
                }
            }
        }
        for id in order {
            if let (Some(shape), Some(node)) = (scene.node(&id), view.nodes.iter().find(|node| node.id == id)) {
                Card {
                    key: "{id}",
                    shape: shape.clone(),
                    node: node.clone(),
                    kind: kinds.iter().find(|kind| kind.type_id == node.type_id).cloned(),
                    config: doc.pointer(&format!("/flow/nodes/{id}/config")).cloned().unwrap_or(Value::Null),
                    look: look.and_then(|look| look.nodes.get(&id)).cloned(),
                    ran: look.is_some(),
                    now,
                    selected: selected.has(&id),
                    dim: lineage.as_ref().is_some_and(|lineage: &Lineage| !lineage.nodes.contains(&id)),
                    joined_inputs: node.inputs.iter().map(|port| joined.contains(&(id.as_str(), port.id.as_str()))).collect::<Vec<_>>(),
                    joined_outputs: node.outputs.iter().map(|port| joined.contains(&(id.as_str(), port.id.as_str()))).collect::<Vec<_>>(),
                    collection: kinds
                        .iter()
                        .find(|kind| kind.type_id == node.type_id)
                        .and_then(|kind| Sections::of(kind).selector.map(|field| field.key.to_string()))
                        .and_then(|key| doc.pointer(&format!("/flow/nodes/{id}/config/{key}/path")).and_then(Value::as_str).map(|path| collection_of(&tree, path)))
                        .unwrap_or_default(),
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
                        class: "pointer-events-none absolute flex h-row items-center rounded-md border border-dashed border-line-strong px-3 font-mono text-xs text-ink-faint",
                        style: "left: {x}px; top: {y}px; width: {NODE_WIDTH}px",
                        "data-ghost": "{ghost}",
                        "{ghost}"
                    }
                }
            }
        }
    }
}

fn workspace_tree() -> std::rc::Rc<Tree> {
    let workspace = use_context::<WorkspaceStore>();
    workspace.tree.read().clone()
}

/// One node card, drawn from its kind's descriptor alone: the request selector is how a
/// request-ref field looks, the footer how a list and an environment look, and every other field
/// folds under "Additional settings".
#[component]
fn Card(
    shape: NodeShape,
    node: protocol::flow::NodeView,
    kind: Option<KindDescriptor>,
    config: Value,
    look: Option<NodeLook>,
    ran: bool,
    now: f64,
    selected: bool,
    dim: bool,
    joined_inputs: Vec<bool>,
    joined_outputs: Vec<bool>,
    collection: String,
) -> Element {
    let state = use_context::<FlowState>();
    let id = node.id.clone();
    let layout = shape.layout;
    let rect = shape.rect;
    let failed = look
        .as_ref()
        .and_then(|look| look.summary.as_ref())
        .is_some_and(|summary| summary.failed);
    let state_name = match look.as_ref().map(|look| &look.phase) {
        _ if failed => "failed",
        Some(Phase::Running { .. }) => "running",
        Some(Phase::Waiting { .. }) => "waiting",
        Some(Phase::Done { .. }) => "done",
        _ => "idle",
    };
    let status = match look.as_ref() {
        Some(NodeLook {
            phase: Phase::Running { .. },
            ..
        }) => rsx! { span { class: "shrink-0 text-xs text-ink-dim", "running" } },
        Some(NodeLook {
            phase: Phase::Waiting { since, .. },
            ..
        }) => {
            let text = waited(*since, now);
            rsx! { span { class: "shrink-0 font-mono text-2xs text-ink-faint", "{text}" } }
        }
        Some(NodeLook {
            summary: Some(summary), ..
        }) => match (&summary.status, summary.failed) {
            (_, true) => tone_tag(&summary.text, Tone::Danger),
            (Some(status), false) => {
                let took = summary.text.split_once(" · ").map(|(_, took)| took.to_owned());
                rsx! {
                    span { class: "flex shrink-0 items-center gap-1.5",
                        if let Some(took) = took {
                            span { class: "font-mono text-2xs text-ink-faint tabular-nums", "{took}" }
                        }
                        {status_tag(status)}
                    }
                }
            }
            (None, false) => rsx! { span { class: "shrink-0 font-mono text-2xs text-ink-dim", "{summary.text}" } },
        },
        _ => rsx! {},
    };
    let edge_class = if selected {
        "border-accent"
    } else if !node.known {
        "border-dashed border-line-strong"
    } else {
        "border-line"
    };
    let (glyph_path, tint) = kind
        .as_ref()
        .map_or((icons::REQUEST, "text-ink-faint"), |kind| group_glyph(kind.group));
    let title = if node.known {
        node.title.clone()
    } else {
        node.type_id.clone()
    };
    let sections = kind.as_ref().map(Sections::of).unwrap_or_default();
    let field_value = |key: &str| config.get(key);
    let rows = node.inputs.len().max(node.outputs.len());
    let faded = dim || (ran && look.is_none());
    let inner = NODE_WIDTH - PAD * 2.0;

    let selector = sections.selector.map(|field| {
        let value = field_value(&field.key);
        let text = |key: &str| {
            value
                .and_then(|value| value.get(key))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        (field.key.to_string(), text("method"), text("name"))
    });
    let list = sections.list.map(|field| {
        let count = field_value(&field.key).and_then(Value::as_array).map_or(0, Vec::len);
        (field.key.to_string(), field.label.to_string(), count)
    });
    let environment = sections.environment.map(|field| {
        let name = field_value(&field.key)
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty());
        (field.key.to_string(), name.unwrap_or(ANY_ENVIRONMENT).to_owned())
    });
    let settings: Vec<(String, String, String, bool)> = sections
        .settings
        .iter()
        .map(|field| {
            let (text, set) = shown(field_value(&field.key));
            (field.key.to_string(), field.label.to_string(), text, set)
        })
        .collect();
    let settings_count = settings.len();
    let focus_id = id.clone();

    rsx! {
        div {
            class: if faded { format!("{NODE} opacity-40") } else { NODE.to_owned() },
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
            div { class: HEADER, style: "height: {layout.header}px",
                {glyph(glyph_path, ICON_SIZE, &format!("shrink-0 {tint}"))}
                if node.known {
                    span { class: "min-w-0 flex-1 truncate text-sm font-semibold text-ink", "{title}" }
                } else {
                    span { class: "min-w-0 flex-1 truncate font-mono text-xs text-ink-dim", "{title}" }
                }
                {status}
            }
            if let (Some(top), Some((key, method, name))) = (layout.selector, selector) {
                button {
                    r#type: "button",
                    tabindex: "-1",
                    class: SELECTOR,
                    style: "left: {PAD}px; top: {top}px; width: {inner}px; height: {layout.selector_height}px",
                    "data-open-field": "{key}",
                    span { class: "truncate text-xs text-ink-faint", "{collection}" }
                    span { class: "flex min-w-0 items-center gap-1.5",
                        if name.is_empty() {
                            span { class: "truncate text-sm text-ink-faint", "{NO_REQUEST}" }
                        } else {
                            span { class: "shrink-0 font-mono text-2xs font-semibold uppercase {method_class(Some(method.as_str()))}", "{method}" }
                            span { class: "min-w-0 truncate text-sm text-ink", "{name}" }
                        }
                    }
                }
            }
            for index in 0..rows {
                div {
                    key: "row-{index}",
                    class: PORT_ROW,
                    style: "top: {layout.ports + layout.port * index as f64}px; height: {layout.port}px",
                    span { class: "min-w-0 truncate", {node.inputs.get(index).map(|port| port.label.clone()).unwrap_or_default()} }
                    span { class: "min-w-0 truncate text-right", {node.outputs.get(index).map(|port| port.label.clone()).unwrap_or_default()} }
                }
            }
            for (index, port) in node.inputs.iter().enumerate() {
                span {
                    key: "in-{port.id}",
                    class: handle_class(port.role, joined_inputs.get(index).copied().unwrap_or(false)),
                    style: "left: {-HANDLE_WIDTH / 2.0}px; top: {layout.ports + layout.port * index as f64 + (layout.port - HANDLE_HEIGHT) / 2.0}px",
                    title: "{port.label}",
                    "data-port": "{port.id}",
                    "data-side": "input",
                }
            }
            for (index, port) in node.outputs.iter().enumerate() {
                span {
                    key: "out-{port.id}",
                    class: handle_class(port.role, joined_outputs.get(index).copied().unwrap_or(false)),
                    style: "right: {-HANDLE_WIDTH / 2.0}px; top: {layout.ports + layout.port * index as f64 + (layout.port - HANDLE_HEIGHT) / 2.0}px",
                    title: "{port.label}",
                    "data-port": "{port.id}",
                    "data-side": "output",
                }
            }
            if let Some(top) = layout.footer {
                div { class: "{STRIP} justify-between", style: "top: {top}px; height: {layout.row}px",
                    if let Some((key, label, count)) = list {
                        button { r#type: "button", tabindex: "-1", class: STRIP_BUTTON, "data-open-field": "{key}",
                            span { class: "truncate", "{label} ({count})" }
                        }
                    } else {
                        span {}
                    }
                    if let Some((key, name)) = environment {
                        button { r#type: "button", tabindex: "-1", class: STRIP_BUTTON, "data-open-field": "{key}",
                            {glyph(icons::ENVIRONMENT, MARK_SIZE, "shrink-0 text-glyph")}
                            span { class: "truncate", "{name}" }
                        }
                    }
                }
            }
            if let Some(top) = layout.expander {
                button {
                    r#type: "button",
                    tabindex: "-1",
                    class: "{STRIP} text-left hover:text-ink",
                    style: "top: {top}px; height: {layout.row}px",
                    "aria-expanded": "{shape.parts.expanded}",
                    "data-fold": "{id}",
                    {glyph(if shape.parts.expanded { icons::CARET_DOWN } else { icons::ADD }, MARK_SIZE, "shrink-0 text-glyph")}
                    span { "Additional settings ({settings_count})" }
                }
            }
            if let Some(top) = layout.settings {
                for (index, (key, label, text, set)) in settings.into_iter().enumerate() {
                    button {
                        key: "setting-{key}",
                        r#type: "button",
                        tabindex: "-1",
                        class: SETTING_ROW,
                        style: "top: {top + layout.row * index as f64}px; height: {layout.row}px",
                        "data-open-field": "{key}",
                        span { class: "shrink-0 text-ink-dim", "{label}" }
                        span { class: if set { "min-w-0 truncate text-ink" } else { "min-w-0 truncate text-ink-faint" }, "{text}" }
                    }
                }
            }
            span { class: "{NODE_EDGE} {edge_class}" }
        }
    }
}

/// A port's handle: a data port a bar, a trigger an outline; joined ones read stronger.
fn handle_class(role: PortRole, joined: bool) -> &'static str {
    match (role, joined) {
        (PortRole::Trigger, false) => {
            "absolute w-1.5 h-3.5 rounded-full border border-line-strong bg-panel hover:border-accent"
        }
        (PortRole::Trigger, true) => {
            "absolute w-1.5 h-3.5 rounded-full border border-ink-dim bg-panel hover:border-accent"
        }
        (_, false) => "absolute w-1.5 h-3.5 rounded-full bg-line-strong hover:bg-accent",
        (_, true) => "absolute w-1.5 h-3.5 rounded-full bg-ink-dim hover:bg-accent",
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
    if width < MINIMAP_ROOM {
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
                class: "touch-none bg-canvas",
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
                            rect { key: "{shape.id}", x: "{x}", y: "{y}", width: "{w}", height: "{h}", rx: "1", class: "fill-line-strong" }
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
