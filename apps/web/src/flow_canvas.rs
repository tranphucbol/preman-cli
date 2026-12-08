//! The flow canvas: one transformed layer of absolutely placed node cards over one SVG of edges,
//! on a dot grid, and the minimap at its bottom left. Every card's parts sit where
//! `geometry::Layout` puts them, so the handles the edges end on line up without a measurement.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use appearance::density::DEFAULT_DENSITY;
use dioxus::prelude::*;
use protocol::flow::{
    DynamicPorts, FieldKind, FieldSpec, FlowEditOp, FlowView, KindDescriptor, NodeView, PacketRef, PaletteGroup,
    PortRole, PortSide, PortSource, PortView, Position, Role, ValueShape, duration,
};
use serde_json::Value;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;

use crate::dom;
use crate::flow_editor::{
    CANVAS_SELECTOR, FlowState, Io, Popup, Selection, Using, cancel_flow, kind_glyph, refused, shown_run,
};
use crate::flow_packet::{PacketValue, packet_shown};
use crate::flow_pick::{self, PathPicker, UseMenu};
use crate::flow_toolbar::Blocks;
use crate::icons::{self, ICON_SIZE, MARK_SIZE, glyph};
use crate::menu::{ContextMenu, Entry};
use crate::method::{GRPC_LABEL, Verb, method_class, verb};
use crate::model::flow::edit::{Draft, GLOBAL_PREFIX, configurations, named_nodes, node_position};
use crate::model::flow::geometry::{
    CARD_PAD, Form, GRID, HANDLE_HEIGHT, HANDLE_HIT, HANDLE_WIDTH, NodeShape, Plan, Point, Rect, STRIPE_WIDTH,
    TASK_WIDTH, midpoint, path, route, snap,
};
use crate::model::flow::packet::{Shown, validation_errors};
use crate::model::flow::pick::{self, Reading, Step};
use crate::model::flow::problem::{Concern, Problem, plural, problems};
use crate::model::flow::run::{Fold, Lineage, Look, NodeLook, Phase, Read, Reads, Run, one_line};
use crate::model::flow::view::{
    EdgeShape, Hang, Hit, Insets, Scene, Sections, Viewport, chosen, code_lines, option_label, schema_keys,
};
use crate::model::response::{status_tone, tone_class};
use crate::model::tree::Tree;
use crate::popover::Anchor;
use crate::session::{FlowDrop, SessionStore, open_node};
use crate::shell::AppearanceStore;
use crate::workspace::WorkspaceStore;
use protocol::flow::log::Firing;

/// Pointer travel before a press on a node becomes a move.
const DRAG_THRESHOLD_PX: f64 = 4.0;
/// A card on the canvas: focused, it takes the canvas's keys.
const CARD_SELECTOR: &str = "[data-node]";
/// One click of the zoom buttons.
pub const ZOOM_STEP: f64 = 1.25;
/// How far one wheel unit zooms, as an exponent.
const WHEEL_ZOOM: f64 = 0.01;
/// The room the edge layer keeps round the nodes, so a route that leaves them stays drawn.
const EDGE_PAD: f64 = 64.0;
/// A wire's width on screen, at every zoom.
const WIRE_WIDTH: f64 = 2.0;
/// How wide a line is to the pointer.
const EDGE_HIT: f64 = 10.0;
/// The attribute a wire's wide, invisible hit line carries: its connection id.
const WIRE_HIT: &str = "data-edge-hit";
/// The attribute of the round button that removes a wire.
const WIRE_REMOVE: &str = "data-edge-remove";
/// A variable's path chip, naming the list entry it is.
const PICK_PATH: &str = "data-pick-path";
/// The row that adds a variable, naming its card.
const ADD_VARIABLE: &str = "data-add-variable";
/// A reading variable with a wire but no path takes the whole value.
const WHOLE_VALUE: &str = "whole value";
const NO_PATH: &str = "pick a path";
/// The screen radius round a wire's middle that is its button: half its `size-5`, and a little.
const WIRE_BUTTON_REACH: f64 = 12.0;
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
/// The strip a floating bar takes at a canvas edge, its inset included: the toolbar's at the
/// bottom, the rail's at the right.
const FLOAT_ROOM: f64 = 56.0;
const RAIL_ROOM: f64 = 60.0;
/// The zoom row under the minimap: a chrome control with the frame's padding and border.
const MINIMAP_ZOOM_ROW: f64 = 33.0;
/// The space kept between the minimap and a card above it.
const MINIMAP_GAP: f64 = 8.0;
/// The minimap's height with its zoom row, its inset and a gap above it.
const MINIMAP_ROOM_HEIGHT: f64 = MINIMAP_HEIGHT + MINIMAP_ZOOM_ROW + INSET + MINIMAP_GAP;
/// What a selected card keeps clear below it for its Input | Output panel when it is brought into
/// view; above it, `reveal_above` keeps room for its toolbar.
const REVEAL_BELOW: f64 = IO_GAP + IO_PANEL_SEEN;
const REVEAL_GAP: f64 = 8.0;
/// How much of the Input | Output panel a reveal keeps in view: its tabs and the first lines of
/// the value, not its whole scrolling height.
const IO_PANEL_SEEN: f64 = 160.0;
const NONE_VALUE: &str = "—";
const GLYPH_TINT: &str = "text-glyph";
/// A card's kind glyph is a little larger than a chrome icon: it heads a 44px band.
const GLYPH_SIZE: u32 = 18;
const NO_REQUEST: &str = "Pick a request";
/// A skip whose cause the engine did not name: an older log, or a skip from a nested flow.
const SKIPPED_UPSTREAM: &str = "Skipped: a branch upstream was not taken";
const NO_FIRING: &str = "Run the flow to see what this block took and gave.";
/// An input whose firing ended before reading it: the Input tab and the card say so.
const NOT_RESOLVED: &str = "not resolved";
/// A packet a firing took that no wire on the canvas feeds it any more.
const UNWIRED_INPUT: &str = "Input";
const WHOLE_PACKET: &str = "Whole response";
/// A variable row's preview when its path found nothing; the miss itself is the tooltip.
const NOTHING_THERE: &str = "nothing there";
/// A variable the request uses that no wire feeds: the run takes it from the environment.
const FROM_ENVIRONMENT: &str = "Nothing feeds it; the run takes it from the environment";
const READ_VALUE: &str = "min-w-0 flex-1 truncate text-right font-mono text-2xs text-ink-faint";
const READ_MISS: &str = "min-w-0 flex-1 truncate text-right text-2xs text-danger";
/// What a variables header counts when the kind's list field has no label.
const VARIABLES: &str = "variables";
/// Words in a variable's key that make its inline value masked.
const SECRET_WORDS: [&str; 5] = ["secret", "password", "token", "apikey", "api_key"];
/// A status from here up is a failure: its chip is drawn in danger.
const HTTP_FAILURE: u64 = 400;
/// How deep a JSON tree opens by itself, how far each level steps in, how many children one
/// level lists and the size of its carets.
const OPEN_DEPTH: usize = 2;
const JSON_INDENT: f64 = 14.0;
const JSON_LIMIT: usize = 200;
const JSON_CARET: u32 = 10;
/// The attached panel's gap under its card.
const IO_GAP: f64 = 8.0;
/// The tallest the panel's value scrolls, and what its tab row and two-pixel border take above
/// and below it.
const IO_SCROLL_MAX: f64 = 288.0;
const IO_CHROME: f64 = 40.0;
/// How the panel hangs: it keeps at least what selecting a card leaves clear for it.
const IO_HANG: Hang = Hang {
    gap: IO_GAP,
    chrome: IO_CHROME,
    least: IO_PANEL_SEEN - IO_CHROME,
    most: IO_SCROLL_MAX,
};

/// A card is opaque and casts its own shadow and halo, the ring Postman frames every block with:
/// the one surface inside a pane that floats.
const NODE: &str = "group/card absolute rounded-node bg-node shadow-node outline-none";
/// Selected or being dragged: lifted higher, and above its neighbours.
const NODE_LIFTED: &str = "group/card absolute z-drag rounded-node bg-node shadow-node-lift outline-none";
/// Dragged: the lifted card rides two pixels up while it moves.
const NODE_DRAGGED: &str =
    "group/card absolute z-drag -translate-y-0.5 rounded-node bg-node shadow-node-lift outline-none";
/// The border is drawn over the card, so a part's offset is the same with or without it.
/// A card a run never reached, or skipped: everything under the header fades, its border too, and
/// the title stays readable in `ink-dim`. Fading the whole card lost the title on a pale ground.
const FADED: &str = "[&>:not([data-head])]:opacity-42";
const NODE_EDGE: &str = "pointer-events-none absolute inset-0 rounded-node";
/// The header band: its own neutral tone over the body, square at the bottom where a `line`
/// hairline parts it from the body, the card's radius at the top so the card's border wraps both.
const HEADER: &str =
    "absolute inset-x-0 top-0 flex items-center gap-2 rounded-t-node border-b border-line bg-node-head";
/// Only while editing: a run on the card makes the header a reading surface, not a handle.
const HEADER_EDITING: &str = "hover:bg-node-head-hover";
/// An entry has no band: Postman marks a trigger with a stripe down its left edge instead.
const STRIPE: &str = "pointer-events-none absolute inset-y-0 left-0 rounded-l-node bg-accent";
const ENTRY_TITLE: &str = "absolute inset-x-0 top-0 flex items-center gap-2";
const MODE: &str =
    "flex h-control shrink-0 items-center gap-1 rounded-sm px-1.5 text-xs text-ink-dim hover:bg-hover hover:text-ink";
/// The inset box naming the request: one step down from the card, the faint separator round it.
const REQUEST_BOX: &str = "absolute inset-x-2.5 flex flex-col items-start justify-center gap-0.5 rounded-md border border-line bg-node-well px-2.5 text-left";
/// A script on its card: the summary box's frame, its lines in the code face, top-aligned.
const CODE_BOX: &str = "absolute inset-x-2.5 overflow-hidden rounded-md border border-line bg-node-well px-2.5 py-1.5 text-left font-mono text-2xs whitespace-pre text-ink";
/// A case row's labels keep a third of the row each; its expression takes what is left.
const CASE_LABEL: &str = "flex min-w-0 max-w-1/3 shrink-0";
const CASE_CODE: &str = "min-w-0 flex-1 truncate text-right font-mono text-2xs text-ink-faint";
/// What an empty script's box says.
const NO_CODE: &str = "Write the script";
/// A schema box's last line, which opens it in the side panel.
const EDIT_SCHEMA: &str = "Edit schema";
/// The same box for a duration, its stepper at the right end.
const DURATION_BOX: &str =
    "absolute inset-x-2.5 flex items-center gap-1 rounded-md border border-line bg-node-well pr-1 pl-2.5";
/// A data block's value on its card: the summary box's frame around a field that edits it.
const LITERAL_BOX: &str = "absolute inset-x-2.5 flex items-center gap-1 rounded-md border border-line bg-node-well pr-1 pl-2.5 focus-within:border-accent";
const LITERAL_INPUT: &str =
    "h-full min-w-0 flex-1 bg-transparent font-mono text-xs text-ink outline-none placeholder:text-ink-faint";
/// A Bool block's switch: a track that fills with the accent when on.
const SWITCH: &str = "relative inline-flex h-4 w-7 shrink-0 items-center rounded-full bg-line-strong px-0.5 aria-checked:justify-end aria-checked:bg-accent";
const SWITCH_KNOB: &str = "size-3 rounded-full bg-node";
/// A number literal steps with the card's own buttons, so the browser's spinner is hidden.
const LITERAL_NUMBER: &str = "h-full min-w-0 flex-1 bg-transparent font-mono text-xs text-ink tabular-nums outline-none placeholder:text-ink-faint [appearance:textfield] [&::-webkit-inner-spin-button]:appearance-none [&::-webkit-outer-spin-button]:appearance-none";
const STEPPER: &str = "inline-flex size-5 items-center justify-center rounded-sm text-ink-dim hover:bg-hover hover:text-ink disabled:text-ink-faint disabled:hover:bg-transparent";
const ERROR_LINE: &str = "pointer-events-none absolute inset-x-0 flex items-center gap-2 px-3 text-xs";
/// Beside a failed request's error: the way to fix it. Run is the retry, as the tooltip says.
const ERROR_ACTION: &str =
    "pointer-events-auto shrink-0 rounded-xs px-1 text-2xs text-ink-dim hover:bg-hover hover:text-ink";
const ERROR_NEXT: &str = "Open the request to fix it, then press Run to try again.";
const PORT_ROW: &str = "pointer-events-none absolute inset-x-0 flex items-center gap-3 px-3.5 text-xs text-ink-dim";
const TYPE_MARK: &str = "relative shrink-0 font-mono text-2xs text-ink-faint";
/// The data dot on a type mark: a packet went through the port in the run on show.
const DATA_DOT: &str = "absolute -top-0.5 -right-1.5 size-1.5 rounded-full bg-flow-data";
const DATA_DOT_INLINE: &str = "size-1.5 rounded-full bg-flow-data";
const FOLD: &str = "absolute inset-x-0 flex items-center gap-1.5 border-y border-line bg-node-head px-3 text-xs text-ink-dim hover:text-ink";
const ITEM_ROW: &str = "absolute inset-x-0 flex items-center gap-2 px-3.5 text-xs";
/// What feeds a wired variable, or the path it reads: a quiet bordered chip.
const CHIP: &str =
    "flex h-control max-w-[60%] min-w-0 items-center gap-1.5 rounded-sm border border-line px-1.5 text-xs";
/// An unwired variable's value, typed in place.
/// The chip as a button: it reopens the path picker.
const PICK_CHIP: &str = "flex h-control max-w-[60%] min-w-0 items-center gap-1.5 rounded-sm border border-line px-1.5 text-xs hover:border-accent";
const ADD_ROW: &str = "absolute inset-x-0 flex items-center gap-1.5 px-3.5 text-xs text-ink-faint hover:text-ink";
const INLINE: &str =
    "flex h-control w-1/2 min-w-0 items-center rounded-sm border border-line bg-node-well focus-within:border-accent";
