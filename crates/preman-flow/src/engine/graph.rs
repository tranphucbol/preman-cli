//! Compile and lint: every node's kind and config, every connection's ports, every required
//! input, and cycles. All problems are reported at once, in the order of the file's nodes, so a
//! fix never uncovers the next one.

use std::collections::HashMap;
use std::path::PathBuf;

use preman_errors::PremanError;
use preman_workspace::discover::Workspace;
use serde_json::Value;

use super::Ports;
use super::loops::{self, Loops};
use super::view::WorkspaceView;
use crate::file::{RawFlow, RawNode, Scenario};
use crate::kind::{Behaviour, CompiledNode, FieldKind, KindDescriptor, NodeKind, Role};
use crate::nodes::KINDS;
use crate::wire::{FlowView, NodeView, PortView, ScenarioView};

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// A flow ready to run.
pub struct Compiled {
    pub path: PathBuf,
    pub name: String,
    pub workspace: Workspace,
    pub nodes: Vec<CompiledEntry>,
    pub connections: Vec<Connection>,
    pub scenarios: Vec<Scenario>,
    /// Changes when a node's type or config or a connection does, not when a node moves; a
    /// history row says which graph it ran.
    pub graph_hash: String,
    pub warnings: Vec<String>,
    pub(crate) loops: Loops,
}

pub struct CompiledEntry {
    pub id: String,
    pub type_id: String,
    /// What the run log calls the node: its own title, else what the kind names it, else the
    /// kind's title.
    pub title: String,
    /// `None` for a type no kind claims: kept, and an error only when a packet reaches it.
    pub kind: Option<&'static KindDescriptor>,
    pub ports: Ports,
    pub(crate) node: Option<Box<dyn CompiledNode>>,
}

impl CompiledEntry {
    #[must_use]
    pub fn behaviour(&self) -> Option<Behaviour> {
        self.kind.map(|kind| kind.behaviour)
    }

    #[must_use]
    pub fn is_output(&self) -> bool {
        self.node.as_ref().is_some_and(|node| node.is_output())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connection {
    pub id: String,
    pub source: usize,
    pub source_port: String,
    pub target: usize,
    pub target_port: String,
}

impl std::fmt::Debug for Compiled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Compiled")
            .field("path", &self.path)
            .field(
                "nodes",
                &self.nodes.iter().map(|node| &node.id).collect::<Vec<_>>(),
            )
            .field("connections", &self.connections)
            .finish_non_exhaustive()
    }
}

impl Compiled {
    #[must_use]
    pub fn index(&self, id: &str) -> Option<usize> {
        self.nodes.iter().position(|node| node.id == id)
    }

    /// The wires whose two ends sit on one cycle.
    pub(crate) fn cyclic_connections(&self) -> Vec<&Connection> {
        let mut component = vec![usize::MAX; self.nodes.len()];
        for (index, members) in strongly_connected(self.nodes.len(), &self.connections)
            .iter()
            .enumerate()
        {
            for &at in members {
                component[at] = index;
            }
        }
        self.connections
            .iter()
            .filter(|c| component[c.source] == component[c.target])
            .collect()
    }
}

/// Compiles `flow` with the registry's kinds.
pub fn compile(flow: &RawFlow, ws: &Workspace) -> Result<Compiled, PremanError> {
    compile_with(flow, ws, KINDS, Vec::new())
}

/// Compiles `flow` with `kinds`: the registry, or the registry and a test's own kinds.
pub fn compile_with(
    flow: &RawFlow,
    ws: &Workspace,
    kinds: &[&dyn NodeKind],
    stack: Vec<PathBuf>,
) -> Result<Compiled, PremanError> {
    let built = build(flow, ws, kinds, stack);
    let errors = built.errors();
    if !errors.is_empty() {
        let message = if errors.len() == 1 {
            errors[0].clone()
        } else {
            format!("flow \"{}\" has {} problems", flow.name(), errors.len())
        };
        return Err(PremanError::new(message).with_details(errors));
    }
    Ok(Compiled {
        path: flow.path.clone(),
        name: flow.name(),
        workspace: ws.clone(),
        nodes: built.nodes,
        connections: built.connections,
        scenarios: flow.scenarios(),
        graph_hash: graph_hash(&flow.doc),
        warnings: built.warnings,
        loops: built.loops,
    })
}

