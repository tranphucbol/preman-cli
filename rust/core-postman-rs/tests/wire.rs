//! Replays `fixtures/wire.json`, written by `record/wire.mjs` from the TypeScript proxy client and
//! `harvestToken` against a raw TCP server: the same scripted answers must give the same result,
//! and what reached the server must be what Node sent (ADR-012, ADR-028).

use std::sync::{Arc, Mutex};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use core_errors_rs::PremanError;
use core_postman_rs::port::proxy::{PostmanProxy, ProxyCall, ProxyClient};
use core_postman_rs::port::session::{PostmanSession, harvest_token};
use serde_json::{Value, json};
use sha1::{Digest, Sha1};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const FIXTURE: &str = include_str!("fixtures/wire.json");
const PORT: &str = "{port}";
const ACCEPT_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const OP_TEXT: u8 = 1;
const OP_CLOSE: u8 = 8;
const SETTLE_MS: u64 = 100;
/// A body cut short after its head: undici's `fetch` has resolved by then and `response.json()`
/// rejects with `terminated`, while the shared transport fails the whole exchange, which reads
/// as an unreachable server (handoff deviation 6).
const CUT_SHORT: [(&str, &str); 2] = [
    (
        "proxy truncated body",
        "could not reach the Postman proxy for collection /v3/collections/c1",
    ),
    (
        "json list truncated",
        "could not reach Postman Desktop on port {port}",
    ),
];

fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| char::from(b)).collect()
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// The end of a complete request (head and `content-length` body), if it has all arrived.
fn request_end(seen: &[u8]) -> Option<usize> {
    let end = find(seen, b"\r\n\r\n")?;
    let head = latin1(&seen[..end]).to_ascii_lowercase();
    let length = head
        .lines()
        .find_map(|line| line.strip_prefix("content-length:"))
        .and_then(|v| v.trim().parse::<usize>().ok())
        .unwrap_or(0);
    (seen.len() >= end + 4 + length).then_some(end + 4 + length)
}

/// `{port}` filled in, and a `Content-Length` it changed the body under recounted, as the
/// recording server does.
fn located(data: &[u8], port: u16) -> Vec<u8> {
    let text = latin1(data);
    let filled = text.replace(PORT, &port.to_string());
    if filled == text {
        return data.to_vec();
    }
    let end = filled.find("\r\n\r\n").unwrap_or(filled.len());
    let length = filled.len() - end - 4;
    let head: Vec<String> = filled[..end]
        .split("\r\n")
        .map(|line| match line.split_once(':') {
            Some((name, _)) if name.eq_ignore_ascii_case("content-length") => {
                format!("{name}: {length}")
            }
            _ => line.to_owned(),
        })
        .collect();
    format!("{}{}", head.join("\r\n"), &filled[end..])
        .chars()
        .map(|c| c as u8)
        .collect()
}

/// Client frames, unmasked; what is left over stays in `pending`.
fn read_frames(pending: &mut Vec<u8>, frames: &mut Vec<Value>) {
    loop {
        if pending.len() < 2 {
            return;
        }
        let opcode = pending[0] & 0x0f;
        let mut length = usize::from(pending[1] & 0x7f);
        let mut at = 2;
        if length == 126 {
            if pending.len() < 4 {
                return;
            }
            length = usize::from(u16::from_be_bytes([pending[2], pending[3]]));
            at = 4;
        }
        if pending.len() < at + 4 + length {
            return;
        }
        let mask = [
            pending[at],
            pending[at + 1],
            pending[at + 2],
            pending[at + 3],
        ];
        let payload: Vec<u8> = pending[at + 4..at + 4 + length]
            .iter()
            .enumerate()
            .map(|(i, b)| b ^ mask[i % 4])
            .collect();
        frames.push(json!({ "opcode": opcode, "text": String::from_utf8_lossy(&payload) }));
        pending.drain(..at + 4 + length);
    }
}

async fn serve_websocket(
    socket: &mut TcpStream,
    head: &str,
    rest: Vec<u8>,
    script: &Value,
) -> Value {
    let key = head
        .split("\r\n")
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("sec-websocket-key")
                .then(|| value.trim().to_owned())
        })
        .unwrap_or_default();
    let accept = STANDARD.encode(Sha1::digest(format!("{key}{ACCEPT_GUID}")));
    let extensions = if script["extensions"] == true {
        "Sec-WebSocket-Extensions: permessage-deflate\r\n"
    } else {
        ""
    };
    let answer = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n{extensions}\r\n"
    );
    let _ = socket.write_all(answer.as_bytes()).await;
    let mut frames = Vec::new();
    let mut pending = rest;
    let mut sent = false;
    let mut chunk = [0u8; 4096];
    loop {
        read_frames(&mut pending, &mut frames);
        let texts = frames.iter().filter(|f| f["opcode"] == OP_TEXT).count();
        if !sent && texts >= 2 {
            sent = true;
            for data in script["frames"].as_array().into_iter().flatten() {
                let bytes = STANDARD
                    .decode(data.as_str().unwrap_or_default())
                    .unwrap_or_default();
                let _ = socket.write_all(&bytes).await;
            }
        }
        if frames.iter().any(|f| f["opcode"] == OP_CLOSE) {
            let _ = socket.write_all(&[0x88, 0]).await;
            let _ = socket.shutdown().await;
            break;
        }
        match socket.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => pending.extend_from_slice(&chunk[..n]),
        }
    }
    json!({ "head": head.replace(&key, "{key}"), "frames": frames })
}

