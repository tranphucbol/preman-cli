//! JS bindings for `packages/core/src/vars/`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.
//!
//! Hand edit (wave 3a, `core-auth-rs`): the bindings sit behind the default `napi` feature, so a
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

    /// `interpolate`.
    #[napi(js_name = "interpolate")]
    pub fn interpolate(text: String, store: String, samples: String) -> napi::Result<String> {
        run(move || {
            let store = crate::js::from_json(&store)?;
            let samples = crate::js::from_json(&samples)?;
            let out = port::interpolate(text, store, samples)?;
            crate::js::to_json(&out)
        })
    }

    /// `interpolateStrict`.
    #[napi(js_name = "interpolateStrict")]
    pub fn interpolate_strict(
        text: String,
        store: String,
        label: String,
        samples: String,
    ) -> napi::Result<String> {
        run(move || {
            let store = crate::js::from_json(&store)?;
            let samples = crate::js::from_json(&samples)?;
            let out = port::interpolate_strict(text, store, label, samples)?;
            Ok(out)
        })
    }

    /// Class `VariableStore`.
    #[napi(js_name = "VariableStore")]
    pub struct VariableStore {
        inner: port::VariableStore,
    }

    #[napi]
    impl VariableStore {
        #[napi(constructor)]
        pub fn new(initial: String) -> napi::Result<Self> {
            run(move || {
                let initial = crate::js::from_json(&initial)?;
                let out = port::VariableStore::new(initial)?;
                Ok(Self { inner: out })
            })
        }

        #[napi(js_name = "get")]
        pub fn get(
            &mut self,
            key: String,
        ) -> napi::Result<napi::bindgen_prelude::Either<String, ()>> {
            let inner = &mut self.inner;
            run(move || {
                let out = inner.get(key)?;
                Ok(out.map_or(
                    napi::bindgen_prelude::Either::B(()),
                    napi::bindgen_prelude::Either::A,
                ))
            })
        }

        #[napi(js_name = "has")]
        pub fn has(&mut self, key: String) -> napi::Result<bool> {
            let inner = &mut self.inner;
            run(move || {
                let out = inner.has(key)?;
                Ok(out)
            })
        }

        #[napi(js_name = "getIn")]
        pub fn get_in(
            &mut self,
            scope: String,
            key: String,
        ) -> napi::Result<napi::bindgen_prelude::Either<String, ()>> {
            let inner = &mut self.inner;
            run(move || {
                let scope = crate::js::from_json(&scope)?;
                let out = inner.get_in(scope, key)?;
                Ok(out.map_or(
                    napi::bindgen_prelude::Either::B(()),
                    napi::bindgen_prelude::Either::A,
                ))
            })
        }

        #[napi(js_name = "set")]
        pub fn set(&mut self, scope: String, key: String, value: String) -> napi::Result<()> {
            let inner = &mut self.inner;
            run(move || {
                let scope = crate::js::from_json(&scope)?;
                let value = crate::js::from_json(&value)?;
                inner.set(scope, key, value)?;
                Ok(())
            })
        }

        #[napi(js_name = "unset")]
        pub fn unset(&mut self, scope: String, key: String) -> napi::Result<()> {
            let inner = &mut self.inner;
            run(move || {
                let scope = crate::js::from_json(&scope)?;
                inner.unset(scope, key)?;
                Ok(())
            })
        }

        #[napi(js_name = "snapshot")]
        pub fn snapshot(&mut self, scope: String) -> napi::Result<String> {
            let inner = &mut self.inner;
            run(move || {
                let scope = crate::js::from_json(&scope)?;
                let out = inner.snapshot(scope)?;
                crate::js::to_json(&out)
            })
        }

        #[napi(js_name = "changes")]
        pub fn changes(&mut self, scope: String) -> napi::Result<String> {
            let inner = &mut self.inner;
            run(move || {
                let scope = crate::js::from_json(&scope)?;
                let out = inner.changes(scope)?;
                crate::js::to_json(&out)
            })
        }

        #[napi(js_name = "hasChanges")]
        pub fn has_changes(&mut self, scope: String) -> napi::Result<bool> {
            let inner = &mut self.inner;
            run(move || {
                let scope = crate::js::from_json(&scope)?;
                let out = inner.has_changes(scope)?;
                Ok(out)
            })
        }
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

    static S_INTERPOLATE_1: wire::Schema = wire::Schema::Dyn;
    static S_INTERPOLATE_2: wire::Schema = wire::Schema::Dyn;
    static S_INTERPOLATE_OUT: wire::Schema = wire::Schema::Obj(&[
        ("text", wire::Schema::Str16),
        ("missing", wire::Schema::List(&wire::Schema::Str16)),
        ("unsupported", wire::Schema::List(&wire::Schema::Str16)),
    ]);

    /// `interpolate` over the binary wire.
    #[napi(js_name = "interpolateWire")]
    pub fn interpolate_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let text: String = r.string16()?;
            let store: Value = wire::read_value(r, &S_INTERPOLATE_1)?;
            let samples: Value = wire::read_value(r, &S_INTERPOLATE_2)?;
            let out = &port::interpolate(text, store, samples)?;
            wire::write_value(w, out, &S_INTERPOLATE_OUT)?;
            Ok(())
        })
    }

    static S_INTERPOLATE_STRICT_1: wire::Schema = wire::Schema::Dyn;
    static S_INTERPOLATE_STRICT_3: wire::Schema = wire::Schema::Dyn;

    /// `interpolateStrict` over the binary wire.
    #[napi(js_name = "interpolateStrictWire")]
    pub fn interpolate_strict_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let text: String = r.string16()?;
            let store: Value = wire::read_value(r, &S_INTERPOLATE_STRICT_1)?;
            let label: String = r.string16()?;
            let samples: Value = wire::read_value(r, &S_INTERPOLATE_STRICT_3)?;
            let out = &port::interpolate_strict(text, store, label, samples)?;
            w.string16(out);
            Ok(())
        })
    }
}
