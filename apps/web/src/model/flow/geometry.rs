//! Where a node, its ports and its edges are drawn: a pure function of the node's view, its saved
//! position and the density's row height. Nothing is measured from the DOM (plan 034, decision
//! 21), so a hit test, a fit and an edge route agree with what is painted without a layout pass.

use protocol::flow::{NodeId, PortId};

/// A card's width by its form: an entry (Start) is narrow, a sink shows a value so it is widest.
pub const ENTRY_WIDTH: f64 = 220.0;
pub const TASK_WIDTH: f64 = 300.0;
pub const SINK_WIDTH: f64 = 320.0;
/// The accent stripe down an entry's left edge, Postman's mark for a trigger.
pub const STRIPE_WIDTH: f64 = 12.0;
/// A card's horizontal padding: where its title starts from its left border.
pub const CARD_PAD: f64 = 12.0;
/// A port's handle: a short bar centred on the card's edge, half of it outside.
pub const HANDLE_WIDTH: f64 = 6.0;
pub const HANDLE_HEIGHT: f64 = 18.0;
/// The invisible box around a handle that still picks it.
pub const HANDLE_HIT: f64 = 20.0;
/// How much taller than a list row a card's parts are: the header band, an entry's title row (it
/// has no band), a port row, a variables header and a variable row. The error line is shorter.
const HEADER_EXTRA: f64 = 16.0;
const TITLE_EXTRA: f64 = 20.0;
const PORT_EXTRA: f64 = 4.0;
const FOLD_EXTRA: f64 = 6.0;
const ITEM_EXTRA: f64 = 12.0;
const ERROR_LESS: f64 = 8.0;
/// The inset summary box is two rows less a little, with this much room above and below it.
const BOX_LESS: f64 = 4.0;
/// A script's line in the summary box, as a share of a row, and the box's padding around them.
const CODE_LINE: f64 = 0.625;
const CODE_PAD: f64 = 12.0;
pub const BOX_MARGIN: f64 = 8.0;
/// A sink's value body is this many rows tall.
const BODY_ROWS: f64 = 5.0;
/// The space above a card's port rows, and under its last part.
const GAP: f64 = 4.0;
const END: f64 = 6.0;
/// The radius an edge turns with.
pub const ELBOW: f64 = 10.0;
/// How far an arrow key nudges a node, and the step a dropped node snaps to.
pub const GRID: f64 = 8.0;
/// The straight run out of an output and into an input before an edge turns.
const STUB: f64 = 12.0;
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

/// What a card is drawn as, from its kind's behaviour and ports: an entry has nothing in and
/// lists what it starts with, a sink shows the value it was given, a task is everything else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Form {
    Entry,
    #[default]
    Task,
    Sink,
}

impl Form {
    pub fn width(self) -> f64 {
        match self {
            Self::Entry => ENTRY_WIDTH,
            Self::Task => TASK_WIDTH,
            Self::Sink => SINK_WIDTH,
        }
    }

    /// Where a card's title and labels start from its outer left edge: an entry's start a card
    /// padding past the inner edge of its stripe, so they line up with every other card's title.
    pub fn content_left(self) -> f64 {
        match self {
            Self::Entry => STRIPE_WIDTH + CARD_PAD,
            Self::Task | Self::Sink => CARD_PAD,
        }
    }
}

/// Which parts a card has and where each port's handle goes, by port id. The kind's descriptor
/// and the shown run decide it (`view::plan`), so this module knows neither.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Plan {
    pub form: Form,
    /// The inset box naming the request, or the kind's summary field.
    pub request: bool,
    /// The lines of code that box shows, when it holds a script; 0 when it does not.
    pub code: usize,
    /// The line with the error the node failed with.
    pub error: bool,
    /// The variables section folded to its header.
    pub folded: bool,
    /// Ports on an entry's title row, at its right edge.
    pub title: Vec<PortId>,
    /// Port rows: inputs on the left, outputs on the right, sharing rows.
    pub left: Vec<PortId>,
    pub right: Vec<PortId>,
    /// Ports grown from a list (variables, an entry's inputs), one row each, under a header
    /// except on an entry; `list_outputs` puts their handles on the right edge.
    pub list: Vec<PortId>,
    pub list_outputs: bool,
    /// The row under the variables that adds one, for a kind whose variables read a path.
    pub adds: bool,
}

/// Where each part of a card starts, from the card's top, and the heights it is built from: all
/// of them from the density's row, so a denser row makes a smaller card.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Layout {
    pub width: f64,
    /// The header band, or an entry's title row.
    pub header: f64,
    pub request: Option<f64>,
    pub request_height: f64,
    /// One line of a script in the summary box.
    pub code_line: f64,
    pub error: Option<f64>,
    pub error_height: f64,
    /// The first port row, and how many there are.
    pub ports: f64,
    pub rows: usize,
    pub port: f64,
    /// The variables header, when the list has one.
    pub fold: Option<f64>,
    pub fold_height: f64,
    /// The first list row, and each one's height; none is drawn when folded.
    pub list: f64,
    pub item: f64,
    /// The row that adds a variable, a port row tall; hidden with the variables when folded.
    pub add: Option<f64>,
    pub body: Option<f64>,
    pub body_height: f64,
    pub height: f64,
}

