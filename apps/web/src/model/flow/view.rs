//! The canvas as a picture: which nodes and edges are drawn where, the pan and zoom that place
//! them on screen, and what a pointer at a point is over. Pure, so the e2e suite and the perf
//! budget can trust a coordinate without a browser.

use std::collections::{HashMap, HashSet};

use protocol::flow::{
    Behaviour, FieldKind, FieldSpec, FlowView, KindDescriptor, NodeView, PortSide, PortSpec, PortView, Position,
};
use serde_json::Value;

use super::edit::{connections, node_position};
use super::geometry::{Form, GRID, HANDLE_HIT, NodeShape, Plan, Point, Rect, route, snap};
use super::pick::Reading;

pub const MIN_ZOOM: f64 = 0.25;
pub const MAX_ZOOM: f64 = 2.0;
/// The smallest zoom `fit` picks to show a whole flow: below it a card's `text-2xs` port labels
/// fall under 9 px and stop reading, so a larger flow runs off the far edge instead.
pub const FIT_MIN_ZOOM: f64 = 0.8;
/// The space `fit` leaves around a flow that fits at full size, in screen pixels; a flow that has
/// to shrink keeps only `FIT_EDGE`, since every pixel of margin is a smaller card.
const FIT_MARGIN: f64 = 96.0;
/// The least space `fit` keeps before a flow too wide or tall for the canvas, so its start shows.
const FIT_EDGE: f64 = 24.0;
/// How far a wire moves aside of another source's vertical run, and how many places it tries.
const LANE_STEP: f64 = 2.0 * GRID;
const LANE_TRIES: u32 = 6;
/// How far from a port's centre a pointer still picks the port, in world pixels.
const PORT_REACH: f64 = HANDLE_HIT / 2.0;
/// The room `arrange` leaves between columns and between the nodes of one column.
const COLUMN_GAP: f64 = 128.0;
const STACK_GAP: f64 = 64.0;

/// Screen = world × zoom + (x, y).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    pub x: f64,
    pub y: f64,
    pub zoom: f64,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            zoom: 1.0,
        }
    }
}

impl Viewport {
    pub fn to_world(self, screen: Point) -> Point {
        Point::new((screen.x - self.x) / self.zoom, (screen.y - self.y) / self.zoom)
    }

    pub fn panned(self, dx: f64, dy: f64) -> Self {
        Self {
            x: self.x + dx,
            y: self.y + dy,
            ..self
        }
    }

    /// Zoom by `factor` keeping the world point under `screen` where it is.
    pub fn zoomed_at(self, screen: Point, factor: f64) -> Self {
        let zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        let world = self.to_world(screen);
        Self {
            x: screen.x - world.x * zoom,
            y: screen.y - world.y * zoom,
            zoom,
        }
    }

    /// The viewport that shows `bounds` centred in `area`, the part of the canvas nothing floats
    /// over, never zoomed in past 1 nor out past `FIT_MIN_ZOOM`: a flow larger than that runs off
    /// the far edge, which a pan reaches, rather than shrinking to text nobody can read. Along an
    /// axis it overflows it starts `FIT_EDGE` in, so the flow's start stays in view.
    pub fn fit(bounds: Rect, area: Rect) -> Self {
        let scale = |margin: f64| {
            let room_x = (area.width - margin * 2.0).max(1.0);
            let room_y = (area.height - margin * 2.0).max(1.0);
            (room_x / bounds.width.max(1.0)).min(room_y / bounds.height.max(1.0))
        };
        let roomy = scale(FIT_MARGIN);
        let zoom = if roomy >= 1.0 { 1.0 } else { scale(FIT_EDGE) }.clamp(FIT_MIN_ZOOM, 1.0);
        let place = |extent: f64, space: f64| ((space - extent * zoom) / 2.0).max(FIT_EDGE);
        Self {
            x: area.x + place(bounds.width, area.width) - bounds.x * zoom,
            y: area.y + place(bounds.height, area.height) - bounds.y * zoom,
            zoom,
        }
    }

    /// The least pan that brings `rect`, with `above` and `below` screen pixels of room for what
    /// floats over and under it, inside `area`. Where it cannot all fit, its top wins: a card's
    /// title is what a reader looks for.
    pub fn reveal(self, rect: Rect, above: f64, below: f64, area: Rect) -> Self {
        let left = rect.x * self.zoom + self.x;
        let right = rect.right() * self.zoom + self.x;
        let top = rect.y * self.zoom + self.y - above;
        let bottom = rect.bottom() * self.zoom + self.y + below;
        let shift = |start: f64, end: f64, from: f64, to: f64| {
            if start < from {
                from - start
            } else if end > to {
                (to - end).max(from - start)
            } else {
                0.0
            }
        };
        Self {
            x: self.x + shift(left, right, area.x, area.right()),
            y: self.y + shift(top, bottom, area.y, area.bottom()),
            zoom: self.zoom,
        }
    }

    /// The world height from world `top` down to screen `bottom`, none when `top` is already
    /// past it: what a panel hung at `top` has before it would run under what floats there.
    pub fn room_below(self, top: f64, bottom: f64) -> f64 {
        ((bottom - (top * self.zoom + self.y)) / self.zoom).max(0.0)
    }

    /// Where a panel hangs under `card` and how tall its value may scroll, in world units, so it
    /// ends above screen `bottom`. Short of `least`, it rises over the card's lower rows, never
    /// past the card's top, rather than run under what floats below.
    pub fn hang(self, card: Rect, bottom: f64, hang: Hang) -> (f64, f64) {
        let under = card.bottom() + hang.gap;
        let room = self.room_below(under, bottom) - hang.chrome;
        let top = if room >= hang.least {
            under
        } else {
            (under - (hang.least - room)).max(card.y)
        };
        let scroll = (self.room_below(top, bottom) - hang.chrome).clamp(0.0, hang.most);
        (top, scroll)
    }
}

/// How a panel hangs under its card: the gap between them, what its own rows take besides the
/// value, and the least and most of the value it shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hang {
    pub gap: f64,
    pub chrome: f64,
    pub least: f64,
    pub most: f64,
}

/// What floats over the canvas's edges, in screen pixels: the area inside them is where `fit` and
/// `reveal` put cards.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Insets {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

impl Insets {
    pub fn area(self, width: f64, height: f64) -> Rect {
        Rect {
            x: self.left,
            y: self.top,
            width: (width - self.left - self.right).max(0.0),
            height: (height - self.top - self.bottom).max(0.0),
        }
    }
}

