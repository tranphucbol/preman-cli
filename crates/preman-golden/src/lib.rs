//! Replays recorded TypeScript results against the Rust port (ADR-066).
//!
//! Each ported crate kept the corpus `rust-anything record` wrote while the TypeScript was the
//! original: `cases.jsonl` (one call per line, `{"fn", "args", "ok"}` or `{"fn", "args", "error"}`,
//! or a class scenario `{"class", "ctor", "calls", "results"}`) and sometimes `known-diffs.jsonl`
//! (`{"fn", "args", "actual", "reason"}`: a difference the user accepted). This crate reads them
//! and compares the Rust results the way `rust-anything diff` and `gate` did:
//!
//! - a case that threw passes when the Rust call returns an error, whatever its text (error text
//!   is proven separately, by each crate's `tests/errors.jsonl` replay);
//! - a returned value passes when it equals the recorded one as JavaScript sees both: object keys
//!   in insertion order except that array-index keys come first, ascending; numbers by value;
//! - a Rust panic never passes;
//! - a known difference passes only with exactly its recorded `actual`, and fails once the port
//!   agrees with the original again (the line must then go).
//!
//! Values use the recorder's markers for what JSON cannot hold: `{"$undefined": true}`,
//! `{"$num": "NaN" | "Infinity" | "-Infinity" | "-0"}`, `{"$utf16": [code units]}` for strings
//! with lone surrogates, `{"$bigint": "1"}`, `{"$map": [[k, v]]}`, `{"$set": [v]}`,
//! `{"$date": iso}`, `{"$bytes": [..]}`, `{"$buffer": [..]}`, `{"$typed": {kind, values}}`, and
//! `{"$object": {..}}` around a plain object that would otherwise read as a marker.
//!
//! Recordings name files of the checkout they were made in as `$ROOT/...` and the home directory
//! as `$USER_HOME`; [`resolve`] puts this checkout's root and this home in their place, so the
//! corpus replays from any checkout or worktree. What the checkout's place changes beyond its
//! name is spelled as a computation: `$SHA8{path}` (the first 8 hex digits of the path's SHA-256,
//! as a personal workspace directory is named), `$RELATIVE{from}{to}` (Node's `path.relative`),
//! and the array element `"$ROOT_ANCESTORS"` (every directory above the root, `/` first).

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::Serialize;
use serde::de::DeserializeOwned;
pub use serde_json::{Map, Value, json};

/// What a recorded call or a Rust call came to: a value, or the message of what it threw.
pub type Outcome = Result<Value, String>;

/// The token recordings use for the root of the checkout they were made in.
pub const ROOT_TOKEN: &str = "$ROOT";
/// The token recordings use for the home directory of the machine they were made on.
pub const HOME_TOKEN: &str = "$USER_HOME";
/// `$SHA8{path}`: the first 8 hex digits of the SHA-256 of `path`.
pub const SHA8_TOKEN: &str = "$SHA8{";
/// `$RELATIVE{from}{to}`: the relative path from `from` to `to`.
pub const RELATIVE_TOKEN: &str = "$RELATIVE{";
/// An array element that stands for the root's ancestors, `/` first.
pub const ANCESTORS_TOKEN: &str = "\"$ROOT_ANCESTORS\"";
/// Hex digits of a SHA-256 a personal workspace directory name keeps.
const SHA8_DIGITS: usize = 8;
/// The recorder's marker for JS `undefined`.
const UNDEFINED: &str = "$undefined";
/// Where `Number.MAX_SAFE_INTEGER` ends: floats below it are written as integers.
const SAFE_INTEGER: f64 = 9_007_199_254_740_992.0;
/// The largest array index plus one: keys below it are ordered first by JavaScript.
const ARRAY_INDEX_LIMIT: u64 = 4_294_967_295;
/// Examples printed per group of mismatches.
const EXAMPLES: usize = 3;
/// Characters of a value printed in a mismatch report.
const PREVIEW: usize = 400;

/// The root of this checkout (canonical, as the ports see paths), from this crate's manifest.
pub fn root() -> &'static Path {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| {
        let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        std::fs::canonicalize(&here).unwrap_or(here)
    })
}

/// The home directory the tests run under (`HOME`, or `USERPROFILE` on Windows).
pub fn home() -> String {
    std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_default()
}

/// A file of this checkout, by its path from the root.
pub fn path(relative: &str) -> PathBuf {
    root().join(relative)
}

fn json_escaped(text: &str) -> String {
    let quoted = serde_json::to_string(text).unwrap_or_default();
    quoted[1..quoted.len() - 1].to_owned()
}

