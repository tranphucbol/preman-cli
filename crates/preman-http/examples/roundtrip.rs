//! Sequential round trips against a local server, for the timing in docs/migration/handoff/wave-3c-http.md:
//! `cargo run --release --example roundtrip -- <port> <count>` against a server already listening
//! on `127.0.0.1:<port>` that answers every request.

use std::time::Instant;

use preman_http::invoke::{HttpInvokeOptions, invoke_http};
use preman_tls::certs::empty_tls_certs;
use url::Url;

const DEFAULT_COUNT: usize = 2000;
const TIMEOUT_MS: u64 = 5000;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let port = args.next().ok_or("usage: roundtrip <port> [count]")?;
    let count = args
        .next()
        .map_or(Ok(DEFAULT_COUNT), |raw| raw.parse::<usize>())
        .map_err(|error| error.to_string())?;
    let url = Url::parse(&format!("http://127.0.0.1:{port}/ping")).map_err(|e| e.to_string())?;
    let tls = empty_tls_certs();
    let started = Instant::now();
    for _ in 0..count {
        let result = invoke_http(HttpInvokeOptions {
            url: url.clone(),
            method: "GET".to_owned(),
            headers: Vec::new(),
            body: None,
            timeout_ms: TIMEOUT_MS,
            jar: None,
            max_redirects: None,
            tls_certs: &tls,
            signal: None,
            stream: None,
            pool: None,
        })
        .await;
        if !result.ok {
            return Err(result.message);
        }
    }
    let elapsed = started.elapsed().as_secs_f64() * 1e3;
    println!(
        "rust: {count} round trips in {elapsed:.0}ms ({:.1}us each)",
        elapsed * 1e3 / count as f64
    );
    Ok(())
}
