//! The recorded results of `packages/core/src/http/` (`cases.jsonl`), replayed against the Rust port (ADR-066).
//!
//! The table maps each recorded TypeScript function to the Rust one, reading its arguments and
//! writing its result the way the napi bindings did when the corpus passed `rust-anything gate`.

use preman_golden::{self as golden, MethodCall, Outcome, Value};
mod bridge;

/// The cases `rust-anything gate` passed.
const CASES: usize = 969;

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
        "applyAuth" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let options = golden::json_text(args, 0);
                {
                    let options = golden::from_text(&options)?;
                    let out = bridge::apply_auth(options)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "readRequestBody" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let request = golden::json_text(args, 0);
                {
                    let request = golden::from_text(&request)?;
                    let out = bridge::read_request_body(request)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "serializeUrlencoded" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let entries = golden::json_text(args, 0);
                {
                    let entries = golden::from_text(&entries)?;
                    let out = bridge::serialize_urlencoded(entries)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        "renderBody" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<golden::Either<String, ()>, String> {
                let body = golden::json_text(args, 0);
                let store = golden::json_text(args, 1);
                {
                    let body = golden::from_text(&body)?;
                    let store = golden::from_text(&store)?;
                    let out = bridge::render_body(body, store)?;
                    Ok(out.map_or(golden::Either::B(()), golden::Either::A))
                }
            })();
            Some(r.and_then(golden::either))
        }
        "normalizeKeyValues" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let source = golden::json_text(args, 0);
                let label = golden::string(args, 1)?;
                {
                    let source = golden::from_text(&source)?;
                    let out = bridge::normalize_key_values(source, label)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "findHeader" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let headers = golden::json_text(args, 0);
                let name = golden::string(args, 1)?;
                {
                    let headers = golden::from_text(&headers)?;
                    let out = bridge::find_header(headers, name)?;
                    golden::to_text(&golden::or_undefined(out))
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "hasHeader" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<bool, String> {
                let headers = golden::json_text(args, 0);
                let name = golden::string(args, 1)?;
                {
                    let headers = golden::from_text(&headers)?;
                    let out = bridge::has_header(headers, name)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        "setHeaderIfAbsent" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let headers = golden::json_text(args, 0);
                let name = golden::string(args, 1)?;
                let value = golden::string(args, 2)?;
                {
                    let headers = golden::from_text(&headers)?;
                    let out = bridge::set_header_if_absent(headers, name, value)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "replaceHeader" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let headers = golden::json_text(args, 0);
                let name = golden::string(args, 1)?;
                let value = golden::string(args, 2)?;
                {
                    let headers = golden::from_text(&headers)?;
                    let out = bridge::replace_header(headers, name, value)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "dropEmptyValues" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let headers = golden::json_text(args, 0);
                {
                    let headers = golden::from_text(&headers)?;
                    let out = bridge::drop_empty_values(headers)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "toOutgoingHeaders" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let headers = golden::json_text(args, 0);
                {
                    let headers = golden::from_text(&headers)?;
                    let out = bridge::to_outgoing_headers(headers)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "mergeQuery" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let url = golden::json_text(args, 0);
                let params = golden::json_text(args, 1);
                {
                    let url = golden::from_text(&url)?;
                    let params = golden::from_text(&params)?;
                    let out = bridge::merge_query(url, params)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        "isEventStream" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<bool, String> {
                let content_type = golden::optional_string(args, 0)?;
                {
                    let out = bridge::is_event_stream(content_type)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        "pathPortion" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let raw_url = golden::string(args, 0)?;
                {
                    let out = bridge::path_portion(raw_url)?;
                    Ok(out)
                }
            })();
            Some(r.and_then(golden::ok))
        }
        "resolveHttpUrl" => {
            #[allow(unused_mut, clippy::redundant_closure_call)]
            let r = (|| -> Result<String, String> {
                let options = golden::json_text(args, 0);
                {
                    let options = golden::from_text(&options)?;
                    let out = bridge::resolve_http_url(options)?;
                    golden::to_text(&out)
                }
            })();
            Some(r.and_then(golden::parsed))
        }
        _ => None,
    }
}

fn scenario(class: &str, ctor: &[Value], calls: &[MethodCall]) -> Option<Vec<Outcome>> {
    match class {
        "CookieJar" => Some(golden::run_scenario(
            ctor,
            calls,
            |_args| -> Result<bridge::CookieJar, String> {
                let out = bridge::CookieJar::new()?;
                Ok(out)
            },
            |inner, method, args| match method {
                "storeFrom" => {
                    #[allow(unused_mut, clippy::redundant_closure_call)]
                    let r = (|| -> Result<(), String> {
                        let url = golden::json_text(args, 0);
                        let set_cookie_headers = golden::strings(args, 1)?;
                        {
                            let url = golden::from_text(&url)?;
                            inner.store_from(url, set_cookie_headers)?;
                            Ok(())
                        }
                    })();
                    Some(r.map(|()| golden::undefined()))
                }
                "headerFor" => {
                    #[allow(unused_mut, clippy::redundant_closure_call)]
                    let r = (|| -> Result<golden::Either<String, ()>, String> {
                        let url = golden::json_text(args, 0);
                        {
                            let url = golden::from_text(&url)?;
                            let out = inner.header_for(url)?;
                            Ok(out.map_or(golden::Either::B(()), golden::Either::A))
                        }
                    })();
                    Some(r.and_then(golden::either))
                }
                "get" => {
                    #[allow(unused_mut, clippy::redundant_closure_call)]
                    let r = (|| -> Result<golden::Either<String, ()>, String> {
                        let name = golden::string(args, 0)?;
                        {
                            let out = inner.get(name)?;
                            Ok(out.map_or(golden::Either::B(()), golden::Either::A))
                        }
                    })();
                    Some(r.and_then(golden::either))
                }
                "has" => {
                    #[allow(unused_mut, clippy::redundant_closure_call)]
                    let r = (|| -> Result<bool, String> {
                        let name = golden::string(args, 0)?;
                        {
                            let out = inner.has(name)?;
                            Ok(out)
                        }
                    })();
                    Some(r.and_then(golden::ok))
                }
                "toObject" => {
                    #[allow(unused_mut, clippy::redundant_closure_call)]
                    let r = (|| -> Result<String, String> {
                        {
                            let out = inner.to_object()?;
                            golden::to_text(&out)
                        }
                    })();
                    Some(r.and_then(golden::parsed))
                }
                "all" => {
                    #[allow(unused_mut, clippy::redundant_closure_call)]
                    let r = (|| -> Result<String, String> {
                        {
                            let out = inner.all()?;
                            golden::to_text(&out)
                        }
                    })();
                    Some(r.and_then(golden::parsed))
                }
                _ => None,
            },
        )),
        "SseParser" => Some(golden::run_scenario(
            ctor,
            calls,
            |_args| -> Result<bridge::SseParser, String> {
                let out = bridge::SseParser::new()?;
                Ok(out)
            },
            |inner, method, args| match method {
                "push" => {
                    #[allow(unused_mut, clippy::redundant_closure_call)]
                    let r = (|| -> Result<String, String> {
                        let chunk = golden::json_text(args, 0);
                        let at = golden::float(args, 1)?;
                        {
                            let chunk = golden::from_text(&chunk)?;
                            let out = inner.push(chunk, at)?;
                            golden::to_text(&out)
                        }
                    })();
                    Some(r.and_then(golden::parsed))
                }
                "end" => {
                    #[allow(unused_mut, clippy::redundant_closure_call)]
                    let r = (|| -> Result<String, String> {
                        let at = golden::float(args, 0)?;
                        {
                            let out = inner.end(at)?;
                            golden::to_text(&out)
                        }
                    })();
                    Some(r.and_then(golden::parsed))
                }
                _ => None,
            },
        )),
        _ => None,
    }
}
