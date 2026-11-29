//! Tests for the port of `packages/core/src/data/`, ported from `test/data.test.ts`.

use super::*;
use serde_json::json;

fn data_path(name: &str) -> String {
    format!(
        "{}/../../tests/fixtures/data/{name}",
        env!("CARGO_MANIFEST_DIR")
    )
}

fn rows(input: &str) -> Result<Value, String> {
    load(input)
        .map(|loaded| loaded["rows"].clone())
        .map_err(|e| e.message)
}

fn csv(text: &str) -> Result<Value, String> {
    csv_rows(text.as_bytes())
        .map(|rows| Value::Array(rows.into_iter().map(Value::Object).collect()))
}

#[test]
fn given_json_array_when_loading_then_rows_parsed_and_values_normalised() {
    let fixture = std::fs::read_to_string(data_path("users.json")).unwrap_or_default();
    let expected: Value = serde_json::from_str(&fixture).unwrap_or_default();
    assert_eq!(rows(&data_path("users.json")), Ok(expected));
}

#[test]
fn given_bad_json_or_csv_when_loading_then_preman_error() {
    assert!(
        rows(&data_path("not-an-array.json"))
            .is_err_and(|e| e.ends_with("expects an array of objects"))
    );
    assert!(rows(&data_path("empty.csv")).is_err_and(|e| e.ends_with("contains no rows")));
    assert!(rows("rows.text").is_err_and(|e| e.ends_with("expects .json or .csv")));
    let missing = load(&data_path("missing.json")).err().unwrap_or_default();
    assert!(missing.message.contains("missing.json") && missing.details.len() == 1);
}

#[test]
fn given_csv_with_header_when_loading_then_rows_parsed_as_strings() {
    let loaded = rows(&data_path("users.csv")).unwrap_or_default();
    assert!(
        loaded[0]
            .as_object()
            .is_some_and(|row| row.len() == 2 && row.values().all(Value::is_string))
    );
}

#[test]
fn given_scalars_and_nulls_when_normalising_then_strings_like_js() {
    let rows =
        json_rows(r#"[{"b":null,"10":1e21,"2":-0,"a":[1.50,{"z":1e999,"1":"x\n"}],"t":true}]"#);
    let row = rows
        .ok()
        .flatten()
        .and_then(|rows| rows.into_iter().next())
        .unwrap_or_default();
    let entries: Vec<_> = row
        .iter()
        .map(|(k, v)| format!("{k}={}", v.as_str().unwrap_or_default()))
        .collect();
    assert_eq!(
        entries,
        [
            "2=0",
            "10=1e+21",
            "b=",
            "a=[1.5,{\"1\":\"x\\n\",\"z\":null}]",
            "t=true"
        ]
    );
}

#[test]
fn given_quotes_and_trim_when_parsing_csv_then_matches_csv_parse() {
    let parsed = csv(" a , b \r\n \"x,\"\"y\"\"\" , z \r\n\r\n  \r\n1,\" 2 \"").unwrap_or_default();
    assert_eq!(
        parsed,
        json!([{ "a": "x,\"y\"", "b": "z" }, { "a": "1", "b": " 2 " }])
    );
    for broken in ["a,b\n1", "a\nx\"y", "a\n\"x\"y", "a\n\"x"] {
        assert!(csv(broken).is_err(), "{broken:?}");
    }
    assert_eq!(csv("a,a,__proto__\n1,2,3"), Ok(json!([{ "a": "2" }])));
}

#[test]
fn given_fewer_rows_than_iterations_when_selecting_row_then_rows_cycle() {
    let rows = json!([{ "value": "a" }, { "value": "b" }]);
    assert_eq!(row_for(rows.clone(), 2.0), Ok(rows[0].clone()));
    assert_eq!(row_for(rows.clone(), 3.0), Ok(rows[1].clone()));
    assert_eq!(row_for(rows.clone(), -0.0), Ok(rows[0].clone()));
    assert_eq!(row_for(rows.clone(), -1.0), Ok(crate::js::undefined()));
    assert_eq!(row_for(rows, 0.5), Ok(crate::js::undefined()));
}

#[test]
fn given_no_rows_when_selecting_row_then_undefined() {
    assert_eq!(row_for(json!([]), 0.0), Ok(crate::js::undefined()));
}

#[test]
fn given_values_that_are_not_rows_when_selecting_row_then_js_property_lookup() {
    assert_eq!(row_for(json!("xy"), 3.0), Ok(json!("y")));
    assert_eq!(row_for(json!({ "NaN": 1 }), 0.0), Ok(json!(1)));
    assert_eq!(row_for(json!(true), 0.0), Ok(crate::js::undefined()));
    assert!(row_for(Value::Null, 0.0).is_err());
    assert!(row_for(crate::js::undefined(), 0.0).is_err());
}

#[test]
fn given_out_of_range_numbers_when_parsing_json_then_infinite_like_json_parse() {
    let rows = json_rows(r#"[{"a":1,"b":[1e400, -2E+999],"a":-1e400}]"#);
    let first = rows.ok().flatten().unwrap_or_default().into_iter().next();
    assert_eq!(
        serde_json::to_string(&first).ok(),
        Some(r#"{"a":"-Infinity","b":"[null,null]"}"#.into())
    );
    assert_eq!(json_rows(r#"[{"a":1e400}, 3]"#), Ok(None));
    assert!(json_rows(r#"[{"a":1e400,}]"#).is_err_and(|e| e.starts_with("number out of range")));
}
