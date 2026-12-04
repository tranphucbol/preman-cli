//! `http/auth.ts`: the resolved `auth` block as a header or a query param.

use preman_auth::credentials::{RenderedAuth, render_auth};
use preman_errors::PremanError;
use preman_vars::interpolate::DynamicSource;
use preman_vars::store::VariableStore;
use url::Url;

use super::headers::{KeyValue, js_trim, replace_header};
use super::query::set_search_param;

const AUTH_HEADER: &str = "Authorization";
const REPLACED_REMEDY: &str = "delete the auth block to send the header instead";

/// `applyAuth`: the block wins over an authored header of the same name, as Postman's signers
/// do; `noauth`, no block and an empty bearer token leave the headers as written.
pub fn apply_auth(
    auth: Option<&preman_yaml::Value>,
    headers: &mut Vec<KeyValue>,
    url: &mut Url,
    store: &VariableStore,
    dynamic: &mut dyn DynamicSource,
) -> Result<Vec<String>, PremanError> {
    apply_auth_except(auth, headers, url, store, dynamic, &ScriptOwned::default())
}

/// What a pre-request script wrote itself: header names, lower-cased, and query keys.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScriptOwned {
    pub headers: Vec<String>,
    pub query: Vec<String>,
}

/// [`apply_auth`] after the pre-request scripts. The block is rendered then, so a token a script
/// fetched is the one sent, but a header or param the script set itself stays: the script ran
/// last before the auth moved behind it, and what it wrote is still what goes out.
pub fn apply_auth_except(
    auth: Option<&preman_yaml::Value>,
    headers: &mut Vec<KeyValue>,
    url: &mut Url,
    store: &VariableStore,
    dynamic: &mut dyn DynamicSource,
    owned: &ScriptOwned,
) -> Result<Vec<String>, PremanError> {
    let result = render_auth(auth, store, dynamic)?;
    let mut warnings = result.warnings;
    match result.rendered {
        RenderedAuth::None => {}
        RenderedAuth::Query { key, .. } if owned.query.contains(&key) => {}
        RenderedAuth::Query { key, value } => set_search_param(url, &key, &value),
        RenderedAuth::Header { name, .. } if owned.headers.contains(&name.to_lowercase()) => {}
        RenderedAuth::Header { name, value } => {
            let displaced = replace_header(headers, &name, &value);
            if displaced.is_empty() {
                headers.push(KeyValue {
                    key: name,
                    value,
                    disabled: None,
                });
            } else {
                // bearer and basic share the standard header; apikey names its own.
                let kind = if name == AUTH_HEADER {
                    let declared = match auth {
                        Some(preman_yaml::Value::Map(map)) => match map.get("type") {
                            Some(preman_yaml::Value::Str(t)) => t.clone(),
                            _ => String::new(),
                        },
                        _ => String::new(),
                    };
                    js_trim(&declared).to_lowercase()
                } else {
                    "apikey".to_string()
                };
                warnings.push(format!(
                    "{kind} auth replaced request header \"{name}\"; {REPLACED_REMEDY}"
                ));
            }
        }
    }
    Ok(warnings)
}
