//! Evaluate, If and Condition: TypeScript run in the flow's script host, its value, its tests and
//! its failures.

mod support;

use preman_errors::Exit;
use preman_flow::wire::{FlowEvent, SkipCause, StopReason};
use serde_json::{Value, json};
use support::{Ws, args, connection, flow_doc, node, output, run};

const FLOW: &str = "scripts.flow";
const SHORT_TIMEOUT_MS: u64 = 300;

fn value(value: Value) -> Value {
    // A JSON Template with no holes: a constant of any shape.
    node(
        "preman/template@1",
        json!({ "language": "json", "template": value.to_string() }),
    )
}

/// One variable `key` reading the whole packet on port `variables|<id>`.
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

/// `value` → Evaluate(`script`, reading it as `n`) → Output `result`.
fn evaluate_flow(ws: &Ws, script: &str, input: Value) {
    ws.write_flow(
        FLOW,
        &flow_doc(
            "evaluate",
            json!({
                "v4lue001": value(input),
                "3val0001": evaluate(script, &[("vn", "n")]),
                "0utput01": output(&[("o0res001", "result"), ("o0tst001", "tests")]),
            }),
            json!({
                "c1": connection("v4lue001", "value", "3val0001", "variables|vn"),
                "c2": connection("3val0001", "out", "0utput01", "outputs|o0res001"),
                "c3": connection("3val0001", "tests", "0utput01", "outputs|o0tst001"),
            }),
        ),
    );
}

fn failure(stop: &StopReason) -> String {
    match stop {
        StopReason::NodeFailed { error, .. } => error.clone(),
        other => panic!("expected a failed node, got {other:?}"),
    }
}

#[test]
fn given_evaluate_with_a_typescript_type_annotation_when_it_runs_then_types_are_stripped() {
    let ws = Ws::new();
    evaluate_flow(
        &ws,
        "interface Box { n: number }\nconst add = (box: Box): number => box.n + 2;\nadd({ n } as Box)",
        json!(40),
    );
    let outcome = run(&ws.compile(FLOW).expect("compiles"), &args());
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    assert_eq!(outcome.outputs["result"], json!(42));
    assert_eq!(outcome.outputs["tests"], json!([]));
}

#[test]
fn given_evaluate_with_a_syntax_error_when_the_flow_compiles_then_lint_names_the_line_and_column() {
    let ws = Ws::new();
    evaluate_flow(&ws, "const a = n;\na +* 2", json!(1));
    let error = ws.compile(FLOW).expect_err("does not compile");
    assert!(
        error
            .message
            .contains("the script has a syntax error at line 2, column 4"),
        "{}",
        error.message
    );
}

#[test]
fn given_evaluate_calling_pm_test_when_a_test_fails_then_the_run_exits_4() {
    let ws = Ws::new();
    evaluate_flow(
        &ws,
        "pm.test('is two', () => pm.expect(n).to.equal(2));\nn",
        json!(3),
    );
    let outcome = run(&ws.compile(FLOW).expect("compiles"), &args());
    assert_eq!(outcome.exit_code, Exit::Test, "{}", outcome.sentence);
    assert!(
        matches!(outcome.stop, StopReason::TestsFailed { .. }),
        "{:?}",
        outcome.stop
    );
    assert!(outcome.sentence.contains("is two"), "{}", outcome.sentence);
    assert!(outcome.outputs.get("result").is_none());
}