const BODY: &str = "absolute inset-x-0 overflow-hidden px-3 py-2";
const CHIP_STATUS: &str = "rounded-sm border px-1.5 font-mono text-xs font-semibold tabular-nums";
const JSON_ROW: &str = "flex items-center gap-1 py-px font-mono text-2xs leading-5";
/// A tree row: it lights under the pointer and shows its Use button there.
const JSON_FIELD: &str = "group/json w-full pr-1 hover:bg-hover";
const USE_BUTTON: &str = "invisible ml-auto shrink-0 rounded-xs border border-line-strong bg-panel px-1.5 font-sans text-2xs text-ink-dim group-hover/json:visible hover:border-accent hover:text-ink";
/// A handle's hit square: invisible, centred on the card's edge, the visible bar in its middle.
const HANDLE_BOX: &str = "group absolute flex items-center justify-center";
const FLOATING: &str = "absolute z-chrome rounded-popover border border-line bg-panel shadow-popover";
const MINI_BUTTON: &str =
    "flex size-control items-center justify-center rounded-sm text-glyph hover:bg-hover hover:text-ink";
/// The panel attached under the selected card: the same width, the selection's accent round it.
const IO_PANEL: &str =
    "absolute z-menu flex flex-col overflow-hidden rounded-node border-2 border-accent bg-node shadow-node-lift";
/// The panel clips at its rounded edge, so a tab's focus ring draws inward, round padding of
/// its own rather than over its label.
const IO_TAB: &str = "flex h-full items-center gap-1.5 rounded-xs border-b-2 border-transparent px-1.5 text-xs text-ink-dim hover:text-ink focus-visible:-outline-offset-2";
const IO_TAB_ACTIVE: &str = "flex h-full items-center gap-1.5 rounded-xs border-b-2 border-flow-data px-1.5 text-xs font-semibold text-ink focus-visible:-outline-offset-2";
/// The round button on a wire's middle that removes it.
const WIRE_BUTTON: &str = "absolute z-chrome flex size-5 -translate-x-1/2 -translate-y-1/2 items-center justify-center rounded-full border border-line-strong bg-panel text-ink-dim shadow-popover hover:border-danger hover:text-danger";
/// The bar that floats over the selected card: the popover rung, as every menu and floating bar.
const NODE_BAR: &str = "absolute z-menu flex items-center gap-0.5 rounded-popover border border-line-strong bg-panel p-1 whitespace-nowrap shadow-popover";
const NODE_BAR_BUTTON: &str = "flex size-control shrink-0 items-center justify-center rounded-sm text-glyph hover:bg-hover hover:text-ink disabled:text-ink-faint disabled:hover:bg-transparent focus-visible:-outline-offset-2";
/// Delete rests in the glyph tone like its neighbours and turns danger only under the pointer.
const NODE_BAR_DELETE: &str = "flex size-control shrink-0 items-center justify-center rounded-sm text-glyph hover:bg-hover hover:text-danger focus-visible:-outline-offset-2";
/// An empty canvas's first actions, where the first card will land: `+ Block` a neutral button,
/// since Run keeps the one accent fill, and "Add a request" quieter beside it.
const EMPTY_BLOCK: &str = "inline-flex h-control items-center gap-1.5 rounded-sm border border-line-strong bg-control px-2.5 text-xs text-ink hover:bg-hover";
const EMPTY_REQUEST: &str =
    "inline-flex h-control items-center rounded-sm px-2.5 text-xs text-ink-dim hover:bg-hover hover:text-ink";
const NODE_BAR_SPLIT: &str = "mx-0.5 h-4 w-px bg-line";
/// The bar's `p-1` and its border, round a control-sized button.
const NODE_BAR_PAD: f64 = 4.0;
const NODE_BAR_BORDER: f64 = 1.0;
/// The bar's gap above the card.
const NODE_BAR_GAP: f64 = 8.0;
/// The most buttons the bar holds: open, duplicate, copy id and delete.
const NODE_BAR_BUTTONS: f64 = 4.0;
/// What the bar adds to its buttons across: the gaps, the split and its margins, the padding.
const NODE_BAR_CHROME: f64 = 24.0;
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
        let folded = state.folded.read();
        match draft.as_ref() {
            Some(Draft {
                doc, view: Some(view), ..
            }) => Scene::of(doc, view, &kinds, row, &failed, &folded),
            _ => Scene::default(),
        }
    });
    use_context_provider(|| SceneMemo(scene));
    use_context_provider(|| LookMemo(look));
    scene
}

/// A node's glyph and its colour, the data's own: a request node shows its request's protocol
/// (a globe for HTTP in the method's colour, plugs for gRPC in gRPC's) and every other kind its
/// palette group's glyph in `glyph`. Nothing here names a kind: a new one draws without a change.
pub fn node_glyph(kind: Option<&KindDescriptor>, config: &Value, tree: &Tree) -> (&'static str, &'static str) {
    let Some(kind) = kind else {
        return (icons::REQUEST, GLYPH_TINT);
    };
    let Some(field) = Sections::of(kind).request else {
        return (kind_glyph(kind).0, GLYPH_TINT);
    };
    let element = config.get(field.key.as_ref());
    let path = element.and_then(|element| element.get("path")).and_then(Value::as_str);
    if let Some(node) = path.and_then(|path| tree.get(path)) {
        return match verb(node) {
            Verb::Grpc => (icons::GRPC_REQUEST, "text-method-grpc"),
            Verb::Http { class, .. } => (icons::HTTP_REQUEST, class),
            Verb::Unsupported => (icons::HTTP_REQUEST, GLYPH_TINT),
        };
    }
    let method = element
        .and_then(|element| element.get("method"))
        .and_then(Value::as_str);
    (
        icons::HTTP_REQUEST,
        method.map_or(GLYPH_TINT, |method| method_class(Some(method))),
    )
}

/// The verb a request node's card writes before the request's name: the catalog's, so a gRPC
/// request reads `gRPC` rather than its method's name, and the saved method when the request is
/// not in the catalog.
pub fn request_verb(kind: Option<&KindDescriptor>, config: &Value, tree: &Tree) -> Option<(String, &'static str)> {
    let field = Sections::of(kind?).request?;
    let element = config.get(field.key.as_ref())?;
    if let Some(node) = element
        .get("path")
        .and_then(Value::as_str)
        .and_then(|path| tree.get(path))
    {
        return match verb(node) {
            Verb::Grpc => Some((GRPC_LABEL.to_owned(), "text-method-grpc")),
            Verb::Http { label, class } if !label.is_empty() => Some((label.to_uppercase(), class)),
            Verb::Http { .. } | Verb::Unsupported => None,
        };
    }
    let method = element
        .get("method")
        .and_then(Value::as_str)
        .filter(|method| !method.is_empty())?;
    Some((method.to_uppercase(), method_class(Some(method))))
}

/// Shows the whole flow, and lets a resize fit it again until the user pans or zooms.
pub fn fit(mut state: FlowState, scene: Memo<Scene>) {
    if let Some(viewport) = scene.peek().fit(clear_area(state)) {
        state.viewport.set(viewport);
    }
    state.touched.set(false);
}

/// The node bar's height: a control-sized button in the bar's padding and border, so it follows
/// the density.
fn node_bar_height(control: f64) -> f64 {
    control + 2.0 * (NODE_BAR_PAD + NODE_BAR_BORDER)
}

/// The width the node bar needs beside a card when there is no room above it.
fn node_bar_room(control: f64) -> f64 {
    NODE_BAR_BUTTONS * control + NODE_BAR_CHROME
}

/// What a revealed card keeps clear above it: its toolbar and the gaps round it.
fn reveal_above() -> f64 {
    let control = try_consume_context::<AppearanceStore>().map_or(DEFAULT_DENSITY.tokens().control, |appearance| {
        appearance.preferences.peek().density.tokens().control
    });
    NODE_BAR_GAP + node_bar_height(control) + REVEAL_GAP
}

/// Pans just far enough that `node`, its toolbar and its panel are clear of what floats.
pub fn reveal(mut state: FlowState, scene: &Scene, node: &str) {
    if uncover(state, scene, node) {
        state.touched.set(true);
    }
}

/// [`reveal`] for a pan the canvas makes on its own: the view still counts as untouched, so the
/// next resize fits the flow again. Whether it moved.
fn uncover(mut state: FlowState, scene: &Scene, node: &str) -> bool {
    let Some(shape) = scene.node(node) else {
        return false;
    };
    let current = *state.viewport.peek();
    let next = current.reveal(shape.rect, reveal_above(), REVEAL_BELOW, clear_area(state));
    if next == current {
        return false;
    }
    state.viewport.set(next);
    true
}

/// What the canvas last placed its view for: the selection, its size, what the drawer covers and
/// the card the shown run is at.
type Placed = (Selection, (f64, f64), f64, Option<String>);

/// The release a press ends with, heard on the window when the canvas misses it.
const RELEASE_EVENT: &str = "pointerup";

/// Ends a press the canvas never heard released. Pressing a card selects it, and the side panel
/// that opens for it can slide under the pointer and take the release; a press still held would
/// keep the canvas from fitting or panning, and drag the card after the next pointer that passes.
fn use_release_elsewhere(mut gesture: Signal<Option<Gesture>>, mut state: FlowState) {
    let listener = use_hook(|| {
        let release = Closure::<dyn FnMut(web_sys::Event)>::new(move |event: web_sys::Event| {
            let on_canvas = event
                .target()
                .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
                .is_some_and(|element| element.closest(CANVAS_SELECTOR).ok().flatten().is_some());
            if on_canvas || gesture.peek().is_none() {
                return;
            }
            gesture.set(None);
            state.dragging.set(false);
            state.detaching.set(None);
        });
        if let Some(window) = web_sys::window() {
            let _ = window.add_event_listener_with_callback(RELEASE_EVENT, release.as_ref().unchecked_ref());
        }
        Rc::new(release)
    });
    use_drop(move || {
        if let Some(window) = web_sys::window() {
            let _ =
                window.remove_event_listener_with_callback(RELEASE_EVENT, listener.as_ref().as_ref().unchecked_ref());
        }
    });
}

/// Whether the minimap has room: not on a narrow canvas, where it would sit under the toolbar,
/// nor while the drawer leaves the canvas short, where it would cover the cards the run is about.
fn minimap_shown(width: f64, height: f64, covered: f64) -> bool {
    width >= MINIMAP_ROOM && height - covered >= MINIMAP_ROOM_Y
}

