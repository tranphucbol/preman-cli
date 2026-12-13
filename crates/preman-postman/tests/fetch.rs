//! `test/postman.fetch.test.ts`: the transport, against an in-process stand-in for `/ws/proxy`.
//! `migrateThroughProxy` is the api/ port's (wave 5); its walk is composed here from the parts
//! this crate owns: fetch, plan and apply, with the progress calls `api/migrate.ts` makes.

mod support;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use preman_errors::Exit;
use preman_postman::convert::plan_workspace;
use preman_postman::fetch::{fetch_cloud_workspace, fetch_workspace_list};
use preman_postman::model::{CloudWorkspace, PostmanWorkspaceSource};
use preman_postman::progress::{MigrationPhase, MigrationProgress, NoProgress, migration_progress};
use preman_postman::proxy::{PostmanProxy, RATE_LIMIT_ATTEMPTS};
use preman_postman::session::{PostmanSession, harvest_token};
use preman_postman::write::apply_plan;
use serde_json::Value;
use support::{
    ADAPTER_ID, ENVIRONMENT_ID, GRPC_COLLECTION_ID, ProxyServer, Recorded, TempDir, WORKSPACE_ID,
    appdata, block_on, start_proxy_server, start_rate_limited_proxy_server, yaml,
};

const FIXTURE_TOKEN: &str = "not-a-real-token";

fn client(server: &ProxyServer) -> PostmanProxy {
    let session = PostmanSession {
        access_token: FIXTURE_TOKEN.into(),
        team_id: None,
    };
    PostmanProxy::new(&session, Some(&server.url))
}

fn js(value: &preman_yaml::Value) -> Value {
    value.to_json(&support::number)
}

/// The walk every test below starts from, and the server that answered it.
fn fetched() -> (PostmanWorkspaceSource, Vec<Recorded>) {
    block_on(async {
        let server = start_proxy_server(None).await;
        let source = fetch_cloud_workspace(&client(&server), WORKSPACE_ID, &NoProgress).await;
        (
            source.unwrap_or_else(|e| panic!("{e:?}")),
            server.requests(),
        )
    })
}

#[test]
fn given_a_workspace_with_extensible_collections_when_fetched_then_both_arrays_are_walked() {
    let (source, _) = fetched();
    let ids: Vec<_> = source.collections.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, vec![ADAPTER_ID, GRPC_COLLECTION_ID]);
    let kinds: Vec<_> = source.collections[1]
        .items
        .iter()
        .map(|i| i.kind.as_str())
        .collect();
    assert_eq!(kinds, vec!["grpc-request"]);
    assert_eq!(source.environments.len(), 1);
}

#[test]
fn given_collection_auth_arrays_when_fetched_then_planned_then_raw_arrays_survive_until_definition_writing()
 {
    let (source, _) = fetched();
    let collection = source
        .collections
        .iter()
        .find(|c| c.id == GRPC_COLLECTION_ID)
        .map(|c| js(&c.detail));
    let auth = collection
        .map(|detail| detail["auth"].clone())
        .unwrap_or_default();
    assert_eq!(auth.as_array().map(Vec::len), Some(1));
    let plan = plan_workspace(&source).unwrap_or_else(|e| panic!("{e:?}"));
    let definition = plan
        .files
        .iter()
        .find(|f| {
            f.relative_path == "postman/collections/gRpc - Exchange/.resources/definition.yaml"
        })
        .map(|f| yaml(&f.contents))
        .unwrap_or_default();
    assert_eq!(definition["auth"], auth[0]);
    let still = source
        .collections
        .iter()
        .find(|c| c.id == GRPC_COLLECTION_ID)
        .map(|c| js(&c.detail)["auth"].clone());
    assert_eq!(still, Some(auth));
}

#[test]
fn given_a_nested_tree_when_fetched_then_children_keep_postman_order() {
    let (source, _) = fetched();
    let adapter = &source.collections[0];
    let names: Vec<_> = adapter.items.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(names, vec!["Legacy", "Profile"]);
    let children: Vec<_> = adapter.items[0]
        .children
        .iter()
        .map(|i| i.name.as_str())
        .collect();
    assert_eq!(children, vec!["Login", "Legacy Socket"]);
}

