//! `preman run` on a streaming gRPC method: the built binary against a copy of
//! `tests/fixtures/ws` and the in-process fake server (plan 037, decisions 9 to 11), so the live
//! print, the status line and what a Ctrl-C does are the ones a user sees.

use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use preman_grpc_fake::{FakeGrpc, FakeOptions};
use serde_json::Value;

const FOREVER: &str = "$kind: grpc-request\nname: Forever\nurl: \"{{grpc_url}}\"\nmethodPath: test.echo.StreamService.Download\nmessage:\n  content: '{\"text\": \"tick\"}'\nmetadata:\n  - key: x-count\n    value: \"2\"\n  - key: x-never-end\n    value: \"1\"\nschema:\n  source: file\n  location: ../../../src/main/proto/echo/streaming.proto\norder: 500\n";
const DOWNLOAD: &str = "$kind: grpc-request\nname: Down\nurl: \"{{grpc_url}}\"\nmethodPath: test.echo.StreamService.Download\nmessage:\n  content: '{\"text\": \"hello\"}'\nschema:\n  source: file\n  location: ../../../src/main/proto/echo/streaming.proto\norder: 500\n";
const EXIT_WAIT: Duration = Duration::from_secs(10);
/// How the run prints each message of `FOREVER`.
const TICK: &str = "\"text\": \"tick\"";
const CANCELLING: &str = "cancelling the request";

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
    fn new(name: &str, yaml: &str) -> Self {
        let dir = tempfile::tempdir().expect("a temp dir");
        let root = dir.path().join("ws");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/ws");
        copy(&fixture, &root);
        std::fs::write(
            root.join(format!("postman/collections/payment/{name}.request.yaml")),
            yaml,
        )
        .expect("the request");
        Self {
            dir,
            server: FakeGrpc::start(FakeOptions::default()).expect("the fake server"),
        }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_preman"));
        command
            .args(args)
            .args(["--var", &format!("grpc_url={}", self.server.authority)])
            .current_dir(self.dir.path().join("ws"))
            .env("PREMAN_PROFILE_DIR", self.dir.path().join("profile"))
            .env("NO_COLOR", "1")
            .env_remove("FORCE_COLOR");
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().expect("preman runs")
    }

    fn spawn(&self, args: &[&str]) -> Child {
        self.command(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("preman starts")
    }

    fn report(&self) -> String {
        self.dir.path().join("report.json").display().to_string()
    }
}

fn interrupt(child: &Child) {
    let status = Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .expect("kill runs");
    assert!(status.success());
}

/// The exit code once the process ends, or `None` when it is still running after `EXIT_WAIT`.
fn wait(child: &mut Child) -> Option<i32> {
    let started = Instant::now();
    while started.elapsed() < EXIT_WAIT {
        if let Some(status) = child.try_wait().expect("a status") {
            return status.code();
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    child.kill().ok();
    None
}

/// A pipe read on its own thread, so a test waits for what the run printed rather than for a
/// time that a slow machine overruns.
struct Printed {
    lines: Receiver<String>,
    text: String,
}

impl Printed {
    fn of(pipe: Option<impl Read + Send + 'static>) -> Self {
        let (send, lines) = channel();
        if let Some(pipe) = pipe {
            std::thread::spawn(move || {
                for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                    if send.send(line).is_err() {
                        return;
                    }
                }
            });
        }
        Self {
            lines,
            text: String::new(),
        }
    }

    /// Waits until `needle` has been printed `count` times.
    fn until(&mut self, needle: &str, count: usize) {
        let deadline = Instant::now() + EXIT_WAIT;
        while self.text.matches(needle).count() < count {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(line) => self.push(&line),
                Err(_) => panic!("{needle:?} was not printed {count} times:\n{}", self.text),
            }
        }
    }

    /// Everything printed, once the process has ended.
    fn all(mut self) -> String {
        while let Ok(line) = self.lines.recv_timeout(EXIT_WAIT) {
            self.push(&line);
        }
        self.text
    }

    fn push(&mut self, line: &str) {
        self.text.push_str(line);
        self.text.push('\n');
    }
}

