//! A request's message template comes from the schema Send uses; the declared specs are only the
//! picker's catalogue (record 084).

mod support;

use preman_api::lint::lint_workspace_in;
use preman_api::protos::{ProtoCache, request_proto, request_skeleton};
use preman_workspace::path;
use preman_yaml::Value as Yaml;
use preman_yaml::parse::{Mode, parse};
use support::{clone_ws, collection_path, read};

const NO_TOKENS: &[&str] = &[];
const NO_SPECS: &str =
    "workspace:\n  id: 11111111-2222-3333-4444-555555555555\nlocalResources:\n  specs: []\n";
const UNDECLARED_RULE: &str = "grpc-schema-undeclared";

fn request(file: &str) -> Yaml {
    parse(&read(file), Mode::Strict).unwrap()
}

fn without_declared_specs(root: &str) {
    std::fs::write(path::join(&[root, ".postman", "resources.yaml"]), NO_SPECS).unwrap();
}

fn with_location(document: &str, location: &str) -> Yaml {
    let mut request = request(document);
    let Yaml::Map(fields) = &mut request else {
        panic!("a request document is a map")
    };
    let Some(Yaml::Map(schema)) = fields.get_mut("schema") else {
        panic!("the fixture request has a schema")
    };
    schema.insert("location", Yaml::Str(location.to_owned()));
    request
}

#[test]
fn given_a_descriptor_only_request_when_its_template_is_asked_then_the_descriptor_builds_it() {
    let ws = clone_ws();
    let file = collection_path(&ws.root, &["payment", "Descriptor Only.request.yaml"]);

    let template = request_skeleton(&ws.root, &file, &request(&file), NO_TOKENS).unwrap();

    assert!(
        template.text.contains("\"product_code\""),
        "{}",
        template.text
    );
    assert!(
        template
            .warnings
            .iter()
            .any(|w| w.starts_with("schema file not found:")),
        "{:?}",
        template.warnings
    );
}

#[test]
fn given_no_declared_specs_when_a_request_template_is_asked_then_its_own_proto_builds_it() {
    let ws = clone_ws();
    without_declared_specs(&ws.root);
    let file = collection_path(&ws.root, &["payment", "Ping.request.yaml"]);

    let template = request_skeleton(&ws.root, &file, &request(&file), &["text"]).unwrap();

    assert!(
        template.text.contains("\"text\": \"{{text}}\""),
        "{}",
        template.text
    );
    assert!(template.warnings.is_empty(), "{:?}", template.warnings);
}

#[test]
fn given_a_location_that_does_not_load_when_a_template_is_asked_then_it_fails_as_send_does() {
    let ws = clone_ws();
    let file = collection_path(&ws.root, &["payment", "Ping.request.yaml"]);
    let broken = with_location(&file, "./missing.proto");

    let error = request_skeleton(&ws.root, &file, &broken, NO_TOKENS).unwrap_err();

    assert_eq!(
        error.message,
        "no usable schema for test.echo.EchoService.Ping"
    );
}

#[test]
fn given_a_draft_naming_a_method_its_proto_lacks_when_a_template_is_asked_then_the_method_is_refused()
 {
    let ws = clone_ws();
    let file = collection_path(&ws.root, &["payment", "Ping.request.yaml"]);
    let mut draft = request(&file);
    let Yaml::Map(fields) = &mut draft else {
        panic!("a request document is a map")
    };
    fields.insert(
        "methodPath",
        Yaml::Str("test.echo.EchoService.Shout".to_owned()),
    );

    let error = request_skeleton(&ws.root, &file, &draft, NO_TOKENS).unwrap_err();

    assert_eq!(
        error.message,
        "method \"Shout\" not found on test.echo.EchoService"
    );
}

#[test]
fn given_no_declared_specs_when_the_picker_lists_for_a_request_then_its_own_proto_is_offered_undeclared()
 {
    let ws = clone_ws();
    without_declared_specs(&ws.root);
    let file = collection_path(&ws.root, &["payment", "Ping.request.yaml"]);
    let own = request_proto(&file, &request(&file));
    let mut cache = ProtoCache::new(ws.root.clone());

    assert!(cache.index().unwrap().methods.is_empty());
    let index = cache.index_with(own.as_deref()).unwrap();

    let paths: Vec<&str> = index
        .methods
        .iter()
        .map(|m| m.method_path.as_str())
        .collect();
    assert_eq!(
        paths,
        ["test.echo.EchoService.Echo", "test.echo.EchoService.Ping"]
    );
    assert!(index.methods.iter().all(|m| m.undeclared));
}

#[test]
fn given_a_declared_proto_when_the_picker_lists_for_its_request_then_nothing_is_marked_undeclared()
{
    let ws = clone_ws();
    let file = collection_path(&ws.root, &["payment", "Ping.request.yaml"]);
    let own = request_proto(&file, &request(&file));
    let mut cache = ProtoCache::new(ws.root.clone());

    let index = cache.index_with(own.as_deref()).unwrap();

    assert_eq!(index.methods, cache.index().unwrap().methods);
    assert!(index.methods.iter().all(|m| !m.undeclared));
}

#[test]
fn given_a_request_whose_proto_is_not_declared_when_linted_then_it_is_warned() {
    let ws = clone_ws();
    let shared = tempfile::tempdir().unwrap();
    let shared_root = shared.path().to_string_lossy().into_owned();

    let declared = lint_workspace_in(&ws.root, &shared_root).unwrap();
    without_declared_specs(&ws.root);
    let undeclared = lint_workspace_in(&ws.root, &shared_root).unwrap();

    let rules = |report: &preman_api::lint::LintReport| -> Vec<String> {
        report
            .requests
            .iter()
            .flat_map(|r| {
                r.findings
                    .iter()
                    .filter(|f| f.rule == UNDECLARED_RULE)
                    .map(|_| r.path.clone())
            })
            .collect()
    };
    assert!(rules(&declared).is_empty());
    // Descriptor Only's location is missing: that is grpc-schema-descriptor-only's to report.
    assert_eq!(
        rules(&undeclared),
        ["payment/Ping", "payment/Echo", "payment/nested/Deep Echo"]
    );
}