/// Recorded JSON text with its tokens replaced: `$ROOT` and `$USER_HOME` by this checkout's root
/// and home, `"$ROOT_ANCESTORS"`, `$SHA8{..}` and `$RELATIVE{..}{..}` computed from them.
pub fn resolve(text: &str) -> String {
    let root = root().to_string_lossy().into_owned();
    // Before `$ROOT`, which would read the start of this token as itself.
    let ancestors: Vec<String> = ancestors(&root)
        .iter()
        .map(|dir| Value::from(dir.as_str()).to_string())
        .collect();
    let text = text
        .replace(ANCESTORS_TOKEN, &ancestors.join(","))
        .replace(ROOT_TOKEN, &json_escaped(&root))
        .replace(HOME_TOKEN, &json_escaped(&home()));
    let text = replace_calls(&text, SHA8_TOKEN, |[path]| sha8(path));
    replace_calls(&text, RELATIVE_TOKEN, |[from, to]| relative(from, to))
}

/// Replaces each `<token>arg}{arg}..` (`N` brace groups, none nested) with `compute(args)`.
fn replace_calls<const N: usize>(
    text: &str,
    token: &str,
    compute: impl Fn([&str; N]) -> String,
) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(token) {
        out.push_str(&rest[..at]);
        let mut cursor = &rest[at + token.len() - 1..];
        let mut args = [""; N];
        for arg in &mut args {
            let body = cursor
                .strip_prefix('{')
                .unwrap_or_else(|| panic!("{token}: expected `{{`"));
            let end = body
                .find('}')
                .unwrap_or_else(|| panic!("{token}: unclosed `{{`"));
            *arg = &body[..end];
            cursor = &body[end + 1..];
        }
        out.push_str(&compute(args));
        rest = cursor;
    }
    out.push_str(rest);
    out
}

/// The first 8 hex digits of the SHA-256 of `text`.
pub fn sha8(text: &str) -> String {
    use sha2::Digest as _;
    let digest = sha2::Sha256::digest(text.as_bytes());
    digest
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>()[..SHA8_DIGITS]
        .to_owned()
}

/// Node's `path.relative` between two absolute, normalized POSIX paths.
pub fn relative(from: &str, to: &str) -> String {
    fn parts(path: &str) -> Vec<&str> {
        path.split('/').filter(|part| !part.is_empty()).collect()
    }
    let (from, to) = (parts(from), parts(to));
    let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let up = std::iter::repeat_n("..", from.len() - common);
    up.chain(to[common..].iter().copied())
        .collect::<Vec<_>>()
        .join("/")
}

/// Every directory above `path`, `/` first.
pub fn ancestors(path: &str) -> Vec<String> {
    let mut dirs: Vec<String> = Path::new(path)
        .ancestors()
        .skip(1)
        .map(|dir| dir.to_string_lossy().into_owned())
        .filter(|dir| !dir.is_empty())
        .collect();
    dirs.reverse();
    dirs
}

/// The lines of a JSONL file, tokens resolved, blank lines skipped.
pub fn lines(file: &Path) -> Vec<Value> {
    let text = std::fs::read_to_string(file)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", file.display()));
    resolve(&text)
        .lines()
        .filter(|line| !line.trim().is_empty())
        .enumerate()
        .map(|(n, line)| {
            serde_json::from_str(line)
                .unwrap_or_else(|e| panic!("{}:{}: {e}", file.display(), n + 1))
        })
        .collect()
}

// ---- JS values ---------------------------------------------------------------------------------

/// JS `undefined`, as the recorder writes it.
pub fn undefined() -> Value {
    json!({ UNDEFINED: true })
}

/// Whether a value is the recorder's `undefined`.
pub fn is_undefined(value: &Value) -> bool {
    single(value, UNDEFINED).is_some()
}

fn single<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    match value {
        Value::Object(o) if o.len() == 1 => o.get(key),
        _ => None,
    }
}

/// A JS number as the recorder writes it: markers for NaN, the infinities and -0, integers
/// without a fraction.
pub fn number(n: f64) -> Value {
    if n.is_nan() {
        json!({ "$num": "NaN" })
    } else if n.is_infinite() {
        json!({ "$num": if n > 0.0 { "Infinity" } else { "-Infinity" } })
    } else if n == 0.0 && n.is_sign_negative() {
        json!({ "$num": "-0" })
    } else if n.fract() == 0.0 && n.abs() < SAFE_INTEGER {
        #[allow(clippy::cast_possible_truncation)]
        Value::from(n as i64)
    } else {
        Value::from(n)
    }
}

fn is_array_index(key: &str) -> Option<u64> {
    if key.is_empty() || (key.len() > 1 && key.starts_with('0')) {
        return None;
    }
    if !key.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    key.parse::<u64>().ok().filter(|&n| n < ARRAY_INDEX_LIMIT)
}

