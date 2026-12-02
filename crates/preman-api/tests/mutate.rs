mod support;

use preman_api::catalog::{NodeKind, Protocol, build_catalog};
use preman_api::mutate::{
    FieldEdit, RequestKind, create_collection, create_environment_file, create_folder,
    create_request_file, delete_node, duplicate_environment_file, duplicate_request_file,
    edit_definition_file, edit_request_file, move_node, rename_node, reorder_siblings,
    replace_file_text,
};
use preman_api::{Step, Value};
use preman_workspace::path::{basename, dirname};
use preman_workspace::paths::personal_environments_dir_for;
use serde_json::json;
use support::{clone_ws, collection_path, definition_path, read, usage};

const COMMENTED_REQUEST: &str = "$kind: http-request
# The name is what a selector resolves against.
name: Commented
url: http://127.0.0.1:1/thing # trailing note
method: POST
description: |-
  First paragraph, citing handler.go:120.

  Second paragraph, which must survive an unrelated edit.
headers:
  # why this header exists
  X-Trace: abc
order: 15
";

const SCRIPTED_REQUEST: &str = "$kind: http-request
name: Scripted
url: http://127.0.0.1:1/thing
method: GET
scripts:
  # the assertion this request exists to make
  - type: test
    language: javascript
    code: |-
      pm.test(\"ok\", function () {
        pm.response.to.have.status(200);
      });
order: 25
";

fn key(k: &str) -> Step {
    Step::Key(k.to_string())
}

fn set(path: Vec<Step>, value: serde_json::Value) -> FieldEdit {
    FieldEdit {
        path,
        value: Some(Value::from_json(&value)),
    }
}

fn payment(root: &str, segments: &[&str]) -> String {
    let mut all = vec!["payment"];
    all.extend_from_slice(segments);
    collection_path(root, &all)
}

fn commented(root: &str) -> String {
    let file = payment(root, &["Commented.request.yaml"]);
    std::fs::write(&file, COMMENTED_REQUEST).unwrap();
    file
}

fn yaml(file: &str) -> serde_json::Value {
    let text = read(file);
    preman_yaml::parse::parse(&text, preman_yaml::parse::Mode::Strict)
        .unwrap()
        .to_json(&|n| json!(n))
}

#[test]
fn given_request_with_comments_when_edit_request_file_then_comments_survive() {
    let clone = clone_ws();
    let file = commented(&clone.root);

    edit_request_file(&file, &[set(vec![key("method")], json!("PUT"))]).unwrap();

    let after = read(&file);
    assert_eq!(
        after,
        COMMENTED_REQUEST.replace("method: POST", "method: PUT")
    );
}

#[test]
fn given_request_with_block_description_when_edited_elsewhere_then_block_scalar_is_kept() {
    let clone = clone_ws();
    let file = commented(&clone.root);

    edit_request_file(
        &file,
        &[set(vec![key("headers"), key("X-Trace")], json!("def"))],
    )
    .unwrap();

    assert_eq!(
        read(&file),
        COMMENTED_REQUEST.replace("X-Trace: abc", "X-Trace: def")
    );
}

#[test]
fn given_grpc_request_when_edit_message_content_then_method_descriptor_unchanged() {
    let clone = clone_ws();
    let file = payment(&clone.root, &["Descriptor Only.request.yaml"]);
    let before = read(&file);
    let descriptor = before
        .lines()
        .find(|l| l.starts_with("methodDescriptor: "))
        .unwrap()
        .to_string();

    edit_request_file(
        &file,
        &[set(
            vec![key("message"), key("content")],
            json!("{\"text\":\"edited\"}"),
        )],
    )
    .unwrap();

    let after = read(&file);
    assert!(after.contains(&descriptor));
    assert!(after.contains("{\"text\":\"edited\"}"));
}

#[test]
fn given_new_key_when_edit_request_file_then_key_is_appended() {
    let clone = clone_ws();
    let file = commented(&clone.root);

    edit_request_file(
        &file,
        &[set(vec![key("headers"), key("X-Added")], json!("1"))],
    )
    .unwrap();

    assert!(read(&file).contains("X-Added:"));
    assert_eq!(
        yaml(&file)["headers"],
        json!({ "X-Trace": "abc", "X-Added": "1" })
    );
}

