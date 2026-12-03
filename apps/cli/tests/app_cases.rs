//! The recorded app cases that need nothing but the binary, run with trycmd on `cargo test`.
//!
//! `rust-anything app replay` stays the CLI's gate (ADR-043): before every case it starts the
//! fixture servers and copies the fixture folders (`files/`) into the case's folder, which trycmd
//! cannot. A case that names a fixture folder, or whose `.effects` shows a request reaching the
//! servers, is left to replay; this test runs the rest.
//!
//! A case preman now answers differently on purpose keeps its recording, and
//! `tests/cases/known-diffs/` holds what replaces it (record 085). As `tests/cases/replay.sh` does,
//! this then runs a copy of the cases with those laid over it, so each passes only with its known
//! output.
//!
//! The cases were recorded on macOS and hold its paths and its `preman open` (ADR-047 in
//! `docs/migration/DECISIONS.md`), so the test runs there only.
#![cfg(target_os = "macos")]

use std::path::{Path, PathBuf};

const CASES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/cases");
const KNOWN_DIFFS: &str = "known-diffs";
const FIXTURES: &str = "test/fixtures";
const NOTHING_REACHED: &str = "db\n(nothing reached the servers)\n";
/// The cases were recorded with these unset; picocolors (and the port) colour on any of them.
const COLOR_ENV: &[&str] = &["CI", "FORCE_COLOR", "NO_COLOR"];
const PROFILE_ENV: &str = "PREMAN_PROFILE_DIR";

fn needs_replay(case: &Path) -> bool {
    let toml = std::fs::read_to_string(case).unwrap_or_default();
    let effects = std::fs::read_to_string(case.with_extension("effects")).unwrap_or_default();
    toml.contains(FIXTURES) || effects != NOTHING_REACHED
}

/// `from` copied into `to`, merging into what `to` already holds: a known difference under a
/// case's `.out` folder replaces that one file and leaves the rest of the folder as recorded.
fn copy_over(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("the overlay folder can be made");
    for entry in std::fs::read_dir(from).expect("the cases are readable") {
        let entry = entry.expect("a case entry is readable");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("a case entry has a type").is_dir() {
            copy_over(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).expect("a case file copies");
        }
    }
}

/// Every known difference must still replace a recorded file, and still differ from it.
fn check_known_diffs(known: &Path, recorded: &Path) {
    for entry in std::fs::read_dir(known).expect("known-diffs is readable") {
        let entry = entry.expect("a known difference is readable");
        let original = recorded.join(entry.file_name());
        assert!(
            original.exists(),
            "known-diffs/{} replaces no recorded file",
            entry.path().display()
        );
        if entry
            .file_type()
            .expect("a known difference has a type")
            .is_dir()
        {
            check_known_diffs(&entry.path(), &original);
        } else {
            assert_ne!(
                std::fs::read(entry.path()).ok(),
                std::fs::read(&original).ok(),
                "known-diffs/{} no longer differs from the recording",
                entry.path().display()
            );
        }
    }
}

/// The cases with `known-diffs/` laid over them in a temp copy, or the folder itself when there
/// is nothing to lay over.
fn overlaid() -> (Option<tempfile::TempDir>, PathBuf) {
    let cases = Path::new(CASES);
    let known = cases.join(KNOWN_DIFFS);
    let has_known = std::fs::read_dir(&known).is_ok_and(|mut entries| entries.next().is_some());
    if !has_known {
        return (None, cases.to_path_buf());
    }
    check_known_diffs(&known, cases);
    let overlay = tempfile::Builder::new()
        .prefix("preman-app-cases-")
        .tempdir()
        .expect("a temp folder for the overlay");
    copy_over(cases, overlay.path());
    let _ = std::fs::remove_dir_all(overlay.path().join(KNOWN_DIFFS));
    copy_over(&known, overlay.path());
    let root = overlay.path().to_path_buf();
    (Some(overlay), root)
}

fn cases(root: &Path) -> Vec<PathBuf> {
    let mut cases: Vec<PathBuf> = std::fs::read_dir(root)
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
    let (_overlay, root) = overlaid();
    // `preman run` writes the app's request history into the profile (record 095): a throwaway
    // one, so the test never writes the developer's own.
    let profile = tempfile::tempdir().expect("a temp folder for the profile");
    let cases = cases(&root);
    let runnable: Vec<&PathBuf> = cases.iter().filter(|case| !needs_replay(case)).collect();
    assert!(!runnable.is_empty(), "no case runs without replay");
    let t = trycmd::TestCases::new();
    t.register_bin("preman", trycmd::cargo::cargo_bin!("preman"));
    t.env(PROFILE_ENV, profile.path().display().to_string());
    for case in runnable {
        t.case(case);
    }
}
