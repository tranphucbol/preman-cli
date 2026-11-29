//! The HTTP half of `test/tls-e2e.test.ts` and the rustls glue `test/tls.test.ts` asserts for
//! `secureContextOptions` / `httpsRequestOptions`, against an in-process rustls server holding the
//! committed certificates in `test/fixtures/ssl`.
//!
//! Not here: the gRPC halves (wave 4), the `preman.yaml` layering cases (the layering itself is
//! `resolve_tls_certs`, covered by core-tls-rs's recorded cases; the CLI wiring is the runner's),
//! and the CLI exit codes (a failed handshake is a status-0 result, which the runner maps to 2).
//! The messages expected below are what Node printed for the same servers; the one Node takes
//! from OpenSSL (a client certificate the server demanded) is library text under ADR-003.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use rustls::RootCertStore;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::WebPkiClientVerifier;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;

use core_http_rs::port::invoke::{HttpInvokeOptions, HttpInvokeResult, invoke_http};
use core_tls_rustls_rs::certs::{TlsCertInput, TlsCertLayer, TlsCertOptions, resolve_tls_certs};
use core_tls_rustls_rs::config::root_store;

const CLIENT_KEY_PASSPHRASE: &str = "preman-test";
const UNTRUSTED: &str = "unable to verify the first certificate";
const UNTRUSTED_HINT: &str = "the server certificate is not trusted; pass --ssl-extra-ca-certs <path> to trust its CA, or -k to skip verification";
const WRONG_HOST: &str = "Hostname/IP does not match certificate's altnames: Host: localhost. is not in the cert's altnames: DNS:wrong.example";
const WRONG_HOST_HINT: &str = "the server certificate does not cover the host you dialled; dial a host it covers, or pass -k to skip verification (Host: localhost. is not in the cert's altnames: DNS:wrong.example)";

fn ssl(name: &str) -> String {
    let path: PathBuf = [
        env!("CARGO_MANIFEST_DIR"),
        "..",
        "..",
        "test",
        "fixtures",
        "ssl",
        name,
    ]
    .iter()
    .collect();
    path.to_string_lossy().into_owned()
}

fn certs(name: &str) -> Vec<CertificateDer<'static>> {
    CertificateDer::pem_file_iter(ssl(name))
        .and_then(Iterator::collect)
        .unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn tls_options(input: TlsCertInput) -> TlsCertOptions {
    let layer = TlsCertLayer {
        label: "--ssl-*".to_owned(),
        base_dir: env!("CARGO_MANIFEST_DIR").to_owned(),
        input,
    };
    resolve_tls_certs(&[layer]).unwrap_or_else(|e| panic!("{}", e.message))
}

fn trusting_the_ca() -> TlsCertInput {
    TlsCertInput {
        extra_ca_certs: Some(ssl("ca.crt")),
        ..TlsCertInput::default()
    }
}

/// An HTTPS server answering `ok` once per connection; with `mutual` it demands a client
/// certificate signed by the fixture CA, and records the leaf each client presented.
struct Server {
    port: u16,
    peers: Arc<Mutex<Vec<Vec<u8>>>>,
}

