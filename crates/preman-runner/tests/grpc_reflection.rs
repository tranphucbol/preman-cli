//! Requests that read their schema from the server (plan 037, phase 5): `schema.source:
//! reflection` and `--reflect`, against the fake in each of its reflection modes. The file is never
//! written, and one run reflects a server once.

mod support;

use std::sync::{Arc, Mutex};

use preman_errors::{Exit, PremanError};
use preman_grpc::schema::SchemaSource;
use preman_grpc_fake::{FakeGrpc, FakeOptions, Reflection};
use preman_runner::outcome::{GrpcRunOutcome, RunOutcome};
use preman_runner::{
    BodyStore, EnvironmentChoice, ReflectionCache, RunPorts, RunSelectionArgs, RunSelectionResult,
    reflect_methods, reflected_message_shape, reflected_message_skeleton, run_selection,
};
use serde_json::{Value, json};
use support::{Clone, Collect, Failure, fixture_ws};

const TIMEOUT_MS: u64 = 10_000;
const SCRIPT_TIMEOUT_MS: u64 = 5_000;
const RUN_ID: &str = "reflection-under-test";
const REFLECTION_PREFIX: &str = "/grpc.reflection.";
const ECHO_PATH: &str = "/test.echo.EchoService/Echo";
const FOLDER_DEFINITION: &str = "$kind: collection\nname: reflected\n";

struct Workspace {
    ws: Clone,
    server: FakeGrpc,
}

/// One request file: its method, message, `schema` block (already indented) and metadata.
struct Request<'a> {
    name: &'a str,
    method_path: &'a str,
    content: &'a str,
    schema: &'a str,
    metadata: &'a [(&'a str, &'a str)],
}

impl<'a> Request<'a> {
    fn echo(name: &'a str) -> Self {
        Self {
            name,
            method_path: "test.echo.EchoService.Echo",
            content: r#"{"text": "hi", "amount": "7"}"#,
            schema: "  source: reflection\n",
            metadata: &[],
        }
    }
}

impl Workspace {
    fn new(reflection: Reflection) -> Result<Self, Failure> {
        Ok(Self {
            ws: Clone::of(&fixture_ws())?,
            server: FakeGrpc::start(FakeOptions {
                reflection,
                ..FakeOptions::default()
            })?,
        })
    }

    /// Writes `payment/<relative>.request.yaml` and returns its path.
    fn write(&self, relative: &str, request: &Request<'_>) -> Result<std::path::PathBuf, Failure> {
        let mut text = format!(
            "$kind: grpc-request\nname: {}\nurl: \"{{{{grpc_url}}}}\"\nmethodPath: {}\nmessage:\n  content: '{}'\nschema:\n{}order: 500\n",
            request.name, request.method_path, request.content, request.schema
        );
        if !request.metadata.is_empty() {
            text.push_str("metadata:\n");
            for (key, value) in request.metadata {
                text.push_str(&format!("  - key: {key}\n    value: \"{value}\"\n"));
            }
        }
        let path = self.ws.path(&format!(
            "postman/collections/payment/{relative}.request.yaml"
        ));
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, text)?;
        Ok(path)
    }

    fn folder(&self, name: &str) -> Result<(), Failure> {
        let resources = self
            .ws
            .path(&format!("postman/collections/payment/{name}/.resources"));
        std::fs::create_dir_all(&resources)?;
        std::fs::write(resources.join("definition.yaml"), FOLDER_DEFINITION)?;
        Ok(())
    }

    fn run(&self, selector: &str, reflect: bool) -> Result<RunSelectionResult, PremanError> {
        let root = self.ws.root();
        let args = RunSelectionArgs {
            dir: root.clone(),
            selector: Some(format!("payment/{selector}")),
            env: EnvironmentChoice::NoEnvironment,
            cert_base_dir: root,
            timeout_ms: TIMEOUT_MS,
            script_timeout_ms: SCRIPT_TIMEOUT_MS,
            vars: [("grpc_url".to_owned(), self.server.authority.clone())]
                .into_iter()
                .collect(),
            reflect,
            ..RunSelectionArgs::default()
        };
        run_selection(
            &args,
            RunPorts {
                sink: Some(Collect::new(RUN_ID)),
                bodies: Some(Arc::new(Mutex::new(BodyStore::new()))),
                ..RunPorts::default()
            },
        )
    }

    fn args(&self, selector: &str) -> RunSelectionArgs {
        let root = self.ws.root();
        RunSelectionArgs {
            dir: root.clone(),
            selector: Some(format!("payment/{selector}")),
            env: EnvironmentChoice::NoEnvironment,
            cert_base_dir: root,
            timeout_ms: TIMEOUT_MS,
            script_timeout_ms: SCRIPT_TIMEOUT_MS,
            vars: [("grpc_url".to_owned(), self.server.authority.clone())]
                .into_iter()
                .collect(),
            ..RunSelectionArgs::default()
        }
    }

    fn calls_to(&self, prefix: &str) -> Vec<preman_grpc_fake::Call> {
        self.server
            .calls()
            .into_iter()
            .filter(|call| call.path.starts_with(prefix))
            .collect()
    }
}

