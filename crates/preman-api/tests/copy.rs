//! `copy_selection`: what a command says it leaves out.

mod support;

use preman_api::command::{CopySelectionArgs, copy_selection};
use preman_api::selection::EnvironmentChoice;
use preman_vars::interpolate::NoGenerators;
use support::clone_ws;

fn reason_for(root: &str, selector: &str, field: &str) -> String {
    let args = CopySelectionArgs {
        dir: root.to_owned(),
        selector: Some(selector.to_owned()),
        env: EnvironmentChoice::NoEnvironment,
        vars: [("grpc_url".to_owned(), "localhost:50051".to_owned())]
            .into_iter()
            .collect(),
        ..CopySelectionArgs::default()
    };
    let copy = copy_selection(&args, None, &mut NoGenerators).unwrap();
    copy.plan
        .unexpressed
        .iter()
        .find(|entry| entry.field == field)
        .unwrap_or_else(|| panic!("no {field} in {:?}", copy.plan.unexpressed))
        .reason
        .clone()
}

#[test]
fn given_an_on_message_script_when_copied_then_its_reason_is_about_messages_not_headers() {
    let ws = clone_ws();

    let reason = reason_for(&ws.root, "payment/Ping", "onMessage");

    assert_eq!(
        reason,
        "not run; a command prints the response and runs no script on its messages"
    );
}

#[test]
fn given_a_before_invoke_script_when_copied_then_its_reason_still_names_the_header() {
    let ws = clone_ws();

    let reason = reason_for(
        &ws.root,
        "payment/Ping",
        "collection payment grpc:beforeInvoke",
    );

    assert_eq!(
        reason,
        "not run; a script that sets a header is not in this command"
    );
}

#[test]
fn given_a_kafka_request_when_copied_then_it_says_there_is_no_command_for_it() {
    let ws = clone_ws();
    let file =
        std::path::Path::new(&ws.root).join("postman/collections/payment/Produce.request.yaml");
    std::fs::write(
        file,
        "$kind: kafka-request\nname: Produce\nurl:\n  - localhost:9092\nmode: producer\nmessages:\n  - $kind: kafka-message\n    name: one\n    topic: orders\norder: 9000\n",
    )
    .unwrap();
    let args = CopySelectionArgs {
        dir: ws.root.clone(),
        selector: Some("payment/Produce".to_owned()),
        env: EnvironmentChoice::NoEnvironment,
        ..CopySelectionArgs::default()
    };

    let error = copy_selection(&args, None, &mut NoGenerators).unwrap_err();

    assert_eq!(
        error.message,
        "\"Produce\" is a kafka-request, which has no curl or grpcurl form"
    );
    assert_eq!(error.details, ["run it with preman run instead"]);
}

fn copy_words(root: &str, name: &str, method: &str, content: &str) -> Vec<String> {
    let file =
        std::path::Path::new(root).join(format!("postman/collections/payment/{name}.request.yaml"));
    std::fs::write(
        file,
        format!(
            "$kind: grpc-request\nname: {name}\nurl: \"{{{{grpc_url}}}}\"\nmethodPath: test.echo.StreamService.{method}\nmessage:\n  content: '{content}'\nschema:\n  source: file\n  location: ../../../src/main/proto/echo/streaming.proto\norder: 9000\n"
        ),
    )
    .unwrap();
    let args = CopySelectionArgs {
        dir: root.to_owned(),
        selector: Some(format!("payment/{name}")),
        env: EnvironmentChoice::NoEnvironment,
        vars: [("grpc_url".to_owned(), "localhost:50051".to_owned())]
            .into_iter()
            .collect(),
        ..CopySelectionArgs::default()
    };
    copy_selection(&args, None, &mut NoGenerators)
        .unwrap()
        .plan
        .words
}

#[test]
fn given_a_bidi_stream_with_an_array_message_when_copied_then_d_carries_one_object_per_message() {
    let ws = clone_ws();

    let words = copy_words(
        &ws.root,
        "Talk",
        "Chat",
        "[{\"text\": \"a\"}, {\"text\": \"b\"}]",
    );

    assert_eq!(
        words[..3],
        ["grpcurl", "-d", "{\"text\":\"a\"} {\"text\":\"b\"}"]
    );
    assert_eq!(words.last().unwrap(), "test.echo.StreamService/Chat");
}

#[test]
fn given_a_server_stream_when_copied_then_d_carries_its_one_message() {
    let ws = clone_ws();

    let words = copy_words(&ws.root, "Down", "Download", "{\"text\": \"a\"}");

    assert_eq!(words[..3], ["grpcurl", "-d", "{\"text\":\"a\"}"]);
}
