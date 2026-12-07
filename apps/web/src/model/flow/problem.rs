//! A flow's problems as the page says them. The engine names a node by its id and title and a
//! field by its key (`node ltu8rk2i (Request): required field "element" is missing`), words the
//! CLI and the log keep byte for byte; the page names the node by its title alone and the field
//! by what it asks of the user. Only the page's copy changes: anything it does not recognise
//! reads as the engine wrote it.

use protocol::flow::{FieldKind, FlowView, KindDescriptor};

const NODE_PREFIX: &str = "node ";
const REQUIRED_PREFIX: &str = "required field \"";
const REQUIRED_SUFFIX: &str = "\" is missing";
const TITLE_END: &str = "): ";
const PICK_A_REQUEST: &str = "pick a request to run";
const PICK_A_FLOW: &str = "pick a flow to run";
const INPUT_PREFIX: &str = "input \"";
const UNWIRED_SUFFIX: &str = "\" is required but nothing is connected to it";
const VOWELS: &[char] = &['a', 'e', 'i', 'o', 'u'];

/// `1 problem`, `2 problems`.
pub fn plural(count: usize, noun: &str) -> String {
    if count == 1 {
        format!("1 {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

/// What on its node a problem is about: where the card and the side panel say it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Concern {
    /// An input nothing is wired to, by port id.
    Input(String),
    /// A field left empty, by key.
    Field(String),
    /// The node as a whole, or the flow when the problem names no node.
    Whole,
}

/// One problem as the page says it: the node it is on, if any, and what to do about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub node: Option<String>,
    pub title: Option<String>,
    pub concern: Concern,
    /// Without the node's title: the card and the side panel already show it.
    pub sentence: String,
}

impl Problem {
    /// The sentence after its node's title, as a list of the whole flow's problems needs it.
    pub fn line(&self) -> String {
        match &self.title {
            Some(title) => format!("{title}: {}", self.sentence),
            None => self.sentence.clone(),
        }
    }

    /// The sentence standing on its own: a tooltip or a line under a field.
    pub fn said(&self) -> String {
        let mut chars = self.sentence.chars();
        match chars.next() {
            Some(first) => first.to_uppercase().chain(chars).collect(),
            None => String::new(),
        }
    }
}

/// Every problem of the flow, in the engine's order: by node in the file's order, then the flow's.
pub fn problems(view: &FlowView, kinds: &[KindDescriptor]) -> Vec<Problem> {
    view.problems
        .iter()
        .map(|problem| problem_of(problem, view, kinds))
        .collect()
}

/// One problem or warning, its node named by title and a missing field by what it asks.
pub fn readable(problem: &str, view: &FlowView, kinds: &[KindDescriptor]) -> String {
    problem_of(problem, view, kinds).line()
}

/// `problem` read for the node it names and what on it the problem is about.
pub fn problem_of(problem: &str, view: &FlowView, kinds: &[KindDescriptor]) -> Problem {
    let whole = || Problem {
        node: None,
        title: None,
        concern: Concern::Whole,
        sentence: problem.to_owned(),
    };
    let Some((id, after)) = node_of(problem) else {
        return whole();
    };
    let node = view.nodes.iter().find(|node| node.id == id);
    // The engine wrote the node's own title, so the known title says where it ends even when it
    // holds `): ` itself; a node the view no longer has ends at the first.
    let named = node.and_then(|node| {
        after
            .strip_prefix(node.title.as_str())
            .and_then(|rest| rest.strip_prefix(TITLE_END))
            .map(|rest| (node.title.as_str(), rest))
    });
    let Some((written, rest)) = named.or_else(|| after.split_once(TITLE_END)) else {
        return whole();
    };
    let title = node.map_or(written, |node| node.title.as_str());
    let kind = node.and_then(|node| kinds.iter().find(|kind| kind.reads(&node.type_id)));
    let missing_field = rest
        .strip_prefix(REQUIRED_PREFIX)
        .and_then(|key| key.strip_suffix(REQUIRED_SUFFIX));
    let unwired = rest
        .strip_prefix(INPUT_PREFIX)
        .and_then(|label| label.strip_suffix(UNWIRED_SUFFIX))
        .and_then(|label| {
            let port = node?.inputs.iter().find(|port| port.label == label)?;
            Some((port.id.clone(), label))
        });
    let (concern, sentence) = match (missing_field, unwired) {
        (Some(key), _) => {
            let sentence = match kind.and_then(|kind| kind.fields.iter().find(|field| field.key == key)) {
                Some(field) if matches!(field.kind, FieldKind::RequestRef) => PICK_A_REQUEST.to_owned(),
                Some(field) if matches!(field.kind, FieldKind::FlowRef) => PICK_A_FLOW.to_owned(),
                Some(field) => format!("{} is not set", field.label),
                None => rest.to_owned(),
            };
            (Concern::Field(key.to_owned()), sentence)
        }
        (None, Some((port, label))) => (Concern::Input(port), connect(label)),
        (None, None) => (Concern::Whole, rest.to_owned()),
    };
    Problem {
        node: Some(id.to_owned()),
        title: Some(title.to_owned()),
        concern,
        sentence,
    }
}

/// The engine's words for a required input nothing is wired to, byte for byte.
pub fn unwired(id: &str, title: &str, label: &str) -> String {
    format!("{NODE_PREFIX}{id} ({title}){TITLE_END}{INPUT_PREFIX}{label}{UNWIRED_SUFFIX}")
}

/// Whether `problem` is about an input nothing is wired to: the draft says those again itself.
pub fn is_unwired(problem: &str) -> bool {
    problem.starts_with(NODE_PREFIX) && problem.ends_with(UNWIRED_SUFFIX) && problem.contains(INPUT_PREFIX)
}

/// Whether `problem` names a node, rather than the flow's wires or cycles.
pub fn names_node(problem: &str) -> bool {
    node_of(problem).is_some()
}

/// `connect a list to run this block`: what an input nothing is wired to asks for.
fn connect(label: &str) -> String {
    let noun = label.to_lowercase();
    let article = if noun.starts_with(VOWELS) { "an" } else { "a" };
    format!("connect {article} {noun} to run this block")
}

/// `node {id} (` off the front: the id, and what follows the opening parenthesis.
fn node_of(problem: &str) -> Option<(&str, &str)> {
    let after = problem.strip_prefix(NODE_PREFIX)?;
    let (id, after) = after.split_once(" (")?;
    (!id.is_empty() && !id.contains(char::is_whitespace)).then_some((id, after))
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::flow::{FlowDocument, NodeView, PortRole, PortView};
    use protocol::sample;

    fn view() -> (FlowView, Vec<KindDescriptor>) {
        let catalog = sample::named("flows").unwrap_or_else(|| unreachable!());
        let document = sample::document(&catalog, sample::SAMPLE_FLOW_ID).unwrap_or_else(|| unreachable!());
        let data: FlowDocument = serde_json::from_value(document.data).unwrap_or_else(|_| unreachable!());
        let mut view = data.view.unwrap_or_else(|| unreachable!());
        view.nodes.push(NodeView {
            id: "ltu8rk2i".to_owned(),
            type_id: "task/http-request@2".to_owned(),
            title: "Request".to_owned(),
            known: true,
            inputs: Vec::new(),
            outputs: Vec::new(),
            problems: Vec::new(),
        });
        (view, sample::flow_kinds())
    }

    #[test]
    fn given_a_request_block_without_its_request_when_read_then_it_asks_for_one_by_the_nodes_title() {
        let (view, kinds) = view();
        let problem = "node ltu8rk2i (Request): required field \"element\" is missing";
        assert_eq!(readable(problem, &view, &kinds), "Request: pick a request to run");
    }

    #[test]
    fn given_another_missing_field_when_read_then_it_says_the_fields_label() {
        let (view, kinds) = view();
        let problem = "node st4rt001 (Start): required field \"inputs\" is missing";
        let field = kinds
            .iter()
            .find(|kind| kind.type_id == "ev/endpoint@3")
            .and_then(|kind| kind.fields.iter().find(|field| field.key == "inputs"))
            .map(|field| field.label.to_string())
            .unwrap_or_else(|| unreachable!());
        assert_eq!(readable(problem, &view, &kinds), format!("Start: {field} is not set"));
    }

    #[test]
    fn given_any_other_problem_when_read_then_only_the_node_is_renamed_or_nothing_changes() {
        let (view, kinds) = view();
        assert_eq!(
            readable("node l0gin001 (Login (old)): cannot read\n  detail", &view, &kinds),
            "Login: cannot read\n  detail"
        );
        assert_eq!(
            readable("the flow has no Start", &view, &kinds),
            "the flow has no Start"
        );
    }

    #[test]
    fn given_a_title_holding_the_end_of_a_name_when_read_then_the_whole_title_is_kept() {
        let (mut view, kinds) = view();
        view.nodes[0].title = "Login (step): one".to_owned();
        let id = view.nodes[0].id.clone();
        let problem = format!("node {id} (Login (step): one): cannot read");
        assert_eq!(readable(&problem, &view, &kinds), "Login (step): one: cannot read");
    }

    #[test]
    fn given_an_input_nothing_is_wired_to_when_read_then_it_is_on_that_port_and_asks_to_connect_one() {
        let (mut view, kinds) = view();
        view.nodes.push(NodeView {
            id: "f0r00001".to_owned(),
            type_id: "preman/for@1".to_owned(),
            title: "For".to_owned(),
            known: true,
            inputs: vec![PortView {
                id: "list".to_owned(),
                label: "List".to_owned(),
                role: PortRole::Data,
                required: true,
                has_default: false,
            }],
            outputs: Vec::new(),
            problems: Vec::new(),
        });
        let problem = problem_of(
            "node f0r00001 (For): input \"List\" is required but nothing is connected to it",
            &view,
            &kinds,
        );
        assert_eq!(problem.node.as_deref(), Some("f0r00001"));
        assert_eq!(problem.concern, Concern::Input("list".to_owned()));
        assert_eq!(problem.said(), "Connect a list to run this block");
        assert_eq!(problem.line(), "For: connect a list to run this block");
    }

    #[test]
    fn given_a_missing_field_or_a_flow_problem_when_read_then_each_says_what_it_is_about() {
        let (view, kinds) = view();
        let field = problem_of(
            "node ltu8rk2i (Request): required field \"element\" is missing",
            &view,
            &kinds,
        );
        assert_eq!(field.concern, Concern::Field("element".to_owned()));
        let flow = problem_of("the flow has no Start", &view, &kinds);
        assert_eq!((flow.node, flow.concern), (None, Concern::Whole));
    }

    #[test]
    fn given_one_or_more_when_counted_then_the_noun_agrees() {
        assert_eq!(plural(1, "problem"), "1 problem");
        assert_eq!(plural(3, "warning"), "3 warnings");
    }
}
