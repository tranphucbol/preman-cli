//! Replays `tests/fixtures/wire.json` (recorded by `record/wire.mjs` from grpc-js through
//! `invokeUnary`): every scripted server reply is served again from an h2 server, and the Rust
//! client must put the same request on the wire and settle with the same result.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::{Bytes, BytesMut};
use core_grpc_client_rs::{FreshChannels, InvokeOptions, InvokeResult, invoke_unary};
use core_http_rs::port::headers::KeyValue;
use core_http_rs::port::transport::AbortSignal;
use core_protobuf_rs::{Method, load_proto_file};
use core_tls_rustls_rs::certs::TlsCertOptions;
use http::{HeaderMap, HeaderName, HeaderValue, Request, Response};
use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, PrivateKeyDer};
use serde_json::{Map, Value, json};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpListener;

type Seen = Arc<Mutex<Vec<Value>>>;
type Failure = Box<dyn std::error::Error + Send + Sync>;

const SERVICE: &str = "test.echo.EchoService";
const FRAME_GAP: Duration = Duration::from_millis(5);
const SETTLE: Duration = Duration::from_millis(50);
const DEFAULT_TIMEOUT_MS: u64 = 5000;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn fixture() -> Result<Value, Failure> {
    let text = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/wire.json"),
    )?;
    Ok(serde_json::from_str(&text)?)
}

fn echo(proto: &str) -> Result<Method, Failure> {
    let ws = repo().join("test/fixtures/ws");
    let include = ws.join("src/main/proto").to_string_lossy().into_owned();
    let path = ws.join(proto).to_string_lossy().into_owned();
    let schema = load_proto_file(&path, &[include])?;
    let service = schema.service(SERVICE).ok_or("no EchoService")?;
    Ok(schema.method(&service, "Echo").ok_or("no Echo")?)
}

fn ssl(name: &str) -> PathBuf {
    repo().join("test/fixtures/ssl").join(name)
}

fn acceptor(server: &str) -> Result<tokio_rustls::TlsAcceptor, Failure> {
    let certs = CertificateDer::pem_file_iter(ssl(&format!("{server}.crt")))?
        .collect::<Result<Vec<_>, _>>()?;
    let key = PrivateKeyDer::from_pem_file(ssl(&format!("{server}.key")))?;
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(certs, key)?;
    config.alpn_protocols = vec![b"h2".to_vec()];
    Ok(tokio_rustls::TlsAcceptor::from(Arc::new(config)))
}

fn header_map(fields: &Map<String, Value>) -> Result<HeaderMap, Failure> {
    let mut map = HeaderMap::new();
    for (key, value) in fields.iter().filter(|(k, _)| !k.starts_with(':')) {
        let name = HeaderName::from_bytes(key.as_bytes())?;
        let values = match value {
            Value::Array(values) => values.clone(),
            other => vec![other.clone()],
        };
        for value in values {
            let text = value
                .as_str()
                .map_or_else(|| value.to_string(), str::to_owned);
            map.append(name.clone(), HeaderValue::from_str(&text)?);
        }
    }
    Ok(map)
}

fn response(fields: &Map<String, Value>) -> Result<Response<()>, Failure> {
    let status = fields.get(":status").and_then(Value::as_u64).unwrap_or(200);
    let mut response = Response::builder()
        .status(u16::try_from(status)?)
        .body(())?;
    *response.headers_mut() = header_map(fields)?;
    Ok(response)
}