/// A value as JavaScript holds it after `JSON.parse` and the recorder's encoding: array-index
/// keys first and ascending, the rest in insertion order; a -0 as its marker; a well-formed
/// `$utf16` string as a plain string.
pub fn js(value: &Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(items.iter().map(js).collect()),
        Value::Number(n) => match n.as_f64() {
            Some(f) if f == 0.0 && f.is_sign_negative() => number(f),
            _ => value.clone(),
        },
        Value::Object(o) => {
            if let Some(Value::Array(units)) = single(value, "$utf16") {
                let units: Option<Vec<u16>> = units
                    .iter()
                    .map(|u| u.as_u64().and_then(|u| u16::try_from(u).ok()))
                    .collect();
                if let Some(text) = units.and_then(|u| String::from_utf16(&u).ok()) {
                    return Value::String(text);
                }
            }
            let mut indexed: Vec<(u64, &String, &Value)> = Vec::new();
            let mut named: Vec<(&String, &Value)> = Vec::new();
            for (key, item) in o {
                match is_array_index(key) {
                    Some(n) => indexed.push((n, key, item)),
                    None => named.push((key, item)),
                }
            }
            indexed.sort_by_key(|(n, _, _)| *n);
            let mut out = Map::new();
            for (_, key, item) in indexed {
                out.insert(key.clone(), js(item));
            }
            for (key, item) in named {
                out.insert(key.clone(), js(item));
            }
            Value::Object(out)
        }
        _ => value.clone(),
    }
}

