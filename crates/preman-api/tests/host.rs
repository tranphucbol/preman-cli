mod support;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use preman_api::catalog::NodeKind;
use preman_api::git::GitStatus;
use preman_api::host::{
    DocumentKind, EngineHost, GIT_STATUS_DEBOUNCE, GitReader, HostOptions, HostPush, MutateOp,
    RequestKindTag, VariableScope, VariableWrite, resolve_within_root,
};
use preman_api::mutate::FieldEdit;
use preman_api::{Step, Value};
use preman_vars::interpolate::NoGenerators;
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
fn given_a_globals_write_when_applied_then_the_file_takes_it_and_is_created_when_missing() {
    let clone = clone_ws();
    let (host, _) = host(&clone.root);
    let file = format!("{}/postman/globals/workspace.globals.yaml", clone.root);
    let global = |key: &str, value: &str| VariableWrite {
        scope: VariableScope::Globals,
        environment: None,
        at: None,
        key: key.into(),
        value: value.into(),
    };

    let view = host.write_variable(&global("region", "eu")).unwrap();
    let kept = read(&file);
    std::fs::remove_file(&file).unwrap();
    let created = host.write_variable(&global("region", "us")).unwrap();

    let globals = view.layers.iter().find(|l| l.scope == "globals").unwrap();
    assert!(globals.writable);
    let region = view.bindings.iter().find(|b| b.key == "region").unwrap();
    assert_eq!((region.value.as_str(), region.scope), ("eu", "globals"));
    assert!(kept.contains("global_only"));
    let region = created.bindings.iter().find(|b| b.key == "region").unwrap();
    assert_eq!(region.value, "us");
    assert_eq!(created.bindings.len(), 1);
    assert!(read(&file).starts_with("name: Globals\n"));
    host.dispose();
}

