//! The HTTP routes of `crates/preman-runner/tests/support/servers.rs` that the http-ws requests
//! call, and a server that takes a request and never answers.

use std::sync::mpsc::Sender;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

use super::Failure;

pub const TOKEN: &str = "jwt-123";
const COOKIE: &str = "sid";
const COOKIE_VALUE: &str = "session-abc";
const DATE: &str = "Thu, 01 Jan 2026 00:00:00 GMT";

struct Reply {
    status: u16,
    headers: Vec<(&'static str, String)>,
    body: Vec<u8>,
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        401 => "Unauthorized",
        _ => "Not Found",
    }
}

fn json_reply(status: u16, payload: &Value, extra: Vec<(&'static str, String)>) -> Reply {
    let mut headers = vec![("content-type", "application/json".to_owned())];
    headers.extend(extra);
    Reply {
        status,
        headers,
        body: payload.to_string().into_bytes(),
    }
}

fn query_object(query: &str) -> Value {
    let mut out = serde_json::Map::new();
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        out.insert(key.into_owned(), Value::String(value.into_owned()));
    }
    Value::Object(out)
}

fn route(method: &str, target: &str, headers: &[(String, String)], body: &str) -> Reply {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let header = |name: &str| {
        headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    };
    let cookies = header("cookie").unwrap_or("");
    let bearer = format!("Bearer {TOKEN}");
    match path {
        "/login" => json_reply(
            200,
            &json!({ "reason_code": "SUCCESSFUL", "data": { "token": TOKEN } }),
            vec![
                ("set-cookie", format!("{COOKIE}=; Path=/legacy; Max-Age=0")),
                (
                    "set-cookie",
                    format!("{COOKIE}={COOKIE_VALUE}; Path=/; HttpOnly"),
                ),
            ],
        ),
        "/profile" if header("authorization") != Some(bearer.as_str()) => json_reply(
            401,
            &json!({ "return_code": "UNAUTHENTICATED", "message": "bad token" }),
            vec![],
        ),
        "/profile" => json_reply(
            200,
            &json!({ "return_code": "OK", "query": query_object(query), "cookie": cookies, "body": body }),
            vec![],
        ),
        "/echo" => json_reply(
            200,
            &json!({ "method": method, "query": query_object(query), "body": body, "cookie": cookies }),
            vec![],
        ),
        other => json_reply(
            404,
            &json!({ "return_code": "NOT_FOUND", "message": format!("no route for {other}") }),
            vec![],
        ),
    }
}

fn head(status: u16, headers: &[(&str, String)]) -> String {
    let mut out = format!("HTTP/1.1 {status} {}\r\n", reason(status));
    for (key, value) in headers {
        out.push_str(&format!("{key}: {value}\r\n"));
    }
    out.push_str(&format!(
        "Date: {DATE}\r\nConnection: keep-alive\r\nKeep-Alive: timeout=5\r\nTransfer-Encoding: chunked\r\n\r\n"
    ));
    out
}

fn chunk(data: &[u8]) -> Vec<u8> {
    let mut out = format!("{:x}\r\n", data.len()).into_bytes();
    out.extend_from_slice(data);
    out.extend_from_slice(b"\r\n");
    out
}

struct Request {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

async fn read_request(reader: &mut BufReader<TcpStream>) -> Option<Request> {
    let mut line = String::new();
    if reader.read_line(&mut line).await.ok()? == 0 {
        return None;
    }
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_owned();
    let target = parts.next()?.to_owned();
    let mut headers = Vec::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).await.ok()?;
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        let (key, value) = line.split_once(':')?;
        headers.push((key.trim().to_ascii_lowercase(), value.trim().to_owned()));
    }
    let header = |name: &str| {
        headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
    };
    let mut body = Vec::new();
    if let Some(length) = header("content-length").and_then(|v| v.parse::<usize>().ok()) {
        body.resize(length, 0);
        reader.read_exact(&mut body).await.ok()?;
    } else if header("transfer-encoding").is_some_and(|v| v.contains("chunked")) {
        loop {
            let mut size = String::new();
            reader.read_line(&mut size).await.ok()?;
            let size = usize::from_str_radix(size.trim(), 16).ok()?;
            let mut piece = vec![0; size + 2];
            reader.read_exact(&mut piece).await.ok()?;
            if size == 0 {
                break;
            }
            body.extend_from_slice(&piece[..size]);
        }
    }
    Some(Request {
        method,
        target,
        headers,
        body,
    })
}

async fn serve_routes(stream: TcpStream) {
    let mut reader = BufReader::new(stream);
    while let Some(request) = read_request(&mut reader).await {
        let body = String::from_utf8_lossy(&request.body).into_owned();
        let reply = route(&request.method, &request.target, &request.headers, &body);
        let mut bytes = head(reply.status, &reply.headers).into_bytes();
        if !reply.body.is_empty() {
            bytes.extend(chunk(&reply.body));
        }
        bytes.extend_from_slice(b"0\r\n\r\n");
        if reader.get_mut().write_all(&bytes).await.is_err() {
            return;
        }
        let closing = request
            .headers
            .iter()
            .any(|(key, value)| key == "connection" && value.eq_ignore_ascii_case("close"));
        if closing {
            return;
        }
    }
}

async fn listen<F, Fut>(serve: F) -> Result<String, Failure>
where
    F: Fn(TcpStream) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let origin = format!("http://{}", listener.local_addr()?);
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(serve(stream));
        }
    });
    Ok(origin)
}

pub async fn start_http() -> Result<String, Failure> {
    listen(serve_routes).await
}

/// Reads one request, says so, then waits for the client to hang up and says that too.
pub async fn start_hanging(received: Sender<()>, closed: Sender<()>) -> Result<String, Failure> {
    listen(move |stream| {
        let received = received.clone();
        let closed = closed.clone();
        async move {
            let mut reader = BufReader::new(stream);
            if read_request(&mut reader).await.is_none() {
                return;
            }
            let _ = received.send(());
            let mut rest = Vec::new();
            let _ = reader.read_to_end(&mut rest).await;
            let _ = closed.send(());
        }
    })
    .await
}
