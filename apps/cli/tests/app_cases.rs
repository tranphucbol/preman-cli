//! The recorded app cases that need nothing but the binary, run with trycmd on `cargo test`.
//!
//! `rust-anything app replay` stays the CLI's gate (ADR-043): before every case it starts the
//! fixture servers and copies the fixture folders (`files/`) into the case's folder, which trycmd
//! cannot. A case that names a fixture folder, or whose `.effects` shows a request reaching the
//! servers, is left to replay; this test runs the rest.
//!
//! The cases were recorded on macOS and hold its paths and its `preman open` (ADR-047 in
//! `docs/migration/DECISIONS.md`), so the test runs there only.
#![cfg(target_os = "macos")]

use std::path::{Path, PathBuf};

const CASES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/cases");
const FIXTURES: &str = "test/fixtures";
const NOTHING_REACHED: &str = "db\n(nothing reached the servers)\n";
/// The cases were recorded with these unset; picocolors (and the port) colour on any of them.
const COLOR_ENV: &[&str] = &["CI", "FORCE_COLOR", "NO_COLOR"];

fn needs_replay(case: &Path) -> bool {
    let toml = std::fs::read_to_string(case).unwrap_or_default();
    let effects = std::fs::read_to_string(case.with_extension("effects")).unwrap_or_default();
    toml.contains(FIXTURES) || effects != NOTHING_REACHED
}

fn cases() -> Vec<PathBuf> {
    let mut cases: Vec<PathBuf> = std::fs::read_dir(CASES)
        .expect("tests/cases is readable")
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "toml"))
        .collect();
    cases.sort();
    cases
}

#[test]
fn given_the_recorded_cases_when_the_binary_runs_them_then_every_one_matches() {
    let set: Vec<&str> = COLOR_ENV
        .iter()
        .copied()
        .filter(|name| std::env::var_os(name).is_some())
        .collect();
    assert!(
        set.is_empty(),
        "unset {set:?} first: the cases were recorded without them (env -u CI -u FORCE_COLOR -u NO_COLOR cargo test)"
    );
    let cases = cases();
    let runnable: Vec<&PathBuf> = cases.iter().filter(|case| !needs_replay(case)).collect();
    assert!(!runnable.is_empty(), "no case runs without replay");
    let t = trycmd::TestCases::new();
    t.register_bin("preman", trycmd::cargo::cargo_bin!("preman"));
    for case in runnable {
        t.case(case);
    }
}