#[test]
fn given_an_environment_value_when_moved_then_it_leaves_the_environment_for_the_new_layer() {
    let clone = clone_ws();
    let (host, _) = host(&clone.root);
    let environment = format!("{}/postman/environments/LOCAL.environment.yaml", clone.root);
    let before = read(&environment);
    let moved = |scope: VariableScope, from: VariableScope| {
        host.move_variable(
            &VariableWrite {
                scope,
                environment: Some("LOCAL".into()),
                at: Some(PING.into()),
                key: "greeting".into(),
                value: "hello".into(),
            },
            from,
        )
    };

    let to_collection = moved(VariableScope::Collection, VariableScope::Environment).unwrap();
    let after = read(&environment);
    let to_globals = moved(VariableScope::Globals, VariableScope::Collection).unwrap();

    let greeting = |view: &preman_api::variables::VariableView| {
        let b = view.bindings.iter().find(|b| b.key == "greeting").unwrap();
        (b.value.clone(), b.scope)
    };
    assert_eq!(greeting(&to_collection), ("hello".into(), "collection"));
    assert!(!after.contains("key: greeting"), "{after}");
    let removed = ["  - key: greeting", "    value: hello"];
    let untouched: Vec<&str> = before.lines().filter(|l| !removed.contains(l)).collect();
    assert_eq!(after.lines().collect::<Vec<_>>(), untouched);
    assert_eq!(greeting(&to_globals), ("hello".into(), "globals"));
    let collection = to_globals
        .layers
        .iter()
        .find(|l| l.scope == "collection")
        .unwrap();
    assert!(!collection.values.contains_key("greeting"));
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
fn given_several_texts_when_previewed_together_then_each_answer_matches_its_own_preview() {
    let clone = clone_ws();
    let (host, _) = host(&clone.root);
    let texts = ["{{greeting}}", "{{greetng}} plain", "{{nested_token}}"].map(String::from);

    let together = host
        .preview_many(&texts, Some("LOCAL"), None, &mut NoGenerators)
        .unwrap();
    let alone: Vec<_> = texts
        .iter()
        .map(|text| {
            host.preview(text, Some("LOCAL"), None, &mut NoGenerators)
                .unwrap()
        })
        .collect();

    assert_eq!(together, alone);
    assert_eq!(together[1].text, "{{greetng}} plain");
    assert_eq!(together[1].missing, ["greetng"]);
    host.dispose();
}

#[test]
fn given_no_texts_when_previewed_together_then_the_answer_is_empty() {
    let clone = clone_ws();
    let (host, _) = host(&clone.root);

    let answer = host
        .preview_many(&[], Some("LOCAL"), None, &mut NoGenerators)
        .unwrap();
    let unknown = host
        .preview_many(&["x".to_owned()], Some("NOPE"), None, &mut NoGenerators)
        .unwrap_err();

    assert!(answer.is_empty());
    assert_eq!(unknown.message, "environment \"NOPE\" not found");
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

/// A git that answers only when the test lets it, counting the reads it was asked for.
struct GatedGit {
    open: Mutex<bool>,
    turn: std::sync::Condvar,
    reads: std::sync::atomic::AtomicUsize,
}

impl GatedGit {
    fn new() -> Arc<GatedGit> {
        Arc::new(GatedGit {
            open: Mutex::new(false),
            turn: std::sync::Condvar::new(),
            reads: std::sync::atomic::AtomicUsize::new(0),
        })
    }

    fn reader(self: &Arc<Self>) -> GitReader {
        let gate = self.clone();
        Arc::new(move |_root: &str| {
            gate.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let mut open = gate.open.lock().unwrap();
            while !*open {
                open = gate.turn.wait(open).unwrap();
            }
            GitStatus {
                repository: false,
                branch: None,
                files: Default::default(),
                warning: Some("gated".into()),
            }
        })
    }

    fn release(&self) {
        *self.open.lock().unwrap() = true;
        self.turn.notify_all();
    }
}

fn gated_host(root: &str, git: &Arc<GatedGit>) -> (EngineHost, Pushes) {
    let pushes: Pushes = Arc::default();
    let sink = pushes.clone();
    let options = HostOptions {
        git: git.reader(),
        ..HostOptions::default()
    };
    let host = EngineHost::with_options(root, options, move |push| sink.lock().unwrap().push(push));
    (host, pushes)
}

#[test]
fn given_a_git_status_that_hangs_when_saving_then_the_save_does_not_wait_for_it() {
    let clone = clone_ws();
    let git = GatedGit::new();
    let (host, _) = gated_host(&clone.root, &git);
    host.catalog().unwrap();

    let asking = host.clone();
    let status = std::thread::spawn(move || asking.git_status().unwrap());
    while git.reads.load(std::sync::atomic::Ordering::SeqCst) == 0 {
        std::thread::sleep(Duration::from_millis(5));
    }
    let edit = FieldEdit {
        path: vec![Step::Key("methodPath".into())],
        value: Some(Value::Str("test.echo.EchoService.Beep".into())),
    };
    let started = Instant::now();
    let saved = host.write_node(PING, &[edit]).unwrap();
    let read = host.read_node(ECHO).unwrap();
    let variables = host.variables(None, Some(PING)).unwrap();
    let found = host.grep("Beep", None).unwrap();
    let waited = started.elapsed();

    assert!(!status.is_finished(), "git answered before it was let go");
    assert!(waited < Duration::from_secs(1), "{waited:?}");
    assert_eq!(
        saved.data["methodPath"],
        json!("test.echo.EchoService.Beep")
    );
    assert_eq!(read.node_id, ECHO);
    assert!(variables.environment.is_none());
    assert!(!found.matches.is_empty());
    git.release();
    assert_eq!(status.join().unwrap().warning.as_deref(), Some("gated"));
    host.dispose();
}

#[test]
fn given_a_watcher_batch_when_git_is_read_then_its_push_follows_the_catalog_and_a_stale_read_is_dropped()
 {
    let clone = clone_ws();
    let git = GatedGit::new();
    let (host, pushes) = gated_host(&clone.root, &git);
    host.catalog().unwrap();
    let echo = collection_path(&clone.root, &["payment", "Echo.request.yaml"]);
    let ping = collection_path(&clone.root, &["payment", "Ping.request.yaml"]);

    host.reconcile(std::slice::from_ref(&echo)).unwrap();
    while git.reads.load(std::sync::atomic::Ordering::SeqCst) == 0 {
        std::thread::sleep(Duration::from_millis(5));
    }
    // The first read is stuck in git; a second batch schedules a second read.
    host.reconcile(std::slice::from_ref(&ping)).unwrap();
    std::thread::sleep(GIT_STATUS_DEBOUNCE);
    git.release();
    std::thread::sleep(GIT_STATUS_DEBOUNCE + Duration::from_millis(200));

    let pushes = pushes.lock().unwrap().clone();
    let kinds: Vec<&str> = pushes
        .iter()
        .map(|p| match p {
            HostPush::Catalog(_) => "catalog",
            HostPush::ExternalChange(_) => "external-change",
            HostPush::GitStatus(_) => "git-status",
            HostPush::Degraded(_) => "degraded",
        })
        .filter(|kind| *kind != "degraded")
        .collect();
    assert_eq!(
        kinds,
        [
            "catalog",
            "external-change",
            "catalog",
            "external-change",
            "git-status"
        ]
    );
    host.dispose();
}

#[test]
fn given_create_flow_when_mutated_then_an_empty_postman_flow_is_written_and_listed() {
    let clone = clone_ws();
    let (host, _) = host(&clone.root);

    let result = host
        .mutate(&MutateOp::CreateFlow {
            name: "Checkout".into(),
            parent_id: None,
        })
        .unwrap();

    assert_eq!(
        result.node_id.as_deref(),
        Some("postman/flows/Checkout.flow")
    );
    let document = host.read_node("postman/flows/Checkout.flow").unwrap();
    assert_eq!(document.kind, DocumentKind::Flow);
    assert_eq!(document.data["version"], json!(1));
    assert_eq!(document.data["flow"]["nodes"], json!({}));
    assert_eq!(
        document.data["_postman_exported_using"],
        json!("Postman/Local Mode")
    );
    assert!(
        document
            .text
            .contains("\n\t\"flow\": {\n\t\t\"description\": \"\",")
    );
    let catalog = host.catalog().unwrap();
    let row = catalog
        .nodes
        .iter()
        .find(|n| n.id == "postman/flows/Checkout.flow")
        .unwrap();
    assert_eq!((row.kind, row.name.as_str()), (NodeKind::Flow, "Checkout"));
}

#[test]
fn given_a_flow_when_duplicated_then_a_copy_with_its_own_name_and_id_is_written_beside_it() {
    let clone = clone_ws();
    let (host, _) = host(&clone.root);
    host.mutate(&MutateOp::CreateFlow {
        name: "Checkout".into(),
        parent_id: None,
    })
    .unwrap();

    let result = host
        .mutate(&MutateOp::Duplicate {
            target_id: "postman/flows/Checkout.flow".into(),
            order: None,
        })
        .unwrap();

    assert_eq!(
        result.node_id.as_deref(),
        Some("postman/flows/Checkout copy.flow")
    );
    let original = host.read_node("postman/flows/Checkout.flow").unwrap();
    let copy = host.read_node("postman/flows/Checkout copy.flow").unwrap();
    assert_eq!(copy.data["name"], json!("Checkout copy"));
    assert_ne!(
        copy.data["info"]["_postman_id"],
        original.data["info"]["_postman_id"]
    );
    assert_eq!(copy.data["flow"], original.data["flow"]);
    assert!(
        copy.text
            .starts_with("{\n\t\"version\": 1,\n\t\"name\": \"Checkout copy\",")
    );
}

#[test]
fn given_a_flow_when_renamed_then_its_file_and_name_follow_and_a_move_is_refused() {
    let clone = clone_ws();
    let (host, _) = host(&clone.root);
    host.mutate(&MutateOp::CreateFlow {
        name: "Checkout".into(),
        parent_id: None,
    })
    .unwrap();

    let renamed = host
        .mutate(&MutateOp::Rename {
            target_id: "postman/flows/Checkout.flow".into(),
            name: "Pay".into(),
        })
        .unwrap();
    let moved = host.mutate(&MutateOp::Move {
        target_id: "postman/flows/Pay.flow".into(),
        parent_id: "postman/collections/admin".into(),
        order: None,
    });

    assert_eq!(renamed.node_id.as_deref(), Some("postman/flows/Pay.flow"));
    let document = host.read_node("postman/flows/Pay.flow").unwrap();
    assert_eq!(document.data["name"], json!("Pay"));
    assert_eq!(document.kind, DocumentKind::Flow);
    let error = moved.expect_err("a flow stays where flows are");
    assert_eq!(error.message, "postman/flows/Pay.flow is a flow");
    assert!(
        std::path::Path::new(&clone.root)
            .join("postman/flows/Pay.flow")
            .exists()
    );
}

#[test]
fn given_a_flow_when_edited_through_the_host_then_the_edit_lands_and_reads_back() {
    let clone = clone_ws();
    let (host, _) = host(&clone.root);
    host.mutate(&MutateOp::CreateFlow {
        name: "F".into(),
        parent_id: None,
    })
    .unwrap();

    let document = host
        .edit_flow("postman/flows/F.flow", |text| {
            Ok(text.replacen("\"description\": \"\"", "\"description\": \"edited\"", 1))
        })
        .unwrap();

    assert_eq!(document.data["description"], json!("edited"));
    let refused = usage(host.edit_flow(PING, |text| Ok(text.to_owned())));
    assert_eq!(refused.message, format!("\"{PING}\" is not a flow"));
}

#[test]
fn given_a_flow_text_that_is_not_a_flow_when_written_then_it_is_refused() {
    let clone = clone_ws();
    let (host, _) = host(&clone.root);
    host.mutate(&MutateOp::CreateFlow {
        name: "F".into(),
        parent_id: None,
    })
    .unwrap();

    let refused = usage(host.write_text("postman/flows/F.flow", "{\"name\": \"x\"}"));
    assert_eq!(refused.message, "F.flow is not a flow");
    let written = host
        .write_text("postman/flows/F.flow", "{\"name\": \"x\", \"flow\": {}}")
        .unwrap();
    assert_eq!(written.data["name"], json!("x"));
}
