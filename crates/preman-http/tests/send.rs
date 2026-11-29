//! `pm.sendRequest` and `pm.cookies` end to end: a script in the Rust sandbox, `HttpEngine` as its
//! HTTP port, and a local server that records the bytes that reached it.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::thread;

use core_http_rs::port::cookies::CookieJar;
use core_http_rs::port::engine::HttpEngine;
use core_scripts_rs::faker::FakerSource;
use core_scripts_rs::live::{LiveBody, LiveRequest, Url};
use core_scripts_rs::{Sandbox, ScriptOutcome, ScriptRun};
use core_tls_rustls_rs::certs::empty_tls_certs;
use core_vars_rs::port::store::{Scope, VariableStore};

const STACK: usize = 8 * 1024 * 1024;

/// Answers each connection with `reply` and keeps what it received.
fn server(reply: &'static str) -> (u16, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let received = Arc::new(Mutex::new(Vec::new()));
    let seen = received.clone();
    thread::spawn(move || {
        for socket in listener.incoming() {
            let Ok(mut socket) = socket else { return };
            let mut data = Vec::new();
            let mut chunk = [0u8; 4096];
            loop {
                let n = socket.read(&mut chunk).unwrap_or(0);
                data.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&data).to_string();
                if let Some(end) = text.find("\r\n\r\n") {
                    let length = text[..end]
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().to_owned())
                        })
                        .and_then(|v| v.parse::<usize>().ok())
                        .unwrap_or(0);
                    if data.len() >= end + 4 + length {
                        break;
                    }
                }
                if n == 0 {
                    break;
                }
            }
            seen.lock()
                .unwrap()
                .push(String::from_utf8_lossy(&data).to_string());
            let _ = socket.write_all(reply.as_bytes());
        }
    });
    (port, received)
}

fn run(code: String, jar: Arc<Mutex<CookieJar>>) -> ScriptOutcome {
    thread::Builder::new()
        .stack_size(STACK)
        .spawn(move || {
            let engine = HttpEngine::new(
                jar,
                Arc::new(empty_tls_certs()),
                None,
                Box::new(FakerSource::new(None)),
            );
            let mut store = VariableStore::new();
            store.set(Scope::Environment, "token", "t-1");
            let mut live = LiveRequest::http(
                Url::parse("http://host/pay", Vec::new()).unwrap(),
                "GET",
                Vec::new(),
                LiveBody::new(None, "", Vec::new()),
            );
            let mut sandbox = Sandbox::new().unwrap();
            let mut script = ScriptRun::new(&code, &mut store, &mut live, "Probe", "beforeInvoke");
            script.http = Rc::new(engine);
            sandbox.run(script).unwrap()
        })
        .unwrap()
        .join()
        .unwrap()
}

fn texts(outcome: &ScriptOutcome) -> Vec<String> {
    outcome.logs.iter().map(|l| l.text.clone()).collect()
}

#[test]
fn given_send_request_when_awaited_then_wire_bytes_response_and_jar() {
    let (port, received) = server(
        "HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nSet-Cookie: session=s-9; Path=/\r\nContent-Length: 13\r\n\r\n{\"echo\":\"ok\"}",
    );
    let jar = Arc::new(Mutex::new(CookieJar::new()));
    let code = format!(
        "const res = await pm.sendRequest({{ url: \"http://127.0.0.1:{port}/login?a=1\", method: \"post\", \
         header: {{ \"X-Trace\": \"{{{{token}}}}\" }}, auth: {{ type: \"bearer\", credentials: {{ token: \"{{{{token}}}}\" }} }}, \
         body: {{ mode: \"json\", raw: \"{{\\\"t\\\":\\\"{{{{token}}}}\\\"}}\" }} }}); \
         console.log(res.code, res.status, res.json().echo, res.headers.get(\"content-type\")); \
         console.log(pm.cookies.get(\"session\"));"
    );
    let outcome = run(code, jar.clone());
    assert_eq!(texts(&outcome), ["201 Created ok application/json", "s-9"]);
    assert_eq!(
        received.lock().unwrap().as_slice(),
        [format!(
            "POST /login?a=1 HTTP/1.1\r\nX-Trace: t-1\r\nAuthorization: Bearer t-1\r\ncontent-type: application/json\r\n\
             content-length: 11\r\nHost: 127.0.0.1:{port}\r\nConnection: keep-alive\r\n\r\n{{\"t\":\"t-1\"}}"
        )]
    );
    assert_eq!(jar.lock().unwrap().get("session").as_deref(), Some("s-9"));
    assert_eq!(outcome.side_requests.len(), 1);
    assert_eq!(outcome.side_requests[0].status_code, 201);
}

#[test]
fn given_jar_cookie_when_sent_then_cookie_header_follows_authored_headers() {
    let (port, received) = server("HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
    let jar = Arc::new(Mutex::new(CookieJar::new()));
    let origin = url::Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap();
    jar.lock()
        .unwrap()
        .store_from(&origin, &["sid=abc".to_owned()]);
    let code = format!(
        "const res = await pm.sendRequest(\"http://127.0.0.1:{port}/x\"); console.log(res.code, pm.cookies.get(\"sid\"));"
    );
    let outcome = run(code, jar);
    assert_eq!(texts(&outcome), ["200 abc"]);
    assert_eq!(
        received.lock().unwrap().as_slice(),
        [format!(
            "GET /x HTTP/1.1\r\nCookie: sid=abc\r\nHost: 127.0.0.1:{port}\r\nConnection: keep-alive\r\n\r\n"
        )]
    );
}

#[test]
fn given_refused_port_when_sent_with_callback_then_error_message_is_nodes() {
    let port = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let code = format!(
        "await new Promise((done) => pm.sendRequest(\"http://127.0.0.1:{port}/\", (err, res) => {{ console.log(err.message, res); done(); }}));"
    );
    let outcome = run(code, Arc::new(Mutex::new(CookieJar::new())));
    assert_eq!(
        texts(&outcome),
        [format!("connect ECONNREFUSED 127.0.0.1:{port} undefined")]
    );
}