impl Layout {
    /// The header, the summary box, the error line, the port rows, the variables and a sink's
    /// value, then a little room: only as tall as the parts the card has.
    pub fn of(plan: &Plan, row: f64) -> Self {
        let entry = plan.form == Form::Entry;
        let header = row + if entry { TITLE_EXTRA } else { HEADER_EXTRA };
        let code_line = (row * CODE_LINE).round();
        let request_height = if plan.code > 0 {
            code_line * plan.code as f64 + CODE_PAD
        } else {
            row * 2.0 - BOX_LESS
        };
        let error_height = row - ERROR_LESS;
        let port = row + PORT_EXTRA;
        let fold_height = row + FOLD_EXTRA;
        let item = row + ITEM_EXTRA;
        let body_height = row * BODY_ROWS;
        let mut y = header;
        let request = plan.request.then(|| {
            let top = y + BOX_MARGIN;
            y = top + request_height + BOX_MARGIN;
            top
        });
        let error = plan.error.then(|| {
            let top = y;
            y += error_height;
            top
        });
        let rows = plan.left.len().max(plan.right.len());
        if rows > 0 && request.is_none() {
            y += GAP;
        }
        let ports = y;
        y += port * rows as f64;
        let fold = (!plan.list.is_empty() && !entry).then(|| {
            let top = y;
            y += fold_height;
            top
        });
        let list = y;
        let open = !(plan.folded && fold.is_some());
        if open {
            y += item * plan.list.len() as f64;
        }
        let add = (plan.adds && open).then(|| {
            let top = y;
            y += port;
            top
        });
        let body = (plan.form == Form::Sink).then(|| {
            let top = y;
            y += body_height;
            top
        });
        Self {
            width: plan.form.width(),
            header,
            request,
            request_height,
            code_line,
            error,
            error_height,
            ports,
            rows,
            port,
            fold,
            fold_height,
            list,
            item,
            add,
            body,
            body_height,
            height: y + END,
        }
    }

    /// The centre of port row `index`.
    pub fn port_centre(&self, index: usize) -> f64 {
        self.ports + self.port * index as f64 + self.port / 2.0
    }

    /// The centre of list row `index`, or of the variables header when they are folded.
    pub fn item_centre(&self, index: usize, folded: bool) -> f64 {
        match self.fold {
            Some(fold) if folded => fold + self.fold_height / 2.0,
            _ => self.list + self.item * index as f64 + self.item / 2.0,
        }
    }
}

/// One node as drawn: its box, its plan and where each port's handle sits, in world coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeShape {
    pub id: NodeId,
    pub rect: Rect,
    pub plan: Plan,
    pub layout: Layout,
    pub inputs: Vec<(PortId, Point)>,
    pub outputs: Vec<(PortId, Point)>,
}

