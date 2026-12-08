mod support;

use preman_api::catalog::{NodeKind, Protocol, build_catalog, refresh_catalog};
use preman_api::grep::{FieldStep, Where, grep_workspace};
use support::{
    FIXTURE_HTTP_WS, FIXTURE_WS, PROTOCOL_FIXTURES, clone_of, clone_ws, collection_path,
    definition_path, read,
};

/// The catalog as JSON with the root spelled `/workspace`, as `scripts/fixtures.ts` writes it.
fn snapshot(fixture: &str) -> serde_json::Value {
    let root = std::fs::canonicalize(fixture)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let catalog = build_catalog(&root).unwrap();
    let text = serde_json::to_string(&catalog)
        .unwrap()
        .replace(&root, "/workspace");
    serde_json::from_str(&text).unwrap()
}

fn recorded(name: &str) -> serde_json::Value {
    serde_json::from_str(&read(&format!("{PROTOCOL_FIXTURES}/{name}"))).unwrap()
}

#[test]
fn given_fixture_workspace_when_build_catalog_then_it_matches_the_typescript_snapshot() {
    assert_eq!(snapshot(FIXTURE_WS), recorded("ws.catalog.json"));
}

/// The TypeScript had no flows, so its recording has no flow rows: they are proven apart.
fn without_flows(mut catalog: serde_json::Value) -> serde_json::Value {
    catalog["nodes"]
        .as_array_mut()
        .unwrap()
        .retain(|node| node["kind"] != "flow");
    catalog
}

#[test]
fn given_http_workspace_when_build_catalog_then_it_matches_the_typescript_snapshot() {
    assert_eq!(
        without_flows(snapshot(FIXTURE_HTTP_WS)),
        recorded("http-ws.catalog.json")
    );
}

