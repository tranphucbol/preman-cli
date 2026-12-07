//! The Data blocks: values of their own, Select, List, Record, Template, variables and
//! configurations.

mod support;

use indexmap::IndexMap;
use preman_errors::Exit;
use preman_flow::wire::{FlowEvent, Level, StopReason};
use serde_json::{Value, json};
use support::{Ws, args, connection, flow_doc, node, output, run};

const FLOW: &str = "data.flow";

fn constant(value: &Value) -> Value {
    node(
        "preman/template@1",
        json!({ "language": "json", "template": value.to_string() }),
    )
}

fn reference(id: &str, key: &str, path: &str) -> Value {
    json!({ "id": id, "key": key, "kind": "reference", "value": path, "type": "value/reference@2" })
}

fn literal(id: &str, key: &str, kind: &str, value: Value) -> Value {
    json!({ "id": id, "key": key, "kind": kind, "value": value, "type": "TYPE_STRING" })
}

/// `doc` with its configurations: `(id, name, type, value)`, defined and valued as Postman keeps
/// them.
fn configured(mut doc: Value, configurations: &[(&str, &str, &str, &str)]) -> Value {
    for (id, name, kind, value) in configurations {
        doc["flow"]["config"]["definitions"][*id] = json!({
            "def": { "schema": { "type": kind }, "required": true, "secret": false },
            "ui": { "color": "#000000", "description": "", "name": name }
        });
        doc["lockbox"][*id] = json!({ "def": { "schema": { "type": kind } }, "value": value });
    }
    doc
}

fn outputs(ws: &Ws, doc: &Value) -> IndexMap<String, Value> {
    ws.write_flow(FLOW, doc);
    let compiled = ws.compile(FLOW).expect("the flow compiles");
    let outcome = run(&compiled, &args());
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    outcome.outputs
}

fn compile_error(ws: &Ws, doc: &Value) -> String {
    ws.write_flow(FLOW, doc);
    let Err(error) = ws.compile(FLOW) else {
        panic!("the flow compiles");
    };
    format!("{}\n{}", error.message, error.details.join("\n"))
}

fn failure(ws: &Ws, doc: &Value) -> String {
    ws.write_flow(FLOW, doc);
    let compiled = ws.compile(FLOW).expect("the flow compiles");
    let outcome = run(&compiled, &args());
    match outcome.stop {
        StopReason::NodeFailed { error, .. } => error,
        other => panic!("{other:?}"),
    }
}

#[test]
fn given_values_of_their_own_when_run_then_each_sends_its_value_as_postman_writes_it() {
    let ws = Ws::new();
    let doc = flow_doc(
        "literals",
        json!({
            "str1ng01": node("TYPE_STRING", json!({ "value": "901" })),
            "b00l0001": node("preman/bool@1", json!({ "value": true })),
            "numb3r01": node("TYPE_NUMBER", json!({ "value": "1000" })),
            "numb3r02": node("TYPE_NUMBER", json!({ "value": "2.5" })),
            "nu110001": node("preman/null@1", json!({})),
            "d4te0001": node("preman/date@1", json!({ "value": "2026-12-07" })),
            "d4tet1m1": node("preman/date-time@1", json!({ "value": "2026-12-07T09:30" })),
            "0utput01": output(&[
                ("o1", "text"), ("o2", "bool"), ("o3", "whole"), ("o4", "part"),
                ("o5", "null"), ("o6", "day"), ("o7", "moment"),
            ]),
        }),
        json!({
            "c1": connection("str1ng01", "value", "0utput01", "outputs|o1"),
            "c2": connection("b00l0001", "value", "0utput01", "outputs|o2"),
            "c3": connection("numb3r01", "value", "0utput01", "outputs|o3"),
            "c4": connection("numb3r02", "value", "0utput01", "outputs|o4"),
            "c5": connection("nu110001", "value", "0utput01", "outputs|o5"),
            "c6": connection("d4te0001", "value", "0utput01", "outputs|o6"),
            "c7": connection("d4tet1m1", "value", "0utput01", "outputs|o7"),
        }),
    );
    let outputs = outputs(&ws, &doc);
    assert_eq!(outputs["text"], json!("901"));
    assert_eq!(outputs["bool"], json!(true));
    assert_eq!(outputs["whole"], json!(1000));
    assert_eq!(outputs["part"], json!(2.5));
    assert_eq!(outputs["null"], Value::Null);
    assert_eq!(outputs["day"], json!(1_796_601_600_000_i64));
    assert_eq!(outputs["moment"], json!(1_796_635_800_000_i64));
}

