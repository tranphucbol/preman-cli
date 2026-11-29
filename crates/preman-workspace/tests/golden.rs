//! The recorded results of `packages/core/src/workspace/` (`cases.jsonl`, and
//! `cases.request-header.jsonl`, `readRequestHeader` alone, recorded for the napi port that once
//! stood in for it in the TypeScript), replayed against the Rust port (ADR-066).
//!
//! The table maps each recorded TypeScript function to the Rust one, reading its arguments and
//! writing its result the way the napi bindings did when the corpus passed `rust-anything gate`.

mod bridge;

use preman_golden::{self as golden, Outcome, Value};

/// The cases `rust-anything gate` passed.
const CASES: usize = 1538;

/// The cases `rust-anything gate` passed for `crates/preman-read-request-header`.
const REQUEST_HEADER_CASES: usize = 1316;

/// How many of the generated workspace's requests `cases.request-header.jsonl` reads.
const GENERATED_REQUESTS: usize = 1000;

#[test]
fn given_the_recorded_cases_when_replayed_then_rust_agrees_with_typescript() {
    let _scratch = bridge::fresh_scratch();
    golden::check_crate(env!("CARGO_MANIFEST_DIR"), CASES, &call);
}

#[test]
fn given_the_recorded_request_headers_when_replayed_then_rust_agrees_with_typescript() {
    let generated = golden::path("crates/preman-workspace/fixtures/generated/ws5000");
    bridge::big_workspace::write_requests(&generated, GENERATED_REQUESTS);
    golden::check_corpus(
        env!("CARGO_MANIFEST_DIR"),
        "cases.request-header.jsonl",
        REQUEST_HEADER_CASES,
        &call,
    );
}

