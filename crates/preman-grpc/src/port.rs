//! The Rust port of `packages/core/src/grpc/`.
//!
//! Rust callers use the modules below (`core::grpc` in the glossary): [`call`] resolves a request,
//! [`engine`] sends it over an injectable channel cache (the client itself is the plain crate
//! core-grpc-client-rs, re-exported as [`client`]). The protobufjs half (loading `.proto`
//! files and descriptors, JSON conversion both ways) is the plain crate core-protobuf-rs. This
//! file is only the JS-facing surface the bindings call, in the shapes `record/original.mjs`
//! hands the original: a store as its fields, a `PropertyList` as its rows, `includeDirs` as a
//! list where the original takes a resolver, and a resolved method as a summary plus the bytes
//! its serializers produce for the probes the case names.

#![forbid(unsafe_code)]

pub mod auth;
pub mod call;
pub mod engine;
pub mod message;
pub mod schema;
pub mod target;

pub use core_grpc_client_rs as client;

use std::sync::Arc;

use core_errors_rs::PremanError;
use core_http_rs::port::headers::json_to_yaml;
use core_http_rs::port::values::{js_string, store_from_js};
use core_protobuf_rs::json::stringify;
use core_scripts_rs::live::{Property, PropertyList};
use core_vars_rs::port::interpolate::NoGenerators;
use core_workspace_rs::port::collections::RequestEntry;
use core_workspace_rs::port::definitions::{GroupDefinition, GroupKind};
use serde_json::{Value, json};

use crate::js;
use schema::ResolvedMethod;

fn message(error: PremanError) -> String {
    error.message
}

pub fn optional(value: &Value) -> Option<&Value> {
    Some(value).filter(|v| !v.is_null() && !js::is_undefined(v))
}

pub fn optional_string(value: &Value) -> Option<String> {
    optional(value).map(js_string)
}

fn or_undefined(value: Option<String>) -> Value {
    value.map_or_else(js::undefined, Value::String)
}

fn rows(list: &PropertyList) -> Value {
    let rows = list
        .all()
        .iter()
        .map(|p| json!({ "key": p.key, "value": p.value, "disabled": p.disabled }));
    Value::Array(rows.collect())
}

/// A `PropertyList` from the rows the adapter hands over.
pub fn property_list(value: &Value) -> PropertyList {
    let rows = value.as_array().map(Vec::as_slice).unwrap_or_default();
    PropertyList::metadata(
        rows.iter()
            .map(|row| Property {
                key: js_string(&row["key"]),
                value: js_string(&row["value"]),
                disabled: row["disabled"] == Value::Bool(true),
            })
            .collect(),
    )
}

pub fn include_dirs(value: &Value) -> Vec<String> {
    let dirs = value.as_array().map(Vec::as_slice).unwrap_or_default();
    dirs.iter().map(js_string).collect()
}

/// A resolved method as the adapter reports it, with each probe's encoding or decoding.
fn method_json(method: &ResolvedMethod, options: &Value) -> Value {
    let definition = &method.definition;
    let probe = |result: Result<String, String>| match result {
        Ok(text) => Value::String(text),
        Err(error) => json!({ "error": error }),
    };
    let list = |key: &str| options[key].as_array().cloned().unwrap_or_default();
    let (encode, decode) = (list("encode"), list("decode"));
    let encoded = encode.iter().map(|value| {
        probe(
            definition
                .serialize(value)
                .map(|bytes| bytes.iter().map(|b| format!("{b:02x}")).collect()),
        )
    });
    let decoded = decode.iter().map(|hex| {
        let text = js_string(hex);
        let bytes = (0..text.len() / 2)
            .filter_map(|i| u8::from_str_radix(text.get(2 * i..2 * i + 2)?, 16).ok())
            .collect::<Vec<u8>>();
        probe(definition.deserialize(&bytes).map(|v| stringify(&v, 2)))
    });
    json!({
        "serviceName": method.service_name,
        "methodName": method.method_name,
        "source": method.source.name(),
        "protoPath": or_undefined(method.proto_path.clone()),
        "warnings": method.warnings,
        "path": definition.path,
        "requestStream": definition.request_stream,
        "responseStream": definition.response_stream,
        "encoded": encoded.collect::<Vec<_>>(),
        "decoded": decoded.collect::<Vec<_>>(),
    })
}

