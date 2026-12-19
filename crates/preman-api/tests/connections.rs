//! The connections the app edits (record 134), on a clone of `tests/fixtures/sql-ws`.

mod support;

use preman_api::connections::{self, VariableSource};
use preman_errors::Exit;
use preman_workspace::paths::personal_environments_dir_for;

const FIXTURE_SQL_WS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/sql-ws");

fn connections_file(root: &str) -> String {
    std::fs::read_to_string(format!("{root}/.postman/connections.yaml")).expect("connections")
}

fn write_connections(root: &str, text: &str) {
    std::fs::write(format!("{root}/.postman/connections.yaml"), text).expect("connections");
}

fn personal_environment(root: &str, name: &str, values: &str) -> String {
    let dir = personal_environments_dir_for(root);
    std::fs::create_dir_all(&dir).expect("personal dir");
    let file = format!("{dir}/{name}.environment.yaml");
    std::fs::write(&file, format!("name: {name}\nvalues:\n{values}")).expect("personal env");
    file
}

const ORDERS: &str = "orders_db:\n  url: mysql://app:s3cr%40t@orders-qc.db.internal:3306/orders?ssl-mode=VERIFY_IDENTITY\n  label: Orders on QC\n";

#[test]
fn given_a_resolving_url_when_placed_then_the_host_and_port_come_back() {
    let clone = support::clone_of(FIXTURE_SQL_WS);
    let mut text = connections_file(&clone.root);
    text.push_str(ORDERS);
    write_connections(&clone.root, &text);
    let places = connections::places(&clone.root, Some("local")).expect("places");
    let names: Vec<&str> = places.iter().map(|place| place.name.as_str()).collect();
    assert_eq!(
        names,
        ["shop", "mysql", "tidb", "postgres", "perf_db", "orders_db"]
    );
    assert_eq!(places[0].place.as_deref(), Some("shop.db"));
    assert_eq!(places[0].database, Some("sqlite"));
    assert_eq!(places[1].missing, ["mysqlUrl"]);
    assert_eq!(places[1].place, None);
    assert_eq!(
        places[5].place.as_deref(),
        Some("orders-qc.db.internal:3306")
    );
    assert_eq!(
        places[5].url,
        "mysql://app:•••••@orders-qc.db.internal:3306/orders?ssl-mode=VERIFY_IDENTITY"
    );
}

#[test]
fn given_a_variable_password_when_read_then_its_layer_is_named() {
    let clone = support::clone_of(FIXTURE_SQL_WS);
    write_connections(
        &clone.root,
        "orders_db:\n  url: \"mysql://app:{{ordersPw}}@{{host}}:3306/orders\"\n",
    );
    personal_environment(&clone.root, "qc", "  - key: ordersPw\n    value: hunter2\n");
    let detail = connections::read(&clone.root, "orders_db", Some("qc")).expect("detail");
    assert_eq!(detail.url, "mysql://app:{{ordersPw}}@{{host}}:3306/orders");
    assert_eq!(
        detail.variables,
        [
            VariableSource {
                token: "ordersPw".into(),
                scope: Some("environment"),
                environment: Some("qc".into()),
                personal: true,
            },
            VariableSource {
                token: "host".into(),
                scope: None,
                environment: None,
                personal: false,
            },
        ]
    );
}

#[test]
fn given_requests_naming_through_a_variable_when_used_by_then_they_count_only_where_it_resolves() {
    let clone = support::clone_of(FIXTURE_SQL_WS);
    let uses = connections::used_by(&clone.root, "shop", Some("local")).expect("uses");
    let names: Vec<&str> = uses.iter().map(|used| used.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Orders By Merchant",
            "Mark Shipped",
            "Cancel Pending",
            "Missing Column"
        ]
    );
    assert!(
        uses.iter()
            .all(|used| used.through.as_deref() == Some("db"))
    );
    assert_eq!(uses[0].location, "shop");
    assert!(
        connections::used_by(&clone.root, "mysql", Some("local"))
            .expect("none")
            .is_empty()
    );
    assert!(
        connections::used_by(&clone.root, "shop", None)
            .expect("no env")
            .is_empty()
    );
}

#[test]
fn given_a_request_naming_it_as_written_when_used_by_then_it_counts_in_any_environment() {
    let clone = support::clone_of(FIXTURE_SQL_WS);
    let file = support::collection_path(&clone.root, &["shop", "Mark Shipped.request.yaml"]);
    let text = std::fs::read_to_string(&file).expect("request");
    std::fs::write(
        &file,
        text.replace("connection: \"{{db}}\"", "connection: mysql"),
    )
    .expect("rewritten");
    let uses = connections::used_by(&clone.root, "mysql", None).expect("uses");
    assert_eq!(uses.len(), 1);
    assert_eq!(uses[0].name, "Mark Shipped");
    assert_eq!(uses[0].through, None);
    assert_eq!(
        uses[0].id,
        "postman/collections/shop/Mark Shipped.request.yaml"
    );
}

