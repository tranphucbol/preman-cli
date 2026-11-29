//! Port of `packages/core/src/auth/credentials.ts`: an `auth` block made into what goes on the wire.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use core_errors_rs::PremanError;
use core_vars_rs::port::interpolate::{DynamicSource, interpolate_strict};
use core_vars_rs::port::store::VariableStore;
use core_yaml_rs::value::Value;

const NO_AUTH: &str = "noauth";
const API_KEY_IN_QUERY: &str = "query";
const AUTH_HEADER: &str = "Authorization";
const BEARER_PREFIX: &str = "Bearer";
const BASIC_PREFIX: &str = "Basic";
const EMPTY_BEARER: &str = "bearer token is empty; sending the request unauthenticated";
const EMPTY_API_KEY: &str = "apikey auth has no key; sending the request unauthenticated";

/// Everything Postman can export that we know how to send (`SUPPORTED_AUTH_TYPES`).
pub const SUPPORTED_AUTH_TYPES: [&str; 4] = ["noauth", "bearer", "basic", "apikey"];

/// A transport-neutral instruction (`RenderedAuth`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum RenderedAuth {
    #[default]
    None,
    Header {
        name: String,
        value: String,
    },
    Query {
        key: String,
        value: String,
    },
}

/// What [`render_auth`] returns (`RenderedAuthResult`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RenderedAuthResult {
    pub rendered: RenderedAuth,
    pub warnings: Vec<String>,
}

/// Turn an `auth` block (`{type, credentials?}`, as the workspace schemas let it through) into a
/// transport-neutral instruction.
///
/// HTTP and gRPC both need bearer/basic/apikey rendering, and getting base64 or a prefix subtly
/// different between the two would be a nasty bug to chase, so the credential handling lives here
/// and each transport only decides where to put the result. Each credential is resolved on its
/// own, drawing its dynamic values from `source` afresh, as `interpolateStrict` without samples.
///
/// A block the schemas would have refused fails where the original's property access would, with
/// the engine's `TypeError` text.
pub fn render_auth(
    auth: Option<&Value>,
    store: &VariableStore,
    source: &mut dyn DynamicSource,
) -> Result<RenderedAuthResult, PremanError> {
    let Some(auth) = auth else {
        return Ok(RenderedAuthResult::default());
    };
    let declared = match read(Some(auth), "type")? {
        Some(Value::Str(declared)) => declared.as_str(),
        Some(Value::Null) => return Err(cannot_read("null", "trim")),
        None => return Err(cannot_read("undefined", "trim")),
        Some(_) => return Err(type_error("auth.type.trim is not a function")), // recorded-literal: V8's TypeError text
    };
    let kind = js_trim(declared).to_lowercase();
    if kind.is_empty() || kind == NO_AUTH {
        return Ok(RenderedAuthResult::default());
    }
    if !SUPPORTED_AUTH_TYPES.contains(&kind.as_str()) {
        return Err(
            PremanError::new(format!("auth type \"{declared}\" is not supported")).with_details([
                format!("supported types: {}", SUPPORTED_AUTH_TYPES.join(", ")),
            ]),
        );
    }
    let credentials = auth.get("credentials");
    let mut credential = |name: &str| credential(credentials, declared, name, store, source);

    let authorization = |value| RenderedAuth::Header {
        name: AUTH_HEADER.to_owned(),
        value,
    };
    let (rendered, warning) = match kind.as_str() {
        "bearer" => match credential("token")? {
            token if token.is_empty() => (RenderedAuth::None, Some(EMPTY_BEARER)),
            token => (authorization(format!("{BEARER_PREFIX} {token}")), None),
        },
        "basic" => {
            let username = credential("username")?;
            let password = credential("password")?;
            let encoded = STANDARD.encode(format!("{username}:{password}"));
            (authorization(format!("{BASIC_PREFIX} {encoded}")), None)
        }
        _ => {
            let key = credential("key")?;
            let value = credential("value")?;
            if key.is_empty() {
                (RenderedAuth::None, Some(EMPTY_API_KEY))
            } else if js_trim(&credential("in")?).to_lowercase() == API_KEY_IN_QUERY {
                (RenderedAuth::Query { key, value }, None)
            } else {
                (RenderedAuth::Header { name: key, value }, None)
            }
        }
    };
    let warnings = warning.into_iter().map(str::to_owned).collect();
    Ok(RenderedAuthResult { rendered, warnings })
}

/// One credential out of either shape Postman writes (`lookup`).
///
/// A list is not a worse map: it is what Postman's own model holds, so every request that came
/// out of a cloud workspace carries `[{key: "token", value: …}]`. Reading only the map form would
/// authenticate hand-written files and silently drop the token from migrated ones.
fn lookup<'v>(
    credentials: Option<&'v Value>,
    name: &str,
) -> Result<Option<&'v Value>, PremanError> {
    match credentials {
        None => Ok(None),
        Some(Value::Seq(entries)) => {
            for entry in entries {
                if read(Some(entry), "key")?.and_then(Value::as_str) == Some(name) {
                    return Ok(entry.get("value"));
                }
            }
            Ok(None)
        }
        other => read(other, name),
    }
}

/// `value[property]` on a YAML value as JS sees it: `None` is `undefined`.
fn read<'v>(value: Option<&'v Value>, property: &str) -> Result<Option<&'v Value>, PremanError> {
    match value {
        None => Err(cannot_read("undefined", property)),
        Some(Value::Null) => Err(cannot_read("null", property)),
        Some(value) => Ok(value.get(property)),
    }
}

/// V8's `TypeError` for a property read on `null` or `undefined`.
fn cannot_read(receiver: &str, property: &str) -> PremanError {
    type_error(&format!(
        "Cannot read properties of {receiver} (reading '{property}')"
    ))
}

fn credential(
    credentials: Option<&Value>,
    declared: &str,
    name: &str,
    store: &VariableStore,
    source: &mut dyn DynamicSource,
) -> Result<String, PremanError> {
    let text = match lookup(credentials, name)? {
        None | Some(Value::Null) => return Ok(String::new()),
        Some(raw) => raw.js_string().unwrap_or_else(|| raw.json_stringify()),
    };
    let label = format!("auth {declared}.{name}");
    interpolate_strict(&text, store, &label, &mut Vec::new(), source)
}

fn type_error(message: &str) -> PremanError {
    PremanError::new(format!("TypeError: {message}"))
}

/// `String.prototype.trim`.
fn js_trim(s: &str) -> &str {
    s.trim_matches(|c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}')
}
