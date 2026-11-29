//! Replays `fixtures/wire.json`, written by `record/wire.mjs` from the TypeScript `invokeHttp`
//! against a raw TCP server, through `invoke_http`: the same scripted responses must give the same
//! result, and the bytes that reached the server must be the bytes Node sent (ADR-028).

use std::sync::{Arc, Mutex};

use base64::Engine;
use core_http_rs::port::body::BodyBytes;
use core_http_rs::port::cookies::CookieJar;
use core_http_rs::port::headers::KeyValue;
use core_http_rs::port::invoke::{HttpInvokeOptions, invoke_http};
use core_tls_rustls_rs::certs::empty_tls_certs;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const FIXTURE: &str = include_str!("fixtures/wire.json");
const PORT: &str = "{port}";
const DEFAULT_TIMEOUT_MS: u64 = 5000;

fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| char::from(b)).collect()
}

fn decode(data: &Value) -> Vec<u8> {
    let text = data.as_str().unwrap_or_default();
    base64::engine::general_purpose::STANDARD
        .decode(text)
        .unwrap_or_default()
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Reads one request as the recording server did: the head, then a `content-length` body or a
/// chunked one.
async fn read_request(socket: &mut TcpStream) -> Vec<u8> {
    let mut seen = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        if let Some(end) = find(&seen, b"\r\n\r\n") {
            let head = latin1(&seen[..end]).to_ascii_lowercase();
            let body = &seen[end + 4..];
            let length = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .and_then(|v| v.trim().parse::<usize>().ok());
            let complete = match length {
                Some(length) => body.len() >= length,
                None if head.contains("transfer-encoding: chunked") => {
                    find(body, b"0\r\n\r\n").is_some()
                }
                None => true,
            };
            if complete {
                return seen;
            }
        }
        match socket.read(&mut chunk).await {
            Ok(0) | Err(_) => return seen,
            Ok(n) => seen.extend_from_slice(&chunk[..n]),
        }
    }
}

async fn serve(
    listener: TcpListener,
    responses: Vec<(Vec<u8>, bool)>,
    received: Arc<Mutex<Vec<String>>>,
) {
    let mut held = Vec::new();
    let mut index = 0;
    while let Ok((mut socket, _)) = listener.accept().await {
        let request = read_request(&mut socket).await;
        if let Ok(mut list) = received.lock() {
            list.push(latin1(&request));
        }
        let (data, hold) = responses.get(index).cloned().unwrap_or_default();
        index += 1;
        let _ = socket.write_all(&data).await;
        if hold {
            held.push(socket);
        } else {
            let _ = socket.shutdown().await;
        }
    }
}

fn headers_of(request: &Value) -> Vec<KeyValue> {
    request["headers"]
        .as_array()
        .map(|list| {
            list.iter()
                .map(|h| KeyValue {
                    key: h["key"].as_str().unwrap_or_default().to_owned(),
                    value: h["value"].as_str().unwrap_or_default().to_owned(),
                    disabled: h["disabled"].as_bool(),
                })
                .collect()
        })
        .unwrap_or_default()
}

fn body_of(request: &Value) -> Option<BodyBytes> {
    match &request["body"] {
        Value::String(text) => Some(BodyBytes::Text(text.clone())),
        Value::Object(map) => map
            .get("$base64")
            .map(|data| BodyBytes::Binary(decode(data))),
        _ => None,
    }
}

async fn replay(case: &Value) -> Result<(), String> {
    let name = case["name"].as_str().unwrap_or_default();
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| e.to_string())?;
    let port = listener
        .local_addr()
        .map_err(|e| e.to_string())?
        .port()
        .to_string();
    let received = Arc::new(Mutex::new(Vec::new()));
    let refused = case["refused"].as_bool() == Some(true);
    let responses: Vec<(Vec<u8>, bool)> = case["responses"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|r| {
            let data = latin1(&decode(&r["data"])).replace(PORT, &port);
            let bytes = data.chars().map(|c| c as u32 as u8).collect();
            (bytes, r["hold"].as_bool() == Some(true))
        })
        .collect();
    let server = if refused {
        drop(listener);
        None
    } else {
        Some(tokio::spawn(serve(listener, responses, received.clone())))
    };

    let request = &case["request"];
    let base = format!("http://127.0.0.1:{port}");
    let url = url::Url::parse(&format!(
        "{base}{}",
        request["path"].as_str().unwrap_or("/")
    ))
    .map_err(|e| e.to_string())?;
    let jar = Mutex::new(CookieJar::new());
    if let Some(cookies) = request["jar"].as_array() {
        let lines: Vec<String> = cookies
            .iter()
            .filter_map(|c| c.as_str().map(str::to_owned))
            .collect();
        let root = url::Url::parse(&format!("{base}/")).map_err(|e| e.to_string())?;
        jar.lock()
            .map_err(|e| e.to_string())?
            .store_from(&root, &lines);
    }
    let tls = empty_tls_certs();
    let result = invoke_http(HttpInvokeOptions {
        url,
        method: request["method"].as_str().unwrap_or("GET").to_owned(),
        headers: headers_of(request),
        body: body_of(request),
        timeout_ms: request["timeoutMs"].as_u64().unwrap_or(DEFAULT_TIMEOUT_MS),
        jar: Some(&jar),
        max_redirects: request["maxRedirects"].as_u64().map(|n| n as usize),
        tls_certs: &tls,
        signal: None,
        stream: None,
        pool: None,
    })
    .await;
    if let Some(server) = server {
        server.abort();
    }

    let mut actual = serde_json::to_value(&result).map_err(|e| e.to_string())?;
    if let Value::Object(map) = &mut actual {
        map.shift_remove("durationMs");
    }
    let actual = json!({
        "result": actual,
        "received": *received.lock().map_err(|e| e.to_string())?,
        "jar": jar.lock().map_err(|e| e.to_string())?.to_object(),
    });
    let actual: Value = serde_json::from_str(&actual.to_string().replace(&port, PORT))
        .map_err(|e| e.to_string())?;
    let expected = json!({
        "result": case["result"],
        "received": case["received"],
        "jar": if refused { json!({}) } else { case["jar"].clone() },
    });
    if actual == expected {
        Ok(())
    } else {
        Err(format!(
            "{name}\n  expected {}\n  actual   {}",
            serde_json::to_string(&expected).unwrap_or_default(),
            serde_json::to_string(&actual).unwrap_or_default()
        ))
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn given_node_recording_when_replayed_then_same_result_and_wire_bytes() {
    let cases: Vec<Value> = serde_json::from_str(FIXTURE).unwrap_or_default();
    assert!(cases.len() >= 57, "fixture has {} cases", cases.len());
    let mut failures = Vec::new();
    for case in &cases {
        if let Err(failure) = replay(case).await {
            failures.push(failure);
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} differ:\n{}",
        failures.len(),
        cases.len(),
        failures.join("\n")
    );
}
