//! A request that asks the server for its schema (plan 037, decision 14), as `preman copy` sees
//! it: it never calls the server, and writes the grpcurl line that reflects on its own.

mod support;

use preman_api::command::{CopySelectionArgs, copy_selection};
use preman_api::selection::EnvironmentChoice;
use preman_vars::interpolate::NoGenerators;
use support::{clone_ws, collection_path};

const AUTHORITY: &str = "localhost:50051";

fn write_reflected(root: &str, name: &str, method: &str, content: &str) {
    let text = format!(
        "$kind: grpc-request\nname: {name}\nurl: \"{{{{grpc_url}}}}\"\nmethodPath: {method}\nmessage:\n  content: '{content}'\nmetadata:\n  - key: x-token\n    value: t\nschema:\n  source: reflection\n"
    );
    std::fs::write(
        collection_path(root, &["payment", &format!("{name}.request.yaml")]),
        text,
    )
    .unwrap();
}

fn copy_args(root: &str, selector: &str) -> CopySelectionArgs {
    CopySelectionArgs {
        dir: root.to_owned(),
        selector: Some(selector.to_owned()),
        env: EnvironmentChoice::NoEnvironment,
        url: None,
        tls: None,
        tls_certs: Default::default(),
        cert_base_dir: root.to_owned(),
        vars: [("grpc_url".to_owned(), AUTHORITY.to_owned())]
            .into_iter()
            .collect(),
        working_dir: None,
        insecure_file_read: false,
        draft: None,
    }
}

#[test]
fn given_a_reflected_request_when_copied_then_grpcurl_reflects_with_no_proto_and_no_warning() {
    let ws = clone_ws();
    write_reflected(
        &ws.root,
        "Asked",
        "test.echo.EchoService.Echo",
        "{\"text\": \"hi\"}",
    );

    let copied = copy_selection(
        &copy_args(&ws.root, "payment/Asked"),
        None,
        &mut NoGenerators,
    )
    .unwrap()
    .plan;

    assert_eq!(
        copied.words,
        [
            "grpcurl",
            "-d",
            "{\"text\":\"hi\"}",
            "-H",
            "x-token: t",
            "-plaintext",
            AUTHORITY,
            "test.echo.EchoService/Echo",
        ]
    );
    assert!(copied.warnings.is_empty(), "{:?}", copied.warnings);
    assert!(
        copied.unexpressed.iter().all(|u| u.field != "schema"),
        "{:?}",
        copied.unexpressed
    );
}

#[test]
fn given_a_reflected_request_with_an_array_when_copied_then_its_messages_go_in_one_d() {
    let ws = clone_ws();
    write_reflected(
        &ws.root,
        "Up",
        "test.echo.StreamService.Upload",
        "[{\"text\": \"a\"}, {\"text\": \"b\"}]",
    );

    let copied = copy_selection(&copy_args(&ws.root, "payment/Up"), None, &mut NoGenerators)
        .unwrap()
        .plan;

    assert_eq!(copied.words[2], "{\"text\":\"a\"} {\"text\":\"b\"}");
}

#[test]
fn given_a_reflected_request_whose_method_path_names_no_service_when_copied_then_it_is_refused() {
    let ws = clone_ws();
    write_reflected(&ws.root, "Bad", "Echo", "{}");

    let error = copy_selection(&copy_args(&ws.root, "payment/Bad"), None, &mut NoGenerators)
        .err()
        .unwrap();

    assert!(error.message.contains("Echo"), "{}", error.message);
}
