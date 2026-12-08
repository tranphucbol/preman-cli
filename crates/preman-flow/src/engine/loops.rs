//! Loops, read off the graph before it runs (plan 035, decisions 8 to 10): the loop each Collect
//! closes, the inputs every pass reuses instead of consuming, and the nodes that run on a cycle.

use std::collections::{BTreeSet, HashSet};

use super::graph::{CompiledEntry, Connection, strongly_connected};
use crate::kind::Role;

/// What the scheduler needs to know about a flow's loops.
#[derive(Debug, Default)]
pub(crate) struct Loops {
    /// Per node: the For or Repeat a Collect closes; `None` for every other node.
    pub(crate) closes: Vec<Option<usize>>,
    /// Inputs inside a loop or a cycle that only the outside feeds: one packet serves every
    /// pass, and is never used up.
    pub(crate) held: HashSet<(usize, String)>,
    /// Per node: whether it sits on a cycle, where its firings count towards `--max-loop`.
    pub(crate) looped: Vec<bool>,
}

/// One pass of a walk: a node, and how many loops deep it is from where the walk began.
type Step = (usize, usize);

fn role(nodes: &[CompiledEntry], at: usize) -> Role {
    nodes[at].kind.map_or(Role::Plain, |kind| kind.role)
}

fn name(nodes: &[CompiledEntry], at: usize) -> String {
    format!("{} ({})", nodes[at].id, nodes[at].title)
}

/// Reads `nodes`' loops; the problems are by node, as `compile` reports them.
pub(crate) fn read(
    nodes: &[CompiledEntry],
    connections: &[Connection],
) -> (Loops, Vec<(usize, String)>, Vec<String>) {
    let mut problems = Vec::new();
    let mut closes = vec![None; nodes.len()];
    for at in (0..nodes.len()).filter(|&at| role(nodes, at) == Role::LoopClose) {
        let wired: Vec<usize> = connections
            .iter()
            .filter(|c| c.target == at)
            .map(|c| c.source)
            .collect();
        if wired.is_empty() {
            continue;
        }
        let candidates = loops_behind(nodes, connections, &wired);
        let mut found = candidates.iter();
        match (found.next(), found.next()) {
            (Some(&open), None) => closes[at] = Some(open),
            (None, _) => problems.push((
                at,
                format!(
                    "node {}: its item comes from no loop; wire it from inside a For or a Repeat",
                    name(nodes, at)
                ),
            )),
            (Some(_), Some(_)) => {
                let names: Vec<String> = candidates.iter().map(|&at| name(nodes, at)).collect();
                problems.push((
                    at,
                    format!(
                        "node {}: its item comes from {} loops, {}; a Collect closes one",
                        name(nodes, at),
                        names.len(),
                        names.join(" and ")
                    ),
                ));
            }
        }
    }
    let components = strongly_connected(nodes.len(), connections);
    let mut looped = vec![false; nodes.len()];
    let mut cycles: Vec<HashSet<usize>> = Vec::new();
    for component in components {
        let cyclic = component.len() > 1
            || connections
                .iter()
                .any(|c| c.source == component[0] && c.target == component[0]);
        if cyclic {
            for &at in &component {
                looped[at] = true;
            }
            cycles.push(component.into_iter().collect());
        }
    }
    let mut held = HashSet::new();
    let mut warnings = Vec::new();
    for open in (0..nodes.len()).filter(|&at| role(nodes, at) == Role::LoopOpen) {
        let mut inside = body(nodes, connections, &closes, open);
        let members = inside.clone();
        inside.insert(open);
        for (at, port) in outside_fed(nodes, connections, &members, &inside) {
            if held.insert((at, port.clone())) {
                let label = nodes[at]
                    .ports
                    .input(&port)
                    .map_or_else(|| port.clone(), |def| def.label.clone());
                warnings.push(format!(
                    "node {}: input \"{label}\" comes from outside the loop of {}; preman \
                     reuses it on every pass, but Postman will not draw this wire",
                    name(nodes, at),
                    name(nodes, open)
                ));
            }
        }
    }
    for cycle in &cycles {
        held.extend(outside_fed(nodes, connections, cycle, cycle));
    }
    (
        Loops {
            closes,
            held,
            looped,
        },
        problems,
        warnings,
    )
}

/// The For and Repeat blocks a Collect fed by `wired` could close: walking back, the first loop
/// opener not matched by a Collect in between.
fn loops_behind(
    nodes: &[CompiledEntry],
    connections: &[Connection],
    wired: &[usize],
) -> BTreeSet<usize> {
    let deepest = nodes.len();
    let mut found = BTreeSet::new();
    let mut seen: HashSet<Step> = HashSet::new();
    let mut stack: Vec<Step> = wired.iter().map(|&at| (at, 0)).collect();
    while let Some((at, depth)) = stack.pop() {
        if !seen.insert((at, depth)) {
            continue;
        }
        let next = match role(nodes, at) {
            Role::LoopOpen if depth == 0 => {
                found.insert(at);
                continue;
            }
            Role::LoopOpen => depth - 1,
            Role::LoopClose if depth < deepest => depth + 1,
            Role::LoopClose => continue,
            Role::Plain | Role::Router => depth,
        };
        stack.extend(
            connections
                .iter()
                .filter(|c| c.target == at)
                .map(|c| (c.source, next)),
        );
    }
    found
}

/// The nodes a loop's passes run through: everything after `open` up to the Collect that closes
/// it, nested loops included.
fn body(
    nodes: &[CompiledEntry],
    connections: &[Connection],
    closes: &[Option<usize>],
    open: usize,
) -> HashSet<usize> {
    let deepest = nodes.len();
    let mut inside = HashSet::new();
    let mut seen: HashSet<Step> = HashSet::new();
    let mut stack: Vec<Step> = connections
        .iter()
        .filter(|c| c.source == open)
        .map(|c| (c.target, 0))
        .collect();
    while let Some((at, depth)) = stack.pop() {
        if at == open || !seen.insert((at, depth)) {
            continue;
        }
        let next = match role(nodes, at) {
            Role::LoopClose if depth == 0 => {
                if closes[at] != Some(open) {
                    inside.insert(at);
                }
                continue;
            }
            Role::LoopClose => depth - 1,
            Role::LoopOpen if depth < deepest => depth + 1,
            Role::LoopOpen => continue,
            Role::Plain | Role::Router => depth,
        };
        inside.insert(at);
        stack.extend(
            connections
                .iter()
                .filter(|c| c.source == at)
                .map(|c| (c.target, next)),
        );
    }
    inside
}

/// The inputs of `members` that only nodes outside `inside` feed, in file order.
fn outside_fed(
    nodes: &[CompiledEntry],
    connections: &[Connection],
    members: &HashSet<usize>,
    inside: &HashSet<usize>,
) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for at in (0..nodes.len()).filter(|at| members.contains(at)) {
        if role(nodes, at) == Role::LoopClose {
            continue;
        }
        let mut ports: Vec<&str> = Vec::new();
        for c in connections.iter().filter(|c| c.target == at) {
            if !ports.contains(&c.target_port.as_str()) {
                ports.push(&c.target_port);
            }
        }
        for port in ports {
            let outside = connections
                .iter()
                .filter(|c| c.target == at && c.target_port == port)
                .all(|c| !inside.contains(&c.source));
            if outside {
                out.push((at, port.to_owned()));
            }
        }
    }
    out
}
