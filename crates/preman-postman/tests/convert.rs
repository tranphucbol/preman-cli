//! `test/postman.convert.test.ts`: conversion is a pure function, so every case composes a source
//! out of the captured fixtures rather than booting anything.

mod bridge;
mod support;

use bridge::source_from_js;
use preman_errors::Exit;
use preman_postman::convert::{FilePlan, SkippedItem, plan_workspace};
use preman_postman::progress::NoProgress;
use preman_postman::write::apply_plan;
use preman_workspace::environments::load_environment;
use preman_workspace::paths::ORDER_STEP;
use serde_json::{Value, json};
use support::{TempDir, WORKSPACE_ID, detail_of, yaml};

const GRPC_KIND: &str = "grpc-request";
const HTTP_KIND: &str = "http-request";
const WEBSOCKET_KIND: &str = "websocket-request";
const FOLDER_KIND: &str = "folder";
const PROTO_LOCATION: &str =
    "/Users/dev/repos/asset-exchange-v2/src/main/proto/asset/asset-exchange-v2.proto";
const EXCHANGE: &str = "postman/collections/gRpc - Exchange/Exchange.request.yaml";

fn leaf(kind: &str, name: &str, detail: Value) -> Value {
    json!({"kind": kind, "name": name, "detail": detail, "children": []})
}

fn source(collections: Vec<Value>, environments: Vec<Value>) -> Value {
    json!({"workspaceId": WORKSPACE_ID, "name": "Work", "collections": collections, "environments": environments})
}

fn plan(source: &Value) -> FilePlan {
    plan_workspace(&source_from_js(source)).unwrap_or_else(|e| panic!("{e:?}"))
}

fn file_at(plan: &FilePlan, relative_path: &str) -> Value {
    let found = plan
        .files
        .iter()
        .find(|file| file.relative_path == relative_path);
    let Some(found) = found else {
        let paths: Vec<_> = plan
            .files
            .iter()
            .map(|f| f.relative_path.as_str())
            .collect();
        panic!("no {relative_path} in plan; got:\n{}", paths.join("\n"));
    };
    yaml(&found.contents)
}

fn paths(plan: &FilePlan) -> Vec<&str> {
    plan.files
        .iter()
        .map(|f| f.relative_path.as_str())
        .collect()
}

fn grpc_collection(name: &str, request: Value) -> Value {
    let mut detail = detail_of("collection-grpc");
    detail["name"] = json!(name);
    json!({"id": "any", "detail": detail, "items": [leaf(GRPC_KIND, "Exchange", request)]})
}

fn exchange() -> Value {
    grpc_collection("gRpc - Exchange", detail_of("item-grpc-exchange"))
}

fn adapter(items: Vec<Value>) -> Value {
    json!({"id": "any", "detail": detail_of("collection-adapter"), "items": items})
}

#[test]
fn given_a_grpc_item_when_planned_then_method_descriptor_survives_verbatim() {
    let detail = detail_of("item-grpc-exchange");
    let written = file_at(&plan(&source(vec![exchange()], vec![])), EXCHANGE);
    assert_eq!(written["methodDescriptor"], detail["methodDescriptor"]);
    assert_eq!(written["methodPath"], "pe.aev2.ExchangeService.Exchange");
}

#[test]
fn given_a_grpc_item_when_planned_then_postmans_identity_fields_are_dropped() {
    let written = file_at(&plan(&source(vec![exchange()], vec![])), EXCHANGE);
    for key in ["id", "collectionId", "__objectPoolBusterKey"] {
        assert!(written.get(key).is_none(), "{key} was kept");
    }
    assert_eq!(written["settings"], json!({"secureConnection": true}));
}

#[test]
fn given_a_file_backed_schema_when_planned_then_the_proto_path_is_kept_and_declared() {
    let plan = plan(&source(vec![exchange()], vec![]));
    assert_eq!(
        file_at(&plan, EXCHANGE)["schema"],
        json!({"source": "file", "location": PROTO_LOCATION})
    );
    assert_eq!(
        file_at(&plan, ".postman/resources.yaml")["localResources"]["specs"],
        json!([PROTO_LOCATION])
    );
}

