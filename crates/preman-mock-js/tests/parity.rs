//! preman's answers held to Postman's (record 126). `tests/support/record-postman-mock.ts` ran
//! Postman's own code mock runtime on `tests/fixtures/mocks/parity` and wrote what it answered to
//! `tests/parity/postman-<version>.jsonl`; this replays each call at preman's runtime on the same
//! files and compares the status, the headers the script or a condition set, and the body. The
//! recordings are frozen: a change in preman that breaks one is a change from Postman.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use preman_mock::{CaptureSink, CapturedCall};
use preman_mock_js::{CodeMockOptions, CodeMockServer, MockPort};
use preman_workspace::discover::require_workspace;
use preman_workspace::mocks::code_mocks;
use serde::Deserialize;
use serde_json::Value;

const MOCK: &str = "parity";
const READ_TIMEOUT: Duration = Duration::from_secs(30);
/// Headers that say how an answer travelled rather than what it was, and preman's own.
const TRANSPORT_HEADERS: [&str; 5] = [
    "date",
    "connection",
    "keep-alive",
    "content-length",
    "transfer-encoding",
];
const PREMAN_HEADER_PREFIX: &str = "x-preman-";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Recorded {
    case: String,
    method: String,
    path: String,
    headers: serde_json::Map<String, Value>,
    body: Option<String>,
    status: u16,
    response_headers: serde_json::Map<String, Value>,
    response_body: String,
}

struct Dropped;

impl CaptureSink for Dropped {
    fn captured(&self, _call: CapturedCall) {}
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("a dir");
    for entry in std::fs::read_dir(from).expect("the fixture").flatten() {
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).expect("a file");
        }
    }
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures")
}

fn recordings() -> Vec<(String, Vec<Recorded>)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/parity");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .expect("the recordings")
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
        .collect();
    files.sort();
    assert!(!files.is_empty(), "no recording under {}", dir.display());
    files
        .into_iter()
        .map(|file| {
            let text = std::fs::read_to_string(&file).expect("a recording");
            let lines = text
                .lines()
                .filter(|line| !line.trim().is_empty())
                .map(|line| serde_json::from_str(line).expect("a recorded answer"))
                .collect();
            (
                file.file_name().unwrap().to_string_lossy().into_owned(),
                lines,
            )
        })
        .collect()
}

struct Answer {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

fn send(address: SocketAddr, recorded: &Recorded) -> Answer {
    let body = recorded.body.as_deref().unwrap_or("");
    let mut raw = format!(
        "{} {} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n",
        recorded.method, recorded.path
    );
    if recorded.body.is_some() {
        raw.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    for (key, value) in &recorded.headers {
        raw.push_str(&format!(
            "{key}: {}\r\n",
            value.as_str().unwrap_or_default()
        ));
    }
    raw.push_str("\r\n");
    raw.push_str(body);
    let mut stream = TcpStream::connect(address).expect("connect");
    stream
        .set_read_timeout(Some(READ_TIMEOUT))
        .expect("a read timeout");
    stream.write_all(raw.as_bytes()).expect("write the call");
    let mut bytes = Vec::new();
    let _ = stream.read_to_end(&mut bytes);
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let mut lines = head.lines();
    let status = lines
        .next()
        .and_then(|line| line.split(' ').nth(1))
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    let headers = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(key, value)| (key.trim().to_lowercase(), value.trim().to_string()))
        .collect();
    Answer {
        status,
        headers,
        body: body.to_string(),
    }
}

/// The headers worth comparing, each name once with its values joined as a client reads them.
fn told_headers(headers: &[(String, String)]) -> serde_json::Map<String, Value> {
    let mut told = serde_json::Map::new();
    for (key, value) in headers {
        if TRANSPORT_HEADERS.contains(&key.as_str()) || key.starts_with(PREMAN_HEADER_PREFIX) {
            continue;
        }
        let joined = match told.get(key).and_then(Value::as_str) {
            Some(before) => format!("{before}, {value}"),
            None => value.clone(),
        };
        told.insert(key.clone(), Value::String(joined));
    }
    told
}

fn same_body(recorded: &str, answered: &str) -> bool {
    match (
        serde_json::from_str::<Value>(recorded),
        serde_json::from_str::<Value>(answered),
    ) {
        (Ok(recorded), Ok(answered)) => recorded == answered,
        _ => recorded == answered,
    }
}

#[test]
fn given_postmans_recorded_answers_when_preman_runs_the_same_mock_then_each_answer_is_the_same() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let root = dir.path().join("ws");
    copy(&fixtures().join("http-ws"), &root);
    copy(
        &fixtures().join("mocks").join(MOCK),
        &root.join("postman/mocks").join(MOCK),
    );
    let root = std::fs::canonicalize(&root)
        .expect("the copy")
        .to_string_lossy()
        .into_owned();
    let ws = require_workspace(&root).expect("the workspace");
    let mock = code_mocks(&ws)
        .expect("the mocks")
        .mocks
        .into_iter()
        .find(|mock| mock.name == MOCK)
        .expect("the parity mock");
    let options = CodeMockOptions {
        port: MockPort::Any,
        ..CodeMockOptions::default()
    };
    let handle =
        CodeMockServer::start(&root, &mock, options, Arc::new(Dropped)).expect("the mock starts");

    let mut differences = Vec::new();
    for (file, recorded) in recordings() {
        for each in recorded {
            let answer = send(handle.address(), &each);
            let headers = told_headers(&answer.headers);
            if answer.status != each.status
                || headers != each.response_headers
                || !same_body(&each.response_body, &answer.body)
            {
                differences.push(format!(
                    "{file} {:?}: Postman {} {:?} {}\n  preman {} {:?} {}",
                    each.case,
                    each.status,
                    each.response_headers,
                    each.response_body,
                    answer.status,
                    headers,
                    answer.body
                ));
            }
        }
    }
    handle.stop(Duration::ZERO);
    assert!(
        differences.is_empty(),
        "preman answered differently:\n{}",
        differences.join("\n")
    );
}