/// What the canvas draws for `flow`, problems included: every node with the ports it resolved
/// to (a module's from the flow it names), each node's own problems, and the flow's. Never an
/// error, so a broken flow still draws.
#[must_use]
pub fn inspect(flow: &RawFlow, ws: &Workspace) -> FlowView {
    let built = build(flow, ws, KINDS, Vec::new());
    let problems = built.errors();
    let nodes = built
        .nodes
        .iter()
        .zip(&built.problems)
        .map(|(node, own)| NodeView {
            id: node.id.clone(),
            type_id: node.type_id.clone(),
            title: node.title.clone(),
            known: node.kind.is_some(),
            inputs: node.ports.inputs.iter().map(port_view).collect(),
            outputs: node.ports.outputs.iter().map(port_view).collect(),
            problems: own.clone(),
        })
        .collect();
    FlowView {
        name: flow.name(),
        graph_hash: graph_hash(&flow.doc),
        nodes,
        problems,
        warnings: built.warnings,
        scenarios: flow
            .scenarios()
            .into_iter()
            .map(|scenario| ScenarioView {
                id: scenario.id,
                name: scenario.name,
            })
            .collect(),
        // A preman.yaml that does not read is each request block's problem, said there.
        scripts_write: super::view::scripts_write(ws, &flow.path).unwrap_or_default(),
    }
}

fn port_view(port: &super::PortDef) -> PortView {
    PortView {
        id: port.id.clone(),
        label: port.label.clone(),
        role: port.role,
        required: port.required,
        has_default: port.default.is_some(),
    }
}

/// A compile's parts, its problems kept apart: by node, then the flow's own.
struct Built {
    nodes: Vec<CompiledEntry>,
    connections: Vec<Connection>,
    problems: Vec<Vec<String>>,
    flow_problems: Vec<String>,
    warnings: Vec<String>,
    loops: Loops,
}

impl Built {
    /// Every problem in the order `compile` reports them: by node, then the flow's.
    fn errors(&self) -> Vec<String> {
        self.problems
            .iter()
            .flatten()
            .chain(&self.flow_problems)
            .cloned()
            .collect()
    }
}

fn build(flow: &RawFlow, ws: &Workspace, kinds: &[&dyn NodeKind], stack: Vec<PathBuf>) -> Built {
    let mut stack = stack;
    if stack.is_empty() {
        stack.push(
            flow.path
                .canonicalize()
                .unwrap_or_else(|_| flow.path.clone()),
        );
    }
    let view = WorkspaceView::new(ws, &flow.path, &flow.doc, kinds, stack);
    let mut problems: Vec<Vec<String>> = Vec::new();
    let mut nodes = Vec::with_capacity(flow.nodes.len());
    for raw in &flow.nodes {
        let mut own = Vec::new();
        nodes.push(compile_node(raw, kinds, &view, &mut own));
        problems.push(own);
    }
    let index: HashMap<&str, usize> = flow
        .nodes
        .iter()
        .enumerate()
        .map(|(at, node)| (node.id.as_str(), at))
        .collect();
    let mut connections = Vec::new();
    let mut dangling = Vec::new();
    for raw in &flow.connections {
        let (Some(&source), Some(&target)) = (
            index.get(raw.source.as_str()),
            index.get(raw.target.as_str()),
        ) else {
            let missing = if index.contains_key(raw.source.as_str()) {
                &raw.target
            } else {
                &raw.source
            };
            dangling.push(format!(
                "connection {} names node {missing}, which the flow does not have",
                raw.id
            ));
            continue;
        };
        let connection = Connection {
            id: raw.id.clone(),
            source,
            source_port: raw.source_port.clone(),
            target,
            target_port: raw.target_port.clone(),
        };
        if let Some(problem) = port_problem(&nodes, &connection) {
            problems[target].push(problem);
        }
        connections.push(connection);
    }
    for (at, raw) in flow.nodes.iter().enumerate() {
        for problem in references(raw, at, &nodes, &index, kinds, &mut connections) {
            problems[at].push(problem);
        }
    }
    for (at, node) in nodes.iter().enumerate() {
        if node.node.is_none() {
            continue;
        }
        for port in &node.ports.inputs {
            let connected = connections
                .iter()
                .any(|c| c.target == at && c.target_port == port.id);
            if port.required && port.default.is_none() && !connected {
                problems[at].push(format!(
                    "node {} ({}): input \"{}\" is required but nothing is connected to it",
                    node.id, node.title, port.label
                ));
            }
        }
    }
    let (loops, loop_problems, loop_warnings) = loops::read(&nodes, &connections);
    for (at, problem) in loop_problems {
        problems[at].push(problem);
    }
    let mut flow_problems = dangling;
    flow_problems.extend(cycle_problems(&nodes, &connections));
    let mut warnings = view.take_warnings();
    warnings.extend(loop_warnings);
    Built {
        nodes,
        connections,
        problems,
        flow_problems,
        warnings,
        loops,
    }
}