/// Port of `applyGrpcAuth` (`packages/core/src/grpc/auth.ts:20`): `{warnings, metadata}`.
pub fn apply_grpc_auth(options: Value) -> Result<Value, String> {
    let auth = json_to_yaml(&options["auth"]);
    let mut metadata = property_list(&options["metadata"]);
    let store = store_from_js(&options["store"])?;
    let warnings = auth::apply_grpc_auth(auth.as_ref(), &mut metadata, &store, &mut NoGenerators)
        .map_err(message)?;
    Ok(json!({ "warnings": warnings, "metadata": rows(&metadata) }))
}

/// Port of `parseMessageBody` (`packages/core/src/grpc/message.ts:20`).
pub fn parse_message_body(raw: String, label: String) -> Result<Value, String> {
    message::parse_message_body(&raw, &label).map_err(message)
}

/// Port of `splitMethodPath` (`packages/core/src/grpc/schema.ts:69`).
pub fn split_method_path(method_path: String) -> Result<Value, String> {
    let (service, method) = schema::split_method_path(&method_path).map_err(message)?;
    Ok(json!({ "serviceName": service, "methodName": method }))
}

/// Port of `listMethods` (`packages/core/src/grpc/schema.ts:132`).
pub fn list_methods(pkg: Value) -> Result<Vec<String>, String> {
    Ok(schema::list_methods(&pkg))
}

/// Port of `isServiceDefinition` (`packages/core/src/grpc/schema.ts:148`).
pub fn is_service_definition(entry: Value) -> Result<bool, String> {
    Ok(schema::is_service_definition(&entry))
}

/// Port of `resolveMethod` (`packages/core/src/grpc/schema.ts:186`), through the adapter.
pub fn resolve_method(options: Value) -> Result<Value, String> {
    let dirs = include_dirs(&options["includeDirs"]);
    let location = optional_string(&options["schemaLocation"]);
    let resolved = schema::resolve_method(&schema::ResolveMethodOptions {
        request_file_path: &js_string(&options["requestFilePath"]),
        schema_location: location.as_deref(),
        method_descriptor: optional(&options["methodDescriptor"]),
        method_path: &js_string(&options["methodPath"]),
        include_dirs_for: &|_| dirs.clone(),
        prefer_descriptor: options["preferDescriptor"] == Value::Bool(true),
    })
    .map_err(message)?;
    Ok(method_json(&resolved, &options))
}

/// The `RequestEntry` the adapter builds: a file path and the ancestors' `auth` blocks.
pub fn entry_of(value: &Value) -> RequestEntry {
    let groups = value["ancestors"].as_array().cloned().unwrap_or_default();
    let ancestors = groups.iter().map(|group| {
        let kind = match group["kind"].as_str() {
            Some("collection") => GroupKind::Collection,
            _ => GroupKind::Folder,
        };
        Arc::new(GroupDefinition {
            path: String::new(),
            name: js_string(&group["name"]),
            kind,
            order: None,
            scripts: Vec::new(),
            auth: group.get("auth").and_then(json_to_yaml),
            variables: Default::default(),
            file_path: None,
        })
    });
    RequestEntry {
        file_path: js_string(&value["filePath"]),
        file: String::new(),
        name: String::new(),
        kind: String::new(),
        order: None,
        collection: String::new(),
        folders: Vec::new(),
        path: String::new(),
        ancestors: ancestors.collect(),
        label: None,
    }
}

