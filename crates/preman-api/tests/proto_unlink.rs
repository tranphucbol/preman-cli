//! Links made before record 087 into the workspace's own checkout can be taken back: the specs
//! are declared relative again and the requests name the file from their own folder.

mod support;

use preman_api::lint::lint_workspace_in;
use preman_api::spec_check::check_specs_in;
use preman_api::specs::{describe_specs_in, link_checkout_in, unlink_specs_in};
use preman_workspace::path;
use support::{clone_ws, collection_path, read, usage};

const SHARED_PREFIX: &str = "/Users/Shared/postman-protos";
const RELATIVE_SPEC: &str = "../src/main/proto/echo/";
const RELATIVE_REQUEST: &str = "../../../src/main/proto/echo/echo.proto";

fn temp_dir() -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_string_lossy().into_owned();
    (dir, root)
}

fn resources_file(root: &str) -> String {
    path::join(&[root, ".postman", "resources.yaml"])
}

fn request_file(root: &str, name: &str) -> String {
    collection_path(root, &["payment", &format!("{name}.request.yaml")])
}

/// The fixture as a workspace converted by record 038 left it: both specs and the Echo and Ping
/// requests go through the link `ws`, which points at the workspace itself.
fn linked_workspace() -> (support::Clone, tempfile::TempDir, String) {
    let ws = clone_ws();
    let (dir, shared) = temp_dir();
    link_checkout_in("ws", &ws.root, false, &shared).unwrap();
    let linked_spec = format!("{SHARED_PREFIX}/ws/src/main/proto/echo/");
    let file = resources_file(&ws.root);
    std::fs::write(&file, read(&file).replace(RELATIVE_SPEC, &linked_spec)).unwrap();
    for name in ["Echo", "Ping"] {
        let file = request_file(&ws.root, name);
        let linked = format!("{SHARED_PREFIX}/ws/src/main/proto/echo/echo.proto");
        std::fs::write(&file, read(&file).replace(RELATIVE_REQUEST, &linked)).unwrap();
    }
    (ws, dir, shared)
}

fn fixture(name: &str) -> String {
    read(&request_file(support::FIXTURE_WS, name))
}

#[test]
fn given_a_spec_linked_into_the_workspace_when_described_then_it_offers_its_relative_declaration() {
    let (ws, _dir, shared) = linked_workspace();

    let view = describe_specs_in(&ws.root, &shared).unwrap();

    let relative: Vec<_> = view.specs.iter().map(|s| s.relative.as_deref()).collect();
    assert_eq!(
        relative,
        [
            Some("../src/main/proto/echo/echo.proto"),
            Some("../src/main/proto/echo/common.proto")
        ]
    );
}

#[test]
fn given_a_spec_declared_relative_when_described_then_it_offers_nothing_to_unlink() {
    let ws = clone_ws();
    let (_dir, shared) = temp_dir();

    let view = describe_specs_in(&ws.root, &shared).unwrap();

    assert!(view.specs.iter().all(|s| s.relative.is_none()));
}

#[test]
fn given_links_into_the_workspace_when_unlinked_then_specs_and_requests_read_as_the_fixture_does() {
    let (ws, _dir, shared) = linked_workspace();

    let report = unlink_specs_in(&ws.root, None, &shared).unwrap();

    assert_eq!(report.specs.len(), 2);
    assert_eq!(report.requests.len(), 2);
    assert_eq!(
        read(&resources_file(&ws.root)),
        read(&resources_file(support::FIXTURE_WS))
    );
    for name in ["Echo", "Ping"] {
        assert_eq!(read(&request_file(&ws.root, name)), fixture(name), "{name}");
    }
    assert!(
        report
            .view
            .specs
            .iter()
            .all(|s| report.view.in_workspace(s))
    );
    assert!(
        std::fs::symlink_metadata(path::join(&[&shared, "ws"])).is_ok(),
        "the link stays for other workspaces"
    );
    let failures: Vec<_> = check_specs_in(&ws.root, &shared)
        .unwrap()
        .specs
        .into_iter()
        .filter_map(|s| s.failure)
        .collect();
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn given_one_declaration_when_unlinked_then_only_it_and_the_requests_naming_it_change() {
    let (ws, _dir, shared) = linked_workspace();
    let common = format!("{SHARED_PREFIX}/ws/src/main/proto/echo/common.proto");

    let report = unlink_specs_in(&ws.root, Some(&common), &shared).unwrap();

    assert_eq!(report.specs.len(), 1);
    assert_eq!(report.specs[0].to, "../src/main/proto/echo/common.proto");
    assert!(report.requests.is_empty(), "{:?}", report.requests);
    let resources = read(&resources_file(&ws.root));
    assert!(resources.contains("    - ../src/main/proto/echo/common.proto\n"));
    assert!(resources.contains(&format!(
        "{SHARED_PREFIX}/ws/src/main/proto/echo/echo.proto"
    )));
}

#[test]
fn given_a_name_that_is_no_link_into_the_workspace_when_unlinked_then_the_error_lists_what_is() {
    let (ws, _dir, shared) = linked_workspace();
    let before = read(&resources_file(&ws.root));

    let error = usage(unlink_specs_in(&ws.root, Some("other"), &shared));

    assert_eq!(error.message, "\"other\" names no link into this workspace");
    assert_eq!(error.details[0], "unlink one of:");
    assert!(
        error.details.contains(&"  ws".to_owned()),
        "{:?}",
        error.details
    );
    assert_eq!(read(&resources_file(&ws.root)), before);
}

#[test]
fn given_nothing_linked_when_unlinked_then_nothing_is_written() {
    let ws = clone_ws();
    let (_dir, shared) = temp_dir();

    let report = unlink_specs_in(&ws.root, None, &shared).unwrap();

    assert!(report.specs.is_empty() && report.requests.is_empty());
    assert_eq!(
        read(&resources_file(&ws.root)),
        read(&resources_file(support::FIXTURE_WS))
    );
}

#[test]
fn given_links_into_the_workspace_when_linted_then_each_one_says_how_to_unlink() {
    let (ws, _dir, shared) = linked_workspace();

    let report = lint_workspace_in(&ws.root, &shared).unwrap();

    let workspace: Vec<_> = report
        .workspace
        .iter()
        .map(|f| (f.rule, &f.remedy))
        .collect();
    assert_eq!(workspace.len(), 2, "{workspace:?}");
    assert!(
        workspace
            .iter()
            .all(|(rule, remedy)| *rule == "spec-linked-in-workspace"
                && *remedy == "preman protos unlink ws")
    );
    let requests: Vec<_> = report
        .requests
        .iter()
        .flat_map(|r| &r.findings)
        .filter(|f| f.rule == "grpc-schema-linked-in-workspace")
        .collect();
    assert_eq!(requests.len(), 2, "{requests:?}");

    unlink_specs_in(&ws.root, None, &shared).unwrap();
    let after = lint_workspace_in(&ws.root, &shared).unwrap();
    assert!(after.workspace.is_empty(), "{:?}", after.workspace);
}
