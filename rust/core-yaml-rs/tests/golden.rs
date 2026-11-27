//! Compares the crate with what yaml 2.9 did on the same inputs (`golden/generate.mjs`).

use core_yaml_rs::emit::{self, Ctx};
use core_yaml_rs::parse::{self, Mode};
use core_yaml_rs::{Map, Other, Value, edit};
use serde_json::{Value as J, json};

fn rows(name: &str) -> Vec<J> {
    let path = format!("{}/golden/{name}", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    text.lines()
        .filter(|l| !l.is_empty())
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

fn number(n: f64) -> J {
    if n.is_nan() {
        json!({ "$num": "NaN" })
    } else if n.is_infinite() {
        json!({ "$num": if n > 0.0 { "Infinity" } else { "-Infinity" } })
    } else if n == 0.0 && n.is_sign_negative() {
        json!({ "$num": "-0" })
    } else if n.fract() == 0.0 && n.abs() < 9e15 {
        J::from(n as i64)
    } else {
        J::from(n)
    }
}

fn encode(v: &Value) -> J {
    match v {
        Value::Other(o) => json!({ "$other": match o {
            Other::Binary => "binary",
            Other::Set => "set",
            Other::OrderedMap => "omap",
            Other::Date => "date",
        } }),
        Value::Seq(items) => J::Array(items.iter().map(encode).collect()),
        Value::Map(m) => J::Object(m.iter().map(|(k, v)| (k.clone(), encode(v))).collect()),
        other => other.to_json(&number),
    }
}

fn decode(j: &J) -> Value {
    match j {
        J::Null => Value::Null,
        J::Bool(b) => Value::Bool(*b),
        J::Number(n) => Value::Num(n.as_f64().unwrap_or(f64::NAN)),
        J::String(s) => Value::Str(s.clone()),
        J::Array(items) => Value::Seq(items.iter().map(decode).collect()),
        J::Object(o) => match o.get("$num").and_then(J::as_str) {
            Some("NaN") => Value::Num(f64::NAN),
            Some("Infinity") => Value::Num(f64::INFINITY),
            Some("-Infinity") => Value::Num(f64::NEG_INFINITY),
            Some("-0") => Value::Num(-0.0),
            _ => Value::Map(
                o.iter()
                    .map(|(k, v)| (k.clone(), decode(v)))
                    .collect::<Map>(),
            ),
        },
    }
}

fn s(j: &J, key: &str) -> String {
    j[key].as_str().unwrap_or_default().to_string()
}

#[test]
fn writes_strings_as_yaml_does() {
    let mut failures = Vec::new();
    for row in rows("strings.jsonl") {
        let v = Value::Str(s(&row, "s"));
        let map = |entries: Vec<(&str, Value)>| {
            Value::Map(
                entries
                    .into_iter()
                    .map(|(k, v)| (k.to_string(), v))
                    .collect(),
            )
        };
        let cases = [
            ("root", emit::stringify(&v)),
            ("value", emit::stringify(&map(vec![("k", v.clone())]))),
            ("item", emit::stringify(&Value::Seq(vec![v.clone()]))),
            (
                "nested",
                emit::stringify(&Value::Seq(vec![map(vec![
                    ("key", v.clone()),
                    ("value", v.clone()),
                ])])),
            ),
            (
                "deep",
                emit::stringify(&map(vec![(
                    "a",
                    map(vec![("b", Value::Seq(vec![v.clone()]))]),
                )])),
            ),
            (
                "key",
                emit::stringify(&map(vec![(&s(&row, "s"), Value::Num(1.0))])),
            ),
        ];
        for (name, got) in cases {
            if got != s(&row, name) {
                failures.push(format!(
                    "{name} {:?}: got {got:?}, yaml {:?}",
                    s(&row, "s"),
                    s(&row, name)
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} mismatches:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn stringifies_values_as_yaml_does() {
    for row in rows("values.jsonl") {
        assert_eq!(emit::stringify(&decode(&row["value"])), s(&row, "text"));
    }
}

#[test]
fn reads_documents_as_yaml_does() {
    let mut failures = Vec::new();
    for row in rows("parse.jsonl") {
        let text = s(&row, "text");
        for (mode, name) in [(Mode::Strict, "strict"), (Mode::Lenient, "lenient")] {
            let got = parse::parse(&text, mode)
                .map_or_else(|_| json!({ "$error": true }), |v| encode(&v));
            if got != row[name] {
                failures.push(format!("{name} {text:?}: got {got}, yaml {}", row[name]));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} mismatches:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn edits_documents_to_what_yaml_writes() {
    let mut failures = Vec::new();
    for row in rows("edits.jsonl") {
        let input = s(&row, "input");
        let updates: Vec<(String, String)> = row["updates"]
            .as_array()
            .map(|u| {
                u.iter()
                    .map(|p| (s(&json!({"k": p[0]}), "k"), s(&json!({"v": p[1]}), "v")))
                    .collect()
            })
            .unwrap_or_default();
        let got = edit::set_keyed_values(&input, "values", &updates);
        let wanted = if row.get("error").is_some() {
            Err(s(&row, "error"))
        } else {
            Ok(row["parsed"].clone())
        };
        let got_parsed = got.clone().map(|text| {
            parse::parse(&text, Mode::Strict).map_or_else(
                |e| json!({ "$unreadable": e, "text": text }),
                |v| encode(&v),
            )
        });
        if got_parsed != wanted {
            failures.push(format!(
                "{input:?} {updates:?}:\n  got  {got:?} -> {got_parsed:?}\n  yaml {wanted:?}"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} mismatches:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn keeps_the_scalar_style_of_a_key() {
    assert_eq!(emit::string("a b", None, &Ctx::key("  ")), "a b");
}

#[test]
fn raises_yamls_own_errors_with_its_text_and_position() {
    let mut failures = Vec::new();
    for row in rows("errors.jsonl") {
        let text = s(&row, "text");
        for (mode, name) in [(Mode::Strict, "strict"), (Mode::Lenient, "lenient")] {
            let got = parse::parse(&text, mode).err();
            let wanted = row.get(name).and_then(|v| v.as_str()).map(str::to_owned);
            if got != wanted {
                failures.push(format!(
                    "{name} {text:?}:\n  got  {got:?}\n  yaml {wanted:?}"
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