#[test]
fn given_an_item_read_when_fetched_then_it_claims_the_items_own_kind() {
    let (_, requests) = fetched();
    let mut kinds: Vec<_> = requests
        .iter()
        .filter(|r| r.path.contains("/items/"))
        .map(|r| r.entity_type.clone().unwrap_or_default())
        .collect();
    kinds.sort();
    assert_eq!(
        kinds,
        vec![
            "collection",
            "grpc-request",
            "http-request",
            "http-request",
            "websocket-request"
        ]
    );
}

#[test]
fn given_a_nested_group_when_fetched_then_it_is_a_collection_on_the_wire_and_a_folder_in_the_plan()
{
    let (source, requests) = fetched();
    let first = &source.collections[0].items[0];
    assert_eq!(
        (first.kind.as_str(), first.name.as_str()),
        ("folder", "Legacy")
    );
    assert!(!requests.iter().any(|r| r.path.ends_with("/items/")));
}

#[test]
fn given_a_session_when_fetched_then_every_call_carries_the_access_token() {
    let (_, requests) = fetched();
    assert!(!requests.is_empty());
    assert!(
        requests
            .iter()
            .all(|r| r.token.as_deref() == Some(FIXTURE_TOKEN))
    );
    assert_eq!(
        (requests[0].service.as_str(), requests[0].method.as_str()),
        ("sync", "GET")
    );
}

#[test]
fn given_an_environment_dependency_when_fetched_then_it_is_read_over_the_sync_service() {
    let (source, requests) = fetched();
    let expected = Recorded {
        service: "sync".into(),
        method: "GET".into(),
        path: format!("/environment/{ENVIRONMENT_ID}"),
        token: Some(FIXTURE_TOKEN.into()),
        entity_type: None,
    };
    assert!(requests.contains(&expected), "{requests:?}");
    assert_eq!(js(&source.environments[0])["name"], "staging");
}

#[test]
fn given_a_proxy_error_envelope_when_fetched_then_it_raises_transport_exit_code() {
    block_on(async {
        let refusing = start_proxy_server(Some("invalidServiceError")).await;
        let Err(failure) =
            fetch_cloud_workspace(&client(&refusing), WORKSPACE_ID, &NoProgress).await
        else {
            panic!("a refused read must fail");
        };
        assert_eq!(failure.exit_code, Exit::Transport);
        assert!(
            failure.message.contains("invalidServiceError"),
            "{}",
            failure.message
        );
    });
}

/// Short enough that eight attempts cost well under a second.
const TEST_RATE_LIMIT_DELAY: Duration = Duration::from_millis(2);

#[test]
fn given_rate_limited_reads_when_fetched_then_they_are_sent_again_and_the_workspace_is_read() {
    const LIMITED: usize = 3;
    let (_, plain) = fetched();
    let (source, requests) = block_on(async {
        let server = start_rate_limited_proxy_server(LIMITED).await;
        let proxy = client(&server).with_rate_limit_delay(TEST_RATE_LIMIT_DELAY);
        let source = fetch_cloud_workspace(&proxy, WORKSPACE_ID, &NoProgress).await;
        (
            source.unwrap_or_else(|e| panic!("{e:?}")),
            server.requests(),
        )
    });
    assert_eq!(requests.len(), plain.len() + LIMITED);
    assert_eq!(source.collections.len(), 2);
    assert_eq!(source.environments.len(), 1);
}