/// One connection as drawn.
#[derive(Debug, Clone, PartialEq)]
pub struct EdgeShape {
    pub id: String,
    pub source: String,
    pub source_port: String,
    pub target: String,
    pub target_port: String,
    pub points: Vec<Point>,
}

/// Everything the canvas paints, in world coordinates.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Scene {
    pub nodes: Vec<NodeShape>,
    pub edges: Vec<EdgeShape>,
}

impl Scene {
    /// Shape every node of `view` where `doc` puts it, and route every connection whose two
    /// ports exist; one to a port the view lacks is the engine's problem to report, not a line.
    /// `failed` names the nodes the shown run failed, whose cards carry an error line; `folded`
    /// the nodes whose variables the reader turned from how they start: open, or folded to their
    /// header past [`FOLD_ABOVE`].
    pub fn of(
        doc: &Value,
        view: &FlowView,
        kinds: &[KindDescriptor],
        row: f64,
        failed: &HashSet<String>,
        folded: &HashSet<String>,
    ) -> Self {
        let nodes: Vec<NodeShape> = view
            .nodes
            .iter()
            .map(|node| {
                let at = node_position(doc, &node.id)
                    .map(|pos| Point::new(pos.x, pos.y))
                    .unwrap_or_default();
                let kind = kinds.iter().find(|kind| kind.reads(&node.type_id));
                let config = doc
                    .pointer(&format!("/flow/nodes/{}/config", node.id))
                    .unwrap_or(&Value::Null);
                let plan = plan(node, kind, config, failed.contains(&node.id), folded.contains(&node.id));
                NodeShape::of(&node.id, plan, at, row)
            })
            .collect();
        let index: HashMap<&str, &NodeShape> = nodes.iter().map(|shape| (shape.id.as_str(), shape)).collect();
        let find = |id: &str| index.get(id).copied();
        let ends: Vec<_> = connections(doc)
            .into_iter()
            .filter_map(|(id, link)| {
                let end = |key: &str| link.get(key).and_then(Value::as_str).map(str::to_owned);
                let (source, source_port) = (end("source")?, end("sourcePort")?);
                let (target, target_port) = (end("target")?, end("targetPort")?);
                let from = find(&source)?.output(&source_port)?;
                let to = find(&target)?.input(&target_port)?;
                Some((id, source, source_port, target, target_port, from, to))
            })
            .collect();
        // The edges into one node, top port first and, into one port, by where they come from:
        // each its own lane, a grid step aside of the next.
        let mut into: HashMap<&str, Vec<(f64, f64, usize)>> = HashMap::new();
        for (at, end) in ends.iter().enumerate() {
            into.entry(end.3.as_str()).or_default().push((end.6.y, end.5.y, at));
        }
        let mut lanes = vec![0.0; ends.len()];
        for arriving in into.values_mut() {
            arriving.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)));
            let middle = (arriving.len() as f64 - 1.0) / 2.0;
            for (rank, (.., at)) in arriving.iter().enumerate() {
                lanes[*at] = (rank as f64 - middle) * GRID;
            }
        }
        // Runs already drawn, by source: another source's run on the same line reads as a
        // junction, so a wire that would land on one moves a grid step aside. Runs are kept by
        // orientation and grid line, so a wire only looks at the runs near its own.
        let mut runs: Runs = HashMap::new();
        let edges = ends
            .iter()
            .enumerate()
            .map(|(at, (id, source, source_port, target, target_port, from, to))| {
                let (from_shape, to_shape) = (find(source), find(target));
                let below = [from_shape, to_shape]
                    .into_iter()
                    .flatten()
                    .map(|shape| shape.rect.bottom())
                    .fold(f64::MIN, f64::max);
                let others: Vec<Rect> = nodes
                    .iter()
                    .filter(|shape| shape.id != *source && shape.id != *target)
                    .map(|shape| shape.rect)
                    .collect();
                let lane = lanes[at];
                let clashes = |points: &[Point]| {
                    segments(points).iter().any(|(vertical, across, start, end)| {
                        let line = grid_line(*across);
                        (line - 1..=line + 1)
                            .filter_map(|near| runs.get(&(*vertical, near)))
                            .flatten()
                            .any(|(owner, other, other_start, other_end)| {
                                // Two verticals keep a grid step apart end to end too, or one reads as
                                // the other's continuation; two horizontals only may not overlap.
                                let gap = if *vertical { GRID } else { 0.0 };
                                owner != source
                                    && (across - other).abs() < GRID
                                    && *start < other_end + gap
                                    && *other_start < end + gap
                            })
                    })
                };
                let points = (0..=LANE_TRIES)
                    .map(|step| {
                        let aside = (step.div_ceil(2) as f64) * if step % 2 == 0 { -LANE_STEP } else { LANE_STEP };
                        route(*from, *to, below, &others, lane + aside)
                    })
                    .find(|points| !clashes(points))
                    .unwrap_or_else(|| route(*from, *to, below, &others, lane));
                for (vertical, across, start, end) in segments(&points) {
                    runs.entry((vertical, grid_line(across)))
                        .or_default()
                        .push((source.as_str(), across, start, end));
                }
                EdgeShape {
                    id: id.clone(),
                    source: source.clone(),
                    source_port: source_port.clone(),
                    target: target.clone(),
                    target_port: target_port.clone(),
                    points,
                }
            })
            .collect();
        Self { nodes, edges }
    }

    /// A node's shape by id: a scan, since the page asks for a handful per paint; a loop over every
    /// node builds a map once instead.
    pub fn node(&self, id: &str) -> Option<&NodeShape> {
        self.nodes.iter().find(|shape| shape.id == id)
    }

    /// The box every node fits in.
    pub fn bounds(&self) -> Option<Rect> {
        self.nodes
            .iter()
            .map(|shape| shape.rect)
            .reduce(|all, rect| all.union(&rect))
    }

    /// The flow's start: its entry card, the leftmost then topmost when there are several.
    pub fn start(&self) -> Option<&NodeShape> {
        self.nodes
            .iter()
            .filter(|shape| shape.plan.form == Form::Entry)
            .min_by(|a, b| a.rect.x.total_cmp(&b.rect.x).then(a.rect.y.total_cmp(&b.rect.y)))
    }

    /// The viewport that shows the whole flow in `area`, and when it is too large to read whole,
    /// pans on to its start card, where a reader begins.
    pub fn fit(&self, area: Rect) -> Option<Viewport> {
        let fitted = Viewport::fit(self.bounds()?, area);
        Some(match self.start() {
            Some(start) => fitted.reveal(start.rect, 0.0, 0.0, area),
            None => fitted,
        })
    }

    /// What a pointer at `world` is over: a port before its node, the topmost (last drawn) node
    /// first.
    pub fn hit(&self, world: Point, zoom: f64) -> Option<Hit> {
        // A dot stays as easy to hit on screen when zoomed out; the nearest port wins.
        let reach = PORT_REACH.max(PORT_REACH / zoom.max(MIN_ZOOM));
        for shape in self.nodes.iter().rev() {
            let distance = |at: &Point| {
                let (dx, dy) = ((at.x - world.x).abs(), (at.y - world.y).abs());
                (dx <= reach && dy <= reach).then(|| dx.hypot(dy))
            };
            let nearest = shape
                .outputs
                .iter()
                .map(|(port, at)| (true, port, distance(at)))
                .chain(shape.inputs.iter().map(|(port, at)| (false, port, distance(at))))
                .filter_map(|(output, port, distance)| distance.map(|distance| (output, port, distance)))
                .min_by(|a, b| a.2.total_cmp(&b.2));
            match nearest {
                Some((true, port, _)) => return Some(Hit::Output(shape.id.clone(), port.clone())),
                Some((false, port, _)) => return Some(Hit::Input(shape.id.clone(), port.clone())),
                None => {}
            }
            if shape.rect.contains(world) {
                return Some(Hit::Node(shape.id.clone()));
            }
        }
        None
    }

    /// The wire a pointer at `world` is on, within `reach` world units of its line; the nearest
    /// when several are. A card drawn over a wire hides it, so the caller asks `hit` first.
    pub fn wire_at(&self, world: Point, reach: f64) -> Option<&EdgeShape> {
        self.edges
            .iter()
            .filter_map(|edge| {
                let distance = edge
                    .points
                    .windows(2)
                    .map(|pair| segment_distance(world, pair[0], pair[1]))
                    .fold(f64::INFINITY, f64::min);
                (distance <= reach).then_some((edge, distance))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(edge, _)| edge)
    }

    /// The nodes a rubber band from `a` to `b` touches, in drawing order.
    pub fn within(&self, a: Point, b: Point) -> Vec<String> {
        let band = Rect::spanning(a, b);
        self.nodes
            .iter()
            .filter(|shape| shape.rect.intersects(&band))
            .map(|shape| shape.id.clone())
            .collect()
    }

    /// The nodes in reading order, for Tab: top to bottom in bands of a row, then left to right.
    pub fn reading_order(&self, row: f64) -> Vec<String> {
        let mut order: Vec<&NodeShape> = self.nodes.iter().collect();
        order.sort_by(|a, b| {
            let band = |shape: &NodeShape| (shape.rect.y / row.max(1.0)).floor();
            band(a).total_cmp(&band(b)).then(a.rect.x.total_cmp(&b.rect.x))
        });
        order.into_iter().map(|shape| shape.id.clone()).collect()
    }
}

