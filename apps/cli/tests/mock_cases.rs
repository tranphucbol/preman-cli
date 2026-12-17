//! `preman mock` end to end: the built binary against a copy of `tests/fixtures/http-ws` and the
//! examples saved in it. The recorded cases under `tests/cases` are the TypeScript's and stay
//! untouched; the mock is new, so its cases are here.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{Value, json};

const ADMIN: &str = "postman/collections/admin";

/// A copy of the HTTP fixture workspace: `Login` saved twice, `Profile` once, and `Side Login`
/// and `Callback Login` tied on `GET /profile`.
struct Case {
    _dir: tempfile::TempDir,
    root: PathBuf,
    /// The app profile whose history the mock keeps its calls in.
    profile: PathBuf,
}

impl Case {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("a temp dir");
        let root = dir.path().join("ws");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/http-ws");
        copy(&fixture, &root);
        let profile = dir.path().join("profile");
        Self {
            _dir: dir,
            root,
            profile,
        }
    }

    fn example(&self, request: &str, name: &str, body: &str) {
        let dir = self
            .root
            .join(ADMIN)
            .join(format!(".resources/{request}.resources/examples"));
        std::fs::create_dir_all(&dir).expect("the examples dir");
        std::fs::write(
            dir.join(format!("{name}.example.yaml")),
            format!("$kind: http-example\nname: {name}\n{body}"),
        )
        .expect("an example");
    }

    fn preman(&self, args: &[&str]) -> Output {
        self.command(args).output().expect("run preman")
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_preman"));
        command
            .args(args)
            .current_dir(&self.root)
            .env("NO_COLOR", "1")
            .env("PREMAN_PROFILE_DIR", &self.profile)
            .env_remove("FORCE_COLOR")
            .env_remove("PREMAN_HISTORY");
        command
    }
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("a dir");
    for entry in std::fs::read_dir(from).expect("the fixture").flatten() {
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).expect("a file");
        }
    }
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn given_examples_when_mock_routes_then_table_and_conflict_printed() {
    let case = Case::new();
    let output = case.preman(&["mock", "routes", "-e", "QC"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let canonical = case.root.canonicalize().expect("the workspace exists");
    let root = canonical.to_string_lossy();
    assert_eq!(
        stdout(&output),
        format!(
            "workspace {root}

routes
  POST   /login             admin/Login (http-request)           Signed in       200
  POST   /login             admin/Login (http-request)           Wrong password  401
  GET    /profile?tab=main  admin/Profile (http-request)         Main tab        200
  GET    /profile           admin/Side Login (http-request)      Side            200
  GET    /profile           admin/Callback Login (http-request)  Callback        200

conflict  GET /profile
  admin/Side Login (http-request)      Side
  admin/Callback Login (http-request)  Callback
"
        )
    );
}

#[test]
fn given_examples_when_mock_routes_json_then_routes_and_conflicts_listed() {
    let case = Case::new();
    let output = case.preman(&["mock", "routes", "-e", "QC", "--json"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let table: Value = serde_json::from_str(&stdout(&output)).expect("JSON");
    assert_eq!(table["routes"].as_array().map(Vec::len), Some(4));
    assert_eq!(
        table["routes"][0]["examples"][1],
        json!({
            "name": "Wrong password",
            "status": 401,
            "file": format!("{ADMIN}/.resources/Login.resources/examples/Wrong password.example.yaml"),
        })
    );
    assert_eq!(
        table["conflicts"],
        json!([{
            "method": "GET",
            "path": "/profile",
            "candidates": [
                { "request": "admin/Side Login (http-request)", "example": "Side" },
                { "request": "admin/Callback Login (http-request)", "example": "Callback" },
            ],
        }])
    );
}

#[test]
fn given_a_selector_when_mock_routes_then_only_its_examples() {
    let case = Case::new();
    let output = case.preman(&["mock", "routes", "admin/Login", "-e", "QC", "--json"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let table: Value = serde_json::from_str(&stdout(&output)).expect("JSON");
    assert_eq!(table["routes"].as_array().map(Vec::len), Some(1));
    assert_eq!(table["conflicts"], json!([]));
}

#[test]
fn given_ambiguous_selector_when_mock_then_exit_1_with_candidates() {
    let case = Case::new();
    let output = case.preman(&["mock", "routes", "ogin", "-e", "QC"]);
    assert_eq!(output.status.code(), Some(1));
    let printed = stderr(&output);
    assert!(printed.contains("\"ogin\" is ambiguous"), "{printed}");
    assert!(printed.contains("candidates:"), "{printed}");
    assert!(
        printed.contains("admin/Side Login (http-request)"),
        "{printed}"
    );
}

#[test]
fn given_example_without_status_code_when_mock_routes_then_exit_1_naming_the_field() {
    let case = Case::new();
    case.example("Denied", "Broken", "response:\n  statusText: OK\n");
    let output = case.preman(&["mock", "routes", "-e", "QC"]);
    assert_eq!(output.status.code(), Some(1));
    let printed = stderr(&output);
    assert!(printed.contains("Broken.example.yaml"), "{printed}");
    assert!(
        printed.contains("response.statusCode: Required"),
        "{printed}"
    );
}

#[test]
fn given_busy_port_when_mock_then_exit_2() {
    let case = Case::new();
    let taken = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = taken.local_addr().expect("its address").port().to_string();
    let output = case.preman(&["mock", "-e", "QC", "--port", &port]);
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    let printed = stderr(&output);
    assert!(
        printed.contains(&format!("port {port} is in use")),
        "{printed}"
    );
    assert!(
        printed.contains("pick another with --port, or --port auto"),
        "{printed}"
    );
}

#[test]
fn given_bad_flag_when_mock_then_exit_1() {
    let case = Case::new();
    for (flag, value) in [
        ("--port", "70000"),
        ("--host", "nowhere"),
        ("--delay", "soon"),
        ("--unmatched", "42"),
    ] {
        let output = case.preman(&["mock", "-e", "QC", flag, value]);
        assert_eq!(output.status.code(), Some(1), "{flag}: {}", stderr(&output));
        assert!(
            stderr(&output).contains(&format!("invalid {flag} \"{value}\"")),
            "{}",
            stderr(&output)
        );
    }
}

#[cfg(unix)]
mod running {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpStream;
    use std::process::{Child, Command, Stdio};
    use std::sync::mpsc::{Receiver, channel};
    use std::time::Duration;

    use serde_json::Value;

    use super::{ADMIN, Case, stderr, stdout};

    const WAIT: Duration = Duration::from_secs(10);
    const START_LINE: &str = "listening on http://";

    /// `preman mock` running in the background on a copy of the fixture.
    struct Running {
        child: Child,
        address: String,
        stdout: Receiver<String>,
        stderr: Receiver<String>,
        start_line: String,
    }

    fn lines(stream: impl Read + Send + 'static) -> Receiver<String> {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stream).lines() {
                let Ok(line) = line else { return };
                if tx.send(line).is_err() {
                    return;
                }
            }
        });
        rx
    }

    impl Running {
        fn start(case: &Case, args: &[&str]) -> Running {
            Self::start_with(case, args, &[])
        }

        fn start_with(case: &Case, args: &[&str], vars: &[(&str, &str)]) -> Running {
            let mut child = case
                .command(&[])
                .arg("mock")
                .args(args)
                .envs(vars.iter().copied())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("start preman mock");
            let stdout = lines(child.stdout.take().expect("stdout"));
            let stderr = lines(child.stderr.take().expect("stderr"));
            let mut seen = Vec::new();
            let start_line = loop {
                match stderr.recv_timeout(WAIT) {
                    Ok(line) if line.starts_with(START_LINE) => break line,
                    Ok(line) => seen.push(line),
                    Err(_) => {
                        let _ = child.kill();
                        panic!("no start line; stderr: {seen:?}");
                    }
                }
            };
            let address = start_line[START_LINE.len()..]
                .split(' ')
                .next()
                .expect("an address")
                .to_string();
            Running {
                child,
                address,
                stdout,
                stderr,
                start_line,
            }
        }

        fn send(&self, raw: &str) -> (u16, Vec<(String, String)>, String) {
            let mut stream = TcpStream::connect(&self.address).expect("connect");
            stream.set_read_timeout(Some(WAIT)).expect("a timeout");
            stream.write_all(raw.as_bytes()).expect("write");
            let mut bytes = Vec::new();
            let _ = stream.read_to_end(&mut bytes);
            let text = String::from_utf8_lossy(&bytes).into_owned();
            let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
            let mut head = head.lines();
            let status = head
                .next()
                .and_then(|line| line.split(' ').nth(1))
                .and_then(|code| code.parse().ok())
                .unwrap_or(0);
            let headers = head
                .filter_map(|line| line.split_once(':'))
                .map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_string()))
                .collect();
            (status, headers, body.to_string())
        }

        fn call(&self, method: &str, path: &str) -> (u16, Vec<(String, String)>, String) {
            self.send(&format!(
                "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
            ))
        }

        fn line(&self) -> String {
            self.stdout.recv_timeout(WAIT).expect("a call line")
        }

        fn stderr_until(&self, wanted: &str) -> String {
            loop {
                let line = self.stderr.recv_timeout(WAIT).expect("a stderr line");
                if line.contains(wanted) {
                    return line;
                }
            }
        }

        /// Ctrl-C, then the exit code.
        fn interrupt(mut self) -> Option<i32> {
            let pid = self.child.id().to_string();
            let sent = Command::new("kill")
                .args(["-INT", &pid])
                .status()
                .expect("kill");
            assert!(sent.success());
            self.child.wait().expect("preman exits").code()
        }
    }

    fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
        headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    #[test]
    fn given_running_mock_when_post_login_then_example_body_and_line_printed() {
        let case = Case::new();
        let mock = Running::start(&case, &["-e", "QC"]);
        assert!(
            mock.start_line.ends_with("(4 routes, 1 conflict)"),
            "{}",
            mock.start_line
        );
        let (status, headers, body) = mock.call("POST", "/login");
        assert_eq!(status, 200);
        assert_eq!(body, r#"{"token":"t-1"}"#);
        assert_eq!(header(&headers, "x-preman-mock"), Some("example"));
        assert_eq!(
            header(&headers, "x-preman-mock-route"),
            Some(
                "postman/collections/admin/.resources/Login.resources/examples/Signed%20in.example.yaml"
            )
        );
        let line = mock.line();
        assert!(
            line.ends_with("  POST   /login  200  Login › Signed in"),
            "{line}"
        );
        assert_eq!(mock.interrupt(), Some(0));
    }

    #[test]
    fn given_running_mock_when_unknown_path_then_404_no_match() {
        let case = Case::new();
        let mock = Running::start(&case, &["-e", "QC"]);
        let (status, headers, body) = mock.call("DELETE", "/login");
        assert_eq!(status, 404);
        assert_eq!(header(&headers, "x-preman-mock"), Some("no-match"));
        let body: Value = serde_json::from_str(&body).expect("JSON");
        assert_eq!(body["near"][0]["method"], "POST");
        assert_eq!(body["near"][0]["path"], "/login");
        assert!(mock.line().ends_with("DELETE /login  404  no route"));
        let (status, headers, _) = mock.call("GET", "/profile");
        assert_eq!(status, 500);
        assert_eq!(header(&headers, "x-preman-mock"), Some("ambiguous"));
        assert!(
            mock.line()
                .contains("ambiguous: admin/Side Login (http-request)")
        );
        assert_eq!(mock.interrupt(), Some(0));
    }

    #[test]
    fn given_unmatched_200_when_unknown_path_then_200() {
        let case = Case::new();
        let body = case.root.join("ok.json");
        std::fs::write(&body, r#"{"ok":true}"#).expect("a body file");
        let body = body.to_string_lossy().into_owned();
        let mock = Running::start(
            &case,
            &["-e", "QC", "--unmatched", "200", "--unmatched-body", &body],
        );
        let (status, headers, answer) = mock.call("POST", "/hooks/payment");
        assert_eq!(status, 200);
        assert_eq!(answer, r#"{"ok":true}"#);
        assert_eq!(header(&headers, "x-preman-mock"), Some("unmatched-answer"));
        assert_eq!(header(&headers, "content-type"), Some("application/json"));
        assert!(
            mock.line()
                .ends_with("POST   /hooks/payment  200  unmatched answer")
        );
        assert_eq!(mock.interrupt(), Some(0));
    }

    #[test]
    fn given_json_flag_when_call_then_ndjson_line() {
        let case = Case::new();
        let mock = Running::start(&case, &["-e", "QC", "--json"]);
        mock.call("POST", "/login?debug=1");
        let call: Value = serde_json::from_str(&mock.line()).expect("one JSON object");
        assert_eq!(call["id"], 1);
        assert_eq!(call["method"], "POST");
        assert_eq!(call["path"], "/login");
        assert_eq!(call["query"], "debug=1");
        assert_eq!(call["status"], 200);
        assert_eq!(call["answer"]["kind"], "example");
        assert_eq!(call["answer"]["name"], "Signed in");
        assert_eq!(
            call["answer"]["requestFile"],
            format!("{ADMIN}/Login.request.yaml")
        );
        assert_eq!(mock.interrupt(), Some(0));
    }

    #[test]
    fn given_ctrl_c_when_running_then_exit_0() {
        let case = Case::new();
        let mock = Running::start(&case, &["-e", "QC", "--port", "auto"]);
        assert_eq!(mock.interrupt(), Some(0));
    }

    #[test]
    fn given_example_added_when_running_then_routes_reloaded() {
        let case = Case::new();
        let mock = Running::start(&case, &["-e", "QC"]);
        assert_eq!(mock.call("GET", "/denied").0, 404);
        mock.line();
        case.example(
            "Denied",
            "Forbidden",
            "request:\n  method: GET\n  url: \"{{http_url}}/denied\"\nresponse:\n  statusCode: 403\n",
        );
        let reloaded = mock.stderr_until("routes reloaded");
        assert!(reloaded.contains("(5 routes, 1 conflict)"), "{reloaded}");
        assert_eq!(mock.call("GET", "/denied").0, 403);
        assert_eq!(mock.interrupt(), Some(0));
    }

    /// The calls `preman mock calls --json` lists from the case's history.
    fn kept(case: &Case) -> Vec<Value> {
        let output = case.preman(&["mock", "calls", "--json"]);
        assert_eq!(output.status.code(), Some(0), "{}", super::stderr(&output));
        let listed: Value = serde_json::from_slice(&output.stdout).expect("JSON");
        listed["calls"].as_array().expect("calls").clone()
    }

    #[test]
    fn given_kept_calls_when_mock_calls_then_listed() {
        let case = Case::new();
        let mock = Running::start(&case, &["-e", "QC"]);
        mock.call("POST", "/login");
        mock.call("DELETE", "/login");
        mock.line();
        mock.line();
        assert_eq!(mock.interrupt(), Some(0));
        let output = case.preman(&["mock", "calls"]);
        assert_eq!(output.status.code(), Some(0), "{}", super::stderr(&output));
        let printed = super::stdout(&output);
        let lines: Vec<&str> = printed.lines().collect();
        assert_eq!(lines.len(), 2, "{printed}");
        assert!(lines[0].starts_with("1  "), "{printed}");
        assert!(
            lines[0].ends_with("  POST   /login  200  Login › Signed in"),
            "{printed}"
        );
        assert!(
            lines[1].ends_with("  DELETE /login  404  no route"),
            "{printed}"
        );
        let calls = kept(&case);
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0]["answer"], "example");
        assert_eq!(calls[0]["example"], "Signed in");
        assert_eq!(calls[1]["answer"], "noMatch");
        assert_eq!(calls[0]["session"], calls[1]["session"]);
        let output = case.preman(&["mock", "calls", "--limit", "1", "--json"]);
        let listed: Value = serde_json::from_slice(&output.stdout).expect("JSON");
        assert_eq!(listed["calls"][0]["method"], "DELETE");
    }

    #[test]
    fn given_kept_call_when_as_command_then_curl_printed() {
        let case = Case::new();
        let mock = Running::start(&case, &["-e", "QC"]);
        let body = r#"{"user":"a b"}"#;
        mock.send(&format!(
            "POST /login?debug=1 HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: application/json\r\nX-Trace: t-9\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ));
        mock.line();
        assert_eq!(mock.interrupt(), Some(0));
        let output = case.preman(&["mock", "calls", "1", "--as-command"]);
        assert_eq!(output.status.code(), Some(0), "{}", super::stderr(&output));
        assert_eq!(
            super::stdout(&output),
            "curl -X POST -H 'content-type: application/json' -H 'x-trace: t-9' --data-raw '{\"user\":\"a b\"}' 'http://localhost/login?debug=1'\n"
        );
        let output = case.preman(&["mock", "calls", "1"]);
        let printed = super::stdout(&output);
        assert!(printed.starts_with("call 1  "), "{printed}");
        assert!(printed.contains("\nPOST /login?debug=1\n"), "{printed}");
        assert!(printed.contains("\n  x-trace: t-9\n"), "{printed}");
        assert!(
            printed.ends_with("body  14 bytes\n{\"user\":\"a b\"}\n"),
            "{printed}"
        );
        let missing = case.preman(&["mock", "calls", "99"]);
        assert_eq!(missing.status.code(), Some(1));
        assert!(super::stderr(&missing).contains("mock call 99 is not kept"));
    }

    #[test]
    fn given_history_off_when_mock_then_calls_not_kept() {
        let case = Case::new();
        let mock = Running::start_with(&case, &["-e", "QC"], &[("PREMAN_HISTORY", "off")]);
        mock.call("POST", "/login");
        mock.line();
        let journal = mock.call("GET", "/__preman/calls");
        let journal: Value = serde_json::from_str(&journal.2).expect("JSON");
        assert_eq!(journal["calls"].as_array().map(Vec::len), Some(1));
        assert_eq!(mock.interrupt(), Some(0));
        assert!(kept(&case).is_empty());
    }

    #[test]
    fn given_follow_when_call_kept_then_printed() {
        let case = Case::new();
        let mock = Running::start(&case, &["-e", "QC"]);
        mock.call("POST", "/login");
        mock.line();
        let mut follower = case
            .command(&["mock", "calls", "--follow"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start the follower");
        let followed = lines(follower.stdout.take().expect("stdout"));
        let first = followed.recv_timeout(WAIT).expect("the kept call");
        assert!(
            first.ends_with("POST   /login  200  Login › Signed in"),
            "{first}"
        );
        mock.call("DELETE", "/login");
        let next = followed.recv_timeout(WAIT).expect("the new call");
        assert!(next.starts_with("2  "), "{next}");
        assert!(next.ends_with("DELETE /login  404  no route"), "{next}");
        let _ = follower.kill();
        let _ = follower.wait();
        assert_eq!(mock.interrupt(), Some(0));
    }

    #[test]
    fn given_post_response_script_when_webhook_arrives_then_journal_test_passes() {
        let case = Case::new();
        std::fs::write(
            case.root.join(ADMIN).join("Payment Hook.request.yaml"),
            r#"$kind: http-request
name: Payment Hook
url: "{{mock_url}}/hooks/payment"
method: POST
body:
  type: json
  content: '{"paid":true}'
auth:
  type: noauth
scripts:
  - type: afterResponse
    language: text/javascript
    code: |-
      const res = await pm.sendRequest(`${pm.environment.get("mock_url")}/__preman/calls?path=/hooks/payment&wait=5000`);

      pm.test("the mock received the webhook", function () {
        pm.expect(res.json().calls.length).to.equal(1);
        pm.expect(res.json().calls[0].body).to.equal('{"paid":true}');
      });
order: 1000
"#,
        )
        .expect("a request");
        case.example(
            "Payment Hook",
            "Paid",
            "request:\n  method: POST\n  url: \"{{mock_url}}/hooks/payment\"\nresponse:\n  statusCode: 200\n  body:\n    type: json\n    content: '{\"ok\":true}'\n",
        );
        let mock = Running::start(&case, &["-e", "QC"]);
        std::fs::write(
            case.root.join("postman/environments/QC.environment.yaml"),
            format!(
                "name: QC\nvalues:\n  - key: http_url\n    value: ''\n  - key: mock_url\n    value: http://{}\n",
                mock.address
            ),
        )
        .expect("the environment");
        let output = case.preman(&["run", "admin/Payment Hook", "-e", "QC"]);
        let printed = super::stdout(&output);
        assert_eq!(
            output.status.code(),
            Some(0),
            "{printed}{}",
            super::stderr(&output)
        );
        assert!(
            printed.contains("the mock received the webhook"),
            "{printed}"
        );
        let line = mock.line();
        assert!(
            line.ends_with("POST   /hooks/payment  200  Payment Hook › Paid"),
            "{line}"
        );
        assert_eq!(mock.interrupt(), Some(0));
    }

    #[test]
    fn given_save_example_flag_when_run_then_response_kept_and_mock_answers_with_it() {
        let case = Case::new();
        std::fs::write(
            case.root.join(ADMIN).join("Payment Hook.request.yaml"),
            "$kind: http-request\nname: Payment Hook\nurl: \"{{mock_url}}/hooks/payment\"\nmethod: POST\nbody:\n  type: json\n  content: '{\"paid\":true}'\nauth:\n  type: noauth\norder: 1000\n",
        )
        .expect("a request");
        case.example(
            "Payment Hook",
            "Paid",
            "request:\n  method: POST\n  url: \"{{mock_url}}/hooks/payment\"\nresponse:\n  statusCode: 202\n  headers:\n    x-trace: t-7\n  body:\n    type: json\n    content: '{\"ok\":true}'\norder: 1000\n",
        );
        let request_file = case.root.join(ADMIN).join("Payment Hook.request.yaml");
        let request_before = std::fs::read(&request_file).expect("the request");
        let mock = Running::start(&case, &["-e", "QC"]);
        std::fs::write(
            case.root.join("postman/environments/QC.environment.yaml"),
            format!(
                "name: QC\nvalues:\n  - key: http_url\n    value: ''\n  - key: mock_url\n    value: http://{}\n",
                mock.address
            ),
        )
        .expect("the environment");
        let output = case.preman(&[
            "run",
            "admin/Payment Hook",
            "-e",
            "QC",
            "--save-example",
            "Accepted",
        ]);
        assert_eq!(output.status.code(), Some(0), "{}", super::stderr(&output));
        assert!(
            super::stderr(&output).contains("saved example Accepted"),
            "{}",
            super::stderr(&output)
        );
        let saved = case
            .root
            .join(ADMIN)
            .join(".resources/Payment Hook.resources/examples/Accepted.example.yaml");
        assert_eq!(
            std::fs::read_to_string(&saved).expect("the new example"),
            "$kind: http-example\nname: Accepted\nrequest:\n  method: POST\n  url: \"{{mock_url}}/hooks/payment\"\n  body:\n    type: json\n    content: '{\"paid\":true}'\nresponse:\n  statusCode: 202\n  statusText: Accepted\n  headers:\n    x-trace: t-7\n    content-type: application/json\n  body:\n    type: json\n    content: '{\"ok\":true}'\norder: 2000\n"
        );
        assert_eq!(
            std::fs::read(&request_file).expect("the request"),
            request_before
        );

        let again = case.preman(&[
            "run",
            "admin/Payment Hook",
            "-e",
            "QC",
            "--save-example",
            "Accepted",
        ]);
        assert_eq!(again.status.code(), Some(1));
        assert!(
            super::stderr(&again).contains("pick another name, such as \"Accepted 2\""),
            "{}",
            super::stderr(&again)
        );

        let named = "POST /hooks/payment HTTP/1.1\r\nhost: localhost\r\nx-mock-response-name: Accepted\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let (status, headers, body) = loop {
            let (status, headers, body) = mock.send(named);
            let routed = headers.iter().any(|(key, value)| {
                key == "x-preman-mock-route" && value.ends_with("Accepted.example.yaml")
            });
            if routed || std::time::Instant::now() > deadline {
                break (status, headers, body);
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        };
        assert_eq!(status, 202, "{headers:?} {body}");
        assert_eq!(body, "{\"ok\":true}");
        assert_eq!(mock.interrupt(), Some(0));
    }

    #[test]
    fn given_code_mock_when_running_then_script_answers_and_its_lines_print_under_the_call() {
        let case = Case::new();
        let mock = Running::start(&case, &["cart-api", "--port", "auto"]);
        assert!(
            mock.start_line
                .ends_with("(code mock cart-api, scenario default, 3 endpoints)"),
            "{}",
            mock.start_line
        );
        let body = r#"{"sku":"A1"}"#;
        let (status, headers, answer) = mock.send(&format!(
            "POST /cart/items HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ));
        assert_eq!((status, answer.as_str()), (201, r#"{"items":1}"#));
        assert_eq!(header(&headers, "x-preman-mock"), Some("script"));
        let line = mock.line();
        assert!(
            line.ends_with("  POST   /cart/items  201  cart-api › default"),
            "{line}"
        );
        assert_eq!(
            mock.line(),
            r#"          state   pm.state set "cart" (shared)"#
        );
        assert_eq!(mock.line(), "          log     added A1");
        assert_eq!(mock.interrupt(), Some(0));
    }

    #[test]
    fn given_scenario_flag_when_code_mock_runs_then_calls_without_header_get_it() {
        let case = Case::new();
        let mock = Running::start(
            &case,
            &["cart-api", "--port", "auto", "--scenario", "flaky"],
        );
        let (status, headers, body) = mock.call("GET", "/cart");
        assert_eq!(status, 503);
        assert_eq!(header(&headers, "x-preman-mock-scenario"), Some("flaky"));
        let body: Value = serde_json::from_str(&body).expect("JSON");
        assert_eq!(body["scenario"], "flaky");
        let line = mock.line();
        assert!(
            line.ends_with("  GET    /cart  503  cart-api › flaky, error 503"),
            "{line}"
        );
        assert_eq!(mock.interrupt(), Some(0));
    }

    fn add_item(mock: &Running, sku: &str) -> u16 {
        let body = format!(r#"{{"sku":"{sku}"}}"#);
        mock.send(&format!(
            "POST /cart/items HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ))
        .0
    }

    #[test]
    fn given_code_mock_state_when_restarted_then_it_starts_where_it_stopped() {
        let case = Case::new();
        let mock = Running::start(&case, &["cart-api", "--port", "auto"]);
        assert_eq!(add_item(&mock, "A1"), 201);
        assert_eq!(mock.interrupt(), Some(0));

        let listed = case.preman(&["mock", "state", "cart-api"]);
        assert_eq!(listed.status.code(), Some(0), "{}", stderr(&listed));
        let text = stdout(&listed);
        assert!(text.contains("cart-api  pm.state\n  shared\n"), "{text}");
        assert!(
            text.contains(r#"    cart  [{"sku":"A1","qty":1}]  22 B, "#),
            "{text}"
        );
        assert!(text.contains(", POST /cart/items\n"), "{text}");

        let again = Running::start(&case, &["cart-api", "--port", "auto"]);
        let (status, _, body) = again.call("GET", "/cart");
        assert_eq!(
            (status, body.as_str()),
            (200, r#"{"items":[{"sku":"A1","qty":1}]}"#)
        );
        assert_eq!(again.interrupt(), Some(0));
    }

    #[test]
    fn given_kept_state_when_delete_and_clear_then_values_go() {
        let case = Case::new();
        let mock = Running::start(&case, &["cart-api", "--port", "auto"]);
        assert_eq!(add_item(&mock, "A1"), 201);
        assert_eq!(mock.call("POST", "/checkout").0, 200);
        assert_eq!(mock.interrupt(), Some(0));

        let deleted = case.preman(&["mock", "state", "cart-api", "delete", "orders"]);
        assert_eq!(deleted.status.code(), Some(0), "{}", stderr(&deleted));
        assert_eq!(
            stderr(&deleted),
            "deleted \"orders\" from cart-api (shared)\n"
        );
        let missing = case.preman(&["mock", "state", "cart-api", "delete", "orders"]);
        assert_eq!(missing.status.code(), Some(1));
        assert!(
            stderr(&missing).contains("mock \"cart-api\" keeps no \"orders\" in session shared"),
            "{}",
            stderr(&missing)
        );
        let cleared = case.preman(&["mock", "state", "cart-api", "clear"]);
        assert_eq!(
            stderr(&cleared),
            "cleared every session of cart-api: 1 value\n"
        );
        let json = case.preman(&["mock", "state", "cart-api", "--json"]);
        assert_eq!(stdout(&json).trim(), "[]");
    }

    #[test]
    fn given_history_off_when_code_mock_runs_then_state_is_not_kept() {
        let case = Case::new();
        let mock = Running::start_with(
            &case,
            &["cart-api", "--port", "auto"],
            &[("PREMAN_HISTORY", "off")],
        );
        assert_eq!(add_item(&mock, "A1"), 201);
        assert_eq!(mock.interrupt(), Some(0));
        let listed = case.preman(&["mock", "state", "cart-api"]);
        assert!(
            stdout(&listed).contains("  nothing kept"),
            "{}",
            stdout(&listed)
        );
    }
}

#[test]
fn given_state_without_a_mock_name_when_mock_state_then_exit_1_with_usage() {
    let case = Case::new();
    let output = case.preman(&["mock", "state"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("preman mock state takes a mock name"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn given_scenario_flag_without_a_code_mock_when_mock_then_exit_1() {
    let case = Case::new();
    let output = case.preman(&["mock", "--scenario", "slow"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output)
            .contains("--scenario is for a code mock: preman mock <mock> --scenario <value>"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn given_code_mock_needing_node_when_mock_then_exit_1_naming_the_require() {
    let case = Case::new();
    copy(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/mocks/node-only"),
        &case.root.join("postman/mocks/node-only"),
    );
    let output = case.preman(&["mock", "node-only", "--port", "auto"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains(
            r#"mock "node-only" needs Node: require("fs") at postman/mocks/node-only/default.js:2"#
        ),
        "{}",
        stderr(&output)
    );
}

#[test]
fn given_code_mocks_when_mock_list_then_runnable_and_node_only_are_told_apart() {
    let case = Case::new();
    copy(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/mocks/node-only"),
        &case.root.join("postman/mocks/node-only"),
    );
    let output = case.preman(&["mock", "list"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let canonical = case.root.canonicalize().expect("the workspace exists");
    let root = canonical.to_string_lossy();
    assert_eq!(
        stdout(&output),
        format!(
            "workspace {root}

code mocks
  cart-api   Cart API   3 endpoints, scenarios default, slow, flaky  postman/mocks/cart-api
  node-only  Node only  needs Node: require(\"fs\") at postman/mocks/node-only/default.js:2  postman/mocks/node-only
"
        )
    );
}

#[test]
fn given_code_mock_when_mock_list_json_then_manifest_fields_and_scenarios_listed() {
    let case = Case::new();
    let output = case.preman(&["mock", "list", "--json"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let report: Value = serde_json::from_str(&stdout(&output)).expect("JSON");
    let cart = &report["mocks"][0];
    assert_eq!(cart["name"], "cart-api");
    assert_eq!(cart["title"], "Cart API");
    assert_eq!(cart["enableSession"], true);
    assert_eq!(cart["needsNode"], json!([]));
    assert_eq!(
        cart["scenarios"][2],
        json!({
            "name": "flaky",
            "path": "./flaky.js",
            "file": "postman/mocks/cart-api/flaky.js",
            "default": false,
            "conditions": { "error": { "status_code": 503 } },
            "missing": false
        })
    );
}

#[test]
fn given_code_mock_when_mock_endpoints_then_comments_listed_with_lines() {
    let case = Case::new();
    let output = case.preman(&["mock", "endpoints", "Cart API"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let canonical = case.root.canonicalize().expect("the workspace exists");
    let root = canonical.to_string_lossy();
    assert_eq!(
        stdout(&output),
        format!(
            "workspace {root}

cart-api  postman/mocks/cart-api/default.js
  POST   /cart/items  line 15
  GET    /cart        line 27
  POST   /checkout    line 32
"
        )
    );
}

#[test]
fn given_unknown_mock_when_mock_endpoints_then_exit_1_naming_the_mocks() {
    let case = Case::new();
    let output = case.preman(&["mock", "endpoints", "nope"]);
    assert_eq!(output.status.code(), Some(1));
    let text = stderr(&output);
    assert!(text.contains("no code mock named \"nope\""), "{text}");
    assert!(text.contains("code mocks: cart-api"), "{text}");
}
