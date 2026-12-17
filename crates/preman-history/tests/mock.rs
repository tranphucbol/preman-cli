//! A mock listener's captures in the history file (record 122): kept, listed, read whole, held
//! within the workspace's limits, and added to a file an older preman wrote.

use std::path::Path;
use std::sync::Arc;

use preman_history::{
    HISTORY_FILE, History, HistoryQuery, HistorySettings, KEPT_MOCK_CALLS,
    MOCK_BYTES_PER_WORKSPACE, MockCallQuery, MockStateChange, Origin, Ports,
};
use preman_mock::{
    AnswerKind, BodyEncoding, CapturedCall, CapturedHeader, CapturedResponse, ScriptAnswer,
    encode_body,
};
use preman_runner::wire::BodyWindow;
use rusqlite::Connection;

const ROOT: &str = "/ws";
const SESSION: &str = "mock-cli-1";
/// One body at the listener's capture limit.
const BIG_BODY: usize = 1024 * 1024;

struct Quiet;

impl Ports for Quiet {
    fn body(&self, _: &str, _: &str, _: u64, _: u64) -> Option<BodyWindow> {
        None
    }
    fn environment(&self, _: &str) -> Option<String> {
        None
    }
    fn changed(&self, _: Option<&str>) {}
    fn note(&self, _: &str) {}
}

fn open(dir: &Path) -> History {
    History::open(dir, Origin::default(), Arc::new(Quiet))
}

fn call(id: u64, path: &str, body: &[u8]) -> CapturedCall {
    let (body_text, body_encoding) = encode_body(body);
    CapturedCall {
        id,
        at: 1_700_000_000_000 + id,
        method: "POST".into(),
        path: path.into(),
        query: "tab=main".into(),
        headers: vec![CapturedHeader {
            key: "content-type".into(),
            value: "application/json".into(),
        }],
        body: body_text,
        body_encoding,
        body_size: body.len() as u64,
        clipped: false,
        remote: "127.0.0.1:50000".into(),
        answer: AnswerKind::Example {
            request_file: "postman/collections/admin/Login.request.yaml".into(),
            example_file: "postman/collections/admin/.resources/Login.resources/examples/Signed in.example.yaml".into(),
            name: "Signed in".into(),
        },
        status: 200,
        duration_ms: 3,
        response: Some(CapturedResponse::new(
            vec![CapturedHeader {
                key: "content-type".into(),
                value: "application/json".into(),
            }],
            br#"{"token":"t-1"}"#,
            1024,
        )),
    }
}

fn listed(history: &History, query: MockCallQuery) -> Vec<u64> {
    history
        .mock_calls(&query)
        .expect("the list")
        .iter()
        .map(|row| {
            history
                .mock_call(row.id)
                .expect("a read")
                .expect("the call")
                .call
                .id
        })
        .collect()
}

fn all() -> MockCallQuery {
    MockCallQuery {
        root: ROOT.into(),
        ..MockCallQuery::default()
    }
}

#[test]
fn given_kept_call_when_read_then_whole_call_returned() {
    let dir = tempfile::tempdir().expect("a dir");
    let history = open(dir.path());
    let text = call(1, "/login", br#"{"user":"a"}"#);
    let binary = CapturedCall {
        answer: AnswerKind::NoMatch,
        status: 404,
        ..call(2, "/hooks/raw", &[0xff, 0x00, 0x41])
    };
    history.observe_mock(ROOT, SESSION, &text);
    history.observe_mock(ROOT, SESSION, &binary);
    history.close();

    let rows = history.mock_calls(&all()).expect("the list");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].path, "/login");
    assert_eq!(rows[0].answer, "example");
    assert_eq!(rows[0].example.as_deref(), Some("Signed in"));
    assert_eq!(rows[1].answer, "noMatch");
    assert_eq!(rows[1].request_file, None);
    let read = history.mock_call(rows[0].id).expect("a read").expect("it");
    assert_eq!(read.root, ROOT);
    assert_eq!(read.call, text);
    let read = history.mock_call(rows[1].id).expect("a read").expect("it");
    assert_eq!(read.call.body_encoding, BodyEncoding::Base64);
    assert_eq!(read.call.body_bytes(), [0xff, 0x00, 0x41]);
    assert_eq!(history.mock_call(rows[1].id + 1).expect("a read"), None);
}

