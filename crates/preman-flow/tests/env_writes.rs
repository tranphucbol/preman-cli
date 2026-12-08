//! A request block's scripts and the run's environment: Postman's "Allow scripts to update
//! environment variables" (`scriptsModifyEnvVars`), records 114 and 115: the block's own
//! setting, else the flow's, else the workspace's in `.postman/preman.yaml`, else on.

mod support;

use indexmap::IndexMap;
use preman_errors::Exit;
use preman_flow::wire::FlowEvent;
use preman_flow::{FlowOutcome, FlowRunArgs};
use preman_runner::EnvironmentChoice;
use serde_json::{Value, json};
use support::{Ws, connection, flow_doc, http_origin, node, output, request, run};

const FLOW: &str = "env.flow";
const ENVIRONMENT: &str = "QC";
/// Sets `order_no` from the answer, as a create call hands its id to the next one.
const SAVE_REQUEST: &str = r#"$kind: http-request
name: Save Order
url: "{{http_url}}/echo?order=o-42"
method: GET
scripts:
  - type: afterResponse
    language: text/javascript
    code: |-
      pm.environment.set("order_no", pm.response.json().query.order);
      pm.variables.set("local_only", "never-saved");
order: 50
"#;
/// Sends whatever `order_no` the environment holds when it runs.
const SEND_REQUEST: &str = r#"$kind: http-request
name: Send Order
url: "{{http_url}}/echo?order={{order_no}}"
method: GET
order: 60
"#;
const ENVIRONMENT_FILE: &str = r#"name: QC
values:
  - key: http_url
    value: ''
  - key: token
    value: ''
  - key: order_no
    value: o-old
"#;

fn write_request(ws: &Ws, name: &str, text: &str) {
    let path = ws
        .root()
        .join(format!("postman/collections/admin/{name}.request.yaml"));
    std::fs::write(path, text).expect("the request is written");
}

fn environment_file(ws: &Ws) -> std::path::PathBuf {
    ws.root()
        .join("postman")
        .join("environments")
        .join("QC.environment.yaml")
}

/// The run's arguments: the server's origin as a `--var`, which is local scope.
fn run_args() -> FlowRunArgs {
    FlowRunArgs {
        environment: EnvironmentChoice::Named(ENVIRONMENT.to_owned()),
        vars: IndexMap::from([("http_url".to_owned(), http_origin().to_owned())]),
        ..FlowRunArgs::default()
    }
}

/// Save Order, then Send Order after it; `writes` is Save Order's setting. Save Order also
/// carries a request variable of its own, `token`, which must stay out of the file.
fn chained(writes: Option<bool>) -> Value {
    let mut save = request("Save Order", &[]);
    match writes {
        Some(on) => save["config"]["scriptsModifyEnvVars"] = json!(on),
        None => {
            save["config"]
                .as_object_mut()
                .expect("a config")
                .remove("scriptsModifyEnvVars");
        }
    }
    save["config"]["requestVariables"] = json!([
        { "id": "v0tok001", "type": "TYPE_STRING", "kind": "string", "value": "t-local", "key": "token" }
    ]);
    flow_doc(
        "Env writes",
        json!({
            "s4ve0001": save,
            "s3nd0001": request("Send Order", &[]),
            "0utput01": output(&[("o0sent01", "sent")]),
        }),
        json!({
            "c0nn0001": connection("s4ve0001", "success", "s3nd0001", "@"),
            "c0nn0002": connection("s3nd0001", "success", "0utput01", "outputs|o0sent01"),
        }),
    )
}

fn workspace_with_requests() -> Ws {
    let ws = Ws::new();
    write_request(&ws, "Save Order", SAVE_REQUEST);
    write_request(&ws, "Send Order", SEND_REQUEST);
    std::fs::write(environment_file(&ws), ENVIRONMENT_FILE).expect("the environment is written");
    ws
}