fn hex(text: &str) -> Result<Bytes, Failure> {
    let bytes = (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Bytes::from(bytes))
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// What the request looked like: pseudo-headers as a sorted set (their order is the stack's),
/// then every other header in wire order.
fn request_json(request: &Request<h2::RecvStream>, body: &[u8], port: u16) -> Value {
    let uri = request.uri();
    let authority = uri.authority().map(|a| a.as_str()).unwrap_or_default();
    let mut pseudo = vec![
        json!([":authority", normalize(authority, port)]),
        json!([":method", request.method().as_str()]),
        json!([":path", uri.path()]),
        json!([":scheme", uri.scheme_str().unwrap_or_default()]),
    ];
    pseudo.sort_by_key(Value::to_string);
    let headers: Vec<Value> = request
        .headers()
        .iter()
        .map(|(k, v)| json!([k.as_str(), String::from_utf8_lossy(v.as_bytes())]))
        .collect();
    json!({"pseudo": pseudo, "headers": headers, "body": to_hex(body)})
}

fn recorded_request(request: &Value) -> Value {
    let pairs = request["headers"].as_array().cloned().unwrap_or_default();
    let (mut pseudo, headers): (Vec<Value>, Vec<Value>) = pairs
        .into_iter()
        .partition(|pair| pair[0].as_str().is_some_and(|k| k.starts_with(':')));
    pseudo.sort_by_key(Value::to_string);
    json!({"pseudo": pseudo, "headers": headers, "body": request["body"]})
}

/// The amount of `grpc-timeout` depends on when the request left; its shape does not.
fn without_timeout(mut request: Value) -> Value {
    if let Some(headers) = request["headers"].as_array_mut() {
        for pair in headers {
            if pair[0] == "grpc-timeout" {
                let value = pair[1].as_str().unwrap_or_default();
                let shaped = value.ends_with('m')
                    && value[..value.len() - 1].bytes().all(|b| b.is_ascii_digit());
                pair[1] = json!(if shaped { "{n}m" } else { value });
            }
        }
    }
    request
}

async fn respond(
    respond: &mut h2::server::SendResponse<Bytes>,
    script: &Value,
) -> Result<(), Failure> {
    let rst = script["rst"].as_u64().map(|c| h2::Reason::from(c as u32));
    let Some(fields) = script["headers"].as_object() else {
        if let Some(reason) = rst {
            respond.send_reset(reason);
        }
        return Ok(());
    };
    if script["trailersOnly"] == true {
        respond.send_response(response(fields)?, true)?;
        return Ok(());
    }
    let mut stream = respond.send_response(response(fields)?, false)?;
    for chunk in script["data"].as_array().cloned().unwrap_or_default() {
        stream.send_data(hex(chunk.as_str().unwrap_or_default())?, false)?;
        tokio::time::sleep(FRAME_GAP).await;
    }
    if let Some(trailers) = script["trailers"].as_object() {
        stream.send_trailers(header_map(trailers)?)?;
    } else if let Some(reason) = rst {
        stream.send_reset(reason);
    } else {
        stream.send_data(Bytes::new(), true)?;
    }
    // Keep the stream open until the client has read it all.
    let _ = futures_util_poll_reset(respond).await;
    Ok(())
}

async fn futures_util_poll_reset(respond: &mut h2::server::SendResponse<Bytes>) -> Option<()> {
    tokio::time::timeout(
        SETTLE,
        std::future::poll_fn(|cx| respond.poll_reset(cx).map(drop)),
    )
    .await
    .ok()
}

async fn stream(
    request: Request<h2::RecvStream>,
    mut sender: h2::server::SendResponse<Bytes>,
    script: Value,
    seen: Seen,
    port: u16,
    on_request: Option<AbortSignal>,
) -> Result<(), Failure> {
    let (parts, mut body) = request.into_parts();
    let mut bytes = BytesMut::new();
    while let Some(chunk) = body.data().await {
        let chunk = chunk?;
        let _ = body.flow_control().release_capacity(chunk.len());
        bytes.extend_from_slice(&chunk);
    }
    let request = Request::from_parts(parts, body);
    if let Ok(mut seen) = seen.lock() {
        seen.push(request_json(&request, &bytes, port));
    }
    if let Some(signal) = on_request {
        signal.abort();
    }
    if script == "none" {
        // Hold the stream until the client gives up on it.
        let _ = std::future::poll_fn(|cx| sender.poll_reset(cx)).await;
        return Ok(());
    }
    respond(&mut sender, &script).await
}

async fn connection<T: AsyncRead + AsyncWrite + Unpin>(
    io: T,
    script: Value,
    seen: Seen,
    port: u16,
    on_request: Option<AbortSignal>,
) -> Result<(), Failure> {
    let mut conn = h2::server::handshake(io).await?;
    while let Some(accepted) = conn.accept().await {
        let (request, sender) = accepted?;
        let (script, seen, on_request) = (script.clone(), seen.clone(), on_request.clone());
        tokio::spawn(async move { stream(request, sender, script, seen, port, on_request).await });
    }
    Ok(())
}

async fn serve(case: &Value, on_request: Option<AbortSignal>) -> Result<(u16, Seen), Failure> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let seen: Seen = Arc::default();
    let tls = match case["tls"]["server"].as_str() {
        Some(server) => Some(acceptor(server)?),
        None => None,
    };
    let script = case["respond"].clone();
    let shared = seen.clone();
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let (script, seen, tls) = (script.clone(), shared.clone(), tls.clone());
            let on_request = on_request.clone();
            tokio::spawn(async move {
                match tls {
                    Some(tls) => match tls.accept(socket).await {
                        Ok(io) => connection(io, script, seen, port, on_request).await,
                        Err(error) => Err(error.into()),
                    },
                    None => connection(socket, script, seen, port, on_request).await,
                }
            });
        }
    });
    Ok((port, seen))
}

