//! JS bindings for `packages/core/src/http/`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.
//!
//! Hand edit (wave 3c, for the runner and grpc/ ports): the bindings sit behind the default `napi` feature, so a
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

    /// `applyAuth`.
    #[napi(js_name = "applyAuth")]
    pub fn apply_auth(options: String) -> napi::Result<String> {
        run(move || {
            let options = crate::js::from_json(&options)?;
            let out = port::apply_auth(options)?;
            crate::js::to_json(&out)
        })
    }

    /// `readRequestBody`.
    #[napi(js_name = "readRequestBody")]
    pub fn read_request_body(request: String) -> napi::Result<String> {
        run(move || {
            let request = crate::js::from_json(&request)?;
            let out = port::read_request_body(request)?;
            crate::js::to_json(&out)
        })
    }

    /// `serializeUrlencoded`.
    #[napi(js_name = "serializeUrlencoded")]
    pub fn serialize_urlencoded(entries: String) -> napi::Result<String> {
        run(move || {
            let entries = crate::js::from_json(&entries)?;
            let out = port::serialize_urlencoded(entries)?;
            Ok(out)
        })
    }

    /// `renderBody`.
    #[napi(js_name = "renderBody")]
    pub fn render_body(
        body: String,
        store: String,
    ) -> napi::Result<napi::bindgen_prelude::Either<String, ()>> {
        run(move || {
            let body = crate::js::from_json(&body)?;
            let store = crate::js::from_json(&store)?;
            let out = port::render_body(body, store)?;
            Ok(out.map_or(
                napi::bindgen_prelude::Either::B(()),
                napi::bindgen_prelude::Either::A,
            ))
        })
    }

    /// `normalizeKeyValues`.
    #[napi(js_name = "normalizeKeyValues")]
    pub fn normalize_key_values(source: String, label: String) -> napi::Result<String> {
        run(move || {
            let source = crate::js::from_json(&source)?;
            let out = port::normalize_key_values(source, label)?;
            crate::js::to_json(&out)
        })
    }

    /// `findHeader`.
    #[napi(js_name = "findHeader")]
    pub fn find_header(headers: String, name: String) -> napi::Result<String> {
        run(move || {
            let headers = crate::js::from_json(&headers)?;
            let out = port::find_header(headers, name)?;
            crate::js::to_json(&out)
        })
    }

    /// `hasHeader`.
    #[napi(js_name = "hasHeader")]
    pub fn has_header(headers: String, name: String) -> napi::Result<bool> {
        run(move || {
            let headers = crate::js::from_json(&headers)?;
            let out = port::has_header(headers, name)?;
            Ok(out)
        })
    }

    /// `setHeaderIfAbsent`.
    #[napi(js_name = "setHeaderIfAbsent")]
    pub fn set_header_if_absent(
        headers: String,
        name: String,
        value: String,
    ) -> napi::Result<String> {
        run(move || {
            let headers = crate::js::from_json(&headers)?;
            let out = port::set_header_if_absent(headers, name, value)?;
            crate::js::to_json(&out)
        })
    }

    /// `replaceHeader`.
    #[napi(js_name = "replaceHeader")]
    pub fn replace_header(headers: String, name: String, value: String) -> napi::Result<String> {
        run(move || {
            let headers = crate::js::from_json(&headers)?;
            let out = port::replace_header(headers, name, value)?;
            crate::js::to_json(&out)
        })
    }

    /// `dropEmptyValues`.
    #[napi(js_name = "dropEmptyValues")]
    pub fn drop_empty_values(headers: String) -> napi::Result<String> {
        run(move || {
            let headers = crate::js::from_json(&headers)?;
            let out = port::drop_empty_values(headers)?;
            crate::js::to_json(&out)
        })
    }

    /// `toOutgoingHeaders`.
    #[napi(js_name = "toOutgoingHeaders")]
    pub fn to_outgoing_headers(headers: String) -> napi::Result<String> {
        run(move || {
            let headers = crate::js::from_json(&headers)?;
            let out = port::to_outgoing_headers(headers)?;
            crate::js::to_json(&out)
        })
    }

    /// `mergeQuery`.
    #[napi(js_name = "mergeQuery")]
    pub fn merge_query(url: String, params: String) -> napi::Result<String> {
        run(move || {
            let url = crate::js::from_json(&url)?;
            let params = crate::js::from_json(&params)?;
            let out = port::merge_query(url, params)?;
            crate::js::to_json(&out)
        })
    }

    /// `isEventStream`.
    #[napi(js_name = "isEventStream")]
    pub fn is_event_stream(content_type: Option<String>) -> napi::Result<bool> {
        run(move || {
            let out = port::is_event_stream(content_type)?;
            Ok(out)
        })
    }

    /// `pathPortion`.
    #[napi(js_name = "pathPortion")]
    pub fn path_portion(raw_url: String) -> napi::Result<String> {
        run(move || {
            let out = port::path_portion(raw_url)?;
            Ok(out)
        })
    }

    /// `resolveHttpUrl`.
    #[napi(js_name = "resolveHttpUrl")]
    pub fn resolve_http_url(options: String) -> napi::Result<String> {
        run(move || {
            let options = crate::js::from_json(&options)?;
            let out = port::resolve_http_url(options)?;
            crate::js::to_json(&out)
        })
    }

    /// Class `CookieJar`.
    #[napi(js_name = "CookieJar")]
    pub struct CookieJar {
        inner: port::CookieJar,
    }

    #[napi]
    impl CookieJar {
        #[napi(constructor)]
        pub fn new() -> napi::Result<Self> {
            run(move || {
                let out = port::CookieJar::new()?;
                Ok(Self { inner: out })
            })
        }

        #[napi(js_name = "storeFrom")]
        pub fn store_from(
            &mut self,
            url: String,
            set_cookie_headers: Vec<String>,
        ) -> napi::Result<()> {
            let inner = &mut self.inner;
            run(move || {
                let url = crate::js::from_json(&url)?;
                inner.store_from(url, set_cookie_headers)?;
                Ok(())
            })
        }

        #[napi(js_name = "headerFor")]
        pub fn header_for(
            &mut self,
            url: String,
        ) -> napi::Result<napi::bindgen_prelude::Either<String, ()>> {
            let inner = &mut self.inner;
            run(move || {
                let url = crate::js::from_json(&url)?;
                let out = inner.header_for(url)?;
                Ok(out.map_or(
                    napi::bindgen_prelude::Either::B(()),
                    napi::bindgen_prelude::Either::A,
                ))
            })
        }

        #[napi(js_name = "get")]
        pub fn get(
            &mut self,
            name: String,
        ) -> napi::Result<napi::bindgen_prelude::Either<String, ()>> {
            let inner = &mut self.inner;
            run(move || {
                let out = inner.get(name)?;
                Ok(out.map_or(
                    napi::bindgen_prelude::Either::B(()),
                    napi::bindgen_prelude::Either::A,
                ))
            })
        }

        #[napi(js_name = "has")]
        pub fn has(&mut self, name: String) -> napi::Result<bool> {
            let inner = &mut self.inner;
            run(move || {
                let out = inner.has(name)?;
                Ok(out)
            })
        }

        #[napi(js_name = "toObject")]
        pub fn to_object(&mut self) -> napi::Result<String> {
            let inner = &mut self.inner;
            run(move || {
                let out = inner.to_object()?;
                crate::js::to_json(&out)
            })
        }

        #[napi(js_name = "all")]
        pub fn all(&mut self) -> napi::Result<String> {
            let inner = &mut self.inner;
            run(move || {
                let out = inner.all()?;
                crate::js::to_json(&out)
            })
        }
    }

    /// Class `SseParser`.
    #[napi(js_name = "SseParser")]
    pub struct SseParser {
        inner: port::SseParser,
    }

    #[napi]
    impl SseParser {
        #[napi(constructor)]
        pub fn new() -> napi::Result<Self> {
            run(move || {
                let out = port::SseParser::new()?;
                Ok(Self { inner: out })
            })
        }

        #[napi(js_name = "push")]
        pub fn push(&mut self, chunk: String, at: f64) -> napi::Result<String> {
            let inner = &mut self.inner;
            run(move || {
                let chunk = crate::js::from_json(&chunk)?;
                let out = inner.push(chunk, at)?;
                crate::js::to_json(&out)
            })
        }

        #[napi(js_name = "end")]
        pub fn end(&mut self, at: f64) -> napi::Result<String> {
            let inner = &mut self.inner;
            run(move || {
                let out = inner.end(at)?;
                crate::js::to_json(&out)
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

    static S_APPLY_AUTH_0: wire::Schema = wire::Schema::Dyn;
    static S_APPLY_AUTH_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Str16);

    /// `applyAuth` over the binary wire.
    #[napi(js_name = "applyAuthWire")]
    pub fn apply_auth_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let options: Value = wire::read_value(r, &S_APPLY_AUTH_0)?;
            let out = &port::apply_auth(options)?;
            wire::write_value(w, out, &S_APPLY_AUTH_OUT)?;
            Ok(())
        })
    }

    static S_READ_REQUEST_BODY_0: wire::Schema = wire::Schema::Dyn;
    static S_READ_REQUEST_BODY_OUT: wire::Schema = wire::Schema::Obj(&[
        ("mode", wire::Schema::Str16),
        ("raw", wire::Schema::Str16),
        (
            "urlencoded",
            wire::Schema::OptJs(&wire::Schema::List(&wire::Schema::Obj(&[
                ("key", wire::Schema::Str16),
                ("value", wire::Schema::Str16),
                ("disabled", wire::Schema::OptJs(&wire::Schema::Bool)),
            ]))),
        ),
    ]);

    /// `readRequestBody` over the binary wire.
    #[napi(js_name = "readRequestBodyWire")]
    pub fn read_request_body_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let request: Value = wire::read_value(r, &S_READ_REQUEST_BODY_0)?;
            let out = &port::read_request_body(request)?;
            wire::write_value(w, out, &S_READ_REQUEST_BODY_OUT)?;
            Ok(())
        })
    }

    static S_SERIALIZE_URLENCODED_0: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
        ("key", wire::Schema::Str16),
        ("value", wire::Schema::Str16),
        ("disabled", wire::Schema::OptJs(&wire::Schema::Bool)),
    ]));

    /// `serializeUrlencoded` over the binary wire.
    #[napi(js_name = "serializeUrlencodedWire")]
    pub fn serialize_urlencoded_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let entries: Vec<Value> =
                r.list(|r| wire::read_value(r, S_SERIALIZE_URLENCODED_0.inner()))?;
            let out = &port::serialize_urlencoded(entries)?;
            w.string16(out);
            Ok(())
        })
    }

    static S_RENDER_BODY_0: wire::Schema = wire::Schema::Dyn;
    static S_RENDER_BODY_1: wire::Schema = wire::Schema::Dyn;

    /// `renderBody` over the binary wire.
    #[napi(js_name = "renderBodyWire")]
    pub fn render_body_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let body: Value = wire::read_value(r, &S_RENDER_BODY_0)?;
            let store: Value = wire::read_value(r, &S_RENDER_BODY_1)?;
            let out = &port::render_body(body, store)?;
            match out {
                Some(x0) => {
                    w.tag(1);
                    w.string16(x0);
                }
                None => w.tag(0),
            }
            Ok(())
        })
    }

    static S_NORMALIZE_KEY_VALUES_0: wire::Schema = wire::Schema::Dyn;
    static S_NORMALIZE_KEY_VALUES_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
        ("key", wire::Schema::Str16),
        ("value", wire::Schema::Str16),
        ("disabled", wire::Schema::OptJs(&wire::Schema::Bool)),
    ]));

    /// `normalizeKeyValues` over the binary wire.
    #[napi(js_name = "normalizeKeyValuesWire")]
    pub fn normalize_key_values_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let source: Value = wire::read_value(r, &S_NORMALIZE_KEY_VALUES_0)?;
            let label: String = r.string16()?;
            let out = &port::normalize_key_values(source, label)?;
            w.tag(1);
            w.count(out.len());
            for x0 in out.iter() {
                wire::write_value(w, x0, S_NORMALIZE_KEY_VALUES_OUT.inner())?;
            }
            Ok(())
        })
    }

    static S_FIND_HEADER_0: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
        ("key", wire::Schema::Str16),
        ("value", wire::Schema::Str16),
        ("disabled", wire::Schema::OptJs(&wire::Schema::Bool)),
    ]));
    static S_FIND_HEADER_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Obj(&[
        ("key", wire::Schema::Str16),
        ("value", wire::Schema::Str16),
        ("disabled", wire::Schema::OptJs(&wire::Schema::Bool)),
    ]));

    /// `findHeader` over the binary wire.
    #[napi(js_name = "findHeaderWire")]
    pub fn find_header_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let headers: Vec<Value> = r.list(|r| wire::read_value(r, S_FIND_HEADER_0.inner()))?;
            let name: String = r.string16()?;
            let out = &port::find_header(headers, name)?;
            match out {
                Some(x0) => {
                    w.tag(1);
                    wire::write_value(w, x0, S_FIND_HEADER_OUT.inner())?;
                }
                None => w.tag(0),
            }
            Ok(())
        })
    }

    static S_HAS_HEADER_0: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
        ("key", wire::Schema::Str16),
        ("value", wire::Schema::Str16),
        ("disabled", wire::Schema::OptJs(&wire::Schema::Bool)),
    ]));

    /// `hasHeader` over the binary wire.
    #[napi(js_name = "hasHeaderWire")]
    pub fn has_header_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let headers: Vec<Value> = r.list(|r| wire::read_value(r, S_HAS_HEADER_0.inner()))?;
            let name: String = r.string16()?;
            let out = &port::has_header(headers, name)?;
            w.bool(*out);
            Ok(())
        })
    }

    static S_SET_HEADER_IF_ABSENT_0: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
        ("key", wire::Schema::Str16),
        ("value", wire::Schema::Str16),
        ("disabled", wire::Schema::OptJs(&wire::Schema::Bool)),
    ]));

    /// `setHeaderIfAbsent` over the binary wire.
    #[napi(js_name = "setHeaderIfAbsentWire")]
    pub fn set_header_if_absent_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let headers: Vec<Value> =
                r.list(|r| wire::read_value(r, S_SET_HEADER_IF_ABSENT_0.inner()))?;
            let name: String = r.string16()?;
            let value: String = r.string16()?;
            let out = &port::set_header_if_absent(headers, name, value)?;
            wire::write_dyn(w, &serde_json::to_value(out).map_err(|e| e.to_string())?);
            Ok(())
        })
    }

    static S_REPLACE_HEADER_0: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
        ("key", wire::Schema::Str16),
        ("value", wire::Schema::Str16),
        ("disabled", wire::Schema::OptJs(&wire::Schema::Bool)),
    ]));
    static S_REPLACE_HEADER_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Str16);

    /// `replaceHeader` over the binary wire.
    #[napi(js_name = "replaceHeaderWire")]
    pub fn replace_header_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let headers: Vec<Value> =
                r.list(|r| wire::read_value(r, S_REPLACE_HEADER_0.inner()))?;
            let name: String = r.string16()?;
            let value: String = r.string16()?;
            let out = &port::replace_header(headers, name, value)?;
            wire::write_value(w, out, &S_REPLACE_HEADER_OUT)?;
            Ok(())
        })
    }

    static S_DROP_EMPTY_VALUES_0: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
        ("key", wire::Schema::Str16),
        ("value", wire::Schema::Str16),
        ("disabled", wire::Schema::OptJs(&wire::Schema::Bool)),
    ]));
    static S_DROP_EMPTY_VALUES_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
        ("key", wire::Schema::Str16),
        ("value", wire::Schema::Str16),
        ("disabled", wire::Schema::OptJs(&wire::Schema::Bool)),
    ]));

    /// `dropEmptyValues` over the binary wire.
    #[napi(js_name = "dropEmptyValuesWire")]
    pub fn drop_empty_values_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let headers: Vec<Value> =
                r.list(|r| wire::read_value(r, S_DROP_EMPTY_VALUES_0.inner()))?;
            let out = &port::drop_empty_values(headers)?;
            w.tag(1);
            w.count(out.len());
            for x0 in out.iter() {
                wire::write_value(w, x0, S_DROP_EMPTY_VALUES_OUT.inner())?;
            }
            Ok(())
        })
    }

    static S_TO_OUTGOING_HEADERS_0: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
        ("key", wire::Schema::Str16),
        ("value", wire::Schema::Str16),
        ("disabled", wire::Schema::OptJs(&wire::Schema::Bool)),
    ]));
    static S_TO_OUTGOING_HEADERS_OUT: wire::Schema = wire::Schema::Map16(&wire::Schema::Dyn);

    /// `toOutgoingHeaders` over the binary wire.
    #[napi(js_name = "toOutgoingHeadersWire")]
    pub fn to_outgoing_headers_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let headers: Vec<Value> =
                r.list(|r| wire::read_value(r, S_TO_OUTGOING_HEADERS_0.inner()))?;
            let out = &port::to_outgoing_headers(headers)?;
            wire::write_value(w, out, &S_TO_OUTGOING_HEADERS_OUT)?;
            Ok(())
        })
    }

    static S_MERGE_QUERY_0: wire::Schema = wire::Schema::Dyn;
    static S_MERGE_QUERY_1: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
        ("key", wire::Schema::Str16),
        ("value", wire::Schema::Str16),
        ("disabled", wire::Schema::OptJs(&wire::Schema::Bool)),
    ]));
    static S_MERGE_QUERY_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Str16);

    /// `mergeQuery` over the binary wire.
    #[napi(js_name = "mergeQueryWire")]
    pub fn merge_query_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let url: Value = wire::read_value(r, &S_MERGE_QUERY_0)?;
            let params: Vec<Value> = r.list(|r| wire::read_value(r, S_MERGE_QUERY_1.inner()))?;
            let out = &port::merge_query(url, params)?;
            wire::write_value(w, out, &S_MERGE_QUERY_OUT)?;
            Ok(())
        })
    }

    /// `isEventStream` over the binary wire.
    #[napi(js_name = "isEventStreamWire")]
    pub fn is_event_stream_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let content_type: Option<String> = r.opt_js(|r| r.string16())?;
            let out = &port::is_event_stream(content_type)?;
            w.bool(*out);
            Ok(())
        })
    }

    /// `pathPortion` over the binary wire.
    #[napi(js_name = "pathPortionWire")]
    pub fn path_portion_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let raw_url: String = r.string16()?;
            let out = &port::path_portion(raw_url)?;
            w.string16(out);
            Ok(())
        })
    }

    static S_RESOLVE_HTTP_URL_0: wire::Schema = wire::Schema::Dyn;
    static S_RESOLVE_HTTP_URL_OUT: wire::Schema = wire::Schema::Obj(&[
        ("url", wire::Schema::Dyn),
        (
            "target",
            wire::Schema::Obj(&[
                ("origin", wire::Schema::Str16),
                ("tls", wire::Schema::Bool),
                ("source", wire::Schema::Str16),
            ]),
        ),
        ("warnings", wire::Schema::List(&wire::Schema::Str16)),
    ]);

    /// `resolveHttpUrl` over the binary wire.
    #[napi(js_name = "resolveHttpUrlWire")]
    pub fn resolve_http_url_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let options: Value = wire::read_value(r, &S_RESOLVE_HTTP_URL_0)?;
            let out = &port::resolve_http_url(options)?;
            wire::write_value(w, out, &S_RESOLVE_HTTP_URL_OUT)?;
            Ok(())
        })
    }
}