fn grpc(result: &RunSelectionResult) -> &GrpcRunOutcome {
    match result.outcome.as_ref() {
        Some(RunOutcome::Grpc(outcome)) => outcome,
        other => panic!("not a gRPC outcome: {other:?}"),
    }
}

fn echoed(outcome: &GrpcRunOutcome) -> Option<&Value> {
    outcome
        .invoke
        .response
        .as_ref()
        .and_then(|response| response.get("echoed"))
}

#[test]
fn given_source_reflection_when_run_then_echo_answers_without_a_proto() -> Result<(), Failure> {
    let ws = Workspace::new(Reflection::V1)?;
    ws.write("Reflected", &Request::echo("Reflected"))?;

    let result = ws.run("Reflected", false)?;

    assert_eq!(result.exit_code, Exit::Ok);
    let outcome = grpc(&result);
    assert_eq!(outcome.schema_source, SchemaSource::Reflection);
    assert_eq!(echoed(outcome), Some(&json!("hi")));
    // int64 comes back as a string: the reflected schema knows the field's type.
    assert_eq!(
        outcome.invoke.response.as_ref().map(|r| &r["amount"]),
        Some(&json!("7"))
    );
    assert_eq!(ws.calls_to(ECHO_PATH).len(), 1);
    Ok(())
}

#[test]
fn given_only_v1alpha_when_run_then_the_fallback_answers() -> Result<(), Failure> {
    let ws = Workspace::new(Reflection::V1Alpha)?;
    ws.write("Reflected", &Request::echo("Reflected"))?;

    let result = ws.run("Reflected", false)?;

    assert_eq!(result.exit_code, Exit::Ok);
    assert_eq!(echoed(grpc(&result)), Some(&json!("hi")));
    assert!(
        ws.calls_to(REFLECTION_PREFIX)
            .iter()
            .all(|call| call.path.contains(".v1alpha."))
    );
    Ok(())
}

#[test]
fn given_the_reflect_flag_then_the_request_schema_is_replaced_for_the_run() -> Result<(), Failure> {
    let ws = Workspace::new(Reflection::V1)?;
    ws.write(
        "Declared",
        &Request {
            schema: "  source: file\n  location: ./does-not-exist.proto\n",
            ..Request::echo("Declared")
        },
    )?;

    let without = ws.run("Declared", false).expect_err("the proto is missing");
    let with = ws.run("Declared", true)?;

    assert_eq!(
        without.message,
        "no usable schema for test.echo.EchoService.Echo"
    );
    assert_eq!(with.exit_code, Exit::Ok);
    assert_eq!(grpc(&with).schema_source, SchemaSource::Reflection);
    assert_eq!(echoed(grpc(&with)), Some(&json!("hi")));
    Ok(())
}

