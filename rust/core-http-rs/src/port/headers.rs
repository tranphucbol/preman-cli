//! `http/headers.ts`: key-value normalisation and the header helpers.

use core_errors_rs::PremanError;
use core_scripts_rs::send::HeaderValue;
use core_vars_rs::port::store::array_index;
use indexmap::IndexMap;
use serde_json::Value;

use crate::js;

/// `KeyValue` (`Property`): `disabled` keeps absent apart from `false`.
pub type KeyValue = core_vars_rs::port::template::Entry;

const SHAPE_DETAIL: &str = "expected a map of key: value, or a list of {key, value} entries";

/// `String.prototype.trim`: ECMAScript white space and line terminators, which differ from
/// Rust's `White_Space` in U+FEFF (trimmed) and U+0085 (kept).
pub fn js_trim(text: &str) -> &str {
    text.trim_matches(is_js_space)
}

fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n'
            | '\u{0B}'
            | '\u{0C}'
            | '\r'
            | ' '
            | '\u{A0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200A}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202F}'
            | '\u{205F}'
            | '\u{3000}'
            | '\u{FEFF}'
    )
}

/// `typeof value` for a decoded JS value.
pub fn type_of(value: &Value) -> &'static str {
    match value {
        _ if js::is_undefined(value) => "undefined",
        _ if js::as_number(value).is_some() => "number",
        Value::Null | Value::Array(_) | Value::Object(_) => "object",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
    }
}

fn is_nullish(value: &Value) -> bool {
    value.is_null() || js::is_undefined(value)
}

/// `scalarToString`.
fn scalar_to_string(value: Option<&Value>) -> Result<String, String> {
    match value {
        None => Ok(String::new()),
        Some(v) if is_nullish(v) => Ok(String::new()),
        Some(Value::String(s)) => Ok(s.clone()),
        Some(Value::Bool(b)) => Ok(b.to_string()),
        Some(v) => match js::as_number(v) {
            Some(n) => Ok(js::number_to_string(n)),
            None => Err(format!("unsupported value type {}", type_of(v))),
        },
    }
}

/// `entry.key.trim()`, with the TypeError V8 throws for each shape that is not a string.
fn entry_key(entry: &Value) -> Result<String, String> {
    let key = match entry {
        Value::Null => return Err("Cannot read properties of null (reading 'key')".into()),
        _ if js::is_undefined(entry) => {
            return Err("Cannot read properties of undefined (reading 'key')".into());
        }
        Value::Object(map) => map.get("key"),
        _ => None,
    };
    match key {
        None => Err("Cannot read properties of undefined (reading 'trim')".into()),
        Some(Value::String(s)) => Ok(js_trim(s).to_string()),
        Some(Value::Null) => Err("Cannot read properties of null (reading 'trim')".into()),
        Some(v) if js::is_undefined(v) => {
            Err("Cannot read properties of undefined (reading 'trim')".into())
        }
        Some(_) => Err("entry.key.trim is not a function".into()),
    }
}

fn read_shape(source: &Value) -> Result<Vec<KeyValue>, String> {
    match source {
        Value::Array(entries) => {
            let mut out = Vec::with_capacity(entries.len());
            for entry in entries {
                let key = entry_key(entry)?;
                let fields = entry.as_object();
                let value = scalar_to_string(fields.and_then(|f| f.get("value")))?;
                // Anything but a boolean is refused by the schema before it gets here.
                let disabled = fields
                    .and_then(|f| f.get("disabled"))
                    .filter(|d| !js::is_undefined(d))
                    .map(|d| d.as_bool() == Some(true));
                out.push(KeyValue {
                    key,
                    value,
                    disabled,
                });
            }
            Ok(out.into_iter().filter(|e| !e.key.is_empty()).collect())
        }
        Value::Object(map) if !js::is_undefined(source) && js::as_number(source).is_none() => {
            let ordered = js_order(map.iter().map(|(k, v)| (k.clone(), v)).collect());
            let mut out = Vec::with_capacity(map.len());
            for (key, value) in ordered {
                let value = scalar_to_string(Some(value))?;
                out.push(KeyValue {
                    key: js_trim(&key).to_string(),
                    value,
                    disabled: None,
                });
            }
            Ok(out.into_iter().filter(|e| !e.key.is_empty()).collect())
        }
        // A scalar here means the YAML said `headers: something`, which cannot be read
        // as either shape. Guessing would silently drop the author's intent.
        other => Err(format!(
            "expected a map or a list, got {}",
            type_of(other)
        )),
    }
}

/// `normalizeProperties`: a map-or-list collection as ordered pairs, disabled rows kept.
pub fn normalize_properties(
    source: Option<&Value>,
    label: &str,
) -> Result<Vec<KeyValue>, PremanError> {
    let Some(source) = source.filter(|s| !js::is_undefined(s)) else {
        return Ok(Vec::new());
    };
    read_shape(source).map_err(|message| {
        PremanError::new(format!("could not read {label}: {message}"))
            .with_details(vec![SHAPE_DETAIL.to_string()])
    })
}

/// `normalizeProperties` over a parsed YAML value.
pub fn normalize_yaml(
    source: Option<&core_yaml_rs::Value>,
    label: &str,
) -> Result<Vec<KeyValue>, PremanError> {
    let json = source.map(yaml_to_json);
    normalize_properties(json.as_ref(), label)
}