#[test]
fn given_list_created_by_earlier_edit_when_later_edit_descends_into_it_then_both_apply() {
    let clone = clone_ws();
    let file = commented(&clone.root);

    edit_request_file(
        &file,
        &[
            set(
                vec![key("queryParams")],
                json!([{ "key": "hehe", "value": "" }]),
            ),
            set(
                vec![key("queryParams"), Step::Index(0), key("value")],
                json!("hoho"),
            ),
        ],
    )
    .unwrap();

    let after = read(&file);
    assert!(after.contains("- key: hehe"), "{after}");
    assert!(after.contains("value: hoho"), "{after}");
}

#[test]
fn given_map_created_by_earlier_edit_when_later_edit_adds_sibling_then_both_apply() {
    let clone = clone_ws();
    let file = commented(&clone.root);

    edit_request_file(
        &file,
        &[
            set(vec![key("body")], json!({ "type": "json" })),
            set(vec![key("body"), key("content")], json!("{\"a\":1}")),
        ],
    )
    .unwrap();

    assert_eq!(
        yaml(&file)["body"],
        json!({ "type": "json", "content": "{\"a\":1}" })
    );
}

#[test]
fn given_absent_value_when_edit_request_file_then_key_is_deleted() {
    let clone = clone_ws();
    let file = commented(&clone.root);

    edit_request_file(
        &file,
        &[FieldEdit {
            path: vec![key("description")],
            value: None,
        }],
    )
    .unwrap();

    let after = read(&file);
    assert!(!after.contains("description:"));
    assert!(!after.contains("Second paragraph"));
    assert!(after.contains("name: Commented"));
}

#[test]
fn given_edit_that_breaks_schema_when_edit_request_file_then_original_file_unchanged() {
    let clone = clone_ws();
    let file = payment(&clone.root, &["Ping.request.yaml"]);
    let before = read(&file);

    let error = usage(edit_request_file(
        &file,
        &[FieldEdit {
            path: vec![key("methodPath")],
            value: None,
        }],
    ));

    assert_eq!(
        error.message,
        "the edit would make Ping.request.yaml unreadable"
    );
    assert_eq!(
        error.details.last().map(String::as_str),
        Some("the original file was left untouched")
    );
    assert_eq!(read(&file), before);
}

#[test]
fn given_empty_path_when_edit_request_file_then_usage_error() {
    let clone = clone_ws();
    let file = payment(&clone.root, &["Ping.request.yaml"]);

    let error = usage(edit_request_file(&file, &[set(vec![], json!(1))]));

    assert_eq!(error.message, "an edit must name a field");
    assert_eq!(error.details, ["the empty path addresses the document"]);
}

#[test]
fn given_a_group_with_a_definition_when_edit_definition_file_then_the_auth_block_lands() {
    let clone = clone_ws();
    let file = definition_path(&clone.root, &["payment"]);

    edit_definition_file(
        &file,
        &[set(
            vec![key("auth")],
            json!({ "type": "bearer", "credentials": { "token": "t" } }),
        )],
    )
    .unwrap();

    assert_eq!(
        yaml(&file)["auth"],
        json!({ "type": "bearer", "credentials": { "token": "t" } })
    );
    assert_eq!(yaml(&file)["name"], json!("payment"));
}

#[test]
fn given_a_group_with_no_definition_when_edit_definition_file_then_the_file_is_created() {
    let clone = clone_ws();
    let file = definition_path(&clone.root, &["payment"]);
    std::fs::remove_file(&file).unwrap();

    edit_definition_file(
        &file,
        &[set(vec![key("auth"), key("type")], json!("noauth"))],
    )
    .unwrap();

    assert_eq!(
        yaml(&file),
        json!({ "$kind": "collection", "auth": { "type": "noauth" } })
    );
}

#[test]
fn given_a_group_with_no_definition_when_the_edit_would_be_unreadable_then_usage_error_and_no_file()
{
    let clone = clone_ws();
    let file = definition_path(&clone.root, &["payment"]);
    std::fs::remove_file(&file).unwrap();

    usage(edit_definition_file(
        &file,
        &[set(vec![key("order")], json!("first"))],
    ));

    assert!(!std::path::Path::new(&file).exists());
}