#[test]
fn given_reflection_then_the_file_is_unchanged_byte_for_byte() -> Result<(), Failure> {
    let ws = Workspace::new(Reflection::V1)?;
    let path = ws.write(
        "Reflected",
        &Request {
            schema: "  source: reflection\n  location: ../../../src/main/proto/echo/echo.proto\n",
            ..Request::echo("Reflected")
        },
    )?;
    let before = std::fs::read(&path)?;
    let entries_before = std::fs::read_dir(path.parent().expect("a folder"))?.count();

    let result = ws.run("Reflected", false)?;

    assert_eq!(result.exit_code, Exit::Ok);
    assert_eq!(std::fs::read(&path)?, before);
    assert_eq!(
        std::fs::read_dir(path.parent().expect("a folder"))?.count(),
        entries_before
    );
    Ok(())
}

#[test]
fn given_a_run_of_two_requests_on_one_server_then_reflection_is_called_once() -> Result<(), Failure>
{
    let ws = Workspace::new(Reflection::V1)?;
    ws.write("Single", &Request::echo("Single"))?;
    ws.run("Single", false)?;
    let one_reflection = ws.calls_to(REFLECTION_PREFIX).len();

    ws.folder("reflected")?;
    ws.write("reflected/First", &Request::echo("First"))?;
    ws.write("reflected/Second", &Request::echo("Second"))?;
    let result = ws.run("reflected", false)?;

    assert_eq!(result.exit_code, Exit::Ok);
    assert!(one_reflection > 0);
    assert_eq!(ws.calls_to(REFLECTION_PREFIX).len(), 2 * one_reflection);
    assert_eq!(ws.calls_to(ECHO_PATH).len(), 3);
    Ok(())
}

#[test]
fn given_metadata_then_the_reflection_call_carries_it() -> Result<(), Failure> {
    let ws = Workspace::new(Reflection::V1)?;
    ws.write(
        "Guarded",
        &Request {
            metadata: &[("x-tenant", "acme")],
            ..Request::echo("Guarded")
        },
    )?;

    let result = ws.run("Guarded", false)?;

    assert_eq!(result.exit_code, Exit::Ok);
    let reflections = ws.calls_to(REFLECTION_PREFIX);
    assert!(!reflections.is_empty());
    for call in reflections {
        assert!(
            call.headers
                .iter()
                .any(|(key, value)| key == "x-tenant" && value == "acme"),
            "{:?}",
            call.headers
        );
    }
    Ok(())
}

#[test]
fn given_reflection_and_a_streaming_method_then_it_streams() -> Result<(), Failure> {
    let ws = Workspace::new(Reflection::V1)?;
    ws.write(
        "Down",
        &Request {
            method_path: "test.echo.StreamService.Download",
            content: r#"{"text": "x"}"#,
            ..Request::echo("Down")
        },
    )?;

    let result = ws.run("Down", false)?;

    assert_eq!(result.exit_code, Exit::Ok);
    let outcome = grpc(&result);
    assert_eq!(outcome.schema_source, SchemaSource::Reflection);
    let stream = outcome.stream.as_ref().expect("a stream outcome");
    assert_eq!((stream.sent, stream.received), (1, 3));
    assert_eq!(stream.kept, vec![json!({ "text": "x" }); 3]);
    Ok(())
}

#[test]
fn given_reflection_off_then_exit_2_server_reflection_failed_with_the_hint() -> Result<(), Failure>
{
    let ws = Workspace::new(Reflection::Off)?;
    ws.write("Reflected", &Request::echo("Reflected"))?;

    let error = ws.run("Reflected", false).expect_err("nothing reflects");

    assert_eq!(error.exit_code, Exit::Transport);
    assert!(
        error
            .message
            .starts_with("server reflection failed: 12 UNIMPLEMENTED"),
        "{}",
        error.message
    );
    assert_eq!(
        error.details,
        ["the server may not serve reflection; declare a .proto instead"]
    );
    assert!(ws.calls_to(ECHO_PATH).is_empty());
    Ok(())
}

