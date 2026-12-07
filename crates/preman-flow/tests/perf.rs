//! The flow engine's clock budgets (`docs/performance.md`). Skipped when `PREMAN_SKIP_PERF=1`,
//! which CI sets, and in a debug build, which measures the optimiser's absence: run them with
//! `cargo test --release -p preman-flow --test perf`.

mod support;

use std::time::{Duration, Instant};

use preman_errors::Exit;
use serde_json::{Value, json};
use support::{Ws, args, connection, flow_doc, node, output, run};

const FLOW: &str = "perf.flow";
const LOOP_ITEMS: usize = 10_000;
const LOOP_BUDGET: Duration = Duration::from_secs(5);
const SKIP_ENV_VAR: &str = "PREMAN_SKIP_PERF";
/// The first run pays for a cold page cache and the script host's start; the best of the rest is
/// the least noisy estimate of the work, as `docs/performance.md` reads every row.
const WARM_UP_RUNS: usize = 1;
const TIMED_RUNS: usize = 3;

fn skipped() -> bool {
    if std::env::var(SKIP_ENV_VAR).as_deref() == Ok("1") {
        eprintln!("skipped: {SKIP_ENV_VAR}=1");
        return true;
    }
    if cfg!(debug_assertions) {
        eprintln!("skipped: a debug build; run `cargo test --release --test perf`");
        return true;
    }
    false
}

#[test]
fn given_for_over_ten_thousand_items_through_one_evaluate_then_the_run_finishes_inside_its_budget()
{
    if skipped() {
        return;
    }
    let ws = Ws::new();
    let items: Vec<Value> = (0..LOOP_ITEMS).map(Value::from).collect();
    ws.write_flow(
        FLOW,
        &flow_doc(
            "perf",
            json!({
                "l1st0001": node(
                    "preman/template@1",
                    json!({ "language": "json", "template": Value::from(items).to_string() }),
                ),
                "f0r00001": node("preman/for@1", json!({})),
                "3val0001": node(
                    "logic/manipulate@1",
                    json!({
                        "language": "ts",
                        "tscript": "n * 2",
                        "variables": [{ "id": "vn", "key": "n", "kind": "reference", "value": "", "type": "value/reference@2" }],
                    }),
                ),
                "c0llect1": node("preman/collect@1", json!({})),
                "0utput01": output(&[("o0count1", "count")]),
            }),
            json!({
                "c1": connection("l1st0001", "value", "f0r00001", "list"),
                "c2": connection("f0r00001", "item", "3val0001", "variables|vn"),
                "c3": connection("3val0001", "out", "c0llect1", "item"),
                "c4": connection("c0llect1", "finish", "0utput01", "outputs|o0count1"),
            }),
        ),
    );
    let compiled = ws.compile(FLOW).expect("compiles");
    let mut times = Vec::with_capacity(TIMED_RUNS);
    for attempt in 0..WARM_UP_RUNS + TIMED_RUNS {
        let started = Instant::now();
        let outcome = run(&compiled, &args());
        let took = started.elapsed();
        assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
        assert_eq!(outcome.outputs["count"], json!(LOOP_ITEMS));
        if attempt >= WARM_UP_RUNS {
            times.push(took);
        }
    }
    let took = times.into_iter().min().expect("timed runs");
    eprintln!("{LOOP_ITEMS} passes through Evaluate: {took:?}");
    assert!(took <= LOOP_BUDGET, "took {took:?}, budget {LOOP_BUDGET:?}");
}
