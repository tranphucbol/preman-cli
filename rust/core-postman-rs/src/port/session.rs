//! Port of `session.ts`: the access token Postman Desktop holds, read from its window's
//! localStorage over the Chrome DevTools Protocol.

use std::time::Duration;

use core_errors_rs::{Exit, PremanError};
use core_tls_rustls_rs::certs::empty_tls_certs;
use core_workspace_rs::port::path;
use core_workspace_rs::port::text::{exists, io_message};
use core_yaml_rs::check::Schema::{Array, Num, Object, Str};
use core_yaml_rs::check::{Schema, field, optional, safe_parse};
use core_yaml_rs::value::{Value, number_to_string};
use url::Url;

use super::model::parse_response;
use super::web::{fetch, json_parse};
use super::ws::{WebSocket, websocket_url};

const DEVTOOLS_PORT_FILE: &str = "DevToolsActivePort";
const LOOPBACK: &str = "127.0.0.1";
const TARGET_LIST_PATH: &str = "/json/list";
const POSTMAN_PAGE_HOST: &str = "desktop.postman.com";
const PAGE_TARGET_TYPE: &str = "page";
const ACCESS_TOKEN_KEY: &str = "access_token";
const TEAM_ID_PARAM: &str = "teamId";
const DOM_STORAGE_ENABLE: &str = "DOMStorage.enable";
const GET_DOM_STORAGE_ITEMS: &str = "DOMStorage.getDOMStorageItems";
const ENABLE_MESSAGE_ID: u32 = 1;
const READ_MESSAGE_ID: f64 = 2.0;
const HARVEST_TIMEOUT_MS: u64 = 10_000;
const SIGN_IN_ADVICE: &str = "open Postman Desktop and sign in, then try again";
const MAX_PORT: f64 = 65_535.0;

/// What the proxy needs: the token, and the team the window was showing, if any.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PostmanSession {
    pub access_token: String,
    pub team_id: Option<String>,
}

static TARGET_LIST: Schema = Array(&Object(&[
    field("type", Str),
    field("url", Str),
    optional("webSocketDebuggerUrl", Str),
]));

static STORAGE_REPLY: Schema = Object(&[
    field("id", Num),
    optional("result", Object(&[field("entries", Array(&Array(&Str)))])),
    optional("error", Object(&[field("message", Str)])),
]);

fn usage(message: String, details: Vec<String>) -> PremanError {
    PremanError::new(message)
        .with_exit_code(Exit::Cli)
        .with_details(details)
}

fn transport(message: String, details: Vec<String>) -> PremanError {
    usage(message, details).with_exit_code(Exit::Transport)
}

/// A JS exception that is not a `PremanError` (`SyntaxError`, `TypeError`): same text, exit 1.
fn thrown(message: String) -> PremanError {
    PremanError::new(message).with_exit_code(Exit::Cli)
}

/// ECMAScript's `String.prototype.trim` set: Unicode `White_Space` less U+0085, plus U+FEFF.
fn js_trim(text: &str) -> &str {
    text.trim_matches(|c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}')
}

/// `Number.parseInt(text, 10)` on trimmed text: a sign, then the leading digits.
fn parse_int(text: &str) -> f64 {
    let (sign, rest) = match text.strip_prefix('-') {
        Some(rest) => (-1.0, rest),
        None => (1.0, text.strip_prefix('+').unwrap_or(text)),
    };
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse::<f64>().map_or(f64::NAN, |n| sign * n)
}