fn call(name: &str, args: &[Value]) -> Option<Outcome> {
    match name {
        "writeFileAtomic" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<(), String> {
                let file = golden::string(args, 0)?;
                let contents = golden::string(args, 1)?;
                {
                    bridge::write_file_atomic(file, contents)?;
                    Ok(())
                }
            })();
            Some(r.map(|()| golden::undefined()))
        }
        "bundledProtoRoot" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<golden::Either<String, ()>, String> {
                {
                    let out = bridge::bundled_proto_root()?;
                    Ok(out.map_or(golden::Either::B(()), golden::Either::A))
                }
            })();
            Some(r.and_then(golden::either))
        }
        "withBundledProtoRoot" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<Vec<String>, String> {
                let dirs = golden::strings(args, 0)?;
                {
                    let out = bridge::with_bundled_proto_root(dirs)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        "authTypeOf" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<golden::Either<String, ()>, String> {
                let raw = golden::json_text(args, 0);
                {
                    let raw = golden::from_text(&raw)?;
                    let out = bridge::auth_type_of(raw)?;
                    Ok(out.map_or(golden::Either::B(()), golden::Either::A))
                }
            })();
            Some(r.and_then(golden::either))
        }
        "readRequestHeader" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let file_path = golden::string(args, 0)?;
                {
                    let out = bridge::read_request_header(file_path)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "compareOrderThenName" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<f64, String> {
                let a = golden::json_text(args, 0);
                let b = golden::json_text(args, 1);
                {
                    let a = golden::from_text(&a)?;
                    let b = golden::from_text(&b)?;
                    let out = bridge::compare_order_then_name(a, b)?;
                    Ok(out)
                }
            })();
            Some(r.map(golden::number))
        }
        "listRequests" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let ws = golden::json_text(args, 0);
                {
                    let ws = golden::from_text(&ws)?;
                    let out = bridge::list_requests(ws)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "listGroups" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let requests = golden::json_text(args, 0);
                {
                    let requests = golden::from_text(&requests)?;
                    let out = bridge::list_groups(requests)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "resolveRequest" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let requests = golden::json_text(args, 0);
                let selector = golden::string(args, 1)?;
                {
                    let requests = golden::from_text(&requests)?;
                    let out = bridge::resolve_request(requests, selector)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "targetPath" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let target = golden::json_text(args, 0);
                {
                    let target = golden::from_text(&target)?;
                    let out = bridge::target_path(target)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        "targetLabel" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let target = golden::json_text(args, 0);
                {
                    let target = golden::from_text(&target)?;
                    let out = bridge::target_label(target)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        "targetLabels" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<Vec<String>, String> {
                let targets = golden::json_text(args, 0);
                {
                    let targets = golden::from_text(&targets)?;
                    let out = bridge::target_labels(targets)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        "resolveSelector" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let requests = golden::json_text(args, 0);
                let selector = golden::string(args, 1)?;
                {
                    let requests = golden::from_text(&requests)?;
                    let out = bridge::resolve_selector(requests, selector)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "premanConfigPath" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let ws = golden::json_text(args, 0);
                {
                    let ws = golden::from_text(&ws)?;
                    let out = bridge::preman_config_path(ws)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        "loadPremanConfig" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let ws = golden::json_text(args, 0);
                {
                    let ws = golden::from_text(&ws)?;
                    let out = bridge::load_preman_config(ws)?;
                    golden::to_text(&golden::or_undefined(out))
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "readGroupDefinition" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let dir = golden::string(args, 0)?;
                let parent_path = golden::optional_string(args, 1)?;
                let kind = golden::string(args, 2)?;
                {
                    let out = bridge::read_group_definition(dir, parent_path, kind)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "collectionVariablesOf" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let ancestors = golden::json_text(args, 0);
                {
                    let ancestors = golden::from_text(&ancestors)?;
                    let out = bridge::collection_variables_of(ancestors)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "findWorkspace" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let start_dir = golden::string(args, 0)?;
                {
                    let out = bridge::find_workspace(start_dir)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "requireWorkspace" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let start_dir = golden::string(args, 0)?;
                {
                    let out = bridge::require_workspace(start_dir)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "listEnvironments" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let ws = golden::json_text(args, 0);
                {
                    let ws = golden::from_text(&ws)?;
                    let out = bridge::list_environments(ws)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "listEnvironmentsIn" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let dir = golden::string(args, 0)?;
                {
                    let out = bridge::list_environments_in(dir)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "globalsFile" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let ws = golden::json_text(args, 0);
                {
                    let ws = golden::from_text(&ws)?;
                    let out = bridge::globals_file(ws)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        "loadGlobals" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let ws = golden::json_text(args, 0);
                {
                    let ws = golden::from_text(&ws)?;
                    let out = bridge::load_globals(ws)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "loadEnvironment" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let file_path = golden::string(args, 0)?;
                {
                    let out = bridge::load_environment(file_path)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "findEnvironment" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let ws = golden::json_text(args, 0);
                let name = golden::string(args, 1)?;
                {
                    let ws = golden::from_text(&ws)?;
                    let out = bridge::find_environment(ws, name)?;
                    golden::to_text(&golden::or_undefined(out))
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "existingEnvironmentName" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<golden::Either<String, ()>, String> {
                let dir = golden::string(args, 0)?;
                let name = golden::string(args, 1)?;
                {
                    let out = bridge::existing_environment_name(dir, name)?;
                    Ok(out.map_or(golden::Either::B(()), golden::Either::A))
                }
            })();
            Some(r.and_then(golden::either))
        }
        "saveEnvironmentValues" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<(), String> {
                let file_path = golden::string(args, 0)?;
                let updates = golden::json_text(args, 1);
                {
                    let updates = golden::from_text(&updates)?;
                    bridge::save_environment_values(file_path, updates)?;
                    Ok(())
                }
            })();
            Some(r.map(|()| golden::undefined()))
        }
        "setKeyedValues" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<(), String> {
                let doc = golden::json_text(args, 0);
                let field = golden::string(args, 1)?;
                let updates = golden::json_text(args, 2);
                let file_path = golden::string(args, 3)?;
                {
                    let doc = golden::from_text(&doc)?;
                    let updates = golden::from_text(&updates)?;
                    bridge::set_keyed_values(doc, field, updates, file_path)?;
                    Ok(())
                }
            })();
            Some(r.map(|()| golden::undefined()))
        }
        "resolveAuth" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let entry = golden::json_text(args, 0);
                let request_auth = golden::json_text(args, 1);
                {
                    let entry = golden::from_text(&entry)?;
                    let request_auth = golden::from_text(&request_auth)?;
                    let out = bridge::resolve_auth(entry, request_auth)?;
                    golden::to_text(&golden::or_undefined(out))
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "sharedProtoRoot" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                {
                    let out = bridge::shared_proto_root()?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        "linkRootFor" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<golden::Either<String, ()>, String> {
                let path = golden::string(args, 0)?;
                let shared_root = golden::string(args, 1)?;
                {
                    let out = bridge::link_root_for(path, shared_root)?;
                    Ok(out.map_or(golden::Either::B(()), golden::Either::A))
                }
            })();
            Some(r.and_then(golden::either))
        }
        "linkNameFor" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<golden::Either<String, ()>, String> {
                let path = golden::string(args, 0)?;
                let shared_root = golden::string(args, 1)?;
                {
                    let out = bridge::link_name_for(path, shared_root)?;
                    Ok(out.map_or(golden::Either::B(()), golden::Either::A))
                }
            })();
            Some(r.and_then(golden::either))
        }
        "resolveSharedPath" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let declared = golden::string(args, 0)?;
                let shared_root = golden::string(args, 1)?;
                {
                    let out = bridge::resolve_shared_path(declared, shared_root)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        "declaredSharedPath" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let name = golden::string(args, 0)?;
                let rest = golden::string(args, 1)?;
                {
                    let out = bridge::declared_shared_path(name, rest)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        "ownCheckoutPath" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<golden::Either<String, ()>, String> {
                let declared = golden::string(args, 0)?;
                let shared_root = golden::string(args, 1)?;
                let repo_root = golden::string(args, 2)?;
                {
                    let out = bridge::own_checkout_path(declared, shared_root, repo_root)?;
                    Ok(out.map_or(golden::Either::B(()), golden::Either::A))
                }
            })();
            Some(r.and_then(golden::either))
        }
        "canonicalSharedPath" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<golden::Either<String, ()>, String> {
                let path = golden::string(args, 0)?;
                let shared_root = golden::string(args, 1)?;
                let repo_root = golden::optional_string(args, 2)?;
                {
                    let out = bridge::canonical_shared_path(path, shared_root, repo_root)?;
                    Ok(out.map_or(golden::Either::B(()), golden::Either::A))
                }
            })();
            Some(r.and_then(golden::either))
        }
        "repoRootFor" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<golden::Either<String, ()>, String> {
                let path = golden::string(args, 0)?;
                {
                    let out = bridge::repo_root_for(path)?;
                    Ok(out.map_or(golden::Either::B(()), golden::Either::A))
                }
            })();
            Some(r.and_then(golden::either))
        }
        "readSharedLink" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let shared_root = golden::string(args, 0)?;
                let name = golden::string(args, 1)?;
                {
                    let out = bridge::read_shared_link(shared_root, name)?;
                    golden::to_text(&golden::or_undefined(out))
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "listSharedLinks" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let shared_root = golden::string(args, 0)?;
                {
                    let out = bridge::list_shared_links(shared_root)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "writeSharedLink" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let shared_root = golden::string(args, 0)?;
                let name = golden::string(args, 1)?;
                let target = golden::string(args, 2)?;
                let options = golden::json_text(args, 3);
                {
                    let options = golden::from_text(&options)?;
                    let out = bridge::write_shared_link(shared_root, name, target, options)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "linkNameForRepo" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let repo_root = golden::string(args, 0)?;
                {
                    let out = bridge::link_name_for_repo(repo_root)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        "nodeIdFor" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let root = golden::string(args, 0)?;
                let absolute = golden::string(args, 1)?;
                {
                    let out = bridge::node_id_for(root, absolute)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        "pathForPersonalId" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<golden::Either<String, ()>, String> {
                let root = golden::string(args, 0)?;
                let id = golden::string(args, 1)?;
                {
                    let out = bridge::path_for_personal_id(root, id)?;
                    Ok(out.map_or(golden::Either::B(()), golden::Either::A))
                }
            })();
            Some(r.and_then(golden::either))
        }
        "personalDirFor" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let root = golden::string(args, 0)?;
                {
                    let out = bridge::personal_dir_for(root)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        "personalEnvironmentsDirFor" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let root = golden::string(args, 0)?;
                {
                    let out = bridge::personal_environments_dir_for(root)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        "sanitiseSegment" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let name = golden::string(args, 0)?;
                {
                    let out = bridge::sanitise_segment(name)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        "resolveCollision" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let dir = golden::string(args, 0)?;
                let base = golden::string(args, 1)?;
                let suffix = golden::string(args, 2)?;
                {
                    let out = bridge::resolve_collision(dir, base, suffix)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        "requestPathFor" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let dir = golden::string(args, 0)?;
                let name = golden::string(args, 1)?;
                {
                    let out = bridge::request_path_for(dir, name)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        "groupPathFor" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let dir = golden::string(args, 0)?;
                let name = golden::string(args, 1)?;
                {
                    let out = bridge::group_path_for(dir, name)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        "environmentPathFor" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let dir = golden::string(args, 0)?;
                let name = golden::string(args, 1)?;
                {
                    let out = bridge::environment_path_for(dir, name)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        "definitionPathFor" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let dir = golden::string(args, 0)?;
                {
                    let out = bridge::definition_path_for(dir)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        "collectionsDirFor" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let root = golden::string(args, 0)?;
                {
                    let out = bridge::collections_dir_for(root)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        "collectionDirOf" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<golden::Either<String, ()>, String> {
                let root = golden::string(args, 0)?;
                let path = golden::string(args, 1)?;
                {
                    let out = bridge::collection_dir_of(root, path)?;
                    Ok(out.map_or(golden::Either::B(()), golden::Either::A))
                }
            })();
            Some(r.and_then(golden::either))
        }
        "environmentsDirFor" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let root = golden::string(args, 0)?;
                {
                    let out = bridge::environments_dir_for(root)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        "nextOrder" => {
            // The wire read each entry as a number, `undefined` as `None`.
            let existing = golden::values(args, 0).map(|values| {
                values
                    .iter()
                    .map(|v| {
                        if golden::is_undefined(v) {
                            None
                        } else {
                            golden::as_number(v)
                        }
                    })
                    .collect()
            });
            Some(existing.and_then(bridge::next_order).map(golden::number))
        }
        "parseRequestDocument" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let raw = golden::json_text(args, 0);
                let entry = golden::json_text(args, 1);
                {
                    let raw = golden::from_text(&raw)?;
                    let entry = golden::from_text(&entry)?;
                    let out = bridge::parse_request_document(raw, entry)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "parseRequestFile" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let entry = golden::json_text(args, 0);
                {
                    let entry = golden::from_text(&entry)?;
                    let out = bridge::parse_request_file(entry)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "resolveDeclaredSpec" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let declared = golden::string(args, 0)?;
                let shared_root = golden::string(args, 1)?;
                let repo_root = golden::optional_string(args, 2)?;
                {
                    let out = bridge::resolve_declared_spec(declared, shared_root, repo_root)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "deriveIncludeDirs" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<Vec<String>, String> {
                let spec_paths = golden::strings(args, 0)?;
                let root = golden::string(args, 1)?;
                let shared_root = golden::optional_string(args, 2)?;
                let repo_root = golden::optional_string(args, 3)?;
                {
                    let out =
                        bridge::derive_include_dirs(spec_paths, root, shared_root, repo_root)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        _ => None,
    }
}
