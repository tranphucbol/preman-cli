//! `grpc/call.ts`: everything a unary call is, resolved and stopped short of the wire.

use preman_errors::PremanError;
use preman_http::headers::{KeyValue, normalize_properties, yaml_to_json};
use preman_scripts::live::{Property, PropertyList};
use preman_vars::interpolate::DynamicSource;
use preman_vars::store::VariableStore;
use preman_vars::template::{Template, TemplateOptions, resolve_list};
use preman_workspace::collections::RequestEntry;
use preman_workspace::files::{ResolvedAuth, ScriptLevel, resolve_auth};
use preman_yaml::Value as Yaml;
use serde_json::Value;

use super::auth::apply_grpc_auth;
use super::message::parse_message_body;
use super::schema::{ResolveMethodOptions, ResolvedMethod, resolve_method};
use super::target::{GrpcTarget, ResolveTargetOptions, resolve_target};

const METADATA_LABEL: &str = "metadata";
const BODY_ERROR_LABEL: &str = "request body is not valid JSON";
/// The url and the method path are consumed before anything could rescue them.
const STRICT: TemplateOptions = TemplateOptions { strict: true };

/// `ResolveGrpcCallOptions`.
pub struct ResolveGrpcCallOptions<'a> {
    pub entry: &'a RequestEntry,
    /// The parsed `grpc-request`, defaults applied.
    pub request: &'a Yaml,
    pub store: &'a VariableStore,
    /// Read for `config/application-local.yml` when the request names no host.
    pub workspace_root: &'a str,
    pub url_override: Option<&'a str>,
    pub tls_override: Option<bool>,
    pub include_dirs_for: &'a dyn Fn(&str) -> Vec<String>,
    pub prefer_descriptor: bool,
    pub dynamic: &'a mut dyn DynamicSource,
}

/// `ResolvedGrpcCall`.
#[derive(Debug, Clone)]
pub struct ResolvedGrpcCall {
    pub target: GrpcTarget,
    pub method: ResolvedMethod,
    /// The resolved `methodPath`, in whichever form the file wrote it.
    pub method_path: String,
    /// Enabled entries only, keys lowercased as they go on the wire.
    pub metadata: Vec<KeyValue>,
    pub message: Value,
    pub auth: Option<ResolvedAuth>,
    pub warnings: Vec<String>,
}

fn field<'a>(value: &'a Yaml, name: &str) -> Option<&'a Yaml> {
    match value {
        Yaml::Map(map) => map.get(name),
        _ => None,
    }
}

fn text<'a>(value: &'a Yaml, name: &str) -> Option<&'a str> {
    field(value, name).and_then(Yaml::as_str)
}

/// Everything a call is but its method: all a request that asks the server for its schema
/// (plan 037, decision 14) resolves to without the network.
#[derive(Debug, Clone)]
pub struct GrpcCallParts {
    pub target: GrpcTarget,
    /// The resolved `methodPath`, in whichever form the file wrote it.
    pub method_path: String,
    /// Enabled entries only, keys lowercased as they go on the wire.
    pub metadata: Vec<KeyValue>,
    pub message: Value,
    pub auth: Option<ResolvedAuth>,
    pub warnings: Vec<String>,
}

/// `resolveGrpcCall`: one pass, since there are no scripts to resolve around.
pub fn resolve_grpc_call(
    options: ResolveGrpcCallOptions<'_>,
) -> Result<ResolvedGrpcCall, PremanError> {
    let (entry, request) = (options.entry, options.request);
    let (include_dirs_for, prefer_descriptor) =
        (options.include_dirs_for, options.prefer_descriptor);
    let parts = resolve_grpc_call_parts(options)?;

    let descriptor = field(request, "methodDescriptor").map(yaml_to_json);
    let method = resolve_method(&ResolveMethodOptions {
        request_file_path: &entry.file_path,
        schema_location: field(request, "schema").and_then(|s| text(s, "location")),
        method_descriptor: descriptor.as_ref(),
        method_path: &parts.method_path,
        include_dirs_for,
        prefer_descriptor,
    })?;
    let mut warnings = parts.warnings;
    warnings.extend(method.warnings.iter().cloned());
    Ok(ResolvedGrpcCall {
        target: parts.target,
        method,
        method_path: parts.method_path,
        metadata: parts.metadata,
        message: parts.message,
        auth: parts.auth,
        warnings,
    })
}

/// [`resolve_grpc_call`] short of the method, in the same order, so a failure is the one a full
/// resolve would raise first.
pub fn resolve_grpc_call_parts(
    options: ResolveGrpcCallOptions<'_>,
) -> Result<GrpcCallParts, PremanError> {
    let ResolveGrpcCallOptions {
        entry,
        request,
        store,
        dynamic,
        ..
    } = options;
    let mut warnings = Vec::new();

    let authored_path = text(request, "methodPath").unwrap_or_default();
    let method_path = Template::new(authored_path, store, "methodPath", STRICT, dynamic)?
        .resolved()
        .to_owned();
    // With --url the authored one is never read, so an unresolvable {{grpc_url}} cannot block it.
    let url = match options.url_override {
        Some(url) => url.to_owned(),
        None => {
            let authored = text(request, "url").unwrap_or_default();
            Template::new(authored, store, "url", STRICT, dynamic)?
                .resolved()
                .to_owned()
        }
    };
    let target = resolve_target(&ResolveTargetOptions {
        url,
        workspace_root: options.workspace_root.to_owned(),
        override_url: options.url_override.map(str::to_owned),
        tls_override: options.tls_override,
        default_port: None,
    })?;

    // Flattened first, so a map-shaped `metadata:` reaches the wire the same as the array form.
    let source = field(request, METADATA_LABEL).map(yaml_to_json);
    let authored = resolve_list(
        &normalize_properties(source.as_ref(), METADATA_LABEL)?,
        store,
        |key| format!("{METADATA_LABEL}.{key}"),
        dynamic,
    )?;
    let properties = authored.entries.into_iter().map(|e| Property {
        key: e.key,
        value: e.value,
        disabled: e.disabled == Some(true),
        part: None,
    });
    let mut metadata = PropertyList::metadata(properties.collect());

    let auth = resolve_auth(entry, field(request, "auth"));
    let mut auth_warnings = apply_grpc_auth(
        auth.as_ref().map(|a| &a.auth),
        &mut metadata,
        store,
        dynamic,
    )?;
    if let Some(auth) = auth
        .as_ref()
        .filter(|a| a.origin.level != ScriptLevel::Request)
    {
        auth_warnings.insert(0, format!("auth inherited from {}", auth.origin.label));
    }
    warnings.extend(auth_warnings);

    let content = field(request, "message")
        .and_then(|m| text(m, "content"))
        .unwrap_or_default();
    let raw = Template::new(
        content,
        store,
        "message body",
        TemplateOptions::default(),
        dynamic,
    )?;
    let message = parse_message_body(raw.resolved(), BODY_ERROR_LABEL)?;

    let metadata = metadata
        .enabled()
        .map(|e| KeyValue {
            key: e.key.to_lowercase(),
            value: e.value.clone(),
            disabled: None,
        })
        .collect();
    Ok(GrpcCallParts {
        target,
        method_path,
        metadata,
        message,
        auth,
        warnings,
    })
}