#[test]
fn given_preman_run_on_download_then_each_message_prints_before_the_status_line() {
    let ws = Ws::new("Down", DOWNLOAD);

    let output = ws.run(&["run", "payment/Down"]);

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(output.status.code(), Some(0), "{stdout}");
    let messages = stdout.matches("\"text\": \"hello\"").count();
    assert_eq!(messages, 3, "{stdout}");
    let last_message = stdout.rfind("\"text\": \"hello\"").unwrap_or_default();
    let status = stdout.find("✓ OK · 3 messages").expect(&stdout);
    assert!(last_message < status, "{stdout}");
}

#[test]
fn given_preman_run_on_download_then_the_call_is_named_once_above_its_messages() {
    let ws = Ws::new("Down", DOWNLOAD);

    let output = ws.run(&["run", "payment/Down"]);

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(output.status.code(), Some(0), "{stdout}");
    let heading = "payment/Down  →  test.echo.StreamService.Download";
    assert_eq!(stdout.matches(heading).count(), 1, "{stdout}");
    assert_eq!(
        stdout.matches(" · schema proto-file").count(),
        1,
        "{stdout}"
    );
    let named = stdout.find(heading).expect(&stdout);
    let target = stdout.find("target ").expect(&stdout);
    let first_message = stdout.find("\"text\": \"hello\"").expect(&stdout);
    assert!(named < target && target < first_message, "{stdout}");
    assert!(stdout.starts_with(heading), "{stdout}");
}

#[test]
fn given_a_stream_and_the_json_reporter_then_the_report_has_its_messages_and_counts() {
    let ws = Ws::new("Down", DOWNLOAD);
    let report = ws.report();

    let output = ws.run(&[
        "run",
        "payment/Down",
        "-r",
        "json",
        "--reporter-json-export",
        &report,
    ]);

    assert_eq!(output.status.code(), Some(0));
    let json: Value =
        serde_json::from_str(&std::fs::read_to_string(&report).expect("the report")).expect("JSON");
    assert_eq!(json["messages"].as_array().map(Vec::len), Some(3));
    assert_eq!(
        (json["sent"].as_u64(), json["received"].as_u64()),
        (Some(1), Some(3))
    );
    assert_eq!(json["leftOut"].as_u64(), Some(0));
    assert!(json.get("response").is_none(), "{json}");
    assert_eq!(json["trailers"]["x-handled-by"], "test-server");
}

#[cfg(unix)]
#[test]
fn given_ctrl_c_once_then_the_report_is_written_and_exit_is_0() {
    let ws = Ws::new("Forever", FOREVER);
    let report = ws.report();
    let mut child = ws.spawn(&[
        "run",
        "payment/Forever",
        "-r",
        "cli,json",
        "--reporter-json-export",
        &report,
    ]);
    let mut stdout = Printed::of(child.stdout.take());
    stdout.until(TICK, 2);

    interrupt(&child);
    let code = wait(&mut child);

    let stdout = stdout.all();
    assert_eq!(code, Some(0), "{stdout}");
    assert!(stdout.contains("■ CANCELLED · 2 messages"), "{stdout}");
    assert!(
        stdout.contains("the stream was cancelled after 2 messages"),
        "{stdout}"
    );
    let json: Value =
        serde_json::from_str(&std::fs::read_to_string(&report).expect("the report")).expect("JSON");
    assert_eq!(json["status"]["name"], "CANCELLED");
    assert_eq!(json["messages"].as_array().map(Vec::len), Some(2));
}

#[cfg(unix)]
#[test]
fn given_ctrl_c_twice_then_the_process_quits() {
    let ws = Ws::new("Forever", FOREVER);
    // A script that never returns holds the run after the first Ctrl-C cancels the stream.
    let hold = format!(
        "{}scripts:\n  - type: afterResponse\n    language: text/javascript\n    code: |-\n      while (true) {{}}\n",
        FOREVER
    );
    std::fs::write(
        ws.dir
            .path()
            .join("ws/postman/collections/payment/Forever.request.yaml"),
        hold,
    )
    .expect("the request");
    let mut child = ws.spawn(&["run", "payment/Forever", "--timeout-script", "60000"]);
    let mut stdout = Printed::of(child.stdout.take());
    let mut stderr = Printed::of(child.stderr.take());
    stdout.until(TICK, 2);

    interrupt(&child);
    stderr.until(CANCELLING, 1);
    interrupt(&child);
    let code = wait(&mut child);

    let stderr = stderr.all();
    assert_eq!(code, Some(2), "{stderr}");
}