#[test]
fn given_rate_limited_reads_when_fetched_then_progress_reports_the_wait_until_reads_resume() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let progress = migration_progress(Some(Box::new(move |p| {
        sink.lock().map(|mut s| s.push(p)).unwrap_or(())
    })));
    block_on(async {
        let server = start_rate_limited_proxy_server(1).await;
        let proxy = client(&server).with_rate_limit_delay(TEST_RATE_LIMIT_DELAY);
        fetch_cloud_workspace(&proxy, WORKSPACE_ID, progress.as_ref())
            .await
            .unwrap_or_else(|e| panic!("{e:?}"));
    });
    let seen: Vec<MigrationProgress> = seen.lock().map(|s| s.clone()).unwrap_or_default();
    let limited = seen.iter().position(|p| p.rate_limited.is_some());
    let Some(limited) = limited else {
        panic!("no report said the reads were rate limited: {seen:?}");
    };
    assert!(
        seen[limited]
            .rate_limited
            .is_some_and(|wait| wait <= TEST_RATE_LIMIT_DELAY),
        "{:?}",
        seen[limited]
    );
    let resumed = seen[limited..]
        .iter()
        .position(|p| p.rate_limited.is_none());
    assert!(resumed.is_some(), "the limit was never cleared: {seen:?}");
    assert_eq!(seen.last().and_then(|p| p.rate_limited), None);
}

#[test]
fn given_a_proxy_that_keeps_rate_limiting_when_fetched_then_it_gives_up_with_advice() {
    let (failure, requests) = block_on(async {
        let server = start_proxy_server(Some("RATE_LIMITED")).await;
        let proxy = client(&server).with_rate_limit_delay(TEST_RATE_LIMIT_DELAY);
        let result = fetch_cloud_workspace(&proxy, WORKSPACE_ID, &NoProgress).await;
        (result.err(), server.requests())
    });
    let Some(failure) = failure else {
        panic!("a read Postman never stops limiting must fail");
    };
    assert_eq!(failure.exit_code, Exit::Transport);
    assert!(
        failure.message.ends_with(": RATE_LIMITED"),
        "{}",
        failure.message
    );
    assert!(
        failure.details.iter().any(|d| d.contains("wait a minute")),
        "{:?}",
        failure.details
    );
    let attempts = usize::try_from(RATE_LIMIT_ATTEMPTS).unwrap_or_default();
    assert_eq!(requests.len(), attempts);
}

#[test]
fn given_a_cloud_account_when_listed_then_every_visible_workspace_is_named() {
    let (listed, requests) = block_on(async {
        let server = start_proxy_server(None).await;
        let listed = fetch_workspace_list(&client(&server))
            .await
            .unwrap_or_else(|e| panic!("{e:?}"));
        (listed, server.requests())
    });
    let workspace = |id: &str, name: &str, kind: &str| CloudWorkspace {
        id: id.into(),
        name: name.into(),
        r#type: Some(kind.into()),
    };
    assert_eq!(
        listed,
        vec![
            workspace(WORKSPACE_ID, "Work", "team"),
            workspace("55555555-5555-4555-8555-555555555555", "Work", "personal"),
            workspace(
                "44444444-4444-4444-8444-444444444444",
                "My Workspace",
                "personal"
            ),
        ]
    );
    // `sync` answers `/workspace/{id}` but 404s the plural path; the two are not interchangeable.
    let expected = Recorded {
        service: "workspaces".into(),
        method: "GET".into(),
        path: "/workspaces".into(),
        token: Some(FIXTURE_TOKEN.into()),
        entity_type: None,
    };
    assert_eq!(requests, vec![expected]);
}

/// `migrateWith` for a workspace id: read, convert, write, reporting each phase.
fn migrate(target: &str) -> (Vec<MigrationProgress>, preman_postman::convert::FilePlan) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let progress = migration_progress(Some(Box::new(move |p| {
        sink.lock().map(|mut s| s.push(p)).unwrap_or(())
    })));
    let plan = block_on(async {
        let server = start_proxy_server(None).await;
        progress.at(MigrationPhase::ReadingWorkspace, 0, None);
        let source = fetch_cloud_workspace(&client(&server), WORKSPACE_ID, progress.as_ref()).await;
        let source = source.unwrap_or_else(|e| panic!("{e:?}"));
        progress.at(MigrationPhase::Converting, 0, None);
        plan_workspace(&source).unwrap_or_else(|e| panic!("{e:?}"))
    });
    apply_plan(target, &plan, progress.as_ref()).unwrap_or_else(|e| panic!("{e:?}"));
    let seen = seen.lock().map(|s| s.clone()).unwrap_or_default();
    (seen, plan)
}

