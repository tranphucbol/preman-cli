//! The Rust port of `packages/core/src/auth/`.
//!
//! Rust callers use [`credentials`] (`core::auth` in the glossary). This file is only the
//! JS-facing surface the bindings call: it takes values as JSON, and fails where the original
//! would on arguments outside its types, with the engine's `TypeError` text.
//!
//! Dynamic values come from an injected `DynamicSource`; the bindings have none
//! ([`NoGenerators`]), so a credential holding `{{$guid}}` fails here where the original draws one.

#![forbid(unsafe_code)]

pub mod credentials;

use core_errors_rs::PremanError;
use core_vars_rs::port::interpolate::NoGenerators;
use core_vars_rs::port::store::{Scope, VariableStore};
use core_yaml_rs::value::{Map, Value as Yaml};
use serde_json::{Value, json};

use crate::js;
use credentials::{RenderedAuth, RenderedAuthResult};

/// Port of `renderAuth` (`packages/core/src/auth/credentials.ts:57`).
pub fn render_auth(auth: Value, store: Value) -> Result<Value, String> {
    render(&auth, &store)
        .map(|result| result_json(&result))
        .map_err(message)
}

fn render(auth: &Value, store: &Value) -> Result<RenderedAuthResult, PremanError> {
    let auth = yaml_of(auth);
    match store_from_js(store) {
        Ok(store) => credentials::render_auth(auth.as_ref(), &store, &mut NoGenerators),
        // Anything else fails once a credential reads a variable, which against an empty store
        // is exactly when one comes back undefined.
        Err(failure) => {
            credentials::render_auth(auth.as_ref(), &VariableStore::new(), &mut NoGenerators)
                .map_err(|error| match error.details.first() {
                    Some(first) if first.starts_with(UNDEFINED_VARIABLES) => {
                        PremanError::new(failure)
                    }
                    _ => error,
                })
        }
    }
}

/// How `interpolateStrict` opens the detail that names variables the store does not hold.
const UNDEFINED_VARIABLES: &str = "undefined variables:";

fn result_json(result: &RenderedAuthResult) -> Value {
    let rendered = match &result.rendered {
        RenderedAuth::None => json!({ "kind": "none" }),
        RenderedAuth::Header { name, value } => {
            json!({ "kind": "header", "name": name, "value": value })
        }
        RenderedAuth::Query { key, value } => {
            json!({ "kind": "query", "key": key, "value": value })
        }
    };
    json!({ "rendered": rendered, "warnings": result.warnings })
}

fn message(error: PremanError) -> String {
    error.message
}

/// A JSON argument as the YAML value the workspace hands over; `None` for `undefined`.
fn yaml_of(value: &Value) -> Option<Yaml> {
    if js::is_undefined(value) {
        return None;
    }
    if let Some(n) = js::as_number(value) {
        return Some(Yaml::Num(n));
    }
    Some(match value {
        Value::Null => Yaml::Null,
        Value::Bool(b) => Yaml::Bool(*b),
        Value::Number(_) => Yaml::Null,
        Value::String(s) => Yaml::Str(s.clone()),
        Value::Array(items) => Yaml::Seq(
            items
                .iter()
                .map(|v| yaml_of(v).unwrap_or(Yaml::Null))
                .collect(),
        ),
        Value::Object(o) => Yaml::Map(
            o.iter()
                .filter_map(|(k, v)| Some((k.clone(), yaml_of(v)?)))
                .collect::<Map>(),
        ),
    })
}

/// A `store` argument: a `VariableStore`'s own fields as they serialize
/// (`{"scopes": {<scope>: {"$map": [[key, value]]}}, "dirty": {<scope>: {"$set": [...]}}}`), or
/// the error the original meets when it calls `store.get` on anything else. The same reading as
/// `core-vars-rs`'s bridge, whose helper is private to it.
fn store_from_js(value: &Value) -> Result<VariableStore, String> {
    let fields = value
        .as_object()
        .filter(|object| object.contains_key("scopes") && object.contains_key("dirty"));
    let Some(fields) = fields else {
        let receiver = if value.is_null() {
            Some("null")
        } else {
            js::is_undefined(value).then_some("undefined")
        };
        return Err(match receiver {
            Some(receiver) => {
                format!("TypeError: Cannot read properties of {receiver} (reading 'get')")
            }
            None => "TypeError: store.get is not a function".to_owned(), // recorded-literal: V8's TypeError text
        });
    };
    let mut store = VariableStore::new();
    for scope in Scope::ALL {
        let entries = fields["scopes"][scope.name()]["$map"].as_array();
        // A store holds only strings; a pair that is not two is no store's.
        let pairs = entries
            .into_iter()
            .flatten()
            .filter_map(|pair| Some((pair[0].as_str()?.to_owned(), pair[1].as_str()?.to_owned())));
        store = store.with_scope(scope, pairs.collect::<Vec<_>>());
    }
    Ok(store)
}
