//! Repeat, For and Collect, and loops wired back to an earlier block (plan 035, phase 4).

mod support;

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use preman_errors::Exit;
use preman_flow::wire::{FlowEvent, StopReason};
use serde_json::{Value, json};
use support::{Ws, args, connection, flow_doc, node, output, request, run};

const FLOW: &str = "loops.flow";
/// How long the server keeps item 2 waiting: long enough that items 1 and 3 are back first.
const SLOW_ITEM_MS: u64 = 400;
/// The poll that answers "done".
const DONE_ON_POLL: u32 = 4;

fn value(value: Value) -> Value {
    // A JSON Template with no holes: a constant of any shape.
    node(
        "preman/template@1",
        json!({ "language": "json", "template": value.to_string() }),
    )
}

fn variable(id: &str, key: &str) -> Value {
    json!({ "id": id, "key": key, "kind": "reference", "value": "", "type": "value/reference@2" })
}

fn evaluate(script: &str, variables: &[(&str, &str)]) -> Value {
    let variables: Vec<Value> = variables
        .iter()
        .map(|(id, key)| variable(id, key))
        .collect();
    node(
        "logic/manipulate@1",
        json!({ "language": "ts", "tscript": script, "variables": variables }),
    )
}

fn if_block(expression: &str) -> Value {
    node(
        "preman/if@1",
        json!({ "language": "ts", "expression": expression, "variables": [] }),
    )
}

fn condition(cases: &[(&str, &str, &str)]) -> Value {
    let cases: Vec<Value> = cases
        .iter()
        .map(
            |(id, title, expression)| json!({ "id": id, "title": title, "expression": expression }),
        )
        .collect();
    node(
        "preman/condition@1",
        json!({ "language": "ts", "conditions": cases, "variables": [] }),
    )
}

fn delay(ms: u64) -> Value {
    node("preman/delay@1", json!({ "ms": ms }))
}

fn block(type_id: &str) -> Value {
    node(type_id, json!({}))
}

/// A server on its own threads: `answer(path, query)` says how long to wait and what to send.
fn serve(answer: impl Fn(&str, &str) -> (Duration, Value) + Send + Sync + 'static) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("binds");
    let origin = format!("http://{}", listener.local_addr().expect("has an address"));
    let answer = Arc::new(answer);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let answer = Arc::clone(&answer);
            std::thread::spawn(move || {
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    match stream.read(&mut byte) {
                        Ok(1) => head.push(byte[0]),
                        _ => return,
                    }
                }
                let head = String::from_utf8_lossy(&head);
                let target = head.split_whitespace().nth(1).unwrap_or("/");
                let (path, query) = target.split_once('?').unwrap_or((target, ""));
                let (wait, body) = answer(path, query);
                std::thread::sleep(wait);
                let body = body.to_string();
                let reply = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(reply.as_bytes());
            });
        }
    });
    origin
}

/// A saved GET request at `admin/<name>` to `url`.
fn write_request(ws: &Ws, name: &str, url: &str) {
    let path = ws
        .root()
        .join(format!("postman/collections/admin/{name}.request.yaml"));
    std::fs::write(
        path,
        format!(
            "$kind: http-request\nname: {name}\nurl: \"{url}\"\nmethod: GET\nauth:\n  type: noauth\norder: 900\n"
        ),
    )
    .expect("writes the request");
}

