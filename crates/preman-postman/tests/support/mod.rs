//! What `tests/support/postman-cloud.ts` gives the TypeScript suites: the captured proxy replies,
//! their ids, a stand-in for `/ws/proxy` that answers only what the real proxy answered, and a
//! temporary directory that removes itself.

#![allow(
    dead_code,
    reason = "each test file uses a different part of the support module"
)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use preman_yaml::parse::{Mode, parse};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

pub const WORKSPACE_ID: &str = "2a52db72-0b3f-45c5-8242-000000000001";
pub const ADAPTER_ID: &str = "11111111-1111-4111-8111-111111111111";
pub const GRPC_COLLECTION_ID: &str = "22222222-2222-4222-8222-222222222222";
pub const ENVIRONMENT_ID: &str = "33333333-3333-4333-8333-333333333333";

const ITEM_FIXTURES: [(&str, &str); 5] = [
    ("a0000000-0000-4000-8000-000000000001", "item-folder-legacy"),
    ("a0000000-0000-4000-8000-000000000002", "item-http-login"),
    ("a0000000-0000-4000-8000-000000000003", "item-websocket"),
    ("a0000000-0000-4000-8000-000000000004", "item-http-profile"),
    ("b0000000-0000-4000-8000-000000000001", "item-grpc-exchange"),
];
const COLLECTION_FIXTURES: [(&str, &str); 2] = [
    (ADAPTER_ID, "collection-adapter"),
    (GRPC_COLLECTION_ID, "collection-grpc"),
];
const ENVIRONMENT_FIXTURES: [(&str, &str); 1] = [(ENVIRONMENT_ID, "environment-staging")];

pub fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .map(Path::to_path_buf)
        .unwrap_or_default()
}

pub fn appdata(name: &str) -> String {
    repo()
        .join("tests/fixtures/postman-appdata")
        .join(name)
        .to_string_lossy()
        .into_owned()
}

/// A captured reply, `data` envelope and all.
pub fn cloud_fixture(name: &str) -> Value {
    let file = repo()
        .join("tests/fixtures/postman-cloud")
        .join(format!("{name}.json"));
    let text = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", file.display()))
}

/// What the converter is handed: the inside of the envelope.
pub fn detail_of(name: &str) -> Value {
    cloud_fixture(name)["data"].clone()
}

/// A number as `JSON.stringify` would write it, so `2` compares equal to `json!(2)`.
pub fn number(n: f64) -> Value {
    const SAFE: f64 = 9_007_199_254_740_991.0;
    if n.fract() == 0.0 && n.abs() <= SAFE {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "integral and within the safe range"
        )]
        let whole = n as i64;
        json!(whole)
    } else {
        json!(n)
    }
}

pub fn yaml(text: &str) -> Value {
    parse(text, Mode::Strict)
        .unwrap_or_else(|e| panic!("{e}\n{text}"))
        .to_json(&number)
}

pub fn block_on<F: std::future::Future>(future: F) -> F::Output {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap_or_else(|e| panic!("{e}"))
        .block_on(future)
}

pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new(label: &str) -> Self {
        let mut bytes = [0u8; 8];
        getrandom::fill(&mut bytes).unwrap_or_else(|e| panic!("{e}"));
        let suffix: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let dir = std::env::temp_dir().join(format!("preman-{label}-{suffix}"));
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
        Self(dir)
    }

    pub fn join(&self, part: &str) -> String {
        self.0.join(part).to_string_lossy().into_owned()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recorded {
    pub service: String,
    pub method: String,
    pub path: String,
    pub token: Option<String>,
    pub entity_type: Option<String>,
}

pub struct ProxyServer {
    pub url: String,
    pub requests: Arc<Mutex<Vec<Recorded>>>,
}

impl ProxyServer {
    pub fn requests(&self) -> Vec<Recorded> {
        self.requests.lock().map(|r| r.clone()).unwrap_or_default()
    }
}

/// `startProxyServer`: the proxy's routing and refusals, as `postman-cloud.ts` encodes them.
/// `error_name` answers every call with a `200` error envelope instead.
pub async fn start_proxy_server(error_name: Option<&'static str>) -> ProxyServer {
    start(error_name, Arc::new(AtomicUsize::new(0))).await
}

/// The same stand-in, but its first `calls` answers are a `429` with Postman's `RATE_LIMITED`
/// envelope.
pub async fn start_rate_limited_proxy_server(calls: usize) -> ProxyServer {
    start(None, Arc::new(AtomicUsize::new(calls))).await
}

async fn start(error_name: Option<&'static str>, limited: Arc<AtomicUsize>) -> ProxyServer {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let port = listener
        .local_addr()
        .unwrap_or_else(|e| panic!("{e}"))
        .port();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&requests);
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let seen = Arc::clone(&seen);
            let limited = Arc::clone(&limited);
            tokio::spawn(async move { answer(stream, &seen, error_name, &limited).await });
        }
    });
    ProxyServer {
        url: format!("http://127.0.0.1:{port}/ws/proxy"),
        requests,
    }
}