/// `JSON.stringify(a) === JSON.stringify(b)` over two values in [`js`] form: key order counts,
/// numbers compare by value. On a difference, the JSON path where it is.
pub fn first_difference(expected: &Value, actual: &Value) -> Option<String> {
    fn walk(e: &Value, a: &Value, at: &mut String) -> bool {
        match (e, a) {
            (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
            (Value::Array(x), Value::Array(y)) => {
                if x.len() != y.len() {
                    let _ = write!(at, " (length {} vs {})", x.len(), y.len());
                    return false;
                }
                for (i, (x, y)) in x.iter().zip(y).enumerate() {
                    let len = at.len();
                    let _ = write!(at, "[{i}]");
                    if !walk(x, y, at) {
                        return false;
                    }
                    at.truncate(len);
                }
                true
            }
            (Value::Object(x), Value::Object(y)) => {
                let xk: Vec<&String> = x.keys().collect();
                let yk: Vec<&String> = y.keys().collect();
                if xk != yk {
                    let _ = write!(at, " (keys {xk:?} vs {yk:?})");
                    return false;
                }
                for (key, x) in x {
                    let len = at.len();
                    let _ = write!(at, ".{key}");
                    if !walk(x, &y[key], at) {
                        return false;
                    }
                    at.truncate(len);
                }
                true
            }
            _ => e == a,
        }
    }
    let mut at = String::from("$");
    (!walk(&js(expected), &js(actual), &mut at)).then_some(at)
}

/// Whether two values are the same to JavaScript (see [`first_difference`]).
pub fn same(expected: &Value, actual: &Value) -> bool {
    first_difference(expected, actual).is_none()
}

// ---- arguments, as the bindings received them ------------------------------------------------

/// Argument `i` as JavaScript passed it: `undefined` when the call had fewer arguments.
pub fn arg(args: &[Value], i: usize) -> Value {
    args.get(i).map_or_else(undefined, js)
}

/// A structured argument, read as the bindings read the JSON `index.cjs` sent.
pub fn from_json<T: DeserializeOwned>(args: &[Value], i: usize) -> Result<T, String> {
    let text = serde_json::to_string(&arg(args, i)).map_err(|e| e.to_string())?;
    let mut de = serde_json::Deserializer::from_str(&text);
    de.disable_recursion_limit();
    let value = T::deserialize(&mut de).map_err(|e| format!("TypeError: {e}"))?;
    de.end().map_err(|e| format!("TypeError: {e}"))?;
    Ok(value)
}

/// A string argument. A string with a lone surrogate never reached Rust: the wrapper threw.
pub fn string(args: &[Value], i: usize) -> Result<String, String> {
    match arg(args, i) {
        Value::String(s) => Ok(s),
        other if single(&other, "$utf16").is_some() => Err(format!(
            "TypeError: argument {} has a lone surrogate, which a Rust String cannot hold",
            i + 1
        )),
        other => Err(format!(
            "TypeError: argument {} is not a string: {other}",
            i + 1
        )),
    }
}

/// An optional string argument: `undefined` and `null` are `None`.
pub fn optional_string(args: &[Value], i: usize) -> Result<Option<String>, String> {
    let value = arg(args, i);
    if value.is_null() || is_undefined(&value) {
        return Ok(None);
    }
    string(args, i).map(Some)
}

/// An array-of-strings argument.
pub fn strings(args: &[Value], i: usize) -> Result<Vec<String>, String> {
    match arg(args, i) {
        Value::Array(items) => {
            let one = |item: Value| match item {
                Value::String(s) => Ok(s),
                other => Err(format!(
                    "TypeError: argument {} holds a non-string: {other}",
                    i + 1
                )),
            };
            items.into_iter().map(one).collect()
        }
        other => Err(format!(
            "TypeError: argument {} is not an array: {other}",
            i + 1
        )),
    }
}

/// An array argument, its items as JSON.
pub fn values(args: &[Value], i: usize) -> Result<Vec<Value>, String> {
    match arg(args, i) {
        Value::Array(items) => Ok(items),
        other => Err(format!(
            "TypeError: argument {} is not an array: {other}",
            i + 1
        )),
    }
}

/// A number argument (markers included).
pub fn float(args: &[Value], i: usize) -> Result<f64, String> {
    let value = arg(args, i);
    match &value {
        Value::Number(n) => n.as_f64().ok_or_else(|| format!("bad number {n}")),
        _ => match single(&value, "$num").and_then(Value::as_str) {
            Some("NaN") => Ok(f64::NAN),
            Some("Infinity") => Ok(f64::INFINITY),
            Some("-Infinity") => Ok(f64::NEG_INFINITY),
            Some("-0") => Ok(-0.0),
            _ => Err(format!(
                "TypeError: argument {} is not a number: {value}",
                i + 1
            )),
        },
    }
}

/// A boolean argument.
pub fn boolean(args: &[Value], i: usize) -> Result<bool, String> {
    match arg(args, i) {
        Value::Bool(b) => Ok(b),
        other => Err(format!(
            "TypeError: argument {} is not a boolean: {other}",
            i + 1
        )),
    }
}

/// An optional number argument: `undefined` and `null` are `None`.
pub fn optional_float(args: &[Value], i: usize) -> Result<Option<f64>, String> {
    let value = arg(args, i);
    if value.is_null() || is_undefined(&value) {
        return Ok(None);
    }
    float(args, i).map(Some)
}

/// An optional boolean argument: `undefined` and `null` are `None`.
pub fn optional_boolean(args: &[Value], i: usize) -> Result<Option<bool>, String> {
    let value = arg(args, i);
    if value.is_null() || is_undefined(&value) {
        return Ok(None);
    }
    boolean(args, i).map(Some)
}

/// A structured argument as the JSON text `index.cjs` sent for it.
pub fn json_text(args: &[Value], i: usize) -> String {
    serde_json::to_string(&arg(args, i)).unwrap_or_default()
}

/// Reads structured JSON text as the bindings did (`js::from_json`): no recursion limit, errors
/// as `TypeError`s.
pub fn from_text<T: DeserializeOwned>(text: &str) -> Result<T, String> {
    let mut de = serde_json::Deserializer::from_str(text);
    de.disable_recursion_limit();
    let value = T::deserialize(&mut de).map_err(|e| format!("TypeError: {e}"))?;
    de.end().map_err(|e| format!("TypeError: {e}"))?;
    Ok(value)
}

/// Writes a structured result as the bindings did (`js::to_json`).
pub fn to_text<T: Serialize>(value: &T) -> Result<String, String> {
    serde_json::to_string(value).map_err(|e| e.to_string())
}

/// A structured result's JSON text, as `index.cjs` read it back.
pub fn parsed(text: String) -> Outcome {
    from_text(&text)
}

/// The two-way result type of the bindings: `B(())` reached JavaScript as `undefined`.
pub enum Either<A, B> {
    A(A),
    B(B),
}

/// An `Either<T, ()>` result: `A` as its value, `B` as `undefined`.
pub fn either<T: Serialize>(value: Either<T, ()>) -> Outcome {
    match value {
        Either::A(v) => ok(v),
        Either::B(()) => Ok(undefined()),
    }
}

/// An `Either<String, ()>` result whose string is structured JSON text.
pub fn either_parsed(value: Either<String, ()>) -> Outcome {
    match value {
        Either::A(text) => parsed(text),
        Either::B(()) => Ok(undefined()),
    }
}

/// A JS string from UTF-16 code units: a plain string when well-formed, else its `$utf16` marker.
pub fn utf16_string(units: &[u16]) -> Value {
    String::from_utf16(units).map_or_else(|_| json!({ "$utf16": units }), Value::String)
}

/// The UTF-16 code units of a string value, plain or marked.
pub fn string_units(value: &Value) -> Option<Vec<u16>> {
    match value {
        Value::String(s) => Some(s.encode_utf16().collect()),
        _ => single(value, "$utf16")?
            .as_array()?
            .iter()
            .map(|u| u.as_u64().and_then(|u| u16::try_from(u).ok()))
            .collect(),
    }
}

/// A structured `Option` result as the binary wire returned it: `None` is `undefined`.
pub fn or_undefined<T: Serialize>(value: Option<T>) -> Value {
    value.map_or_else(undefined, |value| {
        serde_json::to_value(value).unwrap_or(Value::Null)
    })
}

/// A number value, plain or marked.
pub fn as_number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(n) => n.as_f64(),
        _ => match single(value, "$num")?.as_str()? {
            "NaN" => Some(f64::NAN),
            "Infinity" => Some(f64::INFINITY),
            "-Infinity" => Some(f64::NEG_INFINITY),
            "-0" => Some(-0.0),
            _ => None,
        },
    }
}