fn read_debug_port(postman_app_data: &str) -> Result<f64, PremanError> {
    let file = path::join(&[postman_app_data, DEVTOOLS_PORT_FILE]);
    if !exists(&file) {
        return Err(usage(
            "Postman Desktop does not appear to be running".into(),
            vec![format!("no {file}"), SIGN_IN_ADVICE.into()],
        ));
    }
    let bytes = std::fs::read(&file).map_err(|e| thrown(io_message(&e, "read", &file)))?;
    let text = String::from_utf8_lossy(&bytes);
    let first = js_trim(text.split('\n').next().unwrap_or_default());
    let port = parse_int(first);
    if !port.is_finite() || port.fract() != 0.0 || port <= 0.0 {
        return Err(usage(
            format!("could not read a debugging port from {file}"),
            vec![format!("line 1 was \"{first}\""), SIGN_IN_ADVICE.into()],
        ));
    }
    Ok(port)
}

async fn read_target_list(port: f64) -> Result<Value, PremanError> {
    let shown = number_to_string(port);
    let url = format!("http://{LOOPBACK}:{shown}{TARGET_LIST_PATH}");
    let reached = if port > MAX_PORT {
        Err(format!("Failed to parse URL from {url}"))
    } else {
        fetch(&url, "GET", &[], None, &empty_tls_certs(), None).await
    };
    let response = reached.map_err(|cause| {
        transport(
            format!("could not reach Postman Desktop on port {shown}"),
            vec![cause, SIGN_IN_ADVICE.into()],
        )
    })?;
    if !response.ok() {
        return Err(transport(
            format!(
                "Postman Desktop answered {} on {TARGET_LIST_PATH}",
                response.status
            ),
            vec![SIGN_IN_ADVICE.into()],
        ));
    }
    response.json().map_err(thrown)
}

struct WindowTarget {
    debugger_url: String,
    page_url: String,
}

fn pick_window_target(targets: &Value, port: f64) -> Result<WindowTarget, PremanError> {
    let list = parse_response(&TARGET_LIST, targets, TARGET_LIST_PATH)?;
    let found = match &list {
        Value::Seq(items) => items.iter().find_map(|target| {
            let text = |key| target.get(key).and_then(Value::as_str);
            let page = text("type") == Some(PAGE_TARGET_TYPE)
                && text("url").is_some_and(|u| u.contains(POSTMAN_PAGE_HOST));
            page.then(|| text("webSocketDebuggerUrl"))
                .flatten()
                .map(|debugger| WindowTarget {
                    debugger_url: debugger.to_owned(),
                    page_url: text("url").unwrap_or_default().to_owned(),
                })
        }),
        _ => None,
    };
    found.ok_or_else(|| {
        usage(
            format!(
                "Postman Desktop is listening on port {} but its main window was not found",
                number_to_string(port)
            ),
            vec![
                format!("no {PAGE_TARGET_TYPE} target served from {POSTMAN_PAGE_HOST}"),
                SIGN_IN_ADVICE.into(),
            ],
        )
    })
}

fn team_id_from(page_url: &str) -> Option<String> {
    let parsed = Url::parse(page_url).ok()?;
    let team = parsed
        .query_pairs()
        .find(|(key, _)| key == TEAM_ID_PARAM)?
        .1
        .into_owned();
    (!team.is_empty()).then_some(team)
}

/// The storage reply's verdict: `None` while the frame is not the answer to the read.
fn read_reply(
    text: &str,
    origin: &str,
    page_url: &str,
) -> Option<Result<PostmanSession, PremanError>> {
    let frame = json_parse(text).ok()?;
    let reply = safe_parse(&STORAGE_REPLY, &frame).ok()?;
    if reply.get("id") != Some(&Value::Num(READ_MESSAGE_ID)) {
        return None;
    }
    if let Some(error) = reply.get("error") {
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or_default();
        return Some(Err(usage(
            format!("Postman Desktop refused to read its own storage: {message}"),
            vec![
                format!("asked for {origin} localStorage over {GET_DOM_STORAGE_ITEMS}"),
                SIGN_IN_ADVICE.into(),
            ],
        )));
    }
    let entries = reply.get("result").and_then(|r| r.get("entries"));
    let token = match entries {
        Some(Value::Seq(entries)) => entries.iter().find_map(|entry| match entry {
            Value::Seq(pair) if pair.first().and_then(Value::as_str) == Some(ACCESS_TOKEN_KEY) => {
                Some(pair.get(1).and_then(Value::as_str))
            }
            _ => None,
        }),
        _ => None,
    };
    match token.flatten() {
        Some(token) if !token.is_empty() => Some(Ok(PostmanSession {
            access_token: token.to_owned(),
            team_id: team_id_from(page_url),
        })),
        _ => Some(Err(usage(
            "Postman Desktop is running but nobody is signed in".into(),
            vec![
                format!("no {ACCESS_TOKEN_KEY} in the window's storage"),
                SIGN_IN_ADVICE.into(),
            ],
        ))),
    }
}

