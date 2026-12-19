//! The engine end to end on an SQLite file in a temp dir: every behaviour the dialects share,
//! with no server to start.

mod support;

use preman_errors::Exit;
use preman_sql::{Ending, WriteMode, finish_hold, hold_is_open};
use serde_json::{Value, json};
use support::{query, run, runtime};

const SEED: &str = "
    CREATE TABLE orders (id INTEGER PRIMARY KEY, merchant_id INTEGER, state TEXT, note TEXT, amount REAL, raw BLOB);
    INSERT INTO orders VALUES (1, 1207, 'paid', 'o''brien', 12.5, x'00ff');
    INSERT INTO orders VALUES (2, 1207, 'refunded', NULL, 3, NULL);
    INSERT INTO orders VALUES (3, 88, 'paid', 'second', 9007199254740993, NULL);
";

fn database() -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("shop.db");
    let connection = rusqlite::Connection::open(&path).expect("a database");
    connection.execute_batch(SEED).expect("the seed runs");
    (dir, format!("sqlite:{}", path.display()))
}

#[test]
fn given_select_with_tokens_when_run_then_rows_come_back_as_json() {
    let (_dir, url) = database();
    let result = runtime()
        .block_on(run(query(
            &url,
            "SELECT id, note, amount, raw FROM {{table}} WHERE merchant_id = {{merchant}} AND note LIKE '%{{q}}%'",
            &[("table", "orders"), ("merchant", "1207"), ("q", "o'b")],
            WriteMode::ReadOnly,
        )))
        .expect("the select runs");
    assert_eq!(
        result
            .columns
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>(),
        ["id", "note", "amount", "raw"]
    );
    assert_eq!(
        result.rows,
        vec![vec![json!(1), json!("o'brien"), json!(12.5), json!("AP8=")]]
    );
    assert_eq!(result.ending, Ending::ReadOnly);
    assert_eq!(
        result.records(),
        json!([{ "id": 1, "note": "o'brien", "amount": 12.5, "raw": "AP8=" }])
    );
}

#[test]
fn given_big_integer_when_read_then_text_keeps_every_digit() {
    let (_dir, url) = database();
    let result = runtime()
        .block_on(run(query(
            &url,
            "SELECT 9007199254740993 AS id",
            &[],
            WriteMode::ReadOnly,
        )))
        .expect("the select runs");
    assert_eq!(result.rows[0][0], Value::String("9007199254740993".into()));
}

#[test]
fn given_row_limit_when_result_is_longer_then_rows_are_cut_and_truncated_is_true() {
    let (_dir, url) = database();
    let mut limited = query(
        &url,
        "SELECT id FROM orders ORDER BY id",
        &[],
        WriteMode::ReadOnly,
    );
    limited.settings.row_limit = 2;
    let result = runtime().block_on(run(limited)).expect("the select runs");
    assert_eq!(result.rows, vec![vec![json!(1)], vec![json!(2)]]);
    assert!(result.truncated);
}

#[test]
fn given_read_only_when_update_then_server_refuses_with_exit_3() {
    let (_dir, url) = database();
    let error = runtime()
        .block_on(run(query(
            &url,
            "UPDATE orders SET state = 'x'",
            &[],
            WriteMode::ReadOnly,
        )))
        .expect_err("a read-only request refuses a write");
    assert_eq!(error.exit_code, Exit::Business);
    assert!(error.message.contains("read-only"), "{}", error.message);
}

#[test]
fn given_mutations_enabled_without_commit_when_run_then_rolled_back() {
    let (_dir, url) = database();
    let runtime = runtime();
    let result = runtime
        .block_on(run(query(
            &url,
            "UPDATE orders SET state = 'void' WHERE merchant_id = 1207",
            &[],
            WriteMode::Rollback,
        )))
        .expect("the update runs");
    assert_eq!(result.rows_affected, Some(2));
    assert_eq!(result.ending, Ending::RolledBack);
    let after = runtime
        .block_on(run(query(
            &url,
            "SELECT count(*) FROM orders WHERE state = 'void'",
            &[],
            WriteMode::ReadOnly,
        )))
        .expect("the count runs");
    assert_eq!(after.rows[0][0], json!(0));
}