/// JS `Number.prototype.toString()` (what `${n}` and `String(n)` print): `1e+21`, `5e-324`,
/// `0` for `-0`, `NaN`, `Infinity`, and the shortest digits that read back as the same number
/// (the closest of them on a tie, as V8 picks). The digits come from serde_json's printer, several
/// times faster than `format!`.
pub fn number_to_string(x: f64) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    if x == 0.0 {
        return "0".into();
    }
    if x.fract() == 0.0 && x.abs() < 9007199254740992.0 {
        return (x as i64).to_string();
    }
    let json = serde_json::to_string(&x).unwrap_or_default();
    let (sign, json) = match json.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", json.as_str()),
    };
    let (mantissa, exponent) = match json.find(['e', 'E']) {
        Some(i) => (&json[..i], json[i + 1..].parse::<i64>().unwrap_or(0)),
        None => (json, 0),
    };
    let (int, frac) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let all = format!("{int}{frac}");
    let lead = all.len() - all.trim_start_matches('0').len();
    let digits = all[lead..].trim_end_matches('0');
    let k = digits.len() as i64;
    let n = int.len() as i64 - lead as i64 + exponent;
    let mut out = String::with_capacity(digits.len() + 8);
    out.push_str(sign);
    if k <= n && n <= 21 {
        out.push_str(digits);
        out.extend(std::iter::repeat_n('0', (n - k) as usize));
    } else if 0 < n && n <= 21 {
        out.push_str(&digits[..n as usize]);
        out.push('.');
        out.push_str(&digits[n as usize..]);
    } else if -6 < n && n <= 0 {
        out.push_str("0.");
        out.extend(std::iter::repeat_n('0', (-n) as usize));
        out.push_str(digits);
    } else {
        let e = n - 1;
        out.push_str(&digits[..1]);
        if k > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        out.push('e');
        out.push(if e < 0 { '-' } else { '+' });
        out.push_str(&e.abs().to_string());
    }
    out
}

// ---- results, as JavaScript received them ----------------------------------------------------

/// A result serialized as the bindings serialized it.
pub fn ok<T: Serialize>(value: T) -> Outcome {
    serde_json::to_value(value).map_err(|e| e.to_string())
}

/// An optional result: `None` reached JavaScript as `undefined`.
pub fn optional<T: Serialize>(value: Option<T>) -> Outcome {
    value.map_or_else(|| Ok(undefined()), ok)
}

/// A number result.
pub fn float_result(value: f64) -> Outcome {
    Ok(number(value))
}

/// A `void` result.
pub fn void(_: ()) -> Outcome {
    Ok(undefined())
}

// ---- the replay ----------------------------------------------------------------------------------

/// A call of a class scenario: the method and its arguments.
#[derive(Debug, Clone)]
pub struct MethodCall {
    pub method: String,
    pub args: Vec<Value>,
}

/// The functions a corpus calls, by their TypeScript names.
pub trait Bridge {
    /// Runs `name` on `args`; `None` when the crate has no such function.
    fn call(&self, name: &str, args: &[Value]) -> Option<Outcome>;

    /// Runs a class scenario: construct, then call each method in turn. The first outcome is the
    /// constructor's (`Ok(true)`); a failed constructor ends the scenario. `None` when the crate
    /// has no such class.
    fn scenario(&self, class: &str, ctor: &[Value], calls: &[MethodCall]) -> Option<Vec<Outcome>> {
        let _ = (class, ctor, calls);
        None
    }
}

impl<F: Fn(&str, &[Value]) -> Option<Outcome>> Bridge for F {
    fn call(&self, name: &str, args: &[Value]) -> Option<Outcome> {
        self(name, args)
    }
}

/// A crate's dispatch tables: its functions and its classes, by their TypeScript names.
pub struct Dispatch {
    pub call: CallTable,
    pub scenario: ScenarioTable,
}

/// A crate's functions: the outcome of a call, or `None` for a name it lacks.
pub type CallTable = fn(&str, &[Value]) -> Option<Outcome>;
/// A crate's classes: the outcomes of a scenario, or `None` for a class it lacks.
pub type ScenarioTable = fn(&str, &[Value], &[MethodCall]) -> Option<Vec<Outcome>>;

