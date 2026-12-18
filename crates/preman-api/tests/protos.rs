//! A request's message template comes from the schema Send uses; the declared specs are only the
//! picker's catalogue (record 084).

mod support;

use preman_api::lint::lint_workspace_in;
use preman_api::proto_health::SpecState;
use preman_api::protos::{
    FieldKind, MessageShape, ProtoCache, ProtoOrigin, SchemaState, request_proto, request_shape,
    request_skeleton,
};
use preman_api::specs::find_proto_files;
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
fn given_a_client_streaming_method_when_its_template_is_asked_then_it_is_an_array_of_one() {
    let ws = clone_ws();
    let file = collection_path(&ws.root, &["payment", "Ping.request.yaml"]);
    let text = read(&file)
        .replace(
            "test.echo.EchoService.Ping",
            "test.echo.StreamService.Upload",
        )
        .replace("echo/echo.proto", "echo/streaming.proto");
    let document = parse(&text, Mode::Strict).unwrap();

    let template = request_skeleton(&ws.root, &file, &document, NO_TOKENS).unwrap();

    assert_eq!(template.text, "[\n  {\n    \"text\": \"\"\n  }\n]");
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
fn given_no_declared_specs_when_the_picker_indexes_then_the_checkouts_protos_are_offered_undeclared()
 {
    let ws = clone_ws();
    without_declared_specs(&ws.root);
    let mut cache = ProtoCache::new(ws.root.clone());

    let index = cache.picker_index(None).unwrap();

    let found: Vec<(String, ProtoOrigin, SpecState)> = index
        .sources
        .iter()
        .map(|source| {
            (
                path::basename(&source.health.spec),
                source.origin,
                source.health.state,
            )
        })
        .collect();
    assert_eq!(
        found,
        [
            ("common.proto".to_owned(), ProtoOrigin::Found, SpecState::Ok),
            ("echo.proto".to_owned(), ProtoOrigin::Found, SpecState::Ok),
            (
                "streaming.proto".to_owned(),
                ProtoOrigin::Found,
                SpecState::Ok
            ),
        ]
    );
    assert!(index.methods.iter().all(|m| m.undeclared));
    assert!(
        index
            .methods
            .iter()
            .any(|m| m.method_path == "test.echo.StreamService.Chat" && m.streaming)
    );
    // The plain index is what the CLI and the recordings read: it never walks the checkout.
    assert!(cache.index().unwrap().sources.is_empty());
}

#[test]
fn given_declared_specs_when_the_picker_indexes_then_nothing_is_walked_and_each_spec_says_how_it_stood()
 {
    let ws = clone_ws();
    let echo = path::join(&[&ws.root, "src", "main", "proto", "echo", "echo.proto"]);
    let mut cache = ProtoCache::new(ws.root.clone());

    let index = cache.picker_index(None).unwrap();

    assert_eq!(index.sources.len(), 2, "{:?}", index.sources);
    assert!(
        index
            .sources
            .iter()
            .all(|source| source.origin == ProtoOrigin::Declared && source.health.failure.is_none())
    );
    assert_eq!(
        index
            .sources
            .iter()
            .find(|source| source.health.spec == echo)
            .map(|source| source.health.methods),
        Some(2)
    );

    std::fs::write(
        &echo,
        "syntax = \"proto3\";\npackage test.echo;\n\nmessage {\n",
    )
    .unwrap();
    let index = cache.picker_index(None).unwrap();
    let broken = index
        .sources
        .iter()
        .find(|source| source.health.spec == echo)
        .unwrap();
    assert_eq!(broken.health.state, SpecState::Failed);
    let failure = broken.health.failure.as_ref().unwrap();
    assert!(
        failure.message.starts_with("failed to load "),
        "{}",
        failure.message
    );
    assert_eq!(failure.location.as_ref().and_then(|at| at.line), Some(4));

    std::fs::remove_file(&echo).unwrap();
    let index = cache.picker_index(None).unwrap();
    let missing = index
        .sources
        .iter()
        .find(|source| source.health.spec == echo)
        .unwrap();
    assert_eq!(missing.health.state, SpecState::Missing);
    assert_eq!(missing.health.failure, None);
}

#[test]
fn given_a_tree_when_protos_are_found_then_hidden_and_skipped_directories_are_left_and_the_limit_holds()
 {
    let ws = clone_ws();
    for dir in [".hidden", "node_modules", "a/b"] {
        let dir = path::join(&[&ws.root, dir]);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(path::join(&[&dir, "x.proto"]), "syntax = \"proto3\";\n").unwrap();
    }

    let found = find_proto_files(&ws.root, 20);
    let relative: Vec<String> = found
        .iter()
        .map(|file| path::relative(&ws.root, file))
        .collect();
    assert_eq!(
        relative,
        [
            "a/b/x.proto",
            "src/main/proto/echo/common.proto",
            "src/main/proto/echo/echo.proto",
            "src/main/proto/echo/streaming.proto",
        ]
    );
    assert_eq!(find_proto_files(&ws.root, 1), found[..1]);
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

#[test]
fn given_a_request_whose_proto_loads_when_described_then_it_is_loaded_with_its_methods() {
    let ws = clone_ws();
    let file = collection_path(&ws.root, &["payment", "Ping.request.yaml"]);
    let mut cache = ProtoCache::new(ws.root.clone());

    let report = cache.describe(&file, &request(&file), None).unwrap();

    assert_eq!(report.state, SchemaState::Loaded);
    assert!(report.declared);
    assert!(!report.fallback);
    assert!(report.failure.is_none());
    assert_eq!(
        report.methods,
        ["test.echo.EchoService.Echo", "test.echo.EchoService.Ping"]
    );
}

#[test]
fn given_a_missing_location_and_a_descriptor_when_described_then_the_descriptor_is_the_fallback() {
    let ws = clone_ws();
    let file = collection_path(&ws.root, &["payment", "Descriptor Only.request.yaml"]);
    let mut cache = ProtoCache::new(ws.root.clone());

    let report = cache.describe(&file, &request(&file), None).unwrap();

    assert_eq!(report.state, SchemaState::Missing);
    assert!(report.fallback);
    assert_eq!(report.methods, ["pe.aev2.ExchangeService.Exchange"]);
    let failure = report.failure.unwrap();
    assert!(
        failure.message.starts_with("schema file not found: "),
        "{}",
        failure.message
    );
    assert!(failure.message.ends_with("does-not-exist.proto"));
}

#[test]
fn given_a_proto_that_does_not_parse_when_described_then_it_is_broken_at_its_line() {
    let ws = clone_ws();
    let file = collection_path(&ws.root, &["payment", "Ping.request.yaml"]);
    let broken = path::join(&[&ws.root, "src", "main", "proto", "echo", "broken.proto"]);
    std::fs::write(
        &broken,
        "syntax = \"proto3\";\npackage test.broken;\n\nmessage {\n",
    )
    .unwrap();
    let mut cache = ProtoCache::new(ws.root.clone());

    let report = cache
        .describe(&file, &request(&file), Some(&broken))
        .unwrap();

    assert_eq!(report.state, SchemaState::Broken);
    assert!(!report.declared);
    assert!(report.methods.is_empty());
    let failure = report.failure.unwrap();
    assert_eq!(failure.location().and_then(|at| at.line), Some(4));
}

#[test]
fn given_a_request_without_a_location_or_descriptor_when_described_then_nothing_names_its_schema() {
    let ws = clone_ws();
    let file = collection_path(&ws.root, &["payment", "Ping.request.yaml"]);
    let mut bare = request(&file);
    let Yaml::Map(fields) = &mut bare else {
        panic!("a request document is a map")
    };
    fields.remove("schema");

    let report = ProtoCache::new(ws.root.clone())
        .describe(&file, &bare, None)
        .unwrap();

    assert_eq!(report.state, SchemaState::Absent);
    assert!(report.file.is_none());
    assert!(report.methods.is_empty());
}

const TREE_PROTO: &str = r#"syntax = "proto3";
package test.tree;
enum Colour {
  COLOUR_UNSPECIFIED = 0;
  GREEN = 1;
}
message Node {
  string name = 1;
  repeated Node children = 2;
  map<string, string> labels = 3;
  oneof pick {
    string leaf = 4;
    int64 branch = 5;
  }
  optional Colour colour = 6;
}
service TreeService {
  rpc Plant(Node) returns (Node);
}
"#;
const TREE_LOCATION: &str = "../../../src/main/proto/echo/tree.proto";

/// Ping's request pointed at a proto whose input contains itself, holds a map and a oneof.
fn tree_request(root: &str, file: &str) -> Yaml {
    std::fs::write(
        path::join(&[root, "src", "main", "proto", "echo", "tree.proto"]),
        TREE_PROTO,
    )
    .unwrap();
    let mut draft = with_location(file, TREE_LOCATION);
    let Yaml::Map(fields) = &mut draft else {
        panic!("a request document is a map")
    };
    fields.insert(
        "methodPath",
        Yaml::Str("test.tree.TreeService.Plant".to_owned()),
    );
    draft
}

fn keys(shape: &MessageShape, message: &str) -> Vec<String> {
    shape.messages[message]
        .fields
        .iter()
        .map(|field| field.key.clone())
        .collect()
}

#[test]
fn given_the_echo_request_when_its_shape_is_asked_then_its_four_keys_are_listed() {
    let ws = clone_ws();
    let file = collection_path(&ws.root, &["payment", "Echo.request.yaml"]);

    let shape = request_shape(&ws.root, &file, &request(&file)).unwrap();

    assert_eq!(shape.root, "test.echo.EchoRequest");
    assert_eq!(
        keys(&shape, &shape.root),
        ["text", "amount", "trans_id", "mode"]
    );
    let kinds: Vec<FieldKind> = shape.messages[&shape.root]
        .fields
        .iter()
        .map(|f| f.kind)
        .collect();
    assert_eq!(
        kinds,
        [
            FieldKind::String,
            FieldKind::Int64,
            FieldKind::String,
            FieldKind::Enum
        ]
    );
}

#[test]
fn given_an_enum_field_when_shaped_then_its_values_are_in_declaration_order() {
    let ws = clone_ws();
    let file = collection_path(&ws.root, &["payment", "Echo.request.yaml"]);

    let shape = request_shape(&ws.root, &file, &request(&file)).unwrap();

    let mode = &shape.messages[&shape.root].fields[3];
    assert_eq!(
        mode.values,
        [
            "MODE_UNSPECIFIED",
            "SUCCEED",
            "BUSINESS_FAIL",
            "TRANSPORT_FAIL"
        ]
    );
}

#[test]
fn given_a_recursive_message_when_shaped_then_it_is_listed_once() {
    let ws = clone_ws();
    let file = collection_path(&ws.root, &["payment", "Ping.request.yaml"]);

    let shape = request_shape(&ws.root, &file, &tree_request(&ws.root, &file)).unwrap();

    assert_eq!(
        shape.messages.keys().collect::<Vec<_>>(),
        ["test.tree.Node"]
    );
    let fields = &shape.messages["test.tree.Node"].fields;
    let children = &fields[1];
    assert!(children.repeated && !children.map);
    assert_eq!(children.message.as_deref(), Some("test.tree.Node"));
    let labels = &fields[2];
    assert!(labels.map && !labels.repeated && labels.message.is_none());
}

#[test]
fn given_a_oneof_and_an_optional_when_shaped_then_only_the_real_oneof_is_named() {
    let ws = clone_ws();
    let file = collection_path(&ws.root, &["payment", "Ping.request.yaml"]);

    let shape = request_shape(&ws.root, &file, &tree_request(&ws.root, &file)).unwrap();

    let oneofs: Vec<(&str, Option<&str>)> = shape.messages["test.tree.Node"]
        .fields
        .iter()
        .map(|field| (field.key.as_str(), field.oneof.as_deref()))
        .collect();
    assert_eq!(
        oneofs,
        [
            ("name", None),
            ("children", None),
            ("labels", None),
            ("leaf", Some("pick")),
            ("branch", Some("pick")),
            ("colour", None),
        ]
    );
}

#[test]
fn given_a_descriptor_only_request_when_shaped_then_the_embedded_descriptor_answers() {
    let ws = clone_ws();
    let file = collection_path(&ws.root, &["payment", "Descriptor Only.request.yaml"]);

    let shape = request_shape(&ws.root, &file, &request(&file)).unwrap();

    assert!(keys(&shape, &shape.root).contains(&"product_code".to_owned()));
    assert!(
        shape
            .warnings
            .iter()
            .any(|w| w.starts_with("schema file not found:")),
        "{:?}",
        shape.warnings
    );
}

#[test]
fn given_a_shape_and_a_skeleton_when_compared_then_they_name_the_same_keys() {
    let ws = clone_ws();
    let ping = collection_path(&ws.root, &["payment", "Ping.request.yaml"]);
    let tree = (ping.clone(), tree_request(&ws.root, &ping));
    let fixtures = ["Echo.request.yaml", "Descriptor Only.request.yaml"].map(|name| {
        let file = collection_path(&ws.root, &["payment", name]);
        let document = request(&file);
        (file, document)
    });
    for (file, document) in fixtures.into_iter().chain([tree]) {
        let shape = request_shape(&ws.root, &file, &document).unwrap();
        let skeleton = request_skeleton(&ws.root, &file, &document, NO_TOKENS).unwrap();

        let parsed: serde_json::Value = serde_json::from_str(&skeleton.text).unwrap();
        let skeleton_keys: Vec<String> = parsed.as_object().unwrap().keys().cloned().collect();
        assert_eq!(keys(&shape, &shape.root), skeleton_keys, "{file}");
    }
}
