//! The recorded results of `packages/core/src/postman/` (`cases.jsonl`) and
//! `packages/cli/src/postman.ts` (`cases.app-data.jsonl`), replayed against the Rust port
//! (ADR-066).
//!
//! The table maps each recorded TypeScript function to the Rust one, reading its arguments and
//! writing its result the way the napi bindings did when the corpus passed `rust-anything gate`.

mod bridge;

use preman_golden::{self as golden, Outcome, Value};
use preman_postman::app_data;

/// Runs an async port the way the bindings did: on a runtime of its own, to completion.
fn block_on<T>(future: impl std::future::Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap_or_else(|e| panic!("{e}"))
        .block_on(future)
}

/// The cases `rust-anything gate` passed.
const CASES: usize = 118;

#[test]
fn given_the_recorded_cases_when_replayed_then_rust_agrees_with_typescript() {
    golden::check_crate(env!("CARGO_MANIFEST_DIR"), CASES, &call);
}

/// The one `cases.app-data.jsonl` case, recorded on macOS: the other platforms' directories were
/// never recorded, so `app_data`'s unit tests cover them instead.
#[test]
#[cfg_attr(
    not(target_os = "macos"),
    ignore = "the case was recorded on macOS, where Postman keeps its data in Library/"
)]
fn given_the_recorded_app_data_case_when_replayed_then_rust_agrees_with_typescript() {
    let call = |name: &str, _args: &[Value]| match name {
        "defaultPostmanAppData" => Some(app_data::default_postman_app_data().and_then(golden::ok)),
        _ => None,
    };
    golden::check_corpus(env!("CARGO_MANIFEST_DIR"), "cases.app-data.jsonl", 1, &call);
}

fn call(name: &str, args: &[Value]) -> Option<Outcome> {
    match name {
        "shape" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let raw = golden::json_text(args, 0);
                let order = golden::strings(args, 1)?;
                let extra_dropped = golden::json_text(args, 2);
                {
                    let raw = golden::from_text(&raw)?;
                    let extra_dropped = golden::from_text(&extra_dropped)?;
                    let out = bridge::shape(raw, order, extra_dropped)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "planWorkspace" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let source = golden::json_text(args, 0);
                {
                    let source = golden::from_text(&source)?;
                    let out = bridge::plan_workspace(source)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "unwrapEnvelope" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let payload = golden::json_text(args, 0);
                let key = golden::string(args, 1)?;
                {
                    let payload = golden::from_text(&payload)?;
                    let out = bridge::unwrap_envelope(payload, key)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "harvestToken" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let postman_app_data = golden::string(args, 0)?;
                block_on(async move {
                    let out = bridge::harvest_token(postman_app_data).await?;
                    golden::to_text(&out)
                })
            })();
            Some(r.and_then(golden::parsed))
        }
        _ => None,
    }
}
