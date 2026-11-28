//! The keep-alive pool a run owns (ADR-011 amendment): `invoke.ts` rides Node's global agent,
//! which keeps a socket open after a response that ended cleanly and hands it to the next request
//! for the same origin. Without one every request dials, and over TLS handshakes, again.
//!
//! A pool holds sockets registered with the tokio runtime that opened them, so it serves one
//! runtime, and one `TlsCertOptions`: the runner keeps both for a whole run. Idle sockets close
//! after the server's `Keep-Alive: timeout=` hint less a second, or after Node's 5 seconds.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use url::Url;

use super::transport::Io;

/// `http.globalAgent`'s idle timeout when the server gives no hint.
const DEFAULT_IDLE: Duration = Duration::from_millis(5000);
/// Node closes a socket a second before the server's hint would.
const HINT_MARGIN_MS: u64 = 1000;
const MAX_IDLE_PER_ORIGIN: usize = 8;

struct Idle {
    io: Box<dyn Io>,
    expires: Instant,
}

/// Idle HTTP/1.1 connections by origin.
#[derive(Default)]
pub struct ConnectionPool {
    idle: Mutex<HashMap<String, Vec<Idle>>>,
}

impl ConnectionPool {
    pub fn new() -> Self {
        Self::default()
    }

    /// How many sockets wait for a next request.
    pub fn idle_count(&self) -> usize {
        self.idle
            .lock()
            .map_or(0, |idle| idle.values().map(Vec::len).sum())
    }

    /// The most recently parked live socket for `url`'s origin.
    pub(super) fn take(&self, url: &Url) -> Option<Box<dyn Io>> {
        let mut idle = self.idle.lock().ok()?;
        let list = idle.get_mut(&origin_key(url))?;
        let now = Instant::now();
        list.retain(|one| one.expires > now);
        list.pop().map(|one| one.io)
    }

    /// Park a socket whose response ended cleanly.
    pub(super) fn put(&self, url: &Url, io: Box<dyn Io>, keep_alive: Option<&str>) {
        let Some(keep_for) = idle_for(keep_alive) else {
            return;
        };
        let Ok(mut idle) = self.idle.lock() else {
            return;
        };
        let list = idle.entry(origin_key(url)).or_default();
        if list.len() < MAX_IDLE_PER_ORIGIN {
            list.push(Idle {
                io,
                expires: Instant::now() + keep_for,
            });
        }
    }
}

fn origin_key(url: &Url) -> String {
    format!(
        "{}://{}:{}",
        url.scheme(),
        url.host_str().unwrap_or_default(),
        url.port_or_known_default().unwrap_or_default()
    )
}

/// `Agent.prototype.keepSocketAlive`: `timeout=N` keeps the socket N-1 seconds; none keeps it 5.
fn idle_for(keep_alive: Option<&str>) -> Option<Duration> {
    let hint = keep_alive.and_then(|value| {
        let digits: String = value
            .trim_start()
            .strip_prefix("timeout=")?
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        digits.parse::<u64>().ok()
    });
    match hint {
        None => Some(DEFAULT_IDLE),
        Some(seconds) => {
            let ms = seconds.saturating_mul(1000).checked_sub(HINT_MARGIN_MS)?;
            (ms > 0).then(|| Duration::from_millis(ms))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_time_follows_the_servers_hint() {
        assert_eq!(idle_for(None), Some(DEFAULT_IDLE));
        assert_eq!(idle_for(Some("timeout=5")), Some(Duration::from_secs(4)));
        assert_eq!(idle_for(Some("timeout=1")), None);
        assert_eq!(idle_for(Some("max=100")), Some(DEFAULT_IDLE));
    }

    #[test]
    fn origins_include_the_default_port() {
        let url = Url::parse("https://example.com/a").unwrap();
        assert_eq!(origin_key(&url), "https://example.com:443");
    }
}
