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

/// `1 problem`, `2 problems`.
pub fn plural(count: usize, noun: &str) -> String {
    if count == 1 {
        format!("1 {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

/// One problem or warning, its node named by title and a missing field by what it asks.
pub fn readable(problem: &str, view: &FlowView, kinds: &[KindDescriptor]) -> String {
    let Some((id, after)) = node_of(problem) else {
        return problem.to_owned();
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
        return problem.to_owned();
    };
    let title = node.map_or(written, |node| node.title.as_str());
    let kind = node.and_then(|node| kinds.iter().find(|kind| kind.type_id == node.type_id));
    let rest = match rest
        .strip_prefix(REQUIRED_PREFIX)
        .and_then(|key| key.strip_suffix(REQUIRED_SUFFIX))
    {
        Some(key) => match kind.and_then(|kind| kind.fields.iter().find(|field| field.key == key)) {
            Some(field) if matches!(field.kind, FieldKind::RequestRef) => PICK_A_REQUEST.to_owned(),
            Some(field) if matches!(field.kind, FieldKind::FlowRef) => PICK_A_FLOW.to_owned(),
            Some(field) => format!("{} is not set", field.label),
            None => rest.to_owned(),
        },
        None => rest.to_owned(),
    };
    format!("{title}: {rest}")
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
    use protocol::flow::{FlowDocument, NodeView};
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
    fn given_one_or_more_when_counted_then_the_noun_agrees() {
        assert_eq!(plural(1, "problem"), "1 problem");
        assert_eq!(plural(3, "warning"), "3 warnings");
    }
}
