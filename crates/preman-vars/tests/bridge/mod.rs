//! The Rust port of `packages/core/src/vars/`.
//!
//! Rust callers use the submodules: [`store`], [`interpolate`] and [`template`] (`core::vars` in
//! the glossary). This file is only the JS-facing surface the bindings call: it takes values as
//! JSON, and reproduces what the original does with arguments outside its types, down to the
//! engine's `TypeError` text. `Template`, `resolveList` and `resolveListAgain` take functions or
//! a class with an accessor, so the bridge keeps them in TypeScript; their Rust is in [`template`].
//!
//! Dynamic values come from an injected [`interpolate::DynamicSource`]; the bindings have none
//! ([`interpolate::NoGenerators`]), so they only resolve `{{$name}}` from the samples passed in.

#![forbid(unsafe_code)]

pub mod interpolate;
pub mod store;
pub mod template;

use serde_json::{Map, Value};

use crate::js;
use interpolate::{InterpolateResult, NoGenerators};
use store::Scope;

/// Port of `interpolate` (`packages/core/src/vars/interpolate.ts:48`).
pub fn interpolate(text: String, store: Value, samples: Value) -> Result<Value, String> {
    let result = interpolate_js(&text, &store, samples)?;
    Ok(
        serde_json::json!({ "text": result.text, "missing": result.missing, "unsupported": result.unsupported }),
    )
}

/// Port of `interpolateStrict` (`packages/core/src/vars/interpolate.ts:92`).
pub fn interpolate_strict(
    text: String,
    store: Value,
    label: String,
    samples: Value,
) -> Result<String, String> {
    Ok(interpolate::strict(
        interpolate_js(&text, &store, samples)?,
        &label,
    )?)
}

fn interpolate_js(text: &str, store: &Value, samples: Value) -> Result<InterpolateResult, String> {
    let mut samples = samples_from_js(samples)?;
    let store = store_from_js(store)?;
    let lookup = |name: &str| match &store {
        Ok(store) => Ok(store.get(name)),
        Err(failure) => Err(failure.clone()),
    };
    interpolate::interpolate_with(text, &lookup, &mut samples, &mut NoGenerators)
}

/// The `samples` argument, `[]` when omitted. A sample that is not a string is what the replacer
/// returns, so the text gets its `String()`.
fn samples_from_js(samples: Value) -> Result<Vec<String>, String> {
    match samples {
        value if js::is_undefined(&value) => Ok(Vec::new()),
        Value::Array(items)
            if items
                .iter()
                .all(|item| !item.is_null() && !js::is_undefined(item)) =>
        {
            items.iter().map(property_key).collect()
        }
        _ => Err(unsupported("samples that are not an array of values")),
    }
}

/// A `store` argument: a `VariableStore`'s own fields as they serialize
/// (`{"scopes": {<scope>: {"$map": [[key, value]]}}, "dirty": {<scope>: {"$set": [...]}}}`),
/// or the error the original meets when it calls `store.get` on anything else.
fn store_from_js(value: &Value) -> Result<Result<store::VariableStore, String>, String> {
    let fields = value
        .as_object()
        .filter(|object| object.contains_key("scopes") && object.contains_key("dirty"));
    let Some(fields) = fields else {
        let receiver = if value.is_null() {
            Some("null")
        } else {
            js::is_undefined(value).then_some("undefined")
        };
        return Ok(Err(match receiver {
            Some(receiver) => format!("Cannot read properties of {receiver} (reading 'get')"),
            None => "store.get is not a function".to_owned(), // recorded-literal: V8's TypeError text
        }));
    };
    let mut store = store::VariableStore::new();
    for scope in Scope::ALL {
        let entries = fields["scopes"]
            .get(scope.name())
            .and_then(|map| map.get("$map"))
            .and_then(Value::as_array);
        let entries = entries
            .ok_or_else(|| unsupported(&format!("a store without the {} scope", scope.name())))?;
        let pairs = entries
            .iter()
            .map(|pair| match pair.as_array().map(Vec::as_slice) {
                Some([Value::String(key), Value::String(value)]) => {
                    Ok((key.clone(), value.clone()))
                }
                _ => Err(unsupported("a store holding a value that is not a string")),
            });
        store = store.with_scope(scope, pairs.collect::<Result<Vec<_>, _>>()?);
    }
    Ok(Ok(store))
}

