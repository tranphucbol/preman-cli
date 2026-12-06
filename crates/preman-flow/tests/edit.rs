//! The canvas's edits: each op changes the bytes of the entry it names and nothing else
//! (decision 4).

mod support;

use std::ops::Range;

use preman_flow::file::RawFlow;
use preman_flow::splice::remove_entry;
use preman_flow::wire::{FlowEditOp, Position};
use preman_flow::{apply_edits, read_flow};
use serde_json::{Value, json};
use support::fixture_http_ws;

fn fixture() -> RawFlow {
    read_flow(
        &fixture_http_ws()
            .join("postman")
            .join("flows")
            .join("login-profile.flow"),
    )
    .expect("the fixture flow")
}

fn edited(flow: &RawFlow, ops: &[FlowEditOp]) -> (String, Vec<String>) {
    let (text, result) = apply_edits(&flow.text, ops).expect("the edit");
    (text, result.created)
}

/// The bytes of `before` an edit replaced: everything outside is a common prefix and suffix.
fn changed(before: &str, after: &str) -> Range<usize> {
    let prefix = before
        .bytes()
        .zip(after.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    let suffix = before[prefix..]
        .bytes()
        .rev()
        .zip(after[prefix..].bytes().rev())
        .take_while(|(a, b)| a == b)
        .count();
    prefix..before.len() - suffix
}

fn within(inner: &Range<usize>, outer: &Range<usize>) -> bool {
    outer.start <= inner.start && inner.end <= outer.end
}

fn node_span(flow: &RawFlow, id: &str) -> Range<usize> {
    flow.node(id).expect("the node").span.clone()
}

fn connection_span(flow: &RawFlow, id: &str) -> Range<usize> {
    flow.connections
        .iter()
        .find(|connection| connection.id == id)
        .expect("the connection")
        .span
        .clone()
}

fn parsed(text: &str) -> Value {
    serde_json::from_str(text).expect("still JSON")
}

#[test]
fn given_a_move_when_applied_then_only_the_nodes_pos_changes() {
    let flow = fixture();
    let (text, created) = edited(
        &flow,
        &[FlowEditOp::MoveNode {
            node: "l0gin001".into(),
            pos: Position { x: 420.0, y: -60.5 },
        }],
    );

    assert!(created.is_empty());
    assert!(within(
        &changed(&flow.text, &text),
        &node_span(&flow, "l0gin001")
    ));
    let mut expected = flow.doc.clone();
    expected["flow"]["nodes"]["l0gin001"]["pos"] = json!({ "x": 420, "y": -60.5 });
    assert_eq!(parsed(&text), expected);
    assert!(
        text.contains(
            "\t\t\t\t\"pos\": {\n\t\t\t\t\t\"x\": 420,\n\t\t\t\t\t\"y\": -60.5\n\t\t\t\t},"
        )
    );
}

#[test]
fn given_a_connect_when_applied_then_one_entry_is_appended_after_the_last_connection() {
    let flow = fixture();
    let (text, created) = edited(
        &flow,
        &[FlowEditOp::Connect {
            id: Some("c0nn0007".into()),
            source: "l0gin001".into(),
            source_port: "success".into(),
            target: "v1ewer01".into(),
            target_port: "value".into(),
        }],
    );

    assert_eq!(created, ["c0nn0007"]);
    let last = connection_span(&flow, "c0nn0006");
    assert_eq!(changed(&flow.text, &text), last.end..last.end);
    assert_eq!(
        parsed(&text)["flow"]["connections"]["c0nn0007"],
        json!({
            "source": "l0gin001",
            "sourcePort": "success",
            "target": "v1ewer01",
            "targetPort": "value"
        })
    );
    assert!(text.contains("},\n\t\t\t\"c0nn0007\": {\n\t\t\t\t\"source\": \"l0gin001\","));
}

#[test]
fn given_a_connect_without_an_id_when_applied_then_the_engine_chooses_a_fresh_one() {
    let flow = fixture();
    let (text, created) = edited(
        &flow,
        &[FlowEditOp::Connect {
            id: None,
            source: "l0gin001".into(),
            source_port: "success".into(),
            target: "v1ewer01".into(),
            target_port: "value".into(),
        }],
    );

    assert_eq!(created.len(), 1);
    assert_eq!(created[0].len(), 8);
    assert!(parsed(&text)["flow"]["connections"][&created[0]].is_object());
}

#[test]
fn given_a_connection_that_exists_when_connected_again_then_it_is_an_error() {
    let flow = fixture();
    let error = apply_edits(
        &flow.text,
        &[FlowEditOp::Connect {
            id: None,
            source: "l0gin001".into(),
            source_port: "success".into(),
            target: "pr0f1le1".into(),
            target_port: "requestVariables|v0tok001".into(),
        }],
    )
    .expect_err("a duplicate");
    assert_eq!(
        error.message,
        "l0gin001 success is already connected to pr0f1le1 requestVariables|v0tok001"
    );
}

#[test]
fn given_a_disconnect_when_applied_then_only_that_entry_and_one_separator_go() {
    let flow = fixture();
    let (text, _) = edited(
        &flow,
        &[FlowEditOp::Disconnect {
            connection: "c0nn0003".into(),
        }],
    );

    let previous = connection_span(&flow, "c0nn0002");
    let removed = connection_span(&flow, "c0nn0003");
    assert_eq!(
        text,
        format!(
            "{}{}",
            &flow.text[..previous.end],
            &flow.text[removed.end..]
        )
    );
    let mut expected = flow.doc.clone();
    expected["flow"]["connections"]
        .as_object_mut()
        .expect("connections")
        .shift_remove("c0nn0003");
    assert_eq!(parsed(&text), expected);
}

#[test]
fn given_the_first_entry_when_removed_then_the_next_key_takes_its_place() {
    let flow = fixture();
    let text = remove_entry(&flow.text, &["flow", "connections"], "c0nn0001").expect("removed");

    assert!(text.contains("\"connections\": {\n\t\t\t\"c0nn0002\": {"));
    let mut expected = flow.doc.clone();
    expected["flow"]["connections"]
        .as_object_mut()
        .expect("connections")
        .shift_remove("c0nn0001");
    assert_eq!(parsed(&text), expected);
}

#[test]
fn given_the_only_entry_when_removed_then_the_map_is_left_empty() {
    let text = "{\n\t\"a\": {\n\t\t\"only\": 1\n\t},\n\t\"b\": 2\n}\n";
    let written = remove_entry(text, &["a"], "only").expect("removed");
    assert_eq!(written, "{\n\t\"a\": {},\n\t\"b\": 2\n}\n");
}

#[test]
fn given_an_add_node_when_applied_then_it_lands_last_in_nodes_in_postmans_shape() {
    let flow = fixture();
    let (text, created) = edited(
        &flow,
        &[FlowEditOp::AddNode {
            id: Some("d3lay001".into()),
            type_id: "task/delay@1".into(),
            pos: Position { x: 900.0, y: 0.0 },
            config: Some(json!({ "ms": 10 })),
        }],
    );

    assert_eq!(created, ["d3lay001"]);
    let last = node_span(&flow, "v1ewer01");
    assert_eq!(changed(&flow.text, &text), last.end..last.end);
    assert_eq!(
        parsed(&text)["flow"]["nodes"]["d3lay001"],
        json!({
            "type": "task/delay@1",
            "pos": { "x": 900, "y": 0 },
            "config": { "ms": 10 },
            "ui": { "data": {}, "namedInputsExpanded": false }
        })
    );
}

#[test]
fn given_a_delete_node_when_applied_then_the_node_and_its_connections_go_and_the_rest_stays() {
    let flow = fixture();
    let (text, _) = edited(
        &flow,
        &[FlowEditOp::DeleteNode {
            node: "v1ewer01".into(),
        }],
    );

    let mut expected = flow.doc.clone();
    expected["flow"]["nodes"]
        .as_object_mut()
        .expect("nodes")
        .shift_remove("v1ewer01");
    expected["flow"]["connections"]
        .as_object_mut()
        .expect("connections")
        .shift_remove("c0nn0006");
    assert_eq!(parsed(&text), expected);
    let after = RawFlow::parse(&flow.path, text.clone()).expect("still a flow");
    for node in ["st4rt001", "l0gin001", "pr0f1le1", "0utput01"] {
        assert_eq!(after.node_text(node), flow.node_text(node));
    }
    let nodes_end = node_span(&flow, "0utput01").end;
    let viewer_end = node_span(&flow, "v1ewer01").end;
    assert_eq!(&text[..nodes_end], &flow.text[..nodes_end]);
    let tail = &flow.text[connection_span(&flow, "c0nn0006").end..];
    assert!(text.ends_with(tail));
    assert!(text[nodes_end..].starts_with(&flow.text[viewer_end..viewer_end + 4]));
}

#[test]
fn given_a_set_field_when_applied_then_only_that_value_changes() {
    let flow = fixture();
    let (text, _) = edited(
        &flow,
        &[FlowEditOp::SetField {
            node: "pr0f1le1".into(),
            path: vec!["requestVariables".into(), "1".into(), "value".into()],
            value: json!("body.data.session"),
        }],
    );

    assert!(within(
        &changed(&flow.text, &text),
        &node_span(&flow, "pr0f1le1")
    ));
    let mut expected = flow.doc.clone();
    expected["flow"]["nodes"]["pr0f1le1"]["config"]["requestVariables"][1]["value"] =
        json!("body.data.session");
    assert_eq!(parsed(&text), expected);
}

#[test]
fn given_a_set_field_on_a_missing_key_when_applied_then_the_key_is_added_to_config() {
    let flow = fixture();
    let (text, _) = edited(
        &flow,
        &[FlowEditOp::SetField {
            node: "l0gin001".into(),
            path: vec!["timeoutMs".into()],
            value: json!(2500),
        }],
    );

    assert!(within(
        &changed(&flow.text, &text),
        &node_span(&flow, "l0gin001")
    ));
    assert_eq!(
        parsed(&text)["flow"]["nodes"]["l0gin001"]["config"]["timeoutMs"],
        json!(2500)
    );
}

#[test]
fn given_a_batch_with_a_bad_op_when_applied_then_it_fails_naming_the_node() {
    let flow = fixture();
    let error = apply_edits(
        &flow.text,
        &[
            FlowEditOp::MoveNode {
                node: "l0gin001".into(),
                pos: Position { x: 1.0, y: 1.0 },
            },
            FlowEditOp::DeleteNode {
                node: "n0ne0000".into(),
            },
        ],
    )
    .expect_err("an unknown node");
    assert_eq!(error.message, "the flow has no node n0ne0000");
}

#[test]
fn given_edit_ops_when_serialized_then_they_are_tagged_by_op_and_camel_cased() {
    let op = FlowEditOp::Connect {
        id: None,
        source: "a".into(),
        source_port: "success".into(),
        target: "b".into(),
        target_port: "value".into(),
    };
    assert_eq!(
        serde_json::to_value(&op).expect("serialized"),
        json!({
            "op": "connect",
            "source": "a",
            "sourcePort": "success",
            "target": "b",
            "targetPort": "value"
        })
    );
    let set: FlowEditOp = serde_json::from_value(json!({
        "op": "set-field", "node": "a", "path": ["x"], "value": 1
    }))
    .expect("parsed");
    assert!(matches!(set, FlowEditOp::SetField { .. }));
}