fn ran(ws: &Ws, doc: &Value, args: &FlowRunArgs) -> FlowOutcome {
    ws.write_flow(FLOW, doc);
    let compiled = ws.compile(FLOW).expect("the flow compiles");
    let outcome = run(&compiled, args);
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    outcome
}

fn sent_order(ws: &Ws, doc: &Value, args: &FlowRunArgs) -> Value {
    ran(ws, doc, args).outputs["sent"]["body"]["query"]["order"].clone()
}

/// The notes a node left, in order.
fn notes(outcome: &FlowOutcome, node: &str) -> Vec<String> {
    outcome
        .events
        .iter()
        .filter_map(|envelope| match &envelope.event {
            FlowEvent::Note { node: at, text, .. } if at == node => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn given_a_request_allowed_to_update_the_environment_when_its_script_sets_a_value_then_the_next_request_sends_it_and_the_file_keeps_it()
 {
    let ws = workspace_with_requests();
    let outcome = ran(&ws, &chained(Some(true)), &run_args());
    assert_eq!(
        outcome.outputs["sent"]["body"]["query"]["order"],
        json!("o-42")
    );
    assert_eq!(
        notes(&outcome, "s4ve0001"),
        ["saved order_no=o-42 → postman/environments/QC.environment.yaml"]
    );
    assert!(notes(&outcome, "s3nd0001").is_empty());
    let after = std::fs::read_to_string(environment_file(&ws)).expect("the environment");
    assert!(after.contains("value: o-42"), "{after}");
    // Neither --var nor the block's own variable nor a script's local value is the environment's.
    assert!(after.contains("key: http_url\n    value: ''"), "{after}");
    assert!(after.contains("key: token\n    value: ''"), "{after}");
    assert!(!after.contains("local_only"), "{after}");
}

#[test]
fn given_a_request_not_allowed_to_update_the_environment_when_its_script_sets_a_value_then_the_next_request_sends_the_old_one()
 {
    let ws = workspace_with_requests();
    let outcome = ran(&ws, &chained(Some(false)), &run_args());
    assert_eq!(
        outcome.outputs["sent"]["body"]["query"]["order"],
        json!("o-old")
    );
    assert_eq!(
        notes(&outcome, "s4ve0001"),
        ["not saved order_no=o-42: scripts may not update the environment (from this block)"]
    );
    assert_eq!(
        std::fs::read_to_string(environment_file(&ws)).expect("the environment"),
        ENVIRONMENT_FILE
    );
}

#[test]
fn given_a_request_block_without_the_setting_and_nothing_else_set_when_its_script_sets_a_value_then_it_is_written()
 {
    let ws = workspace_with_requests();
    let sent = sent_order(&ws, &chained(None), &run_args());
    assert_eq!(sent, json!("o-42"));
    let after = std::fs::read_to_string(environment_file(&ws)).expect("the environment");
    assert!(after.contains("value: o-42"), "{after}");
}

/// `.postman/preman.yaml` saying `flow` for this test's flow and `workspace` for every flow.
fn layered(ws: &Ws, flow: Option<bool>, workspace: Option<bool>) {
    if flow.is_none() && workspace.is_none() {
        return;
    }
    let mut text = String::from("flows:\n");
    if let Some(on) = workspace {
        text.push_str(&format!("  scriptsModifyEnvVars: {on}\n"));
    }
    if let Some(on) = flow {
        text.push_str(&format!(
            "  files:\n    postman/flows/{FLOW}:\n      scriptsModifyEnvVars: {on}\n"
        ));
    }
    let dir = ws.root().join(".postman");
    std::fs::create_dir_all(&dir).expect("the .postman dir");
    std::fs::write(dir.join("preman.yaml"), text).expect("preman.yaml is written");
}

#[test]
fn given_every_layer_combination_when_run_then_the_nearest_setting_decides_and_says_where_it_came_from()
 {
    let layers = [None, Some(false), Some(true)];
    for block in layers {
        for flow in layers {
            for workspace in layers {
                let ws = workspace_with_requests();
                layered(&ws, flow, workspace);
                let (on, from) = match (block, flow, workspace) {
                    (Some(on), _, _) => (on, "this block"),
                    (None, Some(on), _) => (on, "the flow"),
                    (None, None, Some(on)) => (on, "the workspace"),
                    (None, None, None) => (true, "Postman's default"),
                };
                let case = format!("block {block:?}, flow {flow:?}, workspace {workspace:?}");
                let outcome = ran(&ws, &chained(block), &run_args());
                let sent = &outcome.outputs["sent"]["body"]["query"]["order"];
                assert_eq!(sent, &json!(if on { "o-42" } else { "o-old" }), "{case}");
                let said = notes(&outcome, "s4ve0001");
                if on {
                    assert_eq!(
                        said,
                        ["saved order_no=o-42 → postman/environments/QC.environment.yaml"],
                        "{case}"
                    );
                } else {
                    assert_eq!(
                        said,
                        [format!(
                            "not saved order_no=o-42: scripts may not update the environment (from {from})"
                        )],
                        "{case}"
                    );
                }
            }
        }
    }
}

#[test]
fn given_a_run_that_saves_nothing_when_a_block_allows_updates_then_the_file_is_unchanged() {
    let ws = workspace_with_requests();
    let args = FlowRunArgs {
        save: false,
        ..run_args()
    };
    let outcome = ran(&ws, &chained(Some(true)), &args);
    assert_eq!(
        outcome.outputs["sent"]["body"]["query"]["order"],
        json!("o-old")
    );
    assert_eq!(
        notes(&outcome, "s4ve0001"),
        ["not saved order_no=o-42: the run was started with --no-save"]
    );
    assert_eq!(
        std::fs::read_to_string(environment_file(&ws)).expect("the environment"),
        ENVIRONMENT_FILE
    );
}

#[test]
fn given_a_configuration_read_before_a_request_saves_when_it_is_read_again_then_it_has_the_new_value()
 {
    let ws = workspace_with_requests();
    let mut doc = chained(Some(true));
    let config = "c0nf1g01";
    doc["flow"]["config"]["definitions"][config] = json!({
        "def": { "schema": { "type": "string" }, "required": true, "secret": false },
        "ui": { "color": "grey", "description": "", "name": "Order" }
    });
    doc["lockbox"][config] =
        json!({ "def": { "schema": { "type": "string" } }, "value": "{{order_no}}" });
    let nodes = &mut doc["flow"]["nodes"];
    // Read at the start, before Save Order runs: the run's environment is cached here.
    nodes["g3tconf1"] = node(
        "portal/config@1",
        json!({ "value": format!("@global/{config}") }),
    );
    // Read again once Send Order has run.
    nodes["3val0001"] = node(
        "logic/manipulate@1",
        json!({
            "language": "ts",
            "tscript": "order",
            "variables": [
                { "id": "v0snt001", "type": "value/reference@2", "kind": "reference", "value": "", "key": "sent" },
                { "id": "v0ord001", "type": "portal/config@1", "kind": "global-reference", "value": format!("@global/{config}"), "key": "order" }
            ]
        }),
    );
    nodes["0utput01"] = output(&[
        ("o0sent01", "sent"),
        ("o0frst01", "first"),
        ("o0last01", "last"),
    ]);
    let connections = &mut doc["flow"]["connections"];
    connections["c0nn0003"] = connection("g3tconf1", "value", "0utput01", "outputs|o0frst01");
    connections["c0nn0004"] = connection("s3nd0001", "success", "3val0001", "variables|v0snt001");
    connections["c0nn0005"] = connection("3val0001", "out", "0utput01", "outputs|o0last01");
    ws.write_flow(FLOW, &doc);
    let compiled = ws.compile(FLOW).expect("the flow compiles");
    let outcome = run(&compiled, &run_args());
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    assert_eq!(outcome.outputs["first"], json!("o-old"));
    assert_eq!(outcome.outputs["last"], json!("o-42"));
}
