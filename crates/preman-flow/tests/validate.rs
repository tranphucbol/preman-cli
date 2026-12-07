//! Validate: a packet checked against a JSON Schema, out on `pass` or on `fail` with Ajv-shaped
//! errors; and the schema a pasted example generates.

mod support;

use preman_errors::Exit;
use preman_flow::schema_from_example;
use serde_json::{Value, json};
use support::{Ws, args, connection, flow_doc, node, output, run};

const FLOW: &str = "validate.flow";

fn user_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "name": { "type": "string" },
            "age": { "type": "integer", "minimum": 0 }
        },
        "required": ["name", "age"]
    })
}

/// `data` → Validate(`schema`) → Output `passed` on pass, Output `failed` on fail.
fn validate_flow(ws: &Ws, schema: Value, data: Value) {
    ws.write_flow(
        FLOW,
        &flow_doc(
            "validate",
            json!({
                "v4lue001": node(
                    "preman/template@1",
                    json!({ "language": "json", "template": data.to_string() }),
                ),
                "v4lid001": node("preman/validate@1", json!({ "schema": schema })),
                "0utput01": output(&[("o0pass01", "passed")]),
                "0utput02": output(&[("o0fail01", "failed")]),
            }),
            json!({
                "c1": connection("v4lue001", "value", "v4lid001", "data"),
                "c2": connection("v4lid001", "pass", "0utput01", "outputs|o0pass01"),
                "c3": connection("v4lid001", "fail", "0utput02", "outputs|o0fail01"),
            }),
        ),
    );
}

#[test]
fn given_data_matching_the_schema_then_pass() {
    let ws = Ws::new();
    let data = json!({ "name": "Ada", "age": 36 });
    validate_flow(&ws, user_schema(), data.clone());
    let outcome = run(&ws.compile(FLOW).expect("compiles"), &args());
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    assert_eq!(outcome.outputs["passed"], data);
    assert!(outcome.outputs.get("failed").is_none());
}

#[test]
fn given_a_missing_required_key_then_fail_with_its_instance_path() {
    let ws = Ws::new();
    let data = json!({ "name": "Ada", "age": -1, "pet": { } });
    let schema = json!({
        "type": "object",
        "properties": {
            "age": { "type": "integer", "minimum": 0 },
            "pet": { "type": "object", "required": ["kind"] }
        },
        "required": ["name", "age", "pet"]
    });
    validate_flow(&ws, schema, data.clone());
    let outcome = run(&ws.compile(FLOW).expect("compiles"), &args());
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    assert!(outcome.outputs.get("passed").is_none());
    let failed = &outcome.outputs["failed"];
    assert_eq!(failed["data"], data);
    let errors = failed["errors"].as_array().expect("errors");
    let missing = errors
        .iter()
        .find(|error| error["keyword"] == "required")
        .expect("a required error");
    assert_eq!(missing["instancePath"], "/pet");
    assert_eq!(missing["schemaPath"], "#/properties/pet/required");
    assert_eq!(missing["params"], json!({ "missingProperty": "kind" }));
    assert_eq!(missing["message"], "\"kind\" is a required property");
    let minimum = errors
        .iter()
        .find(|error| error["keyword"] == "minimum")
        .expect("a minimum error");
    assert_eq!(minimum["instancePath"], "/age");
    assert_eq!(minimum["params"], json!({ "limit": 0 }));
}

#[test]
fn given_a_schema_that_is_not_a_schema_when_the_flow_compiles_then_it_says_so() {
    let ws = Ws::new();
    validate_flow(&ws, json!({ "type": "thing" }), json!(1));
    let error = ws.compile(FLOW).expect_err("does not compile");
    assert!(
        error.message.contains("the schema is not valid"),
        "{}",
        error.message
    );
}

#[test]
fn given_an_example_when_a_schema_is_generated_then_the_example_validates_against_it() {
    let example = json!({
        "id": 7,
        "price": 9.5,
        "name": "lamp",
        "tags": ["home", "light"],
        "owner": { "email": "a@b.c", "verified": true, "nick": null },
        "empty": []
    });
    let schema = schema_from_example(&example);
    assert_eq!(
        schema["$schema"],
        "https://json-schema.org/draft/2020-12/schema"
    );
    assert_eq!(schema["properties"]["id"]["type"], "integer");
    assert_eq!(schema["properties"]["price"]["type"], "number");
    assert_eq!(schema["properties"]["tags"]["items"]["type"], "string");
    assert_eq!(
        schema["properties"]["owner"]["required"],
        json!(["email", "verified", "nick"])
    );
    assert!(jsonschema::is_valid(&schema, &example));
    let mut without_name = example.clone();
    without_name
        .as_object_mut()
        .expect("an object")
        .remove("name");
    assert!(!jsonschema::is_valid(&schema, &without_name));
}
