//! The Rust port of `packages/core/src/postman/`.
//!
//! Rust callers use the modules below (`core::postman` in the glossary): [`fetch`] reads a cloud
//! workspace through [`proxy`] with the token [`session`] harvests, [`convert`] plans the files
//! and [`write`] puts them on disk. This file is only the JS-facing surface the bindings call:
//! values cross as JSON, `undefined` as `{"$undefined": true}` and a `Set` as `{"$set": [...]}`.

#![forbid(unsafe_code)]

pub mod convert;
pub mod fetch;
pub mod model;
pub mod progress;
pub mod proxy;
pub mod session;
pub mod web;
pub mod write;
pub mod ws;

use core_errors_rs::PremanError;
use core_yaml_rs::value::Value as Js;
use serde_json::{Map, Value, json};

use crate::js;
use model::{PostmanSourceCollection, PostmanSourceItem, PostmanWorkspaceSource};

/// A JSON value from JS as the engine's value; `undefined` entries are left out of objects.
fn from_js(value: &Value) -> Js {
    if let Some(n) = js::as_number(value) {
        return Js::Num(n);
    }
    match value {
        Value::Array(items) => Js::Seq(items.iter().map(from_js).collect()),
        Value::Object(map) => Js::Map(
            map.iter()
                .filter(|(_, v)| !js::is_undefined(v))
                .map(|(k, v)| (k.clone(), from_js(v)))
                .collect(),
        ),
        other => Js::from_json(other),
    }
}

fn to_js(value: &Js) -> Value {
    value.to_json(&js::number)
}

fn message(error: PremanError) -> String {
    error.message
}

fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().to_owned()
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn defined(value: Option<&Value>) -> Option<Js> {
    value.filter(|v| !js::is_undefined(v)).map(from_js)
}

fn source_item(value: &Value) -> PostmanSourceItem {
    PostmanSourceItem {
        kind: text(value, "kind"),
        name: text(value, "name"),
        detail: defined(value.get("detail")),
        children: list(&value["children"]).iter().map(source_item).collect(),
    }
}

/// Port of `shape` (`packages/core/src/postman/convert.ts:181`).
pub fn shape(
    raw: Value,
    order: Vec<String>,
    extra_dropped: Option<Value>,
) -> Result<Value, String> {
    let entries: Vec<(String, Option<Js>)> = match &raw {
        Value::Object(map) => map
            .iter()
            .map(|(k, v)| (k.clone(), (!js::is_undefined(v)).then(|| from_js(v))))
            .collect(),
        Value::Array(items) => items
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), (!js::is_undefined(v)).then(|| from_js(v))))
            .collect(),
        _ => Vec::new(),
    };
    let dropped: Vec<String> = match extra_dropped.as_ref() {
        Some(Value::Object(set)) => list(set.get("$set").unwrap_or(&Value::Null))
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect(),
        _ => Vec::new(),
    };
    let order: Vec<&str> = order.iter().map(String::as_str).collect();
    let dropped: Vec<&str> = dropped.iter().map(String::as_str).collect();
    Ok(to_js(&Js::Map(convert::shape(&entries, &order, &dropped))))
}

/// A `PostmanWorkspaceSource` as the bridge receives it.
pub fn source_from_js(source: &Value) -> PostmanWorkspaceSource {
    let collections = list(&source["collections"])
        .iter()
        .map(|c| PostmanSourceCollection {
            id: text(c, "id"),
            detail: from_js(&c["detail"]),
            items: list(&c["items"]).iter().map(source_item).collect(),
        })
        .collect();
    PostmanWorkspaceSource {
        workspace_id: text(source, "workspaceId"),
        name: text(source, "name"),
        collections,
        environments: list(&source["environments"]).iter().map(from_js).collect(),
    }
}

/// Port of `planWorkspace` (`packages/core/src/postman/convert.ts:324`).
pub fn plan_workspace(source: Value) -> Result<Value, String> {
    let source = source_from_js(&source);
    let plan = convert::plan_workspace(&source).map_err(message)?;
    let files: Vec<Value> = plan
        .files
        .iter()
        .map(|f| json!({ "relativePath": f.relative_path, "contents": f.contents }))
        .collect();
    let skipped: Vec<Value> = plan
        .skipped
        .iter()
        .map(|s| json!({ "path": s.path, "kind": s.kind }))
        .collect();
    let counts: Map<String, Value> = plan
        .counts
        .iter()
        .map(|(kind, n)| (kind.clone(), json!(n)))
        .collect();
    Ok(json!({ "files": files, "skipped": skipped, "counts": counts }))
}

/// Port of `unwrapEnvelope` (`packages/core/src/postman/model.ts:127`). Works on the JSON so an
/// `undefined` member crosses back as `undefined`.
pub fn unwrap_envelope(payload: Value, key: String) -> Result<Value, String> {
    if js::is_undefined(&payload) || js::as_number(&payload).is_some() {
        return Ok(payload);
    }
    // A member holding `undefined` is still `in` the record, so this reads the JSON rather than
    // `from_js`, which drops such members.
    match payload {
        Value::Object(mut map) if map.contains_key(&key) => {
            Ok(map.swap_remove(&key).unwrap_or_default())
        }
        other => Ok(other),
    }
}

/// Port of `harvestToken` (`packages/core/src/postman/session.ts:273`).
pub async fn harvest_token(postman_app_data: String) -> Result<Value, String> {
    let session = session::harvest_token(&postman_app_data)
        .await
        .map_err(message)?;
    let team = session.team_id.map_or_else(js::undefined, Value::String);
    Ok(json!({ "accessToken": session.access_token, "teamId": team }))
}