/// An argument the original accepts but this bridge does not carry; never one the TypeScript
/// types allow.
fn unsupported(what: &str) -> String {
    format!("core-vars-rs: the bridge does not take {what}")
}

/// Port of class `VariableStore` (`packages/core/src/vars/store.ts:15`) as JS sees it: the
/// bindings' instance state, around [`store::VariableStore`].
pub struct VariableStore {
    inner: store::VariableStore,
}

/// What `this.scopes[scope]` finds for a scope argument.
enum Slot {
    Scope(Scope),
    /// A member every object inherits: a function, or for `__proto__` an object.
    Inherited {
        function: bool,
    },
    Missing,
}

/// The members of `Object.prototype`.
const INHERITED: &[&str] = &[
    "constructor",          // recorded-literal: a member of V8's Object.prototype
    "__defineGetter__",     // recorded-literal: a member of V8's Object.prototype
    "__defineSetter__",     // recorded-literal: a member of V8's Object.prototype
    "hasOwnProperty",       // recorded-literal: a member of V8's Object.prototype
    "__lookupGetter__",     // recorded-literal: a member of V8's Object.prototype
    "__lookupSetter__",     // recorded-literal: a member of V8's Object.prototype
    "isPrototypeOf",        // recorded-literal: a member of V8's Object.prototype
    "propertyIsEnumerable", // recorded-literal: a member of V8's Object.prototype
    "toString",             // recorded-literal: a member of V8's Object.prototype
    "valueOf",              // recorded-literal: a member of V8's Object.prototype
    "toLocaleString",       // recorded-literal: a member of V8's Object.prototype
    "__proto__",            // recorded-literal: a member of V8's Object.prototype
];
const PROTO: &str = "__proto__"; // recorded-literal: a member of V8's Object.prototype

fn slot(scope: &Value) -> Result<Slot, String> {
    let key = property_key(scope)?;
    Ok(match Scope::parse(&key) {
        Some(scope) => Slot::Scope(scope),
        None if INHERITED.contains(&key.as_str()) => Slot::Inherited {
            function: key != PROTO,
        },
        None => Slot::Missing,
    })
}

/// `this.scopes[scope].<method>(...)` on a scope the store does not have.
fn no_method(slot: &Slot, method: &str) -> String {
    match slot {
        Slot::Missing => format!("Cannot read properties of undefined (reading '{method}')"),
        _ => format!("this.scopes[scope].{method} is not a function"),
    }
}

fn scope_for(scope: &Value, method: &str) -> Result<Scope, String> {
    match slot(scope)? {
        Slot::Scope(scope) => Ok(scope),
        other => Err(no_method(&other, method)),
    }
}

impl VariableStore {
    /// Port of `VariableStore` constructor (`packages/core/src/vars/store.ts:15`).
    pub fn new(initial: Value) -> Result<Self, String> {
        let mut inner = store::VariableStore::new();
        if initial.is_null() {
            return Err("Cannot read properties of null (reading 'globals')".to_owned()); // recorded-literal: V8's TypeError text
        }
        if let Some(object) = initial.as_object().filter(|object| !is_marker(object)) {
            for scope in Scope::ALL {
                inner = inner.with_scope(scope, entries(object.get(scope.name()))?);
            }
        }
        Ok(Self { inner })
    }

    /// Port of `VariableStore.get` (`packages/core/src/vars/store.ts:37`).
    pub fn get(&mut self, key: String) -> Result<Option<String>, String> {
        Ok(self.inner.get(&key).map(str::to_owned))
    }

    /// Port of `VariableStore.has` (`packages/core/src/vars/store.ts:45`).
    pub fn has(&mut self, key: String) -> Result<bool, String> {
        Ok(self.inner.has(&key))
    }