#[test]
fn given_a_workspace_id_when_migrated_then_the_workspace_is_on_disk_and_skipped_is_reported() {
    let temporary = TempDir::new("migrate");
    let (_, plan) = migrate(&temporary.join("work"));
    let count = |kind: &str| plan.counts.iter().find(|(k, _)| k == kind).map(|(_, n)| *n);
    for (kind, expected) in [
        ("collection", 2),
        ("folder", 1),
        ("environment", 1),
        ("grpc-request", 1),
        ("http-request", 2),
    ] {
        assert_eq!(count(kind), Some(expected), "{kind}");
    }
    let skipped: Vec<_> = plan
        .skipped
        .iter()
        .map(|s| (s.path.as_str(), s.kind.as_str()))
        .collect();
    assert_eq!(
        skipped,
        vec![("Adapter/Legacy/Legacy Socket", "websocket-request")]
    );
    for file in [
        ".postman/resources.yaml",
        "postman/collections/gRpc - Exchange/Exchange.request.yaml",
        "postman/environments/staging.environment.yaml",
    ] {
        assert!(temporary.0.join("work").join(file).exists(), "{file}");
    }
}

#[test]
fn given_a_migration_when_progress_is_watched_then_every_phase_is_reported_in_order() {
    let temporary = TempDir::new("migrate");
    let (seen, _) = migrate(&temporary.join("work"));
    let mut phases: Vec<&str> = Vec::new();
    for progress in &seen {
        if !phases.contains(&progress.phase.as_str()) {
            phases.push(progress.phase.as_str());
        }
    }
    assert_eq!(
        phases,
        vec![
            "reading-workspace",
            "reading-collections",
            "reading-environments",
            "converting",
            "writing"
        ]
    );
}

#[test]
fn given_a_migration_when_progress_is_watched_then_no_count_ever_goes_backwards() {
    let temporary = TempDir::new("migrate");
    let (seen, plan) = migrate(&temporary.join("work"));
    for phase in seen.iter().map(|p| p.phase) {
        let within: Vec<_> = seen.iter().filter(|p| p.phase == phase).collect();
        assert!(
            within.iter().all(|p| p.total == within[0].total),
            "{phase:?} revised its total"
        );
        assert!(
            within.windows(2).all(|w| w[0].done <= w[1].done),
            "{phase:?} went backwards"
        );
    }
    assert!(seen.windows(2).all(|w| w[0].calls <= w[1].calls));
    let collections: Vec<_> = seen
        .iter()
        .filter(|p| p.phase == MigrationPhase::ReadingCollections)
        .collect();
    assert_eq!(collections.first().and_then(|p| p.total), Some(2));
    assert_eq!(collections.last().map(|p| p.done), Some(2));
    let writing = seen.iter().rfind(|p| p.phase == MigrationPhase::Writing);
    assert_eq!(
        writing.map(|p| (p.done, p.total)),
        Some((plan.files.len(), Some(plan.files.len())))
    );
}

#[test]
fn given_no_dev_tools_active_port_when_token_is_harvested_then_it_says_to_open_postman() {
    let Err(failure) = block_on(harvest_token(&appdata("not-running"))) else {
        panic!("a missing port file cannot yield a token");
    };
    assert_eq!(
        failure.message,
        "Postman Desktop does not appear to be running"
    );
    assert_eq!(failure.exit_code, Exit::Cli);
    assert!(failure.details.join("\n").contains("sign in"));
}

#[test]
fn given_an_unreadable_port_when_token_is_harvested_then_it_quotes_the_line_it_read() {
    let Err(failure) = block_on(harvest_token(&appdata(""))) else {
        panic!("a port file without a port cannot yield a token");
    };
    assert!(
        failure
            .message
            .starts_with("could not read a debugging port"),
        "{}",
        failure.message
    );
    assert!(failure.details[0].contains("not-a-port"));
}