/// Attach, ask, and wait for the answer to the read. A connection that ends without one leaves
/// the caller's clock to run out, as the original's socket does.
async fn attach(
    target: &WindowTarget,
    url: &Url,
    origin: &str,
) -> Result<PostmanSession, PremanError> {
    let refused = || {
        transport(
            format!(
                "could not attach to Postman Desktop at {}",
                target.debugger_url
            ),
            vec![SIGN_IN_ADVICE.into()],
        )
    };
    let mut socket = WebSocket::connect(url).await.map_err(|_| refused())?;
    let enable =
        serde_json::json!({ "id": ENABLE_MESSAGE_ID, "method": DOM_STORAGE_ENABLE, "params": {} });
    let read = serde_json::json!({
        "id": READ_MESSAGE_ID as u32,
        "method": GET_DOM_STORAGE_ITEMS,
        "params": { "storageId": { "securityOrigin": origin, "isLocalStorage": true } },
    });
    // A write into a socket the window already hung up on fires no `error` in undici: the
    // socket closes and the caller's clock runs out, as below.
    for message in [enable, read] {
        if socket.send_text(&message.to_string()).await.is_err() {
            std::future::pending::<()>().await;
        }
    }
    loop {
        match socket.next_text().await {
            Ok(Some(text)) => {
                if let Some(verdict) = read_reply(&text, origin, &target.page_url) {
                    socket.close().await;
                    return verdict;
                }
            }
            Ok(None) => std::future::pending::<()>().await,
            Err(_) => return Err(refused()),
        }
    }
}

async fn read_stored_token(target: &WindowTarget) -> Result<PostmanSession, PremanError> {
    let page = Url::parse(&target.page_url).map_err(|_| thrown("Invalid URL".into()))?;
    let origin = page.origin().ascii_serialization();
    let url = websocket_url(&target.debugger_url).map_err(thrown)?;
    let deadline = Duration::from_millis(HARVEST_TIMEOUT_MS);
    tokio::time::timeout(deadline, attach(target, &url, &origin))
        .await
        .unwrap_or_else(|_| {
            Err(usage(
                "Postman Desktop did not answer in time".into(),
                vec![
                    format!("waited {HARVEST_TIMEOUT_MS}ms for its {ACCESS_TOKEN_KEY}"),
                    SIGN_IN_ADVICE.into(),
                ],
            ))
        })
}

/// `harvestToken`: Postman Desktop must be running with `--remote-debugging-port`, which it
/// records in `DevToolsActivePort` under its app data directory.
pub async fn harvest_token(postman_app_data: &str) -> Result<PostmanSession, PremanError> {
    let port = read_debug_port(postman_app_data)?;
    let targets = read_target_list(port).await?;
    let target = pick_window_target(&targets, port)?;
    read_stored_token(&target).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ports_parse_as_parse_int_does() {
        assert_eq!(parse_int("9222"), 9222.0);
        assert_eq!(parse_int("9222abc"), 9222.0);
        assert_eq!(parse_int("+7"), 7.0);
        assert_eq!(parse_int("-7"), -7.0);
        assert!(parse_int("not-a-port").is_nan());
        assert!(parse_int("0x10") == 0.0);
        assert_eq!(js_trim("\u{feff} 12\r"), "12");
    }
}
