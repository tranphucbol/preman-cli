//! `grpc/auth.ts`: the resolved `auth` block written into request metadata.

use preman_auth::credentials::{RenderedAuth, render_auth};
use preman_errors::PremanError;
use preman_http::headers::js_trim;
use preman_scripts::live::{NewProperty, PropertyList};
use preman_vars::interpolate::DynamicSource;
use preman_vars::store::VariableStore;
use preman_yaml::Value as Yaml;

const REPLACED_REMEDY: &str = "delete the auth block to send the metadata instead";
const QUERY_WARNING: &str = "apikey auth targets the query string, which gRPC has none of; sending the call unauthenticated";

/// `applyGrpcAuth`: gRPC has no header/auth separation, so auth lands in the metadata the request
/// already writes, replacing an entry of the same name as `http/auth.ts` does.
pub fn apply_grpc_auth(
    auth: Option<&Yaml>,
    metadata: &mut PropertyList,
    store: &VariableStore,
    dynamic: &mut dyn DynamicSource,
) -> Result<Vec<String>, PremanError> {
    let result = render_auth(auth, store, dynamic)?;
    let mut warnings = result.warnings;
    let (name, value) = match result.rendered {
        RenderedAuth::None => return Ok(warnings),
        RenderedAuth::Query { .. } => {
            warnings.push(QUERY_WARNING.to_owned());
            return Ok(warnings);
        }
        RenderedAuth::Header { name, value } => (name, value),
    };
    let lower = name.to_lowercase();
    // Silent when nothing changes: a script that set the entry the block is about to render has
    // not been overruled.
    let existing = metadata
        .enabled()
        .filter(|entry| entry.key.to_lowercase() == lower)
        .find(|entry| entry.value != value)
        .map(|entry| entry.key.clone());
    // `remove` then `add`, as postman-runtime's signers do: `upsert` would write over a disabled
    // entry sitting above an enabled one and leave the enabled one on the wire.
    metadata.remove(&name)?;
    metadata.add(NewProperty {
        key: Some(lower),
        value,
        disabled: false,
        part: None,
    })?;
    if let Some(existing) = existing {
        let declared = match auth.and_then(|a| a.get("type")) {
            Some(Yaml::Str(kind)) => kind.as_str(),
            _ => "",
        };
        let kind = js_trim(declared).to_lowercase();
        warnings.push(format!(
            "{kind} auth replaced request metadata \"{existing}\"; {REPLACED_REMEDY}"
        ));
    }
    Ok(warnings)
}