#[test]
fn given_now_when_run_then_it_sends_the_milliseconds_of_the_moment_it_fired() {
    let ws = Ws::new();
    let doc = flow_doc(
        "now",
        json!({
            "n0w00001": node("preman/now@1", json!({})),
            "0utput01": output(&[("o1", "now")]),
        }),
        json!({ "c1": connection("n0w00001", "value", "0utput01", "outputs|o1") }),
    );
    let before = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("after 1970")
        .as_millis();
    let outputs = outputs(&ws, &doc);
    let now = u128::from(outputs["now"].as_u64().expect("a number"));
    assert!(now >= before && now < before + 60_000, "{now} vs {before}");
}

#[test]
fn given_a_number_or_a_date_that_does_not_read_when_compiled_then_it_says_what_it_got() {
    let ws = Ws::new();
    let doc = flow_doc(
        "bad",
        json!({
            "numb3r01": node("TYPE_NUMBER", json!({ "value": "lots" })),
            "d4te0001": node("preman/date@1", json!({ "value": "2026-02-30" })),
        }),
        json!({}),
    );
    let error = compile_error(&ws, &doc);
    assert!(
        error.contains("node numb3r01 (Number): \"value\" must be a number, not \"lots\""),
        "{error}"
    );
    assert!(
        error.contains(
            "node d4te0001 (Date): \"value\" must be a date as YYYY-MM-DD, not \"2026-02-30\""
        ),
        "{error}"
    );
}

#[test]
fn given_a_select_as_postman_writes_it_when_its_packet_comes_then_it_sends_the_part_at_its_path() {
    let ws = Ws::new();
    let doc = flow_doc(
        "select",
        json!({
            "v4lue001": constant(&json!({ "body": { "data": { "token": "t-1" } } })),
            "s3lect01": node("value/reference@2", json!({ "value": "body.data.token", "type": "string" })),
            "s3lect02": node("value/reference@2", json!({ "value": "", "type": "object" })),
            "0utput01": output(&[("o1", "token"), ("o2", "whole")]),
        }),
        json!({
            "c1": connection("v4lue001", "value", "s3lect01", "in"),
            "c2": connection("v4lue001", "value", "s3lect02", "in"),
            "c3": connection("s3lect01", "out", "0utput01", "outputs|o1"),
            "c4": connection("s3lect02", "out", "0utput01", "outputs|o2"),
        }),
    );
    let outputs = outputs(&ws, &doc);
    assert_eq!(outputs["token"], json!("t-1"));
    assert_eq!(outputs["whole"]["body"]["data"]["token"], json!("t-1"));
}

#[test]
fn given_a_select_whose_path_the_packet_lacks_when_run_then_it_fails_naming_the_path() {
    let ws = Ws::new();
    let doc = flow_doc(
        "select miss",
        json!({
            "v4lue001": constant(&json!({ "body": {} })),
            "s3lect01": node("value/reference@2", json!({ "value": "body.token" })),
            "0utput01": output(&[("o1", "token")]),
        }),
        json!({
            "c1": connection("v4lue001", "value", "s3lect01", "in"),
            "c2": connection("s3lect01", "out", "0utput01", "outputs|o1"),
        }),
    );
    assert_eq!(
        failure(&ws, &doc),
        "the packet has nothing at \"body.token\""
    );
}

#[test]
fn given_a_list_and_a_record_when_run_then_they_hold_their_own_and_their_wired_entries_in_order() {
    let ws = Ws::new();
    let doc = flow_doc(
        "list and record",
        json!({
            "v4lue001": constant(&json!({ "id": 7, "name": "Ada" })),
            "l1st0001": node("preman/list@1", json!({ "items": [
                literal("i1", "", "string", json!("first")),
                reference("i2", "", "id"),
                literal("i3", "", "number", json!("3")),
            ] })),
            "r3c0rd01": node("preman/record@1", json!({ "fields": [
                reference("f1", "who", "name"),
                literal("f2", "count", "number", json!("2")),
                literal("f3", "ok", "boolean", json!("true")),
            ] })),
            "0utput01": output(&[("o1", "list"), ("o2", "record")]),
        }),
        json!({
            "c1": connection("v4lue001", "value", "l1st0001", "items|i2"),
            "c2": connection("v4lue001", "value", "r3c0rd01", "fields|f1"),
            "c3": connection("l1st0001", "value", "0utput01", "outputs|o1"),
            "c4": connection("r3c0rd01", "value", "0utput01", "outputs|o2"),
        }),
    );
    let outputs = outputs(&ws, &doc);
    assert_eq!(outputs["list"], json!(["first", 7, 3]));
    assert_eq!(
        outputs["record"],
        json!({ "who": "Ada", "count": 2, "ok": true })
    );
}

