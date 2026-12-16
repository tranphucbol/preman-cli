//! Code mocks as the front ends read them (record 125, phase 0): which mock a name means, what
//! needs Node, and the lint findings a mocks folder adds to the workspace.

mod support;

use preman_api::code_mocks::{find_code_mock, list_code_mocks};
use preman_api::lint::{LintSeverity, lint_workspace, rules};
use support::{FIXTURE_HTTP_WS, add_mock, clone_of, usage};

fn write(root: &str, relative: &str, text: &str) {
    let full = std::path::Path::new(root).join(relative);
    std::fs::create_dir_all(full.parent().unwrap()).unwrap();
    std::fs::write(full, text).unwrap();
}

#[test]
fn given_http_fixture_when_listed_then_cart_api_runs_in_preman() {
    let clone = clone_of(FIXTURE_HTTP_WS);
    let report = list_code_mocks(&clone.root).unwrap();
    assert_eq!(report.mocks.len(), 1);
    let cart = &report.mocks[0];
    assert_eq!(cart.mock.name, "cart-api");
    assert!(cart.needs_node.is_empty(), "{:?}", cart.needs_node);
    assert!(cart.unknown_conditions.is_empty());
    assert!(cart.runnable());
}

#[test]
fn given_http_fixture_when_linted_then_its_mock_adds_no_finding() {
    let clone = clone_of(FIXTURE_HTTP_WS);
    let report = lint_workspace(&clone.root).unwrap();
    assert!(
        report
            .workspace
            .iter()
            .all(|f| !f.rule.starts_with("mock-")),
        "{:?}",
        report.workspace
    );
}

#[test]
fn given_require_fs_when_listed_then_mock_needs_node_with_the_line() {
    let clone = clone_of(FIXTURE_HTTP_WS);
    add_mock(&clone, "node-only");
    let report = list_code_mocks(&clone.root).unwrap();
    let mock = find_code_mock(&report, "node-only").unwrap();
    assert!(!mock.runnable());
    let sites: Vec<_> = mock
        .needs_node
        .iter()
        .map(|s| format!("{} {}:{}", s.module, s.file, s.line))
        .collect();
    assert_eq!(sites, ["fs postman/mocks/node-only/default.js:2"]);
    let lint = lint_workspace(&clone.root).unwrap();
    let finding = lint
        .workspace
        .iter()
        .find(|f| f.rule == rules::MOCK_NEEDS_NODE)
        .expect("a needs-node finding");
    assert_eq!(finding.severity, LintSeverity::Warning);
    assert_eq!(
        finding.message,
        "mock \"node-only\" needs Node: require(\"fs\") at postman/mocks/node-only/default.js:2"
    );
}

#[test]
fn given_node_prefix_and_bundled_package_when_listed_then_both_resolve() {
    let clone = clone_of(FIXTURE_HTTP_WS);
    write(
        &clone.root,
        "postman/mocks/libs/config.yaml",
        "name: Libs\n",
    );
    write(
        &clone.root,
        "postman/mocks/libs/default.js",
        "const http = require('node:http');\nconst _ = require('lodash');\n\
         const { randomUUID } = require('crypto');\n",
    );
    let report = list_code_mocks(&clone.root).unwrap();
    assert!(
        find_code_mock(&report, "libs")
            .unwrap()
            .needs_node
            .is_empty()
    );
}

#[test]
fn given_names_when_found_then_slug_then_folder_then_title() {
    let clone = clone_of(FIXTURE_HTTP_WS);
    write(
        &clone.root,
        "postman/mocks/orders/config.yaml",
        "name: Orders\nslug: order-desk\n",
    );
    write(&clone.root, "postman/mocks/orders/default.js", "");
    let report = list_code_mocks(&clone.root).unwrap();
    for name in ["order-desk", "orders", "Orders"] {
        assert_eq!(
            find_code_mock(&report, name).unwrap().mock.folder,
            "postman/mocks/orders"
        );
    }
    assert_eq!(
        find_code_mock(&report, "Cart API").unwrap().mock.name,
        "cart-api"
    );
}

#[test]
fn given_two_mocks_with_one_slug_when_found_then_error_lists_both() {
    let clone = clone_of(FIXTURE_HTTP_WS);
    for folder in ["a", "b"] {
        write(
            &clone.root,
            &format!("postman/mocks/{folder}/config.yaml"),
            "name: Twin\nslug: twin\n",
        );
    }
    let report = list_code_mocks(&clone.root).unwrap();
    let error = usage(find_code_mock(&report, "twin"));
    assert_eq!(error.message, "mock \"twin\" is ambiguous");
    assert_eq!(
        error.details,
        ["candidates:", "  postman/mocks/a", "  postman/mocks/b"]
    );
}

#[test]
fn given_unknown_name_when_found_then_error_names_the_mocks() {
    let clone = clone_of(FIXTURE_HTTP_WS);
    let report = list_code_mocks(&clone.root).unwrap();
    let error = usage(find_code_mock(&report, "nope"));
    assert_eq!(error.message, "no code mock named \"nope\"");
    assert_eq!(error.details, ["code mocks: cart-api"]);
}

#[test]
fn given_legacy_bypass_and_unknown_condition_when_linted_then_each_is_a_finding() {
    let clone = clone_of(FIXTURE_HTTP_WS);
    write(
        &clone.root,
        "postman/mocks/old.mock.json",
        "{\"name\":\"Old\"}",
    );
    write(
        &clone.root,
        "postman/mocks/proxy/config.yaml",
        "name: Proxy\noverrides:\n  bypass:\n    /*: { use: upstream }\nscenarios:\n  \
         - name: default\n    conditions:\n      weather: { sunny: true }\n",
    );
    write(&clone.root, "postman/mocks/proxy/default.js", "");
    write(
        &clone.root,
        "postman/mocks/broken/config.yaml",
        "slug: broken\n",
    );
    let lint = lint_workspace(&clone.root).unwrap();
    let rules_found: Vec<_> = lint
        .workspace
        .iter()
        .filter(|f| f.rule.starts_with("mock-"))
        .map(|f| (f.rule, f.severity))
        .collect();
    assert_eq!(
        rules_found,
        [
            (rules::MOCK_MANIFEST, LintSeverity::Error),
            (rules::MOCK_LEGACY, LintSeverity::Warning),
            (rules::MOCK_IGNORED, LintSeverity::Warning),
            (rules::MOCK_CONDITION_UNKNOWN, LintSeverity::Warning),
        ]
    );
}
