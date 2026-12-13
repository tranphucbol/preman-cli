//! A mock listener's captures in the history file (record 122): kept, listed, read whole, held
//! within the workspace's limits, and added to a file an older preman wrote.

use std::path::Path;
use std::sync::Arc;

use preman_history::{
    HISTORY_FILE, History, HistoryQuery, HistorySettings, KEPT_MOCK_CALLS,
    MOCK_BYTES_PER_WORKSPACE, MockCallQuery, Origin, Ports,
};
use preman_mock::{
    AnswerKind, BodyEncoding, CapturedCall, CapturedHeader, CapturedResponse, encode_body,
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
fn given_version_2_file_when_open_then_migrated_to_3() {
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
    assert_eq!(user_version(&file), 3);

    let reopened = open(dir.path());
    assert_eq!(listed(&reopened, all()), [1]);
    assert_eq!(user_version(&file), 3);
}