#[test]
fn given_the_window_asks_then_every_reflected_method_comes_with_its_stream_kind()
-> Result<(), Failure> {
    let ws = Workspace::new(Reflection::V1)?;
    ws.write("Reflected", &Request::echo("Reflected"))?;
    let cache = Arc::new(ReflectionCache::default());

    let answer = reflect_methods(&ws.args("Reflected"), &cache, false, None)?;

    assert_eq!(answer.authority, ws.server.authority);
    let methods = answer.methods?;
    let mut kinds: Vec<(String, bool, bool)> = methods
        .iter()
        .map(|m| (m.method_path.clone(), m.request_stream, m.response_stream))
        .collect();
    kinds.sort();
    assert_eq!(
        kinds,
        [
            ("test.echo.EchoService.Echo".to_owned(), false, false),
            ("test.echo.EchoService.Ping".to_owned(), false, false),
            ("test.echo.StreamService.Chat".to_owned(), true, true),
            ("test.echo.StreamService.Download".to_owned(), false, true),
            ("test.echo.StreamService.Upload".to_owned(), true, false),
        ]
    );
    assert!(methods.iter().all(|m| m.spec.is_empty()));
    Ok(())
}

#[test]
fn given_the_window_asked_once_then_again_is_cached_and_fresh_asks_the_server()
-> Result<(), Failure> {
    let ws = Workspace::new(Reflection::V1)?;
    ws.write("Reflected", &Request::echo("Reflected"))?;
    let cache = Arc::new(ReflectionCache::default());
    let args = ws.args("Reflected");

    reflect_methods(&args, &cache, false, None)?.methods?;
    let asked = ws.calls_to(REFLECTION_PREFIX).len();
    reflect_methods(&args, &cache, false, None)?.methods?;
    let cached = ws.calls_to(REFLECTION_PREFIX).len();
    reflect_methods(&args, &cache, true, None)?.methods?;

    assert!(asked > 0);
    assert_eq!(cached, asked);
    assert_eq!(ws.calls_to(REFLECTION_PREFIX).len(), 2 * asked);
    Ok(())
}

#[test]
fn given_the_window_asks_a_server_without_reflection_then_the_failure_has_the_hint()
-> Result<(), Failure> {
    let ws = Workspace::new(Reflection::Off)?;
    ws.write("Reflected", &Request::echo("Reflected"))?;
    let cache = Arc::new(ReflectionCache::default());

    let answer = reflect_methods(&ws.args("Reflected"), &cache, false, None)?;

    assert_eq!(answer.authority, ws.server.authority);
    let error = answer.methods.expect_err("nothing reflects");
    assert!(
        error
            .message
            .starts_with("server reflection failed: 12 UNIMPLEMENTED"),
        "{}",
        error.message
    );
    assert_eq!(
        error.details,
        ["the server may not serve reflection; declare a .proto instead"]
    );
    Ok(())
}

#[test]
fn given_a_reflected_request_then_its_shape_and_skeleton_come_from_the_server()
-> Result<(), Failure> {
    let ws = Workspace::new(Reflection::V1)?;
    ws.write(
        "Up",
        &Request {
            method_path: "test.echo.StreamService.Upload",
            ..Request::echo("Up")
        },
    )?;
    let cache = Arc::new(ReflectionCache::default());
    let args = ws.args("Up");

    let shape = reflected_message_shape(&args, &cache, None)?;
    let skeleton = reflected_message_skeleton(&args, &cache, &["grpc_url"], None)?;

    assert_eq!(shape.root, "test.echo.ChatMessage");
    assert!(shape.messages.contains_key("test.echo.ChatMessage"));
    // Upload takes a stream, so the example is an array of one message.
    assert!(
        skeleton.text.trim_start().starts_with('['),
        "{}",
        skeleton.text
    );
    Ok(())
}

#[test]
fn given_an_unknown_service_then_exit_1_not_served_with_the_served_list() -> Result<(), Failure> {
    let ws = Workspace::new(Reflection::V1)?;
    ws.write(
        "Unknown",
        &Request {
            method_path: "test.echo.NoSuchService.Echo",
            ..Request::echo("Unknown")
        },
    )?;

    let error = ws.run("Unknown", false).expect_err("not served");

    assert_eq!(error.exit_code, Exit::Cli);
    assert_eq!(
        error.message,
        format!(
            "service \"test.echo.NoSuchService\" is not served by {}",
            ws.server.authority
        )
    );
    assert_eq!(
        error.details,
        [
            "served services:",
            "  test.echo.EchoService",
            "  test.echo.StreamService"
        ]
    );
    Ok(())
}