#[test]
fn given_invalid_yaml_when_replace_file_text_then_refused_and_file_unchanged() {
    let clone = clone_ws();
    let file = payment(&clone.root, &["Ping.request.yaml"]);
    let before = read(&file);

    let error = usage(replace_file_text(&file, "name: [unclosed\n"));

    assert_eq!(
        error.message,
        "the text is not valid YAML for Ping.request.yaml"
    );
    assert_eq!(read(&file), before);
}

#[test]
fn given_valid_text_when_replace_file_text_then_bytes_land_as_given() {
    let clone = clone_ws();
    let file = payment(&clone.root, &["Ping.request.yaml"]);
    let text = read(&file).replace("name: Ping", "# hand edit\nname: Ping");

    replace_file_text(&file, &text).unwrap();

    assert_eq!(read(&file), text);
}

#[test]
fn given_a_file_the_engine_does_not_read_when_replace_file_text_then_refused() {
    let clone = clone_ws();
    let file = format!("{}/config/application-local.yml", clone.root);

    let error = usage(replace_file_text(&file, "a: 1\n"));

    assert_eq!(
        error.message,
        "application-local.yml is not a request, environment or definition file"
    );
    assert_eq!(
        error.details,
        ["only files the engine reads can be written"]
    );
}

#[test]
fn given_existing_name_when_create_request_file_then_name_is_suffixed() {
    let clone = clone_ws();

    let created =
        create_request_file(&payment(&clone.root, &[]), "Ping", RequestKind::Http, None).unwrap();

    assert_eq!(basename(&created), "Ping (2).request.yaml");
    assert!(read(&created).contains("name: Ping\n"));
}

#[test]
fn given_no_order_when_create_request_file_then_it_sorts_after_every_ordered_sibling() {
    let clone = clone_ws();

    let created =
        create_request_file(&payment(&clone.root, &[]), "Zeta", RequestKind::Grpc, None).unwrap();
    let catalog = build_catalog(&clone.root).unwrap();

    let names: Vec<&str> = catalog.nodes.iter().map(|n| n.name.as_str()).collect();
    let zeta = names.iter().position(|n| *n == "Zeta").unwrap();
    assert!(zeta > names.iter().position(|n| *n == "Descriptor Only").unwrap());
    let node = catalog.nodes.iter().find(|n| n.file == created).unwrap();
    assert_eq!(node.protocol, Some(Protocol::Grpc));
    assert_eq!(node.order, 1040.0);
}

#[test]
fn given_unsafe_name_when_create_request_file_then_usage_error() {
    let clone = clone_ws();

    let error = usage(create_request_file(
        &payment(&clone.root, &[]),
        "  ///  ",
        RequestKind::Http,
        None,
    ));

    assert!(
        error.message.contains("cannot be used as a file name"),
        "{}",
        error.message
    );
}

#[test]
fn given_missing_parent_when_create_request_file_then_usage_error() {
    let clone = clone_ws();
    let parent = payment(&clone.root, &["nope"]);

    let error = usage(create_request_file(&parent, "X", RequestKind::Http, None));

    assert_eq!(error.message, format!("{parent} does not exist"));
    assert_eq!(error.details, ["create the folder or collection first"]);
}

#[test]
fn given_request_with_comments_and_scripts_when_duplicated_then_both_survive_byte_for_byte() {
    let clone = clone_ws();
    let file = payment(&clone.root, &["Scripted.request.yaml"]);
    std::fs::write(&file, SCRIPTED_REQUEST).unwrap();

    let copy = duplicate_request_file(&file, None).unwrap();

    let after = read(&copy);
    assert!(after.contains("# the assertion this request exists to make"));
    assert!(after.contains("pm.test(\"ok\", function () {"));
    assert!(after.contains("    pm.response.to.have.status(200);"));
    assert_eq!(read(&file), SCRIPTED_REQUEST);
}