#[test]
fn given_commit_flag_when_update_then_rows_persist() {
    let (_dir, url) = database();
    let runtime = runtime();
    let result = runtime
        .block_on(run(query(
            &url,
            "UPDATE orders SET state = {{state}} WHERE id = 1",
            &[("state", "void")],
            WriteMode::Commit,
        )))
        .expect("the update runs");
    assert_eq!(result.ending, Ending::Committed);
    let after = runtime
        .block_on(run(query(
            &url,
            "SELECT state FROM orders WHERE id = 1",
            &[],
            WriteMode::ReadOnly,
        )))
        .expect("the select runs");
    assert_eq!(after.rows[0][0], json!("void"));
}

#[test]
fn given_held_write_when_committed_then_rows_persist() {
    let (_dir, url) = database();
    let runtime = runtime();
    let result = runtime
        .block_on(run(query(
            &url,
            "DELETE FROM orders WHERE id = 2",
            &[],
            WriteMode::Hold,
        )))
        .expect("the delete runs");
    let Ending::Held { id, seconds } = result.ending else {
        panic!("a held write stays open, got {:?}", result.ending);
    };
    assert_eq!(seconds, preman_sql::HOLD_SECONDS);
    assert!(hold_is_open(id));
    assert_eq!(
        finish_hold(id, true).expect("the commit runs"),
        Ending::Committed
    );
    assert!(!hold_is_open(id));
    assert!(finish_hold(id, true).is_err());
    let after = runtime
        .block_on(run(query(
            &url,
            "SELECT count(*) FROM orders",
            &[],
            WriteMode::ReadOnly,
        )))
        .expect("the count runs");
    assert_eq!(after.rows[0][0], json!(2));
}

#[test]
fn given_held_write_when_rolled_back_then_rows_stay() {
    let (_dir, url) = database();
    let runtime = runtime();
    let result = runtime
        .block_on(run(query(&url, "DELETE FROM orders", &[], WriteMode::Hold)))
        .expect("the delete runs");
    let Ending::Held { id, .. } = result.ending else {
        panic!("a held write stays open");
    };
    assert_eq!(
        finish_hold(id, false).expect("the rollback runs"),
        Ending::RolledBack
    );
    let after = runtime
        .block_on(run(query(
            &url,
            "SELECT count(*) FROM orders",
            &[],
            WriteMode::ReadOnly,
        )))
        .expect("the count runs");
    assert_eq!(after.rows[0][0], json!(3));
}

#[test]
fn given_syntax_error_when_run_then_exit_is_3_with_the_server_text() {
    let (_dir, url) = database();
    let error = runtime()
        .block_on(run(query(&url, "SELEC 1", &[], WriteMode::ReadOnly)))
        .expect_err("the server refuses it");
    assert_eq!(error.exit_code, Exit::Business);
    assert!(error.message.contains("syntax error"), "{}", error.message);
}

#[test]
fn given_missing_file_when_run_then_exit_is_1_and_nothing_is_created() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("typo.db");
    let error = runtime()
        .block_on(run(query(
            &format!("sqlite:{}", path.display()),
            "SELECT 1",
            &[],
            WriteMode::ReadOnly,
        )))
        .expect_err("a missing file is an error");
    assert_eq!(error.exit_code, Exit::Cli);
    assert!(!path.exists());
}

#[test]
fn given_cancel_when_statement_runs_then_it_stops() {
    let (_dir, url) = database();
    let slow = query(
        &url,
        "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n) SELECT count(*) FROM n",
        &[],
        WriteMode::ReadOnly,
    );
    let cancel = Box::pin(async {
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        preman_errors::PremanError::new("cancelled")
    });
    let started = std::time::Instant::now();
    let error = runtime()
        .block_on(preman_sql::run(slow, cancel))
        .expect_err("the run is cancelled");
    assert_eq!(error.message, "cancelled");
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
}
