//! Postman's code mocks (record 126, phase 0): what is read from a mock folder, Postman's
//! scenario normalisation, and that reading never writes.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use preman_workspace::discover::require_workspace;
use preman_workspace::mocks::{CodeMock, MockListing, MockProblemKind, code_mocks};
use preman_workspace::path;

const CART: &str = "cart-api";

/// A copy of the HTTP fixture workspace under the system temp dir, removed on drop.
struct Copy(PathBuf);

impl Copy {
    fn new() -> Copy {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("preman-mocks-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let from = path::resolve(&[env!("CARGO_MANIFEST_DIR"), "../../tests/fixtures/http-ws"]);
        copy_tree(Path::new(&from), &dir);
        Copy(fs::canonicalize(&dir).expect("copy resolves"))
    }

    fn root(&self) -> String {
        self.0.to_string_lossy().into_owned()
    }

    fn write(&self, relative: &str, text: &str) {
        let full = self.0.join(relative);
        fs::create_dir_all(full.parent().expect("a parent")).expect("mkdir");
        fs::write(full, text).expect("write");
    }

    /// One of the mocks in `tests/fixtures/mocks`, which `http-ws` does not carry so that
    /// `preman lint` on it reads as it was recorded.
    fn add_mock(&self, name: &str) {
        let from = path::resolve(&[
            env!("CARGO_MANIFEST_DIR"),
            "../../tests/fixtures/mocks",
            name,
        ]);
        copy_tree(Path::new(&from), &self.0.join("postman/mocks").join(name));
    }

    fn listing(&self) -> MockListing {
        code_mocks(&require_workspace(&self.root()).expect("workspace")).expect("mocks")
    }

    fn mock(&self, name: &str) -> CodeMock {
        self.listing()
            .mocks
            .into_iter()
            .find(|m| m.name == name)
            .expect("the mock is listed")
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("mkdir");
    for entry in fs::read_dir(from).expect("read fixture") {
        let entry = entry.expect("entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("type").is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).expect("copy");
        }
    }
}

fn snapshot(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).expect("read") {
        let entry = entry.expect("entry");
        if entry.file_type().expect("type").is_dir() {
            out.extend(snapshot(&entry.path()));
        } else {
            out.push((entry.path(), fs::read(entry.path()).expect("read file")));
        }
    }
    out.sort();
    out
}

#[test]
fn given_mock_folder_when_listed_then_default_scenario_and_endpoints_are_read() {
    let copy = Copy::new();
    let mock = copy.mock(CART);
    assert_eq!(mock.title, "Cart API");
    assert_eq!(mock.key, "0b6f2a8e-5d3c-4f7a-9a51-2e8c1d4b7f60");
    assert_eq!(mock.folder, "postman/mocks/cart-api");
    assert_eq!(mock.manifest, "postman/mocks/cart-api/config.yaml");
    assert!(mock.enable_session);
    assert_eq!(mock.port, None);
    let names: Vec<_> = mock.scenarios.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["default", "slow", "flaky"]);
    assert_eq!(
        mock.default_scenario().file,
        "postman/mocks/cart-api/default.js"
    );
    assert_eq!(
        mock.scenario("slow").expect("slow").conditions,
        serde_json::json!({ "latency": { "delay_ms": 300 } })
    );
    let endpoints: Vec<_> = mock
        .endpoints
        .iter()
        .map(|e| format!("{} {} {}", e.method, e.path, e.line))
        .collect();
    assert_eq!(
        endpoints,
        ["POST /cart/items 15", "GET /cart 27", "POST /checkout 32"]
    );
    assert!(mock.warnings.is_empty(), "{:?}", mock.warnings);
    assert!(!mock.dependency);
}

#[test]
fn given_no_scenarios_when_listed_then_default_points_at_default_js() {
    let copy = Copy::new();
    copy.write("postman/mocks/bare/config.yaml", "name: Bare\n");
    copy.write("postman/mocks/bare/default.js", "// @endpoint GET /ping\n");
    let mock = copy.mock("bare");
    assert_eq!(mock.key, "postman/mocks/bare");
    assert_eq!(mock.scenarios.len(), 1);
    let scenario = &mock.scenarios[0];
    assert_eq!(
        (
            scenario.name.as_str(),
            scenario.path.as_str(),
            scenario.default
        ),
        ("default", "./default.js", true)
    );
    assert!(!scenario.missing);
    assert!(!mock.enable_session);
    assert_eq!(mock.endpoints.len(), 1);
}

#[test]
fn given_repeated_scenario_name_when_listed_then_second_is_dropped_with_warning() {
    let copy = Copy::new();
    copy.write(
        "postman/mocks/twice/config.yaml",
        "name: Twice\nscenarios:\n  - name: default\n  - name: slow\n  - name: slow\n    \
         path: ./other.js\n  - path: ./nameless.js\n",
    );
    copy.write("postman/mocks/twice/default.js", "");
    copy.write("postman/mocks/twice/slow.js", "");
    let mock = copy.mock("twice");
    let scenarios: Vec<_> = mock
        .scenarios
        .iter()
        .map(|s| (s.name.as_str(), s.path.as_str(), s.default))
        .collect();
    assert_eq!(
        scenarios,
        [
            ("default", "./default.js", true),
            ("slow", "./slow.js", false)
        ]
    );
    assert_eq!(
        mock.warnings,
        ["Scenario name should be unique for a mock. \"slow\" is listed twice"]
    );
}

