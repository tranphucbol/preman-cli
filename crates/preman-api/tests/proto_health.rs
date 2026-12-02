//! Each declared spec says whether it compiles, with `run`'s error and where it points when it
//! does not (record 085), its method count, the requests that read it and its import roots.

mod support;

use preman_api::catalog::build_catalog;
use preman_api::proto_health::{SpecHealth, SpecState};
use preman_api::protos::ProtoCache;
use preman_workspace::path;
use support::clone_ws;

const ECHO: &str = "src/main/proto/echo/echo.proto";
const COMMON: &str = "src/main/proto/echo/common.proto";
const ECHO_METHODS: usize = 2;
const ECHO_READERS: [&str; 3] = ["Deep Echo", "Echo", "Ping"];
/// A field without its `;`: the parser stops at the `}` on line 5.
const BROKEN: &str =
    "syntax = \"proto3\";\npackage test.echo;\nmessage Broken {\n  string text = 1\n}\n";
const BROKEN_LINE: u32 = 5;
const BROKEN_EXCERPT: &str = "}";

fn spec(root: &str, relative: &str) -> String {
    path::join(&[root, relative])
}

fn health_of<'a>(all: &'a [SpecHealth], spec: &str) -> &'a SpecHealth {
    all.iter()
        .find(|health| health.spec == spec)
        .unwrap_or_else(|| panic!("{spec} has no health in {all:?}"))
}

fn readers(health: &SpecHealth) -> Vec<&str> {
    let mut names: Vec<&str> = health
        .used_by
        .iter()
        .map(|user| user.name.as_str())
        .collect();
    names.sort_unstable();
    names
}

#[test]
fn given_the_fixture_when_health_is_asked_then_each_declared_spec_compiles_with_its_readers() {
    let ws = clone_ws();
    let catalog = build_catalog(&ws.root).unwrap();

    let all = ProtoCache::new(&ws.root).health(Some(&catalog)).unwrap();

    assert_eq!(all.len(), 2, "{all:?}");
    let echo = health_of(&all, &spec(&ws.root, ECHO));
    assert_eq!(echo.state, SpecState::Ok);
    assert_eq!(echo.methods, ECHO_METHODS);
    assert_eq!(echo.failure, None);
    assert_eq!(readers(echo), ECHO_READERS);
    let common = health_of(&all, &spec(&ws.root, COMMON));
    assert_eq!(common.state, SpecState::Ok);
    assert_eq!(common.methods, 0);
    assert!(common.used_by.is_empty(), "{:?}", common.used_by);
}

#[test]
fn given_a_spec_when_its_health_is_asked_then_its_import_roots_end_with_the_bundled_protos() {
    let ws = clone_ws();

    let all = ProtoCache::new(&ws.root).health(None).unwrap();

    let roots = &health_of(&all, &spec(&ws.root, ECHO)).import_roots;
    assert!(
        roots
            .iter()
            .any(|root| root.path == spec(&ws.root, "src/main/proto") && !root.bundled),
        "{roots:?}"
    );
    assert!(roots.last().is_some_and(|root| root.bundled), "{roots:?}");
    assert_eq!(
        roots.iter().filter(|root| root.bundled).count(),
        1,
        "{roots:?}"
    );
}

#[test]
fn given_no_catalog_when_health_is_asked_then_no_spec_lists_its_readers() {
    let ws = clone_ws();

    let all = ProtoCache::new(&ws.root).health(None).unwrap();

    assert!(
        all.iter().all(|health| health.used_by.is_empty()),
        "{all:?}"
    );
}

#[test]
fn given_a_spec_that_does_not_parse_when_health_is_asked_then_it_fails_where_run_says() {
    let ws = clone_ws();
    let common = spec(&ws.root, COMMON);
    std::fs::write(&common, BROKEN).unwrap();

    let all = ProtoCache::new(&ws.root).health(None).unwrap();

    let health = health_of(&all, &common);
    assert_eq!(health.state, SpecState::Failed);
    assert_eq!(health.methods, 0);
    let failure = health.failure.as_ref().unwrap();
    assert!(
        failure.message.starts_with(&format!(
            "failed to load {common}: line {BROKEN_LINE}, column "
        )),
        "{failure:?}"
    );
    let location = failure.location.as_ref().unwrap();
    assert_eq!(location.file, common);
    assert_eq!(location.line, Some(BROKEN_LINE));
    assert!(location.column.is_some(), "{location:?}");
    assert!(failure.details.is_empty(), "{failure:?}");
}

#[test]
fn given_a_spec_that_does_not_parse_when_health_is_asked_then_its_place_carries_the_line_text() {
    let ws = clone_ws();
    let common = spec(&ws.root, COMMON);
    std::fs::write(&common, BROKEN).unwrap();

    let all = ProtoCache::new(&ws.root).health(None).unwrap();

    for health in [
        health_of(&all, &common),
        health_of(&all, &spec(&ws.root, ECHO)),
    ] {
        let location = health
            .failure
            .as_ref()
            .and_then(|f| f.location.as_ref())
            .unwrap();
        assert_eq!(
            location.excerpt.as_deref(),
            Some(BROKEN_EXCERPT),
            "{location:?}"
        );
    }
}

#[test]
fn given_a_spec_whose_import_does_not_parse_when_health_is_asked_then_it_points_into_the_import() {
    let ws = clone_ws();
    let common = spec(&ws.root, COMMON);
    std::fs::write(&common, BROKEN).unwrap();

    let all = ProtoCache::new(&ws.root).health(None).unwrap();

    let echo = health_of(&all, &spec(&ws.root, ECHO));
    assert_eq!(echo.state, SpecState::Failed);
    let location = echo
        .failure
        .as_ref()
        .and_then(|f| f.location.as_ref())
        .unwrap();
    assert_eq!(location.file, common);
    assert_eq!(location.line, Some(BROKEN_LINE));
}

#[test]
fn given_a_declared_spec_not_on_disk_when_health_is_asked_then_it_is_missing() {
    let ws = clone_ws();
    let common = spec(&ws.root, COMMON);
    std::fs::remove_file(&common).unwrap();

    let all = ProtoCache::new(&ws.root).health(None).unwrap();

    let health = health_of(&all, &common);
    assert_eq!(health.state, SpecState::Missing);
    assert_eq!(health.failure, None);
}

#[test]
fn given_a_warm_cache_when_a_request_moves_to_another_spec_then_its_reader_follows() {
    let ws = clone_ws();
    let mut cache = ProtoCache::new(&ws.root);
    let catalog = build_catalog(&ws.root).unwrap();
    cache.health(Some(&catalog)).unwrap();
    let ping = path::join(&[&ws.root, "postman/collections/payment/Ping.request.yaml"]);
    let moved = std::fs::read_to_string(&ping)
        .unwrap()
        .replace("echo/echo.proto", "echo/common.proto");
    std::fs::write(&ping, moved).unwrap();
    // The mtime is what the cache keys on; a write in the same tick must still be seen.
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(2);
    std::fs::File::options()
        .write(true)
        .open(&ping)
        .unwrap()
        .set_modified(later)
        .unwrap();

    let all = cache.health(Some(&catalog)).unwrap();

    assert_eq!(readers(health_of(&all, &spec(&ws.root, COMMON))), ["Ping"]);
    assert_eq!(
        readers(health_of(&all, &spec(&ws.root, ECHO))),
        ["Deep Echo", "Echo"]
    );
}