impl Bridge for Dispatch {
    fn call(&self, name: &str, args: &[Value]) -> Option<Outcome> {
        (self.call)(name, args)
    }

    fn scenario(&self, class: &str, ctor: &[Value], calls: &[MethodCall]) -> Option<Vec<Outcome>> {
        (self.scenario)(class, ctor, calls)
    }
}

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".into())
}

fn guarded<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(f)).map_err(|p| format!("Rust panic: {}", panic_message(&*p)))
}

fn as_outcome(recorded: &Value) -> Option<Outcome> {
    let o = recorded.as_object()?;
    if let Some(error) = o.get("error") {
        return Some(Err(error.as_str().unwrap_or_default().to_owned()));
    }
    Some(Ok(o.get("ok").cloned().unwrap_or(Value::Null)))
}

fn outcome_json(outcome: &Outcome) -> Value {
    match outcome {
        Ok(v) => json!({ "ok": v }),
        Err(e) => json!({ "error": e }),
    }
}

/// `rust-anything diff`'s rule for one step: both threw (and Rust did not panic), or both
/// returned the same value.
fn agrees(expected: &Outcome, actual: &Outcome) -> Result<(), String> {
    match (expected, actual) {
        (_, Err(e)) if e.starts_with("Rust panic:") => Err(format!("panicked: {e}")),
        (Err(_), Err(_)) => Ok(()),
        (Ok(e), Ok(a)) => {
            first_difference(e, a).map_or(Ok(()), |at| Err(format!("differs at {at}")))
        }
        (Ok(_), Err(_)) => Err("threw, the original returned".into()),
        (Err(_), Ok(_)) => Err("returned, the original threw".into()),
    }
}

/// Exactly the same outcome, error text included: what a known difference must still produce.
fn identical(expected: &Outcome, actual: &Outcome) -> bool {
    match (expected, actual) {
        (Err(e), Err(a)) => e == a,
        (Ok(e), Ok(a)) => same(e, a),
        _ => false,
    }
}

fn preview(value: &Value) -> String {
    let text = value.to_string();
    if text.chars().count() <= PREVIEW {
        return text;
    }
    let cut: String = text.chars().take(PREVIEW).collect();
    format!("{cut}...")
}

struct Mismatch {
    group: String,
    detail: String,
}

/// What a replay found: totals, and the mismatches grouped by function and kind of difference.
#[derive(Default)]
pub struct Report {
    pub corpus: String,
    pub total: usize,
    pub passed: usize,
    pub known: usize,
    groups: BTreeMap<String, Vec<String>>,
}

impl Report {
    fn fail(&mut self, m: Mismatch) {
        self.groups.entry(m.group).or_default().push(m.detail);
    }

    /// Mismatches, as `rust-anything diff` printed them: largest group first, a few examples each.
    pub fn summary(&self) -> String {
        let mut out = format!(
            "{}: {}/{} passed ({} known differences)\n",
            self.corpus, self.passed, self.total, self.known
        );
        let mut groups: Vec<_> = self.groups.iter().collect();
        groups.sort_by_key(|(name, cases)| (std::cmp::Reverse(cases.len()), (*name).clone()));
        for (group, cases) in groups {
            let _ = writeln!(out, "\n{} case(s): {group}", cases.len());
            for case in cases.iter().take(EXAMPLES) {
                let _ = writeln!(out, "  {case}");
            }
        }
        out
    }

    /// Fails the test unless every case passed, and the corpus held `expected` cases.
    pub fn assert_all_pass(&self, expected: usize) {
        assert!(self.groups.is_empty(), "{}", self.summary());
        println!("{}", self.summary());
        assert_eq!(
            self.total, expected,
            "{} holds {} cases, not {expected}",
            self.corpus, self.total
        );
        assert_eq!(self.passed, self.total, "{}", self.summary());
    }
}

/// The accepted differences of a crate, by function and arguments.
#[derive(Default)]
pub struct KnownDiffs {
    entries: Vec<(String, Value, Outcome)>,
}

impl KnownDiffs {
    /// Reads `known-diffs.jsonl`; a missing file is no known difference.
    pub fn load(file: &Path) -> Self {
        if !file.exists() {
            return Self::default();
        }
        let entries = lines(file)
            .into_iter()
            .filter_map(|line| {
                let name = line.get("fn")?.as_str()?.to_owned();
                let args = js(line.get("args")?);
                let actual = as_outcome(line.get("actual")?)?;
                Some((name, args, actual))
            })
            .collect();
        Self { entries }
    }

    /// How many differences are listed.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether none are listed.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn find(&self, name: &str, args: &Value) -> Option<&Outcome> {
        let args = js(args);
        self.entries
            .iter()
            .find(|(n, a, _)| n == name && same(a, &args))
            .map(|(_, _, actual)| actual)
    }
}

