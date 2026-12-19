//! What the CLI gives a proto beyond the picker: an import that keeps `-import-path`, a check that
//! compiles every declared proto, and a lint rule for a method its proto lacks (record 089).

mod support;

use preman_api::import::{PlanImportArgs, apply_import_plan, plan_import_in};
use preman_api::lint::{LintReport, lint_workspace_in};
use preman_api::spec_check::check_specs_in;
use preman_workspace::path;
use support::{clone_ws, collection_path, read};

const METHOD_RULE: &str = "grpc-method-unknown";
const SCHEMA_RULES: &[&str] = &["grpc-schema-undeclared", "grpc-schema-absent"];
const PASTE: &str = "grpcurl -plaintext -import-path src/main/proto -proto echo/echo.proto \
                     -d '{\"text\":\"hi\"}' localhost:47101 test.echo.EchoService/Echo";
const BROKEN_PROTO: &str =
    "syntax = \"proto3\";\npackage broken;\nmessage M {\n  strin name = 1;\n}\n";

fn shared_root() -> (tempfile::TempDir, String) {
    let shared = tempfile::tempdir().unwrap();
    let root = shared.path().to_string_lossy().into_owned();
    (shared, root)
}

fn findings_of<'a>(report: &'a LintReport, request: &str, rules: &[&str]) -> Vec<&'a str> {
    report
        .requests
        .iter()
        .filter(|r| r.path == request)
        .flat_map(|r| r.findings.iter())
        .filter(|f| rules.contains(&f.rule))
        .map(|f| f.message.as_str())
        .collect()
}

fn set_method_path(root: &str, request: &str, method_path: &str) {
    let file = collection_path(root, &["payment", request]);
    let text = read(&file).replace(
        "methodPath: test.echo.EchoService.Echo",
        &format!("methodPath: \"{method_path}\""),
    );
    std::fs::write(file, text).unwrap();
}

fn declare(root: &str, specs: &[&str]) {
    let mut text = read(&path::join(&[root, ".postman", "resources.yaml"]));
    for spec in specs {
        text.push_str(&format!("    - {spec}\n"));
    }
    std::fs::write(path::join(&[root, ".postman", "resources.yaml"]), text).unwrap();
}

#[test]
fn given_a_grpcurl_paste_with_an_import_path_when_imported_then_its_proto_is_declared_and_lint_is_quiet()
 {
    let ws = clone_ws();
    let (_shared, shared_root) = shared_root();
    let payment = collection_path(&ws.root, &["payment"]);
    let args = PlanImportArgs {
        root: ws.root.clone(),
        text: PASTE.to_owned(),
        format: None,
        parent_dir: Some(payment.clone()),
    };

    let before = lint_workspace_in(&ws.root, &shared_root).unwrap().checked;

    let plan = plan_import_in(&args, &shared_root).unwrap();
    apply_import_plan(&ws.root, &payment, &plan, Some("Imported Echo")).unwrap();

    assert!(
        plan.dropped
            .iter()
            .all(|d| d.flag.trim_start_matches('-') != "import-path"),
        "{:?}",
        plan.dropped
    );
    let location = plan.request["schema"]["location"].as_str().unwrap();
    assert!(location.ends_with("echo/echo.proto"), "{location}");
    assert!(plan.specs.is_some());
    let report = lint_workspace_in(&ws.root, &shared_root).unwrap();
    assert_eq!(report.checked, before + 1);
    assert!(
        findings_of(&report, "payment/Imported Echo", SCHEMA_RULES).is_empty(),
        "{:?}",
        report.requests
    );
}

#[test]
fn given_a_grpcurl_paste_whose_import_path_finds_nothing_when_imported_then_the_flag_is_reported_dropped()
 {
    let ws = clone_ws();
    let (_shared, shared_root) = shared_root();
    let args = PlanImportArgs {
        root: ws.root.clone(),
        text: PASTE.replace("src/main/proto", "nowhere"),
        format: None,
        parent_dir: None,
    };

    let plan = plan_import_in(&args, &shared_root).unwrap();

    assert!(
        plan.dropped.iter().any(|d| d.flag == "-import-path"),
        "{:?}",
        plan.dropped
    );
}

#[test]
fn given_a_method_its_proto_lacks_when_linted_then_the_methods_it_has_are_offered() {
    let ws = clone_ws();
    let (_shared, shared_root) = shared_root();
    set_method_path(&ws.root, "Echo.request.yaml", "test.echo.EchoService.Eco");

    let report = lint_workspace_in(&ws.root, &shared_root).unwrap();

    let finding = report
        .requests
        .iter()
        .filter(|r| r.path == "payment/Echo")
        .flat_map(|r| r.findings.iter())
        .find(|f| f.rule == METHOD_RULE)
        .expect("the unknown method is reported");
    assert_eq!(finding.field.as_deref(), Some("methodPath"));
    assert!(
        finding
            .message
            .contains("method \"Eco\" not found on test.echo.EchoService"),
        "{}",
        finding.message
    );
    assert!(
        finding.remedy.contains("test.echo.EchoService.Echo"),
        "{}",
        finding.remedy
    );
    assert!(report.errors >= 1);
}

