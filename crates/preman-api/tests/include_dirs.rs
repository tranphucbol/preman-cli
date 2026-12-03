//! The include dirs a workspace declares in `.postman/preman.yaml` (record 090): written by the
//! protos pane, read by every compile, reported by `preman protos --check` and lint.

mod support;

use preman_api::include_dirs::{add_include_dir_in, remove_include_dir_in};
use preman_api::lint::lint_workspace_in;
use preman_api::spec_check::check_specs_in;
use preman_api::specs::{describe_specs_in, plan_specs_in};
use preman_workspace::path;
use support::{clone_ws, read};

const RULE: &str = "include-dir-absent";
/// A proto that imports a file only a declared include dir holds.
const VENDOR_IMPORT: &str = "syntax = \"proto3\";\npackage api;\nimport \"money/amount.proto\";\n\
                             message Charge { money.Amount amount = 1; }\n\
                             service Billing { rpc Charge (api.Charge) returns (api.Charge); }\n";
const AMOUNT: &str = "syntax = \"proto3\";\npackage money;\nmessage Amount { int64 units = 1; }\n";

fn shared_root() -> (tempfile::TempDir, String) {
    let shared = tempfile::tempdir().unwrap();
    let root = shared.path().to_string_lossy().into_owned();
    (shared, root)
}

fn config(root: &str) -> String {
    path::join(&[root, ".postman", "preman.yaml"])
}

fn write(file: &str, text: &str) {
    std::fs::create_dir_all(path::dirname(file)).unwrap();
    std::fs::write(file, text).unwrap();
}

/// `api/billing.proto` declared, importing `money/amount.proto` from `vendor/protos`, which no
/// declared spec's tree reaches.
fn vendored(root: &str) -> String {
    write(&path::join(&[root, "api", "billing.proto"]), VENDOR_IMPORT);
    let vendor = path::join(&[root, "vendor", "protos"]);
    write(&path::join(&[&vendor, "money", "amount.proto"]), AMOUNT);
    let resources = path::join(&[root, ".postman", "resources.yaml"]);
    let text = read(&resources);
    write(&resources, &format!("{}    - ../api/billing.proto\n", text));
    vendor
}

#[test]
fn given_an_import_only_a_declared_dir_holds_when_checked_then_it_compiles_once_the_dir_is_added() {
    let ws = clone_ws();
    let (_shared, shared_root) = shared_root();
    let vendor = vendored(&ws.root);

    let before = check_specs_in(&ws.root, &shared_root).unwrap();
    let billing = |check: &preman_api::spec_check::SpecsCheck| {
        check
            .specs
            .iter()
            .find(|s| s.declared == "../api/billing.proto")
            .cloned()
            .unwrap()
    };
    let failure = billing(&before).failure.unwrap();
    assert!(failure.details.iter().any(|d| d == "include dirs tried:"));

    let view = add_include_dir_in(&ws.root, &vendor, &shared_root).unwrap();
    assert_eq!(view.include_dirs.len(), 1);
    assert_eq!(view.include_dirs[0].declared, "../vendor/protos");
    assert_eq!(view.include_dirs[0].path, vendor);
    assert!(view.include_dirs[0].exists);
    assert_eq!(
        read(&config(&ws.root)),
        "protos:\n  includeDirs:\n    - ../vendor/protos\n"
    );

    let after = check_specs_in(&ws.root, &shared_root).unwrap();
    assert_eq!(billing(&after).failure, None);
    assert_eq!(billing(&after).methods, ["api.Billing.Charge"]);
    assert!(!after.fails());
}

#[test]
fn given_an_existing_preman_yaml_when_dirs_are_added_and_removed_then_the_rest_stays_byte_for_byte()
{
    let ws = clone_ws();
    let (_shared, shared_root) = shared_root();
    let original = "# machine settings\ntls:\n  insecure: true # local only\nsafeEval: false\n";
    write(&config(&ws.root), original);
    let vendor = vendored(&ws.root);
    let other = path::join(&[&ws.root, "src", "main"]);

    add_include_dir_in(&ws.root, &vendor, &shared_root).unwrap();
    add_include_dir_in(&ws.root, &other, &shared_root).unwrap();
    // Declaring one twice changes nothing.
    let view = add_include_dir_in(&ws.root, &vendor, &shared_root).unwrap();
    let declared: Vec<&str> = view
        .include_dirs
        .iter()
        .map(|d| d.declared.as_str())
        .collect();
    assert_eq!(declared, ["../vendor/protos", "../src/main"]);
    assert!(read(&config(&ws.root)).starts_with(original));

    remove_include_dir_in(&ws.root, "../vendor/protos", &shared_root).unwrap();
    let view = remove_include_dir_in(&ws.root, "../src/main", &shared_root).unwrap();
    assert!(view.include_dirs.is_empty());
    assert_eq!(read(&config(&ws.root)), original);
}

