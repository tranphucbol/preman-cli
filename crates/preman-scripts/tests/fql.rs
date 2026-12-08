//! FQL against Postman's FQL reference: every example the reference documents, with the result it
//! documents (`fixtures/fql-reference.json` says where the page is wrong and why).

use indexmap::IndexMap;
use preman_scripts::expression::{
    ExpressionError, ExpressionJob, Expressions, ScriptLanguage, check_query,
};
use serde_json::Value;

const REFERENCE: &str = include_str!("fixtures/fql-reference.json");
const TIMEOUT_MS: u64 = 2000;
/// How many significant digits two numbers must share: engines round the last ones differently.
const DIGITS: i32 = 12;

fn query(engine: &Expressions, code: &str, input: &Value) -> Result<Value, ExpressionError> {
    let globals: IndexMap<String, Value> = input
        .as_object()
        .map(|o| o.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default();
    engine
        .eval(&ExpressionJob {
            code: code.to_owned(),
            language: ScriptLanguage::Query,
            globals,
            timeout_ms: TIMEOUT_MS,
        })
        .map(|outcome| outcome.value)
}

fn close(got: &Value, want: &Value) -> bool {
    match (got, want) {
        (Value::Number(a), Value::Number(b)) => {
            let (a, b) = (
                a.as_f64().unwrap_or(f64::NAN),
                b.as_f64().unwrap_or(f64::NAN),
            );
            let scale = a.abs().max(b.abs()).max(1.0);
            (a - b).abs() <= scale * 10f64.powi(-DIGITS)
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| close(x, y))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len() && a.iter().all(|(k, x)| b.get(k).is_some_and(|y| close(x, y)))
        }
        _ => got == want,
    }
}

fn shaped(got: &Value, kind: &str) -> bool {
    match kind {
        "number" => got.is_number(),
        "string" => got.is_string(),
        "uuid" => got
            .as_str()
            .is_some_and(|s| s.len() == 36 && s.chars().all(|c| c == '-' || c.is_ascii_hexdigit())),
        other => panic!("the reference names a type this test does not know: {other}"),
    }
}

#[test]
fn given_an_fql_query_when_it_runs_then_it_matches_postmans_documented_result() {
    let reference: Value = serde_json::from_str(REFERENCE).expect("reference");
    let examples = reference["examples"].as_array().expect("examples");
    let engine = Expressions::new().expect("engine");
    let mut wrong = Vec::new();
    for example in examples {
        let code = example["query"].as_str().expect("query");
        if let Err(problem) = engine.check_query(code) {
            wrong.push(format!("{code}: does not compile: {}", problem.message));
            continue;
        }
        let got = query(&engine, code, &example["input"]);
        let fine = match (&got, example.get("error"), example.get("type")) {
            (Err(ExpressionError::Threw { message, .. }), Some(want), _) => {
                want.as_str() == Some(message.as_str())
            }
            (Ok(value), None, Some(kind)) => shaped(value, kind.as_str().unwrap_or_default()),
            (Ok(value), None, None) => close(value, &example["result"]),
            _ => false,
        };
        if !fine {
            wrong.push(format!("{code}: {got:?}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {}:\n{}",
        wrong.len(),
        examples.len(),
        wrong.join("\n")
    );
}

#[test]
fn given_an_unknown_fql_function_then_compile_names_it() {
    let problem = check_query("$sum(items) +\n  $totalOf(items)").expect_err("unknown");
    assert_eq!(problem.unknown.as_deref(), Some("totalOf"));
    assert_eq!((problem.line, problem.column), (2, 3));
    assert_eq!(problem.message, "$totalOf is not an FQL function");
}

#[test]
fn given_a_function_the_query_binds_itself_when_checked_then_it_is_known() {
    assert_eq!(
        check_query("($twice := function($n) { $n * 2 }; $twice(4))"),
        Ok(())
    );
}

#[test]
fn given_an_fql_syntax_error_when_checked_then_it_names_the_line_and_column() {
    let problem = check_query("payments[\n  amount > ]").expect_err("syntax");
    assert_eq!(problem.unknown, None);
    assert_eq!(problem.line, 2, "{problem:?}");
}

#[test]
fn given_an_endless_fql_query_when_it_runs_then_it_times_out() {
    let engine = Expressions::new().expect("engine");
    let endless = "($loop := function($n) { $loop($n + 1) }; $loop(0))";
    let job = ExpressionJob {
        code: endless.to_owned(),
        language: ScriptLanguage::Query,
        globals: IndexMap::new(),
        timeout_ms: 200,
    };
    match engine.eval(&job) {
        Err(ExpressionError::TimedOut { after_ms, .. }) => assert_eq!(after_ms, 200),
        // JSONata may give up on the stack first; either way the query stops.
        Err(ExpressionError::Threw { message, .. }) => assert!(!message.is_empty()),
        other => panic!("expected a stop, got {other:?}"),
    }
    let after = query(&engine, "n + 1", &serde_json::json!({ "n": 1 })).expect("runs again");
    assert_eq!(after, serde_json::json!(2));
}

#[test]
fn given_an_empty_fql_query_when_it_runs_then_it_gives_nothing() {
    assert_eq!(check_query("  \n"), Ok(()));
    let engine = Expressions::new().expect("engine");
    assert_eq!(
        query(&engine, "", &serde_json::json!({})).expect("runs"),
        Value::Null
    );
}