/// Replays `cases` (a crate's `cases.jsonl`, tokens resolved) through `bridge`.
pub fn replay(corpus: &str, cases: &[Value], known: &KnownDiffs, bridge: &dyn Bridge) -> Report {
    let mut report = Report {
        corpus: corpus.to_owned(),
        ..Report::default()
    };
    for (index, case) in cases.iter().enumerate() {
        report.total += 1;
        let line = index + 1;
        if let Some(class) = case.get("class").and_then(Value::as_str) {
            replay_scenario(&mut report, line, class, case, bridge);
            continue;
        }
        let name = case.get("fn").and_then(Value::as_str).unwrap_or_default();
        let args: Vec<Value> = case
            .get("args")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let Some(expected) = as_outcome(case) else {
            report.fail(Mismatch {
                group: format!("{name}: unreadable case"),
                detail: format!("line {line}"),
            });
            continue;
        };
        let actual = match guarded(|| bridge.call(name, &args)) {
            Ok(Some(outcome)) => outcome,
            Ok(None) => {
                report.fail(Mismatch {
                    group: format!("{name}: no such function in the bridge"),
                    detail: format!("line {line}"),
                });
                continue;
            }
            Err(panic) => Err(panic),
        };
        let args_json = Value::Array(args);
        if let Some(accepted) = known.find(name, &args_json) {
            report.known += 1;
            if !identical(accepted, &actual) {
                report.fail(Mismatch {
                    group: format!(
                        "{name}: known difference no longer produces its recorded actual"
                    ),
                    detail: format!(
                        "line {line}: args {} actual {}",
                        preview(&args_json),
                        preview(&outcome_json(&actual))
                    ),
                });
            } else if identical(&expected, &actual) {
                report.fail(Mismatch {
                    group: format!(
                        "{name}: known difference agrees with the original now; remove it"
                    ),
                    detail: format!("line {line}"),
                });
            } else {
                report.passed += 1;
            }
            continue;
        }
        match agrees(&expected, &actual) {
            Ok(()) => report.passed += 1,
            Err(kind) => {
                report.fail(Mismatch {
                    group: format!("{name}: {}", group_kind(&kind)),
                    detail: format!(
                        "line {line}: {kind}\n    args     {}\n    expected {}\n    actual   {}",
                        preview(&args_json),
                        preview(&outcome_json(&expected)),
                        preview(&outcome_json(&actual))
                    ),
                });
            }
        }
    }
    report
}

/// The kind of a difference without its array indexes, so cases differing in the same place
/// group together.
fn group_kind(kind: &str) -> String {
    let mut out = String::with_capacity(kind.len());
    let mut in_index = false;
    for c in kind.chars() {
        match c {
            '[' => {
                in_index = true;
                out.push_str("[]");
            }
            ']' => in_index = false,
            _ if in_index => {}
            _ => out.push(c),
        }
    }
    out.split(" (").next().unwrap_or_default().to_owned()
}

fn replay_scenario(
    report: &mut Report,
    line: usize,
    class: &str,
    case: &Value,
    bridge: &dyn Bridge,
) {
    let ctor: Vec<Value> = case
        .get("ctor")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let calls: Vec<MethodCall> = case
        .get("calls")
        .and_then(Value::as_array)
        .map(|calls| {
            calls
                .iter()
                .map(|c| MethodCall {
                    method: c
                        .get("method")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    args: c
                        .get("args")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default(),
                })
                .collect()
        })
        .unwrap_or_default();
    let expected: Vec<Outcome> = case
        .get("results")
        .and_then(Value::as_array)
        .map(|r| r.iter().filter_map(as_outcome).collect())
        .unwrap_or_default();
    let got = match guarded(|| bridge.scenario(class, &ctor, &calls)) {
        Ok(Some(got)) => got,
        Ok(None) => {
            report.fail(Mismatch {
                group: format!("{class}: no such class in the bridge"),
                detail: format!("line {line}"),
            });
            return;
        }
        Err(panic) => vec![Err(panic)],
    };
    let step_failure = (expected.len() != got.len())
        .then(|| format!("{} steps, the original took {}", got.len(), expected.len()))
        .or_else(|| {
            expected
                .iter()
                .zip(&got)
                .enumerate()
                .find_map(|(i, (e, a))| agrees(e, a).err().map(|why| (i, why)))
                .map(|(i, why)| {
                    let step = if i == 0 {
                        "constructor".to_owned()
                    } else {
                        calls
                            .get(i - 1)
                            .map_or_else(String::new, |c| c.method.clone())
                    };
                    format!("step {i} ({step}) {why}")
                })
        });
    match step_failure {
        None => report.passed += 1,
        Some(why) => report.fail(Mismatch {
            group: format!("{class}: {}", group_kind(&why)),
            detail: format!(
                "line {line}: {why}\n    expected {}\n    actual   {}",
                preview(&Value::Array(expected.iter().map(outcome_json).collect())),
                preview(&Value::Array(got.iter().map(outcome_json).collect()))
            ),
        }),
    }
}