/// How far `at` is from the segment `a`–`b`.
fn segment_distance(at: Point, a: Point, b: Point) -> f64 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let length = dx * dx + dy * dy;
    let t = if length == 0.0 {
        0.0
    } else {
        (((at.x - a.x) * dx + (at.y - a.y) * dy) / length).clamp(0.0, 1.0)
    };
    (at.x - (a.x + t * dx)).hypot(at.y - (a.y + t * dy))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hit {
    Node(String),
    Input(String, String),
    Output(String, String),
}

/// Where a kind's fields show: the card writes one of them under its title (the kind's
/// `summary_field`, else the first request reference), and the side panel's Config tab groups
/// them as the code and the language it is in, the request, the first list, the environment and
/// every other field as additional settings. Decided by field kind and the descriptor alone, so a
/// new node kind needs no canvas code.
#[derive(Debug, Clone, Default)]
pub struct Sections<'a> {
    pub summary: Option<&'a FieldSpec>,
    /// The Choice field a code field names as its language.
    pub language: Option<&'a FieldSpec>,
    /// Scripts, queries and lists of cases, in the descriptor's order.
    pub code: Vec<&'a FieldSpec>,
    pub request: Option<&'a FieldSpec>,
    pub list: Option<&'a FieldSpec>,
    pub environment: Option<&'a FieldSpec>,
    pub settings: Vec<&'a FieldSpec>,
}

impl<'a> Sections<'a> {
    pub fn of(kind: &'a KindDescriptor) -> Self {
        let mut sections = Self::default();
        let language = kind.fields.iter().find_map(|field| match &field.kind {
            FieldKind::Code { language, .. } | FieldKind::CodeList { language, .. } => language.as_deref(),
            _ => None,
        });
        for field in kind.fields.iter() {
            match field.kind {
                FieldKind::Code { .. } | FieldKind::CodeList { .. } | FieldKind::Schema => sections.code.push(field),
                FieldKind::Choice { .. } if language == Some(field.key.as_ref()) => sections.language = Some(field),
                FieldKind::RequestRef if sections.request.is_none() => sections.request = Some(field),
                FieldKind::KeyValues if sections.list.is_none() => sections.list = Some(field),
                FieldKind::EnvironmentRef if sections.environment.is_none() => sections.environment = Some(field),
                _ => sections.settings.push(field),
            }
        }
        sections.summary = match kind.summary_field.as_deref() {
            Some(key) => kind.fields.iter().find(|field| field.key == key),
            None => sections.request,
        };
        sections
    }

    /// The code fields `config` shows: one kept for another language hides while it is not
    /// the one picked, as Evaluate keeps a script and a query.
    pub fn shown_code(&self, config: &Value) -> Vec<&'a FieldSpec> {
        let picked = self.language.map(|field| chosen(field, config));
        self.code
            .iter()
            .copied()
            .filter(|field| match &field.kind {
                FieldKind::Code {
                    shown_for: Some(shown_for),
                    ..
                } => picked.as_deref().is_none_or(|picked| picked == shown_for.as_ref()),
                _ => true,
            })
            .collect()
    }

    /// The field the card writes for `config`: the summary field, or the code field shown in its
    /// place when the summary is code kept for another language.
    pub fn summary_in(&self, config: &Value) -> Option<&'a FieldSpec> {
        let summary = self.summary?;
        if !matches!(summary.kind, FieldKind::Code { .. }) {
            return Some(summary);
        }
        let shown = self.shown_code(config);
        if shown.iter().any(|field| field.key == summary.key) {
            return Some(summary);
        }
        shown
            .into_iter()
            .find(|field| matches!(field.kind, FieldKind::Code { .. }))
            .or(Some(summary))
    }
}

