#![allow(
    dead_code,
    reason = "each test binary uses a different part of the support module"
)]

//! Fixture workspaces cloned into a temp directory, as `test/helpers.ts` does.

use std::path::Path;

use preman_api::PremanError;
use preman_errors::Exit;
use preman_workspace::path;
use preman_workspace::paths::personal_dir_for;

pub const FIXTURE_WS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/ws");
pub const FIXTURE_HTTP_WS: &str =
    concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/http-ws");
pub const PROTOCOL_FIXTURES: &str =
    concat!(env!("CARGO_MANIFEST_DIR"), "/../preman-protocol/fixtures");

/// A cloned workspace; the clone and its personal directory go when it drops.
pub struct Clone {
    _dir: tempfile::TempDir,
    pub root: String,
}

impl Drop for Clone {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(personal_dir_for(&self.root));
    }
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

pub fn clone_of(fixture: &str) -> Clone {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("ws");
    copy_tree(Path::new(fixture), &root);
    Clone {
        root: root.to_string_lossy().into_owned(),
        _dir: dir,
    }
}

pub fn clone_ws() -> Clone {
    clone_of(FIXTURE_WS)
}

pub const FIXTURE_MOCKS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/mocks");

/// Copies one of `tests/fixtures/mocks` into the clone's `postman/mocks`.
pub fn add_mock(clone: &Clone, name: &str) {
    copy_tree(
        &Path::new(FIXTURE_MOCKS).join(name),
        &Path::new(&clone.root).join("postman/mocks").join(name),
    );
}

/// `<root>/postman/collections/<segments...>`.
pub fn collection_path(root: &str, segments: &[&str]) -> String {
    let mut parts = vec![root, "postman", "collections"];
    parts.extend_from_slice(segments);
    path::join(&parts)
}

pub fn definition_path(root: &str, segments: &[&str]) -> String {
    let mut parts = segments.to_vec();
    parts.extend([".resources", "definition.yaml"]);
    collection_path(root, &parts)
}

pub fn read(file: &str) -> String {
    std::fs::read_to_string(file).unwrap()
}

/// `expectUsageError`: exit code 1 with at least one detail.
pub fn usage<T: std::fmt::Debug>(result: Result<T, PremanError>) -> PremanError {
    let error = result.expect_err("expected a PremanError");
    assert_eq!(error.exit_code, Exit::Cli, "{error:?}");
    assert!(!error.details.is_empty(), "{error:?}");
    error
}
