//! `preman run` on a sql-request: the built binary against a copy of `tests/fixtures/sql-ws`, whose
//! `shop.db` is `seed.sql` built for SQLite (record 131). The copy takes every write, so the
//! fixture stays as committed.
//!
//! The live checks are `#[ignore]`d: each reads a url from the environment and expects the server
//! seeded from `seed.sql`.

use std::path::Path;
use std::process::{Command, Output};

const LIVE_URLS: [(&str, &str, &str); 3] = [
    ("mysql", "mysqlUrl", "PREMAN_SQL_MYSQL_URL"),
    ("tidb", "tidbUrl", "PREMAN_SQL_TIDB_URL"),
    ("postgres", "postgresUrl", "PREMAN_SQL_POSTGRES_URL"),
];

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("a target dir");
    for entry in std::fs::read_dir(from).expect("the fixture") {
        let entry = entry.expect("an entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("a file type").is_dir() {
            copy(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).expect("a copy");
        }
    }
}

/// A fresh copy of the fixture, with one more request written into it as `(path, yaml)`.
struct Workspace {
    dir: tempfile::TempDir,
}

impl Workspace {
    fn new(request: Option<(&str, &str)>) -> Self {
        let dir = tempfile::tempdir().expect("a temp dir");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/sql-ws");
        copy(&fixture, &dir.path().join("ws"));
        if let Some((path, yaml)) = request {
            std::fs::write(dir.path().join("ws").join(path), yaml).expect("the extra request");
        }
        Self { dir }
    }

    fn preman(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_preman"))
            .args(args)
            .args(["-e", "local"])
            .current_dir(self.dir.path().join("ws"))
            .env("PREMAN_PROFILE_DIR", self.dir.path().join("profile"))
            .env("NO_COLOR", "1")
            .env_remove("FORCE_COLOR")
            .output()
            .expect("run preman")
    }