#[test]
fn given_an_api_backed_schema_when_planned_then_the_cloud_pointer_is_dropped() {
    let mut detail = detail_of("item-grpc-exchange");
    detail["schema"] = json!({"source": "api", "apiId": "a", "versionId": "v"});
    let plan = plan(&source(
        vec![grpc_collection("gRpc - Exchange", detail)],
        vec![],
    ));
    assert!(file_at(&plan, EXCHANGE).get("schema").is_none());
    assert_eq!(
        file_at(&plan, ".postman/resources.yaml"),
        json!({"workspace": {"id": WORKSPACE_ID}})
    );
}

#[test]
fn given_an_item_tree_when_planned_then_order_follows_the_items_array() {
    let legacy = json!({
        "kind": FOLDER_KIND,
        "name": "Legacy",
        "detail": detail_of("item-folder-legacy"),
        "children": [leaf(HTTP_KIND, "Login", detail_of("item-http-login"))],
    });
    let profile = leaf(HTTP_KIND, "Profile", detail_of("item-http-profile"));
    let plan = plan(&source(vec![adapter(vec![legacy, profile])], vec![]));
    let order_of = |path: &str| file_at(&plan, path)["order"].as_f64();
    assert_eq!(
        order_of("postman/collections/Adapter/Legacy/.resources/definition.yaml"),
        Some(0.0)
    );
    assert_eq!(
        order_of("postman/collections/Adapter/Profile.request.yaml"),
        Some(ORDER_STEP)
    );
    assert_eq!(
        order_of("postman/collections/Adapter/Legacy/Login.request.yaml"),
        Some(0.0)
    );
}

#[test]
fn given_two_collections_with_one_name_when_planned_then_the_second_is_suffixed() {
    let request = detail_of("item-grpc-exchange");
    let plan = plan(&source(
        vec![
            grpc_collection("Adapter", request.clone()),
            grpc_collection("Adapter", request),
        ],
        vec![],
    ));
    let suffixed = "postman/collections/Adapter (2)/.resources/definition.yaml";
    assert!(paths(&plan).contains(&suffixed));
    assert_eq!(file_at(&plan, suffixed)["name"], "Adapter");
}

#[test]
fn given_a_collection_name_with_a_slash_when_planned_then_it_becomes_one_safe_segment() {
    let plan = plan(&source(
        vec![grpc_collection(
            "Refund / Core",
            detail_of("item-grpc-exchange"),
        )],
        vec![],
    ));
    let safe = "postman/collections/Refund Core/.resources/definition.yaml";
    assert!(paths(&plan).contains(&safe));
    assert_eq!(file_at(&plan, safe)["name"], "Refund / Core");
}

#[test]
fn given_a_websocket_item_when_planned_then_it_is_skipped_and_named() {
    let socket = leaf(WEBSOCKET_KIND, "Legacy Socket", detail_of("item-websocket"));
    let plan = plan(&source(vec![adapter(vec![socket])], vec![]));
    assert_eq!(
        plan.skipped,
        vec![SkippedItem {
            path: "Adapter/Legacy Socket".into(),
            kind: WEBSOCKET_KIND.into()
        }]
    );
    assert!(!paths(&plan).contains(&"postman/collections/Adapter/Legacy Socket.request.yaml"));
    assert!(plan.counts.iter().all(|(kind, _)| kind != WEBSOCKET_KIND));
}

#[test]
fn given_a_response_missing_method_path_when_planned_then_it_fails_at_the_boundary() {
    let mut request = detail_of("item-grpc-exchange");
    request
        .as_object_mut()
        .map(|o| o.shift_remove("methodPath"));
    let broken = source(
        vec![
            json!({"id": "any", "detail": detail_of("collection-grpc"), "items": [leaf(GRPC_KIND, "Exchange", request)]}),
        ],
        vec![],
    );
    let Err(failure) = plan_workspace(&source_from_js(&broken)) else {
        panic!("a request with no methodPath must not become a file");
    };
    assert_eq!(failure.exit_code, Exit::Transport);
    assert!(failure.details.join("\n").contains("methodPath"));
}

