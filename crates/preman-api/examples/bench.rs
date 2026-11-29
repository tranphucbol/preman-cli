//! The Rust side of `record/bench.mjs`: the same calls on the same fixtures, best of five.
//! Run: cargo run --release --example bench

use std::time::Instant;

use core_api_rs::command::{CopySelectionArgs, copy_selection};
use core_api_rs::import::{PlanImportArgs, plan_import};
use core_api_rs::inspect::describe_workspace;
use core_api_rs::lint::lint_workspace;
use core_api_rs::protos::ProtoCache;
use core_api_rs::selection::EnvironmentChoice;
use core_vars_rs::port::interpolate::NoGenerators;

const ROUNDS: usize = 5;

fn bench(name: &str, iterations: u32, mut run: impl FnMut()) {
    for _ in 0..iterations {
        run();
    }
    let best = (0..ROUNDS)
        .map(|_| {
            let start = Instant::now();
            for _ in 0..iterations {
                run();
            }
            start.elapsed().as_secs_f64() * 1e6 / f64::from(iterations)
        })
        .fold(f64::INFINITY, f64::min);
    println!("{name:<28} {best:>10.1} µs");
}

fn main() {
    let repo = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let ws = format!("{repo}/test/fixtures/ws");
    let http_ws = format!("{repo}/test/fixtures/http-ws");
    let recorded = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/recorded/import.jsonl"
    ))
    .unwrap_or_default();
    let texts: Vec<String> = recorded
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|scenario| scenario["call"]["fn"] == "planImport")
        .filter_map(|scenario| scenario["call"]["args"][1].as_str().map(str::to_owned))
        .collect();

    bench("lintWorkspace(ws)", 200, || drop(lint_workspace(&ws)));
    bench("describeWorkspace(ws)", 200, || {
        drop(describe_workspace(&ws))
    });
    bench(&format!("planImport(x{})", texts.len()), 20, || {
        for text in &texts {
            let args = PlanImportArgs {
                root: ws.clone(),
                text: text.clone(),
                ..PlanImportArgs::default()
            };
            drop(plan_import(&args));
        }
    });
    let copy = CopySelectionArgs {
        dir: http_ws.clone(),
        selector: Some("admin/Login".into()),
        env: EnvironmentChoice::Named("QC".into()),
        vars: [("http_url", "http://127.0.0.1:8080"), ("token", "tok-123")]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect(),
        ..CopySelectionArgs::default()
    };
    if let Err(error) = copy_selection(&copy, None, &mut NoGenerators) {
        println!("copySelection fails: {}", error.message);
    }
    bench("copySelection(admin/Login)", 200, || {
        drop(copy_selection(&copy, None, &mut NoGenerators));
    });
    bench("ProtoCache.index (cold)", 20, || {
        drop(ProtoCache::new(ws.clone()).index());
    });
}