    /// The statuses of merchant 1207's orders, read back through preman itself.
    fn statuses(&self, extra: &[&str]) -> Vec<String> {
        let mut args = vec!["run", "shop/Orders By Merchant", "--json"];
        args.extend_from_slice(extra);
        let output = self.preman(&args);
        let report: serde_json::Value =
            serde_json::from_slice(&output.stdout).expect("a JSON report");
        report["result"]["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .map(|row| row[1].as_str().unwrap_or_default().to_owned())
            .collect()
    }
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn given_a_select_when_run_then_rows_print_as_a_table_and_exit_0() {
    let ws = Workspace::new(None);

    let output = ws.preman(&["run", "shop/Orders By Merchant"]);

    let printed = stdout(&output);
    assert_eq!(output.status.code(), Some(0), "{printed}");
    assert!(
        printed.contains("shop/Orders By Merchant  →  SQL shop"),
        "{printed}"
    );
    assert!(printed.contains("✓ OK 4 rows"), "{printed}");
    assert!(
        printed.contains("1002  paid      89000.5  gift wrap   2026-12-02"),
        "{printed}"
    );
    assert!(printed.contains("1 test · 1 passed"), "{printed}");
}

#[test]
fn given_tokens_when_run_then_the_table_is_quoted_and_the_value_is_bound() {
    let ws = Workspace::new(None);

    let output = ws.preman(&["run", "shop/Orders By Merchant", "--json"]);

    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("a JSON report");
    assert_eq!(report["protocol"], "sql");
    assert_eq!(
        report["query"],
        "SELECT id, status, amount, note, created_at\nFROM \"orders\"\nWHERE merchant_id = ?\nORDER BY id"
    );
    assert_eq!(report["params"], serde_json::json!(["1207"]));
}

#[test]
fn given_mutations_enabled_without_commit_when_run_then_rolled_back() {
    let ws = Workspace::new(None);

    let output = ws.preman(&["run", "shop/Mark Shipped"]);

    let printed = stdout(&output);
    assert_eq!(output.status.code(), Some(0), "{printed}");
    assert!(
        printed.contains("✓ ROLLED BACK 2 rows changed"),
        "{printed}"
    );
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("run with --commit to keep the change")
            || printed.contains("run with --commit to keep the change"),
        "{printed}"
    );
    assert_eq!(ws.statuses(&[]), ["paid", "paid", "refunded", "pending"]);
}

#[test]
fn given_commit_flag_when_update_then_rows_persist() {
    let ws = Workspace::new(None);

    let output = ws.preman(&["run", "shop/Mark Shipped", "--commit"]);

    let printed = stdout(&output);
    assert_eq!(output.status.code(), Some(0), "{printed}");
    assert!(printed.contains("✓ COMMITTED 2 rows changed"), "{printed}");
    assert_eq!(
        ws.statuses(&[]),
        ["shipped", "shipped", "refunded", "pending"]
    );
}

#[test]
fn given_read_only_when_update_then_server_refuses_with_exit_3() {
    let ws = Workspace::new(None);

    let output = ws.preman(&["run", "shop/Cancel Pending"]);

    let printed = stdout(&output);
    assert_eq!(output.status.code(), Some(3), "{printed}");
    assert!(
        printed.contains("the statement changes data, and this request is read-only"),
        "{printed}"
    );
    assert_eq!(ws.statuses(&[]), ["paid", "paid", "refunded", "pending"]);
}

#[test]
fn given_an_unknown_column_when_run_then_it_exits_3_and_names_the_line() {
    let ws = Workspace::new(None);

    let output = ws.preman(&["run", "shop/Missing Column"]);

    let printed = stdout(&output);
    assert_eq!(output.status.code(), Some(3), "{printed}");
    assert!(printed.contains("no such column: merchant"), "{printed}");
    assert!(printed.contains("at line 2 of the query"), "{printed}");
}

#[test]
fn given_unknown_connection_when_run_then_details_list_names() {
    let ws = Workspace::new(None);

    let output = ws.preman(&["run", "shop/Orders By Merchant", "--var", "db=orders"]);

    let all = format!(
        "{}{}",
        stdout(&output),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.status.code(), Some(1), "{all}");
    assert!(all.contains("no connection named \"orders\""), "{all}");
    assert!(
        all.contains("connections: shop, mysql, tidb, postgres, perf_db"),
        "{all}"
    );
}

#[test]
fn given_two_statements_when_run_then_error_lists_both_starts() {
    let ws = Workspace::new(Some((
        "postman/collections/shop/Two.request.yaml",
        "$kind: sql-request\nname: Two\nconnection: shop\nquery: |-\n  SELECT 1;\n    SELECT 2\n",
    )));

    let output = ws.preman(&["run", "shop/Two"]);

    let all = format!(
        "{}{}",
        stdout(&output),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.status.code(), Some(1), "{all}");
    assert!(
        all.contains("the query holds 2 statements, and a SQL request runs one"),
        "{all}"
    );
    assert!(
        all.contains("statements start at line 1 column 1, line 2 column 3"),
        "{all}"
    );
}

#[test]
fn given_the_sql_fixture_when_linted_then_it_is_clean() {
    let ws = Workspace::new(None);

    let output = ws.preman(&["lint"]);

    let printed = stdout(&output);
    assert_eq!(output.status.code(), Some(0), "{printed}");
    assert!(printed.contains("4 requests checked"), "{printed}");
}

#[test]
fn given_a_value_token_in_the_select_list_when_linted_then_it_warns() {
    let ws = Workspace::new(Some((
        "postman/collections/shop/Pick.request.yaml",
        "$kind: sql-request\nname: Pick\nconnection: shop\nquery: SELECT {{table}} FROM orders\n",
    )));

    let output = ws.preman(&["lint"]);

    let printed = stdout(&output);
    assert!(
        printed.contains("{{table}} in the select list is sent as a value"),
        "{printed}"
    );
    assert!(
        printed.contains("write \"{{table}}\" to name a column"),
        "{printed}"
    );
}

/// Every request on each live server whose url is set, the way a user runs them.
#[test]
#[ignore = "needs MySQL, TiDB or Postgres seeded from seed.sql; set PREMAN_SQL_*_URL"]
fn given_live_servers_when_the_shop_runs_then_each_answers_as_sqlite_does() {
    let mut ran = 0;
    for (connection, variable, env) in LIVE_URLS {
        let Ok(url) = std::env::var(env) else {
            continue;
        };
        ran += 1;
        let ws = Workspace::new(None);
        let vars = [
            "--var".to_owned(),
            format!("{variable}={url}"),
            "--var".to_owned(),
            format!("db={connection}"),
        ];
        let vars: Vec<&str> = vars.iter().map(String::as_str).collect();
        let run = |name: &str, extra: &[&str]| {
            let mut args = vec!["run", name];
            args.extend_from_slice(&vars);
            args.extend_from_slice(extra);
            ws.preman(&args)
        };

        let select = run("shop/Orders By Merchant", &[]);
        assert_eq!(select.status.code(), Some(0), "{}", stdout(&select));
        assert!(
            stdout(&select).contains("89000.50  gift wrap"),
            "{}",
            stdout(&select)
        );

        let rolled = run("shop/Mark Shipped", &[]);
        assert!(
            stdout(&rolled).contains("✓ ROLLED BACK 2 rows changed"),
            "{}",
            stdout(&rolled)
        );
        assert_eq!(ws.statuses(&vars), ["paid", "paid", "refunded", "pending"]);

        let refused = run("shop/Cancel Pending", &[]);
        assert_eq!(refused.status.code(), Some(3), "{}", stdout(&refused));

        let missing = run("shop/Missing Column", &[]);
        assert_eq!(missing.status.code(), Some(3), "{}", stdout(&missing));
        println!(
            "{connection}: {}",
            stdout(&select).lines().nth(1).unwrap_or("")
        );
    }
    assert!(ran > 0, "set at least one of PREMAN_SQL_*_URL");
}