/// The part of the canvas nothing floats over: the rail takes its width at the right down the
/// whole height, the toolbar or the minimap a strip at the bottom, and the run drawer what it
/// covers.
fn clear_area(state: FlowState) -> Rect {
    let (width, height) = *state.size.peek();
    let covered = *state.covered.peek();
    let floating = if minimap_shown(width, height, covered) {
        MINIMAP_ROOM_HEIGHT
    } else {
        FLOAT_ROOM
    };
    Insets {
        left: 0.0,
        top: 0.0,
        right: RAIL_ROOM,
        bottom: covered + floating,
    }
    .area(width, height)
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
    /// A card's variables header: folds them or unfolds them.
    Fold,
    /// A variable's path chip: reopens the picker on it.
    Pick(String),
    /// The row under a card's variables that adds one.
    Add,
    /// A duration's stepper: the field and whether it steps up.
    Step(String, bool),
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
    /// A wire drawn from an output; `detach` is the wire whose end was picked up off an input,
    /// which the drop moves or, on empty canvas, removes.
    Connect {
        node: String,
        port: String,
        from: Point,
        to: Point,
        pressed: Point,
        detach: Option<String>,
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
    let LookMemo(look) = use_context::<LookMemo>();
    let appearance = use_context::<AppearanceStore>();
    let row = appearance.preferences.read().density.tokens().row;
    let mut gesture = use_signal(|| None::<Gesture>);
    let mut wire_menu = use_signal(|| None::<(String, Anchor)>);

    let held = use_memo(move || gesture.read().is_some());
    use_release_elsewhere(gesture, state);
    let placed = use_hook(|| Rc::new(RefCell::new(None::<Placed>)));

    // The canvas fits the flow once it has nodes, and again on every resize or drawer change
    // until it is panned or zoomed by hand. Edits after the first fit never move the view, and
    // neither does a resize under a held press: pressing a card opens the side panel, and a
    // card refitted mid-drag would leap away from the pointer. The fit waits for the release.
    //
    // Then what the canvas is about is panned clear of what floats over it: a card just selected,
    // or still selected when the side panel or the drawer opens, and otherwise the card the shown
    // run is at, while the reader has not moved the view. Each pans only on its own change, so a
    // card the reader panned away from stays where they left it.
    use_effect(move || {
        let size = (state.size)();
        let covered = (state.covered)();
        let selected = state.selected.read().clone();
        let focus = look.read().as_ref().and_then(|(look, ..)| look.focus().cloned());
        if held() {
            // A press selects what it lands on and a drag places it by hand: the release pans
            // for nothing but a resize the press caused.
            if let Some(last) = placed.borrow_mut().as_mut() {
                last.0 = selected;
            }
            return;
        }
        if size.0 <= 0.0 {
            return;
        }
        let before = placed.replace(Some((selected.clone(), size, covered, focus.clone())));
        let resized = before
            .as_ref()
            .is_none_or(|(_, was, under, _)| (*was, *under) != (size, covered));
        let touched = *state.touched.peek();
        if !touched && (resized || !*state.fitted.peek()) {
            let fitted = if *state.fitted.peek() {
                scene.peek().fit(clear_area(state))
            } else {
                scene.read().fit(clear_area(state))
            };
            let Some(fitted) = fitted else {
                return;
            };
            state.viewport.set(fitted);
            state.fitted.set(true);
            dom::record("flow-fitted", 1.0);
        }
        let Some((was, _, _, focused)) = before else {
            return;
        };
        let card = match &selected {
            Selection::Nodes(nodes) if nodes.len() == 1 && (resized || was != selected) => nodes.first().cloned(),
            Selection::None if resized || (!touched && focused != focus) => focus,
            _ => None,
        };
        if let Some(card) = card {
            uncover(state, &scene.peek(), &card);
        }
    });

    let viewport = (state.viewport)();
    let current = gesture.read().clone();
    let empty = scene.read().nodes.is_empty();
    let popup = (state.popup)();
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
            // The canvas is moved by its view alone, yet the browser scrolls even a clipped box to
            // bring a focused card into sight. Left alone, that scroll shifts what is drawn away
            // from where presses land, so it is folded into the view: the card stays in sight and
            // a press meets what it sees.
            onscroll: move |_| {
                let Some(element) = state.canvas.peek().clone() else {
                    return;
                };
                let (left, top) = (f64::from(element.scroll_left()), f64::from(element.scroll_top()));
                if left == 0.0 && top == 0.0 {
                    return;
                }
                element.set_scroll_left(0);
                element.set_scroll_top(0);
                let current = *state.viewport.peek();
                state.viewport.set(current.panned(-left, -top));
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
                // A press beside the picker keeps what it wired and lets it go.
                if state.picking.peek().is_some() {
                    state.picking.set(None);
                }
                if event.trigger_button() != Some(dioxus::html::input_data::MouseButton::Primary) {
                    return;
                }
                // The button that removes a wire takes its own click.
                if dom::target_attribute(&event, WIRE_REMOVE).is_some() {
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
                let line = dom::target_attribute(&event, WIRE_HIT);
                let hit = match hit {
                    Some(Hit::Output(..) | Hit::Input(..)) if line.is_some() => None,
                    hit => hit,
                };
                // A wire's end held on its input comes off it, back to the output it leaves.
                let detached = match &hit {
                    Some(Hit::Input(node, port)) => {
                        let scene = scene.peek();
                        scene
                            .edges
                            .iter()
                            .rev()
                            .find(|edge| edge.target == *node && edge.target_port == *port)
                            .and_then(|edge| {
                                let from = scene.node(&edge.source)?.output(&edge.source_port)?;
                                Some((edge.id.clone(), edge.source.clone(), edge.source_port.clone(), from))
                            })
                    }
                    _ => None,
                };
                let next = match hit {
                    Some(Hit::Output(node, port)) => Gesture::Connect {
                        node,
                        port,
                        from: world,
                        to: world,
                        pressed: world,
                        detach: None,
                    },
                    Some(Hit::Input(..)) if let Some((edge, node, port, from)) = detached => Gesture::Connect {
                        node,
                        port,
                        from,
                        to: world,
                        pressed: world,
                        detach: Some(edge),
                    },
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
                            .or_else(|| dom::target_attribute(&event, "data-open-request").map(Click::Open))
                            .or_else(|| dom::target_attribute(&event, "data-fold").map(|_| Click::Fold))
                            .or_else(|| dom::target_attribute(&event, PICK_PATH).map(Click::Pick))
                            .or_else(|| dom::target_attribute(&event, ADD_VARIABLE).map(|_| Click::Add))
                            .or_else(|| {
                                let step = dom::target_attribute(&event, "data-step")?;
                                let (field, way) = step.rsplit_once(' ')?;
                                Some(Click::Step(field.to_owned(), way == "up"))
                            });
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
                let client = event.client_coordinates();
                let at = state.local(Point::new(client.x, client.y));
                let world = state.viewport.peek().to_world(at);
                let Some(current) = gesture.peek().clone() else {
                    let hovered = wire_under(state, &scene.peek(), world);
                    if *state.hovered_wire.peek() != hovered {
                        state.hovered_wire.set(hovered);
                    }
                    return;
                };
                // A release the canvas never heard: pressing a card opens the side panel, which
                // can slide under the pointer and take its release. With no button down the press
                // is over, so a card is not dragged along by a pointer that merely passes by.
                if event.held_buttons().is_empty() {
                    gesture.set(None);
                    state.dragging.set(false);
                    state.detaching.set(None);
                    return;
                }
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
                        // Positions snap to the grid: a move inside one step changes nothing, so
                        // the scene is laid out again only when a card lands on a new step.
                        let still = state.draft.peek().as_ref().is_some_and(|draft| {
                            ops.iter().all(|op| match op {
                                FlowEditOp::MoveNode { node, pos } => node_position(&draft.doc, node) == Some(*pos),
                                _ => false,
                            })
                        });
                        if moved && still {
                            return;
                        }
                        let kinds = FlowState::kinds(session);
                        let applied = state.draft.write().as_mut().map(|draft| draft.apply(&ops, &kinds));
                        if let Some(Err(message)) = applied {
                            // A card the file lost while it was held: the drag ends there.
                            gesture.set(None);
                            state.dragging.set(false);
                            refused(session, message);
                            return;
                        }
                        if !moved {
                            state.dragging.set(true);
                        }
                        gesture.set(Some(Gesture::Move { from, node, origins, moved: true, click: None }));
                    }
                    Gesture::Connect { node, port, from, pressed, detach, .. } => {
                        let zoom = state.viewport.peek().zoom;
                        let away = (world.x - pressed.x).hypot(world.y - pressed.y) * zoom >= DRAG_THRESHOLD_PX;
                        if away && detach.is_some() && state.detaching.peek().is_none() {
                            state.detaching.set(detach.clone());
                        }
                        gesture.set(Some(Gesture::Connect { node, port, from, to: world, pressed, detach }));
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
                    // The canvas makes this pan, not the hand: the view stays untouched, so the
                    // card the next run stops at is still brought into sight.
                    Gesture::Move { node, moved: false, click: None, .. } => {
                        uncover(state, &scene.peek(), &node);
                    }
                    Gesture::Move { node, moved: false, click: Some(Click::Pick(item)), .. } => {
                        flow_pick::repick(state, &node, &item);
                    }
                    Gesture::Move { node, moved: false, click: Some(Click::Add), .. } => {
                        flow_pick::add_variable(state, session, workspace, &node);
                    }
                    Gesture::Move { node, moved: false, click: Some(Click::Step(field, up)), .. } => {
                        let now = state
                            .draft
                            .peek()
                            .as_ref()
                            .and_then(|draft| draft.doc.pointer(&format!("/flow/nodes/{node}/config/{field}"))?.as_u64())
                            .unwrap_or(0);
                        let next = stepped(now, up);
                        if next != now {
                            state.edit(session, workspace, vec![FlowEditOp::SetField {
                                node,
                                path: vec![field],
                                value: Value::from(next),
                            }]);
                        }
                    }
                    Gesture::Move { node, moved: false, click: Some(Click::Fold), .. } => {
                        let mut folded = state.folded.write();
                        if !folded.remove(&node) {
                            folded.insert(node);
                        }
                    }
                    Gesture::Connect { node, port, to, detach, .. } => {
                        let zoom = state.viewport.peek().zoom;
                        let detached = state.detaching.take().is_some();
                        let hit = scene.peek().hit(to, zoom);
                        // A wire's end pressed and let go where it was is a press on its card.
                        if let Some(edge) = &detach
                            && !detached
                        {
                            let target = scene.peek().edges.iter().find(|shape| shape.id == *edge).map(|shape| shape.target.clone());
                            if let Some(target) = target {
                                state.select(Selection::Nodes(vec![target]));
                            }
                            return;
                        }
                        let mut ops: Vec<FlowEditOp> = detach
                            .iter()
                            .map(|edge| FlowEditOp::Disconnect { connection: edge.clone() })
                            .collect();
                        if let Some(Hit::Input(target, target_port)) = &hit {
                            let back = detach.as_ref().and_then(|edge| {
                                scene.peek().edges.iter().find(|shape| shape.id == *edge).map(|shape| {
                                    shape.target == *target && shape.target_port == *target_port
                                })
                            });
                            if back == Some(true) {
                                return;
                            }
                        }
                        let kinds = FlowState::kinds(session);
                        let mut picking = None;
                        if let Some((fed, opened)) = flow_pick::feed(state, &kinds, &node, &port, hit) {
                            ops.extend(fed);
                            picking = opened;
                        }
                        if !ops.is_empty() {
                            flow_pick::wire(state, session, workspace, ops, picking);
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
                state.detaching.set(None);
            },
            onpointerleave: move |_| {
                if gesture.peek().is_none() && state.hovered_wire.peek().is_some() {
                    state.hovered_wire.set(None);
                }
            },
            oncontextmenu: move |event: MouseEvent| {
                let client = event.client_coordinates();
                let world = state.viewport.peek().to_world(state.local(Point::new(client.x, client.y)));
                let Some(edge) = wire_under(state, &scene.peek(), world) else {
                    return;
                };
                event.prevent_default();
                state.select(Selection::Edge(edge.clone()));
                wire_menu.set(Some((edge, Anchor::pointer(client.x, client.y))));
            },
            onkeydown: move |event: KeyboardEvent| canvas_key(state, session, workspace, &event),
            div {
                class: "absolute top-0 left-0 origin-top-left",
                // What sits on the flow at screen size undoes the zoom with this.
                style: "transform: translate({viewport.x}px, {viewport.y}px) scale({viewport.zoom}); --unzoom: {1.0 / viewport.zoom}",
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
            PathPicker {}
            UseMenu {}
            if let Some((edge, anchor)) = wire_menu() {
                ContextMenu {
                    anchor,
                    entries: vec![Entry::item("Delete connection", glyph(icons::DELETE, ICON_SIZE, ""), edge).danger()],
                    on_pick: move |connection: String| {
                        state.edit(session, workspace, vec![FlowEditOp::Disconnect { connection }]);
                    },
                    on_dismiss: move |()| wire_menu.set(None),
                }
            }
            if empty {
                div { class: "pointer-events-none absolute inset-0 flex items-center justify-center",
                    div {
                        id: "flow-empty",
                        class: "pointer-events-auto relative flex items-center gap-2",
                        onpointerdown: move |event| event.stop_propagation(),
                        onkeydown: move |event: KeyboardEvent| {
                            if event.key() == Key::Escape && state.popup.peek().is_some() {
                                event.stop_propagation();
                                state.popup.set(None);
                            }
                        },
                        button {
                            id: "flow-empty-block",
                            r#type: "button",
                            class: EMPTY_BLOCK,
                            "aria-haspopup": "menu",
                            "aria-expanded": "{popup == Some(Popup::StartBlocks)}",
                            onclick: move |_| {
                                let open = *state.popup.peek() == Some(Popup::StartBlocks);
                                state.popup.set(if open { None } else { Some(Popup::StartBlocks) });
                            },
                            {glyph(icons::ADD, ICON_SIZE, "")}
                            "Block"
                        }
                        button {
                            id: "flow-empty-request",
                            r#type: "button",
                            class: EMPTY_REQUEST,
                            onclick: move |_| {
                                state.popup.set(None);
                                state.add_request(session, workspace);
                            },
                            "Add a request"
                        }
                        if popup == Some(Popup::StartBlocks) {
                            Blocks { under: true }
                        }
                    }
                }
            }
        }
    }
}

/// The wire a pointer at `world` is on: none under a card, and the one already pointed at while
/// the pointer is on the button at its middle.
fn wire_under(state: FlowState, scene: &Scene, world: Point) -> Option<String> {
    let zoom = state.viewport.peek().zoom;
    // The button stays while the hand is on it, even where it overlaps a card's reach.
    let current = state.hovered_wire.peek().clone();
    let on_button = current
        .as_ref()
        .and_then(|id| scene.edges.iter().find(|edge| edge.id == *id))
        .is_some_and(|edge| {
            let middle = midpoint(&edge.points);
            (middle.x - world.x).hypot(middle.y - world.y) * zoom <= WIRE_BUTTON_REACH
        });
    if on_button {
        return current;
    }
    if scene.hit(world, zoom).is_some() {
        return None;
    }
    scene.wire_at(world, EDGE_HIT / 2.0 / zoom).map(|edge| edge.id.clone())
}

fn canvas_key(mut state: FlowState, session: SessionStore, workspace: WorkspaceStore, event: &KeyboardEvent) {
    // A button, field or list inside the canvas keeps its own keys: Enter presses it,
    // Backspace edits it, arrows move in it. Escape means nothing to them, so it still lets go.
    if event.key() != Key::Escape && !dom::key_on(event, CANVAS_SELECTOR, CARD_SELECTOR) {
        return;
    }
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
            if state.picking.peek().is_some() {
                flow_pick::cancel(state, session, workspace);
            } else if state.popup.peek().is_some() {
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

/// The world layer's contents: edges under cards, the selected card's Input | Output panel over
/// them all. It reads no viewport, so a pan repaints only the transform above it.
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
    let hovered = state.hovered_wire.read().clone();
    let detaching = state.detaching.read().clone();
    let lineage = state.lineage.read();
    let runs = session.flow_runs.read();
    let replayed = state.replayed.read();
    let file = state.node_id.read();
    let pick = state.pick.read();
    let run = shown_run(&runs, &replayed, &pick, &file);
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
    // The panel opens under the one selected card while nothing moves, and stays where pinned.
    let panel = match (&selected, dragging) {
        (Selection::Nodes(nodes), false) if nodes.len() == 1 => Some(nodes[0].clone()),
        _ => state.pinned.read().clone(),
    }
    .filter(|node| scene.node(node).is_some());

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
    let carried = |node: &str, port: &str| {
        look.is_some_and(|look| look.packets.contains_key(&(node.to_owned(), port.to_owned())))
    };
    // By id, so a paint looks each node up once rather than scanning per card and per wire.
    let views: HashMap<&str, &NodeView> = view.nodes.iter().map(|node| (node.id.as_str(), node)).collect();
    let shapes: HashMap<&str, &NodeShape> = scene.nodes.iter().map(|shape| (shape.id.as_str(), shape)).collect();
    let named = |node: &str, port: &str| {
        let source = views.get(node).copied();
        let title = source.map_or_else(|| node.to_owned(), |source| source.title.clone());
        let label = source
            .and_then(|source| source.outputs.iter().find(|candidate| candidate.id == port))
            .map_or_else(|| port.to_owned(), |port| port.label.clone());
        (title, label)
    };
    let kinds = session.flow_kinds.read().clone().unwrap_or_default();
    let tree = workspace.tree.read().clone();
    let found = problems(view, &kinds);
    let problems_of = |id: &str| {
        found
            .iter()
            .filter(|problem| problem.node.as_deref() == Some(id))
            .cloned()
            .collect::<Vec<_>>()
    };

    rsx! {
        svg {
            class: "pointer-events-none absolute overflow-visible",
            style: "left: {left}px; top: {top}px",
            width: "{width}",
            height: "{height}",
            view_box: "{left} {top} {width} {height}",
            for edge in scene.edges.iter().filter(|edge| detaching.as_deref() != Some(edge.id.as_str())) {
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
        // The button that removes a wire sits on its middle while the wire is pointed at or
        // selected; pointing at the button keeps it there.
        for edge in scene.edges.iter().filter(|edge| {
            detaching.is_none()
                && (hovered.as_deref() == Some(edge.id.as_str()) || selected == Selection::Edge(edge.id.clone()))
        }) {
            {
                let at = midpoint(&edge.points);
                rsx! {
                    button {
                        key: "remove-{edge.id}",
                        r#type: "button",
                        class: WIRE_BUTTON,
                        style: "left: {at.x}px; top: {at.y}px; scale: var(--unzoom)",
                        "aria-label": "Delete connection",
                        title: "Delete connection",
                        "data-edge-remove": "{edge.id}",
                        onclick: {
                            let connection = edge.id.clone();
                            move |_| {
                                let mut hovered = state.hovered_wire;
                                hovered.set(None);
                                state.edit(session, workspace, vec![FlowEditOp::Disconnect { connection: connection.clone() }]);
                            }
                        },
                        {glyph(icons::CLOSE, MARK_SIZE, "")}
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
            if let (Some(shape), Some(node)) = (shapes.get(id.as_str()).copied(), views.get(id.as_str()).copied()) {
                {
                    let kind = kinds.iter().find(|kind| kind.reads(&node.type_id));
                    let config = doc.pointer(&format!("/flow/nodes/{id}/config")).cloned().unwrap_or(Value::Null);
                    let mut marks = HashMap::new();
                    for port in &node.inputs {
                        let (lit, from) = wired.get(&(id.as_str(), port.id.as_str())).copied().unwrap_or_default();
                        marks.insert(port.id.clone(), PortMark {
                            joined: from.is_some(),
                            lit,
                            carried: from.is_some_and(|(node, port)| carried(node, port)),
                            from: from.map(|(node, port)| named(node, port)),
                        });
                    }
                    for port in &node.outputs {
                        let wire = wired.get(&(id.as_str(), port.id.as_str())).copied();
                        marks.insert(port.id.clone(), PortMark {
                            joined: wire.is_some(),
                            lit: wire.is_some_and(|(lit, _)| lit),
                            carried: carried(&id, &port.id),
                            from: None,
                        });
                    }
                    let collection = kind
                        .and_then(|kind| Sections::of(kind).request)
                        .and_then(|field| config.get(field.key.as_ref())?.get("path")?.as_str().map(|path| collection_of(&tree, path)))
                        .unwrap_or_default();
                    let (icon, tint) = node_glyph(kind, &config, &tree);
                    let verb = request_verb(kind, &config, &tree);
                    let pointed = referenced(kind, &config, doc);
                    rsx! {
                        Card {
                            key: "{id}",
                            shape: shape.clone(),
                            node: node.clone(),
                            kind: kind.cloned(),
                            config,
                            look: look.and_then(|look| look.nodes.get(&id)).cloned(),
                            skipped: look.and_then(|look| look.nodes.get(&id)).and_then(|look| match &look.phase {
                                Phase::Skipped { because } => Some(because.as_ref().map_or_else(
                                    || SKIPPED_UPSTREAM.to_owned(),
                                    |cause| {
                                        let (title, label) = named(&cause.node, &cause.port);
                                        format!("Skipped: {title} did not take {label}")
                                    },
                                )),
                                _ => None,
                            }),
                            reads: look.and_then(|look| look.reads.get(&id)).cloned(),
                            gathered: gathered(kind, look, &id),
                            referenced: pointed,
                            previews: previews(kind, look, &id, &node.outputs),
                            problems: problems_of(&id),
                            taken: match (run, shape.plan.form) {
                                (Some(run), Form::Sink) => look
                                    .and_then(|look| look.taken.get(&id))
                                    .into_iter()
                                    .flatten()
                                    .map(|packet| packet_shown(session, workspace, run, packet))
                                    .collect(),
                                _ => Vec::new(),
                            },
                            ran: look.is_some(),
                            ended: look.is_some() && !live,
                            now,
                            selected: selected.has(&id),
                            dragging: dragging && selected.has(&id),
                            dim: lineage.as_ref().is_some_and(|lineage: &Lineage| !lineage.nodes.contains(&id)),
                            marks,
                            collection,
                            verb,
                            icon,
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
                        style: "left: {x}px; top: {y}px; width: {TASK_WIDTH}px",
                        "data-ghost": "{ghost}",
                        "{ghost}"
                    }
                }
            }
        }
        if let Some(node) = panel {
            for node in std::iter::once(node) {
                IoPanel { key: "{node}", node }
            }
        }
    }
}

/// A port's wires: whether one is lit, and the output that feeds an input.
type Wired<'a> = (bool, Option<(&'a str, &'a str)>);

/// One port as its row and handle draw it.
#[derive(Debug, Clone, PartialEq, Default)]
struct PortMark {
    joined: bool,
    lit: bool,
    /// A packet went through it in the run on show: its type mark gets the data dot.
    carried: bool,
    /// What feeds an input: the source card's title and its port's label.
    from: Option<(String, String)>,
}

/// The mark after a data port's label: what its packet holds, as the descriptor knows it.
fn shape_mark(shape: ValueShape) -> &'static str {
    match shape {
        ValueShape::Object => "()",
        ValueShape::List => "[]",
        ValueShape::Text => "Aa",
        ValueShape::Number => "123",
        ValueShape::Any => "?",
    }
}

/// The descriptor's port a port id came from, fixed or grown from a config list, and the list
/// item it was grown from.
fn grown_from<'a>(
    kind: &'a KindDescriptor,
    config: &'a Value,
    port: &str,
) -> Option<(&'a DynamicPorts, Option<(&'a str, &'a Value)>)> {
    kind.dynamic_ports.iter().find_map(|ports| {
        let id = port.strip_prefix(ports.prefix.as_ref())?;
        let item = match &ports.source {
            PortSource::ConfigList { list, .. } => config
                .get(list.as_ref())
                .and_then(Value::as_array)
                .and_then(|items| {
                    items
                        .iter()
                        .find(|item| item.get("id").and_then(Value::as_str) == Some(id))
                })
                .map(|item| (list.as_ref(), item)),
            _ => None,
        };
        Some((ports, item))
    })
}

/// What a port's packet holds: its spec's shape, a grown port's item's own type, or the shape
/// its list gives every item.
fn shape_of(kind: Option<&KindDescriptor>, config: &Value, port: &str) -> ValueShape {
    let Some(kind) = kind else {
        return ValueShape::Any;
    };
    if let Some(spec) = kind
        .inputs
        .iter()
        .chain(kind.outputs.iter())
        .find(|spec| spec.id == port)
    {
        return spec.shape;
    }
    match grown_from(kind, config, port) {
        Some((ports, item)) => item
            .and_then(|(_, item)| item.pointer("/typeDef/type"))
            .and_then(Value::as_str)
            .and_then(ValueShape::of_type)
            .unwrap_or(ports.shape),
        None => ValueShape::Any,
    }
}

/// The expression behind an output grown from a list of cases, as Condition's: its row says
/// what sends a packet out of it.
fn case_code(kind: Option<&KindDescriptor>, config: &Value, port: &str) -> Option<String> {
    let kind = kind?;
    let (_, (list, item)) = grown_from(kind, config, port).and_then(|(ports, item)| Some((ports, item?)))?;
    let field = kind.fields.iter().find(|field| field.key == list)?;
    let FieldKind::CodeList { code, .. } = &field.kind else {
        return None;
    };
    item.get(code.as_ref())
        .and_then(Value::as_str)
        .filter(|code| !code.trim().is_empty())
        .map(str::to_owned)
}

/// A variable's key looks like it holds a secret, so its inline value is masked.
fn secret(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    SECRET_WORDS.iter().any(|word| key.contains(word))
}

/// A port's label as a row writes it: a trigger with the signal glyph before it, a data port
/// with its type mark after it, the mark dotted when a packet went through.
fn port_label(port: &PortView, shape: ValueShape, carried: bool) -> Element {
    if port.role == PortRole::Trigger {
        return rsx! {
            span { class: "flex min-w-0 items-center gap-1.5",
                {glyph(icons::SIGNAL, MARK_SIZE, "shrink-0 text-glyph")}
                span { class: "truncate", "{port.label}" }
            }
        };
    }
    rsx! {
        span { class: "flex min-w-0 items-center gap-1.5",
            span { class: "truncate", "{port.label}" }
            {type_mark(shape, carried)}
        }
    }
}

fn type_mark(shape: ValueShape, carried: bool) -> Element {
    rsx! {
        span { class: TYPE_MARK, "data-carried": "{carried}",
            "{shape_mark(shape)}"
            if carried {
                span { class: DATA_DOT }
            }
        }
    }
}

/// How many items a loop's close gathered: the count its trigger output carried last.
/// What a data block sent on each output in the run on show: its card writes it on the row.
fn previews(
    kind: Option<&KindDescriptor>,
    look: Option<&Look>,
    id: &str,
    outputs: &[PortView],
) -> Vec<(String, String)> {
    let (Some(_), Some(look)) = (kind.filter(|kind| kind.group == PaletteGroup::Data), look) else {
        return Vec::new();
    };
    outputs
        .iter()
        .filter_map(|port| {
            let preview = look.packets.get(&(id.to_owned(), port.id.clone()))?;
            Some((port.id.clone(), preview.clone()))
        })
        .collect()
}

/// The name of what a block's summary field points at: the Create Variable block a Get Variable
/// reads, the configuration a Get Configuration reads.
fn referenced(kind: Option<&KindDescriptor>, config: &Value, doc: &Value) -> Option<String> {
    let field = Sections::of(kind?).summary_in(config)?;
    let value = config.get(field.key.as_ref())?.as_str()?;
    match &field.kind {
        FieldKind::NodeRef { of, .. } => named_nodes(doc, of)
            .into_iter()
            .find(|(id, _)| id == value)
            .map(|(_, name)| name),
        FieldKind::ConfigRef => {
            let id = value.strip_prefix(GLOBAL_PREFIX).unwrap_or(value);
            configurations(doc)
                .into_iter()
                .find(|(config, _)| config == id)
                .map(|(_, name)| name)
        }
        _ => None,
    }
}

fn gathered(kind: Option<&KindDescriptor>, look: Option<&Look>, id: &str) -> Option<usize> {
    let kind = kind.filter(|kind| kind.role == Role::LoopClose)?;
    let port = kind.outputs.iter().find(|port| port.role == PortRole::Trigger)?;
    look?.packets.get(&(id.to_owned(), port.id.to_string()))?.parse().ok()
}

/// One node card, drawn from its kind's descriptor and the run on show alone, the way Postman
/// draws a block: a header band, the request it sends in an inset box, the error a failed
/// firing ended with, rows where inputs and outputs share a line, its variables, and for a sink
/// the value it was given. Every other field lives in the side panel's Config tab.
#[component]
fn Card(
    shape: NodeShape,
    node: NodeView,
    kind: Option<KindDescriptor>,
    config: Value,
    look: Option<NodeLook>,
    /// Why the shown run skipped this node, when it did: the branch upstream it was not on.
    skipped: Option<String>,
    /// What the shown run's latest firing read on each input: a variable row previews it.
    reads: Option<Reads>,
    /// How many items a loop's close gathered on its latest firing: its header says so.
    gathered: Option<usize>,
    /// The name of the block or configuration the summary field points at.
    referenced: Option<String>,
    /// What a data block sent on each output in the run on show.
    previews: Vec<(String, String)>,
    /// What keeps this block from running: its header and the ports they are about say so.
    problems: Vec<Problem>,
    taken: Vec<Shown>,
    ran: bool,
    ended: bool,
    now: f64,
    selected: bool,
    dragging: bool,
    dim: bool,
    marks: HashMap<String, PortMark>,
    collection: String,
    verb: Option<(String, &'static str)>,
    icon: &'static str,
    tint: &'static str,
) -> Element {
    let state = use_context::<FlowState>();
    let id = node.id.clone();
    let layout = shape.layout;
    let plan = &shape.plan;
    let rect = shape.rect;
    let entry = plan.form == Form::Entry;
    // Title and labels start where every card's title does, an entry's past its stripe.
    let inset = format!(
        "padding-left: {}px; padding-right: {CARD_PAD}px",
        plan.form.content_left()
    );
    let rows_inset = if entry {
        format!("padding-left: {}px", plan.form.content_left())
    } else {
        String::new()
    };
    let summary = look.as_ref().and_then(|look| look.summary.as_ref());
    let failed = summary.is_some_and(|summary| summary.failed);
    // A node still waiting when its run ended never fired either.
    let fired = look
        .as_ref()
        .is_some_and(|look| look.summary.is_some() || matches!(look.phase, Phase::Running { .. } | Phase::Done { .. }));
    let never = ran && skipped.is_none() && (look.is_none() || (ended && !fired));
    let state_name = match look.as_ref().map(|look| &look.phase) {
        _ if failed => "failed",
        _ if skipped.is_some() => "skipped",
        Some(Phase::Running { .. }) => "running",
        Some(Phase::Waiting { .. }) => "waiting",
        Some(Phase::Done { .. }) => "done",
        _ => "idle",
    };
    let sections = kind.as_ref().map(Sections::of).unwrap_or_default();
    let reading = kind.as_ref().and_then(Reading::of);
    let port_view = |port: &str| {
        node.inputs
            .iter()
            .chain(node.outputs.iter())
            .find(|candidate| candidate.id == port)
    };
    let label_of = |port: &str| port_view(port).map_or_else(|| port.to_owned(), |port| port.label.clone());
    let mark = |port: &str| marks.get(port).cloned().unwrap_or_default();
    // An input nothing is wired to while the block needs one: its label and handle say so.
    let missing = |port: &str| {
        problems
            .iter()
            .find(|problem| problem.concern == Concern::Input(port.to_owned()))
            .map(Problem::said)
    };
    let troubled = (!problems.is_empty()).then(|| problems.iter().map(Problem::said).collect::<Vec<_>>().join("\n"));
    let status = match look.as_ref() {
        _ if let Some(why) = &skipped => {
            rsx! { span { class: "shrink-0 text-xs text-ink-faint", title: "{why}", "data-skipped": "{id}", "skipped" } }
        }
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
            let verdict = match gathered {
                Some(count) if !summary.failed => plural(count, "item"),
                _ => summary.verdict.clone(),
            };
            rsx! {
                span { class: "shrink-0 text-xs text-ink-dim tabular-nums",
                    b { class: "font-semibold {tone}", "data-gathered": gathered.map(|_| id.clone()), "{verdict}" }
                    " · {summary.took}"
                }
            }
        }
        _ => rsx! {},
    };
    // A firing inside a loop says which pass it ran for, the way `[3/10]` ends its log line.
    let pass = look
        .as_ref()
        .filter(|_| skipped.is_none() && !never)
        .and_then(|look| look.pass.clone())
        .map(|pass| {
            rsx! {
                span { class: "shrink-0 rounded-sm bg-control px-1 font-mono text-2xs text-ink-dim tabular-nums", title: "Loop pass", "data-pass": "{id}", "{pass}" }
            }
        });
    // A sink with a choice of how it shows its value puts that choice where the status goes,
    // the way Postman's display block reads `Response (Auto)`.
    // So does a script's language, the way Postman's Evaluate block reads `TypeScript`.
    let choice = |field: &FieldSpec| {
        let current = chosen(field, &config);
        let label = option_label(field, &current).unwrap_or_else(|| capitalised(&current));
        (field.key.to_string(), label)
    };
    let mode = match (plan.form, sections.language) {
        (Form::Sink, _) => kind
            .as_ref()
            .and_then(|kind| {
                kind.fields
                    .iter()
                    .find(|field| matches!(field.kind, FieldKind::Choice { .. }))
            })
            .map(choice),
        // Once a run is on show, the header says how the block's firing went instead.
        (_, Some(field)) if !ran => Some(choice(field)),
        _ => None,
    };
    let edge_class = if selected {
        "border-2 border-accent"
    } else if failed {
        "border border-danger"
    } else if !node.known {
        "border border-dashed border-line-strong"
    } else {
        "border border-node-border"
    };
    let title = if node.known {
        node.title.clone()
    } else {
        node.type_id.clone()
    };
    let error = summary.and_then(|summary| summary.error.clone());
    let opens = sections
        .request
        .and_then(|field| config.get(field.key.as_ref())?.get("path")?.as_str())
        .filter(|path| !path.is_empty())
        .map(str::to_owned);
    let line = sections.summary_in(&config).map(|field| {
        let value = config.get(field.key.as_ref());
        match field.kind {
            FieldKind::Code { .. } => {
                let (lines, more) = code_lines(value.and_then(Value::as_str).unwrap_or_default());
                Line::Code {
                    key: field.key.to_string(),
                    lines,
                    more,
                }
            }
            FieldKind::Schema => {
                let (keys, more) = schema_keys(value.unwrap_or(&Value::Null));
                Line::Schema {
                    key: field.key.to_string(),
                    keys,
                    more,
                }
            }
            FieldKind::RequestRef => {
                let text = |key: &str| {
                    value
                        .and_then(|value| value.get(key))
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned()
                };
                Line::Request {
                    key: field.key.to_string(),
                    path: text("path"),
                    name: text("name"),
                }
            }
            FieldKind::Duration => Line::Duration {
                key: field.key.to_string(),
                label: field.label.to_string(),
                ms: value.and_then(Value::as_u64),
            },
            // A data block's own value is typed on its card.
            FieldKind::Text | FieldKind::Number | FieldKind::Bool | FieldKind::Date | FieldKind::DateTime
                if kind.as_ref().is_some_and(|kind| kind.group == PaletteGroup::Data) =>
            {
                Line::Literal {
                    key: field.key.to_string(),
                    label: field.label.to_string(),
                    kind: field.kind.clone(),
                    value: value.cloned().unwrap_or(Value::Null),
                }
            }
            FieldKind::NodeRef { .. } | FieldKind::ConfigRef => Line::Field {
                key: field.key.to_string(),
                label: field.label.to_string(),
                text: referenced
                    .clone()
                    .unwrap_or_else(|| format!("Select a {}", field.label.to_lowercase())),
            },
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
    let faded = dim || never || skipped.is_some();
    let opacity = if faded { FADED } else { "" };
    let title_ink = if faded { "text-ink-dim" } else { "text-ink" };
    let header_class = if ran {
        HEADER.to_owned()
    } else {
        format!("{HEADER} {HEADER_EDITING}")
    };
    let list_noun = sections
        .list
        .map_or_else(|| VARIABLES.to_owned(), |field| field.label.to_lowercase());
    let list_noun = match list_noun.strip_suffix('s') {
        Some(one) if plan.list.len() == 1 => one.to_owned(),
        _ => list_noun,
    };
    let folded = plan.folded;
    // Rows of shared ports: an input on the left, an output on the right.
    let rows = (0..layout.rows)
        .map(|index| (plan.left.get(index).cloned(), plan.right.get(index).cloned()))
        .collect::<Vec<_>>();
    let value = sink_value(&taken, plan, &label_of);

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
            if entry {
                span { class: STRIPE, style: "width: {STRIPE_WIDTH}px", "data-stripe": "{id}" }
                div { class: ENTRY_TITLE, style: "height: {layout.header}px; {inset}", "data-head": "{id}",
                    span { class: "min-w-0 flex-1 truncate text-card font-semibold {title_ink}", "data-title": "{id}", "{title}" }
                    {status}
                }
            } else {
                div { class: header_class, style: "height: {layout.header}px; {inset}", "data-head": "{id}",
                    {glyph(icon, GLYPH_SIZE, &format!("shrink-0 {tint}"))}
                    if node.known {
                        span { class: "min-w-0 flex-1 truncate text-card font-semibold {title_ink}", "data-title": "{id}", "{title}" }
                    } else {
                        span { class: "min-w-0 flex-1 truncate font-mono text-xs text-ink-dim", "{title}" }
                    }
                    if let Some(why) = &troubled {
                        span { class: "flex shrink-0 text-warn", title: "{why}", "data-problem": "{id}",
                            {glyph(icons::WARNING_FILL, MARK_SIZE, "")}
                        }
                    }
                    if let Some((key, current)) = mode {
                        button {
                            r#type: "button",
                            tabindex: "-1",
                            class: MODE,
                            "data-open-field": "{key}",
                            "data-mode": "{current}",
                            "{current}"
                            {glyph(icons::CARET_DOWN, MARK_SIZE, "shrink-0 text-glyph")}
                        }
                    } else {
                        {pass}
                        {status}
                    }
                }
            }
            if let (Some(top), Some(line)) = (layout.request, line) {
                match line {
                    // An empty box picks the request in the side panel; a picked one opens it.
                    Line::Request { key, path, name } if path.is_empty() => rsx! {
                        button {
                            r#type: "button",
                            tabindex: "-1",
                            class: REQUEST_BOX,
                            style: "top: {top}px; height: {layout.request_height}px",
                            title: "{NO_REQUEST}",
                            "data-open-field": "{key}",
                            "data-pick-request": "{id}",
                            span { class: "w-full truncate text-xs text-ink-faint", "{name}" }
                            span { class: "truncate text-xs text-ink-dim", "{NO_REQUEST}" }
                        }
                    },
                    Line::Request { path, name, .. } => rsx! {
                        button {
                            r#type: "button",
                            tabindex: "-1",
                            class: REQUEST_BOX,
                            style: "top: {top}px; height: {layout.request_height}px",
                            title: "Open the request",
                            "data-open-request": "{path}",
                            span { class: "w-full truncate text-xs text-ink-faint", "{collection}" }
                            span { class: "flex w-full min-w-0 items-baseline gap-1.5",
                                if let Some((verb, class)) = &verb {
                                    span { class: "shrink-0 font-mono text-2xs font-semibold {class}", "{verb}" }
                                }
                                span { class: "min-w-0 truncate text-xs text-ink", "{name}" }
                            }
                        }
                    },
                    Line::Field { key, label, text } => rsx! {
                        button {
                            r#type: "button",
                            tabindex: "-1",
                            class: REQUEST_BOX,
                            style: "top: {top}px; height: {layout.request_height}px",
                            "data-open-field": "{key}",
                            span { class: "w-full truncate text-xs text-ink-faint", "{label}" }
                            span { class: "w-full truncate font-mono text-2xs text-ink", "{text}" }
                        }
                    },
                    Line::Code { key, lines, more } => rsx! {
                        button {
                            r#type: "button",
                            tabindex: "-1",
                            class: CODE_BOX,
                            style: "top: {top}px; height: {layout.request_height}px; line-height: {layout.code_line}px",
                            title: "Edit in the side panel",
                            "data-open-field": "{key}",
                            "data-code": "{id}",
                            if lines.is_empty() {
                                span { class: "font-sans text-xs text-ink-faint", "{NO_CODE}" }
                            }
                            for (index, text) in lines.iter().enumerate() {
                                span { key: "{index}", class: "block truncate", "{text}" }
                            }
                            if more {
                                span { class: "absolute right-2 bottom-1 font-sans text-ink-faint", "…" }
                            }
                        }
                    },
                    Line::Schema { key, keys, more } => rsx! {
                        button {
                            r#type: "button",
                            tabindex: "-1",
                            class: CODE_BOX,
                            style: "top: {top}px; height: {layout.request_height}px; line-height: {layout.code_line}px",
                            title: "Edit in the side panel",
                            "data-open-field": "{key}",
                            "data-schema": "{id}",
                            for (index, (name, kind)) in keys.iter().enumerate() {
                                span { key: "{index}", class: "flex min-w-0 gap-2", "data-schema-key": "{name}",
                                    span { class: "min-w-0 truncate", "{name}" }
                                    span { class: "ml-auto shrink-0 text-ink-faint", "{kind}" }
                                }
                            }
                            span { class: "flex font-sans text-xs text-accent",
                                span { class: "flex-1", "{EDIT_SCHEMA}" }
                                if more {
                                    span { class: "text-ink-faint", "…" }
                                }
                            }
                        }
                    },
                    Line::Literal { key, label, kind, value } => rsx! {
                        LiteralField {
                            node: id.clone(),
                            field: key,
                            label,
                            kind,
                            value,
                            style: format!("top: {top}px; height: {}px", layout.request_height),
                        }
                    },
                    Line::Duration { key, label, ms } => rsx! {
                        div {
                            class: DURATION_BOX,
                            style: "top: {top}px; height: {layout.request_height}px",
                            span { class: "flex min-w-0 flex-1 flex-col gap-0.5 self-stretch justify-center", "data-open-field": "{key}",
                                span { class: "w-full truncate text-xs text-ink-faint", "{label}" }
                                span { class: "w-full truncate text-xs text-ink tabular-nums", "data-duration": "{id}",
                                    {ms.map_or_else(|| "not set".to_owned(), |ms| duration(ms as f64))}
                                }
                            }
                            span { class: "flex shrink-0 items-center gap-0.5",
                                button {
                                    r#type: "button",
                                    tabindex: "-1",
                                    class: STEPPER,
                                    title: "Shorter",
                                    "aria-label": "Shorter",
                                    disabled: ms.unwrap_or(0) == 0,
                                    "data-step": "{key} down",
                                    {glyph(icons::MINUS, MARK_SIZE, "")}
                                }
                                button {
                                    r#type: "button",
                                    tabindex: "-1",
                                    class: STEPPER,
                                    title: "Longer",
                                    "aria-label": "Longer",
                                    "data-step": "{key} up",
                                    {glyph(icons::ADD, MARK_SIZE, "")}
                                }
                            }
                        }
                    },
                }
            }
            if let (Some(top), Some(error)) = (layout.error, error) {
                div { class: ERROR_LINE, style: "top: {top}px; height: {layout.error_height}px", "data-error": "{id}",
                    if let Some(path) = &opens {
                        span { class: "min-w-0 flex-1 truncate text-danger", title: "{error}\n{ERROR_NEXT}", "{error}" }
                        button {
                            r#type: "button",
                            tabindex: "-1",
                            class: ERROR_ACTION,
                            title: "{ERROR_NEXT}",
                            "data-open-request": "{path}",
                            "data-error-open": "{id}",
                            "Open request"
                        }
                    } else {
                        span { class: "min-w-0 flex-1 truncate text-danger", title: "{error}", "{error}" }
                    }
                }
            }
            for (index, (left, right)) in rows.into_iter().enumerate() {
                div {
                    key: "row-{index}",
                    class: PORT_ROW,
                    style: "top: {layout.ports + layout.port * index as f64}px; height: {layout.port}px; {rows_inset}",
                    {
                        // A case's row also says its expression, in what room its labels leave.
                        let code = right.as_deref().and_then(|port| case_code(kind.as_ref(), &config, port));
                        // A data block's row says what it sent, once a run is on show.
                        let preview = right
                            .as_deref()
                            .and_then(|port| previews.iter().find(|(id, _)| id == port))
                            .map(|(_, preview)| preview.clone());
                        let label_box = if code.is_some() || preview.is_some() { CASE_LABEL } else { "contents" };
                        rsx! {
                            if let Some(port) = left.as_deref().and_then(port_view) {
                                if let Some(why) = missing(&port.id) {
                                    span {
                                        class: if label_box == "contents" { "flex min-w-0 text-warn" } else { "{label_box} text-warn" },
                                        title: "{why}",
                                        "data-missing": "{port.id}",
                                        {port_label(port, shape_of(kind.as_ref(), &config, &port.id), mark(&port.id).carried)}
                                    }
                                } else {
                                    span { class: label_box,
                                        {port_label(port, shape_of(kind.as_ref(), &config, &port.id), mark(&port.id).carried)}
                                    }
                                }
                            }
                            if let Some(code) = code {
                                span { class: CASE_CODE, title: "{code}", "data-case": "{right.as_deref().unwrap_or_default()}", "{one_line(&code)}" }
                            } else if let Some(preview) = preview {
                                span { class: CASE_CODE, title: "{preview}", "data-preview": "{right.as_deref().unwrap_or_default()}", "{one_line(&preview)}" }
                            } else {
                                span { class: "flex-1" }
                            }
                            if let Some(port) = right.as_deref().and_then(port_view) {
                                span { class: label_box,
                                    {port_label(port, shape_of(kind.as_ref(), &config, &port.id), mark(&port.id).carried)}
                                }
                            }
                        }
                    }
                }
            }
            if let Some(top) = layout.fold {
                button {
                    r#type: "button",
                    tabindex: "-1",
                    class: FOLD,
                    style: "top: {top}px; height: {layout.fold_height}px",
                    "aria-expanded": "{!folded}",
                    "data-fold": "{id}",
                    {glyph(icons::CARET_RIGHT, MARK_SIZE, if folded { "shrink-0 text-glyph" } else { "shrink-0 rotate-90 text-glyph" })}
                    "{plan.list.len()} {list_noun}"
                }
            }
            if !(folded && layout.fold.is_some()) {
                for (index, port) in plan.list.iter().enumerate() {
                    if let Some(view) = port_view(port) {
                        {
                            let top = layout.list + layout.item * index as f64;
                            let shape = shape_of(kind.as_ref(), &config, port);
                            let mark = mark(port);
                            let item = kind.as_ref().and_then(|kind| grown_from(kind, &config, port)).and_then(|(_, item)| item);
                            let held = item
                                .and_then(|(_, item)| item.get("value"))
                                .and_then(Value::as_str)
                                .filter(|path| !path.is_empty() && mark.joined)
                                .map(str::to_owned);
                            // A kind whose variables read a path: a reading one shows its path as
                            // a chip that reopens the picker, one that holds its value `= value`.
                            let entry = reading.and_then(|reading| {
                                let item = reading.id_of(port)?;
                                let entry = reading.entry(&config, item)?;
                                Some((item.to_owned(), reading.reads(&entry), reading.value(&entry)))
                            });
                            // After a run a wired row says what its firing read, beside its
                            // chip; while editing it says nothing.
                            let read = reads
                                .as_ref()
                                .filter(|_| mark.joined && !plan.list_outputs && reading.is_some())
                                .and_then(|reads| reads.of(port))
                                .map(|read| match read {
                                    Read::Value(value) => (one_line(&value.preview), value.preview, false),
                                    Read::Miss(miss) => (NOTHING_THERE.to_owned(), miss, true),
                                    Read::Unresolved => (NOT_RESOLVED.to_owned(), NOT_RESOLVED.to_owned(), false),
                                });
                            rsx! {
                                div {
                                    key: "item-{port}",
                                    class: ITEM_ROW,
                                    style: "top: {top}px; height: {layout.item}px; {rows_inset}",
                                    "data-item": "{port}",
                                    if let Some(why) = missing(port) {
                                        span { class: "min-w-0 shrink truncate text-warn", title: "{why}", "data-label": "{port}", "data-missing": "{port}", "{view.label}" }
                                    } else if reading.and_then(|reading| reading.used(port)).is_some() && !mark.joined {
                                        span { class: "min-w-0 shrink truncate text-ink-dim", title: "{FROM_ENVIRONMENT}", "data-label": "{port}", "data-used": "{port}", "{view.label}" }
                                    } else {
                                        span { class: "min-w-0 shrink truncate text-ink-dim", "data-label": "{port}", "{view.label}" }
                                    }
                                    if let Some((text, full, miss)) = read {
                                        span {
                                            class: if miss { READ_MISS } else { READ_VALUE },
                                            title: "{full}",
                                            "data-read": "{port}",
                                            "{text}"
                                        }
                                    } else {
                                        span { class: "flex-1" }
                                    }
                                    if plan.list_outputs {
                                        {type_mark(shape, mark.carried)}
                                    } else if let Some((item, true, path)) = entry.clone() {
                                        button {
                                            r#type: "button",
                                            tabindex: "-1",
                                            class: PICK_CHIP,
                                            title: if path.is_empty() { "Pick what it reads" } else { "Read from {path}" },
                                            "data-chip": "path",
                                            "data-pick-path": "{item}",
                                            {glyph(icons::TARGET, MARK_SIZE, "shrink-0 text-glyph")}
                                            if path.is_empty() {
                                                span { class: "min-w-0 truncate text-ink-faint",
                                                    if mark.joined { "{WHOLE_VALUE}" } else { "{NO_PATH}" }
                                                }
                                            } else {
                                                span { class: "min-w-0 truncate font-mono text-2xs text-ink", "{path}" }
                                            }
                                            {type_mark(shape, mark.carried)}
                                        }
                                    } else if let Some(path) = held {
                                        span { class: CHIP, title: "Read from {path}", "data-chip": "path",
                                            {glyph(icons::TARGET, MARK_SIZE, "shrink-0 text-glyph")}
                                            span { class: "min-w-0 truncate font-mono text-2xs text-ink", "{path}" }
                                            {type_mark(shape, mark.carried)}
                                        }
                                    } else if let Some((source, label)) = &mark.from {
                                        span { class: CHIP, "data-chip": "source",
                                            span { class: "min-w-0 truncate text-ink-faint", "{source}" }
                                            span { class: "min-w-0 truncate text-ink", "{label}" }
                                        }
                                    } else if let Some((list, item)) = item {
                                        if entry.is_some() {
                                            span { class: "shrink-0 font-mono text-ink-faint", "=" }
                                        }
                                        InlineValue {
                                            node: id.clone(),
                                            list: list.to_owned(),
                                            item: item.get("id").and_then(Value::as_str).unwrap_or_default().to_owned(),
                                            value: item.get("value").and_then(Value::as_str).unwrap_or_default().to_owned(),
                                            mark: shape_mark(shape),
                                            masked: secret(&view.label),
                                            label: view.label.clone(),
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if let Some(top) = layout.add {
                button {
                    r#type: "button",
                    tabindex: "-1",
                    class: ADD_ROW,
                    style: "top: {top}px; height: {layout.port}px",
                    "data-add-variable": "{id}",
                    {glyph(icons::ADD, MARK_SIZE, "shrink-0")}
                    "Add variable"
                }
            }
            if let Some(top) = layout.body {
                div { class: BODY, style: "top: {top}px; height: {layout.body_height}px", "data-body": "{id}",
                    match value {
                        Some(value) => rsx! { SinkValue { value } },
                        None => rsx! { p { class: "text-xs text-ink-faint", "{NONE_VALUE}" } },
                    }
                }
            }
            for port in plan.title.iter() {
                Handle {
                    key: "title-{port}",
                    port: port.clone(),
                    label: label_of(port),
                    side: PortSide::Output,
                    centre: layout.header / 2.0,
                    joined: mark(port).joined,
                    lit: mark(port).lit,
                }
            }
            for (index, port) in plan.left.iter().enumerate() {
                Handle {
                    key: "in-{port}",
                    port: port.clone(),
                    label: label_of(port),
                    side: PortSide::Input,
                    centre: layout.port_centre(index),
                    joined: mark(port).joined,
                    lit: mark(port).lit,
                    missing: missing(port),
                }
            }
            for (index, port) in plan.right.iter().enumerate() {
                Handle {
                    key: "out-{port}",
                    port: port.clone(),
                    label: label_of(port),
                    side: PortSide::Output,
                    centre: layout.port_centre(index),
                    joined: mark(port).joined,
                    lit: mark(port).lit,
                }
            }
            for (index, port) in plan.list.iter().enumerate() {
                Handle {
                    key: "list-{port}",
                    port: port.clone(),
                    label: label_of(port),
                    side: if plan.list_outputs { PortSide::Output } else { PortSide::Input },
                    centre: layout.item_centre(index, folded),
                    joined: mark(port).joined,
                    lit: mark(port).lit,
                    missing: missing(port),
                }
            }
            span { class: "{NODE_EDGE} {edge_class}" }
        }
    }
}

fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// What a sink's card shows: the one value it took, or each it took under its port's label.
fn sink_value(taken: &[Shown], plan: &Plan, label_of: &dyn Fn(&str) -> String) -> Option<Value> {
    match taken {
        [] => None,
        [one] => Some(one.json()),
        many => {
            let ports = plan.left.iter().chain(plan.list.iter()).collect::<Vec<_>>();
            if ports.len() == many.len() {
                Some(Value::Object(
                    ports
                        .iter()
                        .zip(many)
                        .map(|(port, shown)| (label_of(port), shown.json()))
                        .collect(),
                ))
            } else {
                Some(Value::Array(many.iter().map(Shown::json).collect()))
            }
        }
    }
}

/// A sink's value: a response's status as a chip with its reason, then its body (or the whole
/// value) as a tree.
#[component]
fn SinkValue(value: Value) -> Element {
    let status = value.get("status").and_then(Value::as_u64);
    let reason = value
        .get("statusText")
        .or_else(|| value.get("reason"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let errors = validation_errors(&value);
    let shown = match (status, value.get("body"), &errors) {
        (Some(_), Some(body), _) => body.clone(),
        (_, _, Some(_)) => value.get("data").cloned().unwrap_or_default(),
        _ => value.clone(),
    };
    rsx! {
        // What Validate's Fail port sent reads as its errors first, then the data they are about.
        if let Some(errors) = errors {
            ul { class: "mb-1.5 flex flex-col gap-0.5", "data-validation": "{errors.len()}",
                for (index, error) in errors.iter().enumerate() {
                    li { key: "{index}", class: "truncate font-mono text-2xs text-danger", title: "{error}", "{error}" }
                }
            }
        }
        if let Some(code) = status {
            div { class: "mb-1.5 flex items-center gap-2",
                span {
                    class: if code < HTTP_FAILURE { "{CHIP_STATUS} border-ok text-ok" } else { "{CHIP_STATUS} border-danger text-danger" },
                    "data-status": "{code}",
                    "{code}"
                }
                span { class: "truncate text-xs text-ink-dim", "{reason}" }
            }
        }
        JsonNode { name: None, value: shown, depth: 0 }
    }
}

/// An unwired variable's value, typed on the card: `Aa | value`, masked when its key looks
/// secret. A change rewrites the list it belongs to, so undo puts the old list back.
#[component]
fn InlineValue(
    node: String,
    list: String,
    item: String,
    value: String,
    mark: &'static str,
    masked: bool,
    label: String,
) -> Element {
    let state = use_context::<FlowState>();
    let session = use_context::<SessionStore>();
    let workspace = use_context::<WorkspaceStore>();
    rsx! {
        label { class: INLINE,
            onpointerdown: move |event| event.stop_propagation(),
            onkeydown: move |event| event.stop_propagation(),
            span { class: "shrink-0 border-r border-line px-1.5 font-mono text-2xs text-ink-faint", "{mark}" }
            input {
                class: "h-full min-w-0 flex-1 bg-transparent px-1.5 font-mono text-2xs text-ink outline-none placeholder:text-ink-faint",
                r#type: if masked { "password" } else { "text" },
                "aria-label": "{label}",
                placeholder: "value",
                value: "{value}",
                "data-inline": "{item}",
                onchange: move |event| {
                    let text = event.value();
                    let draft = state.draft.peek();
                    let Some(items) = draft
                        .as_ref()
                        .and_then(|draft| draft.doc.pointer(&format!("/flow/nodes/{node}/config/{list}")))
                        .and_then(Value::as_array)
                        .cloned()
                    else {
                        return;
                    };
                    drop(draft);
                    let items = items
                        .into_iter()
                        .map(|mut entry| {
                            if entry.get("id").and_then(Value::as_str) == Some(item.as_str())
                                && let Some(entry) = entry.as_object_mut()
                            {
                                entry.insert("value".to_owned(), Value::String(text.clone()));
                            }
                            entry
                        })
                        .collect();
                    state.edit(session, workspace, vec![FlowEditOp::SetField {
                        node: node.clone(),
                        path: vec![list.clone()],
                        value: Value::Array(items),
                    }]);
                },
            }
        }
    }
}

/// A data block's own value on its card: text, a number with a stepper, a switch, or a date,
/// written as the inspector would write it. Pointer and keys stay with the field, not the canvas.
#[component]
fn LiteralField(node: String, field: String, label: String, kind: FieldKind, value: Value, style: String) -> Element {
    let state = use_context::<FlowState>();
    let session = use_context::<SessionStore>();
    let workspace = use_context::<WorkspaceStore>();
    let set = {
        let (node, field) = (node.clone(), field.clone());
        move |value: Value| {
            state.edit(
                session,
                workspace,
                vec![FlowEditOp::SetField {
                    node: node.clone(),
                    path: vec![field.clone()],
                    value,
                }],
            );
        }
    };
    let text = match &value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    };
    let editor = match kind {
        FieldKind::Bool => {
            let on = value.as_bool().unwrap_or_else(|| text == "true");
            rsx! {
                button {
                    r#type: "button",
                    role: "switch",
                    class: SWITCH,
                    "aria-checked": "{on}",
                    "aria-label": "{label}",
                    "data-literal": "{node}",
                    onclick: move |_| set(Value::Bool(!on)),
                    span { class: SWITCH_KNOB }
                }
                span { class: "font-mono text-2xs text-ink", "{on}" }
            }
        }
        FieldKind::Number => {
            let number = if text.trim().is_empty() {
                0.0
            } else {
                text.trim().parse::<f64>().unwrap_or(0.0)
            };
            let step = {
                let set = set.clone();
                move |by: f64| set(number_json(number + by))
            };
            let down = step.clone();
            rsx! {
                input {
                    class: LITERAL_NUMBER,
                    r#type: "number",
                    "aria-label": "{label}",
                    "data-literal": "{node}",
                    value: "{text}",
                    placeholder: "0",
                    onchange: move |event| {
                        let raw = event.value();
                        set(if raw.trim().is_empty() { Value::Null } else { raw.trim().parse::<f64>().map_or(Value::String(raw.clone()), number_json) });
                    },
                }
                button { r#type: "button", class: STEPPER, title: "Less", "aria-label": "Less", "data-literal-step": "down",
                    onclick: move |_| down(-1.0),
                    {glyph(icons::MINUS, MARK_SIZE, "")}
                }
                button { r#type: "button", class: STEPPER, title: "More", "aria-label": "More", "data-literal-step": "up",
                    onclick: move |_| step(1.0),
                    {glyph(icons::ADD, MARK_SIZE, "")}
                }
            }
        }
        FieldKind::Date | FieldKind::DateTime => rsx! {
            input {
                class: LITERAL_INPUT,
                r#type: if matches!(kind, FieldKind::Date) { "date" } else { "datetime-local" },
                "aria-label": "{label}",
                "data-literal": "{node}",
                value: "{text}",
                onchange: move |event| {
                    let raw = event.value();
                    set(if raw.is_empty() { Value::Null } else { Value::String(raw) });
                },
            }
            span { class: "shrink-0 text-2xs text-ink-faint", "UTC" }
        },
        _ => rsx! {
            input {
                class: LITERAL_INPUT,
                "aria-label": "{label}",
                "data-literal": "{node}",
                value: "{text}",
                placeholder: "{label}",
                onchange: move |event| set(Value::String(event.value())),
            }
        },
    };
    rsx! {
        div {
            class: LITERAL_BOX,
            style,
            onpointerdown: move |event| event.stop_propagation(),
            onkeydown: move |event| event.stop_propagation(),
            {editor}
        }
    }
}

/// A whole number is written as one: `3`, never `3.0`.
fn number_json(number: f64) -> Value {
    #[allow(clippy::cast_possible_truncation)]
    let whole = number as i64;
    #[allow(clippy::cast_precision_loss)]
    if number.fract() == 0.0 && whole as f64 == number {
        Value::from(whole)
    } else {
        serde_json::Number::from_f64(number).map_or(Value::Null, Value::Number)
    }
}

/// One value in a JSON tree: a key in the syntax theme's property colour, a scalar in its own,
/// an object or a list folded to its count until opened.
#[component]
pub fn JsonNode(
    name: Option<String>,
    value: Value,
    depth: usize,
    /// Where this value sits in the packet, for a tree that offers its fields to other blocks.
    #[props(default)]
    steps: Vec<Step>,
    /// Asked with the field's steps and the pointer, when the field's Use button is pressed.
    #[props(default)]
    on_use: Option<EventHandler<UsedField>>,
) -> Element {
    let mut open = use_signal(|| depth < OPEN_DEPTH);
    let indent = format!("padding-left: {}px", depth as f64 * JSON_INDENT);
    let key = name.map(|name| {
        rsx! {
            span { class: "shrink-0 whitespace-nowrap", style: "color: var(--syntax-property)", "{name}" }
            span { class: "shrink-0 text-ink-faint", ":" }
        }
    });
    let path = pick::join(&steps);
    let use_button = on_use.filter(|_| !steps.is_empty()).map(|on_use| {
        let steps = steps.clone();
        rsx! {
            button {
                r#type: "button",
                class: USE_BUTTON,
                "data-use": "{path}",
                title: "Feed this field to a request",
                onclick: move |event: MouseEvent| {
                    event.stop_propagation();
                    let at = event.client_coordinates();
                    on_use.call(UsedField { steps: steps.clone(), x: at.x, y: at.y });
                },
                "Use"
            }
        }
    });
    let (children, count, mark): (Vec<(String, Step, Value)>, String, &str) = match &value {
        Value::Object(map) => (
            map.iter()
                .take(JSON_LIMIT)
                .map(|(key, value)| (key.clone(), Step::Key(key.clone()), value.clone()))
                .collect(),
            plural(map.len(), "key"),
            "()",
        ),
        Value::Array(items) => (
            items
                .iter()
                .take(JSON_LIMIT)
                .enumerate()
                .map(|(index, value)| (index.to_string(), Step::Index(index), value.clone()))
                .collect(),
            plural(items.len(), "item"),
            "[]",
        ),
        scalar => {
            let (text, colour, quote) = match scalar {
                Value::String(text) => (text.clone(), "var(--syntax-string)", "\""),
                Value::Number(number) => (number.to_string(), "var(--syntax-number)", ""),
                other => (other.to_string(), "var(--syntax-atom)", ""),
            };
            // A double-click takes the whole value, inside its quotes, where the browser would
            // take one word of it.
            return rsx! {
                div { class: "{JSON_ROW} {JSON_FIELD}", style: indent,
                    span { class: "w-3 shrink-0" }
                    {key}
                    span { class: "min-w-0 flex-1 truncate", style: "color: {colour}",
                        "{quote}"
                        span { "data-json-scalar": "true", ondoubleclick: move |event| dom::select_target(&event), "{text}" }
                        "{quote}"
                    }
                    {use_button}
                }
            };
        }
    };
    let caret = if open() {
        "shrink-0 rotate-90 text-glyph"
    } else {
        "shrink-0 text-glyph"
    };
    // Only the caret is a button: WebKit starts no selection on a button, so a key inside one
    // could not be dragged across. The rest of the row folds on a click that selected nothing.
    rsx! {
        div {
            class: "{JSON_ROW} {JSON_FIELD}",
            style: indent,
            "data-json-fold": "{open()}",
            onclick: move |_| {
                if !dom::selecting() {
                    open.toggle();
                }
            },
            button {
                r#type: "button",
                class: "flex shrink-0 items-center",
                "aria-expanded": "{open()}",
                "aria-label": if open() { "Fold" } else { "Open" },
                onclick: move |event: MouseEvent| {
                    event.stop_propagation();
                    open.toggle();
                },
                {glyph(icons::CARET_RIGHT, JSON_CARET, caret)}
            }
            span { class: "flex min-w-0 flex-1 items-center gap-1",
                {key}
                span { class: "text-ink-faint", "{count} {mark}" }
            }
            {use_button}
        }
        if open() {
            for (name, step, value) in children {
                JsonNode {
                    key: "{name}",
                    name: Some(name),
                    value,
                    depth: depth + 1,
                    steps: steps.iter().cloned().chain([step]).collect::<Vec<_>>(),
                    on_use,
                }
            }
        }
    }
}

/// A field of a packet's tree whose Use button was pressed, and where the pointer was.
#[derive(Debug, Clone, PartialEq)]
pub struct UsedField {
    pub steps: Vec<Step>,
    pub x: f64,
    pub y: f64,
}

/// What a card writes in its inset box.
#[derive(Debug, Clone, PartialEq)]
enum Line {
    Request {
        key: String,
        path: String,
        name: String,
    },
    Field {
        key: String,
        label: String,
        text: String,
    },
    /// A duration reads as one, with a stepper that walks `DURATION_STEPS`.
    Duration {
        key: String,
        label: String,
        ms: Option<u64>,
    },
    /// A script, its first lines read-only; a press opens it in the side panel.
    Code {
        key: String,
        lines: Vec<String>,
        more: bool,
    },
    /// A schema, as its top-level keys and their types, then the line that opens it.
    Schema {
        key: String,
        keys: Vec<(String, String)>,
        more: bool,
    },
    /// A data block's own value, edited where it is drawn.
    Literal {
        key: String,
        label: String,
        kind: FieldKind,
        value: Value,
    },
}

/// The values a card's duration stepper walks: the waits a flow asks for most.
const DURATION_STEPS: [u64; 11] = [0, 100, 250, 500, 1_000, 2_000, 5_000, 10_000, 30_000, 60_000, 300_000];

/// The next step up or down from `ms`: a value between steps goes to the step it lies past.
fn stepped(ms: u64, up: bool) -> u64 {
    if up {
        DURATION_STEPS.iter().copied().find(|step| *step > ms).unwrap_or(ms)
    } else {
        DURATION_STEPS
            .iter()
            .rev()
            .copied()
            .find(|step| *step < ms)
            .unwrap_or(0)
    }
}

/// A port's handle on the card's edge: a short bar, half outside, accent on a lit path and a
/// little larger under the pointer. Its box is the hit area.
#[component]
fn Handle(
    port: String,
    label: String,
    side: PortSide,
    centre: f64,
    joined: bool,
    lit: bool,
    /// What the block asks of this input while nothing is wired to it.
    #[props(default)]
    missing: Option<String>,
) -> Element {
    let (edge, side_name) = match side {
        PortSide::Input => ("left", "input"),
        PortSide::Output => ("right", "output"),
    };
    let paint = match (lit, &missing) {
        (true, _) => "bg-accent",
        (false, Some(_)) => "bg-warn",
        (false, None) => "bg-flow-handle",
    };
    let warned = missing.is_some();
    let title = missing.unwrap_or(label);
    let reach = HANDLE_HIT / 2.0;
    rsx! {
        span {
            class: HANDLE_BOX,
            style: "{edge}: {-reach}px; top: {centre - reach}px; width: {HANDLE_HIT}px; height: {HANDLE_HIT}px",
            title: "{title}",
            "data-port": "{port}",
            "data-side": side_name,
            "data-joined": "{joined}",
            "data-lit": "{lit}",
            "data-missing": "{warned}",
            span {
                class: "pointer-events-none rounded-xs transition-transform group-hover:scale-125 {paint}",
                style: "width: {HANDLE_WIDTH}px; height: {HANDLE_HEIGHT}px",
            }
        }
    }
}

/// The panel attached under a selected (or pinned) card: what its latest firing in the run on
/// show took and gave, port by port, as JSON trees.
#[component]
fn IoPanel(node: String) -> Element {
    let mut state = use_context::<FlowState>();
    let whole = use_signal(HashSet::<String>::new);
    let session = use_context::<SessionStore>();
    let SceneMemo(scene) = use_context::<SceneMemo>();
    let scene = scene.read();
    let Some(shape) = scene.node(&node) else {
        return rsx! {};
    };
    let rect = shape.rect;
    // The value scrolls in what the canvas leaves above the toolbar and the drawer. A panel that
    // ran on under them was a scroller in the zoomed layer, which WebKit paints on a layer of its
    // own, outside the panel's rounded clip and over the drawer and the toolbar.
    let _ = ((state.size)(), (state.covered)());
    // Short of room, it rises over the card's lower rows rather than run under them.
    let (top, scroll_max) = (state.viewport)().hang(rect, clear_area(state).bottom(), IO_HANG);
    let draft = state.draft.read();
    let view = draft.as_ref().and_then(|draft| draft.view.as_ref());
    let ports = view.and_then(|view| view.nodes.iter().find(|candidate| candidate.id == node));
    let label = |port: &str, outputs: bool| {
        ports
            .and_then(|ports| {
                if outputs { &ports.outputs } else { &ports.inputs }
                    .iter()
                    .find(|candidate| candidate.id == port)
            })
            .map_or_else(|| port.to_owned(), |port| port.label.clone())
    };
    let runs = session.flow_runs.read();
    let replayed = state.replayed.read();
    let file = state.node_id.read();
    let run = shown_run(&runs, &replayed, &state.pick.read(), &file);
    let fold = run.map(|run| match *state.scrub.read() {
        Some(seq) => run.at(seq),
        None => run.fold.clone(),
    });
    let firing = fold.as_ref().and_then(|fold| fold.latest(&node));
    let kinds = FlowState::kinds(session);
    let inputs: Vec<Port> = match (&fold, firing) {
        (Some(fold), Some(firing)) => input_ports(fold, firing, &scene, view, &kinds),
        _ => Vec::new(),
    };
    let outputs = firing
        .map(|firing| {
            firing
                .emitted
                .iter()
                .map(|(port, packet)| (label(port, true), port.clone(), None, None, packet.clone()))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let side = (state.io)();
    let pinned = state.pinned.read().as_deref() == Some(node.as_str());
    let showing = if side == Io::Input { &inputs } else { &outputs };
    let used = |port: String| {
        let node = node.clone();
        EventHandler::new(move |field: UsedField| {
            let key = field.steps.iter().rev().find_map(|step| match step {
                Step::Key(key) => Some(key.clone()),
                Step::Index(_) => None,
            });
            state.using.set(Some(Using {
                node: node.clone(),
                port: port.clone(),
                path: pick::join(&field.steps),
                key,
                x: field.x,
                y: field.y,
            }));
        })
    };
    let tab = |io: Io, name: &'static str, id: &'static str, has: bool| {
        let active = side == io;
        rsx! {
            button {
                id,
                r#type: "button",
                role: "tab",
                "aria-selected": "{active}",
                class: if active { IO_TAB_ACTIVE } else { IO_TAB },
                onclick: move |_| state.io.set(io),
                "{name}"
                if has {
                    span { class: DATA_DOT_INLINE }
                }
            }
        }
    };
    let pin_node = node.clone();
    // A node that fired more than once, on a loop's passes or a cycle's rounds, steps through
    // its firings; a step moves the replay to where that firing ended.
    let numbers: Vec<u32> = run
        .map(|run| run.fold.firings_of(&node).map(|firing| firing.firing).collect())
        .unwrap_or_default();
    let at = firing.and_then(|firing| numbers.iter().position(|&number| number == firing.firing));
    let step = |to: Option<usize>| {
        let node = node.clone();
        let target = to.and_then(|to| numbers.get(to).copied());
        let seq = target.and_then(|number| run.and_then(|run| run.seq_of_firing(&node, number)));
        move |_| {
            if let Some(seq) = seq {
                state.scrub.set(Some(seq));
            }
        }
    };
    let passes = numbers.len();
    let previous = at.and_then(|at| at.checked_sub(1));
    let next = at.map(|at| at + 1).filter(|&next| next < passes);
    rsx! {
        div {
            id: "flow-io-panel",
            class: IO_PANEL,
            style: "left: {rect.x}px; top: {top}px; width: {rect.width}px",
            "data-io-node": "{node}",
            onpointerdown: move |event| event.stop_propagation(),
            onwheel: move |event| event.stop_propagation(),
            div { class: "flex h-9 shrink-0 items-center gap-2 border-b border-line px-1.5", role: "tablist",
                {tab(Io::Input, "Input", "flow-io-input", !inputs.is_empty())}
                {tab(Io::Output, "Output", "flow-io-output", !outputs.is_empty())}
                span { class: "flex-1" }
                if passes > 1 && let Some(at) = at {
                    div { class: "flex shrink-0 items-center", "data-passes": "{passes}",
                        button {
                            id: "flow-io-pass-previous",
                            r#type: "button",
                            class: MINI_BUTTON,
                            "aria-label": "Previous pass",
                            title: "Previous pass",
                            disabled: previous.is_none(),
                            onclick: step(previous),
                            {glyph(icons::CARET_LEFT, MARK_SIZE, "")}
                        }
                        span { id: "flow-io-pass", class: "px-0.5 text-2xs text-ink-dim tabular-nums", "{at + 1} of {passes}" }
                        button {
                            id: "flow-io-pass-next",
                            r#type: "button",
                            class: MINI_BUTTON,
                            "aria-label": "Next pass",
                            title: "Next pass",
                            disabled: next.is_none(),
                            onclick: step(next),
                            {glyph(icons::CARET_RIGHT, MARK_SIZE, "")}
                        }
                    }
                }
                button {
                    id: "flow-io-pin",
                    r#type: "button",
                    class: MINI_BUTTON,
                    "aria-label": if pinned { "Unpin the panel" } else { "Pin the panel" },
                    title: if pinned { "Unpin the panel" } else { "Pin the panel" },
                    "aria-pressed": "{pinned}",
                    onclick: move |_| state.pinned.set(if pinned { None } else { Some(pin_node.clone()) }),
                    {glyph(if pinned { icons::PINNED } else { icons::PIN }, ICON_SIZE, "")}
                }
            }
            div {
                class: "min-h-0 overflow-auto",
                style: "max-height: {scroll_max}px",
                "data-io-scroll": "true",
                // The padding sits inside, so a panel with no room left scrolls nothing at all.
                div { class: "py-1",
                    if firing.is_none() {
                        p { class: "px-3 py-2 text-xs text-ink-faint", "{NO_FIRING}" }
                    } else if showing.is_empty() {
                        p { class: "px-3 py-2 text-xs text-ink-faint", if side == Io::Input { "It took nothing." } else { "It gave nothing." } }
                    }
                    if let Some(run) = run {
                        // What a block gave can feed a request after it; what it took came from
                        // elsewhere.
                        {io_sections(run, showing, whole, if side == Io::Output { Some(&used) } else { None })}
                    }
                }
            }
        }
    }
}

/// The pill over the selected card: what a node can do next, from its descriptor, as icons.
/// A port of the panel's firing: its label, id, what it read, where from, and its packet.
type Port = (String, String, Option<Read>, Option<String>, PacketRef);

/// One input or output as the Input | Output panel shows it.
struct IoEntry {
    name: String,
    port: String,
    /// Where an input's value came from: `from Login · body.data.token`.
    from: Option<String>,
    /// The firing said what this input read, so the packet it came from is one click away.
    reads: bool,
    body: IoBody,
    /// The whole packet an input's path read from, when opened.
    whole: Option<Shown>,
}

enum IoBody {
    Value(Shown),
    /// A sentence instead of a value: the miss (`true`, in danger) or that nothing was read.
    Note(String, bool),
}

/// Each packet `firing` took as a port of the panel: its label, what it read and where from.
/// Only a kind whose entries read a path says what each input read; the others took the whole
/// packet, and so did a firing a run recorded before firings said what they read.
fn input_ports(
    fold: &Fold,
    firing: &Firing,
    scene: &Scene,
    view: Option<&FlowView>,
    kinds: &[KindDescriptor],
) -> Vec<Port> {
    let node_view = |id: &str| view.and_then(|view| view.nodes.iter().find(|candidate| candidate.id == id));
    let ports = node_view(&firing.node);
    let reads_paths = ports
        .and_then(|ports| kinds.iter().find(|kind| kind.reads(&ports.type_id)))
        .is_some_and(|kind| Reading::of(kind).is_some());
    let feeds = scene
        .edges
        .iter()
        .filter(|edge| edge.target == firing.node)
        .map(|edge| {
            (
                edge.target_port.as_str(),
                edge.source.as_str(),
                edge.source_port.as_str(),
            )
        })
        .collect::<Vec<_>>();
    let title = |id: &str| node_view(id).map_or_else(|| id.to_owned(), |found| found.title.clone());
    let source_port = |id: &str, port: &str| {
        node_view(id)
            .and_then(|found| found.outputs.iter().find(|candidate| candidate.id == port))
            .map_or_else(|| port.to_owned(), |found| found.label.clone())
    };
    fold.taken(firing, &feeds, reads_paths)
        .into_iter()
        .map(|taken| {
            let Some(port) = taken.port else {
                return (
                    UNWIRED_INPUT.to_owned(),
                    format!("packet-{}", taken.packet.id),
                    None,
                    None,
                    taken.packet,
                );
            };
            let label = ports
                .and_then(|ports| ports.inputs.iter().find(|candidate| candidate.id == port))
                .map_or_else(|| port.clone(), |found| found.label.clone());
            let from = feeds.iter().find(|(into, ..)| *into == port).map(|(_, source, out)| {
                let read = taken.path.clone().unwrap_or_else(|| source_port(source, out));
                format!("from {} · {read}", title(source))
            });
            (label, port, taken.read, from, taken.packet)
        })
        .collect()
}

/// The ports of a firing, one section each, as the attached panel and the inspector's Last run
/// show them: an input's value with where it came from and the whole packet one click away, an
/// output's value with `use_field` offering each field to a request after it.
fn io_sections(
    run: &Run,
    ports: &[Port],
    whole: Signal<HashSet<String>>,
    use_field: Option<&dyn Fn(String) -> EventHandler<UsedField>>,
) -> Element {
    let session = consume_context::<SessionStore>();
    let workspace = consume_context::<WorkspaceStore>();
    let wholes = whole.read();
    // Only the ports on show read their packets whole, and an input's whole packet only when
    // it is opened under the value its path read.
    let shown = ports
        .iter()
        .map(|(name, port, read, from, packet)| {
            let body = match read {
                Some(Read::Value(value)) => IoBody::Value(packet_shown(session, workspace, run, value)),
                Some(Read::Miss(miss)) => IoBody::Note(miss.clone(), true),
                Some(Read::Unresolved) => IoBody::Note(NOT_RESOLVED.to_owned(), false),
                None => IoBody::Value(packet_shown(session, workspace, run, packet)),
            };
            let opened =
                (read.is_some() && wholes.contains(port)).then(|| packet_shown(session, workspace, run, packet));
            IoEntry {
                name: name.clone(),
                port: port.clone(),
                from: from.clone(),
                reads: read.is_some(),
                body,
                whole: opened,
            }
        })
        .collect::<Vec<_>>();
    rsx! {
        for entry in shown {
            section { key: "{entry.port}", "data-io-port": "{entry.name}",
                div { class: "flex h-7 items-center gap-2 px-3 text-xs",
                    {glyph(icons::CARET_DOWN, MARK_SIZE, "shrink-0 text-glyph")}
                    span { class: "min-w-0 flex-1 truncate font-semibold text-ink", "{entry.name}" }
                    if let IoBody::Value(value) = &entry.body && value.value.is_some() {
                        span { class: "shrink-0 font-mono text-2xs text-ink-faint", "data-io-json": "true", "JSON" }
                    }
                }
                if let Some(from) = &entry.from {
                    p { class: "-mt-1 truncate px-3 pb-1 text-2xs text-ink-faint", "data-io-from": "true", title: "{from}", "{from}" }
                }
                match entry.body {
                    IoBody::Value(value) => rsx! {
                        div { class: "px-2 pb-1", "data-io-value": "true",
                            PacketValue { shown: value, on_use: use_field.map(|offer| offer(entry.port.clone())) }
                        }
                    },
                    IoBody::Note(text, miss) => rsx! {
                        p {
                            class: if miss { "px-3 pb-1 text-xs text-danger" } else { "px-3 pb-1 text-xs text-ink-faint" },
                            "data-io-note": "true",
                            "{text}"
                        }
                    },
                }
                if entry.reads {
                    {whole_toggle(whole, entry.port.clone(), entry.whole.is_some())}
                }
                if let Some(packet) = entry.whole {
                    div { class: "px-2 pb-1", "data-io-whole": "true",
                        PacketValue { shown: packet }
                    }
                }
            }
        }
    }
}

/// What one firing of `node` took, port by port, as the attached panel's Input tab shows it:
/// the inspector's Last run and the drawer's detail render it the same way.
#[component]
pub fn FiringInputs(node: String, firing: u32) -> Element {
    let state = use_context::<FlowState>();
    let session = use_context::<SessionStore>();
    let whole = use_signal(HashSet::<String>::new);
    let SceneMemo(scene) = use_context::<SceneMemo>();
    let scene = scene.read();
    let runs = session.flow_runs.read();
    let replayed = state.replayed.read();
    let file = state.node_id.read();
    let Some(run) = shown_run(&runs, &replayed, &state.pick.read(), &file) else {
        return rsx! {};
    };
    let scrubbed = (state.scrub)().map(|seq| run.at(seq));
    // A firing picked in the drawer may lie past the point scrubbed to.
    let found = |fold: &Fold| {
        fold.firings_of(&node)
            .find(|candidate| candidate.firing == firing)
            .cloned()
            .map(|found| (fold.clone(), found))
    };
    let Some((fold, found)) = scrubbed.as_ref().and_then(found).or_else(|| found(&run.fold)) else {
        return rsx! {};
    };
    let draft = state.draft.read();
    let view = draft.as_ref().and_then(|draft| draft.view.as_ref());
    let kinds = FlowState::kinds(session);
    let ports = input_ports(&fold, &found, &scene, view, &kinds);
    rsx! {
        div { class: "-mx-2 flex flex-col", "data-firing-inputs": "{node}:{firing}",
            {io_sections(run, &ports, whole, None)}
        }
    }
}

/// The switch under an input's value that shows the whole packet it was read from.
fn whole_toggle(mut whole: Signal<HashSet<String>>, port: String, open: bool) -> Element {
    rsx! {
        button {
            r#type: "button",
            class: "flex h-6 items-center gap-1 px-3 text-2xs text-ink-dim hover:text-ink",
            "aria-expanded": "{open}",
            "data-io-whole-toggle": "{port}",
            onclick: move |_| {
                let mut opened = whole.write();
                if !opened.remove(&port) {
                    opened.insert(port.clone());
                }
            },
            {glyph(if open { icons::CARET_DOWN } else { icons::CARET_RIGHT }, MARK_SIZE, "shrink-0 text-glyph")}
            "{WHOLE_PACKET}"
        }
    }
}

#[component]
fn NodeToolbar(node: String) -> Element {
    let state = use_context::<FlowState>();
    let session = use_context::<SessionStore>();
    let workspace = use_context::<WorkspaceStore>();
    let SceneMemo(scene) = use_context::<SceneMemo>();
    let appearance = use_context::<AppearanceStore>();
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
    let kind = kinds.iter().find(|kind| kind.reads(&type_id));
    let request = kind
        .and_then(|kind| Sections::of(kind).request)
        .and_then(|field| config.get(field.key.as_ref())?.get("path")?.as_str().map(str::to_owned));
    let has_request = kind.is_some_and(|kind| Sections::of(kind).request.is_some());
    let control = appearance.preferences.read().density.tokens().control;
    let bar_height = node_bar_height(control);
    // Above the card, left-aligned with it, but never past the canvas: a card running off the
    // right edge gets its bar pinned to that edge. A card too near the top for it gets the bar
    // beside it, right or else left, so the bar never lies over the card it acts on.
    let width = state.size.read().0;
    let left = rect.x * viewport.zoom + viewport.x;
    let right = rect.right() * viewport.zoom + viewport.x;
    let card_top = rect.y * viewport.zoom + viewport.y;
    let above = card_top - NODE_BAR_GAP - bar_height;
    let (across, top) = if above >= INSET {
        let across = if right > width - INSET {
            format!("left: auto; right: {INSET}px")
        } else {
            format!("left: {}px; right: auto", left.max(INSET))
        };
        (across, above)
    } else if right + NODE_BAR_GAP + node_bar_room(control) <= width - INSET {
        (
            format!("left: {}px; right: auto", right + NODE_BAR_GAP),
            card_top.max(INSET),
        )
    } else {
        (
            format!("left: auto; right: {}px", width - left + NODE_BAR_GAP),
            card_top.max(INSET),
        )
    };
    let act = move |action: NodeAction, node: String| {
        move |_: MouseEvent| node_action(state, session, workspace, &node, action)
    };
    rsx! {
        div {
            id: "flow-node-toolbar",
            role: "toolbar",
            "aria-label": "Node actions",
            class: NODE_BAR,
            style: "{across}; top: {top}px",
            onpointerdown: move |event| event.stop_propagation(),
            if has_request {
                button {
                    id: "flow-node-open",
                    r#type: "button",
                    class: NODE_BAR_BUTTON,
                    disabled: request.is_none(),
                    "aria-label": "Open request",
                    title: "Open request",
                    onclick: move |_| {
                        if let Some(request) = &request {
                            open_node(workspace, request);
                        }
                    },
                    {glyph(icons::REQUEST, ICON_SIZE, "")}
                }
            }
            button {
                id: "flow-node-duplicate",
                r#type: "button",
                class: NODE_BAR_BUTTON,
                "aria-label": "Duplicate",
                title: "Duplicate",
                onclick: act(NodeAction::Duplicate, node.clone()),
                {glyph(icons::DUPLICATE, ICON_SIZE, "")}
            }
            button {
                id: "flow-node-copy",
                r#type: "button",
                class: NODE_BAR_BUTTON,
                "aria-label": "Copy node id",
                title: "Copy node id",
                onclick: act(NodeAction::CopyId, node.clone()),
                {glyph(icons::COPY, ICON_SIZE, "")}
            }
            span { class: NODE_BAR_SPLIT }
            button {
                id: "flow-node-delete",
                r#type: "button",
                class: NODE_BAR_DELETE,
                "aria-label": "Delete",
                title: "Delete",
                onclick: act(NodeAction::Delete, node.clone()),
                {glyph(icons::DELETE, ICON_SIZE, "")}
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
    if !minimap_shown(width, height, (state.covered)()) {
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

/// Pans so `node` sits in the middle of the canvas's clear area, at the zoom it has.
pub fn centre_node(mut state: FlowState, scene: &Scene, node: &str) {
    let Some(shape) = scene.node(node) else {
        return;
    };
    let current = *state.viewport.peek();
    let area = clear_area(state);
    let (cx, cy) = (
        shape.rect.x + shape.rect.width / 2.0,
        shape.rect.y + shape.rect.height / 2.0,
    );
    state.viewport.set(Viewport {
        x: area.x + area.width / 2.0 - cx * current.zoom,
        y: area.y + area.height / 2.0 - cy * current.zoom,
        zoom: current.zoom,
    });
    state.touched.set(true);
}