async fn serve(listener: TcpListener, responses: Vec<Value>, received: Arc<Mutex<Vec<Value>>>) {
    let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
    let mut index = 0;
    while let Ok((mut socket, _)) = listener.accept().await {
        let reply = responses
            .get(index)
            .cloned()
            .unwrap_or(json!({ "data": "" }));
        index += 1;
        let mut seen = Vec::new();
        let mut chunk = [0u8; 4096];
        let end = loop {
            if let Some(end) = request_end(&seen) {
                break Some(end);
            }
            match socket.read(&mut chunk).await {
                Ok(0) | Err(_) => break None,
                Ok(n) => seen.extend_from_slice(&chunk[..n]),
            }
        };
        let Some(end) = end else { continue };
        let head = latin1(&seen[..end]);
        let record = if reply.get("ws").is_some() {
            serve_websocket(&mut socket, &head, seen[end..].to_vec(), &reply["ws"]).await
        } else {
            let data = STANDARD
                .decode(reply["data"].as_str().unwrap_or_default())
                .unwrap_or_default();
            let _ = socket.write_all(&located(&data, port)).await;
            let _ = socket.shutdown().await;
            Value::String(head)
        };
        if let Ok(mut list) = received.lock() {
            list.push(record);
        }
    }
}

fn number(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9.0e15 {
        json!(n as i64)
    } else {
        json!(n)
    }
}

fn outcome(result: Result<Value, PremanError>) -> Value {
    match result {
        Ok(value) => json!({ "ok": value }),
        Err(error) => json!({ "error": {
            "message": error.message,
            "details": error.details,
            "exitCode": error.exit_code.code(),
        }}),
    }
}

async fn call(spec: &Value, port: u16) -> Value {
    if let Some(proxy) = spec.get("proxy") {
        let session = PostmanSession {
            access_token: proxy["session"]["accessToken"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            team_id: proxy["session"]["teamId"].as_str().map(str::to_owned),
        };
        let url = proxy["url"]
            .as_str()
            .map_or(format!("http://127.0.0.1:{port}/ws/proxy"), str::to_owned);
        let read = &proxy["call"];
        let mut request = ProxyCall::new(
            read["service"].as_str().unwrap_or_default(),
            read["path"].as_str().unwrap_or_default(),
        );
        request.method = read["method"].as_str().map(str::to_owned);
        request.entity_type = read["entityType"].as_str().map(str::to_owned);
        let client = PostmanProxy::new(&session, Some(&url));
        return outcome(client.call(request).await.map(|v| v.to_json(&number)));
    }
    let dir = std::env::temp_dir().join(format!("preman-wire-{port}"));
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(
        dir.join("DevToolsActivePort"),
        format!("{port}\n/devtools/browser/x\n"),
    );
    let result = harvest_token(&dir.to_string_lossy()).await.map(|session| {
        let mut out = json!({ "accessToken": session.access_token });
        if let Some(team) = session.team_id {
            out["teamId"] = json!(team);
        }
        out
    });
    let _ = std::fs::remove_dir_all(&dir);
    outcome(result)
}

fn placed(value: &Value, port: u16) -> Value {
    serde_json::from_str(&value.to_string().replace(&port.to_string(), PORT)).unwrap_or_default()
}

#[tokio::test]
async fn given_each_recorded_exchange_when_replayed_then_bytes_and_results_match_node() {
    let cases: Vec<Value> = serde_json::from_str(FIXTURE).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(cases.len(), 36);
    for case in &cases {
        let name = case["name"].as_str().unwrap_or_default();
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
        let received = Arc::new(Mutex::new(Vec::new()));
        let responses = case["responses"].as_array().cloned().unwrap_or_default();
        let server = tokio::spawn(serve(listener, responses, Arc::clone(&received)));
        let result = placed(&call(&case["call"], port).await, port);
        tokio::time::sleep(std::time::Duration::from_millis(SETTLE_MS)).await;
        server.abort();
        let got = received.lock().map(|l| l.clone()).unwrap_or_default();
        assert_eq!(
            placed(&Value::Array(got), port),
            case["received"],
            "{name}: bytes on the wire"
        );

        let expected = &case["result"];
        if let Some((_, message)) = CUT_SHORT.iter().find(|(case, _)| *case == name) {
            assert_eq!(result["error"]["message"], *message, "{name}");
        } else if expected["error"]["preman"] == false {
            // A Node error the original lets through becomes a `PremanError` with its message.
            assert_eq!(
                result["error"]["message"], expected["error"]["message"],
                "{name}"
            );
        } else if let Some(error) = expected.get("error") {
            let mut error = error.clone();
            if let Some(map) = error.as_object_mut() {
                map.remove("preman");
            }
            assert_eq!(result["error"], error, "{name}");
        } else {
            assert_eq!(&result, expected, "{name}");
        }
    }
}
