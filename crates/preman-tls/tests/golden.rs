//! The recorded results of `packages/core/src/tls/` (`cases.jsonl`), replayed against the Rust port (ADR-066).
//!
//! The table maps each recorded TypeScript function to the Rust one, reading its arguments and
//! writing its result the way the napi bindings did when the corpus passed `rust-anything gate`.

use preman_golden::{self as golden, Outcome, Value};
use preman_tls::resolve::{failure_hints, resolve};

/// The JS-facing surface the napi bindings called, kept as test code (ADR-066).
mod bridge {
    use super::*;

    /// The bindings' `resolveTlsCerts` (`packages/core/src/tls/certs.ts:103`).
    pub fn resolve_tls_certs(layers: Value) -> Result<Value, String> {
        Ok(resolve(&layers)?)
    }

    /// The bindings' `emptyTlsCerts` (`packages/core/src/tls/certs.ts:189`).
    pub fn empty_tls_certs() -> Result<Value, String> {
        resolve_tls_certs(Value::Array(Vec::new()))
    }

    /// The bindings' `tlsFailureHints` (`packages/core/src/tls/certs.ts:270`). Across the bindings an
    /// `Error` arrives without its non-enumerable `message`, so only a string cause has text here;
    /// Rust callers holding the parts call `failure_hints`.
    pub fn tls_failure_hints(cause: Value) -> Result<Vec<String>, String> {
        let text = golden::string_units(&cause)
            .map(|u| String::from_utf16_lossy(&u))
            .unwrap_or_default();
        let field = |name: &str| {
            cause
                .as_object()
                .and_then(|o| o.get(name))
                .and_then(Value::as_str)
        };
        Ok(failure_hints(field("code"), &text, field("reason")))
    }
}

/// The cases `rust-anything gate` passed.
const CASES: usize = 710;

#[test]
fn given_the_recorded_cases_when_replayed_then_rust_agrees_with_typescript() {
    golden::check_crate(env!("CARGO_MANIFEST_DIR"), CASES, &call);
}

fn call(name: &str, args: &[Value]) -> Option<Outcome> {
    match name {
        "resolveTlsCerts" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let layers = golden::json_text(args, 0);
                {
                    let layers = golden::from_text(&layers)?;
                    let out = bridge::resolve_tls_certs(layers)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "emptyTlsCerts" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                {
                    let out = bridge::empty_tls_certs()?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "tlsFailureHints" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<Vec<String>, String> {
                let cause = golden::json_text(args, 0);
                {
                    let cause = golden::from_text(&cause)?;
                    let out = bridge::tls_failure_hints(cause)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        _ => None,
    }
}
