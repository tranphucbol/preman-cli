//! The en-US `Intl` shim against Node (ADR-036): `js/intl-cases.mjs` records what Node's ICU
//! answers to each expression in `tests/intl/`, and this replays every one in a sandbox. Errors
//! compare by name; V8's messages are library text (ADR-003).

use core_scripts_rs::live::{LiveBody, LiveRequest, Url};
use core_scripts_rs::{Sandbox, ScriptRun};
use core_vars_rs::port::store::VariableStore;
use serde::Deserialize;

const CASES: &str = include_str!("intl/cases.jsonl");
const PRELUDE: &str = include_str!("intl/prelude.js");
const LOCAL: [(&str, &str); 2] = [
    ("Asia/Saigon", include_str!("intl/local-Asia_Saigon.jsonl")),
    ("UTC", include_str!("intl/local-UTC.jsonl")),
];
const CHUNK: usize = 400;
const TIMEOUT_MS: u64 = 120_000;
const SHOWN: usize = 40;
/// Names a file to write every difference to, when the first few are not enough.
const DIFF_ENV: &str = "INTL_DIFF";

#[derive(Deserialize, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
enum Answer {
    Json(String),
    Error(String),
}

#[derive(Deserialize)]
struct Case {
    expr: String,
    #[serde(flatten)]
    answer: Answer,
}

fn request() -> LiveRequest {
    LiveRequest::http(
        Url::parse("http://host/intl", Vec::new()).unwrap(),
        "GET",
        Vec::new(),
        LiveBody::new(None, "", Vec::new()),
    )
}

/// Runs scripts in one sandbox, so each also proves a fresh realm gets the shim.
fn evaluate(sandbox: &mut Sandbox, code: &str) -> Vec<String> {
    let mut store = VariableStore::new();
    let mut live = request();
    let mut run = ScriptRun::new(code, &mut store, &mut live, "Intl", "test");
    run.timeout_ms = TIMEOUT_MS;
    let outcome = sandbox
        .run(run)
        .unwrap_or_else(|e| panic!("{}: {:?}", e.message, e.details));
    outcome.logs.into_iter().map(|line| line.text).collect()
}

fn answers(sandbox: &mut Sandbox, cases: &[Case]) -> Vec<Answer> {
    let mut code = format!(
        "{PRELUDE}\nconst out = [];\nconst run = (f) => {{ try {{ out.push({{ json: JSON.stringify(f()) }}); }} catch (e) {{ out.push({{ error: e?.name ?? String(e) }}); }} }};\n"
    );
    for case in cases {
        code.push_str(&format!("run(() => ({}));\n", case.expr));
    }
    code.push_str("console.log(JSON.stringify(out));\n");
    let logs = evaluate(sandbox, &code);
    let line = logs.last().expect("the replay logs its answers");
    serde_json::from_str::<Vec<serde_json::Value>>(line)
        .unwrap()
        .into_iter()
        .map(|value| match value.get("json").and_then(|v| v.as_str()) {
            Some(json) => Answer::Json(json.to_owned()),
            None => match value.get("error").and_then(|v| v.as_str()) {
                Some(name) => Answer::Error(name.to_owned()),
                // `JSON.stringify(undefined)` is no string at all.
                None => Answer::Json("undefined".to_owned()),
            },
        })
        .collect()
}

fn parse(text: &str) -> Vec<Case> {
    text.lines()
        .filter(|line| !line.is_empty())
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn replay(cases: &[Case]) {
    let mut sandbox = Sandbox::new().unwrap();
    let mut wrong = Vec::new();
    for chunk in cases.chunks(CHUNK) {
        for (case, got) in chunk.iter().zip(answers(&mut sandbox, chunk)) {
            if got != case.answer {
                wrong.push(format!(
                    "{}\n    node: {:?}\n    shim: {:?}",
                    case.expr, case.answer, got
                ));
            }
        }
    }
    if let Ok(path) = std::env::var(DIFF_ENV) {
        std::fs::write(path, wrong.join("\n")).unwrap();
    }
    let shown: Vec<&String> = wrong.iter().take(SHOWN).collect();
    assert!(
        wrong.is_empty(),
        "{} of {} cases differ from Node:\n{}",
        wrong.len(),
        cases.len(),
        shown
            .iter()
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn given_node_recordings_when_replayed_in_the_shim_then_every_answer_matches() {
    replay(&parse(CASES));
}

#[test]
fn given_the_local_zone_when_formatting_without_one_then_it_matches_node_there() {
    let mut sandbox = Sandbox::new().unwrap();
    let zone = evaluate(
        &mut sandbox,
        "console.log(Intl.DateTimeFormat().resolvedOptions().timeZone)",
    );
    let Some((_, recorded)) = LOCAL
        .iter()
        .find(|(name, _)| zone.first().map(String::as_str) == Some(*name))
    else {
        eprintln!("no recording for the local zone {zone:?}; run js/intl-cases.mjs under it");
        return;
    };
    replay(&parse(recorded));
}