async fn start(cert: &str, mutual: bool) -> Server {
    let key = PrivateKeyDer::from_pem_file(ssl(&format!("{cert}.key")))
        .unwrap_or_else(|e| panic!("{cert}.key: {e}"));
    let builder = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap_or_else(|e| panic!("{e}"));
    let builder = if mutual {
        let mut roots = RootCertStore::empty();
        roots.add_parsable_certificates(certs("ca.crt"));
        let verifier = WebPkiClientVerifier::builder_with_provider(
            Arc::new(roots),
            Arc::new(rustls::crypto::ring::default_provider()),
        )
        .build()
        .unwrap_or_else(|e| panic!("{e}"));
        builder.with_client_cert_verifier(verifier)
    } else {
        builder.with_no_client_auth()
    };
    let config = builder
        .with_single_cert(certs(&format!("{cert}.crt")), key)
        .unwrap_or_else(|e| panic!("{e}"));
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let port = listener.local_addr().map(|a| a.port()).unwrap_or_default();
    let peers = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&peers);
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let acceptor = acceptor.clone();
            let seen = Arc::clone(&seen);
            tokio::spawn(async move {
                let Ok(mut stream) = acceptor.accept(socket).await else {
                    return;
                };
                if let Some(leaf) = stream
                    .get_ref()
                    .1
                    .peer_certificates()
                    .and_then(|c| c.first())
                {
                    seen.lock().map(|mut s| s.push(leaf.to_vec())).ok();
                }
                let mut head = Vec::new();
                let mut buf = [0u8; 1024];
                while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => head.extend_from_slice(&buf[..n]),
                    }
                }
                let reply = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok";
                stream.write_all(reply).await.ok();
                stream.shutdown().await.ok();
            });
        }
    });
    Server { port, peers }
}

async fn get(server: &Server, tls: &TlsCertOptions) -> HttpInvokeResult {
    let url = url::Url::parse(&format!("https://localhost:{}/echo", server.port))
        .unwrap_or_else(|e| panic!("{e}"));
    invoke_http(HttpInvokeOptions {
        url,
        method: "GET".to_owned(),
        headers: Vec::new(),
        body: None,
        timeout_ms: 5000,
        jar: None,
        max_redirects: None,
        tls_certs: tls,
        signal: None,
        stream: None,
        pool: None,
    })
    .await
}

#[tokio::test]
async fn given_tls_server_with_private_ca_when_run_without_ca_certs_then_handshake_fails_and_suggests_ssl_extra_ca_certs()
 {
    let server = start("server", false).await;
    let result = get(&server, &tls_options(TlsCertInput::default())).await;
    assert_eq!(result.status_code, 0);
    assert_eq!(result.message, UNTRUSTED);
    assert_eq!(result.warnings, [UNTRUSTED_HINT]);
}

#[tokio::test]
async fn given_tls_server_with_private_ca_when_run_with_ssl_extra_ca_certs_then_request_succeeds() {
    let server = start("server", false).await;
    let result = get(&server, &tls_options(trusting_the_ca())).await;
    assert_eq!((result.status_code, result.body.as_str()), (200, "ok"));
    assert_eq!(result.message, "");
}

#[tokio::test]
async fn given_tls_server_with_private_ca_when_run_with_insecure_then_request_succeeds() {
    for cert in ["server", "wrong-host"] {
        let server = start(cert, false).await;
        let insecure = TlsCertInput {
            insecure: Some(true),
            ..TlsCertInput::default()
        };
        let result = get(&server, &tls_options(insecure)).await;
        assert_eq!(result.status_code, 200, "{cert}: {}", result.message);
    }
}

#[tokio::test]
async fn given_second_ca_only_when_run_against_first_cas_server_then_handshake_fails() {
    let server = start("server", false).await;
    let other = TlsCertInput {
        extra_ca_certs: Some(ssl("other-ca.crt")),
        ..TlsCertInput::default()
    };
    let result = get(&server, &tls_options(other)).await;
    assert_eq!(
        (result.status_code, result.message.as_str()),
        (0, UNTRUSTED)
    );
    assert_eq!(result.warnings, [UNTRUSTED_HINT]);
}

#[test]
fn given_public_roots_needed_when_custom_ca_supplied_then_public_roots_still_verify() {
    let store = root_store(&tls_options(trusting_the_ca()));
    assert_eq!(store.len(), webpki_roots::TLS_SERVER_ROOTS.len() + 1);
    let none = root_store(&tls_options(TlsCertInput::default()));
    assert_eq!(none.len(), webpki_roots::TLS_SERVER_ROOTS.len());
}

#[tokio::test]
async fn given_hostname_not_in_san_when_run_then_error_names_the_host_and_the_cert_name() {
    let server = start("wrong-host", false).await;
    let result = get(&server, &tls_options(trusting_the_ca())).await;
    assert_eq!(
        (result.status_code, result.message.as_str()),
        (0, WRONG_HOST)
    );
    assert_eq!(result.warnings, [WRONG_HOST_HINT]);
}