#[test]
fn given_an_http_only_workspace_when_planned_then_resources_carries_only_the_workspace_id() {
    let profile = leaf(HTTP_KIND, "Profile", detail_of("item-http-profile"));
    let plan = plan(&source(vec![adapter(vec![profile])], vec![]));
    assert_eq!(
        file_at(&plan, ".postman/resources.yaml"),
        json!({"workspace": {"id": WORKSPACE_ID}})
    );
}

#[test]
fn given_an_environment_when_planned_then_its_values_survive() {
    let plan = plan(&source(vec![], vec![detail_of("environment-staging")]));
    let written = file_at(&plan, "postman/environments/staging.environment.yaml");
    assert_eq!(written["name"], "staging");
    let keys: Vec<_> = written["values"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|v| v["key"].clone())
        .collect();
    assert_eq!(
        keys,
        vec![json!("base_url"), json!("grpc_url"), json!("token")]
    );
}

#[test]
fn given_an_environment_with_null_fields_when_applied_and_loaded_then_unset_rows_stay_enabled() {
    let mut environment = detail_of("environment-staging");
    environment["values"] = json!([
        {"key": "base_url", "value": "https://adapter.example.test", "enabled": null, "type": null},
        {"key": "empty", "value": null, "enabled": true, "type": "default"},
        {"key": "off", "value": "x", "enabled": false, "type": null},
    ]);
    let planned = plan(&source(vec![], vec![environment]));
    let relative = "postman/environments/staging.environment.yaml";
    assert_eq!(
        file_at(&planned, relative)["values"],
        json!([
            {"key": "base_url", "value": "https://adapter.example.test"},
            {"key": "empty", "value": null, "enabled": true, "type": "default"},
            {"key": "off", "value": "x", "enabled": false},
        ])
    );

    let temporary = TempDir::new("environment-nulls");
    let target = temporary.join("work");
    apply_plan(&target, &planned, &NoProgress).unwrap_or_else(|e| panic!("{e:?}"));
    let loaded =
        load_environment(&format!("{target}/{relative}")).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(loaded.name, "staging");
    let values: Vec<(&str, &str)> = loaded
        .values
        .iter()
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect();
    assert_eq!(
        values,
        [("base_url", "https://adapter.example.test"), ("empty", "")]
    );

    let mut environment = detail_of("environment-staging");
    environment["values"] = Value::Null;
    let empty = plan(&source(vec![], vec![environment]));
    assert_eq!(file_at(&empty, relative)["values"], json!([]));
}

#[test]
fn given_a_plan_when_applied_then_every_file_lands_under_the_target() {
    let temporary = TempDir::new("migrate");
    let target = temporary.join("work");
    let plan = plan(&source(vec![exchange()], vec![]));
    apply_plan(&target, &plan, &NoProgress).unwrap_or_else(|e| panic!("{e:?}"));
    for file in &plan.files {
        let on_disk = std::fs::read_to_string(temporary.0.join("work").join(&file.relative_path));
        assert_eq!(
            on_disk.ok().as_deref(),
            Some(file.contents.as_str()),
            "{}",
            file.relative_path
        );
    }
}

#[test]
fn given_a_plan_when_applied_to_a_non_empty_directory_then_nothing_is_written() {
    let temporary = TempDir::new("migrate");
    std::fs::write(temporary.0.join("notes.txt"), "mine\n").unwrap_or_else(|e| panic!("{e}"));
    let plan = plan(&source(vec![exchange()], vec![]));
    let target = temporary.0.to_string_lossy().into_owned();
    let Err(failure) = apply_plan(&target, &plan, &NoProgress) else {
        panic!("a non-empty target must be refused");
    };
    assert_eq!(failure.message, format!("{target} is not empty"));
    assert_eq!(failure.details[0], "it already holds notes.txt");
    let names: Vec<_> = std::fs::read_dir(&temporary.0)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec!["notes.txt"]);
}