fn skipped(events: &[preman_flow::wire::FlowEnvelope]) -> Vec<String> {
    events
        .iter()
        .filter_map(|envelope| match &envelope.event {
            FlowEvent::Skipped { node, .. } => Some(node.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn given_for_over_three_items_when_each_runs_a_request_then_collect_emits_three_responses_in_list_order()
 {
    let ws = Ws::new();
    let origin = serve(|_, query| {
        let wait = if query == "n=2" {
            Duration::from_millis(SLOW_ITEM_MS)
        } else {
            Duration::ZERO
        };
        (wait, json!({ "query": query }))
    });
    write_request(&ws, "Item", &format!("{origin}/item?n={{{{n}}}}"));
    // Item 2 goes the long way, through a Delay, so it reaches the request after item 3 has
    // been answered; the server keeps it waiting on top.
    ws.write_flow(
        FLOW,
        &flow_doc(
            "for",
            json!({
                "l1st0001": value(json!([1, 2, 3])),
                "f0r00001": block("preman/for@1"),
                "1f000001": if_block("data === 2"),
                "d3lay001": delay(200),
                "0r000001": block("preman/or@1"),
                "r3q00001": request("Item", &[("rv1", "n", "")]),
                "c0llect1": block("preman/collect@1"),
                "0utput01": output(&[("o0list01", "list")]),
            }),
            json!({
                "c1": connection("l1st0001", "value", "f0r00001", "list"),
                "c2": connection("f0r00001", "item", "1f000001", "data"),
                "c3": connection("1f000001", "then", "d3lay001", "in"),
                "c4": connection("d3lay001", "out", "0r000001", "a"),
                "c5": connection("1f000001", "else", "0r000001", "b"),
                "c6": connection("0r000001", "out", "r3q00001", "requestVariables|rv1"),
                "c7": connection("r3q00001", "success", "c0llect1", "item"),
                "c8": connection("c0llect1", "list", "0utput01", "outputs|o0list01"),
            }),
        ),
    );
    let outcome = run(&ws.compile(FLOW).expect("compiles"), &args());
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    let queries: Vec<Value> = outcome.outputs["list"]
        .as_array()
        .expect("a list")
        .iter()
        .map(|response| response["body"]["query"].clone())
        .collect();
    assert_eq!(queries, [json!("n=1"), json!("n=2"), json!("n=3")]);
    let answered: Vec<u32> = outcome
        .events
        .iter()
        .filter_map(|envelope| match &envelope.event {
            FlowEvent::FiringStart { node, frame, .. } if node == "r3q00001" => {
                frame.last().map(|key| key.index)
            }
            _ => None,
        })
        .collect();
    assert_eq!(answered, [0, 2, 1], "item 2 is sent last");
}

#[test]
fn given_for_over_an_empty_list_then_collect_emits_an_empty_list_and_finish() {
    let ws = Ws::new();
    ws.write_flow(
        FLOW,
        &flow_doc(
            "empty",
            json!({
                "l1st0001": value(json!([])),
                "f0r00001": block("preman/for@1"),
                "3val0001": evaluate("n * 2", &[("vn", "n")]),
                "c0llect1": block("preman/collect@1"),
                "0utput01": output(&[("o0list01", "list"), ("o0fin001", "finish")]),
            }),
            json!({
                "c1": connection("l1st0001", "value", "f0r00001", "list"),
                "c2": connection("f0r00001", "item", "3val0001", "variables|vn"),
                "c3": connection("3val0001", "out", "c0llect1", "item"),
                "c4": connection("c0llect1", "list", "0utput01", "outputs|o0list01"),
                "c5": connection("c0llect1", "finish", "0utput01", "outputs|o0fin001"),
            }),
        ),
    );
    let outcome = run(&ws.compile(FLOW).expect("compiles"), &args());
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    assert_eq!(outcome.outputs["list"], json!([]));
    assert_eq!(outcome.outputs["finish"], json!(0));
}

#[test]
fn given_repeat_three_times_then_collect_emits_each_index() {
    let ws = Ws::new();
    ws.write_flow(
        FLOW,
        &flow_doc(
            "repeat",
            json!({
                "c0unt001": value(json!(3)),
                "r3peat01": block("preman/repeat@1"),
                "3val0001": evaluate("i * i", &[("vi", "i")]),
                "c0llect1": block("preman/collect@1"),
                "0utput01": output(&[("o0list01", "list")]),
            }),
            json!({
                "c1": connection("c0unt001", "value", "r3peat01", "count"),
                "c2": connection("r3peat01", "index", "3val0001", "variables|vi"),
                "c3": connection("3val0001", "out", "c0llect1", "item"),
                "c4": connection("c0llect1", "list", "0utput01", "outputs|o0list01"),
            }),
        ),
    );
    let outcome = run(&ws.compile(FLOW).expect("compiles"), &args());
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    assert_eq!(outcome.outputs["list"], json!([0, 1, 4]));
}

#[test]
fn given_an_if_inside_a_for_that_drops_item_2_then_collect_emits_items_1_and_3() {
    let ws = Ws::new();
    ws.write_flow(
        FLOW,
        &flow_doc(
            "drop",
            json!({
                "l1st0001": value(json!([1, 2, 3])),
                "f0r00001": block("preman/for@1"),
                "1f000001": if_block("data !== 2"),
                "c0llect1": block("preman/collect@1"),
                "0utput01": output(&[("o0list01", "list")]),
            }),
            json!({
                "c1": connection("l1st0001", "value", "f0r00001", "list"),
                "c2": connection("f0r00001", "item", "1f000001", "data"),
                "c3": connection("1f000001", "then", "c0llect1", "item"),
                "c4": connection("c0llect1", "list", "0utput01", "outputs|o0list01"),
            }),
        ),
    );
    let outcome = run(&ws.compile(FLOW).expect("compiles"), &args());
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    assert_eq!(outcome.outputs["list"], json!([1, 3]));
}

#[test]
fn given_a_token_from_outside_the_loop_when_every_pass_reads_it_then_it_is_reused_not_consumed() {
    let ws = Ws::new();
    ws.write_flow(
        FLOW,
        &flow_doc(
            "outside",
            json!({
                "l1st0001": value(json!([1, 2, 3])),
                "b4se0001": value(json!(10)),
                "f0r00001": block("preman/for@1"),
                "3val0001": evaluate("item + base", &[("vi", "item"), ("vb", "base")]),
                "c0llect1": block("preman/collect@1"),
                "0utput01": output(&[("o0list01", "list")]),
            }),
            json!({
                "c1": connection("l1st0001", "value", "f0r00001", "list"),
                "c2": connection("f0r00001", "item", "3val0001", "variables|vi"),
                "c3": connection("b4se0001", "value", "3val0001", "variables|vb"),
                "c4": connection("3val0001", "out", "c0llect1", "item"),
                "c5": connection("c0llect1", "list", "0utput01", "outputs|o0list01"),
            }),
        ),
    );
    let compiled = ws.compile(FLOW).expect("compiles");
    assert!(
        compiled
            .warnings
            .iter()
            .any(|warning| warning.contains("Postman will not draw this wire")),
        "{:?}",
        compiled.warnings
    );
    let outcome = run(&compiled, &args());
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    assert_eq!(outcome.outputs["list"], json!([11, 12, 13]));
}

#[test]
fn given_nested_for_loops_then_each_inner_collect_closes_per_outer_item() {
    let ws = Ws::new();
    ws.write_flow(
        FLOW,
        &flow_doc(
            "nested",
            json!({
                "l1st0001": value(json!([[1, 2], [3], []])),
                "0uter001": block("preman/for@1"),
                "1nner001": block("preman/for@1"),
                "3val0001": evaluate("x * 10", &[("vx", "x")]),
                "c0llin01": block("preman/collect@1"),
                "c0llout1": block("preman/collect@1"),
                "0utput01": output(&[("o0list01", "list")]),
            }),
            json!({
                "c1": connection("l1st0001", "value", "0uter001", "list"),
                "c2": connection("0uter001", "item", "1nner001", "list"),
                "c3": connection("1nner001", "item", "3val0001", "variables|vx"),
                "c4": connection("3val0001", "out", "c0llin01", "item"),
                "c5": connection("c0llin01", "list", "c0llout1", "item"),
                "c6": connection("c0llout1", "list", "0utput01", "outputs|o0list01"),
            }),
        ),
    );
    let outcome = run(&ws.compile(FLOW).expect("compiles"), &args());
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    assert_eq!(outcome.outputs["list"], json!([[10, 20], [30], []]));
}

#[test]
fn given_a_collect_reachable_from_two_loops_then_the_flow_does_not_compile_and_names_both() {
    let ws = Ws::new();
    ws.write_flow(
        FLOW,
        &flow_doc(
            "two",
            json!({
                "l1st0001": value(json!([1])),
                "f0r00001": block("preman/for@1"),
                "f0r00002": block("preman/for@1"),
                "c0llect1": block("preman/collect@1"),
            }),
            json!({
                "c1": connection("l1st0001", "value", "f0r00001", "list"),
                "c2": connection("l1st0001", "value", "f0r00002", "list"),
                "c3": connection("f0r00001", "item", "c0llect1", "item"),
                "c4": connection("f0r00002", "item", "c0llect1", "item"),
            }),
        ),
    );
    let error = ws.compile(FLOW).expect_err("does not compile");
    assert_eq!(
        error.message,
        "node c0llect1 (Collect): its item comes from 2 loops, f0r00001 (For) and f0r00002 (For); \
         a Collect closes one"
    );
}

#[test]
fn given_postmans_polling_recipe_when_the_value_arrives_on_pass_4_then_the_run_completes() {
    let ws = Ws::new();
    let polls = Arc::new(AtomicU32::new(0));
    let counted = Arc::clone(&polls);
    let origin = serve(move |_, _| {
        let poll = counted.fetch_add(1, Ordering::SeqCst) + 1;
        let status = if poll >= DONE_ON_POLL {
            "done"
        } else {
            "pending"
        };
        (Duration::ZERO, json!({ "status": status, "poll": poll }))
    });
    write_request(&ws, "Poll", &format!("{origin}/poll"));
    ws.write_flow(
        FLOW,
        &flow_doc(
            "polling",
            json!({
                "g0000001": value(json!("go")),
                "p0ll0001": request("Poll", &[]),
                "c0nd0001": condition(&[("c0done01", "Done", "data.body.status === 'done'")]),
                "d3lay001": delay(10),
                "0utput01": output(&[("o0res001", "result")]),
            }),
            json!({
                "c1": connection("g0000001", "value", "p0ll0001", "@"),
                "c2": connection("p0ll0001", "success", "c0nd0001", "data"),
                "c3": connection("c0nd0001", "default", "d3lay001", "in"),
                "c4": connection("d3lay001", "out", "p0ll0001", "@"),
                "c5": connection("c0nd0001", "conditions|c0done01", "0utput01", "outputs|o0res001"),
            }),
        ),
    );
    let outcome = run(&ws.compile(FLOW).expect("compiles"), &args());
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    assert_eq!(
        outcome.outputs["result"]["body"]["poll"],
        json!(DONE_ON_POLL)
    );
    assert_eq!(polls.load(Ordering::SeqCst), DONE_ON_POLL);
}

#[test]
fn given_a_cycle_with_no_router_then_the_flow_does_not_compile() {
    let ws = Ws::new();
    ws.write_flow(
        FLOW,
        &flow_doc(
            "cycle",
            json!({
                "v4lue001": value(json!(1)),
                "d3lay001": delay(0),
                "3val0001": evaluate("n + 1", &[("vn", "n")]),
            }),
            json!({
                "c1": connection("v4lue001", "value", "d3lay001", "in"),
                "c2": connection("d3lay001", "out", "3val0001", "variables|vn"),
                "c3": connection("3val0001", "out", "d3lay001", "in"),
            }),
        ),
    );
    let error = ws.compile(FLOW).expect_err("does not compile");
    assert_eq!(
        error.message,
        "cycle without an await, a source or a branch out of it: d3lay001 (Delay) → 3val0001 \
         (Evaluate) → d3lay001 (Delay)"
    );
}

#[test]
fn given_a_back_edge_that_never_exits_then_the_run_stops_with_loop_limit_after_max_loop_passes() {
    let ws = Ws::new();
    ws.write_flow(
        FLOW,
        &flow_doc(
            "forever",
            json!({
                "v4lue001": value(json!(1)),
                "1f000001": if_block("true"),
                "d3lay001": delay(0),
                "0utput01": output(&[("o0res001", "result")]),
            }),
            json!({
                "c1": connection("v4lue001", "value", "1f000001", "data"),
                "c2": connection("1f000001", "then", "d3lay001", "in"),
                "c3": connection("d3lay001", "out", "1f000001", "data"),
                "c4": connection("1f000001", "else", "0utput01", "outputs|o0res001"),
            }),
        ),
    );
    let mut args = args();
    args.max_loop = 5;
    let outcome = run(&ws.compile(FLOW).expect("compiles"), &args);
    assert_eq!(outcome.exit_code, Exit::Cli, "{}", outcome.sentence);
    assert_eq!(
        outcome.stop,
        StopReason::LoopLimit {
            node: "1f000001".to_owned(),
            title: "If".to_owned(),
            count: 5,
        }
    );
    assert_eq!(
        outcome.sentence,
        "Stop after If ran 5 times, the loop limit. Raise it with --max-loop."
    );
    assert_eq!(
        skipped(&outcome.events).len(),
        5,
        "else is skipped each pass"
    );
}
