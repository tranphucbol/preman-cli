//! The proxy keeps its sockets alive between calls, as Node's `fetch` does: a migration is
//! hundreds of reads to one origin, and each would otherwise dial (and over TLS, handshake) again.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use core_postman_rs::port::proxy::{PostmanProxy, ProxyCall, ProxyClient};
use core_postman_rs::port::session::PostmanSession;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const PAYLOAD: &str = r#"{"data":{"ok":true}}"#;
const HEAD_END: &[u8] = b"\r\n\r\n";

fn content_length(head: &str) -> usize {
    head.lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse().ok())
                .flatten()
        })
        .unwrap_or(0)
}

/// Answers every request on the connection until the client closes it.
async fn serve(mut stream: TcpStream, close: bool) {
    let mut buffer = Vec::new();
    loop {
        let Some(end) = buffer.windows(4).position(|w| w == HEAD_END) else {
            let mut chunk = [0u8; 4096];
            match stream.read(&mut chunk).await {
                Ok(0) | Err(_) => return,
                Ok(n) => buffer.extend_from_slice(&chunk[..n]),
            }
            continue;
        };
        let head = String::from_utf8_lossy(&buffer[..end]).into_owned();
        let total = end + HEAD_END.len() + content_length(&head);
        while buffer.len() < total {
            let mut chunk = [0u8; 4096];
            match stream.read(&mut chunk).await {
                Ok(0) | Err(_) => return,
                Ok(n) => buffer.extend_from_slice(&chunk[..n]),
            }
        }
        buffer.drain(..total);
        let connection = if close { "close" } else { "keep-alive" };
        let answer = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: {connection}\r\n\r\n{PAYLOAD}",
            PAYLOAD.len()
        );
        if stream.write_all(answer.as_bytes()).await.is_err() || close {
            return;
        }
    }
}

async fn start(close: bool) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/ws/proxy", listener.local_addr().unwrap());
    let accepted = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&accepted);
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            counter.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(serve(stream, close));
        }
    });
    (url, accepted)
}

fn session() -> PostmanSession {
    PostmanSession {
        access_token: "token".into(),
        team_id: None,
    }
}

async fn read_five(proxy: &PostmanProxy) {
    for i in 0..5 {
        let answer = proxy
            .call(ProxyCall::new("sync", format!("/environment/{i}")))
            .await;
        assert!(answer.is_ok(), "{answer:?}");
    }
}

#[tokio::test]
async fn given_a_keep_alive_proxy_when_called_in_turn_then_one_socket_serves_every_call() {
    let (url, accepted) = start(false).await;
    let proxy = PostmanProxy::new(&session(), Some(&url));
    read_five(&proxy).await;
    assert_eq!(accepted.load(Ordering::SeqCst), 1);
    assert_eq!(proxy.idle_connections(), 1);
}

#[tokio::test]
async fn given_a_proxy_that_closes_when_called_in_turn_then_each_call_dials_again() {
    let (url, accepted) = start(true).await;
    let proxy = PostmanProxy::new(&session(), Some(&url));
    read_five(&proxy).await;
    assert_eq!(accepted.load(Ordering::SeqCst), 5);
    assert_eq!(proxy.idle_connections(), 0);
}

#[tokio::test]
async fn given_concurrent_calls_when_they_settle_then_their_sockets_are_reused_after() {
    let (url, accepted) = start(false).await;
    let proxy = PostmanProxy::new(&session(), Some(&url));
    let calls = (0..4).map(|i| proxy.call(ProxyCall::new("sync", format!("/environment/{i}"))));
    for answer in futures::future::join_all(calls).await {
        assert!(answer.is_ok(), "{answer:?}");
    }
    let dialled = accepted.load(Ordering::SeqCst);
    assert!(dialled <= 4, "{dialled}");
    read_five(&proxy).await;
    assert_eq!(accepted.load(Ordering::SeqCst), dialled);
}
