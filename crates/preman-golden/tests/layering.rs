//! The engine never depends on a front end (ADR-066): no crate under `crates/` may depend, in any
//! dependency table, on `preman-protocol` (the window's contract) or on a package under `apps/`.
//! `preman-protocol` itself may depend on the engine: it re-exports `preman-runner`'s run events.

use std::path::Path;
use std::process::Command;

use serde_json::Value;

/// The front-end contract every engine crate stays clear of.
const PROTOCOL: &str = "preman-protocol";

fn metadata() -> Value {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| env!("CARGO").to_owned());
    let output = Command::new(cargo)
        .args([
            "metadata",
            "--format-version",
            "1",
            "--no-deps",
            "--offline",
        ])
        .current_dir(preman_golden::root())
        .output()
        .expect("cargo metadata runs");
    assert!(
        output.status.success(),
        "cargo metadata failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("cargo metadata prints JSON")
}

/// `crates/...` or `apps/...` for a path under the checkout, `None` for anything else.
fn area(path: &Path, root: &Path) -> Option<String> {
    let relative = path.strip_prefix(root).ok()?;
    relative
        .components()
        .next()
        .map(|first| first.as_os_str().to_string_lossy().into_owned())
}

#[test]
fn given_the_workspace_when_its_dependencies_are_read_then_no_engine_crate_depends_on_a_front_end()
{
    let root = preman_golden::root();
    let metadata = metadata();
    let packages = metadata["packages"].as_array().expect("packages");
    let apps: Vec<&str> = packages
        .iter()
        .filter(|package| {
            area(
                Path::new(package["manifest_path"].as_str().unwrap_or_default()),
                root,
            )
            .as_deref()
                == Some("apps")
        })
        .filter_map(|package| package["name"].as_str())
        .collect();
    assert!(
        apps.contains(&"preman"),
        "apps/cli is a workspace member: {apps:?}"
    );

    let mut violations = Vec::new();
    let mut checked = 0;
    for package in packages {
        let manifest = Path::new(package["manifest_path"].as_str().unwrap_or_default());
        if area(manifest, root).as_deref() != Some("crates") {
            continue;
        }
        checked += 1;
        let name = package["name"].as_str().unwrap_or_default();
        for dependency in package["dependencies"].as_array().into_iter().flatten() {
            let target = dependency["name"].as_str().unwrap_or_default();
            let in_apps = dependency["path"]
                .as_str()
                .is_some_and(|path| area(Path::new(path), root).as_deref() == Some("apps"));
            if target == PROTOCOL || apps.contains(&target) || in_apps {
                let kind = dependency["kind"].as_str().unwrap_or("normal");
                violations.push(format!("{name} -> {target} ({kind})"));
            }
        }
    }
    assert!(checked > 10, "found only {checked} crates under crates/");
    assert!(
        violations.is_empty(),
        "crates under crates/ depend on a front end:\n  {}",
        violations.join("\n  ")
    );
}

/// The mock reads examples and variables, and parses JSON bodies as preman does, and nothing else
/// of the engine (record 122): a mock that reached the runner or a transport would answer with
/// what preman sends, not what was saved.
const MOCK: &str = "preman-mock";
const MOCK_ENGINE_DEPENDENCIES: [&str; 4] = [
    "preman-errors",
    "preman-json",
    "preman-vars",
    "preman-workspace",
];

#[test]
fn given_the_mock_crate_when_its_dependencies_are_read_then_it_reaches_only_workspace_vars_and_errors()
 {
    let metadata = metadata();
    let packages = metadata["packages"].as_array().expect("packages");
    let mock = packages
        .iter()
        .find(|package| package["name"] == MOCK)
        .expect("preman-mock is a workspace member");
    let mut engine: Vec<&str> = mock["dependencies"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|dependency| dependency["kind"].is_null())
        .filter_map(|dependency| dependency["name"].as_str())
        .filter(|name| name.starts_with("preman-"))
        .collect();
    engine.sort_unstable();
    assert_eq!(engine, MOCK_ENGINE_DEPENDENCIES);
}

/// A code mock's runtime (record 126) answers from the mock's script on preman's own listener
/// and sandbox; reaching the runner or a transport would let a mock send requests of its own.
const MOCK_JS: &str = "preman-mock-js";
const MOCK_JS_DEPENDENCIES: [&str; 4] = [
    "preman-errors",
    "preman-mock",
    "preman-scripts",
    "preman-workspace",
];

#[test]
fn given_the_code_mock_crate_when_its_dependencies_are_read_then_it_reaches_only_the_listener_and_sandbox()
 {
    let metadata = metadata();
    let packages = metadata["packages"].as_array().expect("packages");
    let mock = packages
        .iter()
        .find(|package| package["name"] == MOCK_JS)
        .expect("preman-mock-js is a workspace member");
    let mut engine: Vec<&str> = mock["dependencies"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|dependency| dependency["kind"].is_null())
        .filter_map(|dependency| dependency["name"].as_str())
        .filter(|name| name.starts_with("preman-"))
        .collect();
    engine.sort_unstable();
    assert_eq!(engine, MOCK_JS_DEPENDENCIES);
}

/// The fake servers are test support: they answer what a test scripted, so a shipped binary or
/// an engine crate that reached one would carry a server nobody asked for.
const FAKES: [&str; 2] = ["preman-grpc-fake", "preman-kafka-fake"];

#[test]
fn given_the_fake_servers_when_dependencies_are_read_then_only_tests_depend_on_them() {
    let metadata = metadata();
    let packages = metadata["packages"].as_array().expect("packages");
    for fake in FAKES {
        assert!(
            packages.iter().any(|package| package["name"] == fake),
            "{fake} is a workspace member"
        );
    }
    let shipped: Vec<String> = packages
        .iter()
        .flat_map(|package| {
            package["dependencies"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|dependency| dependency["kind"] != "dev")
                .filter_map(|dependency| dependency["name"].as_str())
                .filter(|name| FAKES.contains(name))
                .map(move |name| format!("{} -> {name}", package["name"]))
        })
        .collect();
    assert_eq!(shipped, Vec::<String>::new());
}
