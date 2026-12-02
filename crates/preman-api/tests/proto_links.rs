//! Links are opt-in: a proto in the workspace's own checkout is declared relative to it, a link
//! is derived from the folder a file's imports resolve from, and linking reports what compiles
//! (record 087).

mod support;

use preman_api::import::{PlanImportArgs, apply_import_plan, plan_import_in};
use preman_api::spec_check::check_specs_in;
use preman_api::specs::{
    PlanOptions, SpecPlan, apply_spec_plan, describe_specs_in, link_checkout_in,
    plan_spec_conversion_in, plan_specs_in,
};
use preman_workspace::path;
use support::{clone_ws, collection_path, read};

const SHARED_PREFIX: &str = "/Users/Shared/postman-protos";
const STREAMING_PROTO: &str = "syntax = \"proto3\";\npackage test.echo;\nimport \"echo/common.proto\";\n\
     message Tick { ReturnCode code = 1; }\n\
     service StreamingService { rpc Echo(Tick) returns (Tick); }\n";
const COMMON_PROTO: &str = "syntax = \"proto3\";\npackage acme;\nmessage Id { string id = 1; }\n";
const API_PROTO: &str = "syntax = \"proto3\";\npackage acme.api;\nimport \"acme/common.proto\";\n\
     service Api { rpc Get(acme.Id) returns (acme.Id); }\n";
const ORPHAN_PROTO: &str =
    "syntax = \"proto3\";\npackage orphan;\nimport \"missing/gone.proto\";\nmessage A {}\n";
const PASTE: &str = "grpcurl -plaintext -proto src/main/proto/echo/echo.proto \
                     -d '{}' localhost:47101 test.echo.EchoService/Echo";

fn temp_dir() -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_string_lossy().into_owned();
    (dir, root)
}

fn write(file: &str, text: &str) {
    std::fs::create_dir_all(path::dirname(file)).unwrap();
    std::fs::write(file, text).unwrap();
}

fn resources(root: &str) -> String {
    read(&path::join(&[root, ".postman", "resources.yaml"]))
}

fn only_failures(root: &str, shared: &str) -> Vec<String> {
    check_specs_in(root, shared)
        .unwrap()
        .specs
        .into_iter()
        .filter_map(|spec| {
            spec.failure
                .map(|f| format!("{}: {}", spec.declared, f.message))
        })
        .collect()
}

fn links(plan: &SpecPlan) -> Vec<(String, String)> {
    plan.links
        .iter()
        .map(|link| (link.name.clone(), link.target.clone()))
        .collect()
}

#[test]
fn given_a_proto_in_the_workspace_when_planned_then_it_is_declared_relative_with_no_link() {
    let ws = clone_ws();
    let (_shared, shared) = temp_dir();
    let streaming = path::join(&[&ws.root, "src/main/proto/echo/streaming.proto"]);
    write(&streaming, STREAMING_PROTO);

    let plan = plan_specs_in(&ws.root, &[streaming], &PlanOptions::default(), &shared).unwrap();

    assert!(plan.links.is_empty(), "{:?}", plan.links);
    let entry = &plan.entries[0];
    assert!(entry.in_workspace);
    assert_eq!(entry.link, None);
    assert_eq!(entry.declared, "../src/main/proto/echo/streaming.proto");
    assert_eq!(entry.load_error, None);

    apply_spec_plan(&ws.root, &plan).unwrap();
    assert!(resources(&ws.root).contains("    - ../src/main/proto/echo/streaming.proto\n"));
    assert!(
        std::fs::read_dir(&shared).unwrap().next().is_none(),
        "no link is made"
    );
    assert_eq!(only_failures(&ws.root, &shared), Vec::<String>::new());
}

#[test]
fn given_a_workspace_proto_already_declared_relative_when_planned_then_it_is_a_duplicate() {
    let ws = clone_ws();
    let (_shared, shared) = temp_dir();
    let echo = path::join(&[&ws.root, "src/main/proto/echo/echo.proto"]);

    let plan = plan_specs_in(&ws.root, &[echo], &PlanOptions::default(), &shared).unwrap();

    assert!(plan.entries[0].duplicate);
    assert!(plan.entries[0].in_workspace);
}

#[test]
fn given_links_asked_for_when_a_workspace_proto_is_planned_then_the_link_is_the_workspace_and_compiles()
 {
    let ws = clone_ws();
    let (_shared, shared) = temp_dir();
    let streaming = path::join(&[&ws.root, "src/main/proto/echo/streaming.proto"]);
    write(&streaming, STREAMING_PROTO);
    let options = PlanOptions {
        links: true,
        ..PlanOptions::default()
    };

    let plan = plan_specs_in(&ws.root, &[streaming], &options, &shared).unwrap();

    assert_eq!(links(&plan), [("ws".to_owned(), ws.root.clone())]);
    let entry = &plan.entries[0];
    assert!(!entry.in_workspace);
    assert_eq!(
        entry.declared,
        format!("{SHARED_PREFIX}/ws/src/main/proto/echo/streaming.proto")
    );
    assert_eq!(entry.load_error, None);
}