#[tokio::test]
async fn given_mutual_tls_server_when_run_without_client_cert_then_rejected() {
    let server = start("server", true).await;
    let result = get(&server, &tls_options(trusting_the_ca())).await;
    assert_eq!(result.status_code, 0);
    assert!(!result.message.is_empty());
}

#[tokio::test]
async fn given_mutual_tls_server_when_run_with_client_cert_then_server_sees_the_expected_subject() {
    let client = certs("client.crt");
    for (cert, key) in [
        ("client.crt", Some("client.key")),
        ("client-combined.pem", None),
    ] {
        let server = start("server", true).await;
        let input = TlsCertInput {
            client_cert: Some(ssl(cert)),
            client_key: key.map(ssl),
            ..trusting_the_ca()
        };
        let result = get(&server, &tls_options(input)).await;
        assert_eq!(result.status_code, 200, "{cert}: {}", result.message);
        let peers = server.peers.lock().map(|p| p.clone()).unwrap_or_default();
        assert_eq!(peers, [client[0].to_vec()], "{cert}");
    }
}

#[test]
fn given_encrypted_client_key_when_run_without_passphrase_then_preman_error() {
    let layer = TlsCertLayer {
        label: "--ssl-*".to_owned(),
        base_dir: env!("CARGO_MANIFEST_DIR").to_owned(),
        input: TlsCertInput {
            client_cert: Some(ssl("client.crt")),
            client_key: Some(ssl("client-encrypted.key")),
            ..trusting_the_ca()
        },
    };
    let Err(error) = resolve_tls_certs(&[layer]) else {
        panic!("an encrypted key without its passphrase resolved");
    };
    assert_eq!(error.exit_code as i32, 1);
    assert!(
        error
            .details
            .iter()
            .any(|d| d.contains("--ssl-client-passphrase")),
        "{:?}",
        error.details
    );
}

#[tokio::test]
async fn given_encrypted_client_key_when_run_with_passphrase_then_request_succeeds() {
    let server = start("server", true).await;
    let input = TlsCertInput {
        client_cert: Some(ssl("client.crt")),
        client_key: Some(ssl("client-encrypted.key")),
        client_passphrase: Some(CLIENT_KEY_PASSPHRASE.to_owned()),
        ..trusting_the_ca()
    };
    let result = get(&server, &tls_options(input)).await;
    assert_eq!(result.status_code, 200, "{}", result.message);
    let peers = server.peers.lock().map(|p| p.len()).unwrap_or_default();
    assert_eq!(peers, 1);
}

#[tokio::test]
async fn given_plaintext_target_and_cert_flags_when_run_then_flags_are_ignored_without_error() {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let port = listener.local_addr().map(|a| a.port()).unwrap_or_default();
    tokio::spawn(async move {
        if let Ok((mut socket, _)) = listener.accept().await {
            let mut buf = [0u8; 4096];
            if !matches!(socket.read(&mut buf).await, Ok(n) if n > 0) {
                return;
            }
            let reply = b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            socket.write_all(reply).await.ok();
        }
    });
    let input = TlsCertInput {
        client_cert: Some(ssl("client-combined.pem")),
        insecure: Some(true),
        ..trusting_the_ca()
    };
    let tls = tls_options(input);
    let url =
        url::Url::parse(&format!("http://127.0.0.1:{port}/echo")).unwrap_or_else(|e| panic!("{e}"));
    let result = invoke_http(HttpInvokeOptions {
        url,
        method: "GET".to_owned(),
        headers: Vec::new(),
        body: None,
        timeout_ms: 5000,
        jar: None,
        max_redirects: None,
        tls_certs: &tls,
        signal: None,
        stream: None,
        pool: None,
    })
    .await;
    assert_eq!(result.status_code, 200, "{}", result.message);
}