/// Port of `resolveGrpcCall` (`packages/core/src/grpc/call.ts:59`), through the adapter.
pub fn resolve_grpc_call(options: Value) -> Result<Value, String> {
    let entry = entry_of(&options["entry"]);
    let request = json_to_yaml(&options["request"]).unwrap_or(core_yaml_rs::Value::Null);
    let store = store_from_js(&options["store"])?;
    let dirs = include_dirs(&options["includeDirs"]);
    let url_override = optional_string(&options["urlOverride"]);
    let resolved = call::resolve_grpc_call(call::ResolveGrpcCallOptions {
        entry: &entry,
        request: &request,
        store: &store,
        workspace_root: &js_string(&options["workspaceRoot"]),
        url_override: url_override.as_deref(),
        tls_override: optional(&options["tlsOverride"]).map(|v| v == &Value::Bool(true)),
        include_dirs_for: &|_| dirs.clone(),
        prefer_descriptor: options["preferDescriptor"] == Value::Bool(true),
        dynamic: &mut NoGenerators,
    })
    .map_err(message)?;
    let auth = resolved.auth.as_ref().map_or_else(js::undefined, |a| {
        json!({
            "auth": core_http_rs::port::headers::yaml_to_json(&a.auth),
            "origin": { "level": a.origin.level.name(), "label": a.origin.label },
        })
    });
    let metadata = resolved
        .metadata
        .iter()
        .map(|e| json!({ "key": e.key, "value": e.value }));
    Ok(json!({
        "target": target_json(&resolved.target),
        "methodPath": resolved.method_path,
        "metadata": metadata.collect::<Vec<_>>(),
        "message": resolved.message,
        "auth": auth,
        "warnings": resolved.warnings,
        "method": method_json(&resolved.method, &options),
    }))
}

fn target_json(target: &target::GrpcTarget) -> Value {
    json!({ "authority": target.authority, "tls": target.tls, "source": target.source })
}

/// Port of `parseAuthority` (`packages/core/src/grpc/target.ts:39`).
pub fn parse_authority(raw: String) -> Result<Value, String> {
    let parsed = target::parse_authority(&raw);
    Ok(json!({
        "authority": parsed.authority,
        "host": parsed.host,
        "port": or_undefined(parsed.port),
        "scheme": or_undefined(parsed.scheme),
    }))
}

/// Port of `shouldUseTls` (`packages/core/src/grpc/target.ts:72`).
pub fn should_use_tls(arg0: Value) -> Result<bool, String> {
    let scheme = arg0["scheme"].as_str();
    let port = arg0["port"].as_str();
    match &arg0["host"] {
        Value::String(host) => Ok(target::should_use_tls(host, port, scheme)),
        _ if target::should_use_tls("", port, scheme) => Ok(true),
        Value::Null => {
            Err("TypeError: Cannot read properties of null (reading 'toLowerCase')".into())
        }
        other if js::is_undefined(other) || other.is_null() => {
            Err("TypeError: Cannot read properties of undefined (reading 'toLowerCase')".into())
        }
        _ => Err("TypeError: host.toLowerCase is not a function".into()),
    }
}

/// Port of `readLocalGrpcPort` (`packages/core/src/grpc/target.ts:80`).
pub fn read_local_grpc_port(workspace_root: String) -> Result<Option<f64>, String> {
    Ok(target::read_local_grpc_port(&workspace_root))
}

/// Port of `resolveTarget` (`packages/core/src/grpc/target.ts:101`).
pub fn resolve_target(options: Value) -> Result<Value, String> {
    let resolved = target::resolve_target(&target::ResolveTargetOptions {
        url: js_string(&options["url"]),
        workspace_root: js_string(&options["workspaceRoot"]),
        override_url: optional_string(&options["override"]),
        tls_override: optional(&options["tlsOverride"]).map(|v| v == &Value::Bool(true)),
        default_port: optional(&options["defaultPort"]).and_then(js::as_number),
    })
    .map_err(message)?;
    Ok(target_json(&resolved))
}
