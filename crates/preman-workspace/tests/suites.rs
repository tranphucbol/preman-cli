//! The Vitest suites over `workspace/`, ported (ADR-028): `test/workspace.test.ts`,
//! `test/groups.test.ts` (less `aggregateTests`, which is the runner's), the `resolveAuth` half of
//! `test/inherit.test.ts` (the chain half is `scripts/`'s), `test/files.test.ts`, and the three
//! cases of `test/bundled-protos.test.ts` that load no proto. Same names, same fixtures.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use preman_workspace::atomic::{
    bundled_proto_root, installed_proto_roots, with_bundled_proto_root,
};
use preman_workspace::collections::{
    RequestEntry, RunTarget, entry_at, list_groups, list_requests, resolve_request,
    resolve_selector, target_label, target_labels, target_path,
};
use preman_workspace::definitions::{GroupDefinition, GroupKind};
use preman_workspace::discover::{Workspace, find_workspace, require_workspace};
use preman_workspace::environments::{
    find_environment, list_environments, load_environment, load_globals, save_environment_values,
};
use preman_workspace::files::{FileReader, ScriptLevel, ScriptOrigin, resolve_auth};
use preman_workspace::links::{
    DEFAULT_SHARED_PROTO_ROOT, canonical_shared_path, own_checkout_path, resolve_shared_path,
};
use preman_workspace::path;
use preman_workspace::resources::{
    declared_include_dirs, derive_include_dirs, load_resources, load_resources_file,
};
use preman_yaml::Value;
use preman_yaml::value::Map;

// ---- helpers.ts -------------------------------------------------------------------------------

fn fixtures(name: &str) -> String {
    path::resolve(&[env!("CARGO_MANIFEST_DIR"), "../../tests/fixtures", name])
}

fn fixture_ws() -> String {
    fixtures("ws")
}

fn fixture_workspace() -> Workspace {
    require_workspace(&fixture_ws()).expect("the fixture workspace")
}

fn join(parts: &[&str]) -> String {
    path::join(parts)
}

/// A directory under the system temp dir, removed on drop: `mkdtempSync` plus its cleanup.
struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> TempDir {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("{prefix}{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp dir");
        TempDir(fs::canonicalize(&dir).expect("temp dir resolves"))
    }

    fn path(&self) -> String {
        self.0.to_string_lossy().into_owned()
    }
}