/// What a Choice field reads in `config`: its value, else its first option, which is what the
/// engine applies.
pub fn chosen(field: &FieldSpec, config: &Value) -> String {
    let FieldKind::Choice { options, .. } = &field.kind else {
        return String::new();
    };
    config
        .get(field.key.as_ref())
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .or_else(|| options.first().map(AsRef::as_ref))
        .unwrap_or_default()
        .to_owned()
}

/// How the page names a Choice field's option: its label, when the descriptor gives one.
pub fn option_label(field: &FieldSpec, option: &str) -> Option<String> {
    let FieldKind::Choice { options, labels } = &field.kind else {
        return None;
    };
    let at = options.iter().position(|candidate| candidate == option)?;
    labels.get(at).map(ToString::to_string)
}

/// The most lines of code a card shows; the rest is in the side panel.
pub const CODE_LINES: usize = 6;

/// The lines of `code` a card shows, and whether there were more.
pub fn code_lines(code: &str) -> (Vec<String>, bool) {
    let lines: Vec<&str> = code.trim_end().lines().collect();
    let more = lines.len() > CODE_LINES;
    (lines.into_iter().take(CODE_LINES).map(str::to_owned).collect(), more)
}

/// A schema's top-level properties a card lists, each with the type it asks for (`?` after an
/// optional one), at most [`CODE_LINES`] of them, and whether there were more. A schema kept as
/// text is read as the JSON it holds.
pub fn schema_keys(schema: &Value) -> (Vec<(String, String)>, bool) {
    let parsed;
    let schema = match schema {
        Value::String(text) => {
            parsed = serde_json::from_str::<Value>(text).unwrap_or(Value::Null);
            &parsed
        }
        other => other,
    };
    let Some(properties) = schema.get("properties").and_then(Value::as_object) else {
        return (Vec::new(), false);
    };
    let required = |key: &str| {
        schema
            .get("required")
            .and_then(Value::as_array)
            .is_some_and(|keys| keys.iter().any(|candidate| candidate == key))
    };
    let keys = properties
        .iter()
        .take(CODE_LINES)
        .map(|(key, property)| {
            let kind = match property.get("type") {
                Some(Value::String(kind)) => kind.clone(),
                Some(Value::Array(kinds)) => kinds.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" | "),
                _ => String::new(),
            };
            let name = if required(key) { key.clone() } else { format!("{key}?") };
            (name, kind)
        })
        .collect();
    (keys, properties.len() > CODE_LINES)
}

/// The most variables a card lists open before it starts folded.
pub const FOLD_ABOVE: usize = 8;

/// How a node's card is drawn, from its kind alone: a kind with nothing in is an entry, its
/// grown outputs listed as rows; a sink shows its value; any other kind is a task whose fixed
/// ports share rows and whose grown inputs are its variables. A node of a kind this build does
/// not know is a task with every port on a row.
pub fn plan(node: &NodeView, kind: Option<&KindDescriptor>, config: &Value, failed: bool, folded: bool) -> Plan {
    let ids = |ports: &[PortView]| ports.iter().map(|port| port.id.clone()).collect::<Vec<_>>();
    let Some(kind) = kind else {
        return Plan {
            error: failed,
            left: ids(&node.inputs),
            right: ids(&node.outputs),
            ..Plan::default()
        };
    };
    let split = |ports: &[PortView], fixed: &[PortSpec]| {
        ports
            .iter()
            .map(|port| port.id.clone())
            .partition::<Vec<_>, _>(|id| fixed.iter().any(|spec| spec.id == *id))
    };
    let (fixed_in, grown_in) = split(&node.inputs, &kind.inputs);
    let (fixed_out, grown_out) = split(&node.outputs, &kind.outputs);
    let takes = !kind.inputs.is_empty() || kind.dynamic_ports.iter().any(|ports| ports.side == PortSide::Input);
    // An entry is a block whose outputs its config lists, as Start's are; a constant with one
    // fixed output draws as any other block.
    let grows_outputs = kind.dynamic_ports.iter().any(|ports| ports.side == PortSide::Output);
    let form = match kind.behaviour {
        Behaviour::Sink => Form::Sink,
        _ if !takes && grows_outputs => Form::Entry,
        _ => Form::Task,
    };
    let sections = Sections::of(kind);
    let summary = sections.summary_in(config);
    // A script shows in a box as tall as its lines, a schema as its keys and the line that opens
    // it; a list of cases shows on its output rows.
    let code = summary
        .and_then(|field| {
            let value = config.get(field.key.as_ref());
            match field.kind {
                FieldKind::Code { .. } => Some(
                    code_lines(value.and_then(Value::as_str).unwrap_or_default())
                        .0
                        .len()
                        .max(1),
                ),
                FieldKind::Schema => Some(schema_keys(value.unwrap_or(&Value::Null)).0.len() + 1),
                _ => None,
            }
        })
        .unwrap_or(0);
    let base = Plan {
        form,
        request: summary.is_some_and(|field| !matches!(field.kind, FieldKind::CodeList { .. })),
        code,
        error: failed,
        // A long list of variables starts folded to its "N variables" row, as Postman folds a
        // request's named inputs; a press on that row turns it the other way.
        folded: folded != (form == Form::Task && grown_in.len() > FOLD_ABOVE),
        ..Plan::default()
    };
    if form == Form::Entry {
        return Plan {
            title: fixed_out,
            left: fixed_in,
            list: grown_out,
            list_outputs: true,
            ..base
        };
    }
    // Outputs in the order the node lists them: Condition's cases come before its Default.
    Plan {
        left: fixed_in,
        right: ids(&node.outputs),
        list: grown_in,
        adds: Reading::of(kind).is_some(),
        ..base
    }
}

/// A straight run of a route: (vertical, across, start, end), `start` < `end` along the run.
type Segment = (bool, f64, f64, f64);

/// The runs drawn so far, by orientation and grid line: (source, across, start, end).
type Runs<'a> = HashMap<(bool, i64), Vec<(&'a str, f64, f64, f64)>>;

/// The grid line a run lies nearest: runs within a step of each other share one or neighbour.
fn grid_line(across: f64) -> i64 {
    (across / GRID).round() as i64
}

