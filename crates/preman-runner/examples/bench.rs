//! `record/bench.ts` runs this against the same Node test server it times the TypeScript on:
//!   bench <fixtures/http-ws> <http origin> <rounds>
//! and prints one JSON line of per-run medians, in milliseconds: cold (`run_selection`, a thread
//! per run as the CLI does) and warm (one `RunThread`, as the desktop engine does).

use std::time::Instant;

use core_errors_rs::PremanError;
use core_runner_rs::{
    EnvironmentChoice, RunPorts, RunSelectionArgs, RunSelectionResult, RunThread, run_selection,
};

const TIMEOUT_MS: u64 = 5_000;
const HTTP_TOKEN: &str = "jwt-123";

fn median(mut samples: Vec<f64>) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples.get(samples.len() / 2).copied().unwrap_or(f64::NAN)
}

fn time(
    args: &RunSelectionArgs,
    rounds: usize,
    run: impl Fn(&RunSelectionArgs) -> Result<RunSelectionResult, PremanError>,
) -> Result<f64, String> {
    let mut samples = Vec::with_capacity(rounds);
    for _ in 0..rounds {
        let started = Instant::now();
        run(args).map_err(|e| e.message)?;
        samples.push(started.elapsed().as_secs_f64() * 1_000.0);
    }
    Ok(median(samples))
}

fn main() -> Result<(), String> {
    let argv: Vec<String> = std::env::args().collect();
    let [_, dir, origin, rounds] = argv.as_slice() else {
        return Err("usage: bench <http-ws> <origin> <rounds>".into());
    };
    let rounds: usize = rounds.parse().map_err(|_| "rounds is a number")?;
    let base = |selector: &str| RunSelectionArgs {
        dir: dir.clone(),
        selector: Some(selector.to_owned()),
        env: EnvironmentChoice::Named("QC".into()),
        cert_base_dir: dir.clone(),
        timeout_ms: TIMEOUT_MS,
        script_timeout_ms: TIMEOUT_MS,
        vars: [
            ("http_url".to_owned(), origin.clone()),
            ("token".to_owned(), HTTP_TOKEN.to_owned()),
        ]
        .into_iter()
        .collect(),
        ..RunSelectionArgs::default()
    };
    let cold = |args: &RunSelectionArgs| run_selection(args, RunPorts::default());
    let thread = RunThread::new();
    let warm = |args: &RunSelectionArgs| thread.run_selection(args, RunPorts::default());
    let single = time(&base("admin/Profile"), rounds, cold)?;
    let group = time(&base("admin"), rounds, cold)?;
    // One untimed run first: the thread's first run is the cold one.
    warm(&base("admin")).map_err(|e| e.message)?;
    let warm_single = time(&base("admin/Profile"), rounds, warm)?;
    let warm_group = time(&base("admin"), rounds, warm)?;
    println!(
        "{{\"single\":{single:.3},\"group\":{group:.3},\"warmSingle\":{warm_single:.3},\"warmGroup\":{warm_group:.3}}}"
    );
    Ok(())
}
