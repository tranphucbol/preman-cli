//! JS bindings for `packages/core/src/grpc/`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.
//!
//! Hand edit (wave 4, for the runner port): the bindings sit behind the default `napi` feature, so a
//! crate that uses this one as a Rust library (`default-features = false`) does not link a second
//! copy of its exports, whose `rustAnythingWireInit` would replace the dependent's own. `refresh`
//! drops this edit: run `record/napi-feature.py` after it.

pub mod js;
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
            Err(payload) => Err(napi::Error::from_reason(format!(
                "Rust panic: {}",
                panic_message(&*payload)
            ))),
        }
    }

    /// `applyGrpcAuth`.
    #[napi(js_name = "applyGrpcAuth")]
    pub fn apply_grpc_auth(options: String) -> napi::Result<String> {
        run(move || {
            let options = crate::js::from_json(&options)?;
            let out = port::apply_grpc_auth(options)?;
            crate::js::to_json(&out)
        })
    }

    /// `parseMessageBody`.
    #[napi(js_name = "parseMessageBody")]
    pub fn parse_message_body(raw: String, label: String) -> napi::Result<String> {
        run(move || {
            let out = port::parse_message_body(raw, label)?;
            crate::js::to_json(&out)
        })
    }

    /// `splitMethodPath`.
    #[napi(js_name = "splitMethodPath")]
    pub fn split_method_path(method_path: String) -> napi::Result<String> {
        run(move || {
            let out = port::split_method_path(method_path)?;
            crate::js::to_json(&out)
        })
    }

    /// `listMethods`.
    #[napi(js_name = "listMethods")]
    pub fn list_methods(pkg: String) -> napi::Result<Vec<String>> {
        run(move || {
            let pkg = crate::js::from_json(&pkg)?;
            let out = port::list_methods(pkg)?;
            Ok(out)
        })
    }

    /// `isServiceDefinition`.
    #[napi(js_name = "isServiceDefinition")]
    pub fn is_service_definition(entry: String) -> napi::Result<bool> {
        run(move || {
            let entry = crate::js::from_json(&entry)?;
            let out = port::is_service_definition(entry)?;
            Ok(out)
        })
    }

    /// `resolveMethod`.
    #[napi(js_name = "resolveMethod")]
    pub fn resolve_method(options: String) -> napi::Result<String> {
        run(move || {
            let options = crate::js::from_json(&options)?;
            let out = port::resolve_method(options)?;
            crate::js::to_json(&out)
        })
    }

    /// `resolveGrpcCall`.
    #[napi(js_name = "resolveGrpcCall")]
    pub fn resolve_grpc_call(options: String) -> napi::Result<String> {
        run(move || {
            let options = crate::js::from_json(&options)?;
            let out = port::resolve_grpc_call(options)?;
            crate::js::to_json(&out)
        })
    }

    /// `parseAuthority`.
    #[napi(js_name = "parseAuthority")]
    pub fn parse_authority(raw: String) -> napi::Result<String> {
        run(move || {
            let out = port::parse_authority(raw)?;
            crate::js::to_json(&out)
        })
    }

    /// `shouldUseTls`.
    #[napi(js_name = "shouldUseTls")]
    pub fn should_use_tls(arg0: String) -> napi::Result<bool> {
        run(move || {
            let arg0 = crate::js::from_json(&arg0)?;
            let out = port::should_use_tls(arg0)?;
            Ok(out)
        })
    }

    /// `readLocalGrpcPort`.
    #[napi(js_name = "readLocalGrpcPort")]
    pub fn read_local_grpc_port(
        workspace_root: String,
    ) -> napi::Result<napi::bindgen_prelude::Either<f64, ()>> {
        run(move || {
            let out = port::read_local_grpc_port(workspace_root)?;
            Ok(out.map_or(
                napi::bindgen_prelude::Either::B(()),
                napi::bindgen_prelude::Either::A,
            ))
        })
    }

    /// `resolveTarget`.
    #[napi(js_name = "resolveTarget")]
    pub fn resolve_target(options: String) -> napi::Result<String> {
        run(move || {
            let options = crate::js::from_json(&options)?;
            let out = port::resolve_target(options)?;
            crate::js::to_json(&out)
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

    static S_APPLY_GRPC_AUTH_0: wire::Schema = wire::Schema::Dyn;
    static S_APPLY_GRPC_AUTH_OUT: wire::Schema = wire::Schema::Dyn;

    /// `applyGrpcAuth` over the binary wire.
    #[napi(js_name = "applyGrpcAuthWire")]
    pub fn apply_grpc_auth_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let options: Value = wire::read_value(r, &S_APPLY_GRPC_AUTH_0)?;
            let out = &port::apply_grpc_auth(options)?;
            wire::write_value(w, out, &S_APPLY_GRPC_AUTH_OUT)?;
            Ok(())
        })
    }

    static S_PARSE_MESSAGE_BODY_OUT: wire::Schema = wire::Schema::Dyn;

    /// `parseMessageBody` over the binary wire.
    #[napi(js_name = "parseMessageBodyWire")]
    pub fn parse_message_body_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let raw: String = r.string16()?;
            let label: String = r.string16()?;
            let out = &port::parse_message_body(raw, label)?;
            wire::write_value(w, out, &S_PARSE_MESSAGE_BODY_OUT)?;
            Ok(())
        })
    }

    static S_SPLIT_METHOD_PATH_OUT: wire::Schema = wire::Schema::Obj(&[
        ("serviceName", wire::Schema::Str16),
        ("methodName", wire::Schema::Str16),
    ]);

    /// `splitMethodPath` over the binary wire.
    #[napi(js_name = "splitMethodPathWire")]
    pub fn split_method_path_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let method_path: String = r.string16()?;
            let out = &port::split_method_path(method_path)?;
            wire::write_value(w, out, &S_SPLIT_METHOD_PATH_OUT)?;
            Ok(())
        })
    }

    static S_LIST_METHODS_0: wire::Schema = wire::Schema::Dyn;

    /// `listMethods` over the binary wire.
    #[napi(js_name = "listMethodsWire")]
    pub fn list_methods_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let pkg: Value = wire::read_value(r, &S_LIST_METHODS_0)?;
            let out = &port::list_methods(pkg)?;
            w.tag(1);
            w.count(out.len());
            for x0 in out.iter() {
                w.string16(x0);
            }
            Ok(())
        })
    }

    static S_IS_SERVICE_DEFINITION_0: wire::Schema = wire::Schema::Dyn;

    /// `isServiceDefinition` over the binary wire.
    #[napi(js_name = "isServiceDefinitionWire")]
    pub fn is_service_definition_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let entry: Value = wire::read_value(r, &S_IS_SERVICE_DEFINITION_0)?;
            let out = &port::is_service_definition(entry)?;
            wire::write_dyn(w, &serde_json::to_value(out).map_err(|e| e.to_string())?);
            Ok(())
        })
    }

    static S_RESOLVE_METHOD_0: wire::Schema = wire::Schema::Dyn;
    static S_RESOLVE_METHOD_OUT: wire::Schema = wire::Schema::Dyn;

    /// `resolveMethod` over the binary wire.
    #[napi(js_name = "resolveMethodWire")]
    pub fn resolve_method_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let options: Value = wire::read_value(r, &S_RESOLVE_METHOD_0)?;
            let out = &port::resolve_method(options)?;
            wire::write_value(w, out, &S_RESOLVE_METHOD_OUT)?;
            Ok(())
        })
    }

    static S_RESOLVE_GRPC_CALL_0: wire::Schema = wire::Schema::Dyn;
    static S_RESOLVE_GRPC_CALL_OUT: wire::Schema = wire::Schema::Dyn;

    /// `resolveGrpcCall` over the binary wire.
    #[napi(js_name = "resolveGrpcCallWire")]
    pub fn resolve_grpc_call_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let options: Value = wire::read_value(r, &S_RESOLVE_GRPC_CALL_0)?;
            let out = &port::resolve_grpc_call(options)?;
            wire::write_value(w, out, &S_RESOLVE_GRPC_CALL_OUT)?;
            Ok(())
        })
    }

    static S_PARSE_AUTHORITY_OUT: wire::Schema = wire::Schema::Obj(&[
        ("authority", wire::Schema::Str16),
        ("host", wire::Schema::Str16),
        ("port", wire::Schema::OptJs(&wire::Schema::Str16)),
        ("scheme", wire::Schema::OptJs(&wire::Schema::Str16)),
    ]);

    /// `parseAuthority` over the binary wire.
    #[napi(js_name = "parseAuthorityWire")]
    pub fn parse_authority_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let raw: String = r.string16()?;
            let out = &port::parse_authority(raw)?;
            wire::write_value(w, out, &S_PARSE_AUTHORITY_OUT)?;
            Ok(())
        })
    }

    static S_SHOULD_USE_TLS_0: wire::Schema = wire::Schema::Dyn;

    /// `shouldUseTls` over the binary wire.
    #[napi(js_name = "shouldUseTlsWire")]
    pub fn should_use_tls_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let arg0: Value = wire::read_value(r, &S_SHOULD_USE_TLS_0)?;
            let out = &port::should_use_tls(arg0)?;
            w.bool(*out);
            Ok(())
        })
    }

    /// `readLocalGrpcPort` over the binary wire.
    #[napi(js_name = "readLocalGrpcPortWire")]
    pub fn read_local_grpc_port_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let workspace_root: String = r.string16()?;
            let out = &port::read_local_grpc_port(workspace_root)?;
            match out {
                Some(x0) => {
                    w.tag(1);
                    w.f64(*x0);
                }
                None => w.tag(0),
            }
            Ok(())
        })
    }

    static S_RESOLVE_TARGET_0: wire::Schema = wire::Schema::Dyn;
    static S_RESOLVE_TARGET_OUT: wire::Schema = wire::Schema::Obj(&[
        ("authority", wire::Schema::Str16),
        ("tls", wire::Schema::Bool),
        ("source", wire::Schema::Str16),
    ]);

    /// `resolveTarget` over the binary wire.
    #[napi(js_name = "resolveTargetWire")]
    pub fn resolve_target_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let options: Value = wire::read_value(r, &S_RESOLVE_TARGET_0)?;
            let out = &port::resolve_target(options)?;
            wire::write_value(w, out, &S_RESOLVE_TARGET_OUT)?;
            Ok(())
        })
    }
}