/// `normalizeKeyValues`: the wire view, disabled rows dropped.
pub fn normalize_key_values(
    source: Option<&Value>,
    label: &str,
) -> Result<Vec<KeyValue>, PremanError> {
    Ok(normalize_properties(source, label)?
        .into_iter()
        .filter(|e| e.disabled != Some(true))
        .collect())
}

/// A YAML value as the JS value the TypeScript would see.
pub fn yaml_to_json(value: &core_yaml_rs::Value) -> Value {
    use core_yaml_rs::Value as Y;
    match value {
        Y::Null => Value::Null,
        Y::Bool(b) => Value::Bool(*b),
        Y::Num(n) => js::number(*n),
        Y::Str(s) => Value::String(s.clone()),
        Y::Seq(items) => Value::Array(items.iter().map(yaml_to_json).collect()),
        Y::Map(map) => Value::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), yaml_to_json(v)))
                .collect(),
        ),
        Y::Other(_) => js::undefined(),
    }
}

/// A JS value as the YAML value the workspace schemas hand on; `None` for `undefined`.
pub fn json_to_yaml(value: &Value) -> Option<core_yaml_rs::Value> {
    use core_yaml_rs::Value as Y;
    if js::is_undefined(value) {
        return None;
    }
    if let Some(n) = js::as_number(value) {
        return Some(Y::Num(n));
    }
    Some(match value {
        Value::Bool(b) => Y::Bool(*b),
        Value::String(s) => Y::Str(s.clone()),
        Value::Array(items) => Y::Seq(
            items
                .iter()
                .map(|v| json_to_yaml(v).unwrap_or(Y::Null))
                .collect(),
        ),
        Value::Object(o) => Y::Map(
            o.iter()
                .filter_map(|(k, v)| Some((k.clone(), json_to_yaml(v)?)))
                .collect(),
        ),
        Value::Null | Value::Number(_) => Y::Null,
    })
}

fn enabled_match(header: &KeyValue, wanted: &str) -> bool {
    header.disabled != Some(true) && header.key.to_lowercase() == wanted
}

/// `findHeader`: case-insensitive, disabled rows skipped.
pub fn find_header<'a>(headers: &'a [KeyValue], name: &str) -> Option<&'a KeyValue> {
    let wanted = name.to_lowercase();
    headers.iter().find(|h| enabled_match(h, &wanted))
}

pub fn has_header(headers: &[KeyValue], name: &str) -> bool {
    find_header(headers, name).is_some()
}

/// `setHeaderIfAbsent`.
pub fn set_header_if_absent(headers: &mut Vec<KeyValue>, name: &str, value: &str) {
    if !has_header(headers, name) {
        headers.push(KeyValue {
            key: name.to_string(),
            value: value.to_string(),
            disabled: None,
        });
    }
}

/// `replaceHeader`: the first enabled match keeps its place, the others go; returns the
/// displaced values.
pub fn replace_header(headers: &mut Vec<KeyValue>, name: &str, value: &str) -> Vec<String> {
    let wanted = name.to_lowercase();
    let hits: Vec<usize> = (0..headers.len())
        .filter(|&i| enabled_match(&headers[i], &wanted))
        .collect();
    let Some(&first) = hits.first() else {
        return Vec::new();
    };
    let displaced = hits.iter().map(|&i| headers[i].value.clone()).collect();
    headers[first] = KeyValue {
        key: name.to_string(),
        value: value.to_string(),
        disabled: None,
    };
    for &hit in hits.iter().skip(1).rev() {
        headers.remove(hit);
    }
    displaced
}

/// `dropEmptyValues`: blank values read as unfinished.
pub fn drop_empty_values(headers: &[KeyValue]) -> Vec<KeyValue> {
    headers
        .iter()
        .filter(|h| h.disabled == Some(true) || !h.value.is_empty())
        .cloned()
        .collect()
}

/// `toOutgoingHeaders`: grouped case-insensitively under the first spelling, in JS object
/// key order (array-index keys first).
pub fn to_outgoing_headers(headers: &[KeyValue]) -> IndexMap<String, HeaderValue> {
    let mut out: IndexMap<String, HeaderValue> = IndexMap::new();
    let mut emitted_for: IndexMap<String, String> = IndexMap::new();
    for header in headers.iter().filter(|h| h.disabled != Some(true)) {
        let lower = header.key.to_lowercase();
        let Some(emitted) = emitted_for.get(&lower) else {
            emitted_for.insert(lower, header.key.clone());
            out.insert(header.key.clone(), HeaderValue::One(header.value.clone()));
            continue;
        };
        if let Some(existing) = out.get_mut(emitted) {
            let next = match std::mem::replace(existing, HeaderValue::Many(Vec::new())) {
                HeaderValue::One(first) => vec![first, header.value.clone()],
                HeaderValue::Many(mut all) => {
                    all.push(header.value.clone());
                    all
                }
            };
            *existing = HeaderValue::Many(next);
        }
    }
    js_order(out)
}

/// Reorders a map the way a JS object enumerates its keys.
pub fn js_order<V>(mut map: IndexMap<String, V>) -> IndexMap<String, V> {
    map.sort_by_cached_key(|key, _| array_index(key).map_or((1, 0), |index| (0, index)));
    map
}
