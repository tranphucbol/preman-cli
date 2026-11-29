//! JS bindings for `packages/core/src/import/`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.
//!
//! Hand edit (wave 5b, for the api/ port): the bindings sit behind the default `napi` feature, so a
//! crate that uses this one as a Rust library (`default-features = false`) does not link a second
//! copy of its exports, whose `rustAnythingWireInit` would replace the dependent's own. `refresh`
//! drops this edit: run `record/napi-feature.py` after it.

pub mod js;
pub mod port;
pub mod wire;

#[cfg(feature = "napi")]
pub mod bindings {
    use crate::{port, wire};
    use napi_derive::napi;

    #[allow(unused_imports)]
    use serde_json::Value;

    fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
        payload
            .downcast_ref::<&str>()
            .map(|s| (*s).to_string())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "unknown panic".into())
    }

    #[allow(dead_code)]
    fn run<T>(f: impl FnOnce() -> Result<T, String>) -> napi::Result<T> {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
            Ok(result) => result.map_err(napi::Error::from_reason),
            Err(payload) => Err(napi::Error::from_reason(format!(
                "Rust panic: {}",
                panic_message(&*payload)
            ))),
        }
    }

    /// `nameForUrl`.
    #[napi(js_name = "nameForUrl")]
    pub fn name_for_url(url: String) -> napi::Result<String> {
        run(move || {
            let out = port::name_for_url(url)?;
            Ok(out)
        })
    }

    /// `looksLikeUrl`.
    #[napi(js_name = "looksLikeUrl")]
    pub fn looks_like_url(word: String) -> napi::Result<bool> {
        run(move || {
            let out = port::looks_like_url(word)?;
            Ok(out)
        })
    }

    /// `parseCurl`.
    #[napi(js_name = "parseCurl")]
    pub fn parse_curl(words: Vec<String>) -> napi::Result<String> {
        run(move || {
            let out = port::parse_curl(words)?;
            crate::js::to_json(&out)
        })
    }

    /// `nameForMethod`.
    #[napi(js_name = "nameForMethod")]
    pub fn name_for_method(method_path: String) -> napi::Result<String> {
        run(move || {
            let out = port::name_for_method(method_path)?;
            Ok(out)
        })
    }

    /// `parseGrpcurl`.
    #[napi(js_name = "parseGrpcurl")]
    pub fn parse_grpcurl(words: Vec<String>) -> napi::Result<String> {
        run(move || {
            let out = port::parse_grpcurl(words)?;
            crate::js::to_json(&out)
        })
    }

    /// `splitWords`.
    #[napi(js_name = "splitWords")]
    pub fn split_words(text: String) -> napi::Result<Vec<String>> {
        run(move || {
            let out = port::split_words(text)?;
            Ok(out)
        })
    }

    // ---- the binary wire ------------------------------------------------------------------------

    type WireBuffers = (
        napi::bindgen_prelude::Uint8Array,
        napi::bindgen_prelude::Uint8Array,
        napi::bindgen_prelude::Uint32Array,
    );

    thread_local! {
        static WIRE: std::cell::RefCell<Option<WireBuffers>> = const { std::cell::RefCell::new(None) };
        static PENDING: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
        static SCRATCH: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    /// Registers the argument, result and argument-length buffers `index.cjs` uses.
    #[napi(js_name = "rustAnythingWireInit")]
    pub fn rust_anything_wire_init(
        input: napi::bindgen_prelude::Uint8Array,
        output: napi::bindgen_prelude::Uint8Array,
        len: napi::bindgen_prelude::Uint32Array,
    ) {
        WIRE.with(|w| *w.borrow_mut() = Some((input, output, len)));
    }

    /// Copies a result that did not fit into the (now larger) result buffer.
    #[napi(js_name = "rustAnythingWireFlush")]
    pub fn rust_anything_wire_flush() -> f64 {
        let bytes = PENDING.with(|p| std::mem::take(&mut *p.borrow_mut()));
        WIRE.with(|w| {
            let mut w = w.borrow_mut();
            let Some((_, output, _)) = w.as_mut() else {
                return -1.0;
            };
            // SAFETY: the call is synchronous; JS does not touch `output` until it returns.
            let out = unsafe { output.as_mut() };
            let n = bytes.len().min(out.len());
            out[..n].copy_from_slice(&bytes[..n]);
            n as f64
        })
    }

    /// Reads the argument bytes (`wLen[0]` of them), runs `f`, and writes its result; a negative
    /// return is the size of a result that did not fit, kept for `rustAnythingWireFlush`.
    fn wire_io(
        f: impl FnOnce(&mut wire::Reader, &mut wire::Writer) -> Result<(), String>,
    ) -> napi::Result<f64> {
        WIRE.with(|cell| {
            let mut guard = cell.borrow_mut();
            let Some((input, output, len)) = guard.as_mut() else {
                return Err(napi::Error::from_reason(
                    "rust-anything: the wire buffers are not registered",
                ));
            };
            let len = (len.first().copied().unwrap_or(0) as usize).min(input.len());
            let mut w = wire::Writer(SCRATCH.with(|s| std::mem::take(&mut *s.borrow_mut())));
            w.0.clear();
            let result = run(|| f(&mut wire::Reader::new(&input[..len]), &mut w));
            let keep = |w: wire::Writer| SCRATCH.with(|s| *s.borrow_mut() = w.0);
            match result {
                // A result of another shape than the TS type: JS runs the call through JSON.
                Err(e) if e.reason.starts_with(wire::MISMATCH) => {
                    keep(w);
                    return Ok(f64::NAN);
                }
                Err(e) => {
                    keep(w);
                    let mut m = wire::Writer::default();
                    m.string16(&e.reason);
                    // SAFETY: the call is synchronous; JS does not touch `output` until it returns.
                    let out = unsafe { output.as_mut() };
                    if m.0.len() > out.len() {
                        return Err(e);
                    }
                    out[..m.0.len()].copy_from_slice(&m.0);
                    return Ok(f64::INFINITY);
                }
                Ok(()) => {}
            }
            // SAFETY: the call is synchronous; JS does not touch `output` until it returns.
            let out = unsafe { output.as_mut() };
            let n = w.0.len();
            if n > out.len() {
                PENDING.with(|p| *p.borrow_mut() = w.0);
                return Ok(-(n as f64));
            }
            out[..n].copy_from_slice(&w.0);
            keep(w);
            Ok(n as f64)
        })
    }

    /// `nameForUrl` over the binary wire.
    #[napi(js_name = "nameForUrlWire")]
    pub fn name_for_url_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let url: String = r.string16()?;
            let out = &port::name_for_url(url)?;
            w.string16(out);
            Ok(())
        })
    }

    /// `looksLikeUrl` over the binary wire.
    #[napi(js_name = "looksLikeUrlWire")]
    pub fn looks_like_url_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let word: String = r.string16()?;
            let out = &port::looks_like_url(word)?;
            w.bool(*out);
            Ok(())
        })
    }

    static S_PARSE_CURL_OUT: wire::Schema = wire::Schema::Obj(&[
        ("method", wire::Schema::Str16),
        ("url", wire::Schema::Str16),
        (
            "headers",
            wire::Schema::List(&wire::Schema::Obj(&[
                ("key", wire::Schema::Str16),
                ("value", wire::Schema::Str16),
            ])),
        ),
        (
            "queryParams",
            wire::Schema::List(&wire::Schema::Obj(&[
                ("key", wire::Schema::Str16),
                ("value", wire::Schema::Str16),
            ])),
        ),
        ("body", wire::Schema::Dyn),
        (
            "auth",
            wire::Schema::OptJs(&wire::Schema::Obj(&[
                ("type", wire::Schema::Str16),
                ("credentials", wire::Schema::Dyn),
            ])),
        ),
        (
            "dropped",
            wire::Schema::List(&wire::Schema::Obj(&[
                ("flag", wire::Schema::Str16),
                ("reason", wire::Schema::Str16),
            ])),
        ),
        ("warnings", wire::Schema::List(&wire::Schema::Str16)),
    ]);

    /// `parseCurl` over the binary wire.
    #[napi(js_name = "parseCurlWire")]
    pub fn parse_curl_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let words: Vec<String> = r.list(|r| r.string16())?;
            let out = &port::parse_curl(words)?;
            wire::write_value(w, out, &S_PARSE_CURL_OUT)?;
            Ok(())
        })
    }

    /// `nameForMethod` over the binary wire.
    #[napi(js_name = "nameForMethodWire")]
    pub fn name_for_method_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let method_path: String = r.string16()?;
            let out = &port::name_for_method(method_path)?;
            w.string16(out);
            Ok(())
        })
    }

    static S_PARSE_GRPCURL_OUT: wire::Schema = wire::Schema::Obj(&[
        ("url", wire::Schema::Str16),
        ("methodPath", wire::Schema::Str16),
        ("message", wire::Schema::OptJs(&wire::Schema::Str16)),
        (
            "metadata",
            wire::Schema::List(&wire::Schema::Obj(&[
                ("key", wire::Schema::Str16),
                ("value", wire::Schema::Str16),
            ])),
        ),
        ("protos", wire::Schema::List(&wire::Schema::Str16)),
        (
            "dropped",
            wire::Schema::List(&wire::Schema::Obj(&[
                ("flag", wire::Schema::Str16),
                ("reason", wire::Schema::Str16),
            ])),
        ),
        ("warnings", wire::Schema::List(&wire::Schema::Str16)),
    ]);

    /// `parseGrpcurl` over the binary wire.
    #[napi(js_name = "parseGrpcurlWire")]
    pub fn parse_grpcurl_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let words: Vec<String> = r.list(|r| r.string16())?;
            let out = &port::parse_grpcurl(words)?;
            wire::write_value(w, out, &S_PARSE_GRPCURL_OUT)?;
            Ok(())
        })
    }

    /// `splitWords` over the binary wire.
    #[napi(js_name = "splitWordsWire")]
    pub fn split_words_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let text: String = r.string16()?;
            let out = &port::split_words(text)?;
            w.tag(1);
            w.count(out.len());
            for x0 in out.iter() {
                w.string16(x0);
            }
            Ok(())
        })
    }
}