#[test]
fn given_after_and_session_when_listed_then_only_those_oldest_first() {
    let dir = tempfile::tempdir().expect("a dir");
    let history = open(dir.path());
    for id in 1..=4 {
        history.observe_mock(ROOT, SESSION, &call(id, "/a", b""));
    }
    history.observe_mock(ROOT, "mock-cli-2", &call(1, "/b", b""));
    history.observe_mock("/elsewhere", SESSION, &call(9, "/c", b""));
    history.close();

    let rows = history.mock_calls(&all()).expect("the list");
    assert_eq!(rows.len(), 5);
    let second = rows[1].id;
    assert_eq!(
        listed(
            &history,
            MockCallQuery {
                after: Some(second),
                limit: Some(2),
                ..all()
            }
        ),
        [3, 4]
    );
    assert_eq!(
        listed(
            &history,
            MockCallQuery {
                limit: Some(2),
                ..all()
            }
        ),
        [4, 1]
    );
    assert_eq!(
        listed(
            &history,
            MockCallQuery {
                session: Some("mock-cli-2".into()),
                ..all()
            }
        ),
        [1]
    );
    assert_eq!(history.clear_mock_calls(ROOT), Ok(5));
    assert!(history.mock_calls(&all()).expect("the list").is_empty());
}

#[test]
fn given_1001_calls_when_retained_then_oldest_dropped() {
    let dir = tempfile::tempdir().expect("a dir");
    let history = open(dir.path());
    for id in 1..=(KEPT_MOCK_CALLS as u64 + 1) {
        history.observe_mock(ROOT, SESSION, &call(id, "/hooks/payment", b"{}"));
    }
    history.close();
    let rows = history.mock_calls(&all()).expect("the list");
    assert_eq!(rows.len(), KEPT_MOCK_CALLS);
    let oldest = history.mock_call(rows[0].id).expect("a read").expect("it");
    assert_eq!(oldest.call.id, 2);
}

#[test]
fn given_bodies_past_the_workspace_bytes_when_retained_then_oldest_dropped() {
    let dir = tempfile::tempdir().expect("a dir");
    let history = open(dir.path());
    let body = vec![b'x'; BIG_BODY];
    let calls = MOCK_BYTES_PER_WORKSPACE / BIG_BODY as u64 + 1;
    for id in 1..=calls {
        history.observe_mock(ROOT, SESSION, &call(id, "/upload", &body));
    }
    history.observe_mock("/elsewhere", SESSION, &call(1, "/upload", &body));
    history.close();
    let rows = history.mock_calls(&all()).expect("the list");
    assert!(
        rows.len() < calls as usize,
        "{} of {calls} kept",
        rows.len()
    );
    assert_eq!(
        history
            .mock_call(rows[rows.len() - 1].id)
            .expect("a read")
            .expect("it")
            .call
            .id,
        calls
    );
    let kept: u64 = rows.iter().map(|row| row.size).sum();
    assert!(kept <= MOCK_BYTES_PER_WORKSPACE, "{kept} bytes kept");
    let elsewhere = MockCallQuery {
        root: "/elsewhere".into(),
        ..MockCallQuery::default()
    };
    assert_eq!(history.mock_calls(&elsewhere).expect("the list").len(), 1);
}

