mod support;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use core_api_rs::catalog::NodeKind;
use core_api_rs::host::{
    DocumentKind, EngineHost, HostPush, MutateOp, RequestKindTag, VariableScope, VariableWrite,
    resolve_within_root,
};
use core_api_rs::mutate::FieldEdit;
use core_api_rs::{Step, Value};
use core_vars_rs::port::interpolate::NoGenerators;
use serde_json::json;
use support::{PROTOCOL_FIXTURES, clone_ws, collection_path, read, usage};

const PING: &str = "postman/collections/payment/Ping.request.yaml";
const ECHO: &str = "postman/collections/payment/Echo.request.yaml";
const PAYMENT: &str = "postman/collections/payment";
const NESTED: &str = "postman/collections/payment/nested";
/// FSEvents delivers in batches; generous, because a miss here is a timeout, not a pass.
const WATCH_TIMEOUT: Duration = Duration::from_secs(10);

type Pushes = Arc<Mutex<Vec<HostPush>>>;

fn host(root: &str) -> (EngineHost, Pushes) {
    let pushes: Pushes = Arc::default();
    let sink = pushes.clone();
    let host = EngineHost::new(root, move |push| sink.lock().unwrap().push(push));
    (host, pushes)
}

/// Waits until a push satisfies `found`, scanning from `from`; answers its index.
fn wait_for(pushes: &Pushes, from: usize, found: impl Fn(&HostPush) -> bool) -> usize {
    let deadline = Instant::now() + WATCH_TIMEOUT;
    loop {
        if let Some(i) = pushes.lock().unwrap().iter().skip(from).position(&found) {
            return from + i;
        }
        assert!(
            Instant::now() < deadline,
            "no such push: {:?}",
            pushes.lock().unwrap()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn changes(push: &HostPush) -> Option<&Vec<String>> {
    match push {
        HostPush::ExternalChange(ids) => Some(ids),
        _ => None,
    }
}

#[test]
fn given_node_ids_when_resolve_within_root_then_escapes_are_refused() {
    let root = "/work/space";

    assert_eq!(
        resolve_within_root(root, PING).unwrap(),
        format!("{root}/{PING}")
    );
    let empty = resolve_within_root(root, "").unwrap_err();
    let absolute = resolve_within_root(root, "/etc/passwd").unwrap_err();
    let outside = resolve_within_root(root, "postman/../../x").unwrap_err();
    let itself = resolve_within_root(root, ".").unwrap_err();

    assert_eq!(empty.message, "a node id is required");
    assert_eq!(absolute.message, "\"/etc/passwd\" is not a node id");
    assert_eq!(
        absolute.details,
        ["node ids are relative to the workspace root"]
    );
    assert_eq!(
        outside.message,
        "\"postman/../../x\" is outside the workspace"
    );
    assert_eq!(outside.details, [format!("workspace root: {root}")]);
    assert_eq!(itself.message, "\".\" is outside the workspace");
}

#[test]
fn given_every_fixture_request_when_read_node_then_it_matches_the_typescript_documents() {
    let root = std::fs::canonicalize(support::FIXTURE_WS)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let (host, _) = host(&root);

    for line in read(&format!("{PROTOCOL_FIXTURES}/ws.documents.jsonl")).lines() {
        let expected: serde_json::Value = serde_json::from_str(line).unwrap();
        let id = expected["nodeId"].as_str().unwrap();
        let document = host.read_node(id).unwrap();
        let actual = serde_json::to_string(&document)
            .unwrap()
            .replace(&root, "/workspace");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&actual).unwrap(),
            expected,
            "{id}"
        );
    }
    host.dispose();
}

#[test]
fn given_group_and_environment_when_read_node_then_kinds_follow_the_catalog() {
    let clone = clone_ws();
    let (host, _) = host(&clone.root);
    std::fs::remove_file(support::definition_path(
        &clone.root,
        &["payment", "nested"],
    ))
    .unwrap();

    let collection = host.read_node(PAYMENT).unwrap();
    let folder = host.read_node(NESTED).unwrap();
    let environment = host
        .read_node("postman/environments/LOCAL.environment.yaml")
        .unwrap();
    let unknown = host.read_node("postman/nothing-here").unwrap_err().message;

    assert_eq!(collection.kind, DocumentKind::Collection);
    assert!(
        collection
            .file
            .ends_with("payment/.resources/definition.yaml")
    );
    assert_eq!(
        (folder.kind, folder.text.as_str(), &folder.data),
        (DocumentKind::Folder, "", &json!(null))
    );
    assert_eq!(environment.kind, DocumentKind::Environment);
    assert_eq!(environment.data["name"], json!("LOCAL"));
    assert_eq!(
        unknown,
        "\"postman/nothing-here\" is not a request, a group or an environment"
    );
}

#[test]
fn given_field_edits_when_write_node_then_the_answer_is_the_re_read_file() {
    let clone = clone_ws();
    let (host, _) = host(&clone.root);
    let edit = FieldEdit {
        path: vec![Step::Key("methodPath".into())],
        value: Some(Value::Str("test.echo.EchoService.Beep".into())),
    };

    let document = host.write_node(PING, &[edit]).unwrap();

    let file = collection_path(&clone.root, &["payment", "Ping.request.yaml"]);
    assert_eq!(document.text, read(&file));
    assert_eq!(
        document.data["methodPath"],
        json!("test.echo.EchoService.Beep")
    );
    let refused = host
        .write_node("postman/environments/LOCAL.environment.yaml", &[])
        .unwrap_err();
    assert_eq!(
        refused.message,
        "an environment is edited through its values, not through field edits"
    );
    host.dispose();
}

#[test]
fn given_raw_text_when_write_text_then_bytes_land_and_bad_yaml_is_refused() {
    let clone = clone_ws();
    let (host, _) = host(&clone.root);
    let file = collection_path(&clone.root, &["payment", "Ping.request.yaml"]);
    let text = read(&file).replace("name: Ping", "# typed by hand\nname: Ping");

    let document = host.write_text(PING, &text).unwrap();
    let refused = usage(host.write_text(PING, "name: [\n"));

    assert_eq!(document.text, text);
    assert_eq!(read(&file), text);
    assert_eq!(
        refused.message,
        "the text is not valid YAML for Ping.request.yaml"
    );
    host.dispose();
}

#[test]
fn given_mutations_when_applied_then_the_catalog_is_pushed_with_the_new_revision() {
    let clone = clone_ws();
    let (host, pushes) = host(&clone.root);
    let first = host.catalog().unwrap();

    let created = host
        .mutate(&MutateOp::CreateRequest {
            parent_id: NESTED.into(),
            name: "Fresh".into(),
            kind: RequestKindTag::Http,
            order: None,
        })
        .unwrap();
    let renamed = host
        .mutate(&MutateOp::Rename {
            target_id: created.node_id.clone().unwrap(),
            name: "Renamed".into(),
        })
        .unwrap();
    let deleted = host
        .mutate(&MutateOp::Delete {
            target_id: renamed.node_id.clone().unwrap(),
        })
        .unwrap();

    assert_eq!(
        created.node_id.as_deref(),
        Some("postman/collections/payment/nested/Fresh.request.yaml")
    );
    assert_eq!(
        renamed.node_id.as_deref(),
        Some("postman/collections/payment/nested/Renamed.request.yaml")
    );
    assert_eq!(deleted.node_id, None);
    // `rebuild` publishes a fresh `buildCatalog`, so the revision starts over, as in host.ts.
    assert_eq!((first.revision, created.revision), (1, 1));
    let catalogs: Vec<_> = pushes
        .lock()
        .unwrap()
        .iter()
        .filter_map(|p| match p {
            HostPush::Catalog(c) => Some(c.clone()),
            _ => None,
        })
        .collect();
    assert!(catalogs.len() >= 3);
    let fresh = &catalogs[0];
    assert!(
        fresh
            .nodes
            .iter()
            .any(|n| n.name == "Fresh" && n.kind == NodeKind::Request)
    );
    host.dispose();
}

#[test]
fn given_mutate_ops_as_json_when_read_then_the_protocol_shape_parses() {
    let op: MutateOp = serde_json::from_value(json!({
        "op": "move", "targetId": PING, "parentId": NESTED, "order": 5
    }))
    .unwrap();
    let reorder: MutateOp = serde_json::from_value(json!({
        "op": "reorder", "orderById": { ECHO: 1, PING: 2 }
    }))
    .unwrap();

    assert_eq!(
        op,
        MutateOp::Move {
            target_id: PING.into(),
            parent_id: NESTED.into(),
            order: Some(5.0)
        }
    );
    assert!(matches!(reorder, MutateOp::Reorder { order_by_id } if order_by_id.len() == 2));
}

#[test]
fn given_a_reorder_of_a_folder_when_mutated_then_its_definition_carries_the_order() {
    let clone = clone_ws();
    let (host, _) = host(&clone.root);

    let mut order_by_id = indexmap::IndexMap::new();
    order_by_id.insert(NESTED.to_string(), 1.0);
    order_by_id.insert(PING.to_string(), 2.0);
    host.mutate(&MutateOp::Reorder { order_by_id }).unwrap();
    let catalog = host.catalog().unwrap();

    let ids: Vec<&str> = catalog.nodes.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(ids[1], NESTED);
    assert_eq!(ids[3], PING);
    host.dispose();
}

#[test]
fn given_a_parent_that_is_a_request_when_create_request_then_usage_error() {
    let clone = clone_ws();
    let (host, _) = host(&clone.root);

    let error = host
        .mutate(&MutateOp::CreateFolder {
            parent_id: PING.into(),
            name: "x".into(),
            order: None,
        })
        .unwrap_err();

    assert_eq!(
        error.message,
        format!("\"{PING}\" is not a collection or folder")
    );
    host.dispose();
}

#[test]
fn given_variable_writes_when_applied_then_the_view_is_re_read() {
    let clone = clone_ws();
    let (host, _) = host(&clone.root);

    let view = host
        .write_variable(&VariableWrite {
            scope: VariableScope::Collection,
            environment: Some("LOCAL".into()),
            at: Some(PING.into()),
            key: "region".into(),
            value: "eu".into(),
        })
        .unwrap();
    let env = host
        .write_variable(&VariableWrite {
            scope: VariableScope::Environment,
            environment: Some("LOCAL".into()),
            at: None,
            key: "greeting".into(),
            value: "hi".into(),
        })
        .unwrap();
    let homeless = host
        .write_variable(&VariableWrite {
            scope: VariableScope::Collection,
            environment: None,
            at: None,
            key: "k".into(),
            value: "v".into(),
        })
        .unwrap_err();
    let unpicked = host
        .write_variable(&VariableWrite {
            scope: VariableScope::Environment,
            environment: None,
            at: None,
            key: "k".into(),
            value: "v".into(),
        })
        .unwrap_err();

    let scopes: Vec<&str> = view.layers.iter().map(|l| l.scope).collect();
    assert_eq!(scopes, ["globals", "collection", "environment"]);
    let region = view.bindings.iter().find(|b| b.key == "region").unwrap();
    assert_eq!((region.value.as_str(), region.scope), ("eu", "collection"));
    let greeting = env.bindings.iter().find(|b| b.key == "greeting").unwrap();
    assert_eq!(
        (greeting.value.as_str(), greeting.shadowed.as_slice()),
        ("hi", &["globals"][..])
    );
    assert!(
        read(&format!(
            "{}/postman/environments/LOCAL.environment.yaml",
            clone.root
        ))
        .contains("# Local development environment.")
    );
    assert_eq!(
        homeless.message,
        "a collection variable needs a request, folder or collection to belong to"
    );
    assert_eq!(unpicked.message, "pick an environment before writing to it");
    host.dispose();
}

#[test]
fn given_text_when_previewed_then_tokens_resolve_through_the_scope_chain() {
    let clone = clone_ws();
    let (host, _) = host(&clone.root);

    let preview = host
        .preview(
            "{{greeting}} {{global_only}} {{greetng}} {{nested_token}}",
            Some("LOCAL"),
            None,
            &mut NoGenerators,
        )
        .unwrap();
    let globals = host
        .preview("{{greeting}}", None, None, &mut NoGenerators)
        .unwrap();
    let unknown = host.variables(Some("NOPE"), None).unwrap_err();

    assert_eq!(preview.text, "hello from-globals {{greetng}} hello world");
    assert_eq!(preview.missing, ["greetng"]);
    assert_eq!(globals.text, "overridden-by-environment");
    assert_eq!(unknown.message, "environment \"NOPE\" not found");
    assert_eq!(unknown.details, ["available:", "  LOCAL"]);
    host.dispose();
}

#[test]
fn given_a_disposed_host_when_asked_then_it_refuses() {
    let clone = clone_ws();
    let (host, _) = host(&clone.root);
    host.dispose();

    let error = host.catalog().unwrap_err();

    assert_eq!(
        error.message,
        format!("the engine for {} is closed", clone.root)
    );
}

#[test]
fn given_external_and_own_writes_when_watching_then_only_the_external_one_is_reported() {
    let clone = clone_ws();
    let (host, pushes) = host(&clone.root);
    host.catalog().unwrap();
    let echo = collection_path(&clone.root, &["payment", "Echo.request.yaml"]);
    // Let the stream settle so no event from the clone itself lands in a later batch.
    std::thread::sleep(Duration::from_millis(300));
    let settled = pushes.lock().unwrap().len();

    std::fs::write(
        &echo,
        read(&echo).replace("name: Echo", "name: Echo Edited"),
    )
    .unwrap();
    let external = wait_for(&pushes, settled, |p| {
        changes(p).is_some_and(|ids| ids.iter().any(|id| id == ECHO))
    });
    let catalog = pushes.lock().unwrap()[..external]
        .iter()
        .rev()
        .find_map(|p| match p {
            HostPush::Catalog(c) => Some(c.clone()),
            _ => None,
        })
        .unwrap();
    assert!(catalog.nodes.iter().any(|n| n.name == "Echo Edited"));
    wait_for(
        &pushes,
        external,
        |p| matches!(p, HostPush::GitStatus(s) if !s.repository),
    );

    std::thread::sleep(Duration::from_millis(300));
    let before_own = pushes.lock().unwrap().len();
    let edit = FieldEdit {
        path: vec![Step::Key("methodPath".into())],
        value: Some(Value::Str("test.echo.EchoService.Beep".into())),
    };
    host.write_node(PING, &[edit]).unwrap();
    let own = wait_for(&pushes, before_own, |p| changes(p).is_some());
    let reported = changes(&pushes.lock().unwrap()[own]).cloned().unwrap();
    assert!(!reported.iter().any(|id| id == PING), "{reported:?}");
    host.dispose();
}
