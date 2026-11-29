//! The recorded results of `packages/core/src/import/` (`cases.jsonl`), replayed against the Rust port (ADR-066).
//!
//! The table maps each recorded TypeScript function to the Rust one, reading its arguments and
//! writing its result the way the napi bindings did when the corpus passed `rust-anything gate`.

use preman_golden::{self as golden, Outcome, Value};
mod bridge;

/// The cases `rust-anything gate` passed.
const CASES: usize = 756;

#[test]
fn given_the_recorded_cases_when_replayed_then_rust_agrees_with_typescript() {
    golden::check_crate(env!("CARGO_MANIFEST_DIR"), CASES, &call);
}

fn call(name: &str, args: &[Value]) -> Option<Outcome> {
    match name {
        "nameForUrl" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let url = golden::string(args, 0)?;
                {
                    let out = bridge::name_for_url(url)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        "looksLikeUrl" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<bool, String> {
                let word = golden::string(args, 0)?;
                {
                    let out = bridge::looks_like_url(word)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        "parseCurl" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let words = golden::strings(args, 0)?;
                {
                    let out = bridge::parse_curl(words)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "nameForMethod" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let method_path = golden::string(args, 0)?;
                {
                    let out = bridge::name_for_method(method_path)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        "parseGrpcurl" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let words = golden::strings(args, 0)?;
                {
                    let out = bridge::parse_grpcurl(words)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "splitWords" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<Vec<String>, String> {
                let text = golden::string(args, 0)?;
                {
                    let out = bridge::split_words(text)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        _ => None,
    }
}