#[test]
fn given_default_flag_on_a_later_scenario_when_listed_then_it_is_the_only_default() {
    let copy = Copy::new();
    copy.write(
        "postman/mocks/flagged/config.yaml",
        "name: Flagged\nscenarios:\n  - name: first\n  - name: second\n    default: true\n  \
         - name: third\n    default: true\n",
    );
    let mock = copy.mock("flagged");
    let defaults: Vec<_> = mock
        .scenarios
        .iter()
        .map(|s| (s.default, s.path.as_str()))
        .collect();
    assert_eq!(
        defaults,
        [
            (false, "./first.js"),
            (true, "./default.js"),
            (false, "./third.js")
        ]
    );
    assert!(mock.scenarios.iter().all(|s| s.missing));
    assert_eq!(mock.warnings.len(), 3, "{:?}", mock.warnings);
}

#[test]
fn given_mock_without_id_when_listed_then_file_is_not_written() {
    let copy = Copy::new();
    copy.write("postman/mocks/bare/config.yaml", "name: Bare\n");
    let before = snapshot(&copy.0);
    let listing = copy.listing();
    assert!(
        listing
            .mocks
            .iter()
            .any(|m| m.name == "bare" && m.id.is_none())
    );
    assert_eq!(snapshot(&copy.0), before);
}

#[test]
fn given_legacy_flat_mock_when_listed_then_lint_warns_and_mock_is_not_listed() {
    let copy = Copy::new();
    copy.write("postman/mocks/orders.mock.json", "{\"name\":\"Orders\"}");
    copy.write("postman/mocks/orders.mock.js", "");
    copy.write("postman/mocks/old/mock.json", "{\"name\":\"Old\"}");
    let listing = copy.listing();
    assert!(
        !listing
            .mocks
            .iter()
            .any(|m| m.title == "Orders" || m.title == "Old")
    );
    let legacy: Vec<_> = listing
        .problems
        .iter()
        .filter(|p| p.kind == MockProblemKind::Legacy)
        .map(|p| p.file.as_str())
        .collect();
    assert_eq!(
        legacy,
        ["postman/mocks/old", "postman/mocks/orders.mock.json"]
    );
}

#[test]
fn given_manifest_without_name_when_listed_then_problem_names_the_file() {
    let copy = Copy::new();
    copy.write("postman/mocks/nameless/config.yml", "slug: nameless\n");
    let listing = copy.listing();
    assert!(!listing.mocks.iter().any(|m| m.name == "nameless"));
    let problem = listing
        .problems
        .iter()
        .find(|p| p.kind == MockProblemKind::Manifest)
        .expect("a manifest problem");
    assert_eq!(problem.file, "postman/mocks/nameless/config.yml");
    assert_eq!(
        problem.message,
        "the manifest names no mock: `name` is missing"
    );
}

#[test]
fn given_require_fs_when_listed_then_requires_name_it_with_line() {
    let copy = Copy::new();
    copy.add_mock("node-only");
    let mock = copy.mock("node-only");
    let requires: Vec<_> = mock
        .requires
        .iter()
        .map(|r| format!("{} {}:{}", r.module, r.file, r.line))
        .collect();
    assert_eq!(
        requires,
        [
            "http postman/mocks/node-only/default.js:1",
            "fs postman/mocks/node-only/default.js:2"
        ]
    );
}

#[test]
fn given_dependency_mock_when_listed_then_it_is_read_only() {
    let copy = Copy::new();
    copy.write(
        "postman/.dependencies/mocks/acme/payments/config.yaml",
        "name: Payments\nslug: payments\nport: 4600\norigin: [api.acme.test]\n\
         overrides:\n  bypass:\n    GET /health: { use: upstream }\n",
    );
    copy.write("postman/.dependencies/mocks/acme/payments/default.js", "");
    copy.add_mock("node-only");
    let listing = copy.listing();
    let names: Vec<_> = listing.mocks.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, [CART, "node-only", "payments"]);
    let mock = copy.mock("payments");
    assert!(mock.dependency);
    assert_eq!(mock.port, Some(4600));
    assert_eq!(mock.folder, "postman/.dependencies/mocks/acme/payments");
    assert_eq!(mock.ignored, ["overrides.bypass", "origin"]);
}

#[test]
fn given_scenario_path_outside_the_workspace_when_listed_then_it_is_missing() {
    let copy = Copy::new();
    copy.write(
        "postman/mocks/escape/config.yaml",
        "name: Escape\nscenarios:\n  - name: default\n    path: ../../../../outside.js\n",
    );
    let mock = copy.mock("escape");
    assert!(mock.scenarios[0].missing);
    assert!(
        mock.warnings[0].contains("outside the workspace"),
        "{:?}",
        mock.warnings
    );
}
