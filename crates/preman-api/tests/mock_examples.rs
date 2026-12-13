//! Save as example (plan mock-server, phase 4): a received call or a sent request's answer kept
//! as a new `http-example` beside the request, which the mock then answers with.

mod support;

use std::path::Path;

use preman_api::mock::{
    ExampleAnswer, ExampleCall, load_mock_routes, received_answer, save_example,
};
use preman_api::selection::EnvironmentChoice;
use preman_mock::{
    AnswerKind, BodyEncoding, CallHead, CapturedCall, CapturedHeader, CapturedResponse, Match,
    match_call,
};
use support::{FIXTURE_HTTP_WS, clone_of, collection_path, read};

const LOGIN: &str = "postman/collections/admin/Login.request.yaml";

fn header(key: &str, value: &str) -> CapturedHeader {
    CapturedHeader {
        key: key.into(),
        value: value.into(),
    }
}

fn received(answer: AnswerKind, response: Option<CapturedResponse>) -> CapturedCall {
    CapturedCall {
        id: 7,
        at: 1_765_634_551_204,
        method: "post".into(),
        path: "/login".into(),
        query: "debug=1".into(),
        headers: vec![
            header("host", "127.0.0.1:53412"),
            header("content-type", "application/json"),
            header("content-length", "16"),
            header("x-trace", "t-9"),
            header("x-mock-response-name", "Signed in"),
        ],
        body: "{\"user\":\"a b\"}".into(),
        body_encoding: BodyEncoding::Text,
        body_size: 14,
        clipped: false,
        remote: "127.0.0.1:61022".into(),
        answer,
        status: 404,
        duration_ms: 0,
        response,
    }
}

#[test]
fn given_a_received_call_when_saved_as_example_then_its_request_and_a_bare_answer_are_written() {
    let clone = clone_of(FIXTURE_HTTP_WS);
    let login = collection_path(&clone.root, &["admin", "Login.request.yaml"]);
    let before = read(&login);
    let call = received(AnswerKind::NoMatch, None);
    let mut answer = received_answer(&call);
    answer.status = 201;

    let saved = save_example(
        &clone.root,
        LOGIN,
        "Created",
        ExampleCall::Received(&call),
        &answer,
    )
    .expect("saved");

    assert_eq!(
        saved.example.file,
        "postman/collections/admin/.resources/Login.resources/examples/Created.example.yaml"
    );
    assert_eq!(
        read(&format!("{}/{}", clone.root, saved.example.file)),
        "$kind: http-example\nname: Created\nrequest:\n  method: POST\n  url: \"{{http_url}}/login?debug=1\"\n  headers:\n    content-type: application/json\n    x-trace: t-9\n  body:\n    type: json\n    content: '{\"user\":\"a b\"}'\nresponse:\n  statusCode: 201\norder: 1000\n"
    );
    assert_eq!(read(&login), before);

    let routes =
        load_mock_routes(&clone.root, None, &EnvironmentChoice::NoEnvironment).expect("routes");
    let head = CallHead {
        method: "POST",
        path: "/login",
        query: "debug=1",
        headers: &[],
        body: b"",
    };
    match match_call(&routes.table, &head) {
        Match::Example { example, .. } => {
            assert_eq!(routes.table.example(example).name, "Created");
        }
        other => panic!("expected the new example, got {other:?}"),
    }
}

#[test]
fn given_a_call_an_example_answered_when_saved_then_the_answer_is_kept_without_transport_headers() {
    let clone = clone_of(FIXTURE_HTTP_WS);
    let response = CapturedResponse {
        headers: vec![
            header("content-type", "application/json"),
            header("content-length", "15"),
            header("x-preman-mock", "example"),
            header("x-preman-mock-route", "a.example.yaml"),
            header("x-trace", "t-1"),
        ],
        body: "{\"token\":\"t-1\"}".into(),
        body_encoding: BodyEncoding::Text,
        body_size: 15,
        clipped: false,
    };
    let mut call = received(
        AnswerKind::Example {
            request_file: LOGIN.into(),
            example_file: "a.example.yaml".into(),
            name: "Signed in".into(),
        },
        Some(response),
    );
    call.status = 200;

    let answer = received_answer(&call);
    let saved = save_example(
        &clone.root,
        LOGIN,
        "Again",
        ExampleCall::Received(&call),
        &answer,
    )
    .expect("saved");

    let text = read(&format!("{}/{}", clone.root, saved.example.file));
    assert!(
        text.ends_with(
            "response:\n  statusCode: 200\n  headers:\n    content-type: application/json\n    x-trace: t-1\n  body:\n    type: json\n    content: '{\"token\":\"t-1\"}'\norder: 1000\n"
        ),
        "{text}"
    );
}

#[test]
fn given_a_sent_request_when_saved_as_example_then_its_own_request_part_is_copied() {
    let clone = clone_of(FIXTURE_HTTP_WS);
    let answer = ExampleAnswer {
        status: 200,
        status_text: Some("OK".into()),
        headers: vec![("Content-Type".into(), "application/json".into())],
        body: Some("{\"data\":{\"token\":\"t-1\"}}".into()),
    };

    let saved =
        save_example(&clone.root, LOGIN, "Live", ExampleCall::Sent, &answer).expect("saved");

    assert_eq!(
        read(&format!("{}/{}", clone.root, saved.example.file)),
        "$kind: http-example\nname: Live\nrequest:\n  method: POST\n  url: \"{{http_url}}/login\"\n  body:\n    type: json\n    content: |-\n      {\n        \"user_name\": \"admin\",\n        \"password\": \"1\"\n      }\nresponse:\n  statusCode: 200\n  statusText: OK\n  headers:\n    Content-Type: application/json\n  body:\n    type: json\n    content: '{\"data\":{\"token\":\"t-1\"}}'\norder: 1000\n"
    );
}

#[test]
fn given_a_missing_request_when_saved_as_example_then_refused() {
    let clone = clone_of(FIXTURE_HTTP_WS);
    let error = save_example(
        &clone.root,
        "postman/collections/admin/Gone.request.yaml",
        "X",
        ExampleCall::Sent,
        &ExampleAnswer::default(),
    )
    .expect_err("missing");
    assert_eq!(
        error.message,
        "no request at postman/collections/admin/Gone.request.yaml"
    );
    assert!(
        !Path::new(&format!(
            "{}/postman/collections/admin/.resources/Gone.resources",
            clone.root
        ))
        .exists()
    );
}
