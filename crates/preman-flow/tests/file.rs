//! Reading and splicing `.flow` files: an edit changes the bytes it names and nothing else
//! (decision 4).

mod support;

use std::path::Path;

use preman_flow::file::RawFlow;
use preman_flow::read_flow;
use preman_flow::splice::{insert_entry, replace_value};
use serde_json::{Value, json};
use support::fixture_http_ws;

fn fixture(name: &str) -> RawFlow {
    read_flow(&fixture_http_ws().join("postman").join("flows").join(name))
        .expect("the fixture flow")
}

fn line_of<'a>(text: &'a str, needle: &str) -> &'a str {
    text.lines()
        .find(|line| line.contains(needle))
        .expect("the line")
}

fn indent(line: &str) -> &str {
    &line[..line.len() - line.trim_start().len()]
}

#[test]
fn given_a_flow_file_when_a_node_config_value_is_spliced_then_every_other_byte_is_unchanged() {
    let flow = fixture("login-profile.flow");
    let pointer = ["flow", "nodes", "pr0f1le1", "config", "parseBody"];
    let written = replace_value(&flow.text, &pointer, &json!("json")).expect("the splice");

    let old = "\"parseBody\": \"auto\"";
    let at = flow.text.find(old).expect("the old value");
    assert_eq!(
        flow.text.matches(old).count(),
        2,
        "Login and Profile both parse auto"
    );
    let profile_at = flow.text.rfind(old).expect("Profile's value");
    assert!(profile_at > at);
    let start = profile_at + "\"parseBody\": ".len();
    assert_eq!(&written[..start], &flow.text[..start]);
    assert_eq!(&written[start..start + "\"json\"".len()], "\"json\"");
    assert_eq!(
        &written[start + "\"json\"".len()..],
        &flow.text[start + "\"auto\"".len()..]
    );

    let mut expected = flow.doc.clone();
    expected["flow"]["nodes"]["pr0f1le1"]["config"]["parseBody"] = json!("json");
    let reparsed: Value = serde_json::from_str(&written).expect("still JSON");
    assert_eq!(reparsed, expected);
}

#[test]
fn given_a_new_connection_when_inserted_then_it_lands_last_in_connections_with_the_file_indent() {
    let flow = fixture("login-profile.flow");
    let connection = json!({ "source": "st4rt001", "sourcePort": "success", "target": "v1ewer01", "targetPort": "value" });
    let written = insert_entry(
        &flow.text,
        &["flow", "connections"],
        "c0nn0007",
        &connection,
    )
    .expect("the insert");

    let reread =
        RawFlow::parse(Path::new("login-profile.flow"), written.clone()).expect("still a flow");
    assert_eq!(
        reread.connections.last().map(|c| c.id.as_str()),
        Some("c0nn0007")
    );
    assert_eq!(reread.connections.len(), flow.connections.len() + 1);
    assert_eq!(
        indent(line_of(&written, "\"c0nn0007\"")),
        indent(line_of(&written, "\"c0nn0006\"")),
        "the sibling's indent"
    );
    assert_eq!(
        indent(line_of(&written, "\"targetPort\": \"value\"")),
        indent(line_of(&flow.text, "\"targetPort\": \"value\"")),
        "the entry's own lines indent like the existing ones"
    );

    // Everything before the previous last connection's closing brace is untouched.
    let last = flow.connections.last().expect("a connection");
    assert_eq!(&written[..last.span.end], &flow.text[..last.span.end]);
    let added = written.len() - flow.text.len();
    assert_eq!(
        &written[last.span.end + added..],
        &flow.text[last.span.end..]
    );
}

#[test]
fn given_an_unknown_node_type_when_the_file_is_written_then_the_node_is_kept() {
    let flow = fixture("with-unknown.flow");
    let unknown = flow
        .node_text("a1b2c3d4")
        .expect("the unknown node")
        .to_owned();
    assert!(unknown.contains("task/foo@1"));

    let written = replace_value(
        &flow.text,
        &["flow", "nodes", "u0echo01", "config", "parseBody"],
        &json!("text"),
    )
    .expect("an edit elsewhere");
    let written = insert_entry(
        &written,
        &["flow", "connections"],
        "u0conn04",
        &json!({ "source": "u0start1", "sourcePort": "success", "target": "u0view01", "targetPort": "value" }),
    )
    .expect("a new connection");

    let reread = RawFlow::parse(Path::new("with-unknown.flow"), written).expect("still a flow");
    assert_eq!(reread.node_text("a1b2c3d4"), Some(unknown.as_str()));
    assert_eq!(
        reread.node("a1b2c3d4").map(|node| node.type_id.as_str()),
        Some("task/foo@1")
    );
}

#[test]
fn given_a_flow_with_a_dangling_connection_when_inspected_then_the_view_names_it_and_still_lists_every_node()
 {
    let ws = support::Ws::new();
    let path = ws.flow_path("login-profile.flow");
    let text = std::fs::read_to_string(&path).expect("the flow");
    std::fs::write(
        &path,
        text.replacen("\"target\": \"pr0f1le1\"", "\"target\": \"n0wh3re1\"", 1),
    )
    .expect("write the flow");
    let flow = read_flow(&path).expect("the flow");
    let view = preman_flow::inspect(&flow, &ws.workspace);
    assert_eq!(view.name, "Login then profile");
    assert_eq!(view.nodes.len(), 5);
    assert!(view.nodes.iter().all(|node| node.known));
    assert!(
        view.problems
            .iter()
            .any(|problem| problem.contains("n0wh3re1")),
        "{:?}",
        view.problems
    );
    let scenarios: Vec<&str> = view
        .scenarios
        .iter()
        .map(|scenario| scenario.name.as_str())
        .collect();
    assert_eq!(scenarios, ["admin", "guest"]);
}

#[test]
fn given_a_flow_that_compiles_when_inspected_then_it_has_no_problems_and_the_compiled_hash() {
    let ws = support::Ws::new();
    let flow = read_flow(&ws.flow_path("login-profile.flow")).expect("the flow");
    let view = preman_flow::inspect(&flow, &ws.workspace);
    let compiled = ws.compile("login-profile.flow").expect("it compiles");
    assert!(view.problems.is_empty(), "{:?}", view.problems);
    assert_eq!(view.graph_hash, compiled.graph_hash);
    let login = view
        .nodes
        .iter()
        .find(|node| node.id == "l0gin001")
        .expect("login");
    assert!(login.inputs.iter().any(|port| port.label == "http_url"));
}