async fn answer(
    mut stream: TcpStream,
    seen: &Mutex<Vec<Recorded>>,
    error_name: Option<&str>,
    limited: &AtomicUsize,
) {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    let (head_end, length) = loop {
        let Ok(read) = stream.read(&mut chunk).await else {
            return;
        };
        if read == 0 {
            return;
        }
        buffer.extend_from_slice(&chunk[..read]);
        if let Some(at) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buffer[..at]).to_lowercase();
            let length = header(&head, "content-length")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            break (at + 4, length);
        }
    };
    while buffer.len() < head_end + length {
        let Ok(read) = stream.read(&mut chunk).await else {
            return;
        };
        if read == 0 {
            return;
        }
        buffer.extend_from_slice(&chunk[..read]);
    }
    let head = String::from_utf8_lossy(&buffer[..head_end]).into_owned();
    let lower = head.to_lowercase();
    let body: Value =
        serde_json::from_slice(&buffer[head_end..head_end + length]).unwrap_or_default();
    let text = |key: &str| body[key].as_str().unwrap_or_default().to_owned();
    let request = Recorded {
        service: text("service"),
        method: text("method"),
        path: text("path"),
        token: header(&lower, "x-access-token").map(|_| original_header(&head, "x-access-token")),
        entity_type: header(&lower, "x-entity-type")
            .map(|_| original_header(&head, "x-entity-type")),
    };
    if let Ok(mut all) = seen.lock() {
        all.push(request.clone());
    }
    let rate_limited = limited
        .try_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
            left.checked_sub(1)
        })
        .is_ok();
    let (status, reply) = match error_name {
        _ if rate_limited => (
            429,
            json!({"error": {"code": "RATE_LIMITED", "message": "Rate limit exceeded"}}),
        ),
        Some(name) => (
            200,
            json!({"error": {"name": name, "message": "refused by the fixture"}}),
        ),
        None => fixture_for(&request),
    };
    let payload = reply.to_string();
    let response = format!(
        "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{payload}",
        payload.len()
    );
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.shutdown().await;
}

fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.split("\r\n")
        .find_map(|line| line.strip_prefix(name)?.strip_prefix(':').map(str::trim))
}

fn original_header(head: &str, name: &str) -> String {
    head.split("\r\n")
        .find(|line| line.to_lowercase().starts_with(&format!("{name}:")))
        .and_then(|line| line.split_once(':'))
        .map(|(_, value)| value.trim().to_owned())
        .unwrap_or_default()
}

fn refusal(request: &Recorded, key: &str, label: &str, status: u16) -> (u16, Value) {
    let message = format!("{} may not read {}", request.service, request.path);
    (status, json!({"error": {key: label, "message": message}}))
}

fn lookup(table: &[(&str, &str)], id: &str) -> Option<Value> {
    table
        .iter()
        .find(|(key, _)| *key == id)
        .map(|(_, name)| cloud_fixture(name))
}

fn fixture_for(request: &Recorded) -> (u16, Value) {
    let invalid_service = || refusal(request, "name", "invalidServiceError", 400);
    let invalid_path = || refusal(request, "name", "invalidPathError", 404);
    let path = request.path.as_str();
    let found = |fixture: Option<Value>| fixture.map_or_else(invalid_path, |f| (200, f));
    if path == "/workspaces" {
        return if request.service == "workspaces" {
            (200, cloud_fixture("workspaces"))
        } else {
            invalid_service()
        };
    }
    if path.starts_with("/workspace/") {
        return if request.service == "sync" {
            (200, cloud_fixture("workspace"))
        } else {
            invalid_service()
        };
    }
    if let Some(id) = path.strip_prefix("/environment/") {
        return if request.service == "sync" {
            found(lookup(&ENVIRONMENT_FIXTURES, id))
        } else {
            invalid_service()
        };
    }
    let Some(rest) = path.strip_prefix("/v3/collections/") else {
        return invalid_path();
    };
    if request.service != "collection" {
        return invalid_service();
    }
    let Some((_, item)) = rest.split_once("/items/") else {
        return found(lookup(&COLLECTION_FIXTURES, rest));
    };
    let Some(fixture) = lookup(&ITEM_FIXTURES, item) else {
        return invalid_path();
    };
    match &request.entity_type {
        None => refusal(request, "code", "BAD_REQUEST", 400),
        Some(kind) if fixture["data"]["$kind"] == kind.as_str() => (200, fixture),
        Some(_) => refusal(request, "code", "RESOURCE_NOT_FOUND", 404),
    }
}