#[test]
fn given_existing_copy_when_duplicated_again_then_name_and_filename_both_say_copy_2() {
    let clone = clone_ws();
    let target = payment(&clone.root, &["Ping.request.yaml"]);

    let first = duplicate_request_file(&target, None).unwrap();
    let second = duplicate_request_file(&target, None).unwrap();

    assert_eq!(basename(&first), "Ping copy.request.yaml");
    assert!(read(&first).contains("name: Ping copy\n"));
    assert_eq!(basename(&second), "Ping copy 2.request.yaml");
    assert!(read(&second).contains("name: Ping copy 2\n"));
}

#[test]
fn given_group_when_duplicated_then_usage_error_says_folders_are_not_supported() {
    let clone = clone_ws();

    let error = usage(duplicate_request_file(
        &payment(&clone.root, &["nested"]),
        None,
    ));

    assert_eq!(error.message, "nested is not a request");
    assert!(
        error
            .details
            .join(" ")
            .contains("duplicating a collection or folder is not supported")
    );
}

#[test]
fn given_no_order_when_duplicated_then_it_sorts_last_and_explicit_order_is_carried() {
    let clone = clone_ws();
    let target = payment(&clone.root, &["Ping.request.yaml"]);

    let created = duplicate_request_file(&target, None).unwrap();
    let ordered = duplicate_request_file(&target, Some(42.0)).unwrap();
    let catalog = build_catalog(&clone.root).unwrap();

    assert_eq!(
        catalog
            .nodes
            .iter()
            .find(|n| n.file == created)
            .unwrap()
            .order,
        1040.0
    );
    assert!(read(&ordered).contains("order: 42\n"));
}

#[test]
fn given_collection_when_create_folder_and_collection_then_catalog_places_them() {
    let clone = clone_ws();

    let dir = create_folder(&payment(&clone.root, &[]), "Fresh Folder", None).unwrap();
    create_request_file(&dir, "Inner", RequestKind::Http, None).unwrap();
    let billing = create_collection(&clone.root, "billing", None).unwrap();
    create_request_file(&billing, "Charge", RequestKind::Http, None).unwrap();
    let catalog = build_catalog(&clone.root).unwrap();

    let folder = catalog
        .nodes
        .iter()
        .find(|n| n.name == "Fresh Folder")
        .unwrap();
    assert_eq!((folder.kind, folder.depth), (NodeKind::Folder, 1));
    let inner = catalog.nodes.iter().find(|n| n.name == "Inner").unwrap();
    assert_eq!(
        (inner.depth, inner.parent_id.as_ref()),
        (2, Some(&folder.id))
    );
    let collection = catalog.nodes.iter().find(|n| n.name == "billing").unwrap();
    assert_eq!(
        (
            collection.kind,
            collection.depth,
            collection.parent_id.as_ref()
        ),
        (NodeKind::Collection, 0, None)
    );
}

#[test]
fn given_workspace_when_create_environment_file_then_catalog_lists_it() {
    let clone = clone_ws();

    let file = create_environment_file(&clone.root, "STAGING", false).unwrap();
    let catalog = build_catalog(&clone.root).unwrap();

    assert_eq!(basename(&file), "STAGING.environment.yaml");
    let mut names: Vec<&str> = catalog
        .environments
        .iter()
        .map(|e| e.name.as_str())
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["LOCAL", "STAGING"]);
    assert!(
        catalog
            .environments
            .iter()
            .find(|e| e.name == "STAGING")
            .unwrap()
            .keys
            .is_empty()
    );
}

#[test]
fn given_name_already_taken_when_create_environment_file_then_refused_case_blind() {
    let clone = clone_ws();

    let taken = usage(create_environment_file(&clone.root, "LOCAL", false));
    usage(create_environment_file(&clone.root, "local", false));
    usage(create_environment_file(&clone.root, "LOCAL", true));

    assert_eq!(
        taken.message,
        "an environment named \"LOCAL\" already exists"
    );
    assert_eq!(taken.details, ["pick a name no other environment uses"]);
    assert_eq!(build_catalog(&clone.root).unwrap().environments.len(), 1);
}