#[test]
fn given_history_off_when_observe_mock_then_nothing_written() {
    let dir = tempfile::tempdir().expect("a dir");
    let history = open(dir.path());
    history
        .apply(HistorySettings {
            enabled: false,
            ..HistorySettings::default()
        })
        .expect("settings saved");
    history.observe_mock(ROOT, SESSION, &call(1, "/login", b"{}"));
    history.close();
    let reopened = open(dir.path());
    assert!(reopened.mock_calls(&all()).expect("the list").is_empty());
}

/// The tables exactly as version 2 made them (records 095 and 105), frozen here so the test
/// keeps opening the file an older preman wrote whatever the current code creates.
const VERSION_2_SCHEMA: &str = "
CREATE TABLE entries (
    id INTEGER PRIMARY KEY, root TEXT NOT NULL, at INTEGER NOT NULL, run_key TEXT NOT NULL,
    run_id TEXT NOT NULL, iteration INTEGER NOT NULL, node_id TEXT NOT NULL, name TEXT NOT NULL,
    method TEXT, target TEXT, status TEXT, exit_code INTEGER, failure TEXT, duration_ms REAL,
    size INTEGER, environment TEXT, agent_client TEXT, agent_tool TEXT, agent_purpose TEXT,
    via TEXT NOT NULL DEFAULT 'app', detail TEXT NOT NULL, bytes INTEGER NOT NULL,
    flow_run INTEGER, flow_node TEXT
);
CREATE INDEX entries_by_root ON entries (root, id DESC);
CREATE INDEX entries_by_node ON entries (root, node_id, id DESC);
CREATE INDEX entries_by_run ON entries (run_key);
CREATE INDEX entries_by_flow_run ON entries (flow_run);
CREATE TABLE bodies (
    entry INTEGER PRIMARY KEY REFERENCES entries (id) ON DELETE CASCADE, data BLOB NOT NULL
);
CREATE TABLE activity (
    id INTEGER PRIMARY KEY, at INTEGER NOT NULL, tool TEXT NOT NULL, outcome TEXT NOT NULL,
    duration_ms INTEGER NOT NULL, client TEXT, root TEXT, target TEXT
);
CREATE INDEX activity_by_root ON activity (root, id DESC);
CREATE TABLE settings (id INTEGER PRIMARY KEY CHECK (id = 1), value TEXT NOT NULL);
CREATE TABLE flow_runs (
    id INTEGER PRIMARY KEY, key TEXT NOT NULL UNIQUE, root TEXT NOT NULL, run_id TEXT NOT NULL,
    file TEXT NOT NULL, name TEXT NOT NULL, started INTEGER NOT NULL, duration_ms REAL,
    outcome TEXT, exit_code INTEGER, stop TEXT, stop_reason TEXT, scenario TEXT,
    environment TEXT, via TEXT NOT NULL DEFAULT 'app', agent_client TEXT, agent_tool TEXT,
    agent_purpose TEXT, graph_hash TEXT NOT NULL, bytes INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX flow_runs_by_root ON flow_runs (root, id DESC);
CREATE INDEX flow_runs_by_file ON flow_runs (root, file, id DESC);
CREATE TABLE flow_events (
    run INTEGER NOT NULL REFERENCES flow_runs (id) ON DELETE CASCADE, seq INTEGER NOT NULL,
    t_ms REAL NOT NULL, node TEXT, firing INTEGER, type TEXT NOT NULL, event TEXT NOT NULL,
    PRIMARY KEY (run, seq)
);
CREATE TABLE flow_packets (
    run INTEGER NOT NULL REFERENCES flow_runs (id) ON DELETE CASCADE, packet INTEGER NOT NULL,
    bytes INTEGER NOT NULL, cut INTEGER NOT NULL, data BLOB NOT NULL, PRIMARY KEY (run, packet)
);
INSERT INTO entries (root, at, run_key, run_id, iteration, node_id, name, method, detail, bytes)
    VALUES ('/ws', 1, 'k', 'cli-1', 0, 'postman/collections/admin/Login.request.yaml', 'Login',
            'POST', '{}', 2);
INSERT INTO flow_runs (key, root, run_id, file, name, started, graph_hash)
    VALUES ('f', '/ws', 'flow-cli-1', 'postman/flows/a.flow', 'a', 1, 'h');
INSERT INTO settings (id, value) VALUES (1, '{\"enabled\":true,\"maxEntries\":42}');
PRAGMA user_version = 2;
";

fn user_version(file: &Path) -> i64 {
    Connection::open(file)
        .expect("the file")
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .expect("its version")
}

#[test]
fn given_version_2_file_when_open_then_migrated_to_4() {
    let dir = tempfile::tempdir().expect("a dir");
    let file = dir.path().join(HISTORY_FILE);
    Connection::open(&file)
        .expect("a new file")
        .execute_batch(VERSION_2_SCHEMA)
        .expect("a version 2 file");
    assert_eq!(user_version(&file), 2);

    let history = open(dir.path());
    assert!(history.enabled());
    assert_eq!(history.settings().max_entries, 42);
    let entries = history
        .list(&HistoryQuery {
            root: ROOT.into(),
            ..HistoryQuery::default()
        })
        .expect("the entries");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].name, "Login");
    let runs = history
        .flow_runs(&preman_history::FlowRunQuery {
            root: ROOT.into(),
            ..preman_history::FlowRunQuery::default()
        })
        .expect("the flow runs");
    assert_eq!(runs.len(), 1);
    history.observe_mock(ROOT, SESSION, &call(1, "/login", b"{}"));
    history.close();
    assert_eq!(user_version(&file), 4);

    let reopened = open(dir.path());
    assert_eq!(listed(&reopened, all()), [1]);
    assert_eq!(user_version(&file), 4);
}

