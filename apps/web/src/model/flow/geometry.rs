//! Where a node, its ports and its edges are drawn: a pure function of the node's view, its saved
//! position and the density's row height. Nothing is measured from the DOM (plan 034, decision
//! 21), so a hit test, a fit and an edge route agree with what is painted without a layout pass.

use protocol::flow::{NodeId, NodeView, PortId};

/// Every node is this wide; a title that does not fit is truncated.
pub const NODE_WIDTH: f64 = 232.0;
/// A port's dot, centred on the node's edge.
pub const PORT_DOT: f64 = 8.0;
/// The radius an edge turns with.
pub const ELBOW: f64 = 6.0;
/// How far an arrow key nudges a node, and the step a dropped node snaps to.
pub const GRID: f64 = 8.0;
/// The straight run out of an output and into an input before an edge turns.
const STUB: f64 = 16.0;
/// How far below both nodes an edge that runs backwards travels.
const CLEARANCE: f64 = 24.0;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
}

/// A rectangle in world coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub fn right(&self) -> f64 {
        self.x + self.width
    }

    pub fn bottom(&self) -> f64 {
        self.y + self.height
    }

    pub fn contains(&self, point: Point) -> bool {
        point.x >= self.x && point.x <= self.right() && point.y >= self.y && point.y <= self.bottom()
    }

    pub fn intersects(&self, other: &Rect) -> bool {
        self.x <= other.right() && other.x <= self.right() && self.y <= other.bottom() && other.y <= self.bottom()
    }

    /// The rectangle two corners span, in whichever order a drag gave them.
    pub fn spanning(a: Point, b: Point) -> Self {
        Self {
            x: a.x.min(b.x),
            y: a.y.min(b.y),
            width: (a.x - b.x).abs(),
            height: (a.y - b.y).abs(),
        }
    }

    pub fn union(&self, other: &Rect) -> Self {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Self {
            x,
            y,
            width: self.right().max(other.right()) - x,
            height: self.bottom().max(other.bottom()) - y,
        }
    }
}

/// One node as drawn: its box and where each port's dot sits, in world coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeShape {
    pub id: NodeId,
    pub rect: Rect,
    /// Whether a second row under the header names what the node runs (a request's verb and path).
    pub summary: bool,
    pub inputs: Vec<(PortId, Point)>,
    pub outputs: Vec<(PortId, Point)>,
}

impl NodeShape {
    /// The header row, the summary row when there is one, then one row per port pair: inputs down
    /// the left edge, outputs down the right, sharing rows.
    pub fn of(view: &NodeView, at: Point, summary: bool, row: f64) -> Self {
        let first = row * if summary { 2.0 } else { 1.0 };
        let rows = view.inputs.len().max(view.outputs.len());
        let centre = |index: usize| at.y + first + row * index as f64 + row / 2.0;
        Self {
            id: view.id.clone(),
            rect: Rect {
                x: at.x,
                y: at.y,
                width: NODE_WIDTH,
                height: first + row * rows as f64,
            },
            summary,
            inputs: view
                .inputs
                .iter()
                .enumerate()
                .map(|(index, port)| (port.id.clone(), Point::new(at.x, centre(index))))
                .collect(),
            outputs: view
                .outputs
                .iter()
                .enumerate()
                .map(|(index, port)| (port.id.clone(), Point::new(at.x + NODE_WIDTH, centre(index))))
                .collect(),
        }
    }

    pub fn input(&self, port: &str) -> Option<Point> {
        self.inputs.iter().find(|(id, _)| id == port).map(|(_, at)| *at)
    }

    pub fn output(&self, port: &str) -> Option<Point> {
        self.outputs.iter().find(|(id, _)| id == port).map(|(_, at)| *at)
    }
}

/// The orthogonal route from an output at `from` to an input at `to`, around the boxes in `others`
/// (every node but the two it joins). A forward edge turns once, halfway and `lane` aside so the
/// edges into one node never share a vertical run, or else nearer an end; when every single turn
/// crosses a node it leaves and arrives on short stubs and runs above or below the nodes in its
/// way. An edge into a node left of its source runs under `below` (the lower of the two nodes'
/// bottoms) and comes back in from the left, so it never crosses either node.
pub fn route(from: Point, to: Point, below: f64, others: &[Rect], lane: f64) -> Vec<Point> {
    let clear = |points: &[Point]| {
        points
            .windows(2)
            .all(|pair| others.iter().all(|rect| !crosses(pair[0], pair[1], rect)))
    };
    if to.x - from.x >= STUB * 2.0 {
        if (to.y - from.y).abs() < f64::EPSILON && clear(&[from, to]) {
            return vec![from, to];
        }
        let (first, last) = (from.x + STUB, to.x - STUB);
        let middle = ((from.x + to.x) / 2.0 + lane).round().clamp(first, last);
        for turn in [middle, last, first] {
            let points = vec![from, Point::new(turn, from.y), Point::new(turn, to.y), to];
            if clear(&points) {
                return points;
            }
        }
        let blocking: Vec<&Rect> = others
            .iter()
            .filter(|rect| rect.x < last && rect.right() > first)
            .collect();
        let above = blocking.iter().map(|rect| rect.y).fold(from.y.min(to.y), f64::min) - CLEARANCE;
        let under = blocking
            .iter()
            .map(|rect| rect.bottom())
            .fold(from.y.max(to.y), f64::max)
            + CLEARANCE;
        let travel = |y: f64| (from.y - y).abs() + (to.y - y).abs();
        let run = if travel(above) < travel(under) { above } else { under } + lane;
        return vec![
            from,
            Point::new(first, from.y),
            Point::new(first, run),
            Point::new(last, run),
            Point::new(last, to.y),
            to,
        ];
    }
    let under = below + CLEARANCE;
    vec![
        from,
        Point::new(from.x + STUB, from.y),
        Point::new(from.x + STUB, under),
        Point::new(to.x - STUB, under),
        Point::new(to.x - STUB, to.y),
        to,
    ]
}

