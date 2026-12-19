//! Live checks against real servers, ignored by default (record 131, decision 15). Each reads
//! its url from the environment and is skipped when it is unset:
//!
//! ```text
//! PREMAN_SQL_MYSQL_URL=mysql://root:pw@127.0.0.1:3306/shop
//! PREMAN_SQL_TIDB_URL=tidb://root@127.0.0.1:4000/shop
//! PREMAN_SQL_POSTGRES_URL=postgres://postgres:pw@127.0.0.1:5432/shop?sslmode=disable
//! cargo test -p preman-sql --test live -- --ignored
//! ```

mod support;

use preman_errors::Exit;
use preman_sql::{Ending, WriteMode, finish_hold};
use serde_json::{Value, json};
use support::{query, run, runtime};

const MYSQL_URL: &str = "PREMAN_SQL_MYSQL_URL";
const TIDB_URL: &str = "PREMAN_SQL_TIDB_URL";
const POSTGRES_URL: &str = "PREMAN_SQL_POSTGRES_URL";

fn urls() -> Vec<(&'static str, String)> {
    [MYSQL_URL, TIDB_URL, POSTGRES_URL]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok().map(|url| (name, url)))
        .collect()
}

/// Runs `sql` and expects it to succeed.
fn exec(url: &str, sql: &str, write: WriteMode) -> preman_sql::SqlResult {
    runtime()
        .block_on(run(query(url, sql, &[], write)))
        .unwrap_or_else(|error| panic!("{sql}: {} {:?}", error.message, error.details))
}

/// A fresh table `name` holding three orders.
fn seed(url: &str, name: &str) {
    exec(
        url,
        &format!("DROP TABLE IF EXISTS {name}"),
        WriteMode::Commit,
    );
    exec(
        url,
        &format!(
            "CREATE TABLE {name} (id BIGINT PRIMARY KEY, merchant_id INT, state VARCHAR(20), \
             note VARCHAR(40), amount DECIMAL(30, 10), meta JSON, created DATE)"
        ),
        WriteMode::Commit,
    );
    exec(
        url,
        &format!(
            "INSERT INTO {name} VALUES \
             (1, 1207, 'paid', 'o''brien', 12345678901234567890.0123456789, '{{\"tier\": 2}}', '2026-12-19'), \
             (2, 1207, 'refunded', NULL, 3, NULL, NULL), \
             (9007199254740993, 88, 'paid', 'second', 1, NULL, NULL)"
        ),
        WriteMode::Commit,
    );
}

#[test]
#[ignore = "needs live servers; set PREMAN_SQL_*_URL"]
fn given_live_servers_when_select_binds_tokens_then_values_keep_their_digits() {
    for (name, url) in urls() {
        let table = "preman_live_select";
        seed(&url, table);
        let result = runtime()
            .block_on(run(query(
                &url,
                "SELECT id, note, amount, meta, created FROM {{table}} WHERE merchant_id = {{merchant}} AND note LIKE '%{{q}}%'",
                &[("table", table), ("merchant", "1207"), ("q", "o'b")],
                WriteMode::ReadOnly,
            )))
            .unwrap_or_else(|error| panic!("{name}: {} {:?}", error.message, error.details));
        assert_eq!(result.rows.len(), 1, "{name}");
        let row = &result.rows[0];
        assert_eq!(row[0], json!(1), "{name}");
        assert_eq!(row[1], json!("o'brien"), "{name}");
        assert_eq!(
            row[2],
            json!("12345678901234567890.0123456789"),
            "{name}: DECIMAL keeps every digit"
        );
        assert_eq!(row[3], json!({ "tier": 2 }), "{name}: JSON is parsed");
        assert_eq!(row[4], json!("2026-12-19"), "{name}");
        assert_eq!(result.ending, Ending::ReadOnly, "{name}");
        let big = exec(
            &url,
            &format!("SELECT id FROM {table} WHERE merchant_id = 88"),
            WriteMode::ReadOnly,
        );
        assert_eq!(
            big.rows[0][0],
            Value::String("9007199254740993".into()),
            "{name}"
        );
        eprintln!("{name}: {} ok in {} ms", result.server, result.duration_ms);
    }
}