/// The mock tables exactly as version 3 added them (record 122), on top of version 2's.
const VERSION_3_MOCKS: &str = "
CREATE TABLE mock_calls (
    id INTEGER PRIMARY KEY, root TEXT NOT NULL, session TEXT NOT NULL, at INTEGER NOT NULL,
    method TEXT NOT NULL, path TEXT NOT NULL, query TEXT, status INTEGER NOT NULL,
    answer TEXT NOT NULL, request_file TEXT, example TEXT, duration_ms INTEGER NOT NULL,
    size INTEGER NOT NULL, clipped INTEGER NOT NULL, via TEXT NOT NULL, detail TEXT NOT NULL
);
CREATE INDEX mock_calls_root_at ON mock_calls (root, at);
CREATE TABLE mock_bodies (
    call INTEGER PRIMARY KEY REFERENCES mock_calls (id) ON DELETE CASCADE, data BLOB NOT NULL
);
INSERT INTO mock_calls (root, session, at, method, path, status, answer, duration_ms, size,
    clipped, via, detail)
    VALUES ('/ws', 'mock-cli-1', 1, 'GET', '/old', 404, 'noMatch', 1, 0, 0, 'cli', '{\"callId\":7}');
PRAGMA user_version = 3;
";

fn script_call(id: u64, key: &str) -> CapturedCall {
    CapturedCall {
        answer: AnswerKind::Script(Box::new(ScriptAnswer {
            mock: "cart-api".into(),
            key: key.into(),
            scenario: "default".into(),
            session: "shared".into(),
            ..ScriptAnswer::default()
        })),
        ..call(id, "/cart", b"")
    }
}