/// The wires a node's [`FieldKind::NodeRef`] fields ask for: from the named node's hidden output
/// to this node's hidden input named after the field (decision 112). They are not in the file
/// and have no handles; they order the two nodes and carry the value, frames and skips included.
fn references(
    raw: &RawNode,
    at: usize,
    nodes: &[CompiledEntry],
    index: &HashMap<&str, usize>,
    kinds: &[&dyn NodeKind],
    connections: &mut Vec<Connection>,
) -> Vec<String> {
    let node = &nodes[at];
    let (Some(kind), Some(_)) = (node.kind, &node.node) else {
        return Vec::new();
    };
    let mut problems = Vec::new();
    for field in kind.fields.iter() {
        let FieldKind::NodeRef { of: wanted, port } = &field.kind else {
            continue;
        };
        let Some(named) = raw
            .config()
            .get(field.key.as_ref())
            .and_then(Value::as_str)
            .filter(|named| !named.is_empty())
        else {
            continue;
        };
        let wanted_title = kinds
            .iter()
            .map(|kind| kind.descriptor())
            .find(|kind| kind.reads(wanted))
            .map_or_else(|| wanted.to_string(), |kind| kind.title.to_string());
        let Some(&source) = index.get(named) else {
            problems.push(format!(
                "node {} ({}): \"{}\" names node {named}, which the flow does not have",
                node.id, node.title, field.key
            ));
            continue;
        };
        let target = &nodes[source];
        if !target.kind.is_some_and(|kind| kind.reads(wanted)) {
            problems.push(format!(
                "node {} ({}): \"{}\" names node {named} ({}), which is not a {wanted_title}",
                node.id, node.title, field.key, target.title
            ));
            continue;
        }
        connections.push(Connection {
            id: format!("{}:{}", node.id, field.key),
            source,
            source_port: port.to_string(),
            target: at,
            target_port: field.key.to_string(),
        });
    }
    problems
}

/// The title the node gives itself in the file, if any.
fn own_title(raw: &RawNode) -> Option<String> {
    [
        raw.ui().get("title"),
        raw.ui().get("data").and_then(|data| data.get("title")),
        raw.config().get("title"),
    ]
    .into_iter()
    .flatten()
    .filter_map(Value::as_str)
    .find(|title| !title.is_empty())
    .map(str::to_owned)
}

fn compile_node(
    raw: &RawNode,
    kinds: &[&dyn NodeKind],
    view: &WorkspaceView<'_>,
    problems: &mut Vec<String>,
) -> CompiledEntry {
    let kind = kinds
        .iter()
        .find(|kind| kind.descriptor().reads(&raw.type_id));
    let Some(kind) = kind else {
        return CompiledEntry {
            id: raw.id.clone(),
            type_id: raw.type_id.clone(),
            title: own_title(raw).unwrap_or_else(|| raw.type_id.clone()),
            kind: None,
            ports: Ports::default(),
            node: None,
        };
    };
    let descriptor = kind.descriptor();
    let mut title = own_title(raw).unwrap_or_else(|| descriptor.title.to_string());
    let missing: Vec<&str> = descriptor
        .fields
        .iter()
        .filter(|field| {
            field.required && is_blank(&field.kind, raw.config().get(field.key.as_ref()))
        })
        .map(|field| field.key.as_ref())
        .collect();
    for key in &missing {
        problems.push(format!(
            "node {} ({title}): required field \"{key}\" is missing",
            raw.id
        ));
    }
    let compiled = if missing.is_empty() {
        match kind.compile(raw, view) {
            Ok(node) => Some(node),
            Err(error) => {
                let mut line = format!("node {} ({title}): {}", raw.id, error.message);
                for detail in &error.details {
                    line.push_str(&format!("\n  {detail}"));
                }
                problems.push(line);
                None
            }
        }
    } else {
        None
    };
    let ports = compiled
        .as_ref()
        .map_or_else(|| Ports::of(descriptor), |node| node.ports());
    if own_title(raw).is_none()
        && let Some(name) = compiled.as_ref().and_then(|node| node.name())
    {
        title = name;
    }
    CompiledEntry {
        id: raw.id.clone(),
        type_id: raw.type_id.clone(),
        title,
        kind: Some(descriptor),
        ports,
        node: compiled,
    }
}

/// A required field with nothing in it. Empty text is nothing, except where the field holds a
/// JSON value: there `""` is a value like any other (a Value node that sends an empty string).
fn is_blank(kind: &FieldKind, value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => true,
        Some(Value::String(text)) => {
            text.is_empty() && !matches!(kind, FieldKind::Json | FieldKind::Schema)
        }
        Some(_) => false,
    }
}