async fn free_port() -> Result<u16, Failure> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    Ok(listener.local_addr()?.port())
}

fn normalize(text: &str, port: u16) -> String {
    let text = text.replace(&format!(":{port}"), ":{port}");
    match text.find("Deadline exceeded after ") {
        Some(at) => format!("{}Deadline exceeded after {{elapsed}}", &text[..at]),
        None => text,
    }
}

fn certs_for(case: &Value) -> Result<TlsCertOptions, Failure> {
    let mut certs = TlsCertOptions::default();
    if case["tls"]["ca"] == true {
        certs.extra_ca_certs = Some(std::fs::read(ssl("ca.crt"))?);
    }
    certs.insecure = case["tls"]["insecure"] == true;
    Ok(certs)
}

fn result_json(result: &InvokeResult, port: u16) -> Value {
    let mut out = Map::new();
    out.insert("ok".into(), json!(result.ok));
    out.insert("code".into(), json!(result.code as i64));
    out.insert("codeName".into(), json!(result.code_name));
    out.insert("message".into(), json!(normalize(&result.message, port)));
    if let Some(response) = &result.response {
        out.insert("response".into(), response.clone());
    }
    out.insert("metadata".into(), json!(result.metadata));
    out.insert("trailers".into(), json!(result.trailers));
    out.insert("warnings".into(), json!(result.warnings));
    Value::Object(out)
}

async fn replay(method: &Method, case: &Value) -> Result<(Value, Vec<Value>), Failure> {
    let refused = case["respond"] == "refused";
    let signal = AbortSignal::new();
    let abort_on_request = case["abortOnRequest"] == true;
    let (port, seen) = if refused {
        (free_port().await?, Seen::default())
    } else {
        serve(case, abort_on_request.then(|| signal.clone())).await?
    };
    let host = if case["tls"].is_object() {
        "localhost"
    } else {
        "127.0.0.1"
    };
    let authority = format!("{host}:{port}");
    let metadata: Vec<KeyValue> = case["metadata"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|entry| KeyValue {
            key: entry["key"].as_str().unwrap_or_default().to_owned(),
            value: entry["value"].as_str().unwrap_or_default().to_owned(),
            disabled: None,
        })
        .collect();
    let abort_after = case["abortAfterMs"].as_u64();
    match abort_after {
        Some(0) => signal.abort(),
        Some(ms) => {
            let signal = signal.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(ms)).await;
                signal.abort();
            });
        }
        None => {}
    }
    let certs = certs_for(case)?;
    let settled = invoke_unary(
        InvokeOptions {
            authority: &authority,
            tls: case["tls"].is_object(),
            method,
            message: &case["message"],
            metadata: &metadata,
            timeout_ms: case["timeoutMs"].as_u64().unwrap_or(DEFAULT_TIMEOUT_MS),
            tls_certs: &certs,
            signal: (abort_after.is_some() || abort_on_request).then_some(&signal),
        },
        &FreshChannels,
    )
    .await;
    let result = match settled {
        Ok(result) => result_json(&result, port),
        Err(rejected) => json!({ "rejected": rejected }),
    };
    tokio::time::sleep(SETTLE).await;
    let requests = seen.lock().map(|s| s.clone()).unwrap_or_default();
    Ok((result, requests))
}

#[tokio::test(flavor = "multi_thread")]
async fn given_grpc_js_wire_recording_when_replayed_then_same_requests_and_results()
-> Result<(), Failure> {
    let fixture = fixture()?;
    let method = echo(fixture["proto"].as_str().unwrap_or_default())?;
    let cases = fixture["cases"].as_array().cloned().unwrap_or_default();
    assert!(cases.len() >= 39, "the recording lost cases");
    let mut failures = Vec::new();
    for case in &cases {
        let name = case["name"].as_str().unwrap_or_default();
        let (result, requests) = replay(&method, case).await?;
        if result != case["result"] {
            failures.push(format!(
                "{name}: result\n  want {}\n  got  {result}",
                case["result"]
            ));
        }
        let want: Vec<Value> = case["requests"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|r| without_timeout(recorded_request(r)))
            .collect();
        let got: Vec<Value> = requests.into_iter().map(without_timeout).collect();
        // grpc-js opens the stream before it serializes; preman serializes first, so a message
        // that cannot be serialized never reaches the server at all (and grpc-js's stream ends
        // in a reset, never in a request the server could answer).
        let serialization = case["result"]["message"]
            .as_str()
            .is_some_and(|m| m.starts_with("Request message serialization failure"));
        if got != want && !(serialization && got.is_empty()) {
            failures.push(format!(
                "{name}: requests\n  want {}\n  got  {}",
                json!(want),
                json!(got)
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}