#[test]
fn given_methods_their_protos_define_or_a_template_when_linted_then_no_method_is_unknown() {
    let ws = clone_ws();
    let (_shared, shared_root) = shared_root();
    set_method_path(&ws.root, "Echo.request.yaml", "{{method}}");

    let report = lint_workspace_in(&ws.root, &shared_root).unwrap();

    let unknown: Vec<_> = report
        .requests
        .iter()
        .flat_map(|r| r.findings.iter())
        .filter(|f| f.rule == METHOD_RULE)
        .collect();
    assert!(unknown.is_empty(), "{unknown:?}");
}

#[test]
fn given_the_fixture_protos_when_checked_then_each_compiles_and_lists_its_methods() {
    let ws = clone_ws();
    let (_shared, shared_root) = shared_root();

    let check = check_specs_in(&ws.root, &shared_root).unwrap();

    assert_eq!(check.failed, 0);
    assert_eq!(check.specs.len(), 2);
    assert!(
        check.specs[0]
            .methods
            .contains(&"test.echo.EchoService.Echo".to_owned()),
        "{:?}",
        check.specs[0].methods
    );
}

#[test]
fn given_a_broken_and_a_missing_proto_when_checked_then_each_failure_says_where() {
    let ws = clone_ws();
    let (_shared, shared_root) = shared_root();
    let broken = path::join(&[&ws.root, "src", "main", "proto", "broken.proto"]);
    std::fs::write(&broken, BROKEN_PROTO).unwrap();
    declare(
        &ws.root,
        &[
            "../src/main/proto/broken.proto",
            "../src/main/proto/gone.proto",
        ],
    );

    let check = check_specs_in(&ws.root, &shared_root).unwrap();

    assert_eq!(check.failed, 2);
    let failure = |declared: &str| {
        check
            .specs
            .iter()
            .find(|s| s.declared == declared)
            .and_then(|s| s.failure.clone())
            .unwrap()
    };
    let syntax = failure("../src/main/proto/broken.proto");
    let place = syntax.location.expect("a compile error has a place");
    assert_eq!((place.line, place.column), (Some(4), Some(3)));
    assert!(place.file.ends_with("broken.proto"), "{}", place.file);
    let missing = failure("../src/main/proto/gone.proto");
    assert!(
        missing.message.ends_with("is not on disk"),
        "{}",
        missing.message
    );
}

const ARRAY_RULE: &str = "grpc-message-array";

fn write_stream_request(root: &str, name: &str, method: &str, content: &str) {
    let text = format!(
        "$kind: grpc-request\nname: {name}\nurl: \"{{{{grpc_url}}}}\"\nmethodPath: test.echo.StreamService.{method}\nmessage:\n  content: '{content}'\nschema:\n  source: file\n  location: ../../../src/main/proto/echo/streaming.proto\n"
    );
    std::fs::write(
        collection_path(root, &["payment", &format!("{name}.request.yaml")]),
        text,
    )
    .unwrap();
}

#[test]
fn given_an_array_message_on_a_server_stream_when_linted_then_it_is_an_error() {
    let ws = clone_ws();
    let (_shared, shared_root) = shared_root();
    write_stream_request(&ws.root, "Down", "Download", "[{\"text\": \"a\"}]");

    let report = lint_workspace_in(&ws.root, &shared_root).unwrap();

    let found = findings_of(&report, "payment/Down", &[ARRAY_RULE]);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("takes one message"), "{}", found[0]);
    assert!(report.errors >= 1);
}

#[test]
fn given_an_array_message_on_a_client_or_bidi_stream_when_linted_then_it_is_quiet() {
    let ws = clone_ws();
    let (_shared, shared_root) = shared_root();
    write_stream_request(
        &ws.root,
        "Up",
        "Upload",
        "[{\"text\": \"a\"}, {\"text\": \"b\"}]",
    );
    write_stream_request(
        &ws.root,
        "Talk",
        "Chat",
        "/* the lines */ [{\"text\": \"a\"}]",
    );
    write_stream_request(&ws.root, "Down", "Download", "{\"text\": \"a\"}");

    let report = lint_workspace_in(&ws.root, &shared_root).unwrap();

    for request in ["payment/Up", "payment/Talk", "payment/Down"] {
        let found = findings_of(&report, request, &[ARRAY_RULE, METHOD_RULE]);
        assert!(found.is_empty(), "{request}: {found:?}");
    }
}

const REFLECTION_RULE: &str = "grpc-schema-reflection";

#[test]
fn given_source_reflection_when_linted_then_it_warns_and_the_method_is_not_checked() {
    let ws = clone_ws();
    let (_shared, shared_root) = shared_root();
    let text = "$kind: grpc-request\nname: Asked\nurl: \"{{grpc_url}}\"\nmethodPath: test.echo.EchoService.Nowhere\nmessage:\n  content: '{\"text\": \"a\"}'\nschema:\n  source: reflection\n";
    std::fs::write(
        collection_path(&ws.root, &["payment", "Asked.request.yaml"]),
        text,
    )
    .unwrap();

    let report = lint_workspace_in(&ws.root, &shared_root).unwrap();

    let found = findings_of(&report, "payment/Asked", &[REFLECTION_RULE]);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].contains("methodPath is not checked"),
        "{}",
        found[0]
    );
    let checked = findings_of(
        &report,
        "payment/Asked",
        &[METHOD_RULE, SCHEMA_RULES[0], SCHEMA_RULES[1]],
    );
    assert!(checked.is_empty(), "{checked:?}");
}