impl Drop for TempDir {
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

/// `cloneFixtureWorkspace`.
struct Clone {
    _dir: TempDir,
    root: String,
    workspace: Workspace,
}

fn clone_fixture_workspace() -> Clone {
    let dir = TempDir::new("preman-clone-");
    let root = join(&[&dir.path(), "ws"]);
    copy_tree(Path::new(&fixture_ws()), Path::new(&root));
    let workspace = require_workspace(&root).expect("the clone");
    Clone {
        _dir: dir,
        root,
        workspace,
    }
}

fn collection_path(root: &str, segments: &[&str]) -> String {
    let mut parts = vec![root, "postman/collections"];
    parts.extend_from_slice(segments);
    join(&parts)
}

fn definition_path(root: &str, segments: &[&str]) -> String {
    let mut parts = segments.to_vec();
    parts.push(".resources/definition.yaml");
    collection_path(root, &parts)
}

fn paths(requests: &[RequestEntry]) -> Vec<&str> {
    requests.iter().map(|r| r.path.as_str()).collect()
}

// ---- workspace.test.ts: discover --------------------------------------------------------------

#[test]
fn given_nested_directory_when_find_workspace_then_walks_up_to_postman_root() {
    let ws = find_workspace(&join(&[
        &fixture_ws(),
        "postman/collections/payment/nested",
    ]))
    .expect("found");
    assert_eq!(ws.root, fixture_ws());
    assert_eq!(ws.postman_dir, join(&[&fixture_ws(), "postman"]));
}

#[test]
fn given_directory_without_postman_when_require_workspace_then_throws_preman_error() {
    let empty = TempDir::new("preman-empty-");
    assert_eq!(find_workspace(&empty.path()), None);
    let error = require_workspace(&empty.path()).expect_err("no workspace");
    assert!(error.message.starts_with("no Postman workspace found in "));
}

// ---- workspace.test.ts: resources -------------------------------------------------------------

#[test]
fn given_fixture_resources_when_loaded_then_resolves_specs_and_include_dirs() {
    let resources = load_resources(&fixture_workspace()).expect("resources");
    assert_eq!(
        resources.workspace_id.as_deref(),
        Some("11111111-2222-3333-4444-555555555555")
    );
    assert!(
        resources
            .specs
            .contains(&join(&[&fixture_ws(), "src/main/proto/echo/echo.proto"]))
    );
    assert!(
        resources
            .include_dirs
            .contains(&join(&[&fixture_ws(), "src/main/proto"]))
    );
}

#[test]
fn given_non_proto_spec_declared_when_loaded_then_it_is_neither_a_spec_nor_an_include_dir() {
    let cloned = clone_fixture_workspace();
    let file = join(&[&cloned.root, ".postman/resources.yaml"]);
    let text = fs::read_to_string(&file).expect("read");
    fs::write(
        &file,
        format!("{}\n    - ../docs/service-openapi.yaml\n", text.trim_end()),
    )
    .expect("write");

    let resources = load_resources(&require_workspace(&cloned.root).expect("ws")).expect("load");

    assert!(resources.specs.iter().all(|spec| spec.ends_with(".proto")));
    assert!(
        !resources
            .include_dirs
            .contains(&join(&[&cloned.root, "docs"]))
    );
}

#[test]
fn given_spec_paths_when_deriving_include_dirs_then_proto_roots_come_first() {
    let root = "/repo";
    let dirs = derive_include_dirs(
        &[
            join(&[root, "src/main/proto/asset/a.proto"]),
            join(&[root, "src/test/proto/echo.proto"]),
        ],
        root,
        DEFAULT_SHARED_PROTO_ROOT,
        None,
    );
    let proto_roots: Vec<&String> = dirs.iter().filter(|d| d.ends_with("/proto")).collect();
    assert_eq!(
        dirs[..proto_roots.len()].iter().collect::<Vec<_>>(),
        proto_roots
    );
    assert_eq!(
        proto_roots,
        [
            &join(&[root, "src/main/proto"]),
            &join(&[root, "src/test/proto"])
        ]
    );
    assert!(
        dirs.iter()
            .all(|d| d == root || d.starts_with(&format!("{root}/")))
    );
}

#[test]
fn given_spec_under_shared_link_when_deriving_include_dirs_then_walks_up_to_the_link() {
    let shared = "/shared";
    let dirs = derive_include_dirs(
        &[join(&[shared, "zas-spec/api/zas/admin/admin.proto"])],
        "/repo",
        shared,
        None,
    );
    assert_eq!(
        dirs,
        [
            join(&[shared, "zas-spec"]),
            join(&[shared, "zas-spec/api"]),
            join(&[shared, "zas-spec/api/zas"]),
            join(&[shared, "zas-spec/api/zas/admin"]),
        ]
    );
    assert!(!dirs.contains(&shared.to_string()));
}

#[test]
fn given_spec_outside_workspace_and_shared_root_when_deriving_include_dirs_then_only_its_own_directory()
 {
    let dirs = derive_include_dirs(
        &[join(&["/elsewhere", "zas-spec/api/zas/admin/admin.proto"])],
        "/repo",
        "/shared",
        None,
    );
    assert_eq!(dirs, [join(&["/elsewhere", "zas-spec/api/zas/admin"])]);
}

// ---- workspace.test.ts: shared links ----------------------------------------------------------

const LOCAL: &str = "/opt/protos";

fn on_link() -> String {
    join(&[LOCAL, "zas-spec", "api/zas/admin/admin.proto"])
}

fn canonical() -> String {
    join(&[
        DEFAULT_SHARED_PROTO_ROOT,
        "zas-spec",
        "api/zas/admin/admin.proto",
    ])
}

#[test]
fn given_a_resolved_path_on_a_link_when_made_canonical_then_it_is_written_with_the_default_root() {
    assert_eq!(
        canonical_shared_path(&on_link(), LOCAL, None),
        Some(canonical())
    );
}

#[test]
fn given_a_path_outside_the_shared_root_when_made_canonical_then_it_is_not_on_a_link() {
    assert_eq!(
        canonical_shared_path("/repos/zas-spec/api/zas/admin/admin.proto", LOCAL, None),
        None
    );
}

#[test]
fn given_the_shared_root_itself_when_made_canonical_then_it_is_not_on_a_link() {
    assert_eq!(canonical_shared_path(LOCAL, LOCAL, None), None);
}

#[test]
fn given_a_canonical_path_when_resolved_and_made_canonical_again_then_it_round_trips() {
    assert_eq!(resolve_shared_path(&canonical(), LOCAL), on_link());
    assert_eq!(
        canonical_shared_path(&resolve_shared_path(&canonical(), LOCAL), LOCAL, None),
        Some(canonical())
    );
}

#[test]
fn given_the_default_root_when_made_canonical_then_the_path_is_unchanged() {
    assert_eq!(
        canonical_shared_path(&canonical(), DEFAULT_SHARED_PROTO_ROOT, None),
        Some(canonical())
    );
}

// ---- workspace.test.ts: the own checkout ------------------------------------------------------

const CHECKOUT: &str = "/Users/bob/work/refund-core";
const REST: &str = "api/acquiring_refund/v1/refund.proto";

fn declared() -> String {
    join(&[LOCAL, "refund-core", REST])
}

#[test]
fn given_a_link_name_matching_the_checkout_when_resolved_then_it_reads_from_the_checkout() {
    assert_eq!(
        own_checkout_path(&declared(), LOCAL, CHECKOUT),
        Some(join(&[CHECKOUT, REST]))
    );
}

#[test]
fn given_a_link_name_not_matching_the_checkout_when_resolved_then_it_is_not_on_the_checkout() {
    assert_eq!(
        own_checkout_path(&declared(), LOCAL, &format!("{CHECKOUT}-fix")),
        None
    );
    assert_eq!(
        own_checkout_path(
            &join(&[LOCAL, "refund-core-clients", "payment.proto"]),
            LOCAL,
            CHECKOUT
        ),
        None
    );
}

#[test]
fn given_the_shared_root_itself_when_resolved_against_a_checkout_then_it_is_undefined() {
    assert_eq!(own_checkout_path(LOCAL, LOCAL, CHECKOUT), None);
    assert_eq!(
        own_checkout_path("/repos/refund-core/api/refund.proto", LOCAL, CHECKOUT),
        None
    );
}

#[test]
fn given_a_checkout_path_when_made_canonical_then_it_is_written_with_the_default_root() {
    assert_eq!(
        canonical_shared_path(&join(&[CHECKOUT, REST]), LOCAL, Some(CHECKOUT)),
        Some(join(&[DEFAULT_SHARED_PROTO_ROOT, "refund-core", REST]))
    );
}

#[test]
fn given_a_checkout_path_when_resolved_and_made_canonical_again_then_it_round_trips() {
    let canonical = join(&[DEFAULT_SHARED_PROTO_ROOT, "refund-core", REST]);
    let read = own_checkout_path(&resolve_shared_path(&canonical, LOCAL), LOCAL, CHECKOUT);
    assert_eq!(read, Some(join(&[CHECKOUT, REST])));
    assert_eq!(
        canonical_shared_path(read.as_deref().unwrap_or(""), LOCAL, Some(CHECKOUT)),
        Some(canonical)
    );
}

#[test]
fn given_a_path_under_neither_root_when_made_canonical_then_it_is_not_on_a_link() {
    assert_eq!(
        canonical_shared_path("/repos/zas-spec/api/admin.proto", LOCAL, Some(CHECKOUT)),
        None
    );
    assert_eq!(canonical_shared_path(CHECKOUT, LOCAL, Some(CHECKOUT)), None);
}

#[test]
fn given_a_spec_under_the_checkout_but_outside_the_workspace_when_deriving_include_dirs_then_it_climbs_to_the_checkout()
 {
    let workspace = join(&[CHECKOUT, "tools/workspace"]);
    let dirs = derive_include_dirs(
        &[join(&[CHECKOUT, "pkg/client/paylater/payment.proto"])],
        &workspace,
        LOCAL,
        Some(CHECKOUT),
    );
    assert_eq!(
        dirs,
        [
            CHECKOUT.to_string(),
            join(&[CHECKOUT, "pkg"]),
            join(&[CHECKOUT, "pkg/client"]),
            join(&[CHECKOUT, "pkg/client/paylater"]),
        ]
    );
}

#[test]
fn given_no_checkout_when_deriving_include_dirs_then_the_boundaries_are_unchanged() {
    let spec = join(&["/elsewhere", "zas-spec/api/zas/admin/admin.proto"]);
    let own = [join(&["/elsewhere", "zas-spec/api/zas/admin"])];
    assert_eq!(
        derive_include_dirs(std::slice::from_ref(&spec), "/repo", LOCAL, None),
        own
    );
    assert_eq!(
        derive_include_dirs(&[spec], "/repo", LOCAL, Some(CHECKOUT)),
        own
    );
}

// ---- workspace.test.ts: collections -----------------------------------------------------------

const FIXTURE_PATHS: [&str; 5] = [
    "payment/Ping",
    "payment/Echo",
    "payment/Legacy Http",
    "payment/Descriptor Only",
    "payment/nested/Deep Echo",
];

fn requests() -> Vec<RequestEntry> {
    list_requests(&fixture_workspace()).expect("requests")
}

fn entry_of(path: &str) -> RequestEntry {
    requests()
        .into_iter()
        .find(|r| r.path == path)
        .unwrap_or_else(|| panic!("fixture has no request at {path}"))
}

#[test]
fn given_fixture_collections_when_listed_then_sorted_by_folder_then_order() {
    assert_eq!(paths(&requests()), FIXTURE_PATHS);
}

#[test]
fn given_nested_request_when_listed_then_carries_folder_and_kind() {
    let all = requests();
    let deep = all.iter().find(|r| r.name == "Deep Echo").expect("deep");
    assert_eq!(deep.folders, ["nested"]);
    assert_eq!(deep.collection, "payment");
    assert_eq!(deep.kind, "grpc-request");
    let legacy = all
        .iter()
        .find(|r| r.name == "Legacy Http")
        .expect("legacy");
    assert_eq!(legacy.kind, "websocket-request");
}

#[test]
fn given_selector_when_resolving_then_prefers_exact_over_fuzzy() {
    let all = requests();
    let matched = |selector: &str| resolve_request(&all, selector).matched.map(|m| m.path);
    assert_eq!(matched("Echo").as_deref(), Some("payment/Echo"));
    assert_eq!(
        matched("payment/nested/Deep Echo").as_deref(),
        Some("payment/nested/Deep Echo")
    );
    assert_eq!(
        matched("deep echo").as_deref(),
        Some("payment/nested/Deep Echo")
    );
    assert_eq!(matched("nope"), None);
}

#[test]
fn given_ambiguous_substring_when_resolving_then_returns_all_candidates() {
    let result = resolve_request(&requests(), "o");
    assert!(result.matched.is_none());
    assert!(result.candidates.len() > 1);
}

#[test]
fn given_a_document_for_a_file_not_written_when_placed_then_it_takes_the_folders_above_it() {
    let ws = fixture_workspace();
    let deep = entry_of("payment/nested/Deep Echo");
    let file_path = format!("{}/Draft.request.yaml", path::dirname(&deep.file_path));
    let raw = preman_yaml::parse::parse(
        "$kind: http-request\nname: Draft\nmethod: post\nurl: http://x\n",
        preman_yaml::parse::Mode::Strict,
    )
    .expect("yaml");

    let entry = entry_at(&ws, &file_path, &raw).expect("entry");

    assert_eq!(entry.path, "payment/nested/Draft");
    assert_eq!(
        entry.file,
        "postman/collections/payment/nested/Draft.request.yaml"
    );
    assert_eq!(entry.ancestors, deep.ancestors);
    assert_eq!(entry.label.as_deref(), Some("POST"));
}

#[test]
fn given_a_path_outside_the_collections_when_placed_then_it_is_refused() {
    let ws = fixture_workspace();
    let file_path = format!("{}/Draft.request.yaml", ws.root);
    let raw = Value::Null;

    let error = entry_at(&ws, &file_path, &raw).expect_err("outside");

    assert!(error.message.contains("is not inside a collection"));
}

// ---- workspace.test.ts: collection tree ordering ----------------------------------------------

fn write_definition(clone: &Clone, group: &[&str], body: &str) {
    fs::write(definition_path(&clone.root, group), body).expect("write definition");
}

fn add_folder(clone: &Clone, name: &str, order: u32, request_name: &str) {
    let dir = collection_path(&clone.root, &["payment", name]);
    fs::create_dir_all(join(&[&dir, ".resources"])).expect("mkdir");
    fs::write(
        join(&[&dir, ".resources/definition.yaml"]),
        format!("$kind: collection\nname: {name}\norder: {order}\n"),
    )
    .expect("write");
    fs::write(
        join(&[&dir, &format!("{request_name}.request.yaml")]),
        format!("$kind: http-request\nname: {request_name}\n"),
    )
    .expect("write");
}

#[test]
fn given_folders_with_order_when_listing_then_postman_order_not_alphabetical() {
    let clone = clone_fixture_workspace();
    add_folder(&clone, "zeta", 1, "Zeta One");
    write_definition(
        &clone,
        &["payment", "nested"],
        "$kind: collection\nname: nested\norder: 2\n",
    );

    let listed = list_requests(&clone.workspace).expect("list");
    let folders: Vec<&str> = listed
        .iter()
        .filter(|r| !r.folders.is_empty())
        .map(|r| r.path.as_str())
        .collect();
    assert_eq!(
        folders,
        ["payment/zeta/Zeta One", "payment/nested/Deep Echo"]
    );
}

#[test]
fn given_folder_and_request_siblings_when_listing_then_they_interleave_by_order() {
    let clone = clone_fixture_workspace();
    write_definition(
        &clone,
        &["payment", "nested"],
        "$kind: collection\nname: nested\norder: 25\n",
    );
    assert_eq!(
        paths(&list_requests(&clone.workspace).expect("list")),
        [
            "payment/Ping",
            "payment/Echo",
            "payment/nested/Deep Echo",
            "payment/Legacy Http",
            "payment/Descriptor Only",
        ]
    );
}

#[test]
fn given_malformed_definition_yaml_when_listing_then_preman_error_names_the_file() {
    let clone = clone_fixture_workspace();
    write_definition(&clone, &["payment"], "$kind: collection\nname: [unclosed\n");
    let error = list_requests(&clone.workspace).expect_err("malformed");
    assert!(
        error
            .message
            .contains(&definition_path(&clone.root, &["payment"]))
    );
}

#[test]
fn given_definition_yaml_with_wrong_types_when_listing_then_preman_error_lists_the_zod_issue() {
    let clone = clone_fixture_workspace();
    write_definition(
        &clone,
        &["payment"],
        "$kind: collection\nname: payment\norder: soon\n",
    );
    let error = list_requests(&clone.workspace).expect_err("wrong types");
    assert!(
        error
            .message
            .contains(&definition_path(&clone.root, &["payment"]))
    );
    assert!(error.details.join("\n").contains("order"));
}

// ---- workspace.test.ts: environments ----------------------------------------------------------

#[test]
fn given_fixture_environment_when_loaded_then_skips_disabled_values() {
    let env = find_environment(&fixture_workspace(), "LOCAL")
        .expect("find")
        .expect("LOCAL");
    let values: Vec<(&str, &str)> = env
        .values
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    assert_eq!(
        values,
        [
            ("grpc_url", ""),
            ("trans_id", ""),
            ("greeting", "hello"),
            ("mode", "SUCCEED"),
            ("nested_token", "{{greeting}} world"),
        ]
    );
    assert!(!env.values.contains_key("disabled_var"));
    let names: Vec<String> = list_environments(&fixture_workspace())
        .expect("list")
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(names, ["LOCAL"]);
}

#[test]
fn given_globals_when_loaded_then_returns_values() {
    let globals = load_globals(&fixture_workspace()).expect("globals");
    let values: Vec<(&str, &str)> = globals
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    assert_eq!(
        values,
        [
            ("greeting", "overridden-by-environment"),
            ("global_only", "from-globals")
        ]
    );
}

#[test]
fn given_existing_and_new_keys_when_saving_then_preserves_comments_and_order() {
    let clone = clone_fixture_workspace();
    let file = join(&[&clone.root, "postman/environments/LOCAL.environment.yaml"]);
    save_environment_values(
        &file,
        &[
            ("trans_id".into(), "2607251234567890123".into()),
            ("brand_new".into(), "yes".into()),
        ],
    )
    .expect("save");
    let after = fs::read_to_string(&file).expect("read");

    assert!(after.contains("# Local development environment."));
    assert!(after.contains("# empty on purpose: exercises the config fallback"));
    assert!(after.find("key: grpc_url") < after.find("key: trans_id"));

    let reloaded = find_environment(&clone.workspace, "LOCAL")
        .expect("find")
        .expect("LOCAL");
    assert_eq!(reloaded.values["trans_id"], "2607251234567890123");
    assert_eq!(reloaded.values["brand_new"], "yes");
    assert_eq!(reloaded.values["greeting"], "hello");
}

#[test]
fn given_no_updates_when_saving_then_file_is_untouched() {
    let clone = clone_fixture_workspace();
    let file = join(&[&clone.root, "postman/environments/LOCAL.environment.yaml"]);
    let before = fs::read_to_string(&file).expect("read");
    save_environment_values(&file, &[]).expect("save");
    assert_eq!(fs::read_to_string(&file).expect("read"), before);
}

// ---- groups.test.ts ---------------------------------------------------------------------------

#[test]
fn given_nested_folders_when_listing_then_every_ancestor_becomes_a_group() {
    let groups = list_groups(&requests());
    let group_paths: Vec<&str> = groups.iter().map(|g| g.path.as_str()).collect();
    assert_eq!(group_paths, ["payment", "payment/nested"]);
}

#[test]
fn given_collection_when_listing_then_it_holds_nested_requests_too() {
    let groups = list_groups(&requests());
    let (collection, folder) = (&groups[0], &groups[1]);

    assert_eq!(collection.kind, GroupKind::Collection);
    assert_eq!(collection.name, "payment");
    assert_eq!(paths(&collection.requests), FIXTURE_PATHS);

    assert_eq!(folder.kind, GroupKind::Folder);
    assert_eq!(folder.name, "nested");
    assert_eq!(paths(&folder.requests), ["payment/nested/Deep Echo"]);
}

#[test]
fn given_no_requests_when_listing_then_no_groups() {
    assert!(list_groups(&[]).is_empty());
}

fn target(selector: &str) -> RunTarget {
    let resolution = resolve_selector(&requests(), selector);
    resolution.target.unwrap_or_else(|| {
        panic!(
            "\"{selector}\" did not resolve ({} candidates)",
            resolution.candidates.len()
        )
    })
}

#[test]
fn given_exact_request_path_when_resolving_then_picks_that_request() {
    let resolved = target("payment/nested/Deep Echo");
    assert!(matches!(resolved, RunTarget::Request(_)));
    assert_eq!(target_path(&resolved), "payment/nested/Deep Echo");
}

#[test]
fn given_collection_name_when_resolving_then_picks_the_whole_collection() {
    let resolved = target("payment");
    assert_eq!(target_path(&resolved), "payment");
    let RunTarget::Group(group) = resolved else {
        panic!("a group");
    };
    assert_eq!(group.requests.len(), 5);
}

#[test]
fn given_folder_name_when_resolving_then_picks_that_folder_only() {
    let by_name = target("nested");
    let by_path = target("payment/nested");
    assert_eq!(by_name, by_path);
    let RunTarget::Group(group) = by_path else {
        panic!("a group");
    };
    assert_eq!(paths(&group.requests), ["payment/nested/Deep Echo"]);
}

#[test]
fn given_selector_matching_both_when_resolving_then_the_request_name_wins() {
    let resolved = target("Echo");
    assert!(matches!(resolved, RunTarget::Request(_)));
    assert_eq!(target_path(&resolved), "payment/Echo");
}

#[test]
fn given_substring_selector_when_resolving_then_groups_are_not_considered() {
    let resolution = resolve_selector(&requests(), "pay");
    assert!(resolution.target.is_none());
    assert_eq!(resolution.candidates.len(), 5);
    assert!(
        resolution
            .candidates
            .iter()
            .all(|c| matches!(c, RunTarget::Request(_)))
    );
}

#[test]
fn given_ambiguous_substring_when_resolving_then_reports_request_candidates() {
    let resolution = resolve_selector(&requests(), "Ech");
    assert!(resolution.target.is_none());
    let candidates: Vec<&str> = resolution.candidates.iter().map(target_path).collect();
    assert_eq!(candidates, ["payment/Echo", "payment/nested/Deep Echo"]);
}

#[test]
fn given_workspace_relative_file_when_resolving_then_picks_that_request() {
    let resolved = target("postman/collections/payment/nested/Deep Echo.request.yaml");
    assert_eq!(target_path(&resolved), "payment/nested/Deep Echo");
}

#[test]
fn given_absolute_file_when_resolving_then_picks_that_request() {
    let resolved = target(&entry_of("payment/Echo").file_path);
    assert_eq!(target_path(&resolved), "payment/Echo");
}

#[test]
fn given_bare_filename_when_resolving_then_picks_that_request() {
    let resolved = target("Deep Echo.request.yaml");
    assert_eq!(target_path(&resolved), "payment/nested/Deep Echo");
}

#[test]
fn given_windows_separators_when_resolving_then_still_picks_that_request() {
    let resolved = target("payment\\nested\\Deep Echo.request.yaml");
    assert_eq!(target_path(&resolved), "payment/nested/Deep Echo");
}

fn resolves_to_nothing(selector: &str) {
    let resolution = resolve_selector(&requests(), selector);
    assert!(resolution.target.is_none());
    assert!(resolution.candidates.is_empty());
}

#[test]
fn given_unknown_file_when_resolving_then_nothing_matches() {
    resolves_to_nothing("Nothing.request.yaml");
}

#[test]
fn given_partial_filename_when_resolving_then_the_file_tier_is_not_consulted() {
    assert_eq!(target_path(&target("Echo")), "payment/Echo");
}

#[test]
fn given_unknown_selector_when_resolving_then_nothing_matches() {
    resolves_to_nothing("nope");
}

#[test]
fn given_blank_selector_when_resolving_then_nothing_matches() {
    resolves_to_nothing("   ");
}

#[test]
fn given_grpc_request_when_labelling_then_just_the_path() {
    let label = target_label(&RunTarget::Request(entry_of("payment/Echo")));
    assert_eq!(label, "payment/Echo");
}

#[test]
fn given_non_grpc_request_when_labelling_then_kind_is_called_out() {
    let label = target_label(&RunTarget::Request(entry_of("payment/Legacy Http")));
    assert_eq!(label, "payment/Legacy Http (websocket-request)");
}

#[test]
fn given_groups_when_labelling_then_count_is_pluralised() {
    let mut groups = list_groups(&requests()).into_iter();
    let (collection, folder) = (groups.next().expect("c"), groups.next().expect("f"));
    assert_eq!(
        target_label(&RunTarget::Group(collection)),
        "payment (collection, 5 requests)"
    );
    assert_eq!(
        target_label(&RunTarget::Group(folder)),
        "payment/nested (folder, 1 request)"
    );
}

#[test]
fn given_distinct_candidates_when_labelling_then_nothing_is_appended() {
    let targets = [
        RunTarget::Request(entry_of("payment/Echo")),
        RunTarget::Request(entry_of("payment/nested/Deep Echo")),
    ];
    assert_eq!(
        target_labels(&targets),
        ["payment/Echo", "payment/nested/Deep Echo"]
    );
}

fn posing_as(path: &str, as_of: &RequestEntry) -> RequestEntry {
    RequestEntry {
        name: as_of.name.clone(),
        path: as_of.path.clone(),
        ..entry_of(path)
    }
}

#[test]
fn given_siblings_sharing_a_name_when_labelling_then_each_carries_its_file() {
    let first = entry_of("payment/Echo");
    let second = posing_as("payment/Ping", &first);
    let expected = [
        format!("payment/Echo  {}", first.file),
        format!("payment/Echo  {}", second.file),
    ];
    let targets = [RunTarget::Request(first), RunTarget::Request(second)];
    assert_eq!(target_labels(&targets), expected);
}

#[test]
fn given_collider_among_distinct_rows_when_labelling_then_only_the_colliders_grow() {
    let echo = entry_of("payment/Echo");
    let targets = [
        RunTarget::Request(entry_of("payment/nested/Deep Echo")),
        RunTarget::Request(posing_as("payment/Ping", &echo)),
        RunTarget::Request(echo),
    ];
    let labels = target_labels(&targets);
    assert_eq!(labels[0], "payment/nested/Deep Echo");
    assert!(labels[1..].iter().all(|l| l.starts_with("payment/Echo  ")));
}

#[test]
fn given_groups_when_labelling_then_they_are_left_alone() {
    let collection = list_groups(&requests()).into_iter().next().expect("c");
    assert_eq!(
        target_labels(&[RunTarget::Group(collection)]),
        ["payment (collection, 5 requests)"]
    );
}

// ---- inherit.test.ts: resolveAuth -------------------------------------------------------------

fn auth(kind: &str, credentials: &[(&str, &str)]) -> Value {
    let mut map = Map::new();
    map.insert("type", Value::Str(kind.into()));
    if !credentials.is_empty() {
        let creds = credentials
            .iter()
            .map(|(k, v)| ((*k).to_string(), Value::Str((*v).into())))
            .collect();
        map.insert("credentials", Value::Map(creds));
    }
    Value::Map(map)
}

fn bearer() -> Value {
    auth("bearer", &[("token", "{{jwt}}")])
}

fn basic() -> Value {
    auth("basic", &[("username", "u"), ("password", "p")])
}

fn group(kind: GroupKind, name: &str, auth: Option<Value>) -> GroupDefinition {
    GroupDefinition {
        path: name.into(),
        name: name.into(),
        kind,
        order: None,
        scripts: Vec::new(),
        auth,
        variables: Default::default(),
        file_path: Some(format!("/tmp/{name}/.resources/definition.yaml")),
    }
}

fn entry_with(ancestors: Vec<GroupDefinition>) -> RequestEntry {
    let names: Vec<String> = ancestors.iter().map(|a| a.name.clone()).collect();
    RequestEntry {
        file_path: "/tmp/Some.request.yaml".into(),
        file: "Some.request.yaml".into(),
        name: "Some".into(),
        kind: "grpc-request".into(),
        order: None,
        collection: names.first().cloned().unwrap_or_default(),
        folders: names.iter().skip(1).cloned().collect(),
        path: [names.as_slice(), &["Some".to_string()]].concat().join("/"),
        ancestors: ancestors.into_iter().map(Arc::new).collect(),
        label: None,
    }
}

fn origin(level: ScriptLevel, label: &str) -> ScriptOrigin {
    ScriptOrigin {
        level,
        label: label.into(),
    }
}

#[test]
fn given_no_auth_anywhere_when_resolved_then_undefined() {
    let entry = entry_with(vec![group(GroupKind::Collection, "payment", None)]);
    assert_eq!(resolve_auth(&entry, None), None);
}

#[test]
fn given_request_auth_when_resolved_then_request_wins() {
    let entry = entry_with(vec![group(GroupKind::Collection, "payment", Some(basic()))]);
    let resolved = resolve_auth(&entry, Some(&bearer())).expect("resolved");
    assert_eq!(resolved.auth, bearer());
    assert_eq!(resolved.origin, origin(ScriptLevel::Request, "request"));
}

#[test]
fn given_request_noauth_when_ancestor_has_auth_then_noauth_wins() {
    let entry = entry_with(vec![group(
        GroupKind::Collection,
        "payment",
        Some(bearer()),
    )]);
    let noauth = auth("noauth", &[]);
    assert_eq!(
        resolve_auth(&entry, Some(&noauth)).map(|r| r.auth),
        Some(noauth)
    );
}

#[test]
fn given_folder_auth_when_request_has_none_then_inherited_from_folder() {
    let entry = entry_with(vec![
        group(GroupKind::Collection, "payment", Some(basic())),
        group(GroupKind::Folder, "nested", Some(bearer())),
    ]);
    let resolved = resolve_auth(&entry, None).expect("resolved");
    assert_eq!(resolved.auth, bearer());
    assert_eq!(
        resolved.origin,
        origin(ScriptLevel::Folder, "folder nested")
    );
}

#[test]
fn given_only_collection_auth_when_folder_declares_none_then_inherited_from_collection() {
    let entry = entry_with(vec![
        group(GroupKind::Collection, "payment", Some(basic())),
        group(GroupKind::Folder, "nested", None),
    ]);
    let resolved = resolve_auth(&entry, None).expect("resolved");
    assert_eq!(resolved.auth, basic());
    assert_eq!(
        resolved.origin,
        origin(ScriptLevel::Collection, "collection payment")
    );
}

// ---- files.test.ts ----------------------------------------------------------------------------

fn realpath(path: &str) -> String {
    fs::canonicalize(path)
        .expect("realpath")
        .to_string_lossy()
        .into_owned()
}

#[test]
fn given_relative_path_when_resolve_then_against_working_dir() {
    let root = TempDir::new("preman-files-");
    let path = join(&[&root.path(), "receipt.txt"]);
    fs::write(&path, "receipt").expect("write");
    let reader = FileReader::new(&root.path(), false).expect("reader");
    assert_eq!(
        reader.resolve("./receipt.txt", "upload").expect("ok"),
        realpath(&path)
    );
}

#[test]
fn given_absolute_path_inside_working_dir_when_resolve_then_allowed() {
    let root = TempDir::new("preman-files-");
    let path = join(&[&root.path(), "receipt.txt"]);
    fs::write(&path, "receipt").expect("write");
    let reader = FileReader::new(&root.path(), false).expect("reader");
    assert_eq!(
        reader.resolve(&path, "upload").expect("ok"),
        realpath(&path)
    );
}

fn workspace_beside_outside(parent: &TempDir) -> (String, String) {
    let root = join(&[&parent.path(), "workspace"]);
    fs::create_dir(&root).expect("mkdir");
    let outside = join(&[&parent.path(), "outside.txt"]);
    fs::write(&outside, "outside").expect("write");
    (root, outside)
}

#[test]
fn given_path_escaping_working_dir_when_resolve_then_throws_preman_error_naming_flag() {
    let parent = TempDir::new("preman-files-");
    let (root, _) = workspace_beside_outside(&parent);
    let error = FileReader::new(&root, false)
        .expect("reader")
        .resolve("../outside.txt", "formdata field receipt")
        .expect_err("outside");
    assert!(error.message.contains("outside the working directory"));
    assert!(error.details.join(" ").contains("--insecure-file-read"));
}

#[test]
fn given_path_escaping_working_dir_when_allow_outside_then_allowed() {
    let parent = TempDir::new("preman-files-");
    let (root, outside) = workspace_beside_outside(&parent);
    let reader = FileReader::new(&root, true).expect("reader");
    assert_eq!(
        reader.resolve("../outside.txt", "upload").expect("ok"),
        realpath(&outside)
    );
}

#[test]
fn given_symlink_escaping_working_dir_when_resolve_then_rejected() {
    let parent = TempDir::new("preman-files-");
    let (root, outside) = workspace_beside_outside(&parent);
    std::os::unix::fs::symlink(&outside, join(&[&root, "linked.txt"])).expect("symlink");
    let error = FileReader::new(&root, false)
        .expect("reader")
        .resolve("linked.txt", "upload")
        .expect_err("outside");
    assert!(error.message.contains("outside the working directory"));
}

#[test]
fn given_missing_file_when_read_then_throws_preman_error_naming_field() {
    let root = TempDir::new("preman-files-");
    let error = FileReader::new(&root.path(), false)
        .expect("reader")
        .read("missing.txt", "formdata field \"receipt\"")
        .expect_err("missing");
    assert!(error.message.contains("formdata field \"receipt\""));
}

#[test]
fn given_directory_when_read_then_throws_preman_error() {
    let root = TempDir::new("preman-files-");
    fs::create_dir(join(&[&root.path(), "directory"])).expect("mkdir");
    let error = FileReader::new(&root.path(), false)
        .expect("reader")
        .read("directory", "file body")
        .expect_err("directory");
    assert!(error.message.contains("not a regular file"));
}

// ---- bundled-protos.test.ts (the cases that load no proto) ------------------------------------

const ANNOTATIONS: &str = "google/api/annotations.proto";
const ALREADY_BUNDLED: &str = "google/protobuf/timestamp.proto";

#[test]
fn given_the_source_tree_when_the_bundled_root_is_resolved_then_it_holds_the_google_api_protos() {
    let root = bundled_proto_root().expect("a bundled root");
    assert!(Path::new(&join(&[root, ANNOTATIONS])).exists());
    assert!(!Path::new(&join(&[root, ALREADY_BUNDLED])).exists());
}

#[test]
fn given_an_installed_executable_when_candidates_are_listed_then_beside_it_comes_before_a_bundle() {
    assert_eq!(
        installed_proto_roots("/Applications/preman.app/Contents/MacOS"),
        [
            "/Applications/preman.app/Contents/MacOS/vendor/google-protos",
            "/Applications/preman.app/Contents/Resources/vendor/google-protos",
            "/Applications/preman.app/Contents/lib/preman/vendor/google-protos",
        ]
    );
    assert_eq!(
        installed_proto_roots("/usr/bin")[2],
        "/usr/lib/preman/vendor/google-protos"
    );
}

#[test]
fn given_a_workspace_when_include_dirs_are_read_then_only_the_loading_list_carries_the_bundled_root()
 {
    let resources = load_resources(&fixture_workspace()).expect("resources");
    let root = bundled_proto_root().unwrap_or_default().to_string();
    assert!(!resources.include_dirs.contains(&root));
    let first = resources.specs.first().cloned().unwrap_or_default();
    assert_eq!(resources.include_dirs_for(&first).last(), Some(&root));
}

#[test]
fn given_an_http_only_workspace_when_a_proto_is_loaded_then_the_bundled_root_is_still_offered() {
    let ws = require_workspace(&fixtures("http-ws")).expect("ws");
    let resources = load_resources(&ws).expect("resources");
    assert_eq!(
        resources.include_dirs_for("anything.proto"),
        with_bundled_proto_root(&[])
    );
    assert!(bundled_proto_root().is_some());
}

// ---- record 090 --------------------------------------------------------------------------------

fn with_preman_config(text: &str) -> (TempDir, Workspace) {
    let dir = TempDir::new("preman-include-dirs-");
    copy_tree(Path::new(&fixture_ws()), &dir.0);
    fs::write(join(&[&dir.path(), ".postman/preman.yaml"]), text).expect("write");
    let ws = require_workspace(&dir.path()).expect("ws");
    (dir, ws)
}

#[test]
fn given_declared_include_dirs_when_a_proto_is_loaded_then_they_come_after_the_derived_and_before_the_bundled()
 {
    let (dir, ws) = with_preman_config(
        "safeEval: true\nprotos:\n  includeDirs:\n    - ../vendor/protos\n    - ../src/main/proto\n",
    );
    let resources = load_resources(&ws).expect("resources");
    let vendor = join(&[&dir.path(), "vendor/protos"]);
    assert_eq!(
        resources.declared_include_dirs,
        [vendor.clone(), join(&[&dir.path(), "src/main/proto"])]
    );
    let first = resources.specs.first().cloned().unwrap_or_default();
    let dirs = resources.include_dirs_for(&first);
    let derived = resources.include_dirs.len();
    // `src/main/proto` is derived already, so it keeps its place and is not tried twice.
    assert_eq!(dirs[..derived], resources.include_dirs[..]);
    assert_eq!(dirs[derived], vendor);
    assert_eq!(dirs.len(), derived + 2);
    assert_eq!(dirs.last().map(String::as_str), bundled_proto_root());
}

#[test]
fn given_include_dirs_and_no_resources_file_when_a_proto_is_loaded_then_they_are_still_offered() {
    let dir = TempDir::new("preman-include-dirs-bare-");
    fs::create_dir_all(join(&[&dir.path(), "postman/collections"])).expect("mkdir");
    fs::create_dir_all(join(&[&dir.path(), ".postman"])).expect("mkdir");
    fs::write(
        join(&[&dir.path(), ".postman/preman.yaml"]),
        "protos:\n  includeDirs: [/abs/protos]\n",
    )
    .expect("write");
    let ws = require_workspace(&dir.path()).expect("ws");
    let resources = load_resources(&ws).expect("resources");
    assert_eq!(
        resources.include_dirs_for("anything.proto"),
        with_bundled_proto_root(&["/abs/protos".to_string()])
    );
}

#[test]
fn given_include_dirs_that_are_not_a_list_of_strings_when_loaded_then_the_shape_is_refused() {
    let (_dir, ws) = with_preman_config("protos:\n  includeDirs: ../vendor\n");
    let error = load_resources(&ws).expect_err("shape");
    assert!(error.message.starts_with("unexpected shape in "));
    assert_eq!(
        error.details,
        ["protos.includeDirs: Expected array, received string"]
    );
}

#[test]
fn given_a_preman_yaml_that_does_not_parse_when_only_resources_are_read_then_it_is_not_read() {
    let (_dir, ws) = with_preman_config("protos: {\n");
    assert!(load_resources(&ws).is_err());
    let resources = load_resources_file(&ws).expect("resources.yaml alone");
    assert!(!resources.specs.is_empty());
    assert!(resources.declared_include_dirs.is_empty());
}

#[test]
fn given_an_include_dir_spelled_through_the_shared_root_when_resolved_then_this_machines_root_reads_it()
 {
    let (_dir, ws) = with_preman_config(&format!(
        "protos:\n  includeDirs:\n    - {DEFAULT_SHARED_PROTO_ROOT}/vendor/proto\n"
    ));
    let dirs = declared_include_dirs(&ws, "/elsewhere/protos").expect("dirs");
    assert_eq!(
        dirs[0].declared,
        format!("{DEFAULT_SHARED_PROTO_ROOT}/vendor/proto")
    );
    assert_eq!(dirs[0].path, "/elsewhere/protos/vendor/proto");
}

// ---- ADR-037 -----------------------------------------------------------------------------------

#[test]
fn given_environment_file_with_broken_yaml_when_loaded_then_it_has_no_values_and_no_error() {
    let file = path::resolve(&[
        env!("CARGO_MANIFEST_DIR"),
        "fixtures/ws-bad-env-yaml/postman/environments/broken.environment.yaml",
    ]);
    let loaded = load_environment(&file).map_err(|e| e.message);
    let loaded = loaded.unwrap_or_else(|message| panic!("{message}"));
    assert_eq!(loaded.name, "broken");
    assert!(loaded.values.is_empty());
}

#[test]
fn given_unreadable_environment_file_when_loaded_then_it_still_fails_to_parse() {
    let file = path::resolve(&[
        env!("CARGO_MANIFEST_DIR"),
        "fixtures/missing.environment.yaml",
    ]);
    let Err(error) = load_environment(&file) else {
        panic!("a missing file loaded");
    };
    assert!(
        error
            .message
            .starts_with(&format!("failed to parse {file}: ENOENT")),
        "{}",
        error.message
    );
}
