//! A request's saved examples (plan mock-server, phase 0): where they are read from, their
//! order, a bad file, and that no request list sees them.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use preman_workspace::collections::{RequestEntry, list_requests};
use preman_workspace::discover::require_workspace;
use preman_workspace::examples::{examples_dir, examples_of, write_example};
use preman_workspace::path;
use preman_yaml::Value;
use preman_yaml::value::Map;

/// A request the fixture keeps no example for; `admin/Login` has two.
const BARE: &str = "admin/Denied";
const LOGIN: &str = "admin/Login";

/// A copy of the HTTP fixture workspace under the system temp dir, removed on drop.
struct Copy(PathBuf);

impl Copy {
    fn new() -> Copy {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("preman-examples-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let from = path::resolve(&[env!("CARGO_MANIFEST_DIR"), "../../tests/fixtures/http-ws"]);
        copy_tree(Path::new(&from), &dir);
        Copy(fs::canonicalize(&dir).expect("copy resolves"))
    }

    fn root(&self) -> String {
        self.0.to_string_lossy().into_owned()
    }

    fn requests(&self) -> Vec<RequestEntry> {
        list_requests(&require_workspace(&self.root()).expect("workspace")).expect("requests")
    }

    fn request(&self, path: &str) -> RequestEntry {
        self.requests()
            .into_iter()
            .find(|r| r.path == path)
            .expect("request")
    }

    fn write_example(&self, request: &RequestEntry, file: &str, text: &str) {
        let dir = examples_dir(request);
        fs::create_dir_all(&dir).expect("mkdir");
        fs::write(path::join(&[&dir, file]), text).expect("write");
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("mkdir");
    for entry in fs::read_dir(from).expect("readdir") {
        let entry = entry.expect("entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("type").is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).expect("copy");
        }
    }
}

fn example(name: &str, status: u16, order: Option<u32>) -> String {
    let order = order.map_or(String::new(), |o| format!("order: {o}\n"));
    format!(
        "$kind: http-example\nname: {name}\nrequest:\n  method: POST\n  url: \"{{{{http_url}}}}/login\"\nresponse:\n  statusCode: {status}\n  body:\n    type: json\n    content: '{{}}'\n{order}"
    )
}

#[test]
fn given_request_without_resources_when_examples_of_then_empty() {
    let copy = Copy::new();
    let bare = copy.request(BARE);
    assert!(
        examples_of(Path::new(&copy.root()), &bare)
            .expect("read")
            .is_empty()
    );
}

#[test]
fn given_two_examples_when_examples_of_then_sorted_by_order_then_file() {
    let copy = Copy::new();
    let bare = copy.request(BARE);
    copy.write_example(&bare, "b.example.yaml", &example("B", 200, None));
    copy.write_example(&bare, "a.example.yaml", &example("A", 200, None));
    copy.write_example(
        &bare,
        "Wrong password.example.yaml",
        &example("Wrong password", 401, Some(2000)),
    );
    copy.write_example(
        &bare,
        "Signed in.example.yaml",
        &example("Signed in", 200, Some(1000)),
    );
    copy.write_example(&bare, "notes.txt", "not an example");

    let examples = examples_of(Path::new(&copy.root()), &bare).expect("read");
    let names: Vec<&str> = examples.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["Signed in", "Wrong password", "A", "B"]);
    assert_eq!(
        examples[0].file,
        "postman/collections/admin/.resources/Denied.resources/examples/Signed in.example.yaml"
    );
    assert_eq!(examples[0].request_file, bare.file);
    assert_eq!(examples[0].order, Some(1000.0));
    assert_eq!(examples[0].example["response"]["statusCode"], 200);
}

#[test]
fn given_the_fixture_login_when_examples_of_then_its_two_examples_by_order() {
    let copy = Copy::new();
    let login = copy.request(LOGIN);
    let examples = examples_of(Path::new(&copy.root()), &login).expect("read");
    let shown: Vec<(&str, &serde_json::Value)> = examples
        .iter()
        .map(|e| (e.name.as_str(), &e.example["response"]["statusCode"]))
        .collect();
    assert_eq!(
        shown,
        [
            ("Signed in", &serde_json::json!(200)),
            ("Wrong password", &serde_json::json!(401))
        ]
    );
}

#[test]
fn given_example_without_status_code_when_examples_of_then_error_points_at_field() {
    let copy = Copy::new();
    let bare = copy.request(BARE);
    copy.write_example(
        &bare,
        "Broken.example.yaml",
        "$kind: http-example\nname: Broken\nresponse:\n  statusText: OK\n",
    );

    let error = examples_of(Path::new(&copy.root()), &bare).expect_err("bad file");
    let file = path::join(&[&examples_dir(&bare), "Broken.example.yaml"]);
    assert_eq!(error.message, format!("unexpected shape in {file}"));
    assert_eq!(error.details, ["response.statusCode: Required"]);
    assert_eq!(error.exit_code, preman_errors::Exit::Cli);
    assert_eq!(
        error.location().map(|l| l.file.as_str()),
        Some(file.as_str())
    );
}

#[test]
fn given_examples_under_resources_when_list_requests_then_request_list_unchanged() {
    let copy = Copy::new();
    let before = copy.requests();
    let bare = copy.request(BARE);
    copy.write_example(
        &bare,
        "Signed in.example.yaml",
        &example("Signed in", 200, Some(1000)),
    );

    assert_eq!(copy.requests(), before);
}

fn parts(status: f64) -> Map {
    let mut request = Map::new();
    request.insert("method", Value::Str("POST".into()));
    request.insert("url", Value::Str("{{http_url}}/login".into()));
    let mut body = Map::new();
    body.insert("type", Value::Str("json".into()));
    body.insert("content", Value::Str("{\"token\": \"t-2\"}".into()));
    let mut response = Map::new();
    response.insert("statusCode", Value::Num(status));
    response.insert("body", Value::Map(body));
    let mut parts = Map::new();
    parts.insert("request", Value::Map(request));
    parts.insert("response", Value::Map(response));
    parts
}

#[test]
fn given_a_new_name_when_example_written_then_file_emitted_after_the_others_and_request_untouched()
{
    let copy = Copy::new();
    let root = copy.root();
    let bare = copy.request(BARE);
    let request_before = fs::read(&bare.file_path).expect("request file");
    copy.write_example(
        &bare,
        "Signed in.example.yaml",
        &example("Signed in", 200, Some(1000)),
    );

    let saved = write_example(Path::new(&root), &bare, " Second ", parts(201.0)).expect("saved");

    assert_eq!(saved.name, "Second");
    assert_eq!(
        saved.file,
        "postman/collections/admin/.resources/Denied.resources/examples/Second.example.yaml"
    );
    assert_eq!(saved.order, Some(2000.0));
    let text = fs::read_to_string(path::join(&[&root, &saved.file])).expect("written");
    assert_eq!(
        text,
        "$kind: http-example\nname: Second\nrequest:\n  method: POST\n  url: \"{{http_url}}/login\"\nresponse:\n  statusCode: 201\n  body:\n    type: json\n    content: '{\"token\": \"t-2\"}'\norder: 2000\n"
    );
    assert_eq!(
        fs::read(&bare.file_path).expect("request file"),
        request_before
    );
    let names: Vec<String> = examples_of(Path::new(&root), &bare)
        .expect("read")
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(names, ["Signed in", "Second"]);
}

#[test]
fn given_a_taken_name_when_example_written_then_refused_with_a_free_one() {
    let copy = Copy::new();
    let root = copy.root();
    let bare = copy.request(BARE);
    copy.write_example(
        &bare,
        "Signed in.example.yaml",
        &example("Signed in", 200, Some(1000)),
    );
    let before = fs::read(path::join(&[
        &examples_dir(&bare),
        "Signed in.example.yaml",
    ]))
    .expect("example");

    let error =
        write_example(Path::new(&root), &bare, "signed IN", parts(200.0)).expect_err("taken");

    assert_eq!(
        error.message,
        "admin/Denied already has an example named \"signed IN\""
    );
    assert_eq!(
        error.details,
        ["pick another name, such as \"signed IN 2\""]
    );
    assert_eq!(error.exit_code, preman_errors::Exit::Cli);
    assert_eq!(
        fs::read(path::join(&[
            &examples_dir(&bare),
            "Signed in.example.yaml"
        ]))
        .expect("example"),
        before
    );
}

#[test]
fn given_a_name_that_is_no_file_name_when_example_written_then_refused_and_nothing_written() {
    let copy = Copy::new();
    let root = copy.root();
    let bare = copy.request(BARE);
    for name in ["", ".hidden", "a/b", "why?"] {
        let error = write_example(Path::new(&root), &bare, name, parts(200.0))
            .expect_err("not a file name");
        assert_eq!(error.message, format!("\"{name}\" cannot name an example"));
    }
    let error =
        write_example(Path::new(&root), &bare, "No status", Map::new()).expect_err("no status");
    assert_eq!(error.details, ["response: Required"]);
    assert!(!Path::new(&examples_dir(&bare)).exists());
}