fn port_problem(nodes: &[CompiledEntry], connection: &Connection) -> Option<String> {
    let source = &nodes[connection.source];
    let target = &nodes[connection.target];
    let header = format!(
        "connection {} from {} to {}",
        connection.id, source.id, target.id
    );
    if source.node.is_some() && source.ports.output(&connection.source_port).is_none() {
        return Some(format!(
            "{header}: {} ({}) has no output port \"{}\"",
            source.id, source.title, connection.source_port
        ));
    }
    if target.node.is_some() && target.ports.input(&connection.target_port).is_none() {
        return Some(format!(
            "{header}: {} ({}) has no input port \"{}\"",
            target.id, target.title, connection.target_port
        ));
    }
    None
}

/// Cycles that nothing would ever let fire, or that a run could never leave: no await or source
/// in them, and no branch whose every wire leads out (plan 035, decision 10).
fn cycle_problems(nodes: &[CompiledEntry], connections: &[Connection]) -> Vec<String> {
    let mut out = Vec::new();
    for component in strongly_connected(nodes.len(), connections) {
        let looped = component.len() > 1
            || connections
                .iter()
                .any(|c| c.source == component[0] && c.target == component[0]);
        let breaks = component.iter().any(|&at| {
            matches!(
                nodes[at].behaviour(),
                Some(Behaviour::Await | Behaviour::Source)
            ) || leaves(nodes, connections, &component, at)
        });
        if looped && !breaks {
            let mut names: Vec<String> = component
                .iter()
                .map(|&at| format!("{} ({})", nodes[at].id, nodes[at].title))
                .collect();
            names.push(names[0].clone());
            out.push(format!(
                "cycle without an await, a source or a branch out of it: {}",
                names.join(" → ")
            ));
        }
    }
    out
}

/// Whether `at` is a branch with an output whose every wire leaves `component`: taking it ends
/// the cycle.
fn leaves(
    nodes: &[CompiledEntry],
    connections: &[Connection],
    component: &[usize],
    at: usize,
) -> bool {
    if nodes[at].kind.is_none_or(|kind| kind.role != Role::Router) {
        return false;
    }
    nodes[at].ports.outputs.iter().any(|port| {
        let mut wires = connections
            .iter()
            .filter(|c| c.source == at && c.source_port == port.id)
            .peekable();
        wires.peek().is_some() && wires.all(|c| !component.contains(&c.target))
    })
}

/// Tarjan's components, each sorted and the list ordered by its first node in file order.
pub(crate) fn strongly_connected(count: usize, connections: &[Connection]) -> Vec<Vec<usize>> {
    struct Walk<'c> {
        connections: &'c [Connection],
        next: usize,
        index: Vec<Option<usize>>,
        low: Vec<usize>,
        on_stack: Vec<bool>,
        stack: Vec<usize>,
        out: Vec<Vec<usize>>,
    }
    fn visit(walk: &mut Walk<'_>, at: usize) {
        walk.index[at] = Some(walk.next);
        walk.low[at] = walk.next;
        walk.next += 1;
        walk.stack.push(at);
        walk.on_stack[at] = true;
        let targets: Vec<usize> = walk
            .connections
            .iter()
            .filter(|c| c.source == at)
            .map(|c| c.target)
            .collect();
        for target in targets {
            match walk.index[target] {
                None => {
                    visit(walk, target);
                    walk.low[at] = walk.low[at].min(walk.low[target]);
                }
                Some(index) if walk.on_stack[target] => walk.low[at] = walk.low[at].min(index),
                Some(_) => {}
            }
        }
        if Some(walk.low[at]) == walk.index[at] {
            let mut component = Vec::new();
            while let Some(top) = walk.stack.pop() {
                walk.on_stack[top] = false;
                component.push(top);
                if top == at {
                    break;
                }
            }
            component.sort_unstable();
            walk.out.push(component);
        }
    }
    let mut walk = Walk {
        connections,
        next: 0,
        index: vec![None; count],
        low: vec![0; count],
        on_stack: vec![false; count],
        stack: Vec::new(),
        out: Vec::new(),
    };
    for at in 0..count {
        if walk.index[at].is_none() {
            visit(&mut walk, at);
        }
    }
    walk.out.sort_by_key(|component| component[0]);
    walk.out
}

/// FNV-1a over the nodes and connections as parsed: stable across whitespace-only edits.
/// What a node does, not where it sits: moving a node keeps the hash, so a run stays the run of
/// this graph.
fn graph_hash(doc: &Value) -> String {
    let flow = &doc["flow"];
    let nodes: serde_json::Map<String, Value> = flow["nodes"]
        .as_object()
        .map(|nodes| {
            nodes
                .iter()
                .map(|(id, node)| {
                    let meaning =
                        serde_json::json!({ "type": node["type"], "config": node["config"] });
                    (id.clone(), meaning)
                })
                .collect()
        })
        .unwrap_or_default();
    let text = format!("{}{}", Value::Object(nodes), flow["connections"]);
    let hash = text.bytes().fold(FNV_OFFSET, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(FNV_PRIME)
    });
    format!("{hash:016x}")
}
