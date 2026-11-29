//! The recorded results of `packages/core/src/auth/` (`cases.jsonl`), replayed against the Rust port (ADR-066).
//!
//! The table maps each recorded TypeScript function to the Rust one, reading its arguments and
//! writing its result the way the napi bindings did when the corpus passed `rust-anything gate`.

use preman_golden::{self as golden, Outcome, Value};
mod bridge;

/// The cases `rust-anything gate` passed.
const CASES: usize = 1154;

#[test]
fn given_the_recorded_cases_when_replayed_then_rust_agrees_with_typescript() {
    golden::check_crate(env!("CARGO_MANIFEST_DIR"), CASES, &call);
}

fn call(name: &str, args: &[Value]) -> Option<Outcome> {
    match name {
        "renderAuth" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let auth = golden::json_text(args, 0);
                let store = golden::json_text(args, 1);
                {
                    let auth = golden::from_text(&auth)?;
                    let store = golden::from_text(&store)?;
                    let out = bridge::render_auth(auth, store)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        _ => None,
    }
}
