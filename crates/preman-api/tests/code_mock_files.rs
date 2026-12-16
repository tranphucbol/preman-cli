//! What the app writes into a code mock's folder (record 125): a new mock as Postman makes one, a
//! scenario added to its manifest, a script saved; and what it refuses to write.

mod support;

use preman_api::code_mock_files::{
    add_scenario, code_mock_by_key, create_code_mock, read_scenario, write_scenario,
};
use preman_workspace::discover::require_workspace;
use support::{FIXTURE_HTTP_WS, clone_of, read, usage};

const CART_KEY: &str = "0b6f2a8e-5d3c-4f7a-9a51-2e8c1d4b7f60";

fn write(root: &str, relative: &str, text: &str) {
    let full = std::path::Path::new(root).join(relative);
    std::fs::create_dir_all(full.parent().unwrap()).unwrap();
    std::fs::write(full, text).unwrap();
}

#[test]
fn given_a_title_when_a_mock_is_created_then_folder_manifest_and_script_read_back_as_a_mock() {
    let clone = clone_of(FIXTURE_HTTP_WS);

    let made = create_code_mock(&clone.root, "Orders API").unwrap();
    let again = create_code_mock(&clone.root, "Orders API").unwrap();

    assert_eq!(made.mock.folder, "postman/mocks/orders-api");
    assert_eq!(again.mock.folder, "postman/mocks/orders-api-2");
    assert_eq!(made.mock.title, "Orders API");
    assert!(made.mock.enable_session);
    assert_eq!(made.mock.scenarios.len(), 1);
    assert_eq!(
        made.mock.default_scenario().file,
        "postman/mocks/orders-api/default.js"
    );
    assert_eq!(made.mock.endpoints[0].path, "/health");
    assert!(made.runnable());
    assert_ne!(made.mock.key, again.mock.key, "each mock gets its own id");
    let manifest = read(&format!(
        "{}/postman/mocks/orders-api/config.yaml",
        clone.root
    ));
    assert!(manifest.starts_with("name: Orders API\nid: "), "{manifest}");
}

#[test]
fn given_a_manifest_with_scenarios_when_one_is_added_then_the_rest_of_the_file_is_kept() {
    let clone = clone_of(FIXTURE_HTTP_WS);
    let ws = require_workspace(&clone.root).unwrap();
    let cart = code_mock_by_key(&ws, CART_KEY).unwrap().mock;
    let manifest = format!("{}/postman/mocks/cart-api/config.yaml", clone.root);
    let before = read(&manifest);

    let added = add_scenario(&ws, &cart, "timeout").unwrap();

    let after = read(&manifest);
    assert!(after.starts_with(before.trim_end()), "{after}");
    assert!(after.contains("name: timeout"), "{after}");
    let names: Vec<&str> = added
        .mock
        .scenarios
        .iter()
        .map(|s| s.name.as_str())
        .collect();
    assert_eq!(names, ["default", "slow", "flaky", "timeout"]);
    assert_eq!(
        read(&format!("{}/postman/mocks/cart-api/timeout.js", clone.root)),
        read(&format!("{}/postman/mocks/cart-api/default.js", clone.root)),
    );
}

#[test]
fn given_a_manifest_without_scenarios_when_one_is_added_then_the_default_is_written_out_first() {
    let clone = clone_of(FIXTURE_HTTP_WS);
    write(
        &clone.root,
        "postman/mocks/bare/config.yaml",
        "name: Bare\nid: bare-1\n",
    );
    write(
        &clone.root,
        "postman/mocks/bare/default.js",
        "require('http').createServer(() => {});\n",
    );
    let ws = require_workspace(&clone.root).unwrap();
    let bare = code_mock_by_key(&ws, "bare-1").unwrap().mock;

    let added = add_scenario(&ws, &bare, "slow").unwrap();

    let names: Vec<(&str, bool)> = added
        .mock
        .scenarios
        .iter()
        .map(|s| (s.name.as_str(), s.default))
        .collect();
    assert_eq!(names, [("default", true), ("slow", false)]);
    let manifest = read(&format!("{}/postman/mocks/bare/config.yaml", clone.root));
    assert!(
        manifest.starts_with("name: Bare\nid: bare-1\n"),
        "{manifest}"
    );
}

#[test]
fn given_a_bad_or_taken_name_when_a_scenario_is_added_then_nothing_is_written() {
    let clone = clone_of(FIXTURE_HTTP_WS);
    let ws = require_workspace(&clone.root).unwrap();
    let cart = code_mock_by_key(&ws, CART_KEY).unwrap().mock;
    let manifest = format!("{}/postman/mocks/cart-api/config.yaml", clone.root);
    let before = read(&manifest);

    let spaced = usage(add_scenario(&ws, &cart, "very slow"));
    let taken = usage(add_scenario(&ws, &cart, "slow"));

    assert_eq!(spaced.message, "\"very slow\" cannot name a scenario");
    assert_eq!(taken.details, ["cart-api already has a scenario \"slow\""]);
    assert_eq!(read(&manifest), before);
}

#[test]
fn given_a_scenario_when_its_script_is_saved_then_it_reads_back() {
    let clone = clone_of(FIXTURE_HTTP_WS);
    let ws = require_workspace(&clone.root).unwrap();
    let cart = code_mock_by_key(&ws, CART_KEY).unwrap().mock;

    let file = write_scenario(&cart, Some("slow"), "// slower\n").unwrap();
    let (read_file, text) = read_scenario(&cart, Some("slow")).unwrap();
    let missing = usage(read_scenario(&cart, Some("nope")));

    assert_eq!(file, "postman/mocks/cart-api/slow.js");
    assert_eq!(read_file, file);
    assert_eq!(text, "// slower\n");
    assert_eq!(missing.details, ["scenarios: default, slow, flaky"]);
}

#[test]
fn given_a_dependency_mock_when_written_then_it_is_refused() {
    let clone = clone_of(FIXTURE_HTTP_WS);
    write(
        &clone.root,
        "postman/.dependencies/mocks/payments/config.yaml",
        "name: Payments\nid: pay-1\n",
    );
    write(
        &clone.root,
        "postman/.dependencies/mocks/payments/default.js",
        "require('http').createServer(() => {});\n",
    );
    let ws = require_workspace(&clone.root).unwrap();
    let payments = code_mock_by_key(&ws, "pay-1").unwrap().mock;

    let saved = usage(write_scenario(&payments, None, "// mine\n"));
    let added = usage(add_scenario(&ws, &payments, "slow"));

    assert_eq!(
        saved.message,
        "mock \"payments\" is a dependency: preman does not edit postman/.dependencies"
    );
    assert_eq!(added.message, saved.message);
}
