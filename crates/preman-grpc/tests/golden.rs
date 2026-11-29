//! The recorded results of `packages/core/src/grpc/` (`cases.jsonl`), replayed against the Rust port (ADR-066).
//!
//! The table maps each recorded TypeScript function to the Rust one, reading its arguments and
//! writing its result the way the napi bindings did when the corpus passed `rust-anything gate`.

use preman_golden::{self as golden, Outcome, Value};
mod bridge;

/// The cases `rust-anything gate` passed, the known difference (protox's text, ADR-003) among them.
const CASES: usize = 282;

#[test]
fn given_the_recorded_cases_when_replayed_then_rust_agrees_with_typescript() {
    golden::check_crate(env!("CARGO_MANIFEST_DIR"), CASES, &call);
}

fn call(name: &str, args: &[Value]) -> Option<Outcome> {
    match name {
        "applyGrpcAuth" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let options = golden::json_text(args, 0);
                {
                    let options = golden::from_text(&options)?;
                    let out = bridge::apply_grpc_auth(options)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "parseMessageBody" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let raw = golden::string(args, 0)?;
                let label = golden::string(args, 1)?;
                {
                    let out = bridge::parse_message_body(raw, label)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "splitMethodPath" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let method_path = golden::string(args, 0)?;
                {
                    let out = bridge::split_method_path(method_path)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "listMethods" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<Vec<String>, String> {
                let pkg = golden::json_text(args, 0);
                {
                    let pkg = golden::from_text(&pkg)?;
                    let out = bridge::list_methods(pkg)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        "isServiceDefinition" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<bool, String> {
                let entry = golden::json_text(args, 0);
                {
                    let entry = golden::from_text(&entry)?;
                    let out = bridge::is_service_definition(entry)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        "resolveMethod" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let options = golden::json_text(args, 0);
                {
                    let options = golden::from_text(&options)?;
                    let out = bridge::resolve_method(options)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "resolveGrpcCall" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let options = golden::json_text(args, 0);
                {
                    let options = golden::from_text(&options)?;
                    let out = bridge::resolve_grpc_call(options)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "parseAuthority" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let raw = golden::string(args, 0)?;
                {
                    let out = bridge::parse_authority(raw)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "shouldUseTls" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<bool, String> {
                let arg0 = golden::json_text(args, 0);
                {
                    let arg0 = golden::from_text(&arg0)?;
                    let out = bridge::should_use_tls(arg0)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        "readLocalGrpcPort" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<golden::Either<f64, ()>, String> {
                let workspace_root = golden::string(args, 0)?;
                {
                    let out = bridge::read_local_grpc_port(workspace_root)?;
                    Ok(out.map_or(golden::Either::B(()), golden::Either::A))
                }
            })();
            Some(r.and_then(golden::either))
        }
        "resolveTarget" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let options = golden::json_text(args, 0);
                {
                    let options = golden::from_text(&options)?;
                    let out = bridge::resolve_target(options)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        _ => None,
    }
}
