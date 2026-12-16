//! A schema registry that answers the two reads preman makes: a subject's latest version and a
//! schema by id.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::oneshot;

const HEADER_END: &[u8] = b"\r\n\r\n";
const READ_CHUNK: usize = 1024;
const AUTHORIZATION: &str = "authorization";

type Logins = Arc<Mutex<Vec<String>>>;

/// A running fake registry. It stops when dropped.
pub struct FakeRegistry {
    address: SocketAddr,
    logins: Logins,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl FakeRegistry {
    /// Serves `schemas`: subject, id and the Avro schema text.
    pub fn start(schemas: Vec<(String, u32, String)>) -> std::io::Result<Self> {
        Self::start_on(0, schemas)
    }

    /// [`FakeRegistry::start`] on a given port; 0 picks a free one.
    pub fn start_on(port: u16, schemas: Vec<(String, u32, String)>) -> std::io::Result<Self> {
        let listener = std::net::TcpListener::bind(("127.0.0.1", port))?;
        listener.set_nonblocking(true)?;
        let address = listener.local_addr()?;
        let schemas = Arc::new(schemas);
        let logins = Logins::default();
        let served = Arc::clone(&logins);
        let (stop, stopped) = oneshot::channel();
        let thread = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("the fake registry's runtime starts");
            runtime.block_on(async move {
                let listener = tokio::net::TcpListener::from_std(listener)
                    .expect("the fake registry's listener registers");
                tokio::select! {
                    () = serve(listener, schemas, served) => {}
                    _ = stopped => {}
                }
            });
        });
        Ok(Self {
            address,
            logins,
            stop: Some(stop),
            thread: Some(thread),
        })
    }

    /// `http://127.0.0.1:<port>`.
    pub fn url(&self) -> String {
        format!("http://{}", self.address)
    }

    /// Every `Authorization` header the registry was sent, in order.
    pub fn logins(&self) -> Vec<String> {
        self.logins.lock().expect("the logins lock").clone()
    }
}

impl Drop for FakeRegistry {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

async fn serve(
    listener: tokio::net::TcpListener,
    schemas: Arc<Vec<(String, u32, String)>>,
    logins: Logins,
) {
    while let Ok((mut socket, _)) = listener.accept().await {
        let schemas = Arc::clone(&schemas);
        let logins = Arc::clone(&logins);
        tokio::spawn(async move {
            let mut request = Vec::new();
            let mut chunk = [0_u8; READ_CHUNK];
            while !request
                .windows(HEADER_END.len())
                .any(|window| window == HEADER_END)
            {
                match socket.read(&mut chunk).await {
                    Ok(0) | Err(_) => return,
                    Ok(read) => request.extend_from_slice(&chunk[..read]),
                }
            }
            let text = String::from_utf8_lossy(&request);
            let path = text.split_whitespace().nth(1).unwrap_or_default();
            if let Some(login) = text.lines().find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case(AUTHORIZATION)
                    .then(|| value.trim().to_owned())
            }) {
                logins.lock().expect("the logins lock").push(login);
            }
            let (status, body) = route(path, &schemas);
            let reply = format!(
                "HTTP/1.1 {status}\r\ncontent-type: application/vnd.schemaregistry.v1+json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(reply.as_bytes()).await;
        });
    }
}

fn route(path: &str, schemas: &[(String, u32, String)]) -> (&'static str, String) {
    let segments: Vec<String> = path
        .trim_matches('/')
        .split('/')
        .map(percent_decode)
        .collect();
    let by_subject: BTreeMap<&str, (u32, &str)> = schemas
        .iter()
        .map(|(subject, id, schema)| (subject.as_str(), (*id, schema.as_str())))
        .collect();
    let found = match segments.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["subjects", subject, "versions", "latest"] => by_subject.get(subject).map(
            |(id, schema)| json!({"subject": subject, "version": 1, "id": id, "schema": schema}),
        ),
        ["schemas", "ids", id] => schemas
            .iter()
            .find(|(_, known, _)| known.to_string() == id)
            .map(|(_, _, schema)| json!({"schema": schema})),
        _ => None,
    };
    match found {
        Some(body) => ("200 OK", body.to_string()),
        None => (
            "404 Not Found",
            json!({"error_code": 40401, "message": "Subject or schema not found"}).to_string(),
        ),
    }
}

fn percent_decode(segment: &str) -> String {
    let bytes = segment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && let Some(byte) = segment
                .get(index + 1..index + 3)
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
        {
            out.push(byte);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}