    /// Port of `VariableStore.getIn` (`packages/core/src/vars/store.ts:49`).
    pub fn get_in(&mut self, scope: Value, key: String) -> Result<Option<String>, String> {
        Ok(self
            .inner
            .get_in(scope_for(&scope, "get")?, &key)
            .map(str::to_owned))
    }

    /// Port of `VariableStore.set` (`packages/core/src/vars/store.ts:53`).
    pub fn set(&mut self, scope: Value, key: String, value: Value) -> Result<(), String> {
        let normalised = normalise(&value)?;
        self.inner.set(scope_for(&scope, "get")?, &key, normalised);
        Ok(())
    }

    /// Port of `VariableStore.unset` (`packages/core/src/vars/store.ts:69`).
    pub fn unset(&mut self, scope: Value, key: String) -> Result<(), String> {
        self.inner.unset(scope_for(&scope, "has")?, &key);
        Ok(())
    }

    /// Port of `VariableStore.snapshot` (`packages/core/src/vars/store.ts:76`).
    pub fn snapshot(&mut self, scope: Value) -> Result<Value, String> {
        match slot(&scope)? {
            Slot::Scope(scope) => Ok(object(self.inner.snapshot(scope))),
            Slot::Missing => Err("undefined is not iterable".to_owned()), // recorded-literal: V8's TypeError text
            Slot::Inherited { function } => {
                let kind = if function { "function" } else { "object" }; // recorded-literal: V8's typeof names
                Err(format!(
                    "{kind} is not iterable (cannot read property Symbol(Symbol.iterator))" // recorded-literal: V8's TypeError text
                ))
            }
        }
    }

    /// Port of `VariableStore.changes` (`packages/core/src/vars/store.ts:81`).
    pub fn changes(&mut self, scope: Value) -> Result<Value, String> {
        match slot(&scope)? {
            Slot::Scope(scope) => Ok(object(self.inner.changes(scope))),
            _ => Err("this.dirty[scope] is not iterable".to_owned()), // recorded-literal: V8's TypeError text
        }
    }

    /// Port of `VariableStore.hasChanges` (`packages/core/src/vars/store.ts:87`).
    pub fn has_changes(&mut self, scope: Value) -> Result<bool, String> {
        match slot(&scope)? {
            Slot::Scope(scope) => Ok(self.inner.has_changes(scope)),
            // `this.dirty[scope].size` on a function is `undefined`, and `undefined > 0` is false.
            Slot::Inherited { .. } => Ok(false),
            Slot::Missing => Err("Cannot read properties of undefined (reading 'size')".to_owned()), // recorded-literal: V8's TypeError text
        }
    }
}

fn object(entries: indexmap::IndexMap<String, String>) -> Value {
    Value::Object(
        entries
            .into_iter()
            .map(|(key, value)| (key, Value::String(value)))
            .collect(),
    )
}

/// `Object.entries(initial[scope] ?? {})`.
fn entries(record: Option<&Value>) -> Result<Vec<(String, String)>, String> {
    let as_string = |value: &Value| {
        value
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| unsupported("a non-string value"))
    };
    Ok(match record {
        None | Some(Value::Null | Value::Bool(_) | Value::Number(_)) => Vec::new(),
        Some(Value::Object(object)) if js::is_undefined(&Value::Object(object.clone())) => {
            Vec::new()
        }
        Some(Value::Object(object)) if is_marker(object) => {
            return Err(unsupported("a scope that is not a plain object"));
        }
        Some(Value::Object(object)) => {
            let pairs = object
                .iter()
                .map(|(key, value)| Ok((key.clone(), as_string(value)?)));
            store::js_object(pairs.collect::<Result<Vec<_>, String>>()?)
                .into_iter()
                .collect()
        }
        Some(Value::Array(items)) => items
            .iter()
            .enumerate()
            .map(|(index, item)| Ok((index.to_string(), as_string(item)?)))
            .collect::<Result<_, String>>()?,
        Some(Value::String(text)) if text.chars().all(|c| c.len_utf16() == 1) => text
            .chars()
            .enumerate()
            .map(|(index, c)| (index.to_string(), c.to_string()))
            .collect(),
        Some(Value::String(_)) => return Err(unsupported("a scope string outside the BMP")),
    })
}

