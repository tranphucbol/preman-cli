//! The keep-alive pool a run hands `invoke_http`: a socket whose response ended cleanly serves the
//! next request to the same origin, and a parked socket the server closed costs nothing.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use core_http_rs::port::invoke::{ConnectionPool, HttpInvokeOptions, invoke_http};
use core_tls_rustls_rs::certs::{TlsCertOptions, empty_tls_certs};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const OK: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nKeep-Alive: timeout=5\r\n\r\nok";
const OK_CLOSE: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok";

/// Answers every request on a connection with `reply`, counting connections; with `once` it
/// closes each connection after its first answer.
async fn server(reply: &'static [u8], once: bool) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let accepted = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&accepted);
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            counter.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(answer(socket, reply, once));
        }
    });
    (origin, accepted)
}

async fn answer(mut socket: TcpStream, reply: &'static [u8], once: bool) {
    let mut seen = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        while let Some(end) = seen.windows(4).position(|w| w == b"\r\n\r\n") {
            seen.drain(..end + 4);
            if socket.write_all(reply).await.is_err() || once {
                return;
            }
        }
        match socket.read(&mut chunk).await {
            Ok(0) | Err(_) => return,
            Ok(n) => seen.extend_from_slice(&chunk[..n]),
        }
    }
}

fn get<'a>(
    origin: &str,
    tls: &'a TlsCertOptions,
    pool: &'a ConnectionPool,
) -> HttpInvokeOptions<'a> {
    HttpInvokeOptions {
        url: url::Url::parse(&format!("{origin}/")).unwrap(),
        method: "GET".to_owned(),
        headers: Vec::new(),
        body: None,
        timeout_ms: 2000,
        jar: None,
        max_redirects: None,
        tls_certs: tls,
        signal: None,
        stream: None,
        pool: Some(pool),
    }
}

#[tokio::test]
async fn given_a_pool_when_three_requests_go_to_one_origin_then_one_socket_carries_them() {
    let (origin, accepted) = server(OK, false).await;
    let (tls, pool) = (empty_tls_certs(), ConnectionPool::new());
    for _ in 0..3 {
        let result = invoke_http(get(&origin, &tls, &pool)).await;
        assert_eq!((result.status_code, result.body.as_str()), (200, "ok"));
    }
    assert_eq!(accepted.load(Ordering::SeqCst), 1);
    assert_eq!(pool.idle_count(), 1);
}

#[tokio::test]
async fn given_the_server_says_close_when_requests_repeat_then_each_dials() {
    let (origin, accepted) = server(OK_CLOSE, true).await;
    let (tls, pool) = (empty_tls_certs(), ConnectionPool::new());
    for _ in 0..2 {
        assert_eq!(
            invoke_http(get(&origin, &tls, &pool)).await.status_code,
            200
        );
    }
    assert_eq!(accepted.load(Ordering::SeqCst), 2);
    assert_eq!(pool.idle_count(), 0);
}

#[tokio::test]
async fn given_the_server_closed_a_parked_socket_when_a_request_reuses_it_then_it_redials() {
    let (origin, accepted) = server(OK, true).await;
    let (tls, pool) = (empty_tls_certs(), ConnectionPool::new());
    assert_eq!(
        invoke_http(get(&origin, &tls, &pool)).await.status_code,
        200
    );
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let again = invoke_http(get(&origin, &tls, &pool)).await;
    assert_eq!((again.status_code, again.message.as_str()), (200, ""));
    assert_eq!(accepted.load(Ordering::SeqCst), 2);
}
