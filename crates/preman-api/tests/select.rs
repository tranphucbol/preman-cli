//! `test/select.test.ts`, the selection half: which branch `select_target` and
//! `select_environment` reach, and what the default port refuses with. The run half (a choice
//! actually running) lives in `core-runner-rs/tests/select.rs`.

mod support;

use std::cell::RefCell;

use core_api_rs::PremanError;
use core_api_rs::select::{FAIL_ON_AMBIGUITY, SelectionPort};
use core_api_rs::selection::{EnvironmentChoice, select_environment, select_target};
use core_workspace_rs::port::collections::{RunTarget, list_requests, target_label, target_path};
use core_workspace_rs::port::discover::require_workspace;
use core_workspace_rs::port::environments::EnvironmentEntry;
use support::{FIXTURE_WS, clone_ws, collection_path};

/// Answers with the first candidate and records that it was asked at all.
#[derive(Default)]
struct SpyPort {
    request_calls: RefCell<Vec<(Vec<String>, Option<String>)>>,
    environment_calls: RefCell<Vec<Vec<String>>>,
}

impl SelectionPort for SpyPort {
    fn pick_request(
        &self,
        candidates: &[RunTarget],
        selector: Option<&str>,
    ) -> Result<RunTarget, PremanError> {
        self.request_calls.borrow_mut().push((
            candidates.iter().map(target_label).collect(),
            selector.map(str::to_string),
        ));
        Ok(candidates[0].clone())
    }

    fn pick_environment(
        &self,
        candidates: &[EnvironmentEntry],
    ) -> Result<EnvironmentEntry, PremanError> {
        self.environment_calls
            .borrow_mut()
            .push(candidates.iter().map(|e| e.name.clone()).collect());
        Ok(candidates[0].clone())
    }
}

fn target(
    root: &str,
    selector: Option<&str>,
    port: &dyn SelectionPort,
) -> Result<RunTarget, PremanError> {
    let ws = require_workspace(root).unwrap();
    let requests = list_requests(&ws).unwrap();
    select_target(&requests, selector, port)
}

fn environment(
    root: &str,
    choice: EnvironmentChoice,
    port: &dyn SelectionPort,
) -> Result<Option<EnvironmentEntry>, PremanError> {
    select_environment(&require_workspace(root).unwrap(), &choice, port)
}

fn keep_only_request(root: &str, keep: &str) {
    for path in ["Ping", "Echo", "Legacy Http", "Descriptor Only"] {
        if path != keep {
            std::fs::remove_file(collection_path(
                root,
                &["payment", &format!("{path}.request.yaml")],
            ))
            .unwrap();
        }
    }
    std::fs::remove_dir_all(collection_path(root, &["payment", "nested"])).unwrap();
}

fn duplicate_echo(root: &str) {
    std::fs::copy(
        collection_path(root, &["payment", "Echo.request.yaml"]),
        collection_path(root, &["payment", "Echo (2).request.yaml"]),
    )
    .unwrap();
}

#[test]
fn given_no_requests_when_selecting_then_error_names_the_empty_workspace() {
    let ws = clone_ws();
    std::fs::remove_dir_all(format!("{}/postman/collections", ws.root)).unwrap();
    let port = SpyPort::default();
    let error = target(&ws.root, None, &port).unwrap_err();
    assert_eq!(error.message, "no requests found under postman/collections");
    assert!(port.request_calls.borrow().is_empty());
}

#[test]
fn given_single_candidate_when_selecting_then_port_is_not_consulted() {
    let ws = clone_ws();
    keep_only_request(&ws.root, "Echo");
    let port = SpyPort::default();
    let chosen = target(&ws.root, None, &port).unwrap();
    assert_eq!(target_path(&chosen), "payment/Echo");
    assert!(port.request_calls.borrow().is_empty());
}

#[test]
fn given_no_selector_and_many_requests_when_no_port_then_error_asks_for_one() {
    let error = target(FIXTURE_WS, None, &FAIL_ON_AMBIGUITY).unwrap_err();
    assert_eq!(error.message, "several requests exist; name one");
    assert_eq!(error.details[0], "candidates:");
}

#[test]
fn given_ambiguous_selector_when_no_port_then_error_lists_candidates() {
    let error = target(FIXTURE_WS, Some("cho"), &FAIL_ON_AMBIGUITY).unwrap_err();
    assert_eq!(error.message, "\"cho\" is ambiguous");
    assert_eq!(
        error.details,
        [
            "candidates:",
            "  payment/Echo",
            "  payment/nested/Deep Echo"
        ]
    );
}

#[test]
fn given_siblings_sharing_a_name_when_ambiguous_then_each_candidate_names_its_file() {
    let ws = clone_ws();
    duplicate_echo(&ws.root);
    let error = target(&ws.root, Some("Echo"), &FAIL_ON_AMBIGUITY).unwrap_err();
    assert_eq!(error.message, "\"Echo\" is ambiguous");
    assert_eq!(error.details[0], "candidates:");
    let mut rows = error.details[1..].to_vec();
    rows.sort();
    assert_eq!(
        rows,
        [
            "  payment/Echo  postman/collections/payment/Echo (2).request.yaml",
            "  payment/Echo  postman/collections/payment/Echo.request.yaml",
        ]
    );
}