#[test]
fn given_a_condition_where_two_expressions_are_true_when_it_fires_then_only_the_first_port_emits() {
    let ws = Ws::new();
    ws.write_flow(
        FLOW,
        &flow_doc(
            "condition",
            json!({
                "v4lue001": value(json!({ "status": 200 })),
                "c0nd0001": condition(&[
                    ("c1", "Created", "data.status === 201"),
                    ("c2", "OK", "data.status === 200"),
                    ("c3", "Any", "true"),
                ]),
                "0utput01": output(&[("o0ok0001", "ok"), ("o0any001", "any"), ("o0def001", "other")]),
            }),
            json!({
                "w1": connection("v4lue001", "value", "c0nd0001", "data"),
                "w2": connection("c0nd0001", "conditions|c2", "0utput01", "outputs|o0ok0001"),
                "w3": connection("c0nd0001", "conditions|c3", "0utput01", "outputs|o0any001"),
                "w4": connection("c0nd0001", "default", "0utput01", "outputs|o0def001"),
            }),
        ),
    );
    let outcome = run(&ws.compile(FLOW).expect("compiles"), &args());
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    let ports: Vec<&str> = outcome
        .events
        .iter()
        .filter_map(|envelope| match &envelope.event {
            FlowEvent::Emit { node, port, .. } if node == "c0nd0001" => Some(port.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(ports, ["conditions|c2"]);
    let skipped: Vec<&SkipCause> = outcome
        .events
        .iter()
        .filter_map(|envelope| match &envelope.event {
            FlowEvent::Skipped {
                because: Some(because),
                ..
            } => Some(because),
            _ => None,
        })
        .collect();
    assert_eq!(skipped.len(), 1, "{skipped:?}");
    assert_eq!(skipped[0].node, "c0nd0001");
    assert!(outcome.outputs.is_empty(), "{:?}", outcome.outputs);
}

#[test]
fn given_a_condition_with_no_true_expression_when_it_fires_then_default_emits() {
    let ws = Ws::new();
    ws.write_flow(
        FLOW,
        &flow_doc(
            "condition default",
            json!({
                "v4lue001": value(json!({ "status": 500 })),
                "c0nd0001": condition(&[("c1", "OK", "data.status === 200")]),
                "0utput01": output(&[("o0def001", "other")]),
            }),
            json!({
                "w1": connection("v4lue001", "value", "c0nd0001", "data"),
                "w4": connection("c0nd0001", "default", "0utput01", "outputs|o0def001"),
            }),
        ),
    );
    let outcome = run(&ws.compile(FLOW).expect("compiles"), &args());
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    assert_eq!(outcome.outputs["other"], json!({ "status": 500 }));
}

/// `value` → If(`expression`) → Output `then` and `else`.
fn if_flow(ws: &Ws, expression: &str, input: Value) -> std::path::PathBuf {
    ws.write_flow(
        FLOW,
        &flow_doc(
            "if",
            json!({
                "v4lue001": value(input),
                "1f000001": if_block(expression),
                "0utput01": output(&[("o0thn001", "then")]),
                "0utput02": output(&[("o0els001", "else")]),
            }),
            json!({
                "w1": connection("v4lue001", "value", "1f000001", "data"),
                "w2": connection("1f000001", "then", "0utput01", "outputs|o0thn001"),
                "w3": connection("1f000001", "else", "0utput02", "outputs|o0els001"),
            }),
        ),
    )
}

#[test]
fn given_an_if_on_a_packet_when_it_is_true_then_then_takes_it_and_else_is_skipped() {
    let ws = Ws::new();
    if_flow(&ws, "data.ok", json!({ "ok": true }));
    let outcome = run(&ws.compile(FLOW).expect("compiles"), &args());
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    assert_eq!(outcome.outputs["then"], json!({ "ok": true }));
    let skipped: Vec<(&str, Option<&SkipCause>)> = outcome
        .events
        .iter()
        .filter_map(|envelope| match &envelope.event {
            FlowEvent::Skipped { node, because, .. } => Some((node.as_str(), because.as_ref())),
            _ => None,
        })
        .collect();
    assert_eq!(
        skipped,
        [(
            "0utput02",
            Some(&SkipCause {
                node: "1f000001".to_owned(),
                port: "else".to_owned(),
            })
        )]
    );
}

#[test]
fn given_an_if_expression_that_throws_when_it_fires_then_the_block_fails_with_the_message() {
    let ws = Ws::new();
    if_flow(
        &ws,
        "if (!data.ok) { throw new Error('the order was refused'); }\ntrue",
        json!({ "ok": false }),
    );
    let outcome = run(&ws.compile(FLOW).expect("compiles"), &args());
    assert_eq!(outcome.exit_code, Exit::Cli, "{}", outcome.sentence);
    assert_eq!(failure(&outcome.stop), "the order was refused");
}

#[test]
fn given_an_infinite_loop_in_a_script_when_it_runs_then_it_stops_after_the_script_timeout() {
    let ws = Ws::new();
    evaluate_flow(&ws, "while (true) {}", json!(1));
    let mut args = args();
    args.script_timeout_ms = SHORT_TIMEOUT_MS;
    let outcome = run(&ws.compile(FLOW).expect("compiles"), &args);
    assert_eq!(failure(&outcome.stop), "script timed out after 300 ms");
}

#[test]
fn given_a_script_that_calls_fetch_or_require_when_it_runs_then_it_fails_with_a_clear_error() {
    for (script, said) in [
        (
            "fetch('https://example.com')",
            "fetch is not available in a flow script; send it with a Request block",
        ),
        (
            "require('lodash')",
            "require is not available in a flow script; a flow script has no modules",
        ),
    ] {
        let ws = Ws::new();
        evaluate_flow(&ws, script, json!(1));
        let outcome = run(&ws.compile(FLOW).expect("compiles"), &args());
        assert_eq!(failure(&outcome.stop), said);
    }
}

#[test]
fn given_a_script_that_logs_when_it_runs_then_each_line_is_a_note() {
    let ws = Ws::new();
    evaluate_flow(
        &ws,
        "console.log('n is', n);\nconsole.warn('careful');\nn",
        json!(5),
    );
    let outcome = run(&ws.compile(FLOW).expect("compiles"), &args());
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    let notes: Vec<&str> = outcome
        .events
        .iter()
        .filter_map(|envelope| match &envelope.event {
            FlowEvent::Note { node, text, .. } if node == "3val0001" => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(notes, ["n is 5", "careful"]);
}

/// `block` with its language switched to FQL and `field` holding `query`.
fn in_fql(mut block: Value, field: &str, query: &str) -> Value {
    let config = block["config"].as_object_mut().expect("config");
    config.insert("language".to_owned(), json!("fql"));
    config.insert(field.to_owned(), json!(query));
    block
}

#[test]
fn given_evaluate_in_fql_when_it_runs_then_the_query_reads_its_variables() {
    let ws = Ws::new();
    ws.write_flow(
        FLOW,
        &flow_doc(
            "fql",
            json!({
                "v4lue001": value(json!({ "payments": [{ "amount": 110.5 }, { "amount": 24.5 }] })),
                "3val0001": in_fql(evaluate("", &[("vn", "n")]), "query", "$sum(n.payments.amount)"),
                "0utput01": output(&[("o0res001", "result")]),
            }),
            json!({
                "c1": connection("v4lue001", "value", "3val0001", "variables|vn"),
                "c2": connection("3val0001", "out", "0utput01", "outputs|o0res001"),
            }),
        ),
    );
    let outcome = run(&ws.compile(FLOW).expect("compiles"), &args());
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    assert_eq!(outcome.outputs["result"], json!(135));
}

#[test]
fn given_an_if_in_fql_when_an_empty_list_comes_then_else_takes_it_as_boolean_says() {
    let ws = Ws::new();
    let flow = if_flow(&ws, "true", json!({ "items": [] }));
    let mut doc: Value =
        serde_json::from_str(&std::fs::read_to_string(&flow).expect("flow")).expect("json");
    let block = doc["flow"]["nodes"]["1f000001"].take();
    doc["flow"]["nodes"]["1f000001"] = in_fql(block, "expression", "data.items");
    std::fs::write(&flow, serde_json::to_string_pretty(&doc).expect("json")).expect("write");
    let outcome = run(&ws.compile(FLOW).expect("compiles"), &args());
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    assert_eq!(outcome.outputs["else"], json!({ "items": [] }));
    assert!(outcome.outputs.get("then").is_none());
}

#[test]
fn given_an_fql_query_calling_an_unknown_function_when_the_flow_compiles_then_it_names_it() {
    let ws = Ws::new();
    ws.write_flow(
        FLOW,
        &flow_doc(
            "fql",
            json!({
                "v4lue001": value(json!(1)),
                "3val0001": in_fql(evaluate("", &[("vn", "n")]), "query", "$sum([n]) +\n  $totalOf(n)"),
            }),
            json!({ "c1": connection("v4lue001", "value", "3val0001", "variables|vn") }),
        ),
    );
    let error = ws.compile(FLOW).expect_err("does not compile");
    assert!(
        error
            .message
            .contains("the query calls $totalOf at line 2, column 3, and FQL has no such function"),
        "{}",
        error.message
    );
}