#[test]
fn given_personal_when_create_environment_file_then_it_lives_outside_the_checkout() {
    let clone = clone_ws();

    let file = create_environment_file(&clone.root, "MINE", true).unwrap();
    let catalog = build_catalog(&clone.root).unwrap();

    assert_eq!(dirname(&file), personal_environments_dir_for(&clone.root));
    assert!(!file.starts_with(&clone.root));
    let mine = catalog
        .environments
        .iter()
        .find(|e| e.name == "MINE")
        .unwrap();
    assert!(mine.personal);
    assert!(mine.id.starts_with("~personal/"));
    usage(create_environment_file(&clone.root, "mine", false));
}

#[test]
fn given_shared_environment_when_duplicated_as_personal_then_values_and_comments_carry_over() {
    let clone = clone_ws();
    let source = format!("{}/postman/environments/LOCAL.environment.yaml", clone.root);
    std::fs::write(&source, format!("# kept\n{}", read(&source))).unwrap();

    let file = duplicate_environment_file(&clone.root, &source, "MY LOCAL", true).unwrap();

    assert_eq!(dirname(&file), personal_environments_dir_for(&clone.root));
    assert!(read(&file).starts_with("# kept\n"));
    assert_eq!(yaml(&file)["name"], json!("MY LOCAL"));
    assert_eq!(yaml(&file)["values"], yaml(&source)["values"]);
    assert_eq!(yaml(&source)["name"], json!("LOCAL"));
}

#[test]
fn given_taken_name_when_duplicate_environment_file_then_refused_and_nothing_written() {
    let clone = clone_ws();
    let source = format!("{}/postman/environments/LOCAL.environment.yaml", clone.root);

    usage(duplicate_environment_file(
        &clone.root,
        &source,
        "local",
        true,
    ));

    assert!(!std::path::Path::new(&personal_environments_dir_for(&clone.root)).exists());
}

#[test]
fn given_environment_when_renamed_and_deleted_then_the_catalog_follows() {
    let clone = clone_ws();
    let file = format!("{}/postman/environments/LOCAL.environment.yaml", clone.root);

    let renamed = rename_node(&file, "DEV").unwrap();

    assert_eq!(basename(&renamed), "DEV.environment.yaml");
    assert!(read(&renamed).contains("# Local development environment."));
    assert_eq!(
        build_catalog(&clone.root).unwrap().environments[0].name,
        "DEV"
    );
    delete_node(&renamed).unwrap();
    assert!(build_catalog(&clone.root).unwrap().environments.is_empty());
}

#[test]
fn given_request_with_comments_when_rename_node_then_file_name_and_comments_agree() {
    let clone = clone_ws();
    let file = commented(&clone.root);

    let renamed = rename_node(&file, "Renamed").unwrap();

    assert_eq!(basename(&renamed), "Renamed.request.yaml");
    assert_eq!(
        read(&renamed),
        COMMENTED_REQUEST.replace("name: Commented", "name: Renamed")
    );
    assert!(!std::path::Path::new(&file).exists());
}

#[test]
fn given_folder_when_rename_node_then_directory_and_definition_agree() {
    let clone = clone_ws();

    let renamed = rename_node(&payment(&clone.root, &["nested"]), "deeper").unwrap();
    let catalog = build_catalog(&clone.root).unwrap();

    assert_eq!(basename(&renamed), "deeper");
    assert!(read(&definition_path(&clone.root, &["payment", "deeper"])).contains("name: deeper"));
    assert_eq!(
        catalog
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Folder)
            .unwrap()
            .name,
        "deeper"
    );
}

#[test]
fn given_same_name_when_rename_node_then_path_is_unchanged() {
    let clone = clone_ws();
    let target = payment(&clone.root, &["Ping.request.yaml"]);

    assert_eq!(rename_node(&target, "Ping").unwrap(), target);
}

#[test]
fn given_missing_target_when_rename_node_then_usage_error() {
    let clone = clone_ws();
    let target = payment(&clone.root, &["Gone.request.yaml"]);

    let error = usage(rename_node(&target, "X"));

    assert_eq!(error.message, format!("{target} does not exist"));
    assert_eq!(error.details, ["it may have been deleted outside the app"]);
}

