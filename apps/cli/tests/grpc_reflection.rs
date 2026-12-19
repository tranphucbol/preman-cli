//! `preman run` asking the server for its schema (plan 037, decisions 14, 15 and 20): the built
//! binary against a copy of `tests/fixtures/ws` and the in-process fake server in each reflection
//! mode, so the heading, the exit code and the failure text are the ones a user sees.

use std::path::Path;
use std::process::{Command, Output};

use preman_grpc_fake::{FakeGrpc, FakeOptions, Reflection};
use serde_json::Value;

const REFLECTED_ECHO: &str = "$kind: grpc-request\nname: Ask\nurl: \"{{grpc_url}}\"\nmethodPath: test.echo.EchoService.Echo\nmessage:\n  content: '{\"text\": \"hi\"}'\nschema:\n  source: reflection\norder: 500\n";
const REFLECTED_DOWNLOAD: &str = "$kind: grpc-request\nname: Ask\nurl: \"{{grpc_url}}\"\nmethodPath: test.echo.StreamService.Download\nmessage:\n  content: '{\"text\": \"hello\"}'\nschema:\n  source: reflection\norder: 500\n";
const UNDECLARED_ECHO: &str = "$kind: grpc-request\nname: Ask\nurl: \"{{grpc_url}}\"\nmethodPath: test.echo.EchoService.Echo\nmessage:\n  content: '{\"text\": \"hi\"}'\norder: 500\n";
const REQUEST: &str = "postman/collections/payment/Ask.request.yaml";

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("a target dir");
    for entry in std::fs::read_dir(from).expect("the fixture") {
        let entry = entry.expect("an entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("a file type").is_dir() {
            copy(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).expect("a copy");
        }
    }
}

struct Ws {
    dir: tempfile::TempDir,
    server: FakeGrpc,
}

impl Ws {
    fn new(reflection: Reflection, yaml: &str) -> Self {
        let dir = tempfile::tempdir().expect("a temp dir");
        let root = dir.path().join("ws");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/ws");
        copy(&fixture, &root);
        std::fs::write(root.join(REQUEST), yaml).expect("the request");
        let options = FakeOptions {
            reflection,
            ..FakeOptions::default()
        };
        Self {
            dir,
            server: FakeGrpc::start(options).expect("the fake server"),
        }
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_preman"))
            .args(args)
            .args(["--var", &format!("grpc_url={}", self.server.authority)])
            .current_dir(self.dir.path().join("ws"))
            .env("PREMAN_PROFILE_DIR", self.dir.path().join("profile"))
            .env("NO_COLOR", "1")
            .env_remove("FORCE_COLOR")
            .output()
            .expect("preman runs")
    }

    fn request(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("ws").join(REQUEST)).expect("the request")
    }

    fn report(&self) -> String {
        self.dir.path().join("report.json").display().to_string()
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn given_source_reflection_when_run_then_the_heading_names_the_reflection_schema() {
    let ws = Ws::new(Reflection::V1, REFLECTED_ECHO);

    let output = ws.run(&["run", "payment/Ask"]);

    let stdout = text(&output.stdout);
    assert_eq!(
        output.status.code(),
        Some(0),
        "{stdout}{}",
        text(&output.stderr)
    );
    assert!(
        stdout.contains("payment/Ask  →  test.echo.EchoService.Echo"),
        "{stdout}"
    );
    assert!(stdout.contains(" · schema reflection"), "{stdout}");
    assert!(stdout.contains("\"echoed\": \"hi\""), "{stdout}");
    assert_eq!(ws.request(), REFLECTED_ECHO);
}

#[test]
fn given_source_reflection_and_a_server_stream_then_its_messages_print_under_the_heading() {
    let ws = Ws::new(Reflection::V1Alpha, REFLECTED_DOWNLOAD);

    let output = ws.run(&["run", "payment/Ask"]);

    let stdout = text(&output.stdout);
    assert_eq!(
        output.status.code(),
        Some(0),
        "{stdout}{}",
        text(&output.stderr)
    );
    assert!(
        stdout.starts_with("payment/Ask  →  test.echo.StreamService.Download"),
        "{stdout}"
    );
    assert_eq!(stdout.matches("\"text\": \"hello\"").count(), 3, "{stdout}");
    assert!(stdout.contains("✓ OK · 3 messages"), "{stdout}");
}

#[test]
fn given_the_reflect_flag_then_a_request_with_no_schema_runs_and_the_report_says_reflection() {
    let ws = Ws::new(Reflection::V1, UNDECLARED_ECHO);
    let report = ws.report();

    let output = ws.run(&[
        "run",
        "payment/Ask",
        "--reflect",
        "-r",
        "json",
        "--reporter-json-export",
        &report,
    ]);

    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let json: Value =
        serde_json::from_str(&std::fs::read_to_string(&report).expect("the report")).expect("JSON");
    assert_eq!(json["schemaSource"], "reflection", "{json}");
    assert_eq!(ws.request(), UNDECLARED_ECHO);
}

#[test]
fn given_reflection_off_then_exit_2_and_the_message_says_the_server_may_not_serve_it() {
    let ws = Ws::new(Reflection::Off, REFLECTED_ECHO);

    let output = ws.run(&["run", "payment/Ask"]);

    let stderr = text(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains("server reflection failed: 12 UNIMPLEMENTED"),
        "{stderr}"
    );
    assert!(
        stderr.contains("the server may not serve reflection; declare a .proto instead"),
        "{stderr}"
    );
}

#[test]
fn given_reflect_and_proto_then_they_are_refused_together() {
    let ws = Ws::new(Reflection::V1, UNDECLARED_ECHO);

    let output = ws.run(&[
        "run",
        "payment/Ask",
        "--reflect",
        "--proto",
        "src/main/proto/echo/echo.proto",
    ]);

    let stderr = text(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("--reflect and --proto are mutually exclusive"),
        "{stderr}"
    );
    assert!(ws.server.calls().is_empty());
}
