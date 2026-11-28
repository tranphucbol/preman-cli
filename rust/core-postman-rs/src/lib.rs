//! JS bindings for `packages/core/src/postman/`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.
//!
//! Hand edit (wave 4, for the api/ port): the bindings sit behind the default `napi` feature, so a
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

    #[allow(dead_code)]
    async fn run_async<T>(
        f: impl std::future::Future<Output = Result<T, String>>,
    ) -> napi::Result<T> {
        use futures::FutureExt as _;
        match std::panic::AssertUnwindSafe(f).catch_unwind().await {
            Ok(result) => result.map_err(napi::Error::from_reason),
            Err(payload) => Err(napi::Error::from_reason(format!(
                "Rust panic: {}",
                panic_message(&*payload)
            ))),
        }
    }

    /// `shape`.
    #[napi(js_name = "shape")]
    pub fn shape(raw: String, order: Vec<String>, extra_dropped: String) -> napi::Result<String> {
        run(move || {
            let raw = crate::js::from_json(&raw)?;
            let extra_dropped = crate::js::from_json(&extra_dropped)?;
            let out = port::shape(raw, order, extra_dropped)?;
            crate::js::to_json(&out)
        })
    }

    /// `planWorkspace`.
    #[napi(js_name = "planWorkspace")]
    pub fn plan_workspace(source: String) -> napi::Result<String> {
        run(move || {
            let source = crate::js::from_json(&source)?;
            let out = port::plan_workspace(source)?;
            crate::js::to_json(&out)
        })
    }

    /// `unwrapEnvelope`.
    #[napi(js_name = "unwrapEnvelope")]
    pub fn unwrap_envelope(payload: String, key: String) -> napi::Result<String> {
        run(move || {
            let payload = crate::js::from_json(&payload)?;
            let out = port::unwrap_envelope(payload, key)?;
            crate::js::to_json(&out)
        })
    }

    /// `harvestToken`.
    #[napi(js_name = "harvestToken")]
    pub async fn harvest_token(postman_app_data: String) -> napi::Result<String> {
        run_async(async move {
            let out = port::harvest_token(postman_app_data).await?;
            crate::js::to_json(&out)
        })
        .await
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

    static S_SHAPE_0: wire::Schema = wire::Schema::Dyn;
    static S_SHAPE_OUT: wire::Schema = wire::Schema::Dyn;

    /// `shape` over the binary wire.
    #[napi(js_name = "shapeWire")]
    pub fn shape_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let raw: serde_json::Value = wire::read_value(r, &S_SHAPE_0)?;
            let order: Vec<String> = r.list(|r| r.string16())?;
            let extra_dropped: Option<serde_json::Value> = wire::read_dyn_opt(r)?;
            let out = &port::shape(raw, order, extra_dropped)?;
            wire::write_value(w, out, &S_SHAPE_OUT)?;
            Ok(())
        })
    }

    static S_PLAN_WORKSPACE_0: wire::Schema = wire::Schema::Dyn;
    static S_PLAN_WORKSPACE_OUT: wire::Schema = wire::Schema::Obj(&[
        (
            "files",
            wire::Schema::List(&wire::Schema::Obj(&[
                ("relativePath", wire::Schema::Str16),
                ("contents", wire::Schema::Str16),
            ])),
        ),
        (
            "skipped",
            wire::Schema::List(&wire::Schema::Obj(&[
                ("path", wire::Schema::Str16),
                ("kind", wire::Schema::Str16),
            ])),
        ),
        ("counts", wire::Schema::Dyn),
    ]);

    /// `planWorkspace` over the binary wire.
    #[napi(js_name = "planWorkspaceWire")]
    pub fn plan_workspace_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let source: serde_json::Value = wire::read_value(r, &S_PLAN_WORKSPACE_0)?;
            let out = &port::plan_workspace(source)?;
            wire::write_value(w, out, &S_PLAN_WORKSPACE_OUT)?;
            Ok(())
        })
    }

    static S_UNWRAP_ENVELOPE_0: wire::Schema = wire::Schema::Dyn;
    static S_UNWRAP_ENVELOPE_OUT: wire::Schema = wire::Schema::Dyn;

    /// `unwrapEnvelope` over the binary wire.
    #[napi(js_name = "unwrapEnvelopeWire")]
    pub fn unwrap_envelope_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let payload: serde_json::Value = wire::read_value(r, &S_UNWRAP_ENVELOPE_0)?;
            let key: String = r.string16()?;
            let out = &port::unwrap_envelope(payload, key)?;
            wire::write_value(w, out, &S_UNWRAP_ENVELOPE_OUT)?;
            Ok(())
        })
    }
}