#[test]
fn given_request_when_move_node_then_it_lands_in_the_target_folder() {
    let clone = clone_ws();

    let moved = move_node(
        &payment(&clone.root, &["Ping.request.yaml"]),
        &payment(&clone.root, &["nested"]),
        None,
    )
    .unwrap();
    let catalog = build_catalog(&clone.root).unwrap();

    assert_eq!(
        moved,
        payment(&clone.root, &["nested", "Ping.request.yaml"])
    );
    let folder = catalog
        .nodes
        .iter()
        .find(|n| n.kind == NodeKind::Folder)
        .unwrap();
    let ping = catalog.nodes.iter().find(|n| n.name == "Ping").unwrap();
    assert_eq!((ping.depth, ping.parent_id.as_ref()), (2, Some(&folder.id)));
}

#[test]
fn given_move_into_own_descendant_or_itself_when_move_node_then_usage_error() {
    let clone = clone_ws();
    let nested = payment(&clone.root, &["nested"]);

    let descendant = usage(move_node(&payment(&clone.root, &[]), &nested, None));
    let itself = usage(move_node(&nested, &nested, None));

    assert_eq!(descendant.message, "cannot move payment into itself");
    assert_eq!(
        descendant.details,
        [format!("{nested} is inside the moved directory")]
    );
    assert_eq!(itself.details, [format!("{nested} is the same directory")]);
    assert!(std::path::Path::new(&nested).exists());
}

#[test]
fn given_colliding_name_when_move_node_then_file_is_suffixed() {
    let clone = clone_ws();
    let nested = payment(&clone.root, &["nested"]);
    create_request_file(&nested, "Ping", RequestKind::Http, None).unwrap();

    let moved = move_node(&payment(&clone.root, &["Ping.request.yaml"]), &nested, None).unwrap();

    assert_eq!(basename(&moved), "Ping (2).request.yaml");
}

#[test]
fn given_folder_when_move_node_then_subtree_follows() {
    let clone = clone_ws();
    let other = create_folder(&payment(&clone.root, &[]), "outer", None).unwrap();

    let moved = move_node(&payment(&clone.root, &["nested"]), &other, None).unwrap();
    let catalog = build_catalog(&clone.root).unwrap();

    assert!(std::path::Path::new(&format!("{moved}/Deep Echo.request.yaml")).exists());
    assert_eq!(
        catalog
            .nodes
            .iter()
            .find(|n| n.name == "Deep Echo")
            .unwrap()
            .depth,
        3
    );
}

#[test]
fn given_folder_when_delete_node_then_subtree_is_removed_and_missing_is_refused() {
    let clone = clone_ws();
    let nested = payment(&clone.root, &["nested"]);

    delete_node(&nested).unwrap();
    let catalog = build_catalog(&clone.root).unwrap();
    let error = usage(delete_node(&nested));

    assert!(!catalog.nodes.iter().any(|n| n.name == "Deep Echo"));
    assert_eq!(error.message, format!("{nested} does not exist"));
    assert_eq!(error.details, ["it may have been deleted already"]);
}

#[test]
fn given_new_orders_when_reorder_siblings_then_catalog_order_follows() {
    let clone = clone_ws();

    reorder_siblings(&[
        (payment(&clone.root, &["Echo.request.yaml"]), 1.0),
        (payment(&clone.root, &["Ping.request.yaml"]), 2.0),
    ])
    .unwrap();
    let catalog = build_catalog(&clone.root).unwrap();

    let names: Vec<&str> = catalog
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Request)
        .map(|n| n.name.as_str())
        .collect();
    assert_eq!(names[..2], ["Echo", "Ping"]);
}

#[test]
fn given_folder_when_reorder_siblings_then_definition_order_is_written() {
    let clone = clone_ws();

    reorder_siblings(&[(payment(&clone.root, &["nested"]), 1.0)]).unwrap();
    let catalog = build_catalog(&clone.root).unwrap();

    assert!(read(&definition_path(&clone.root, &["payment", "nested"])).contains("order: 1"));
    assert_eq!(catalog.nodes[1].name, "nested");
}

#[test]
fn given_request_with_comments_when_reorder_siblings_then_comments_survive() {
    let clone = clone_ws();
    let file = commented(&clone.root);

    reorder_siblings(&[(file.clone(), 99.0)]).unwrap();

    assert_eq!(
        read(&file),
        COMMENTED_REQUEST.replace("order: 15", "order: 99")
    );
}