#[test]
fn given_conversion_with_links_when_applied_then_root_relative_imports_still_compile() {
    let ws = clone_ws();
    let (_shared, shared) = temp_dir();
    let options = PlanOptions {
        links: true,
        ..PlanOptions::default()
    };

    let plan = plan_spec_conversion_in(&ws.root, &options, &shared).unwrap();
    assert_eq!(links(&plan), [("ws".to_owned(), ws.root.clone())]);
    apply_spec_plan(&ws.root, &plan).unwrap();

    let view = describe_specs_in(&ws.root, &shared).unwrap();
    assert!(
        view.specs
            .iter()
            .all(|spec| spec.link.as_deref() == Some("ws"))
    );
    assert_eq!(only_failures(&ws.root, &shared), Vec::<String>::new());
}

#[test]
fn given_conversion_without_links_when_planned_then_only_specs_outside_the_workspace_are_offered() {
    let ws = clone_ws();
    let (outside, out) = temp_dir();
    let (_shared, shared) = temp_dir();
    let api = path::join(&[&out, "api/proto/acme/api.proto"]);
    write(
        &path::join(&[&out, "api/proto/acme/common.proto"]),
        COMMON_PROTO,
    );
    write(&api, API_PROTO);
    let declared = path::relative(&path::join(&[&ws.root, ".postman"]), &api);
    let mut text = resources(&ws.root);
    text.push_str(&format!("    - {declared}\n"));
    std::fs::write(path::join(&[&ws.root, ".postman", "resources.yaml"]), text).unwrap();

    let plan = plan_spec_conversion_in(&ws.root, &PlanOptions::default(), &shared).unwrap();

    let sources: Vec<&str> = plan.entries.iter().map(|e| e.source.as_str()).collect();
    assert_eq!(sources, [api.as_str()]);
    assert_eq!(plan.entries[0].replaces.as_deref(), Some(declared.as_str()));
    drop(outside);
}

#[test]
fn given_a_proto_outside_any_checkout_when_planned_then_the_link_is_the_folder_its_imports_resolve_from()
 {
    let ws = clone_ws();
    let (_out_dir, out) = temp_dir();
    let (_shared, shared) = temp_dir();
    let api = path::join(&[&out, "api/proto/acme/api.proto"]);
    write(
        &path::join(&[&out, "api/proto/acme/common.proto"]),
        COMMON_PROTO,
    );
    write(&api, API_PROTO);

    let plan = plan_specs_in(&ws.root, &[api], &PlanOptions::default(), &shared).unwrap();

    let root = path::join(&[&out, "api/proto"]);
    assert_eq!(links(&plan), [("proto".to_owned(), root)]);
    assert_eq!(
        plan.entries[0].declared,
        format!("{SHARED_PREFIX}/proto/acme/api.proto")
    );
    assert_eq!(plan.entries[0].load_error, None);

    apply_spec_plan(&ws.root, &plan).unwrap();
    assert_eq!(only_failures(&ws.root, &shared), Vec::<String>::new());
}

#[test]
fn given_a_proto_whose_import_no_folder_holds_when_planned_then_it_is_refused_with_the_reason() {
    let ws = clone_ws();
    let (_out_dir, out) = temp_dir();
    let (_shared, shared) = temp_dir();
    let orphan = path::join(&[&out, "loose/orphan.proto"]);
    write(&orphan, ORPHAN_PROTO);
    let before = resources(&ws.root);

    let plan = plan_specs_in(&ws.root, &[orphan], &PlanOptions::default(), &shared).unwrap();

    assert!(plan.links.is_empty());
    let entry = &plan.entries[0];
    assert_eq!(entry.link, None);
    assert!(!entry.in_workspace);
    let reason = entry.load_error.as_deref().unwrap();
    assert!(reason.contains("missing/gone.proto"), "{reason}");
    apply_spec_plan(&ws.root, &plan).unwrap();
    assert_eq!(resources(&ws.root), before);
}

#[test]
fn given_a_link_at_the_proto_folder_when_checked_then_the_root_relative_import_fails_where_it_breaks()
 {
    let ws = clone_ws();
    let (_shared, shared) = temp_dir();
    let file = path::join(&[&ws.root, ".postman", "resources.yaml"]);
    let text = read(&file).replace("../src/main/proto/echo/", &format!("{SHARED_PREFIX}/echo/"));
    std::fs::write(&file, text).unwrap();
    let folder = path::join(&[&ws.root, "src/main/proto/echo"]);

    link_checkout_in("echo", &folder, false, &shared).unwrap();
    let failures = only_failures(&ws.root, &shared);

    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(failures[0].contains("echo/common.proto"), "{failures:?}");
}