#[test]
fn given_siblings_sharing_a_name_when_selected_by_file_then_the_named_one_is_chosen() {
    let ws = clone_ws();
    duplicate_echo(&ws.root);
    let chosen = target(
        &ws.root,
        Some("postman/collections/payment/Echo (2).request.yaml"),
        &FAIL_ON_AMBIGUITY,
    )
    .unwrap();
    let RunTarget::Request(entry) = chosen else {
        panic!("expected a request")
    };
    assert_eq!(
        entry.file,
        "postman/collections/payment/Echo (2).request.yaml"
    );
}

#[test]
fn given_ambiguous_selector_when_port_supplied_then_port_choice_is_used() {
    let port = SpyPort::default();
    let chosen = target(FIXTURE_WS, Some("cho"), &port).unwrap();
    let calls = port.request_calls.borrow();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].1.as_deref(), Some("cho"));
    assert_eq!(calls[0].0, ["payment/Echo", "payment/nested/Deep Echo"]);
    assert_eq!(target_path(&chosen), "payment/Echo");
}

#[test]
fn given_unknown_selector_when_selecting_then_error_lists_every_request() {
    let error = target(FIXTURE_WS, Some("nope"), &FAIL_ON_AMBIGUITY).unwrap_err();
    assert_eq!(error.message, "no request or collection matches \"nope\"");
    assert_eq!(error.details[0], "available:");
    assert!(
        error.details.iter().any(|d| d == "  payment/Echo"),
        "{:?}",
        error.details
    );
}

#[test]
fn given_named_environment_when_selecting_then_port_is_not_consulted() {
    let port = SpyPort::default();
    let env = environment(
        FIXTURE_WS,
        EnvironmentChoice::Named(" local ".into()),
        &port,
    )
    .unwrap();
    assert_eq!(env.unwrap().name, "LOCAL");
    assert!(port.environment_calls.borrow().is_empty());
}

#[test]
fn given_unknown_environment_when_selecting_then_error_lists_available() {
    let error = environment(
        FIXTURE_WS,
        EnvironmentChoice::Named("QC".into()),
        &FAIL_ON_AMBIGUITY,
    )
    .unwrap_err();
    assert_eq!(error.message, "environment \"QC\" not found");
    assert_eq!(error.details, ["available:", "  LOCAL"]);
}

#[test]
fn given_no_environment_choice_when_selecting_then_none_even_with_a_sole_one() {
    let port = SpyPort::default();
    assert_eq!(
        environment(FIXTURE_WS, EnvironmentChoice::NoEnvironment, &port).unwrap(),
        None
    );
    let sole = environment(FIXTURE_WS, EnvironmentChoice::Unchosen, &port).unwrap();
    assert_eq!(sole.unwrap().name, "LOCAL");
    assert!(port.environment_calls.borrow().is_empty());
}

fn add_qc(root: &str) {
    let dir = format!("{root}/postman/environments");
    let local = std::fs::read_to_string(format!("{dir}/LOCAL.environment.yaml")).unwrap();
    std::fs::write(
        format!("{dir}/QC.environment.yaml"),
        local.replace("name: LOCAL", "name: QC"),
    )
    .unwrap();
}

#[test]
fn given_multiple_environments_when_no_port_then_error_asks_for_dash_e() {
    let ws = clone_ws();
    add_qc(&ws.root);
    let error = environment(&ws.root, EnvironmentChoice::Unchosen, &FAIL_ON_AMBIGUITY).unwrap_err();
    assert_eq!(error.message, "multiple environments exist; pass -e <NAME>");
    assert_eq!(error.details, ["available:", "  LOCAL", "  QC"]);
}

#[test]
fn given_multiple_environments_when_port_supplied_then_port_is_asked() {
    let ws = clone_ws();
    add_qc(&ws.root);
    let port = SpyPort::default();
    let env = environment(&ws.root, EnvironmentChoice::Unchosen, &port).unwrap();
    assert_eq!(env.unwrap().name, "LOCAL");
    assert_eq!(
        *port.environment_calls.borrow(),
        [vec!["LOCAL".to_string(), "QC".to_string()]]
    );
}

#[test]
fn given_no_environments_when_unchosen_then_none() {
    let ws = clone_ws();
    std::fs::remove_dir_all(format!("{}/postman/environments", ws.root)).unwrap();
    assert_eq!(
        environment(&ws.root, EnvironmentChoice::Unchosen, &FAIL_ON_AMBIGUITY).unwrap(),
        None
    );
    let error = environment(
        &ws.root,
        EnvironmentChoice::Named("x".into()),
        &FAIL_ON_AMBIGUITY,
    )
    .unwrap_err();
    assert_eq!(error.details, ["no environments exist"]);
}