/// One of the one-key objects `index.cjs` and the recordings use for values JSON lacks.
fn is_marker(object: &Map<String, Value>) -> bool {
    object.len() == 1 && object.keys().all(|key| key.starts_with('$'))
}

/// `set`'s normalisation: `null` is empty, a primitive is `String(value)`, anything else is
/// `JSON.stringify(value) ?? ""`.
fn normalise(value: &Value) -> Result<String, String> {
    Ok(match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(_) => js::number_to_string(js::as_number(value).unwrap_or(f64::NAN)),
        Value::Object(object) if is_marker(object) => match object.iter().next() {
            Some((marker, _)) if marker == "$undefined" => String::new(),
            Some((marker, _)) if marker == "$num" => {
                js::number_to_string(js::as_number(value).unwrap_or(f64::NAN))
            }
            Some((marker, Value::String(digits))) if marker == "$bigint" => digits.clone(),
            _ => stringify(value)?,
        },
        _ => stringify(value)?,
    })
}

/// `JSON.stringify` of a structured value received from JS.
fn stringify(value: &Value) -> Result<String, String> {
    let quote = |text: &str| Value::from(text).to_string();
    Ok(match value {
        Value::Number(_) => js::number_to_string(js::as_number(value).unwrap_or(f64::NAN)),
        Value::Array(items) => {
            let items = items.iter().map(|item| {
                if js::is_undefined(item) {
                    Ok("null".to_owned())
                } else {
                    stringify(item)
                }
            });
            format!("[{}]", items.collect::<Result<Vec<_>, _>>()?.join(","))
        }
        Value::Object(object) if is_marker(object) => match object.iter().next() {
            Some((marker, _)) if marker == "$num" => "null".to_owned(),
            Some((marker, _)) if marker == "$map" || marker == "$set" => "{}".to_owned(),
            Some((marker, _)) if marker == "$bigint" => {
                return Err("Do not know how to serialize a BigInt".to_owned()); // recorded-literal: V8's TypeError text
            }
            Some((marker, Value::String(iso))) if marker == "$date" && iso != "Invalid" => {
                quote(iso)
            }
            Some((marker, _)) if marker == "$date" => "null".to_owned(),
            _ => return Err(unsupported("this value")),
        },
        Value::Object(object) => {
            let members = object
                .iter()
                .filter(|(_, member)| !js::is_undefined(member));
            let pairs = members.map(|(key, member)| {
                Ok((
                    key.clone(),
                    format!("{}:{}", quote(key), stringify(member)?),
                ))
            });
            let pairs = store::js_object(pairs.collect::<Result<Vec<_>, String>>()?);
            format!("{{{}}}", pairs.into_values().collect::<Vec<_>>().join(","))
        }
        scalar => scalar.to_string(),
    })
}

/// `ToPropertyKey` of a scope argument: what `this.scopes[scope]` looks up.
fn property_key(value: &Value) -> Result<String, String> {
    Ok(match value {
        Value::String(text) => text.clone(),
        Value::Null => "null".to_owned(),
        Value::Bool(_) | Value::Number(_) => normalise(value)?,
        Value::Array(items) => {
            let parts = items.iter().map(|item| {
                if item.is_null() || js::is_undefined(item) {
                    Ok(String::new())
                } else {
                    property_key(item)
                }
            });
            parts.collect::<Result<Vec<_>, String>>()?.join(",")
        }
        Value::Object(object) if is_marker(object) => {
            match object.keys().next().map(String::as_str) {
                Some("$undefined") => "undefined".to_owned(), // recorded-literal: V8's String(undefined)
                Some("$num" | "$bigint") => normalise(value)?,
                Some("$map") => "[object Map]".to_owned(), // recorded-literal: V8's Object.prototype.toString
                Some("$set") => "[object Set]".to_owned(), // recorded-literal: V8's Object.prototype.toString
                _ => return Err(unsupported("this scope")),
            }
        }
        Value::Object(_) => "[object Object]".to_owned(), // recorded-literal: V8's Object.prototype.toString
    })
}

#[cfg(test)]
mod tests;