#[test]
fn given_a_dir_that_is_not_declared_or_not_there_when_written_then_it_is_refused() {
    let ws = clone_ws();
    let (_shared, shared_root) = shared_root();

    let error = remove_include_dir_in(&ws.root, "../nope", &shared_root).unwrap_err();
    assert_eq!(
        error.message,
        format!("../nope is not declared in {}", config(&ws.root))
    );
    let missing = path::join(&[&ws.root, "nowhere"]);
    let error = add_include_dir_in(&ws.root, &missing, &shared_root).unwrap_err();
    assert_eq!(error.message, format!("{missing} is not a directory"));
    assert!(!std::path::Path::new(&config(&ws.root)).exists());
}

#[test]
fn given_a_preman_yaml_with_the_wrong_shape_when_a_dir_is_added_then_the_file_is_left_alone() {
    let ws = clone_ws();
    let (_shared, shared_root) = shared_root();
    let broken = "safeEval: 3\n";
    write(&config(&ws.root), broken);
    let vendor = vendored(&ws.root);

    let error = add_include_dir_in(&ws.root, &vendor, &shared_root).unwrap_err();
    assert!(
        error.message.starts_with("unexpected shape in "),
        "{}",
        error.message
    );
    assert_eq!(read(&config(&ws.root)), broken);
}

#[test]
fn given_a_dir_in_a_linked_checkout_when_added_then_it_is_declared_through_the_link() {
    let ws = clone_ws();
    let (_shared, shared_root) = shared_root();
    let elsewhere = tempfile::tempdir().unwrap();
    let checkout = elsewhere.path().to_string_lossy().into_owned();
    let protos = path::join(&[&checkout, "proto"]);
    write(&path::join(&[&protos, "money", "amount.proto"]), AMOUNT);
    std::os::unix::fs::symlink(&checkout, path::join(&[&shared_root, "money-api"])).unwrap();

    let view = add_include_dir_in(&ws.root, &protos, &shared_root).unwrap();

    let dir = &view.include_dirs[0];
    assert_eq!(dir.declared, "/Users/Shared/postman-protos/money-api/proto");
    assert_eq!(dir.link.as_deref(), Some("money-api"));
    assert!(dir.exists);
}

#[test]
fn given_a_declared_dir_whose_link_is_missing_when_described_then_lint_warns_and_check_fails() {
    let ws = clone_ws();
    let (_shared, shared_root) = shared_root();
    write(
        &config(&ws.root),
        "protos:\n  includeDirs:\n    - /Users/Shared/postman-protos/money-api/proto\n",
    );

    let view = describe_specs_in(&ws.root, &shared_root).unwrap();
    assert!(!view.include_dirs[0].exists);
    assert_eq!(view.include_dirs[0].link.as_deref(), Some("money-api"));
    assert!(view.unresolved_links.contains(&"money-api".to_string()));

    let check = check_specs_in(&ws.root, &shared_root).unwrap();
    assert_eq!(check.failed, 0);
    assert!(check.fails());

    let report = lint_workspace_in(&ws.root, &shared_root).unwrap();
    let finding = report.workspace.iter().find(|f| f.rule == RULE).unwrap();
    assert_eq!(finding.remedy, "preman protos link money-api <dir>");
}

#[test]
fn given_a_declared_dir_when_a_proto_is_planned_then_its_preview_compiles_with_it() {
    let ws = clone_ws();
    let (_shared, shared_root) = shared_root();
    let vendor = path::join(&[&ws.root, "vendor", "protos"]);
    write(&path::join(&[&vendor, "money", "amount.proto"]), AMOUNT);
    let billing = path::join(&[&ws.root, "api", "billing.proto"]);
    write(&billing, VENDOR_IMPORT);

    let options = Default::default();
    let before = plan_specs_in(
        &ws.root,
        std::slice::from_ref(&billing),
        &options,
        &shared_root,
    )
    .unwrap();
    assert!(before.entries[0].load_error.is_some());

    add_include_dir_in(&ws.root, &vendor, &shared_root).unwrap();
    let after = plan_specs_in(&ws.root, &[billing], &options, &shared_root).unwrap();
    assert_eq!(after.entries[0].load_error, None);
}