#[test]
fn given_schema_3_when_opened_then_migrates_to_4_keeping_calls() {
    let dir = tempfile::tempdir().expect("a dir");
    let file = dir.path().join(HISTORY_FILE);
    let connection = Connection::open(&file).expect("a new file");
    connection
        .execute_batch(&VERSION_2_SCHEMA.replace("PRAGMA user_version = 2;", ""))
        .expect("version 2's tables");
    connection
        .execute_batch(VERSION_3_MOCKS)
        .expect("a version 3 file");
    drop(connection);
    assert_eq!(user_version(&file), 3);

    let history = open(dir.path());
    history.observe_mock(ROOT, SESSION, &script_call(8, "0b6f2a8e"));
    history.close();
    assert_eq!(user_version(&file), 4);
    assert_eq!(listed(&history, all()), [7, 8]);
    let rows = history.mock_calls(&all()).expect("the list");
    assert_eq!(rows[0].mock, None);
    assert_eq!(rows[1].mock.as_deref(), Some("0b6f2a8e"));
    assert_eq!(rows[1].answer, "script");
    let one = MockCallQuery {
        mock: Some("0b6f2a8e".into()),
        ..all()
    };
    assert_eq!(listed(&history, one), [8]);
}

fn change(session: &str, key: Option<&str>, value: Option<&str>, at: u64) -> MockStateChange {
    MockStateChange {
        mock: "cart".into(),
        session: session.into(),
        key: key.map(Into::into),
        value: value.map(Into::into),
        at,
        caused_by: Some("POST /cart/items".into()),
    }
}

#[test]
fn given_state_set_when_store_reopened_then_value_is_back() {
    let dir = tempfile::tempdir().expect("a dir");
    let history = open(dir.path());
    history.observe_mock_state(ROOT, &change("shared", Some("cart"), Some("[1]"), 1));
    history.observe_mock_state(ROOT, &change("shared", Some("orders"), Some("1"), 2));
    history.observe_mock_state(ROOT, &change("ann", Some("cart"), Some("[2]"), 3));
    history.observe_mock_state(ROOT, &change("shared", Some("cart"), Some("[1,3]"), 4));
    history.observe_mock_state("/other", &change("shared", Some("cart"), Some("[9]"), 5));
    history.close();

    let reopened = open(dir.path());
    let rows = reopened.mock_state(ROOT, "cart", None).expect("the state");
    let kept: Vec<(&str, &str, &str, u64)> = rows
        .iter()
        .map(|row| {
            (
                row.session.as_str(),
                row.key.as_str(),
                row.value.as_str(),
                row.changed_at,
            )
        })
        .collect();
    // A key keeps its place when set again, as pm.state.keys() lists it.
    assert_eq!(
        kept,
        [
            ("shared", "cart", "[1,3]", 4),
            ("shared", "orders", "1", 2),
            ("ann", "cart", "[2]", 3)
        ]
    );
    assert_eq!(rows[0].size, 5);
    assert_eq!(rows[0].caused_by.as_deref(), Some("POST /cart/items"));
    assert_eq!(
        reopened
            .mock_state(ROOT, "cart", Some("ann"))
            .expect("one session")
            .len(),
        1
    );
}

#[test]
fn given_delete_and_clear_when_written_then_only_those_values_go() {
    let dir = tempfile::tempdir().expect("a dir");
    let history = open(dir.path());
    history.observe_mock_state(ROOT, &change("shared", Some("cart"), Some("[1]"), 1));
    history.observe_mock_state(ROOT, &change("shared", Some("orders"), Some("1"), 2));
    history.observe_mock_state(ROOT, &change("ann", Some("cart"), Some("[2]"), 3));
    history.observe_mock_state(ROOT, &change("shared", Some("orders"), None, 4));
    history.observe_mock_state(ROOT, &change("ann", None, None, 5));
    history.close();
    let keys = |history: &History| -> Vec<String> {
        history
            .mock_state(ROOT, "cart", None)
            .expect("the state")
            .into_iter()
            .map(|row| format!("{}/{}", row.session, row.key))
            .collect()
    };
    assert_eq!(keys(&history), ["shared/cart"]);
    // Clearing the calls leaves the state; deleting it by hand removes it.
    history.clear_mock_calls(ROOT).expect("cleared");
    assert_eq!(keys(&history), ["shared/cart"]);
    assert_eq!(
        history
            .delete_mock_state(ROOT, "cart", None, None)
            .expect("deleted"),
        1
    );
    assert!(keys(&history).is_empty());
}
