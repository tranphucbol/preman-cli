//! `preman mock` end to end: the built binary against a copy of `tests/fixtures/http-ws` with
//! examples written into it. The recorded cases under `tests/cases` are the TypeScript's and stay
//! untouched; the mock is new, so its cases are here.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{Value, json};

const ADMIN: &str = "postman/collections/admin";

/// A copy of the HTTP fixture workspace with the examples phase 5 adds to it.
struct Case {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl Case {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("a temp dir");
        let root = dir.path().join("ws");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/http-ws");
        copy(&fixture, &root);
        let case = Self { _dir: dir, root };
        case.example(
            "Login",
            "Signed in",
            "request:\n  method: POST\n  url: \"{{http_url}}/login\"\nresponse:\n  statusCode: 200\n  body:\n    type: json\n    content: '{\"token\":\"t-1\"}'\norder: 1000\n",
        );
        case.example(
            "Login",
            "Wrong password",
            "request:\n  method: POST\n  url: \"{{http_url}}/login\"\nresponse:\n  statusCode: 401\norder: 2000\n",
        );
        case.example(
            "Profile",
            "Main tab",
            "request:\n  method: GET\n  url: \"{{http_url}}/profile?tab=main\"\nresponse:\n  statusCode: 200\n",
        );
        case.example(
            "Side Login",
            "Side",
            "request:\n  method: GET\n  url: \"{{http_url}}/profile\"\nresponse:\n  statusCode: 200\n",
        );
        case.example(
            "Callback Login",
            "Callback",
            "request:\n  method: GET\n  url: \"{{http_url}}/profile\"\nresponse:\n  statusCode: 200\n",
        );
        case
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
        Command::new(env!("CARGO_BIN_EXE_preman"))
            .args(args)
            .current_dir(&self.root)
            .env("NO_COLOR", "1")
            .env_remove("FORCE_COLOR")
            .output()
            .expect("run preman")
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