/// The SVG path of a route, every corner rounded by `ELBOW` or by half the shorter of its two
/// segments, whichever is smaller, so a short jog never overshoots.
pub fn path(points: &[Point]) -> String {
    let Some(first) = points.first() else {
        return String::new();
    };
    let mut d = format!("M{} {}", first.x, first.y);
    for window in points.windows(3) {
        let [before, corner, after] = [window[0], window[1], window[2]];
        let into = distance(before, corner);
        let out = distance(corner, after);
        let radius = ELBOW.min(into / 2.0).min(out / 2.0);
        let start = toward(corner, before, radius);
        let end = toward(corner, after, radius);
        d.push_str(&format!(
            " L{} {} Q{} {} {} {}",
            start.x, start.y, corner.x, corner.y, end.x, end.y
        ));
    }
    if let Some(last) = points.last().filter(|_| points.len() > 1) {
        d.push_str(&format!(" L{} {}", last.x, last.y));
    }
    d
}

/// The point halfway along a route, where its packet count is written.
pub fn midpoint(points: &[Point]) -> Point {
    let total: f64 = points.windows(2).map(|pair| distance(pair[0], pair[1])).sum();
    let mut left = total / 2.0;
    for pair in points.windows(2) {
        let length = distance(pair[0], pair[1]);
        if length >= left && length > 0.0 {
            return toward(pair[0], pair[1], left);
        }
        left -= length;
    }
    points.first().copied().unwrap_or_default()
}

/// Whether the straight segment `a`-`b` passes through the inside of `rect`; running along its
/// edge or ending on it does not count.
fn crosses(a: Point, b: Point, rect: &Rect) -> bool {
    a.x.min(b.x) < rect.right() && rect.x < a.x.max(b.x) && a.y.min(b.y) < rect.bottom() && rect.y < a.y.max(b.y)
}

fn distance(a: Point, b: Point) -> f64 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt()
}

fn toward(from: Point, to: Point, by: f64) -> Point {
    let length = distance(from, to);
    if length == 0.0 {
        return from;
    }
    Point::new(
        from.x + (to.x - from.x) * by / length,
        from.y + (to.y - from.y) * by / length,
    )
}

/// `value` on the grid.
pub fn snap(value: f64) -> f64 {
    (value / GRID).round() * GRID
}

#[cfg(test)]
mod tests {
    use protocol::flow::{PortRole, PortView};

    use super::*;

    const ROW: f64 = 28.0;

    fn port(id: &str) -> PortView {
        PortView {
            id: id.to_owned(),
            label: id.to_owned(),
            role: PortRole::Data,
            required: false,
            has_default: false,
        }
    }

    fn view(inputs: &[&str], outputs: &[&str]) -> NodeView {
        NodeView {
            id: "n".to_owned(),
            type_id: "t@1".to_owned(),
            title: "N".to_owned(),
            known: true,
            inputs: inputs.iter().map(|id| port(id)).collect(),
            outputs: outputs.iter().map(|id| port(id)).collect(),
            problems: Vec::new(),
        }
    }

    #[test]
    fn given_a_node_with_more_inputs_than_outputs_when_shaped_then_its_height_is_header_plus_input_rows() {
        let shape = NodeShape::of(&view(&["a", "b", "c"], &["x"]), Point::new(10.0, 20.0), false, ROW);

        assert_eq!(shape.rect.height, ROW * 4.0);
        assert_eq!(shape.rect.width, NODE_WIDTH);
        assert_eq!(shape.input("b"), Some(Point::new(10.0, 20.0 + ROW + ROW + ROW / 2.0)));
        assert_eq!(
            shape.output("x"),
            Some(Point::new(10.0 + NODE_WIDTH, 20.0 + ROW + ROW / 2.0))
        );
    }