#[test]
fn given_a_record_with_a_key_twice_when_compiled_then_it_names_the_key() {
    let ws = Ws::new();
    let doc = flow_doc(
        "record twice",
        json!({
            "r3c0rd01": node("preman/record@1", json!({ "fields": [
                literal("f1", "id", "string", json!("a")),
                literal("f2", "id", "string", json!("b")),
            ] })),
        }),
        json!({}),
    );
    assert!(compile_error(&ws, &doc).contains(
        "node r3c0rd01 (Record): the key \"id\" is used twice; a record's keys are unique"
    ));
}

#[test]
fn given_a_template_when_run_then_it_fills_names_sections_and_parses_as_json_when_asked() {
    let ws = Ws::new();
    let doc = flow_doc(
        "template",
        json!({
            "v4lue001": constant(&json!({ "name": "Ada", "lines": [{ "sku": "a" }, { "sku": "b" }] })),
            "t3mpl001": node("preman/template@1", json!({
                "language": "text",
                "template": "Hi {{order.name}}:{{#order.lines}} {{sku}}{{/order.lines}}{{nobody}}",
                "variables": [reference("v1", "order", "")],
            })),
            "t3mpl002": node("preman/template@1", json!({
                "language": "json",
                "template": "{\"who\": \"{{order.name}}\", \"count\": {{count}}}",
                "variables": [reference("v1", "order", ""), literal("v2", "count", "number", json!("2"))],
            })),
            "0utput01": output(&[("o1", "text"), ("o2", "json")]),
        }),
        json!({
            "c1": connection("v4lue001", "value", "t3mpl001", "variables|v1"),
            "c2": connection("v4lue001", "value", "t3mpl002", "variables|v1"),
            "c3": connection("t3mpl001", "value", "0utput01", "outputs|o1"),
            "c4": connection("t3mpl002", "value", "0utput01", "outputs|o2"),
        }),
    );
    ws.write_flow(FLOW, &doc);
    let compiled = ws.compile(FLOW).expect("the flow compiles");
    let outcome = run(&compiled, &args());
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    assert_eq!(outcome.outputs["text"], json!("Hi Ada: a b"));
    assert_eq!(outcome.outputs["json"], json!({ "who": "Ada", "count": 2 }));
    let notes: Vec<&str> = outcome
        .events
        .iter()
        .filter_map(|envelope| match &envelope.event {
            FlowEvent::Note {
                node,
                level: Level::Warn,
                text,
                ..
            } if node == "t3mpl001" => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(notes, vec!["{{nobody}} has no variable; it wrote nothing"]);
}

#[test]
fn given_a_get_variable_listed_before_its_create_variable_when_run_then_it_waits_and_reads_it() {
    let ws = Ws::new();
    let doc = flow_doc(
        "variables",
        json!({
            "g3tv4r01": node("preman/get-variable@1", json!({ "variable": "cr3at3v1" })),
            "0utput01": output(&[("o1", "kept")]),
            "v4lue001": constant(&json!({ "token": "t-1" })),
            "cr3at3v1": node("preman/create-variable@1", json!({ "name": "session" })),
        }),
        json!({
            "c1": connection("v4lue001", "value", "cr3at3v1", "data"),
            "c2": connection("g3tv4r01", "value", "0utput01", "outputs|o1"),
        }),
    );
    assert_eq!(outputs(&ws, &doc)["kept"], json!({ "token": "t-1" }));
}

#[test]
fn given_a_get_variable_naming_a_missing_or_wrong_block_when_compiled_then_it_says_which() {
    let ws = Ws::new();
    let doc = flow_doc(
        "variables wrong",
        json!({
            "g3tv4r01": node("preman/get-variable@1", json!({ "variable": "g0ne0001" })),
            "g3tv4r02": node("preman/get-variable@1", json!({ "variable": "nu110001" })),
            "nu110001": node("preman/null@1", json!({})),
        }),
        json!({}),
    );
    let error = compile_error(&ws, &doc);
    assert!(
        error.contains(
            "node g3tv4r01 (Get Variable): \"variable\" names node g0ne0001, which the flow does not have"
        ),
        "{error}"
    );
    assert!(
        error.contains(
            "node g3tv4r02 (Get Variable): \"variable\" names node nu110001 (Null), which is not a Create Variable"
        ),
        "{error}"
    );
}

/// A For over `[1, 2, 3]`: the item goes into a Create Variable inside the loop, and a Get
/// Variable reads it on each pass; a second variable, created once outside, is read in the loop.
#[test]
fn given_variables_and_a_loop_when_run_then_a_variable_made_in_the_loop_is_read_per_pass_and_one_made_outside_on_every_pass()
 {
    let ws = Ws::new();
    let doc = flow_doc(
        "variables in a loop",
        json!({
            "l1st0001": constant(&json!([1, 2, 3])),
            "pr3f1x01": node("TYPE_STRING", json!({ "value": "item-" })),
            "cr3at3p1": node("preman/create-variable@1", json!({ "name": "prefix" })),
            "f0r00001": node("preman/for@1", json!({})),
            "cr3at3v1": node("preman/create-variable@1", json!({ "name": "current" })),
            "g3tv4r01": node("preman/get-variable@1", json!({ "variable": "cr3at3v1" })),
            "g3tp4r01": node("preman/get-variable@1", json!({ "variable": "cr3at3p1" })),
            "t3mpl001": node("preman/template@1", json!({
                "language": "text",
                "template": "{{prefix}}{{n}}",
                "variables": [reference("v1", "prefix", ""), reference("v2", "n", "")],
            })),
            "c0llect1": node("preman/collect@1", json!({})),
            "0utput01": output(&[("o1", "names")]),
        }),
        json!({
            "c1": connection("pr3f1x01", "value", "cr3at3p1", "data"),
            "c2": connection("l1st0001", "value", "f0r00001", "list"),
            "c3": connection("f0r00001", "item", "cr3at3v1", "data"),
            "c4": connection("g3tv4r01", "value", "t3mpl001", "variables|v2"),
            "c5": connection("g3tp4r01", "value", "t3mpl001", "variables|v1"),
            "c6": connection("t3mpl001", "value", "c0llect1", "item"),
            "c7": connection("c0llect1", "list", "0utput01", "outputs|o1"),
        }),
    );
    assert_eq!(
        outputs(&ws, &doc)["names"],
        json!(["item-1", "item-2", "item-3"])
    );
}

#[test]
fn given_configurations_when_read_then_their_variables_come_from_the_run_and_their_type_holds() {
    let ws = Ws::new();
    let doc = configured(
        flow_doc(
            "configurations",
            json!({
                "c0nf1g01": node("portal/config@1", json!({ "value": "@global/d0main01" })),
                "c0nf1g02": node("portal/config@1", json!({ "value": "@global/r3tr1es1" })),
                "3val0001": node("logic/manipulate@1", json!({
                    "language": "ts",
                    "tscript": "`${base}/x`",
                    "variables": [literal("v1", "base", "global-reference", json!("@global/d0main01"))],
                })),
                "0utput01": output(&[("o1", "domain"), ("o2", "retries"), ("o3", "inline")]),
            }),
            json!({
                "c1": connection("c0nf1g01", "value", "0utput01", "outputs|o1"),
                "c2": connection("c0nf1g02", "value", "0utput01", "outputs|o2"),
                "c3": connection("3val0001", "out", "0utput01", "outputs|o3"),
            }),
        ),
        &[
            ("d0main01", "Domain", "string", "https://{{host}}"),
            ("r3tr1es1", "Retries", "number", "3"),
        ],
    );
    ws.write_flow(FLOW, &doc);
    let compiled = ws.compile(FLOW).expect("the flow compiles");
    assert_eq!(compiled.nodes[0].title, "Domain");
    let run_args = preman_flow::FlowRunArgs {
        vars: IndexMap::from([("host".to_owned(), "example.test".to_owned())]),
        ..args()
    };
    let outcome = run(&compiled, &run_args);
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    assert_eq!(outcome.outputs["domain"], json!("https://example.test"));
    assert_eq!(outcome.outputs["retries"], json!(3));
    assert_eq!(outcome.outputs["inline"], json!("https://example.test/x"));
}

#[test]
fn given_a_configuration_reading_a_variable_nobody_has_when_run_then_it_says_which() {
    let ws = Ws::new();
    let doc = configured(
        flow_doc(
            "configuration miss",
            json!({
                "c0nf1g01": node("portal/config@1", json!({ "value": "@global/d0main01" })),
                "0utput01": output(&[("o1", "domain")]),
            }),
            json!({ "c1": connection("c0nf1g01", "value", "0utput01", "outputs|o1") }),
        ),
        &[("d0main01", "Domain", "string", "{{nowhere}}")],
    );
    assert_eq!(
        failure(&ws, &doc),
        "configuration \"Domain\" reads {{nowhere}}, which neither --var nor the environment has"
    );
}

#[test]
fn given_a_get_configuration_naming_no_definition_when_compiled_then_it_says_so() {
    let ws = Ws::new();
    let doc = flow_doc(
        "configuration missing",
        json!({ "c0nf1g01": node("portal/config@1", json!({ "value": "@global/g0ne0001" })) }),
        json!({}),
    );
    assert!(compile_error(&ws, &doc).contains(
        "node c0nf1g01 (Get Configuration): configuration g0ne0001 is not one this flow defines"
    ));
}
