//! The recorded results of `packages/core/src/json/` (`cases.jsonl`), replayed against the Rust port (ADR-066).
//!
//! The table maps each recorded TypeScript function to the Rust one, reading its arguments and
//! writing its result the way the napi bindings did when the corpus passed `rust-anything gate`.

use preman_golden::{self as golden, Outcome, Value};
use preman_json as bridge;

/// The cases `rust-anything gate` passed.
const CASES: usize = 498;

#[test]
fn given_the_recorded_cases_when_replayed_then_rust_agrees_with_typescript() {
    golden::check_crate(env!("CARGO_MANIFEST_DIR"), CASES, &call);
}

fn call(name: &str, args: &[Value]) -> Option<Outcome> {
    match name {
        "maskComments" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let raw = golden::string(args, 0)?;
                {
                    let out = bridge::mask_comments(raw)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        "offendingLine" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<Vec<String>, String> {
                let raw = golden::string(args, 0)?;
                let message = golden::string(args, 1)?;
                {
                    let out = bridge::offending_line(raw, message)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        _ => None,
    }
}