#[test]
#[ignore = "needs live servers; set PREMAN_SQL_*_URL"]
fn given_live_servers_when_read_only_refuses_writes_then_exit_is_3_and_rows_stay() {
    for (name, url) in urls() {
        let table = "preman_live_readonly";
        seed(&url, table);
        for sql in [
            format!("UPDATE {table} SET state = 'void'"),
            format!("DROP TABLE {table}"),
        ] {
            let error = runtime()
                .block_on(run(query(&url, &sql, &[], WriteMode::ReadOnly)))
                .expect_err("a read-only request refuses a write");
            assert_eq!(
                error.exit_code,
                Exit::Business,
                "{name}: {sql}: {}",
                error.message
            );
        }
        let count = exec(
            &url,
            &format!("SELECT count(*) FROM {table} WHERE state = 'paid'"),
            WriteMode::ReadOnly,
        );
        assert_eq!(count.rows[0][0], json!(2), "{name}");
    }
}

#[test]
#[ignore = "needs live servers; set PREMAN_SQL_*_URL"]
fn given_live_servers_when_writes_roll_back_commit_or_hold_then_rows_follow() {
    for (name, url) in urls() {
        let table = "preman_live_writes";
        seed(&url, table);
        let rolled = exec(
            &url,
            &format!("UPDATE {table} SET state = 'void' WHERE merchant_id = 1207"),
            WriteMode::Rollback,
        );
        assert_eq!(rolled.rows_affected, Some(2), "{name}");
        assert_eq!(rolled.ending, Ending::RolledBack, "{name}");
        let count = |state: &str| {
            exec(
                &url,
                &format!("SELECT count(*) FROM {table} WHERE state = '{state}'"),
                WriteMode::ReadOnly,
            )
            .rows[0][0]
                .clone()
        };
        assert_eq!(
            count("void"),
            json!(0),
            "{name}: a rollback leaves the rows"
        );

        let held = exec(
            &url,
            &format!("UPDATE {table} SET state = 'held' WHERE id = 1"),
            WriteMode::Hold,
        );
        let Ending::Held { id, .. } = held.ending else {
            panic!("{name}: a held write stays open");
        };
        let ending = finish_hold(id, true).expect("the commit runs");
        assert_eq!(ending, Ending::Committed, "{name}");
        assert_eq!(count("held"), json!(1), "{name}: a committed hold persists");

        exec(
            &url,
            &format!("DELETE FROM {table} WHERE id = 2"),
            WriteMode::Commit,
        );
        assert_eq!(count("refunded"), json!(0), "{name}: a commit persists");
    }
}

#[test]
#[ignore = "needs live servers; set PREMAN_SQL_*_URL"]
fn given_live_servers_when_errors_happen_then_exit_codes_follow_decision_12() {
    for (name, url) in urls() {
        let error = runtime()
            .block_on(run(query(
                &url,
                "SELECT nope FROM preman_live_missing_table",
                &[],
                WriteMode::ReadOnly,
            )))
            .expect_err("the server refuses it");
        assert_eq!(error.exit_code, Exit::Business, "{name}: {}", error.message);
        eprintln!("{name}: {} {:?}", error.message, error.details);

        let mut slow = query(&url, sleep_sql(name), &[], WriteMode::ReadOnly);
        slow.settings.timeout_ms = 300;
        let started = std::time::Instant::now();
        let timeout = runtime().block_on(run(slow));
        match timeout {
            Err(error) => {
                assert_eq!(
                    error.exit_code,
                    Exit::Transport,
                    "{name}: {}",
                    error.message
                );
                assert!(
                    error.message.contains("timeout"),
                    "{name}: {}",
                    error.message
                );
            }
            Ok(result) => panic!("{name}: the sleep finished: {:?}", result.rows),
        }
        assert!(
            started.elapsed() < std::time::Duration::from_secs(5),
            "{name}"
        );

        let mut unreachable = url.clone();
        unreachable = unreachable.replacen("127.0.0.1", "127.0.0.2", 1);
        let mut dead = query(&unreachable, "SELECT 1", &[], WriteMode::ReadOnly);
        dead.settings.timeout_ms = 1000;
        let error = runtime().block_on(run(dead)).expect_err("nobody listens");
        assert_eq!(
            error.exit_code,
            Exit::Transport,
            "{name}: {}",
            error.message
        );
    }
}

