//! The canvas as a picture: which nodes and edges are drawn where, the pan and zoom that place
//! them on screen, and what a pointer at a point is over. Pure, so the e2e suite and the perf
//! budget can trust a coordinate without a browser.

use std::collections::HashSet;

use protocol::flow::{FieldKind, FieldSpec, FlowView, KindDescriptor, Position};
use serde_json::Value;

use super::edit::{connections, node_position};
use super::geometry::{GRID, HANDLE_HEIGHT, NODE_WIDTH, NodeShape, Parts, Point, Rect, route, snap};

pub const MIN_ZOOM: f64 = 0.25;
pub const MAX_ZOOM: f64 = 2.0;
/// The space `fit` leaves around the flow, in screen pixels.
const FIT_MARGIN: f64 = 96.0;
/// How far from a port's centre a pointer still picks the port, in world pixels.
const PORT_REACH: f64 = HANDLE_HEIGHT;
/// The room `arrange` leaves between columns and between the nodes of one column.
const COLUMN_GAP: f64 = 96.0;
const STACK_GAP: f64 = 48.0;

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

    /// The viewport that shows all of `bounds` centred in a `width` × `height` canvas, never
    /// zoomed in past 1.
    pub fn fit(bounds: Rect, width: f64, height: f64) -> Self {
        let room_x = (width - FIT_MARGIN * 2.0).max(1.0);
        let room_y = (height - FIT_MARGIN * 2.0).max(1.0);
        let zoom = (room_x / bounds.width.max(1.0))
            .min(room_y / bounds.height.max(1.0))
            .clamp(MIN_ZOOM, 1.0);
        Self {
            x: (width - bounds.width * zoom) / 2.0 - bounds.x * zoom,
            y: (height - bounds.height * zoom) / 2.0 - bounds.y * zoom,
            zoom,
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
    /// `expanded` names the nodes whose additional settings are open.
    pub fn of(doc: &Value, view: &FlowView, kinds: &[KindDescriptor], row: f64, expanded: &HashSet<String>) -> Self {
        let nodes: Vec<NodeShape> = view
            .nodes
            .iter()
            .map(|node| {
                let at = node_position(doc, &node.id)
                    .map(|pos| Point::new(pos.x, pos.y))
                    .unwrap_or_default();
                let parts = kinds
                    .iter()
                    .find(|kind| kind.type_id == node.type_id)
                    .map(|kind| Sections::of(kind).parts(expanded.contains(&node.id)))
                    .unwrap_or_default();
                NodeShape::of(node, at, parts, row)
            })
            .collect();
        let find = |id: &str| nodes.iter().find(|shape| shape.id == id);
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
        let edges = ends
            .iter()
            .map(|(id, source, source_port, target, target_port, from, to)| {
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
                // The edges into one node, top port first, each a grid step aside of the next.
                let into: Vec<f64> = ends
                    .iter()
                    .filter(|other| other.3 == *target)
                    .map(|other| other.6.y)
                    .collect();
                let rank = into.iter().filter(|y| **y < to.y).count() as f64;
                let lane = (rank - (into.len() as f64 - 1.0) / 2.0) * GRID;
                EdgeShape {
                    id: id.clone(),
                    source: source.clone(),
                    source_port: source_port.clone(),
                    target: target.clone(),
                    target_port: target_port.clone(),
                    points: route(*from, *to, below, &others, lane),
                }
            })
            .collect();
        Self { nodes, edges }
    }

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hit {
    Node(String),
    Input(String, String),
    Output(String, String),
}

/// Which of a kind's fields a card shows where: the first request reference as the selector box,
/// the first list's count and the environment in the footer, every other field under
/// "Additional settings". Decided by field kind alone, so a new node kind needs no canvas code.
#[derive(Debug, Clone, Default)]
pub struct Sections<'a> {
    pub selector: Option<&'a FieldSpec>,
    pub list: Option<&'a FieldSpec>,
    pub environment: Option<&'a FieldSpec>,
    pub settings: Vec<&'a FieldSpec>,
}

impl<'a> Sections<'a> {
    pub fn of(kind: &'a KindDescriptor) -> Self {
        let mut sections = Self::default();
        for field in kind.fields.iter() {
            match field.kind {
                FieldKind::RequestRef if sections.selector.is_none() => sections.selector = Some(field),
                FieldKind::KeyValues if sections.list.is_none() => sections.list = Some(field),
                FieldKind::EnvironmentRef if sections.environment.is_none() => sections.environment = Some(field),
                _ => sections.settings.push(field),
            }
        }
        sections
    }

    pub fn parts(&self, expanded: bool) -> Parts {
        Parts {
            selector: self.selector.is_some(),
            footer: self.list.is_some() || self.environment.is_some(),
            settings: self.settings.len(),
            expanded,
        }
    }
}

/// Where "Auto layout" puts every node: a column per step from the nodes nothing feeds, each
/// column stacked top to bottom in the order the nodes stood, centred on the flow's first row.
/// A node in a loop stays in the column its first path reaches.
pub fn arrange(scene: &Scene) -> Vec<(String, Position)> {
    let mut column: Vec<usize> = vec![0; scene.nodes.len()];
    let index = |id: &str| scene.nodes.iter().position(|shape| shape.id == id);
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
        let x = bounds.x + at as f64 * (NODE_WIDTH + COLUMN_GAP);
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

    const ROW: f64 = 28.0;

    fn scene() -> Scene {
        let catalog = sample::named("flows").unwrap_or_else(|| unreachable!());
        let document = sample::document(&catalog, sample::SAMPLE_FLOW_ID).unwrap_or_else(|| unreachable!());
        let data: FlowDocument = serde_json::from_value(document.data).unwrap_or_else(|_| unreachable!());
        Scene::of(
            &data.doc,
            data.view.as_ref().unwrap_or_else(|| unreachable!()),
            &sample::flow_kinds(),
            ROW,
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
    fn given_a_request_node_when_laid_out_then_its_card_has_a_selector_a_footer_and_settings() {
        let scene = scene();

        let login = scene.node("l0gin001").map(|shape| shape.parts);
        assert_eq!(
            login,
            Some(Parts {
                selector: true,
                footer: true,
                settings: 2,
                expanded: false
            })
        );
        assert!(scene.node("st4rt001").is_some_and(|shape| !shape.parts.selector));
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
                    width: NODE_WIDTH,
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
    fn given_a_band_when_dragged_then_the_nodes_it_touches_are_selected() {
        let scene = scene();

        assert_eq!(
            scene.within(Point::new(880.0, -10.0), Point::new(1300.0, 400.0)),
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
        let viewport = Viewport::fit(bounds, 1000.0, 600.0);

        assert_eq!(viewport.zoom, 1.0);
        assert_eq!((viewport.x, viewport.y), (450.0, 250.0));
        let wide = Viewport::fit(
            Rect {
                width: 1900.0 + NODE_WIDTH,
                ..bounds
            },
            1000.0,
            600.0,
        );
        assert!(wide.zoom < 1.0 && wide.zoom >= MIN_ZOOM);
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
            ["l0gin001", "st4rt001", "pr0f1le1", "0utput01", "v1ewer01"]
        );
    }
}
