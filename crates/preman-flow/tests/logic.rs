//! The logic blocks and the paths they leave: a branch not taken ends with a skip, OR forwards
//! the first packet of a pass, Delay overlaps its firings and sends in arrival order.

mod support;

use preman_errors::Exit;
use preman_flow::wire::{FlowEnvelope, FlowEvent, SkipCause, StopReason};
use serde_json::{Value, json};
use support::{Ws, args, connection, flow_doc, node, output, request, run, start};

const FLOW: &str = "logic.flow";
const DELAY_MS: u64 = 400;

fn value(value: Value) -> Value {
    // A JSON Template with no holes: a constant of any shape.
    node(
        "preman/template@1",
        json!({ "language": "json", "template": value.to_string() }),
    )
}

fn skipped(events: &[FlowEnvelope]) -> Vec<(String, Option<SkipCause>)> {
    events
        .iter()
        .filter_map(|envelope| match &envelope.event {
            FlowEvent::Skipped { node, because, .. } => Some((node.clone(), because.clone())),
            _ => None,
        })
        .collect()
}

fn emits_of<'a>(events: &'a [FlowEnvelope], of: &str) -> Vec<(&'a FlowEnvelope, u32, String)> {
    events
        .iter()
        .filter_map(|envelope| match &envelope.event {
            FlowEvent::Emit {
                node,
                firing,
                packet,
                ..
            } if node == of => Some((envelope, *firing, packet.preview.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn given_a_request_that_succeeds_when_failure_is_wired_then_the_failure_path_is_skipped_and_the_run_completes()
 {
    let ws = Ws::new();
    ws.write_flow(
        FLOW,
        &flow_doc(
            "failure skipped",
            json!({
                "st4rt001": start(&[("in0url01", "http_url")]),
                "ech00001": request("Echo Get Body", &[("ev1", "http_url", "")]),
                "0utput01": output(&[("o0fail01", "failed")]),
            }),
            json!({
                "c1": connection("st4rt001", "output|in0url01", "ech00001", "requestVariables|ev1"),
                "c2": connection("ech00001", "failure", "0utput01", "outputs|o0fail01"),
            }),
        ),
    );
    let outcome = run(&ws.compile(FLOW).expect("compiles"), &args());
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    assert!(
        matches!(outcome.stop, StopReason::Completed { .. }),
        "{:?}",
        outcome.stop
    );
    assert_eq!(
        skipped(&outcome.events),
        [(
            "0utput01".to_owned(),
            Some(SkipCause {
                node: "ech00001".to_owned(),
                port: "failure".to_owned(),
            })
        )]
    );
    assert!(outcome.outputs.is_empty());
}

#[test]
fn given_or_with_two_wired_inputs_when_one_branch_is_skipped_then_or_forwards_the_other() {
    let ws = Ws::new();
    ws.write_flow(
        FLOW,
        &flow_doc(
            "or after a request",
            json!({
                "st4rt001": start(&[("in0url01", "http_url")]),
                "ech00001": request("Echo Get Body", &[("ev1", "http_url", "")]),
                "0r000001": node("preman/or@1", json!({})),
                "0utput01": output(&[("o0any001", "either")]),
            }),
            json!({
                "c1": connection("st4rt001", "output|in0url01", "ech00001", "requestVariables|ev1"),
                "c2": connection("ech00001", "success", "0r000001", "a"),
                "c3": connection("ech00001", "failure", "0r000001", "b"),
                "c4": connection("0r000001", "out", "0utput01", "outputs|o0any001"),
            }),
        ),
    );
    let outcome = run(&ws.compile(FLOW).expect("compiles"), &args());
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    assert_eq!(outcome.outputs["either"]["status"], json!(200));
    assert!(skipped(&outcome.events).is_empty());
    assert_eq!(emits_of(&outcome.events, "0r000001").len(), 1);
}

#[test]
fn given_or_when_both_inputs_get_data_then_the_first_goes_out_and_the_second_is_a_note() {
    let ws = Ws::new();
    ws.write_flow(
        FLOW,
        &flow_doc(
            "or of two values",
            json!({
                "v4lue001": value(json!("first")),
                "v4lue002": value(json!("second")),
                "0r000001": node("preman/or@1", json!({})),
                "0utput01": output(&[("o0any001", "either")]),
            }),
            json!({
                "c1": connection("v4lue001", "value", "0r000001", "a"),
                "c2": connection("v4lue002", "value", "0r000001", "b"),
                "c3": connection("0r000001", "out", "0utput01", "outputs|o0any001"),
            }),
        ),
    );
    let outcome = run(&ws.compile(FLOW).expect("compiles"), &args());
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    assert_eq!(outcome.outputs["either"], json!("first"));
    let emits = emits_of(&outcome.events, "0r000001");
    assert_eq!(emits.len(), 1);
    let notes: Vec<&str> = outcome
        .events
        .iter()
        .filter_map(|envelope| match &envelope.event {
            FlowEvent::Note { node, text, .. } if node == "0r000001" => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        notes,
        ["input \"b\" came after this pass had gone out; it was dropped"]
    );
}

#[test]
fn given_delay_each_when_three_packets_arrive_together_then_all_leave_after_one_delay_in_order() {
    let ws = Ws::new();
    ws.write_flow(
        FLOW,
        &flow_doc(
            "delay three",
            json!({
                "v4lue001": value(json!(1)),
                "v4lue002": value(json!(2)),
                "v4lue003": value(json!(3)),
                "d3lay001": node("preman/delay@1", json!({ "ms": DELAY_MS })),
            }),
            json!({
                "c1": connection("v4lue001", "value", "d3lay001", "in"),
                "c2": connection("v4lue002", "value", "d3lay001", "in"),
                "c3": connection("v4lue003", "value", "d3lay001", "in"),
            }),
        ),
    );
    let outcome = run(&ws.compile(FLOW).expect("compiles"), &args());
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    let emits = emits_of(&outcome.events, "d3lay001");
    let order: Vec<(u32, &str)> = emits
        .iter()
        .map(|(_, firing, preview)| (*firing, preview.as_str()))
        .collect();
    assert_eq!(order, [(1, "1"), (2, "2"), (3, "3")]);
    let first_start = outcome
        .events
        .iter()
        .find_map(|envelope| match &envelope.event {
            FlowEvent::FiringStart { node, .. } if node == "d3lay001" => Some(envelope.t_ms),
            _ => None,
        })
        .expect("the delay fired");
    let last_emit = emits.last().expect("an emit").0.t_ms;
    let waited = last_emit - first_start;
    #[allow(clippy::cast_precision_loss)]
    let one = DELAY_MS as f64;
    assert!(
        waited >= one && waited < one * 2.0,
        "three packets took {waited} ms through a {DELAY_MS} ms delay"
    );
}