    #[test]
    fn given_a_summary_row_when_shaped_then_the_ports_start_a_row_lower() {
        let plain = NodeShape::of(&view(&["a"], &[]), Point::default(), false, ROW);
        let request = NodeShape::of(&view(&["a"], &[]), Point::default(), true, ROW);

        assert_eq!(request.input("a").map(|at| at.y), plain.input("a").map(|at| at.y + ROW));
        assert_eq!(request.rect.height, plain.rect.height + ROW);
    }

    #[test]
    fn given_a_denser_row_when_shaped_then_every_coordinate_follows_the_token() {
        let compact = NodeShape::of(&view(&["a", "b"], &[]), Point::default(), false, 24.0);

        assert_eq!(compact.rect.height, 72.0);
        assert_eq!(compact.input("b").map(|at| at.y), Some(60.0));
    }

    #[test]
    fn given_a_target_to_the_right_when_routed_then_the_edge_turns_halfway() {
        let points = route(Point::new(0.0, 0.0), Point::new(100.0, 40.0), 0.0, &[], 0.0);

        assert_eq!(
            points,
            vec![
                Point::new(0.0, 0.0),
                Point::new(50.0, 0.0),
                Point::new(50.0, 40.0),
                Point::new(100.0, 40.0)
            ]
        );
    }

    #[test]
    fn given_a_node_on_the_halfway_turn_when_routed_then_the_edge_turns_where_nothing_is() {
        let between = Rect {
            x: 40.0,
            y: 20.0,
            width: 20.0,
            height: 40.0,
        };

        let points = route(Point::new(0.0, 0.0), Point::new(100.0, 40.0), 0.0, &[between], 0.0);

        assert!(points.windows(2).all(|pair| !crosses(pair[0], pair[1], &between)));
        assert_eq!(points[1], Point::new(84.0, 0.0));
    }

    #[test]
    fn given_a_node_across_every_turn_when_routed_then_the_edge_runs_around_it() {
        let wall = Rect {
            x: 30.0,
            y: -50.0,
            width: 40.0,
            height: 100.0,
        };

        let points = route(Point::new(0.0, 0.0), Point::new(100.0, 10.0), 0.0, &[wall], 0.0);

        assert_eq!(points.len(), 6);
        assert!(points.windows(2).all(|pair| !crosses(pair[0], pair[1], &wall)));
        assert!(points[2].y < wall.y || points[2].y > wall.bottom());
    }

    #[test]
    fn given_two_edges_into_one_node_when_routed_in_their_lanes_then_their_turns_differ() {
        let a = route(Point::new(0.0, 0.0), Point::new(100.0, 40.0), 0.0, &[], -GRID / 2.0);
        let b = route(Point::new(0.0, 80.0), Point::new(100.0, 50.0), 0.0, &[], GRID / 2.0);

        assert_ne!(a[1].x, b[1].x);
    }

    #[test]
    fn given_a_level_target_when_routed_then_the_edge_is_one_straight_line() {
        assert_eq!(
            route(Point::new(0.0, 5.0), Point::new(90.0, 5.0), 0.0, &[], 0.0).len(),
            2
        );
    }

    #[test]
    fn given_a_target_to_the_left_when_routed_then_the_edge_runs_under_both_nodes() {
        let points = route(Point::new(200.0, 10.0), Point::new(0.0, 10.0), 80.0, &[], 0.0);

        assert_eq!(points.len(), 6);
        assert!(points.iter().skip(1).take(4).any(|point| point.y > 80.0));
        assert!(
            points
                .windows(2)
                .all(|pair| pair[0].x == pair[1].x || pair[0].y == pair[1].y)
        );
    }

    #[test]
    fn given_a_short_jog_when_drawn_then_the_elbow_shrinks_to_half_the_segment() {
        let d = path(&[
            Point::new(0.0, 0.0),
            Point::new(50.0, 0.0),
            Point::new(50.0, 4.0),
            Point::new(100.0, 4.0),
        ]);

        assert_eq!(d, "M0 0 L48 0 Q50 0 50 2 L50 2 Q50 4 52 4 L100 4");
    }

    #[test]
    fn given_a_route_when_its_midpoint_is_taken_then_it_lies_halfway_along_its_length() {
        let middle = midpoint(&[Point::new(0.0, 0.0), Point::new(10.0, 0.0), Point::new(10.0, 10.0)]);

        assert_eq!(middle, Point::new(10.0, 0.0));
    }

    #[test]
    fn given_two_corners_in_any_order_when_spanned_then_the_rect_is_the_same() {
        let a = Rect::spanning(Point::new(10.0, 0.0), Point::new(0.0, 10.0));
        let b = Rect::spanning(Point::new(0.0, 10.0), Point::new(10.0, 0.0));

        assert_eq!(a, b);
        assert!(a.intersects(&Rect {
            x: 9.0,
            y: 9.0,
            width: 5.0,
            height: 5.0
        }));
        assert!(!a.intersects(&Rect {
            x: 11.0,
            y: 0.0,
            width: 5.0,
            height: 5.0
        }));
    }
}