#[test]
fn given_a_grpcurl_proto_in_the_workspace_when_applied_then_the_request_names_it_from_its_own_folder()
 {
    let ws = clone_ws();
    let (_shared, shared) = temp_dir();
    let payment = collection_path(&ws.root, &["payment"]);
    let args = PlanImportArgs {
        root: ws.root.clone(),
        text: PASTE.to_owned(),
        format: None,
        parent_dir: None,
    };

    let plan = plan_import_in(&args, &shared).unwrap();
    assert_eq!(
        plan.request["schema"]["location"],
        "src/main/proto/echo/echo.proto"
    );
    let written = apply_import_plan(&ws.root, &payment, &plan, Some("Relative Echo")).unwrap();

    assert!(
        read(&written).contains("  location: ../../../src/main/proto/echo/echo.proto\n"),
        "{}",
        read(&written)
    );
}

/// The picker's offer for a workspace that declares nothing (#38): the found protos are planned
/// together, and the review's compile must see the roots the plan sets up, links not yet on disk.
#[test]
fn given_a_workspace_declaring_nothing_when_its_found_protos_are_planned_then_the_preview_compiles_them()
 {
    let ws = clone_ws();
    let (_shared, shared) = temp_dir();
    let file = path::join(&[&ws.root, ".postman", "resources.yaml"]);
    let text = read(&file);
    let bare = text.split("localResources:").next().unwrap().to_owned();
    std::fs::write(&file, &bare).unwrap();
    let found: Vec<String> = ["echo.proto", "common.proto"]
        .iter()
        .map(|name| path::join(&[&ws.root, "src/main/proto/echo", name]))
        .collect();

    for links in [false, true] {
        let options = PlanOptions {
            links,
            ..PlanOptions::default()
        };
        let plan = plan_specs_in(&ws.root, &found, &options, &shared).unwrap();
        let errors: Vec<_> = plan.entries.iter().map(|e| e.load_error.clone()).collect();
        assert_eq!(errors, [None, None], "links {links}: {plan:?}");
        assert!(
            std::fs::read_dir(&shared).unwrap().next().is_none(),
            "the preview makes no link"
        );

        apply_spec_plan(&ws.root, &plan).unwrap();
        assert_eq!(only_failures(&ws.root, &shared), Vec::<String>::new());
        std::fs::write(&file, &bare).unwrap();
        for entry in std::fs::read_dir(&shared).unwrap() {
            std::fs::remove_file(entry.unwrap().path()).unwrap();
        }
    }
}

#[test]
fn given_two_checkouts_planned_together_when_one_imports_the_other_then_the_preview_uses_both_planned_roots()
 {
    let ws = clone_ws();
    let (_out_dir, out) = temp_dir();
    let (_shared, shared) = temp_dir();
    let api_repo = path::join(&[&out, "api"]);
    let lib_repo = path::join(&[&out, "lib"]);
    std::fs::create_dir_all(path::join(&[&api_repo, ".git"])).unwrap();
    std::fs::create_dir_all(path::join(&[&lib_repo, ".git"])).unwrap();
    let api = path::join(&[&api_repo, "proto/acme/api.proto"]);
    let common = path::join(&[&lib_repo, "acme/common.proto"]);
    write(&api, API_PROTO);
    write(&common, COMMON_PROTO);

    let alone = plan_specs_in(
        &ws.root,
        std::slice::from_ref(&api),
        &PlanOptions::default(),
        &shared,
    )
    .unwrap();
    assert!(alone.entries[0].load_error.is_some(), "{alone:?}");

    let plan = plan_specs_in(&ws.root, &[api, common], &PlanOptions::default(), &shared).unwrap();

    assert_eq!(
        links(&plan),
        [("api".to_owned(), api_repo), ("lib".to_owned(), lib_repo)]
    );
    let errors: Vec<_> = plan.entries.iter().map(|e| e.load_error.clone()).collect();
    assert_eq!(errors, [None, None], "{plan:?}");
    apply_spec_plan(&ws.root, &plan).unwrap();
    assert_eq!(only_failures(&ws.root, &shared), Vec::<String>::new());
}

#[test]
fn given_a_view_when_asking_where_a_spec_lives_then_only_unlinked_specs_in_the_checkout_are_in_the_workspace()
 {
    let ws = clone_ws();
    let (_shared, shared) = temp_dir();

    let view = describe_specs_in(&ws.root, &shared).unwrap();

    assert_eq!(view.checkout(), ws.root);
    assert!(view.specs.iter().all(|spec| view.in_workspace(spec)));
}
