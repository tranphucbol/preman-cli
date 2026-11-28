//! What `harvestToken` does where the TypeScript cannot be recorded: a refused upgrade crashes
//! Node (its `error` listener re-enters itself through `socket.close()`), and a window that never
//! answers costs the full ten seconds.

mod support;

use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use core_errors_rs::Exit;
use core_postman_rs::port::session::harvest_token;
use sha1::{Digest, Sha1};
use support::TempDir;

const ADVICE: &str = "open Postman Desktop and sign in, then try again";
const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

fn read_head(stream: &mut std::net::TcpStream) -> String {
    let mut seen = Vec::new();
    let mut chunk = [0u8; 1024];
    while !seen.windows(4).any(|w| w == b"\r\n\r\n") {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => seen.extend_from_slice(&chunk[..n]),
        }
    }
    String::from_utf8_lossy(&seen).into_owned()
}

/// Serves `/json/list` on the first connection, then answers the upgrade with `upgrade`.
fn start_desktop(upgrade: fn(&str) -> String) -> (u16, TempDir) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            read_head(&mut stream);
            let body = format!(
                r#"[{{"type":"page","url":"https://desktop.postman.com/?teamId=7","webSocketDebuggerUrl":"ws://127.0.0.1:{port}/devtools/page/1"}}]"#
            );
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
        }
        if let Ok((mut stream, _)) = listener.accept() {
            let head = read_head(&mut stream);
            let _ = stream.write_all(upgrade(&head).as_bytes());
        }
    });
    let dir = TempDir::new("session");
    std::fs::write(
        dir.0.join("DevToolsActivePort"),
        format!("{port}\n/devtools/browser/x\n"),
    )
    .unwrap();
    (port, dir)
}

fn forbidden(_: &str) -> String {
    "HTTP/1.1 403 Forbidden\r\ncontent-length: 0\r\nconnection: close\r\n\r\n".to_owned()
}

fn accept_then_hang_up(head: &str) -> String {
    let key = head
        .lines()
        .find_map(|line| line.strip_prefix("sec-websocket-key: "))
        .unwrap_or_default();
    let accept = STANDARD.encode(Sha1::digest(format!("{key}{WS_GUID}").as_bytes()));
    format!(
        "HTTP/1.1 101 Switching Protocols\r\nupgrade: websocket\r\nconnection: Upgrade\r\nsec-websocket-accept: {accept}\r\n\r\n"
    )
}

#[test]
fn given_a_refused_upgrade_when_harvesting_then_it_says_it_could_not_attach() {
    let (port, dir) = start_desktop(forbidden);
    let error = support::block_on(harvest_token(&dir.0.to_string_lossy())).unwrap_err();
    assert_eq!(
        error.message,
        format!("could not attach to Postman Desktop at ws://127.0.0.1:{port}/devtools/page/1")
    );
    assert_eq!(error.details, vec![ADVICE.to_owned()]);
    assert_eq!(error.exit_code, Exit::Transport);
}

#[test]
fn given_a_window_that_hangs_up_when_harvesting_then_it_waits_out_the_ten_seconds() {
    let (_port, dir) = start_desktop(accept_then_hang_up);
    let error = support::block_on(harvest_token(&dir.0.to_string_lossy())).unwrap_err();
    assert_eq!(error.message, "Postman Desktop did not answer in time");
    assert_eq!(
        error.details,
        vec![
            "waited 10000ms for its access_token".to_owned(),
            ADVICE.to_owned()
        ]
    );
    assert_eq!(error.exit_code, Exit::Cli);
}
