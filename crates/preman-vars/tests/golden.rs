//! The recorded results of `packages/core/src/vars/` (`cases.jsonl`), replayed against the Rust port (ADR-066).
//!
//! The table maps each recorded TypeScript function to the Rust one, reading its arguments and
//! writing its result the way the napi bindings did when the corpus passed `rust-anything gate`.

use preman_golden::{self as golden, MethodCall, Outcome, Value};
mod bridge;
use preman_vars::dynamic;

/// The cases `rust-anything gate` passed.
const CASES: usize = 981;

#[test]
fn given_the_recorded_cases_when_replayed_then_rust_agrees_with_typescript() {
    golden::check_crate(
        env!("CARGO_MANIFEST_DIR"),
        CASES,
        &golden::Dispatch { call, scenario },
    );
}

fn call(name: &str, args: &[Value]) -> Option<Outcome> {
    match name {
        "interpolate" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let text = golden::string(args, 0)?;
                let store = golden::json_text(args, 1);
                let samples = golden::json_text(args, 2);
                {
                    let store = golden::from_text(&store)?;
                    let samples = golden::from_text(&samples)?;
                    let out = bridge::interpolate(text, store, samples)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "interpolateStrict" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let text = golden::string(args, 0)?;
                let store = golden::json_text(args, 1);
                let label = golden::string(args, 2)?;
                let samples = golden::json_text(args, 3);
                {
                    let store = golden::from_text(&store)?;
                    let samples = golden::from_text(&samples)?;
                    let out = bridge::interpolate_strict(text, store, label, samples)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        _ => None,
    }
}

fn scenario(class: &str, ctor: &[Value], calls: &[MethodCall]) -> Option<Vec<Outcome>> {
    match class {
        "VariableStore" => Some(golden::run_scenario(
            ctor,
            calls,
            |args| -> Result<bridge::VariableStore, String> {
                let initial = golden::json_text(args, 0);

                let initial = golden::from_text(&initial)?;
                let out = bridge::VariableStore::new(initial)?;
                Ok(out)
            },
            |inner, method, args| match method {
                "get" => {
                    #[allow(unused_mut, clippy::redundant_closure_call)]
                    let r = (|| -> Result<golden::Either<String, ()>, String> {
                        let key = golden::string(args, 0)?;
                        {
                            let out = inner.get(key)?;
                            Ok(out.map_or(golden::Either::B(()), golden::Either::A))
                        }
                    })();
                    Some(r.and_then(golden::either))
                }
                "has" => {
                    #[allow(unused_mut, clippy::redundant_closure_call)]
                    let r = (|| -> Result<bool, String> {
                        let key = golden::string(args, 0)?;
                        {
                            let out = inner.has(key)?;
                            Ok(out)
                        }
                    })();
                    Some(r.and_then(golden::ok))
                }
                "getIn" => {
                    #[allow(unused_mut, clippy::redundant_closure_call)]
                    let r = (|| -> Result<golden::Either<String, ()>, String> {
                        let scope = golden::json_text(args, 0);
                        let key = golden::string(args, 1)?;
                        {
                            let scope = golden::from_text(&scope)?;
                            let out = inner.get_in(scope, key)?;
                            Ok(out.map_or(golden::Either::B(()), golden::Either::A))
                        }
                    })();
                    Some(r.and_then(golden::either))
                }
                "set" => {
                    #[allow(unused_mut, clippy::redundant_closure_call)]
                    let r = (|| -> Result<(), String> {
                        let scope = golden::json_text(args, 0);
                        let key = golden::string(args, 1)?;
                        let value = golden::json_text(args, 2);
                        {
                            let scope = golden::from_text(&scope)?;
                            let value = golden::from_text(&value)?;
                            inner.set(scope, key, value)?;
                            Ok(())
                        }
                    })();
                    Some(r.map(|()| golden::undefined()))
                }
                "unset" => {
                    #[allow(unused_mut, clippy::redundant_closure_call)]
                    let r = (|| -> Result<(), String> {
                        let scope = golden::json_text(args, 0);
                        let key = golden::string(args, 1)?;
                        {
                            let scope = golden::from_text(&scope)?;
                            inner.unset(scope, key)?;
                            Ok(())
                        }
                    })();
                    Some(r.map(|()| golden::undefined()))
                }
                "snapshot" => {
                    #[allow(unused_mut, clippy::redundant_closure_call)]
                    let r = (|| -> Result<String, String> {
                        let scope = golden::json_text(args, 0);
                        {
                            let scope = golden::from_text(&scope)?;
                            let out = inner.snapshot(scope)?;
                            golden::to_text(&out)
                        }
                    })();
                    Some(r.and_then(golden::parsed))
                }
                "changes" => {
                    #[allow(unused_mut, clippy::redundant_closure_call)]
                    let r = (|| -> Result<String, String> {
                        let scope = golden::json_text(args, 0);
                        {
                            let scope = golden::from_text(&scope)?;
                            let out = inner.changes(scope)?;
                            golden::to_text(&out)
                        }
                    })();
                    Some(r.and_then(golden::parsed))
                }
                "hasChanges" => {
                    #[allow(unused_mut, clippy::redundant_closure_call)]
                    let r = (|| -> Result<bool, String> {
                        let scope = golden::json_text(args, 0);
                        {
                            let scope = golden::from_text(&scope)?;
                            let out = inner.has_changes(scope)?;
                            Ok(out)
                        }
                    })();
                    Some(r.and_then(golden::ok))
                }
                _ => None,
            },
        )),
        _ => None,
    }
}

/// The cases `rust-anything gate` passed in the former preman-vars-dynamic.
const DYNAMIC_CASES: usize = 2231;

#[test]
fn given_the_recorded_dynamic_variable_cases_when_replayed_then_rust_agrees_with_typescript() {
    golden::check_corpus(
        env!("CARGO_MANIFEST_DIR"),
        "cases.dynamic.jsonl",
        DYNAMIC_CASES,
        &call_dynamic,
    );
}

fn call_dynamic(name: &str, args: &[Value]) -> Option<Outcome> {
    match name {
        "isDynamicVariable" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<bool, String> {
                let name = golden::string(args, 0)?;
                {
                    let out = dynamic::is_dynamic_variable(name)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        "isSupportedDynamicVariable" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<bool, String> {
                let name = golden::string(args, 0)?;
                {
                    let out = dynamic::is_supported_dynamic_variable(name)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        "unsupportedDynamicVariableDetails" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<Vec<String>, String> {
                let name = golden::string(args, 0)?;
                {
                    let out = dynamic::unsupported_dynamic_variable_details(name)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        "supportedDynamicVariables" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<Vec<String>, String> {
                {
                    let out = dynamic::supported_dynamic_variables()?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        "nearestNames" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<Vec<String>, String> {
                let name = golden::string(args, 0)?;
                let candidates = golden::strings(args, 1)?;
                {
                    let out = dynamic::nearest_names(name, candidates)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        _ => None,
    }
}