#[test]
#[ignore = "needs live servers; set PREMAN_SQL_*_URL"]
fn given_live_servers_when_row_limit_is_set_then_rows_are_cut() {
    for (name, url) in urls() {
        let table = "preman_live_limit";
        seed(&url, table);
        let mut limited = query(
            &url,
            &format!("SELECT id FROM {table} ORDER BY id"),
            &[],
            WriteMode::ReadOnly,
        );
        limited.settings.row_limit = 2;
        let result = runtime().block_on(run(limited)).expect("the select runs");
        assert_eq!(result.rows.len(), 2, "{name}");
        assert!(result.truncated, "{name}");
    }
}

fn sleep_sql(name: &str) -> &'static str {
    if name == POSTGRES_URL {
        "SELECT pg_sleep(5)"
    } else {
        // SLEEP and BENCHMARK return early without an error when max_execution_time stops them.
        "SELECT count(*) FROM information_schema.columns a, information_schema.columns b, \
         information_schema.columns c"
    }
}

fn probe(url: &str) -> preman_sql::ProbeOutcome {
    runtime().block_on(preman_sql::probe(
        url.to_owned(),
        std::path::PathBuf::from("/"),
        preman_tls::certs::TlsCertOptions::default(),
        5000,
        Box::pin(std::future::pending()),
    ))
}

/// The password of `url` replaced, so the server refuses it.
fn wrong_password(url: &str) -> String {
    let (head, tail) = url.split_once('@').expect("a url with user info");
    let (scheme, user_info) = head.split_once("://").expect("a url with a scheme");
    let user = user_info.split(':').next().unwrap_or(user_info);
    format!("{scheme}://{user}:not-the-password@{tail}")
}

#[test]
#[ignore = "needs live servers"]
fn given_live_servers_when_tested_then_each_names_its_server_and_tls() {
    for (name, url) in urls() {
        let outcome = probe(&url);
        let probe = outcome
            .result
            .unwrap_or_else(|error| panic!("{name}: {} {:?}", error.message, error.details));
        let expected = match name {
            TIDB_URL => "TiDB v",
            POSTGRES_URL => "Postgres ",
            _ => "MySQL ",
        };
        assert!(
            probe.server.starts_with(expected),
            "{name}: {}",
            probe.server
        );
        assert_eq!(probe.tls, Some(preman_sql::TlsFacts::Off), "{name}");
    }
}

#[test]
#[ignore = "needs live servers"]
fn given_a_wrong_password_when_tested_then_the_servers_message_and_code_come_back() {
    for (name, url) in urls() {
        let error = probe(&wrong_password(&url))
            .result
            .expect_err("a wrong password is refused");
        assert_eq!(error.exit_code, Exit::Business, "{name}: {}", error.message);
        let code = &error.details[0];
        let expected = match name {
            TIDB_URL => "TiDB 1045, SQLSTATE 28000",
            POSTGRES_URL => "Postgres SQLSTATE 28P01",
            _ => "MySQL 1045, SQLSTATE 28000",
        };
        assert_eq!(code, expected, "{name}: {}", error.message);
    }
}

#[test]
#[ignore = "needs a live MySQL"]
fn given_mysql_with_tls_required_when_tested_then_the_tls_version_comes_back_unchecked() {
    let Ok(url) = std::env::var(MYSQL_URL) else {
        return;
    };
    let separator = if url.contains('?') { '&' } else { '?' };
    let probe = probe(&format!("{url}{separator}ssl-mode=REQUIRED"))
        .result
        .unwrap_or_else(|error| panic!("{} {:?}", error.message, error.details));
    let Some(preman_sql::TlsFacts::On { version, check }) = probe.tls else {
        panic!("TLS is on: {:?}", probe.tls);
    };
    assert!(version.is_some_and(|v| v.starts_with("TLSv")));
    assert_eq!(check, preman_sql::CertCheck::NotChecked);
}