#[test]
fn given_flows_in_postman_flows_when_build_catalog_then_each_is_a_top_level_flow_row_by_file() {
    let catalog = snapshot(FIXTURE_HTTP_WS);
    let flows: Vec<_> = catalog["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|node| node["kind"] == "flow")
        .collect();

    let ids: Vec<&str> = flows.iter().map(|n| n["id"].as_str().unwrap()).collect();
    assert_eq!(
        ids,
        [
            "postman/flows/login-profile.flow",
            "postman/flows/nested.flow",
            "postman/flows/with-module.flow",
            "postman/flows/with-unknown.flow"
        ]
    );
    assert_eq!(
        *flows[0],
        serde_json::json!({
            "id": "postman/flows/login-profile.flow",
            "kind": "flow",
            "name": "Login then profile",
            "file": "/workspace/postman/flows/login-profile.flow",
            "parentId": null,
            "depth": 0,
            "order": 9_007_199_254_740_991_i64
        })
    );
    let last_request = catalog["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .rposition(|node| node["kind"] != "flow")
        .unwrap();
    let first_flow = catalog["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .position(|node| node["kind"] == "flow")
        .unwrap();
    assert!(last_request < first_flow, "flows follow the collections");
}

#[test]
fn given_one_flow_edited_when_refresh_catalog_then_only_that_flow_row_is_reread() {
    let clone = clone_of(FIXTURE_HTTP_WS);
    let before = build_catalog(&clone.root).unwrap();
    let flow = format!("{}/postman/flows/nested.flow", clone.root);
    let text = read(&flow);
    let name = before
        .nodes
        .iter()
        .find(|n| n.file == flow)
        .unwrap()
        .name
        .clone();
    std::fs::write(
        &flow,
        text.replacen(&format!("\"name\": \"{name}\""), "\"name\": \"Renamed\"", 1),
    )
    .unwrap();
    // Changed on disk but not reported: a structural rebuild would pick it up, a row refresh
    // must not.
    let login = collection_path(&clone.root, &["admin", "Login.request.yaml"]);
    std::fs::write(
        &login,
        read(&login).replacen("name: Login", "name: Sneaky", 1),
    )
    .unwrap();

    let after = refresh_catalog(&before, std::slice::from_ref(&flow)).unwrap();

    assert_eq!(after.revision, before.revision + 1);
    assert_eq!(
        after.nodes.iter().find(|n| n.file == flow).unwrap().name,
        "Renamed"
    );
    for node in after.nodes.iter().filter(|n| n.file != flow) {
        assert_eq!(Some(node), before.nodes.iter().find(|c| c.id == node.id));
    }
}

#[test]
fn given_a_new_flow_file_when_refresh_catalog_then_it_appears() {
    let clone = clone_of(FIXTURE_HTTP_WS);
    let before = build_catalog(&clone.root).unwrap();
    let flow = format!("{}/postman/flows/fresh.flow", clone.root);
    std::fs::write(&flow, "{\"name\": \"Fresh\", \"flow\": {}}").unwrap();

    let after = refresh_catalog(&before, std::slice::from_ref(&flow)).unwrap();

    let row = after.nodes.iter().find(|n| n.file == flow).unwrap();
    assert_eq!((row.kind, row.name.as_str()), (NodeKind::Flow, "Fresh"));
}

#[test]
fn given_nested_folder_when_build_catalog_then_depth_and_parent_id_chain() {
    let clone = clone_ws();
    let catalog = build_catalog(&clone.root).unwrap();
    let folder = catalog
        .nodes
        .iter()
        .find(|n| n.kind == NodeKind::Folder)
        .unwrap();
    let deep = catalog
        .nodes
        .iter()
        .find(|n| n.name == "Deep Echo")
        .unwrap();

    assert_eq!(folder.depth, 1);
    assert_eq!(
        folder.parent_id.as_deref(),
        Some("postman/collections/payment")
    );
    assert_eq!(deep.depth, 2);
    assert_eq!(deep.parent_id.as_ref(), Some(&folder.id));
}

#[test]
fn given_one_request_edited_when_refresh_catalog_then_only_that_node_is_reparsed() {
    let clone = clone_ws();
    let before = build_catalog(&clone.root).unwrap();
    let file = collection_path(&clone.root, &["payment", "Ping.request.yaml"]);
    std::fs::write(
        &file,
        read(&file).replace("test.echo.EchoService.Ping", "test.echo.EchoService.Beep"),
    )
    .unwrap();

    let after = refresh_catalog(&before, std::slice::from_ref(&file)).unwrap();

    assert_eq!(after.revision, before.revision + 1);
    assert_eq!(
        after
            .nodes
            .iter()
            .find(|n| n.file == file)
            .unwrap()
            .label
            .as_deref(),
        Some("Beep")
    );
    for node in after.nodes.iter().filter(|n| n.file != file) {
        assert_eq!(Some(node), before.nodes.iter().find(|c| c.id == node.id));
    }
}

#[test]
fn given_renamed_request_when_refresh_catalog_then_tree_is_rebuilt_and_reordered() {
    let clone = clone_ws();
    let before = build_catalog(&clone.root).unwrap();
    let file = collection_path(&clone.root, &["payment", "Ping.request.yaml"]);
    std::fs::write(&file, read(&file).replace("name: Ping", "name: Aaa Ping")).unwrap();

    let after = refresh_catalog(&before, std::slice::from_ref(&file)).unwrap();

    assert_eq!(
        after.nodes.iter().find(|n| n.file == file).unwrap().name,
        "Aaa Ping"
    );
    assert_eq!(after.revision, 2);
}

#[test]
fn given_changed_definition_when_refresh_catalog_then_subtree_is_rebuilt() {
    let clone = clone_ws();
    let before = build_catalog(&clone.root).unwrap();
    let file = definition_path(&clone.root, &["payment", "nested"]);
    std::fs::write(&file, read(&file).replace("name: nested", "name: renested")).unwrap();

    let after = refresh_catalog(&before, &[file]).unwrap();

    assert!(after.nodes.iter().any(|n| n.name == "renested"));
    assert_eq!(after.revision, before.revision + 1);
}

#[test]
fn given_changed_environment_when_refresh_catalog_then_nodes_are_kept() {
    let clone = clone_ws();
    let before = build_catalog(&clone.root).unwrap();
    let file = format!("{}/postman/environments/LOCAL.environment.yaml", clone.root);
    std::fs::write(
        &file,
        format!(
            "{}\n  - key: added_by_test\n    value: \"1\"\n",
            read(&file)
        ),
    )
    .unwrap();

    let after = refresh_catalog(&before, &[file]).unwrap();

    assert!(
        after.environments[0]
            .keys
            .contains(&"added_by_test".to_string())
    );
    assert_eq!(after.nodes, before.nodes);
}

#[test]
fn given_new_request_file_when_refresh_catalog_then_node_appears() {
    let clone = clone_ws();
    let before = build_catalog(&clone.root).unwrap();
    let file = collection_path(&clone.root, &["payment", "Fresh.request.yaml"]);
    std::fs::write(
        &file,
        "$kind: http-request\nname: Fresh\nurl: http://127.0.0.1/x\nmethod: put\n",
    )
    .unwrap();

    let after = refresh_catalog(&before, &[file]).unwrap();

    let fresh = after.nodes.iter().find(|n| n.name == "Fresh").unwrap();
    assert_eq!(fresh.protocol, Some(Protocol::Http));
    assert_eq!(fresh.label.as_deref(), Some("PUT"));
}

#[test]
fn given_query_when_grep_then_results_carry_field_path() {
    let clone = clone_ws();
    let catalog = build_catalog(&clone.root).unwrap();

    let result = grep_workspace(&catalog, "EchoService.Ping", None);

    let hit = result
        .matches
        .iter()
        .find(|m| m.node_id == "postman/collections/payment/Ping.request.yaml")
        .unwrap();
    assert_eq!(hit.field_path, vec![FieldStep::Key("methodPath".into())]);
    assert_eq!(hit.place, Where::Value);
    assert!(hit.preview.contains("EchoService.Ping"));
    assert!(result.warnings.is_empty());
}

#[test]
fn given_match_in_folder_definition_when_grep_then_node_id_is_the_folders_tree_id() {
    let clone = clone_ws();
    let file = definition_path(&clone.root, &["payment", "nested"]);
    std::fs::write(
        &file,
        format!("{}description: zebra crossing\n", read(&file)),
    )
    .unwrap();
    let catalog = build_catalog(&clone.root).unwrap();

    let result = grep_workspace(&catalog, "ZEBRA", None);

    assert_eq!(result.matches.len(), 1);
    assert_eq!(
        result.matches[0].node_id,
        "postman/collections/payment/nested"
    );
    assert_eq!(result.matches[0].file, file);
}

#[test]
fn given_limit_when_more_matches_exist_then_result_is_truncated() {
    let clone = clone_ws();
    let catalog = build_catalog(&clone.root).unwrap();

    let result = grep_workspace(&catalog, "e", Some(2));

    assert_eq!(result.matches.len(), 2);
    assert!(result.truncated);
}

#[test]
fn given_query_matching_nothing_when_grep_then_no_matches_and_no_warnings() {
    let clone = clone_ws();
    let catalog = build_catalog(&clone.root).unwrap();

    let result = grep_workspace(&catalog, "no-such-text-anywhere", None);

    assert!(result.matches.is_empty());
    assert!(!result.truncated);
    assert!(result.warnings.is_empty());
}

#[test]
fn given_base64_descriptor_when_grep_then_it_is_not_searched() {
    let clone = clone_ws();
    let file = collection_path(&clone.root, &["payment", "Descriptor Only.request.yaml"]);
    let descriptor = read(&file)
        .lines()
        .find_map(|l| {
            l.trim_start()
                .strip_prefix("methodDescriptor: ")
                .map(str::to_string)
        })
        .unwrap();
    let catalog = build_catalog(&clone.root).unwrap();

    let needle: String = descriptor.trim_matches('"').chars().take(12).collect();
    let result = grep_workspace(&catalog, &needle, None);

    assert!(result.matches.is_empty(), "{:?}", result.matches);
}

#[test]
fn given_many_requests_and_two_broken_when_build_catalog_then_the_first_in_tree_order_is_reported()
{
    let clone = clone_ws();
    let bulk = format!("{}/postman/collections/Bulk", clone.root);
    for folder in ["a", "b"] {
        std::fs::create_dir_all(format!("{bulk}/{folder}")).unwrap();
    }
    for n in 0..100 {
        std::fs::write(
            format!("{bulk}/b/r{n}.request.yaml"),
            format!("$kind: http-request\nname: r{n}\nurl: ''\nmethod: GET\n"),
        )
        .unwrap();
    }
    for broken in ["a/aa", "a/zz", "b/bb"] {
        std::fs::write(format!("{bulk}/{broken}.request.yaml"), "url: [unclosed\n").unwrap();
    }

    let error = build_catalog(&clone.root).unwrap_err();

    let first = format!("failed to parse {bulk}/a/aa.request.yaml");
    assert!(error.message.starts_with(&first), "{}", error.message);
}

#[test]
fn given_many_requests_when_build_catalog_then_every_one_is_a_node_in_order() {
    let clone = clone_ws();
    let bulk = format!("{}/postman/collections/Bulk", clone.root);
    std::fs::create_dir_all(&bulk).unwrap();
    for n in 0..200 {
        std::fs::write(
            format!("{bulk}/r{n:03}.request.yaml"),
            format!(
                "$kind: http-request\nname: r{n:03}\nurl: ''\nmethod: GET\norder: {}\n",
                200 - n
            ),
        )
        .unwrap();
    }

    let catalog = build_catalog(&clone.root).unwrap();

    let names: Vec<_> = catalog
        .nodes
        .iter()
        .filter(|n| n.parent_id.as_deref() == Some("postman/collections/Bulk"))
        .map(|n| n.name.as_str())
        .collect();
    let expected: Vec<String> = (0..200).rev().map(|n| format!("r{n:03}")).collect();
    assert_eq!(names, expected);
}
