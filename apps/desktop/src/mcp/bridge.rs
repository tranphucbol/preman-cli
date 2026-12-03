//! The stdio bridge (record 092): the app's own binary, started by an agent with
//! [`MCP_BRIDGE_FLAG`](protocol::mcp::MCP_BRIDGE_FLAG), forwarding each JSON-RPC line on stdin to
//! the running app's server and its answer to stdout. It opens no window and no workspace, so the
//! one engine host per workspace stays the window's; an agent without the app open is told so.
//!
//! The port and token are read from the profile on every message, so turning the server off and
//! on or regenerating the token needs no restart of the agent.

use std::io::{BufRead, Write};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};

use super::url;
use crate::store;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// JSON-RPC's code for an error the server defines.
const SERVER_ERROR: i64 = -32_000;
const NOT_SERVING: &str = "preman is not open, or its MCP server is off: open preman and turn it on in Settings → MCP";
const PROTOCOL_HEADER: &str = "MCP-Protocol-Version";

pub fn serve(profile: &Path) -> i32 {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .http_status_as_error(false)
        .build()
        .into();
    let out = Arc::new(Mutex::new(std::io::stdout()));
    let version: Arc<Mutex<Option<String>>> = Arc::default();
    let mut threads = Vec::new();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else {
            break;
        };
        if line.trim().is_empty() {
            continue;
        }
        let (agent, out, version, profile) = (
            agent.clone(),
            Arc::clone(&out),
            Arc::clone(&version),
            profile.to_owned(),
        );
        // A run holds its call open until it finishes; each message gets its own thread so a
        // cancellation or another call is not queued behind it.
        threads.push(std::thread::spawn(move || {
            if let Some(answer) = forward(&agent, &profile, &version, &line) {
                let mut out = out.lock().unwrap_or_else(PoisonError::into_inner);
                let _ = writeln!(out, "{answer}");
                let _ = out.flush();
            }
        }));
        threads.retain(|thread| !thread.is_finished());
    }
    for thread in threads {
        let _ = thread.join();
    }
    0
}

/// The answer to write for `line`, if it needs one: the server's, or an error the agent shows.
fn forward(agent: &ureq::Agent, profile: &Path, version: &Mutex<Option<String>>, line: &str) -> Option<String> {
    let message: Value = serde_json::from_str(line).ok()?;
    let id = message.get("id").cloned();
    let Some((settings, token)) = store::read_mcp(profile).filter(|(settings, _)| settings.enabled) else {
        return id.map(|id| failure(id, NOT_SERVING));
    };
    let mut request = agent
        .post(url(settings.port))
        .header("Authorization", format!("Bearer {token}"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream");
    if let Some(version) = version.lock().unwrap_or_else(PoisonError::into_inner).clone() {
        request = request.header(PROTOCOL_HEADER, version);
    }
    let mut response = match request.send(line) {
        Ok(response) => response,
        Err(_) => return id.map(|id| failure(id, NOT_SERVING)),
    };
    let status = response.status();
    let body = response.body_mut().read_to_string().unwrap_or_default();
    if !status.is_success() {
        let reason = format!("preman's MCP server answered {status}: {}", body.trim());
        return id.map(|id| failure(id, &reason));
    }
    let body = body.trim();
    if body.is_empty() {
        return None;
    }
    let answer: Value = serde_json::from_str(body).ok()?;
    if let Some(negotiated) = answer.pointer("/result/protocolVersion").and_then(Value::as_str) {
        *version.lock().unwrap_or_else(PoisonError::into_inner) = Some(negotiated.to_owned());
    }
    Some(answer.to_string())
}

fn failure(id: Value, message: &str) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": SERVER_ERROR, "message": message } }).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_no_profile_when_a_request_is_forwarded_then_it_is_answered_with_an_error() {
        let profile = tempfile::tempdir().unwrap();
        let agent: ureq::Agent = ureq::Agent::config_builder().build().into();
        let answer = forward(
            &agent,
            profile.path(),
            &Mutex::new(None),
            r#"{"jsonrpc":"2.0","id":7,"method":"tools/list"}"#,
        )
        .unwrap();
        let answer: Value = serde_json::from_str(&answer).unwrap();
        assert_eq!(answer["id"], 7);
        assert_eq!(answer["error"]["message"], NOT_SERVING);
    }

    #[test]
    fn given_a_notification_when_nothing_serves_then_nothing_is_written() {
        let profile = tempfile::tempdir().unwrap();
        let agent: ureq::Agent = ureq::Agent::config_builder().build().into();
        let line = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
        assert!(forward(&agent, profile.path(), &Mutex::new(None), line).is_none());
    }
}
