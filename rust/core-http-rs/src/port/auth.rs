//! `http/auth.ts`: the resolved `auth` block as a header or a query param.

use core_auth_rs::port::credentials::{RenderedAuth, render_auth};
use core_errors_rs::PremanError;
use core_vars_rs::port::interpolate::DynamicSource;
use core_vars_rs::port::store::VariableStore;
use url::Url;

use super::headers::{KeyValue, js_trim, replace_header};
use super::query::set_search_param;

const AUTH_HEADER: &str = "Authorization";
const REPLACED_REMEDY: &str = "delete the auth block to send the header instead";

/// `applyAuth`: the block wins over an authored header of the same name, as Postman's signers
/// do; `noauth`, no block and an empty bearer token leave the headers as written.
pub fn apply_auth(
    auth: Option<&core_yaml_rs::Value>,
    headers: &mut Vec<KeyValue>,
    url: &mut Url,
    store: &VariableStore,
    dynamic: &mut dyn DynamicSource,
) -> Result<Vec<String>, PremanError> {
    let result = render_auth(auth, store, dynamic)?;
    let mut warnings = result.warnings;
    match result.rendered {
        RenderedAuth::None => {}
        RenderedAuth::Query { key, value } => set_search_param(url, &key, &value),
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
                        Some(core_yaml_rs::Value::Map(map)) => match map.get("type") {
                            Some(core_yaml_rs::Value::Str(t)) => t.clone(),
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
