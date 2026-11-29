//! The recorded results of `packages/core/src/data/` (`cases.jsonl`), replayed against the Rust
//! port (ADR-066).
//!
//! The table maps each recorded TypeScript function to the Rust one, reading its arguments and
//! writing its result the way the napi bindings did when the corpus passed `rust-anything gate`.

use preman_golden::{self as golden, Outcome, Value};

/// The cases `rust-anything gate` passed.
const CASES: usize = 912;

#[test]
fn given_the_recorded_cases_when_replayed_then_rust_agrees_with_typescript() {
    golden::check_crate(env!("CARGO_MANIFEST_DIR"), CASES, &call);
}

fn call(name: &str, args: &[Value]) -> Option<Outcome> {
    let outcome = match name {
        "loadIterationData" => golden::string(args, 0)
            .and_then(|path| preman_data::load(&path).map_err(|error| error.message))
            .and_then(golden::ok),
        "rowFor" => golden::from_json(args, 0)
            .and_then(|rows| preman_data::row_for(rows, golden::float(args, 1)?))
            .and_then(golden::ok),
        _ => return None,
    };
    Some(outcome)
}
