//! The mock's budgets that are a function call (`docs/performance.md`): building the route table
//! from a thousand saved examples, and matching a call against a thousand routes.
//!
//! As in `crates/preman-api/tests/perf.rs`, the clock cases are skipped when
//! `PREMAN_SKIP_PERF=1`, which CI sets, and in a debug build: run them with
//! `cargo test --release -p preman-mock --test perf`.

#![cfg(feature = "engine")]

use std::fmt::Write as _;
use std::path::Path;
use std::time::{Duration, Instant};

use preman_mock::{CallHead, Match, build_routes, match_call};
use preman_workspace::collections::{RequestEntry, list_requests};
use preman_workspace::discover::require_workspace;

const ROUTES: usize = 1000;
const BUILD_BUDGET: Duration = Duration::from_millis(100);
const MATCH_P50_BUDGET: Duration = Duration::from_micros(50);
/// One call per route, then again: enough samples for a steady median.
const MATCH_ROUNDS: usize = 2;
const ATTEMPTS: usize = 3;
const SKIP_ENV_VAR: &str = "PREMAN_SKIP_PERF";
const FOLDER: &str = "postman/collections/admin/perf";
/// Every tenth route ends in a variable, so the matcher walks wildcards as well as literals.
const WILDCARD_EVERY: usize = 10;

fn skipped() -> bool {
    if std::env::var(SKIP_ENV_VAR).as_deref() == Ok("1") {
        eprintln!("skipped: {SKIP_ENV_VAR}=1");
        return true;
    }
    if cfg!(debug_assertions) {
        eprintln!("skipped: a debug build; run `cargo test --release -p preman-mock --test perf`");
        return true;
    }
    false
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

const SERVICES: usize = 25;

/// The route of request `i` as saved, and a call it answers.
fn path_of(i: usize) -> String {
    let route = format!("/service-{}/item-{i}", i % SERVICES);
    if i.is_multiple_of(WILDCARD_EVERY) {
        format!("{route}/{{{{id}}}}")
    } else {
        route
    }
}

fn call_of(i: usize) -> String {
    path_of(i).replace("{{id}}", "42")
}

/// The HTTP fixture with a thousand more requests, each with one saved example on its own route.
fn workspace() -> (tempfile::TempDir, String, Vec<RequestEntry>) {
    let dir = tempfile::tempdir().expect("a temp dir");
    copy(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/http-ws"),
        dir.path(),
    );
    let folder = dir.path().join(FOLDER);
    for i in 0..ROUTES {
        let name = format!("Route {i:04}");
        let mut request = String::new();
        let _ = write!(
            request,
            "$kind: http-request\nname: {name}\nurl: \"{{{{http_url}}}}{}\"\nmethod: GET\norder: {i}\n",
            path_of(i)
        );
        std::fs::create_dir_all(&folder).expect("the folder");
        std::fs::write(folder.join(format!("{name}.request.yaml")), request).expect("a request");
        let examples = folder.join(format!(".resources/{name}.resources/examples"));
        std::fs::create_dir_all(&examples).expect("the examples dir");
        std::fs::write(
            examples.join("Found.example.yaml"),
            format!(
                "$kind: http-example\nname: Found\nrequest:\n  method: GET\n  url: \"{{{{http_url}}}}{}\"\nresponse:\n  statusCode: 200\n  body:\n    type: json\n    content: '{{\"n\":{i}}}'\n",
                path_of(i)
            ),
        )
        .expect("an example");
    }
    let root = dir.path().to_string_lossy().into_owned();
    let requests =
        list_requests(&require_workspace(&root).expect("the workspace")).expect("listed");
    (dir, root, requests)
}

#[test]
fn given_a_thousand_examples_when_routes_built_then_within_budget() {
    if skipped() {
        return;
    }
    let (_dir, root, requests) = workspace();
    let resolve = |_: &RequestEntry, _: &str| None;
    let build = || build_routes(Path::new(&root), &requests, &resolve).expect("routes");
    assert!(
        build().routes.len() > ROUTES,
        "the fixture's routes and ours"
    );

    let best = (0..ATTEMPTS)
        .map(|_| {
            let started = Instant::now();
            build();
            started.elapsed()
        })
        .min()
        .expect("attempts");
    eprintln!("build_routes, {ROUTES} examples: {best:?}");
    assert!(best <= BUILD_BUDGET, "{best:?} over {BUILD_BUDGET:?}");
}

#[test]
fn given_a_thousand_routes_when_calls_matched_then_the_median_within_budget() {
    if skipped() {
        return;
    }
    let (_dir, root, requests) = workspace();
    let table = build_routes(Path::new(&root), &requests, &|_, _| None).expect("routes");
    let paths: Vec<String> = (0..ROUTES).map(call_of).collect();
    let headers = [];
    let call = |path: &str| {
        match_call(
            &table,
            &CallHead {
                method: "GET",
                path,
                query: "",
                headers: &headers,
                body: &[],
            },
        )
    };
    for path in &paths {
        assert!(
            matches!(call(path), Match::Example { .. }),
            "{path} has its own example"
        );
    }

    let mut taken: Vec<Duration> = (0..MATCH_ROUNDS)
        .flat_map(|_| paths.iter())
        .map(|path| {
            let started = Instant::now();
            let found = call(path);
            let took = started.elapsed();
            std::hint::black_box(found);
            took
        })
        .collect();
    taken.sort();
    let p50 = taken[taken.len() / 2];
    eprintln!("match_call against {ROUTES} routes: p50 {p50:?}");
    assert!(p50 <= MATCH_P50_BUDGET, "{p50:?} over {MATCH_P50_BUDGET:?}");
}
