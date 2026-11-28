//! The JS operations protobufjs applies to a value `JSON.parse` produced.
//!
//! Values are `serde_json::Value`s in the bindings' convention: a number JSON cannot express
//! (`NaN`, `Infinity`, `-0`) is `{"$num": "..."}`, and an object's keys are in JS order.

use serde_json::{Map, Value};

pub use core_yaml_rs::value::number_to_string;

const TWO_32: f64 = 4_294_967_296.0;
const MAX_SAFE: f64 = 9_007_199_254_740_992.0;
const NUM_MARKER: &str = "$num";
const ARRAY_INDEX_LIMIT: u64 = 4_294_967_295;

/// A JS number as a value: integers as integers, the rest as `{"$num"}` or a float.
pub fn js_number(n: f64) -> Value {
    if n.is_nan() {
        marker("NaN")
    } else if n.is_infinite() {
        marker(if n > 0.0 { "Infinity" } else { "-Infinity" })
    } else if n == 0.0 && n.is_sign_negative() {
        marker("-0")
    } else if n.fract() == 0.0 && n.abs() < MAX_SAFE {
        // INFALLIBLE: an integral float below 2^53 converts exactly.
        Value::from(n as i64)
    } else {
        Value::from(n)
    }
}

fn marker(text: &str) -> Value {
    let mut map = Map::new();
    map.insert(NUM_MARKER.to_string(), Value::String(text.to_string()));
    Value::Object(map)
}

/// The number a value holds, when it is a JS number.
pub fn as_number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(n) => n.as_f64(),
        Value::Object(o) if o.len() == 1 => match o.get(NUM_MARKER)?.as_str()? {
            "NaN" => Some(f64::NAN),
            "Infinity" => Some(f64::INFINITY),
            "-Infinity" => Some(f64::NEG_INFINITY),
            "-0" => Some(-0.0),
            _ => None,
        },
        _ => None,
    }
}

/// `typeof v === "object" && v !== null` (`util.isObject`): arrays count.
pub fn is_object(value: &Value) -> bool {
    matches!(value, Value::Object(_) | Value::Array(_)) && as_number(value).is_none()
}

/// JS truthiness.
pub fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::String(s) => !s.is_empty(),
        _ => match as_number(value) {
            Some(n) => n != 0.0 && !n.is_nan(),
            None => true,
        },
    }
}

/// `String(v)`.
pub fn to_js_string(value: &Value) -> String {
    if let Some(n) = as_number(value) {
        return number_to_string(n);
    }
    match value {
        Value::Null => "null".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::String(s) => s.clone(),
        Value::Array(items) => items
            .iter()
            .map(|item| match item {
                Value::Null => String::new(),
                other => to_js_string(other),
            })
            .collect::<Vec<_>>()
            .join(","),
        _ => "[object Object]".to_string(),
    }
}

/// `Number(v)`.
pub fn to_number(value: &Value) -> f64 {
    if let Some(n) = as_number(value) {
        return n;
    }
    match value {
        Value::Null => 0.0,
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::String(s) => string_to_number(s),
        Value::Array(_) => string_to_number(&to_js_string(value)),
        _ => f64::NAN,
    }
}

/// The characters `String.prototype.trim` removes.
pub fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n'
            | '\u{b}'
            | '\u{c}'
            | '\r'
            | ' '
            | '\u{a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}'
            | '\u{feff}'
    )
}

/// `String.prototype.trim`.
pub fn js_trim(text: &str) -> &str {
    text.trim_matches(is_js_space)
}

/// `StringToNumber`: what `Number("...")` gives.
pub fn string_to_number(text: &str) -> f64 {
    let s = js_trim(text);
    if s.is_empty() {
        return 0.0;
    }
    match s {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    let bytes = s.as_bytes();
    if bytes.len() > 2 && bytes[0] == b'0' {
        let radix = match bytes[1] {
            b'x' | b'X' => 16,
            b'o' | b'O' => 8,
            b'b' | b'B' => 2,
            _ => 0,
        };
        if radix != 0 {
            let mut value = 0.0;
            for c in s[2..].chars() {
                match c.to_digit(radix) {
                    Some(d) => value = value * f64::from(radix) + f64::from(d),
                    None => return f64::NAN,
                }
            }
            return value;
        }
    }
    if decimal_literal(bytes) {
        s.parse::<f64>().unwrap_or(f64::NAN)
    } else {
        f64::NAN
    }
}

/// `StrDecimalLiteral` without `Infinity`: `[+-]? (d+ (. d*)? | . d+) ([eE] [+-]? d+)?`.
fn decimal_literal(bytes: &[u8]) -> bool {
    let mut i = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let digits = |i: &mut usize| {
        let start = *i;
        while bytes.get(*i).is_some_and(u8::is_ascii_digit) {
            *i += 1;
        }
        *i - start
    };
    let whole = digits(&mut i);
    let mut fraction = 0;
    if bytes.get(i) == Some(&b'.') {
        i += 1;
        fraction = digits(&mut i);
    }
    if whole == 0 && fraction == 0 {
        return false;
    }
    if matches!(bytes.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(bytes.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        if digits(&mut i) == 0 {
            return false;
        }
    }
    i == bytes.len()
}

/// `ToUint32`.
pub fn to_uint32(n: f64) -> u32 {
    if !n.is_finite() {
        return 0;
    }
    // INFALLIBLE: the Euclidean remainder is in [0, 2^32).
    n.trunc().rem_euclid(TWO_32) as u32
}

/// `ToInt32`.
pub fn to_int32(n: f64) -> i32 {
    to_uint32(n).cast_signed()
}

/// Whether V8 orders `key` as an array index: before every other key, ascending.
pub fn is_array_index(key: &str) -> bool {
    let canonical = key == "0" || (!key.starts_with('0') && !key.is_empty());
    canonical
        && key.bytes().all(|b| b.is_ascii_digit())
        && key.parse::<u64>().is_ok_and(|n| n < ARRAY_INDEX_LIMIT)
}

/// An object's keys in the order V8 enumerates them.
pub fn js_order(map: Map<String, Value>) -> Map<String, Value> {
    if !map.keys().any(|k| is_array_index(k)) {
        return map;
    }
    let (mut indexes, rest): (Vec<_>, Vec<_>) = map.into_iter().partition(|(k, _)| is_array_index(k));
    indexes.sort_by_key(|(k, _)| k.parse::<u64>().unwrap_or(0));
    indexes.into_iter().chain(rest).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn string_to_number_follows_js() {
        assert_eq!(string_to_number(" 12 "), 12.0);
        assert_eq!(string_to_number(""), 0.0);
        assert_eq!(string_to_number("0x1f"), 31.0);
        assert_eq!(string_to_number("1."), 1.0);
        assert_eq!(string_to_number(".5"), 0.5);
        assert!(string_to_number("-0x1").is_nan());
        assert!(string_to_number("inf").is_nan());
        assert!(string_to_number("1e").is_nan());
        assert!(string_to_number(".").is_nan());
    }

    #[test]
    fn int32_wraps() {
        assert_eq!(to_int32(4_294_967_295.0), -1);
        assert_eq!(to_int32(-1.5), -1);
        assert_eq!(to_uint32(-1.0), 4_294_967_295);
    }

    #[test]
    fn array_index_keys_sort_first() {
        assert!(is_array_index("0"));
        assert!(!is_array_index("01"));
        assert!(!is_array_index("4294967295"));
        assert!(is_array_index("4294967294"));
    }
}