#[test]
fn given_a_literal_password_when_moved_then_the_personal_environment_holds_it_and_the_url_names_it()
{
    let clone = support::clone_of(FIXTURE_SQL_WS);
    let mut text = connections_file(&clone.root);
    text.push_str(ORDERS);
    write_connections(&clone.root, &text);
    let env = personal_environment(&clone.root, "qc", "  - key: other\n    value: x\n");
    let url = connections::read(&clone.root, "orders_db", None)
        .expect("read")
        .url;
    let moved =
        connections::move_password(&clone.root, "orders_db", &url, Some("qc")).expect("moved");
    assert_eq!(moved.variable, "ordersPw");
    assert_eq!(
        moved.url,
        "mysql://app:{{ordersPw}}@orders-qc.db.internal:3306/orders?ssl-mode=VERIFY_IDENTITY"
    );
    assert_eq!(
        connections_file(&clone.root),
        text,
        "the tab writes the url back"
    );
    let sources = connections::sources(&clone.root, &moved.url, Some("qc")).expect("sources");
    assert_eq!(sources[0].scope, Some("environment"));
    assert!(sources[0].personal);
    let env_text = std::fs::read_to_string(env).expect("env");
    assert!(env_text.contains("key: ordersPw"), "{env_text}");
    assert!(env_text.contains("value: s3cr%40t"), "{env_text}");
}

#[test]
fn given_a_shared_environment_when_moving_a_password_then_it_is_refused() {
    let clone = support::clone_of(FIXTURE_SQL_WS);
    let mut text = connections_file(&clone.root);
    text.push_str(ORDERS);
    write_connections(&clone.root, &text);
    let error = connections::move_password(
        &clone.root,
        "orders_db",
        "mysql://app:s3cr%40t@orders-qc.db.internal:3306/orders",
        Some("local"),
    )
    .expect_err("shared");
    assert_eq!(
        error.message,
        "environment \"local\" is shared, so it goes into git too"
    );
    assert_eq!(error.exit_code, Exit::Cli);
    assert_eq!(connections_file(&clone.root), text);
}

#[test]
fn given_a_missing_variable_when_tested_then_it_fails_before_connecting() {
    let clone = support::clone_of(FIXTURE_SQL_WS);
    let test = connections::test(&clone.root, "{{mysqlUrl}}", Some("local")).expect("test");
    assert!(!test.ok);
    assert_eq!(
        test.message.as_deref(),
        Some("mysqlUrl is not set in local")
    );
    assert_eq!(
        test.variable.map(|variable| variable.token),
        Some("mysqlUrl".into())
    );
}

#[test]
fn given_the_sqlite_file_when_tested_then_the_server_answers_without_tls() {
    let clone = support::clone_of(FIXTURE_SQL_WS);
    let test = connections::test(&clone.root, "sqlite:shop.db", None).expect("test");
    assert!(test.ok, "{test:?}");
    assert!(test.server.expect("server").starts_with("SQLite 3."));
    assert_eq!(test.tls, None);
    assert_eq!(test.reached.as_deref(), Some("sqlite:shop.db"));
}

#[test]
fn given_a_closed_port_when_tested_then_the_cause_reads_under_the_message() {
    let clone = support::clone_of(FIXTURE_SQL_WS);
    let test =
        connections::test(&clone.root, "mysql://root:pw@127.0.0.1:1/shop", None).expect("test");
    assert!(!test.ok);
    assert_eq!(
        test.message.as_deref(),
        Some("could not connect to MySQL at mysql://root:•••••@127.0.0.1:1/shop")
    );
    assert!(test.detail.is_some());
    assert_eq!(test.field, None);
}

#[test]
fn given_a_url_with_a_query_when_tested_then_where_it_reached_leaves_the_query_off() {
    let clone = support::clone_of(FIXTURE_SQL_WS);
    let test = connections::test(
        &clone.root,
        "postgres://app:pw@127.0.0.1:1/ledger?sslmode=disable",
        None,
    )
    .expect("test");
    assert_eq!(
        test.reached.as_deref(),
        Some("postgres://app:•••••@127.0.0.1:1/ledger")
    );
}

#[test]
fn given_a_new_connection_when_saved_then_renamed_duplicated_and_deleted_the_file_follows() {
    let clone = support::clone_of(FIXTURE_SQL_WS);
    let before = connections_file(&clone.root);
    connections::save(
        &clone.root,
        None,
        "orders_db",
        "mysql://app@orders:3306/orders",
        Some(" "),
    )
    .expect("created");
    assert_eq!(
        connections_file(&clone.root),
        format!("{before}orders_db:\n  url: mysql://app@orders:3306/orders\n")
    );
    connections::save(
        &clone.root,
        Some("orders_db"),
        "orders",
        "mysql://app@orders:3306/orders",
        None,
    )
    .expect("renamed");
    assert_eq!(
        connections::duplicate(&clone.root, "orders").expect("copy"),
        "orders_copy"
    );
    connections::delete(&clone.root, "orders").expect("deleted");
    connections::delete(&clone.root, "orders_copy").expect("deleted");
    assert_eq!(connections_file(&clone.root), before);
}