/// A route's straight runs.
fn segments(points: &[Point]) -> Vec<Segment> {
    points
        .windows(2)
        .filter_map(|pair| {
            let (a, b) = (pair[0], pair[1]);
            if a.x == b.x && a.y != b.y {
                Some((true, a.x, a.y.min(b.y), a.y.max(b.y)))
            } else if a.y == b.y && a.x != b.x {
                Some((false, a.y, a.x.min(b.x), a.x.max(b.x)))
            } else {
                None
            }
        })
        .collect()
}

/// Where "Auto layout" puts every node: a column per step from the nodes nothing feeds, each
/// column stacked top to bottom in the order the nodes stood, centred on the flow's first row.
/// A node in a loop stays in the column its first path reaches.
pub fn arrange(scene: &Scene) -> Vec<(String, Position)> {
    let mut column: Vec<usize> = vec![0; scene.nodes.len()];
    let positions: HashMap<&str, usize> = scene
        .nodes
        .iter()
        .enumerate()
        .map(|(at, shape)| (shape.id.as_str(), at))
        .collect();
    let index = |id: &str| positions.get(id).copied();
    // Longest path from a source, bounded by the node count so a loop cannot run forever.
    for _ in 0..scene.nodes.len() {
        let mut changed = false;
        for edge in &scene.edges {
            let (Some(from), Some(to)) = (index(&edge.source), index(&edge.target)) else {
                continue;
            };
            if from != to && column[to] < column[from] + 1 && column[from] + 1 < scene.nodes.len() {
                column[to] = column[from] + 1;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let Some(bounds) = scene.bounds() else {
        return Vec::new();
    };
    let columns = column.iter().copied().max().map_or(0, |last| last + 1);
    // Each column as wide as its widest card.
    let widths: Vec<f64> = (0..columns)
        .map(|at| {
            scene
                .nodes
                .iter()
                .zip(&column)
                .filter(|(_, column)| **column == at)
                .map(|(shape, _)| shape.rect.width)
                .fold(0.0, f64::max)
        })
        .collect();
    let mut placed = Vec::with_capacity(scene.nodes.len());
    for at in 0..columns {
        let mut stack: Vec<&NodeShape> = scene
            .nodes
            .iter()
            .zip(&column)
            .filter(|(_, column)| **column == at)
            .map(|(shape, _)| shape)
            .collect();
        stack.sort_by(|a, b| a.rect.y.total_cmp(&b.rect.y).then(a.rect.x.total_cmp(&b.rect.x)));
        let height: f64 =
            stack.iter().map(|shape| shape.rect.height).sum::<f64>() + STACK_GAP * stack.len().saturating_sub(1) as f64;
        let x = bounds.x + widths[..at].iter().map(|width| width + COLUMN_GAP).sum::<f64>();
        let mut y =
            snap(bounds.y + (scene.nodes.iter().map(|shape| shape.rect.height).fold(0.0, f64::max) - height) / 2.0);
        for shape in stack {
            placed.push((shape.id.clone(), Position { x: snap(x), y }));
            y = snap(y + shape.rect.height + STACK_GAP);
        }
    }
    placed
}

#[cfg(test)]
mod tests {
    use protocol::flow::FlowDocument;
    use protocol::sample;

    use super::*;
    use crate::model::flow::geometry::midpoint;

    const ROW: f64 = 28.0;

    fn scene() -> Scene {
        laid_out(&HashSet::new())
    }

    fn laid_out(failed: &HashSet<String>) -> Scene {
        let catalog = sample::named("flows").unwrap_or_else(|| unreachable!());
        let document = sample::document(&catalog, sample::SAMPLE_FLOW_ID).unwrap_or_else(|| unreachable!());
        let data: FlowDocument = serde_json::from_value(document.data).unwrap_or_else(|_| unreachable!());
        Scene::of(
            &data.doc,
            data.view.as_ref().unwrap_or_else(|| unreachable!()),
            &sample::flow_kinds(),
            ROW,
            failed,
            &HashSet::new(),
        )
    }

    #[test]
    fn given_the_fixture_flow_when_laid_out_then_every_connection_is_an_edge_between_its_ports() {
        let scene = scene();

        assert_eq!(scene.nodes.len(), 5);
        assert_eq!(scene.edges.len(), 6);
        for edge in &scene.edges {
            let from = scene
                .node(&edge.source)
                .and_then(|shape| shape.output(&edge.source_port));
            let to = scene
                .node(&edge.target)
                .and_then(|shape| shape.input(&edge.target_port));
            assert_eq!(edge.points.first().copied(), from);
            assert_eq!(edge.points.last().copied(), to);
        }
    }

    #[test]
    fn given_the_fixture_flow_when_laid_out_then_its_edges_are_straight_lines_or_one_s() {
        let scene = scene();

        // Start's url feeds both requests, so one of its wires has to go round the other.
        let around = scene.edges.iter().filter(|edge| edge.points.len() > 4).count();
        assert!(around <= 1, "{around} edges go round a card");
        let straight = scene.edges.iter().filter(|edge| edge.points.len() == 2).count();
        assert!(straight >= 2, "only {straight} straight edges");
    }

    #[test]
    fn given_wires_from_two_sources_when_laid_out_then_no_two_share_a_run() {
        let scene = scene();
        let runs: Vec<(&str, Segment)> = scene
            .edges
            .iter()
            .flat_map(|edge| {
                segments(&edge.points)
                    .into_iter()
                    .map(|run| (edge.source.as_str(), run))
            })
            .collect();

        for (i, (owner, a)) in runs.iter().enumerate() {
            for (other, b) in &runs[i + 1..] {
                let gap = if a.0 { GRID } else { 0.0 };
                let touching = a.0 == b.0 && (a.1 - b.1).abs() < GRID && a.2 < b.3 + gap && b.2 < a.3 + gap;
                assert!(owner == other || !touching, "{a:?} and {b:?} share a run");
            }
        }
    }

    #[test]
    fn given_two_wires_into_one_port_when_laid_out_then_each_turns_in_its_own_lane() {
        let catalog = sample::named("flows").unwrap_or_else(|| unreachable!());
        let document = sample::document(&catalog, sample::SAMPLE_FLOW_ID).unwrap_or_else(|| unreachable!());
        let mut data: FlowDocument = serde_json::from_value(document.data).unwrap_or_else(|_| unreachable!());
        // Login's right edge under Start's, and the viewer clear below everything: both wires
        // would turn halfway on one line but for their lanes.
        for (node, x, y) in [("l0gin001", -80, 400), ("v1ewer01", 1600, 1200)] {
            if let Some(pos) = data.doc.pointer_mut(&format!("/flow/nodes/{node}/pos")) {
                *pos = serde_json::json!({"x": x, "y": y});
            }
        }
        let links = data
            .doc
            .pointer_mut("/flow/connections")
            .and_then(Value::as_object_mut)
            .unwrap_or_else(|| unreachable!());
        for (id, source, port) in [
            ("tw0in001", "st4rt001", "output|in0usr01"),
            ("tw0in002", "l0gin001", "success"),
        ] {
            links.insert(
                id.to_owned(),
                serde_json::json!({"source": source, "sourcePort": port, "target": "v1ewer01", "targetPort": "value"}),
            );
        }

        let scene = Scene::of(
            &data.doc,
            data.view.as_ref().unwrap_or_else(|| unreachable!()),
            &sample::flow_kinds(),
            ROW,
            &HashSet::new(),
            &HashSet::new(),
        );

        let turns = |id: &str| -> Vec<f64> {
            let edge = scene
                .edges
                .iter()
                .find(|edge| edge.id == id)
                .unwrap_or_else(|| unreachable!());
            segments(&edge.points)
                .into_iter()
                .filter(|run| run.0)
                .map(|run| run.1)
                .collect()
        };
        let (start, login) = (turns("tw0in001"), turns("tw0in002"));
        assert!(!start.is_empty() && !login.is_empty(), "{start:?} {login:?}");
        assert!(
            start
                .iter()
                .all(|x| login.iter().all(|other| (x - other).abs() >= GRID)),
            "{start:?} and {login:?} turn on one line"
        );
    }

    #[test]
    fn given_a_request_node_when_laid_out_then_its_card_has_a_summary_and_its_fields_go_to_the_panel() {
        let scene = scene();
        let kinds = sample::flow_kinds();
        let request = kinds
            .iter()
            .find(|kind| kind.type_id == "task/http-request@2")
            .unwrap_or_else(|| unreachable!());
        let sections = Sections::of(request);

        let login = scene
            .node("l0gin001")
            .map(|shape| shape.plan.clone())
            .unwrap_or_default();
        assert!(login.request && !login.error);
        assert_eq!(login.form, Form::Task);
        assert_eq!(login.left, ["@"]);
        assert_eq!(login.right, ["success", "failure"]);
        assert_eq!(login.list, ["requestVariables|v0url001"]);
        let start = scene
            .node("st4rt001")
            .map(|shape| shape.plan.clone())
            .unwrap_or_default();
        assert_eq!(start.form, Form::Entry);
        assert!(!start.request && start.list_outputs);
        assert_eq!(start.title, ["success"]);
        assert_eq!(scene.node("v1ewer01").map(|shape| shape.plan.form), Some(Form::Sink));
        assert_eq!(sections.summary.map(|field| field.key.as_ref()), Some("element"));
        assert_eq!(sections.list.map(|field| field.key.as_ref()), Some("requestVariables"));
        assert_eq!(
            sections.environment.map(|field| field.key.as_ref()),
            Some("environment")
        );
        let settings: Vec<&str> = sections.settings.iter().map(|field| field.key.as_ref()).collect();
        assert_eq!(settings, ["parseBody", "scriptsModifyEnvVars", "ignoreTestResults"]);
    }

    #[test]
    fn given_a_kind_with_a_summary_field_when_sectioned_then_the_card_writes_that_field() {
        let kinds = sample::flow_kinds();
        let value = kinds
            .iter()
            .find(|kind| kind.type_id == "value/reference@2")
            .unwrap_or_else(|| unreachable!());

        assert_eq!(
            Sections::of(value).summary.map(|field| field.key.as_ref()),
            Some("value")
        );
    }

    fn kind_of(type_id: &str) -> KindDescriptor {
        sample::flow_kinds()
            .into_iter()
            .find(|kind| kind.type_id == type_id)
            .unwrap_or_else(|| unreachable!())
    }

    #[test]
    fn given_evaluate_when_its_language_changes_then_the_card_and_panel_show_that_languages_code() {
        let evaluate = kind_of("logic/manipulate@1");
        let sections = Sections::of(&evaluate);
        let keys = |fields: Vec<&FieldSpec>| fields.iter().map(|field| field.key.to_string()).collect::<Vec<_>>();

        assert_eq!(sections.language.map(|field| field.key.as_ref()), Some("language"));
        assert_eq!(keys(sections.shown_code(&Value::Null)), ["tscript"]);
        assert_eq!(
            keys(sections.shown_code(&serde_json::json!({ "language": "fql" }))),
            ["query"]
        );
        assert_eq!(
            sections
                .summary_in(&serde_json::json!({ "language": "fql" }))
                .map(|field| field.key.as_ref()),
            Some("query")
        );
        assert!(sections.settings.iter().all(|field| field.key != "language"));
    }

    #[test]
    fn given_a_long_script_when_its_card_is_planned_then_the_box_shows_six_lines() {
        let evaluate = kind_of("logic/manipulate@1");
        let node = super::super::edit::provisional(
            "3val0001",
            &evaluate.type_id,
            &Value::Null,
            std::slice::from_ref(&evaluate),
        );
        let lines = |count: usize| {
            let script = (0..count)
                .map(|line| format!("const v{line} = {line};"))
                .collect::<Vec<_>>()
                .join("\n");
            plan(
                &node,
                Some(&evaluate),
                &serde_json::json!({ "tscript": script }),
                false,
                false,
            )
            .code
        };

        assert_eq!(lines(0), 1);
        assert_eq!(lines(3), 3);
        assert_eq!(lines(20), CODE_LINES);
        assert_eq!(
            code_lines("a\nb\nc\nd\ne\nf\ng"),
            (["a", "b", "c", "d", "e", "f"].map(str::to_owned).to_vec(), true)
        );
    }

    #[test]
    fn given_a_request_using_more_variables_than_fit_when_planned_then_its_list_starts_folded() {
        let request = &kind_of("task/http-request@2");
        let used = |count: usize| {
            let entries = (0..count)
                .map(|at| serde_json::json!({ "id": format!("v{at:07}"), "key": format!("var_{at}") }))
                .collect::<Vec<_>>();
            let config = serde_json::json!({ "requestVariables": entries });
            let node =
                super::super::edit::provisional("r3qst001", &request.type_id, &config, std::slice::from_ref(request));
            move |pressed: bool| plan(&node, Some(request), &config, false, pressed).folded
        };

        assert!(!used(FOLD_ABOVE)(false));
        assert!(used(FOLD_ABOVE + 1)(false));
        assert!(!used(FOLD_ABOVE + 1)(true));
        assert!(used(FOLD_ABOVE)(true));
    }

    #[test]
    fn given_a_condition_when_planned_then_its_cases_come_before_default_and_no_box_is_drawn() {
        let condition = kind_of("preman/condition@1");
        let config = serde_json::json!({ "conditions": [
            { "id": "c1", "title": "Paid", "expression": "data.paid" },
            { "id": "c2", "title": "Late", "expression": "data.late" },
        ] });
        let node = super::super::edit::provisional(
            "c0nd0001",
            &condition.type_id,
            &config,
            std::slice::from_ref(&condition),
        );
        let plan = plan(&node, Some(&condition), &config, false, false);

        assert_eq!(plan.right, ["conditions|c1", "conditions|c2", "default"]);
        assert!(!plan.request);
    }

    #[test]
    fn given_a_validate_schema_when_planned_then_the_card_lists_its_top_level_keys_and_an_edit_line() {
        let validate = kind_of("preman/validate@1");
        let schema = serde_json::json!({
            "type": "object",
            "properties": { "pet": { "type": "object" }, "age": { "type": ["integer", "null"] } },
            "required": ["pet"],
        });
        let config = serde_json::json!({ "schema": schema });
        let node =
            super::super::edit::provisional("v4lid001", &validate.type_id, &config, std::slice::from_ref(&validate));
        let planned = plan(&node, Some(&validate), &config, false, false);

        assert_eq!(
            schema_keys(&schema),
            (
                vec![
                    ("pet".to_owned(), "object".to_owned()),
                    ("age?".to_owned(), "integer | null".to_owned())
                ],
                false
            )
        );
        assert_eq!(schema_keys(&Value::String(schema.to_string())).0.len(), 2);
        assert!(planned.request);
        assert_eq!(planned.code, 3);
        assert_eq!(plan(&node, Some(&validate), &Value::Null, false, false).code, 1);
        assert_eq!(planned.right, ["pass", "fail"]);
    }

    #[test]
    fn given_a_failed_node_when_laid_out_then_its_card_grows_by_the_error_line() {
        let calm = scene();
        let failed = laid_out(&HashSet::from(["l0gin001".to_owned()]));
        let height = |scene: &Scene| scene.node("l0gin001").map(|shape| shape.rect.height);

        assert!(failed.node("l0gin001").is_some_and(|shape| shape.plan.error));
        assert!(height(&failed) > height(&calm));
    }

    #[test]
    fn given_the_fixture_flow_when_arranged_then_columns_follow_the_edges_and_nothing_overlaps() {
        let scene = scene();
        let placed = arrange(&scene);
        let x = |id: &str| {
            placed
                .iter()
                .find(|(node, _)| node == id)
                .map(|(_, pos)| pos.x)
                .unwrap_or_else(|| unreachable!())
        };

        assert_eq!(placed.len(), 5);
        assert!(x("st4rt001") < x("l0gin001"));
        assert!(x("l0gin001") < x("pr0f1le1"));
        assert!(x("pr0f1le1") < x("0utput01"));
        assert_eq!(x("0utput01"), x("v1ewer01"));
        let rects: Vec<Rect> = placed
            .iter()
            .map(|(id, pos)| {
                let height = scene.node(id).map_or(0.0, |shape| shape.rect.height);
                Rect {
                    x: pos.x,
                    y: pos.y,
                    width: scene.node(id).map_or(0.0, |shape| shape.rect.width),
                    height,
                }
            })
            .collect();
        for (index, a) in rects.iter().enumerate() {
            assert!(rects[index + 1..].iter().all(|b| !a.intersects(b)));
        }
    }

    #[test]
    fn given_a_point_on_a_port_when_hit_then_the_port_wins_over_its_node() {
        let scene = scene();
        let login = scene.node("l0gin001").cloned().unwrap_or_else(|| unreachable!());
        let port = login.output("success").unwrap_or_default();

        assert_eq!(
            scene.hit(port, 1.0),
            Some(Hit::Output("l0gin001".to_owned(), "success".to_owned()))
        );
        assert_eq!(
            scene.hit(Point::new(login.rect.x + 40.0, login.rect.y + 4.0), 1.0),
            Some(Hit::Node("l0gin001".to_owned()))
        );
        assert_eq!(scene.hit(Point::new(-500.0, -500.0), 1.0), None);
    }

    #[test]
    fn given_a_zoomed_out_canvas_when_a_press_lands_beside_a_dot_then_the_nearest_port_is_hit() {
        let scene = scene();
        let login = scene.node("l0gin001").cloned().unwrap_or_else(|| unreachable!());
        let success = login.output("success").unwrap_or_default();
        let beside = Point::new(success.x + PORT_REACH * 1.5, success.y + 2.0);

        assert_eq!(scene.hit(beside, 1.0), None);
        assert_eq!(
            scene.hit(beside, 0.25),
            Some(Hit::Output("l0gin001".to_owned(), "success".to_owned()))
        );
    }

    #[test]
    fn given_a_pointer_beside_a_wire_when_asked_then_the_wire_within_reach_is_the_answer() {
        let scene = scene();
        let wire = scene
            .edges
            .iter()
            .find(|edge| edge.id == "c0nn0006")
            .cloned()
            .unwrap_or_else(|| unreachable!());
        let middle = midpoint(&wire.points);
        let beside = Point::new(middle.x, middle.y + 3.0);

        assert_eq!(
            scene.wire_at(beside, 5.0).map(|edge| edge.id.as_str()),
            Some("c0nn0006")
        );
        assert_eq!(scene.wire_at(beside, 2.0), None);
    }

    #[test]
    fn given_a_band_when_dragged_then_the_nodes_it_touches_are_selected() {
        let scene = scene();

        assert_eq!(
            scene.within(Point::new(1150.0, -100.0), Point::new(1500.0, 400.0)),
            vec!["0utput01".to_owned(), "v1ewer01".to_owned()]
        );
    }

    #[test]
    fn given_bounds_when_fitted_then_they_are_centred_and_never_magnified() {
        let bounds = Rect {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 100.0,
        };
        let screen = Insets::default().area(1000.0, 600.0);
        let viewport = Viewport::fit(bounds, screen);

        assert_eq!(viewport.zoom, 1.0);
        assert_eq!((viewport.x, viewport.y), (450.0, 250.0));
        let wide = Viewport::fit(
            Rect {
                width: 1100.0,
                ..bounds
            },
            screen,
        );
        assert!(wide.zoom < 1.0 && wide.zoom > FIT_MIN_ZOOM);
        let left = wide.x + bounds.x * wide.zoom;
        assert!(
            (left - FIT_EDGE).abs() < 1e-9,
            "a shrunk flow keeps only the edge: {left}"
        );
    }

    #[test]
    fn given_a_rail_and_a_drawer_when_fitted_then_the_flow_stays_out_from_under_them() {
        let bounds = Rect {
            x: 0.0,
            y: 0.0,
            width: 1300.0,
            height: 500.0,
        };
        let insets = Insets {
            left: 0.0,
            top: 0.0,
            right: 60.0,
            bottom: 300.0,
        };
        let area = insets.area(1200.0, 800.0);
        let viewport = Viewport::fit(bounds, area);

        let right = viewport.x + bounds.right() * viewport.zoom;
        let bottom = viewport.y + bounds.bottom() * viewport.zoom;
        assert!(
            viewport.zoom < 1.0 && viewport.zoom >= FIT_MIN_ZOOM,
            "{}",
            viewport.zoom
        );
        assert!(right <= area.right() + 1e-9, "{right} runs under the rail");
        assert!(bottom <= area.bottom() + 1e-9, "{bottom} runs under the drawer");
    }

    #[test]
    fn given_a_card_under_the_rail_when_revealed_then_it_pans_just_far_enough() {
        let area = Insets {
            right: 60.0,
            bottom: 200.0,
            ..Insets::default()
        }
        .area(1000.0, 800.0);
        let card = Rect {
            x: 900.0,
            y: 100.0,
            width: 300.0,
            height: 200.0,
        };
        let viewport = Viewport::default().reveal(card, 40.0, 100.0, area);

        assert_eq!(viewport.x, 940.0 - 1200.0);
        assert_eq!(viewport.y, 0.0);
        let inside = Viewport::default().reveal(Rect { x: 100.0, ..card }, 40.0, 100.0, area);
        assert_eq!(inside, Viewport::default());
        let tall = Rect { height: 900.0, ..card };
        let top = Viewport::default().reveal(tall, 40.0, 100.0, area).y;
        assert_eq!(top, 0.0 - 60.0, "a card too tall keeps its top in view");
    }

    #[test]
    fn given_a_panel_hung_under_a_card_when_measured_then_its_room_ends_where_the_drawer_starts() {
        let viewport = Viewport {
            x: 0.0,
            y: 100.0,
            zoom: 2.0,
        };

        assert_eq!(
            viewport.room_below(150.0, 600.0),
            100.0,
            "screen 400 to 600 is 100 at zoom 2"
        );
        assert_eq!(
            viewport.room_below(300.0, 600.0),
            0.0,
            "a panel starting under the drawer has none"
        );
    }

    #[test]
    fn given_little_room_under_a_card_when_its_panel_hangs_then_it_rises_over_the_card_instead_of_running_under() {
        let hang = Hang {
            gap: 8.0,
            chrome: 40.0,
            least: 120.0,
            most: 288.0,
        };
        let card = Rect {
            x: 0.0,
            y: 0.0,
            width: 300.0,
            height: 200.0,
        };
        let at = |bottom: f64| Viewport::default().hang(card, bottom, hang);

        assert_eq!(at(1000.0), (208.0, 288.0), "room to spare: under the card, at most");
        assert_eq!(at(400.0), (208.0, 152.0), "under the card, scrolling in what is left");
        assert_eq!(at(300.0), (140.0, 120.0), "rises just enough to show the least");
        let short = Rect { height: 50.0, ..card };
        assert_eq!(
            Viewport::default().hang(short, 100.0, hang),
            (0.0, 60.0),
            "never above the card's own top"
        );
    }

    #[test]
    fn given_a_flow_wider_than_readable_when_fitted_then_it_stays_readable_and_starts_in_view() {
        let bounds = Rect {
            x: 100.0,
            y: 0.0,
            width: 4000.0,
            height: 200.0,
        };
        let viewport = Viewport::fit(bounds, Insets::default().area(800.0, 600.0));

        assert_eq!(viewport.zoom, FIT_MIN_ZOOM);
        let start = viewport.to_world(Point::new(FIT_EDGE, 300.0));
        assert!((start.x - 100.0).abs() < 1e-9 && (start.y - 100.0).abs() < 1e-9);
    }

    #[test]
    fn given_a_flow_too_large_to_read_whole_when_the_scene_is_fitted_then_its_start_card_is_in_view() {
        let scene = scene();
        let area = Insets {
            right: 60.0,
            bottom: 300.0,
            ..Insets::default()
        }
        .area(700.0, 600.0);
        let viewport = scene.fit(area).unwrap_or_else(|| unreachable!());
        let start = scene.start().unwrap_or_else(|| unreachable!()).rect;
        let (left, top) = (
            start.x * viewport.zoom + viewport.x,
            start.y * viewport.zoom + viewport.y,
        );

        assert_eq!(viewport.zoom, FIT_MIN_ZOOM);
        assert!(
            left >= area.x && left + start.width * viewport.zoom <= area.right(),
            "{left}"
        );
        assert!(
            top >= area.y && top + start.height * viewport.zoom <= area.bottom(),
            "{top}"
        );
    }

    #[test]
    fn given_a_zoom_at_a_point_when_applied_then_the_world_point_under_it_stays() {
        let viewport = Viewport {
            x: 30.0,
            y: -20.0,
            zoom: 1.0,
        };
        let screen = Point::new(200.0, 120.0);
        let zoomed = viewport.zoomed_at(screen, 1.5);

        assert_eq!(zoomed.to_world(screen), viewport.to_world(screen));
        assert_eq!(viewport.zoomed_at(screen, 100.0).zoom, MAX_ZOOM);
    }

    #[test]
    fn given_nodes_when_tabbed_then_the_order_reads_top_to_bottom_then_left_to_right() {
        assert_eq!(
            scene().reading_order(ROW),
            ["pr0f1le1", "v1ewer01", "l0gin001", "st4rt001", "0utput01"]
        );
    }
}