impl NodeShape {
    pub fn of(id: &str, plan: Plan, at: Point, row: f64) -> Self {
        let layout = Layout::of(&plan, row);
        let (left, right) = (at.x, at.x + layout.width);
        let place = |x: f64, y: f64, port: &PortId| (port.clone(), Point::new(x, at.y + y));
        let mut inputs: Vec<(PortId, Point)> = plan
            .left
            .iter()
            .enumerate()
            .map(|(index, port)| place(left, layout.port_centre(index), port))
            .collect();
        let mut outputs: Vec<(PortId, Point)> = plan
            .title
            .iter()
            .map(|port| place(right, layout.header / 2.0, port))
            .chain(
                plan.right
                    .iter()
                    .enumerate()
                    .map(|(index, port)| place(right, layout.port_centre(index), port)),
            )
            .collect();
        let edge = if plan.list_outputs { right } else { left };
        let listed = plan
            .list
            .iter()
            .enumerate()
            .map(|(index, port)| place(edge, layout.item_centre(index, plan.folded), port));
        if plan.list_outputs {
            outputs.extend(listed);
        } else {
            inputs.extend(listed);
        }
        Self {
            id: id.to_owned(),
            rect: Rect {
                x: at.x,
                y: at.y,
                width: layout.width,
                height: layout.height,
            },
            plan,
            layout,
            inputs,
            outputs,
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
    use super::*;

    const ROW: f64 = 28.0;

    fn ids(ids: &[&str]) -> Vec<PortId> {
        ids.iter().map(|id| (*id).to_owned()).collect()
    }

    fn task(left: &[&str], right: &[&str], list: &[&str]) -> Plan {
        Plan {
            left: ids(left),
            right: ids(right),
            list: ids(list),
            ..Plan::default()
        }
    }

    #[test]
    fn given_inputs_and_outputs_when_shaped_then_they_share_rows_and_the_variables_follow() {
        let shape = NodeShape::of(
            "n",
            Plan {
                request: true,
                ..task(&["send"], &["success", "fail"], &["v1", "v2"])
            },
            Point::new(10.0, 20.0),
            ROW,
        );

        // A 44 header, an 8 + 52 + 8 request box, two 32 port rows, a 34 variables header,
        // two 40 variable rows, 6 under them.
        assert_eq!(shape.rect.height, 44.0 + 68.0 + 64.0 + 34.0 + 80.0 + 6.0);
        assert_eq!(shape.rect.width, TASK_WIDTH);
        assert_eq!(shape.layout.request, Some(44.0 + 8.0));
        assert_eq!(shape.input("send"), Some(Point::new(10.0, 20.0 + 112.0 + 16.0)));
        assert_eq!(
            shape.output("success").map(|at| at.y),
            shape.input("send").map(|at| at.y)
        );
        assert_eq!(
            shape.output("fail"),
            Some(Point::new(10.0 + TASK_WIDTH, 20.0 + 112.0 + 32.0 + 16.0))
        );
        assert_eq!(shape.input("v2"), Some(Point::new(10.0, 20.0 + 210.0 + 40.0 + 20.0)));
    }

    #[test]
    fn given_folded_variables_when_shaped_then_their_handles_meet_on_the_header() {
        let open = NodeShape::of("n", task(&["send"], &[], &["v1", "v2"]), Point::default(), ROW);
        let folded = NodeShape::of(
            "n",
            Plan {
                folded: true,
                ..task(&["send"], &[], &["v1", "v2"])
            },
            Point::default(),
            ROW,
        );

        let header = open.layout.fold.map(|top| top + 17.0);
        assert_eq!(folded.input("v1").map(|at| at.y), header);
        assert_eq!(folded.input("v2").map(|at| at.y), header);
        assert_eq!(folded.rect.height, open.rect.height - 80.0);
    }

    #[test]
    fn given_variables_that_read_a_path_when_shaped_then_a_row_under_them_adds_one_and_folds_with_them() {
        let adds = |folded| Plan {
            adds: true,
            folded,
            ..task(&["send"], &[], &["v1"])
        };
        let open = NodeShape::of("n", adds(false), Point::default(), ROW);
        let folded = NodeShape::of("n", adds(true), Point::default(), ROW);
        let without = NodeShape::of("n", task(&["send"], &[], &["v1"]), Point::default(), ROW);

        assert_eq!(open.layout.add, Some(open.layout.list + 40.0));
        assert_eq!(open.rect.height, without.rect.height + 32.0);
        assert_eq!(folded.layout.add, None);
        assert_eq!(folded.rect.height, without.rect.height - 40.0);
    }

    #[test]
    fn given_an_entry_when_shaped_then_it_is_narrow_and_its_inputs_are_output_rows() {
        let start = NodeShape::of(
            "s",
            Plan {
                form: Form::Entry,
                title: ids(&["all"]),
                list: ids(&["url", "user"]),
                list_outputs: true,
                ..Plan::default()
            },
            Point::default(),
            ROW,
        );

        assert_eq!(start.rect.width, ENTRY_WIDTH);
        assert_eq!(start.layout.fold, None);
        assert_eq!(start.output("all"), Some(Point::new(ENTRY_WIDTH, 24.0)));
        assert_eq!(start.output("user"), Some(Point::new(ENTRY_WIDTH, 48.0 + 40.0 + 20.0)));
        assert_eq!(start.rect.height, 48.0 + 80.0 + 6.0);
        assert!(start.inputs.is_empty());
    }

    #[test]
    fn given_a_failed_sink_when_shaped_then_the_error_sits_above_its_ports_and_the_value_below() {
        let plain = NodeShape::of(
            "v",
            Plan {
                form: Form::Sink,
                ..task(&["value"], &[], &[])
            },
            Point::default(),
            ROW,
        );
        let failed = NodeShape::of(
            "v",
            Plan {
                form: Form::Sink,
                error: true,
                ..task(&["value"], &[], &[])
            },
            Point::default(),
            ROW,
        );

        assert_eq!(plain.rect.width, SINK_WIDTH);
        assert_eq!(failed.layout.error, Some(44.0));
        let lower = ROW - ERROR_LESS;
        assert_eq!(
            failed.input("value").map(|at| at.y),
            plain.input("value").map(|at| at.y + lower)
        );
        assert_eq!(plain.layout.body, Some(44.0 + 4.0 + 32.0));
    }

    #[test]
    fn given_a_denser_row_when_shaped_then_every_coordinate_follows_the_token() {
        let compact = NodeShape::of("n", task(&["a", "b"], &[], &[]), Point::default(), 24.0);

        assert_eq!(compact.rect.height, 40.0 + 4.0 + 56.0 + 6.0);
        assert_eq!(compact.input("b").map(|at| at.y), Some(40.0 + 4.0 + 28.0 + 14.0));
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
        assert_eq!(points[1], Point::new(100.0 - STUB, 0.0));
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

    #[test]
    fn given_an_entry_when_its_content_is_placed_then_it_starts_a_card_padding_past_the_stripe() {
        assert_eq!(Form::Entry.content_left() - STRIPE_WIDTH, Form::Task.content_left());
        assert_eq!(Form::Task.content_left(), CARD_PAD);
        assert_eq!(Form::Sink.content_left(), CARD_PAD);
    }
}