#[test]
fn given_missing_request_when_reorder_siblings_then_usage_error() {
    let clone = clone_ws();
    let target = payment(&clone.root, &["Gone.request.yaml"]);

    let error = usage(reorder_siblings(&[(target.clone(), 1.0)]));

    assert_eq!(error.message, format!("{target} does not exist"));
    assert_eq!(error.details, ["reorder was abandoned part-way"]);
}

const PING_LOCATION: &str = "location: ../../../src/main/proto/echo/echo.proto\n";
const PING_ORDER: &str = "order: 10\n";

#[test]
fn given_request_with_relative_schema_location_when_moved_a_folder_deeper_then_only_location_and_order_change()
 {
    let clone = clone_ws();
    let source = payment(&clone.root, &["Ping.request.yaml"]);
    let before = read(&source);

    let moved = move_node(&source, &payment(&clone.root, &["nested"]), Some(5.0)).unwrap();

    let expected = before
        .replace(
            PING_LOCATION,
            "location: ../../../../src/main/proto/echo/echo.proto\n",
        )
        .replace(PING_ORDER, "order: 5\n");
    assert_eq!(read(&moved), expected);
}

#[test]
fn given_moved_request_when_moved_back_then_location_reads_as_it_did() {
    let clone = clone_ws();
    let source = payment(&clone.root, &["Ping.request.yaml"]);
    let before = read(&source);

    let moved = move_node(&source, &payment(&clone.root, &["nested"]), Some(10.0)).unwrap();
    let back = move_node(&moved, &payment(&clone.root, &[]), Some(10.0)).unwrap();

    assert_eq!(read(&back), before);
}

#[test]
fn given_group_when_moved_then_relative_locations_under_it_follow() {
    let clone = clone_ws();
    let deeper = create_folder(&payment(&clone.root, &[]), "Deeper", None).unwrap();

    let moved = move_node(&payment(&clone.root, &["nested"]), &deeper, None).unwrap();

    let deep_echo = read(&format!("{moved}/Deep Echo.request.yaml"));
    assert!(deep_echo.contains("location: ../../../../../src/main/proto/echo/echo.proto\n"));
}

#[test]
fn given_absolute_or_templated_location_when_moved_then_it_is_left_alone() {
    let clone = clone_ws();
    let source = payment(&clone.root, &["Ping.request.yaml"]);
    let absolute = read(&source).replace(PING_LOCATION, "location: /protos/echo.proto\n");
    std::fs::write(&source, &absolute).unwrap();
    let echo = payment(&clone.root, &["Echo.request.yaml"]);
    let templated = read(&echo).replace(PING_LOCATION, "location: \"{{proto_root}}/echo.proto\"\n");
    std::fs::write(&echo, &templated).unwrap();
    let nested = payment(&clone.root, &["nested"]);

    let ping = move_node(&source, &nested, Some(10.0)).unwrap();
    let echo = move_node(&echo, &nested, None).unwrap();

    assert_eq!(read(&ping), absolute);
    assert!(read(&echo).contains("location: \"{{proto_root}}/echo.proto\"\n"));
}

#[test]
fn given_proto_inside_the_moved_group_when_moved_then_its_location_still_holds() {
    let clone = clone_ws();
    let nested = payment(&clone.root, &["nested"]);
    let deep = format!("{nested}/Deep Echo.request.yaml");
    let local = read(&deep).replace(
        "location: ../../../../src/main/proto/echo/echo.proto\n",
        "location: ./protos/echo.proto\n",
    );
    std::fs::write(&deep, &local).unwrap();
    let deeper = create_folder(&payment(&clone.root, &[]), "Deeper", None).unwrap();

    let moved = move_node(&nested, &deeper, None).unwrap();

    assert!(
        read(&format!("{moved}/Deep Echo.request.yaml"))
            .contains("location: ./protos/echo.proto\n")
    );
}

#[test]
fn given_request_with_relative_location_when_duplicated_then_the_copy_names_the_same_proto() {
    let clone = clone_ws();

    let copy = duplicate_request_file(&payment(&clone.root, &["Ping.request.yaml"]), None).unwrap();

    assert!(read(&copy).contains(PING_LOCATION));
}
