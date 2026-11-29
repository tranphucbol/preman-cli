//! JS bindings for `packages/core/src/vars/dynamic/`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.
//!
//! Hand edit (wave 2, `core-vars-rs`): the bindings sit behind the default `napi` feature, so a
//! crate that uses this one as a Rust library (`default-features = false`) does not link a second
//! copy of its exports, whose `rustAnythingWireInit` would replace the dependent's own. `refresh`
//! drops this edit: wrap the generated bindings in `mod bindings` again after it.

pub mod port;
pub mod utf16;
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
            Err(payload) => Err(napi::Error::from_reason(format!("Rust panic: {}", panic_message(&*payload)))),
        }
    }

    /// `isDynamicVariable`.
    #[napi(js_name = "isDynamicVariable")]
    pub fn is_dynamic_variable(name: String) -> napi::Result<bool> {
        run(move || {
            let out = port::is_dynamic_variable(name)?;
            Ok(out)
        })
    }

    /// `isSupportedDynamicVariable`.
    #[napi(js_name = "isSupportedDynamicVariable")]
    pub fn is_supported_dynamic_variable(name: String) -> napi::Result<bool> {
        run(move || {
            let out = port::is_supported_dynamic_variable(name)?;
            Ok(out)
        })
    }

    /// `unsupportedDynamicVariableDetails`.
    #[napi(js_name = "unsupportedDynamicVariableDetails")]
    pub fn unsupported_dynamic_variable_details(name: String) -> napi::Result<Vec<String>> {
        run(move || {
            let out = port::unsupported_dynamic_variable_details(name)?;
            Ok(out)
        })
    }

    /// `supportedDynamicVariables`.
    #[napi(js_name = "supportedDynamicVariables")]
    pub fn supported_dynamic_variables() -> napi::Result<Vec<String>> {
        run(move || {
            let out = port::supported_dynamic_variables()?;
            Ok(out)
        })
    }

    /// `nearestNames`.
    #[napi(js_name = "nearestNames")]
    pub fn nearest_names(name: String, candidates: Vec<String>) -> napi::Result<Vec<String>> {
        run(move || {
            let out = port::nearest_names(name, candidates)?;
            Ok(out)
        })
    }

    // ---- the binary wire ------------------------------------------------------------------------

    type WireBuffers =
        (napi::bindgen_prelude::Uint8Array, napi::bindgen_prelude::Uint8Array, napi::bindgen_prelude::Uint32Array);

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
    fn wire_io(f: impl FnOnce(&mut wire::Reader, &mut wire::Writer) -> Result<(), String>) -> napi::Result<f64> {
        WIRE.with(|cell| {
            let mut guard = cell.borrow_mut();
            let Some((input, output, len)) = guard.as_mut() else {
                return Err(napi::Error::from_reason("rust-anything: the wire buffers are not registered"));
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

    /// `isDynamicVariable` over the binary wire.
    #[napi(js_name = "isDynamicVariableWire")]
    pub fn is_dynamic_variable_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let name: String = r.string16()?;
            let out = &port::is_dynamic_variable(name)?;
            w.bool(*out);
            Ok(())
        })
    }

    /// `isSupportedDynamicVariable` over the binary wire.
    #[napi(js_name = "isSupportedDynamicVariableWire")]
    pub fn is_supported_dynamic_variable_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let name: String = r.string16()?;
            let out = &port::is_supported_dynamic_variable(name)?;
            w.bool(*out);
            Ok(())
        })
    }

    /// `unsupportedDynamicVariableDetails` over the binary wire.
    #[napi(js_name = "unsupportedDynamicVariableDetailsWire")]
    pub fn unsupported_dynamic_variable_details_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let name: String = r.string16()?;
            let out = &port::unsupported_dynamic_variable_details(name)?;
            w.tag(1);
            w.count(out.len());
            for x0 in out.iter() {
                w.string16(x0);
            }
            Ok(())
        })
    }

    /// `supportedDynamicVariables` over the binary wire.
    #[napi(js_name = "supportedDynamicVariablesWire")]
    pub fn supported_dynamic_variables_wire() -> napi::Result<f64> {
        wire_io(|_r, w| {
            let out = &port::supported_dynamic_variables()?;
            w.tag(1);
            w.count(out.len());
            for x0 in out.iter() {
                w.string16(x0);
            }
            Ok(())
        })
    }

    /// `nearestNames` over the binary wire.
    #[napi(js_name = "nearestNamesWire")]
    pub fn nearest_names_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let name: String = r.string16()?;
            let candidates: Vec<String> = r.list(|r| r.string16())?;
            let out = &port::nearest_names(name, candidates)?;
            w.tag(1);
            w.count(out.len());
            for x0 in out.iter() {
                w.string16(x0);
            }
            Ok(())
        })
    }
}
