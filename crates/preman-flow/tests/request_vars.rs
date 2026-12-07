//! A request block's inputs: every `{{variable}}` its request uses, as Postman lists them.

mod support;

use indexmap::IndexMap;
use preman_errors::Exit;
use serde_json::{Value, json};
use support::{Ws, args, connection, flow_doc, http_origin, request, run, start};

const FLOW: &str = "vars.flow";
const ORDER: &str = "Create Order";
/// A raw body Postman sends as written: `{{app_id}}` unquoted, so the text is not JSON.
const ORDER_REQUEST: &str = r#"$kind: http-request
name: Create Order
url: "{{http_url}}/orders/{{order_no}}?t={{$timestamp}}"
method: POST
headers:
  - key: X-App
    value: "{{app_id}}"
  - key: X-Off
    value: "{{switched_off}}"
    disabled: true
body:
  type: json
  content: |-
    {
      "app_id": {{app_id}},
      "amount": "{{ amount }}",
      "merchant": {"app_id": {{app_id}}}
    }
auth:
  type: bearer
  credentials:
    - key: token
      value: "{{token}}"
scripts:
  - type: beforeRequest
    language: text/javascript
    code: pm.environment.set("from_script", "{{script_only}}");
order: 10
"#;
const GRPC_REQUEST: &str = r#"$kind: grpc-request
name: Create Order - FX
url: "{{grpc_url}}"
methodPath: acquiring_core.upay.v1.UserPayment.CreateOrder
message:
  content: |-
    {
      "app_id": {{ac_foreign_app_id}},
      "app_trans_id": "{{ac_app_trans_id}}",
      "dest_asset": {"merchant": {"app_id": {{ac_foreign_app_id}}}}
    }
metadata:
  - key: client-id
    value: "{{client_id}}"
order: 20
"#;

fn write_request(ws: &Ws, name: &str, text: &str) {
    let path = ws
        .root()
        .join(format!("postman/collections/admin/{name}.request.yaml"));
    std::fs::write(path, text).expect("the request is written");
}

/// The labels of `node`'s inputs, in the order the block lists them.
fn inputs(ws: &Ws, doc: &Value, node: &str) -> Vec<(String, String)> {
    ws.write_flow(FLOW, doc);
    let compiled = ws.compile(FLOW).expect("the flow compiles");
    let entry = compiled
        .nodes
        .iter()
        .find(|entry| entry.id == node)
        .expect("the node is there");
    entry
        .ports
        .inputs
        .iter()
        .map(|port| (port.id.clone(), port.label.clone()))
        .collect()
}

#[test]
fn given_a_raw_body_that_is_not_json_when_the_flow_compiles_then_every_variable_the_request_uses_is_an_input()
 {
    let ws = Ws::new();
    write_request(&ws, ORDER, ORDER_REQUEST);
    let mut order = request(ORDER, &[]);
    order["config"]["requestVariables"] = json!([
        { "id": "v0rdr001", "type": "value/reference@2", "kind": "string", "value": "o-1", "key": "order_no" }
    ]);
    let doc = flow_doc("vars", json!({ "r3q00001": order }), json!({}));

    let found = inputs(&ws, &doc, "r3q00001");

    assert_eq!(
        found,
        [
            ("@", "Run after"),
            ("requestVariables|v0rdr001", "order_no"),
            ("requestVariables|{{http_url}}", "http_url"),
            ("requestVariables|{{app_id}}", "app_id"),
            ("requestVariables|{{amount}}", "amount"),
            ("requestVariables|{{token}}", "token"),
        ]
        .map(|(id, label)| (id.to_owned(), label.to_owned()))
    );
}

#[test]
fn given_a_grpc_request_when_the_flow_compiles_then_its_url_message_and_metadata_variables_are_inputs()
 {
    let ws = Ws::new();
    write_request(&ws, "Create Order - FX", GRPC_REQUEST);
    let doc = flow_doc(
        "vars",
        json!({ "gr9c0001": request("Create Order - FX", &[]) }),
        json!({}),
    );

    let labels: Vec<String> = inputs(&ws, &doc, "gr9c0001")
        .into_iter()
        .map(|(_, label)| label)
        .collect();

    assert_eq!(
        labels,
        [
            "Run after",
            "grpc_url",
            "ac_foreign_app_id",
            "ac_app_trans_id",
            "client_id",
        ]
    );
}

#[test]
fn given_a_used_variable_nothing_is_wired_to_when_run_then_the_environment_still_answers_it() {
    let ws = Ws::new();
    // Postman writes every used variable this way until something sets it.
    let mut echo = request("Echo Get Body", &[]);
    echo["config"]["requestVariables"] = json!([
        { "id": "n0ll0001", "type": null, "kind": null, "value": null, "key": "http_url" }
    ]);
    let doc = flow_doc("vars", json!({ "ech00001": echo }), json!({}));
    ws.write_flow(FLOW, &doc);
    let compiled = ws.compile(FLOW).expect("the flow compiles");
    let run_args = preman_flow::FlowRunArgs {
        inputs: IndexMap::new(),
        vars: IndexMap::from([("http_url".to_owned(), http_origin().to_owned())]),
        ..args()
    };

    let outcome = run(&compiled, &run_args);

    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
}

#[test]
fn given_a_wire_on_a_used_variable_when_run_then_the_request_reads_the_whole_packet() {
    let ws = Ws::new();
    let doc = flow_doc(
        "vars",
        json!({
            "st4rt001": start(&[("in0url01", "http_url")]),
            "ech00001": request("Echo Get Body", &[]),
        }),
        json!({
            "c1": connection("st4rt001", "output|in0url01", "ech00001", "requestVariables|{{http_url}}"),
        }),
    );
    ws.write_flow(FLOW, &doc);
    let compiled = ws.compile(FLOW).expect("the flow compiles");

    let outcome = run(&compiled, &args());

    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
}
