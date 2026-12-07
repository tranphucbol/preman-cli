//! The event logs of the fixture flows, recorded before the logic blocks arrived (plan 035,
//! phase 1). A flow without logic blocks must keep logging exactly what it did: a change here is a
//! change every existing run's history, drawer and reporter reads.

mod support;

use preman_flow::wire::FlowEnvelope;
use serde_json::{Map, Value, json};
use support::{Ws, args, http_origin, run};

/// Rewrites the recordings instead of comparing against them.
const BLESS: &str = "PREMAN_BLESS";
const RECORDINGS: &str = "tests/recordings";
/// What differs from one run to the next: clocks, sizes and the cut of a preview.
const VOLATILE: &[&str] = &["tMs", "ms", "atMs", "afterMs", "runId", "preview", "bytes"];
const ORIGIN: &str = "$ORIGIN";
/// A response's time inside a viewer's line.
const TIME_KEY: &str = "\"time\":";

/// The fixture flows and the inputs each runs with.
fn fixtures() -> Vec<(&'static str, Vec<(&'static str, Value)>)> {
    vec![
        ("login-profile.flow", vec![("user", json!("admin"))]),
        ("with-module.flow", vec![]),
        ("with-unknown.flow", vec![]),
        ("nested.flow", vec![]),
    ]
}

/// An envelope with what changes between runs taken out. A request's own events keep only their
/// type: the runner's goldens own the rest.
fn steady(envelope: &FlowEnvelope) -> Value {
    let mut value = serde_json::to_value(envelope).expect("an envelope serialises");
    if value["event"]["type"] == "request" {
        let kind = value["event"]["event"]["type"].clone();
        value["event"]["event"] = json!({ "type": kind });
    }
    strip(&mut value);
    value
}

fn strip(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for key in VOLATILE {
                map.remove(*key);
            }
            for child in map.values_mut() {
                strip(child);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(strip),
        Value::String(text) => {
            *text = text.replace(http_origin(), ORIGIN);
            if let Some(at) = text.find(TIME_KEY) {
                let from = at + TIME_KEY.len();
                let to = text[from..]
                    .find(|c: char| !c.is_ascii_digit() && c != '.')
                    .map_or(text.len(), |end| from + end);
                text.replace_range(from..to, "0");
            }
        }
        _ => {}
    }
}

/// The first event that differs, so a failure names it rather than printing two whole logs.
fn first_difference(got: &[Value], want: &[Value]) -> Option<String> {
    let at = (0..got.len().max(want.len())).find(|&at| got.get(at) != want.get(at))?;
    Some(format!(
        "event {at} differs:\n  got  {}\n  want {}",
        got.get(at).map_or("nothing".to_owned(), Value::to_string),
        want.get(at).map_or("nothing".to_owned(), Value::to_string)
    ))
}

#[test]
fn given_a_flow_without_logic_blocks_when_it_runs_then_its_events_match_the_phase_1_recording() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(RECORDINGS);
    for (flow, inputs) in fixtures() {
        let ws = Ws::new();
        let compiled = ws.compile(flow).expect("the fixture compiles");
        let mut run_args = args();
        for (key, value) in inputs {
            run_args.inputs.insert(key.to_owned(), value);
        }
        let outcome = run(&compiled, &run_args);
        let events: Vec<Value> = outcome.events.iter().map(steady).collect();
        let path = dir.join(flow.replace(".flow", ".json"));
        if std::env::var_os(BLESS).is_some() {
            let mut recorded = Map::new();
            recorded.insert("events".to_owned(), Value::Array(events.clone()));
            let text =
                serde_json::to_string_pretty(&Value::Object(recorded)).expect("render") + "\n";
            std::fs::create_dir_all(&dir).expect("the recordings dir");
            std::fs::write(&path, &text).expect("write the recording");
        }
        let committed: Value = serde_json::from_str(
            &std::fs::read_to_string(&path).expect("the committed recording"),
        )
        .expect("the recording is JSON");
        let want = committed["events"].as_array().cloned().unwrap_or_default();
        if let Some(difference) = first_difference(&events, &want) {
            panic!(
                "{flow}'s events changed; run with {BLESS}=1 only when that is the point\n{difference}"
            );
        }
    }
}