/// Replays a crate's `cases.jsonl` (with its `known-diffs.jsonl`, if any) through `bridge` and
/// fails the test unless all `expected` cases pass.
pub fn check_crate(manifest_dir: &str, expected: usize, bridge: &dyn Bridge) -> Report {
    check_corpus(manifest_dir, "cases.jsonl", expected, bridge)
}

/// Replays one corpus of a crate that holds several (`cases.<module>.jsonl` beside
/// `known-diffs.<module>.jsonl`, from a crate merged into this one) and fails the test unless all
/// `expected` cases pass.
pub fn check_corpus(
    manifest_dir: &str,
    file: &str,
    expected: usize,
    bridge: &dyn Bridge,
) -> Report {
    let dir = Path::new(manifest_dir);
    let cases = lines(&dir.join(file));
    let known = KnownDiffs::load(&dir.join(file.replacen("cases", "known-diffs", 1)));
    let name = dir
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let report = replay(&format!("{name}/{file}"), &cases, &known, bridge);
    report.assert_all_pass(expected);
    report
}

/// A scenario's constructor outcome: `true` when it built.
pub fn constructed() -> Outcome {
    Ok(Value::Bool(true))
}

/// Runs a class scenario as `index.cjs` did: construct with `ctor`, stop if that threw, then
/// each call in turn on the instance. `call` answers `None` for a method the class lacks.
pub fn run_scenario<T>(
    ctor: &[Value],
    calls: &[MethodCall],
    new: impl FnOnce(&[Value]) -> Result<T, String>,
    mut call: impl FnMut(&mut T, &str, &[Value]) -> Option<Outcome>,
) -> Vec<Outcome> {
    let mut instance = match new(ctor) {
        Ok(instance) => instance,
        Err(e) => return vec![Err(e)],
    };
    let mut out = vec![constructed()];
    for c in calls {
        let outcome = call(&mut instance, &c.method, &c.args)
            .unwrap_or_else(|| Err(format!("TypeError: no method {}", c.method)));
        out.push(outcome);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_integer_keys_when_normalized_then_they_come_first_ascending() {
        let v: Value = serde_json::from_str(r#"{"b":1,"10":2,"a":3,"2":4,"01":5}"#).unwrap();
        let keys: Vec<String> = js(&v).as_object().unwrap().keys().cloned().collect();
        assert_eq!(keys, ["2", "10", "b", "a", "01"]);
    }

    #[test]
    fn given_floats_and_integers_when_compared_then_equal_by_value() {
        assert!(same(&json!([1, 2.5]), &json!([1.0, 2.5])));
        assert!(!same(&json!({"a": 1, "b": 2}), &json!({"b": 2, "a": 1})));
        assert_eq!(js(&json!(-0.0)), json!({"$num": "-0"}));
    }

    #[test]
    fn given_errors_when_compared_then_text_does_not_count_but_panics_do() {
        assert!(agrees(&Err("a".into()), &Err("b".into())).is_ok());
        assert!(agrees(&Err("a".into()), &Err("Rust panic: x".into())).is_err());
        assert!(agrees(&Ok(json!(1)), &Err("x".into())).is_err());
    }

    #[test]
    fn given_root_token_when_resolved_then_this_checkout_replaces_it() {
        let text = resolve(r#"{"p":"$ROOT/crates"}"#);
        let v: Value = serde_json::from_str(&text).unwrap();
        assert!(v["p"].as_str().unwrap().ends_with("/crates"));
        assert!(!v["p"].as_str().unwrap().contains(ROOT_TOKEN));
    }

    #[test]
    fn given_location_tokens_when_resolved_then_computed_from_the_paths() {
        assert_eq!(sha8("/"), "8a5edab2");
        assert_eq!(
            sha8("/Users/lap16078/Documents/repos/preman/crates/preman-workspace/fixtures/ws-rich"),
            "d787b659"
        );
        assert_eq!(relative("/a/b/c", "/a/d"), "../../d");
        assert_eq!(relative("/a", "/a"), "");
        assert_eq!(ancestors("/a/b/c"), ["/", "/a", "/a/b"]);
        assert_eq!(
            replace_calls(
                "x$RELATIVE{/a/b}{/a/c}y",
                RELATIVE_TOKEN,
                |[f, t]| relative(f, t)
            ),
            "x../cy"
        );
        let resolved = resolve(r#"["$ROOT_ANCESTORS","$SHA8{/}"]"#);
        assert!(resolved.starts_with(r#"["/","#) && resolved.ends_with(r#","8a5edab2"]"#));
    }
}
