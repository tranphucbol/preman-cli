//! A request's saved examples (plan mock-server, phase 0): where they are read from, their
//! order, a bad file, and that no request list sees them.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use preman_workspace::collections::{RequestEntry, list_requests};
use preman_workspace::discover::require_workspace;
use preman_workspace::examples::{examples_dir, examples_of};
use preman_workspace::path;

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
    let login = copy.request(LOGIN);
    assert!(
        examples_of(Path::new(&copy.root()), &login)
            .expect("read")
            .is_empty()
    );
}

#[test]
fn given_two_examples_when_examples_of_then_sorted_by_order_then_file() {
    let copy = Copy::new();
    let login = copy.request(LOGIN);
    copy.write_example(&login, "b.example.yaml", &example("B", 200, None));
    copy.write_example(&login, "a.example.yaml", &example("A", 200, None));
    copy.write_example(
        &login,
        "Wrong password.example.yaml",
        &example("Wrong password", 401, Some(2000)),
    );
    copy.write_example(
        &login,
        "Signed in.example.yaml",
        &example("Signed in", 200, Some(1000)),
    );
    copy.write_example(&login, "notes.txt", "not an example");

    let examples = examples_of(Path::new(&copy.root()), &login).expect("read");
    let names: Vec<&str> = examples.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["Signed in", "Wrong password", "A", "B"]);
    assert_eq!(
        examples[0].file,
        "postman/collections/admin/.resources/Login.resources/examples/Signed in.example.yaml"
    );
    assert_eq!(examples[0].request_file, login.file);
    assert_eq!(examples[0].order, Some(1000.0));
    assert_eq!(examples[0].example["response"]["statusCode"], 200);
}

#[test]
fn given_example_without_status_code_when_examples_of_then_error_points_at_field() {
    let copy = Copy::new();
    let login = copy.request(LOGIN);
    copy.write_example(
        &login,
        "Broken.example.yaml",
        "$kind: http-example\nname: Broken\nresponse:\n  statusText: OK\n",
    );

    let error = examples_of(Path::new(&copy.root()), &login).expect_err("bad file");
    let file = path::join(&[&examples_dir(&login), "Broken.example.yaml"]);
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
    let login = copy.request(LOGIN);
    copy.write_example(
        &login,
        "Signed in.example.yaml",
        &example("Signed in", 200, Some(1000)),
    );

    assert_eq!(copy.requests(), before);
}
