//! JS bindings for `packages/core/src/workspace/`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.
//!
//! Hand edit (wave 3a, for the http/, grpc/ and runner ports): the bindings sit behind the default `napi` feature, so a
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

    /// `writeFileAtomic`.
    #[napi(js_name = "writeFileAtomic")]
    pub fn write_file_atomic(file: String, contents: String) -> napi::Result<()> {
        run(move || {
            port::write_file_atomic(file, contents)?;
            Ok(())
        })
    }

    /// `bundledProtoRoot`.
    #[napi(js_name = "bundledProtoRoot")]
    pub fn bundled_proto_root() -> napi::Result<napi::bindgen_prelude::Either<String, ()>> {
        run(move || {
            let out = port::bundled_proto_root()?;
            Ok(out.map_or(
                napi::bindgen_prelude::Either::B(()),
                napi::bindgen_prelude::Either::A,
            ))
        })
    }

    /// `withBundledProtoRoot`.
    #[napi(js_name = "withBundledProtoRoot")]
    pub fn with_bundled_proto_root(dirs: Vec<String>) -> napi::Result<Vec<String>> {
        run(move || {
            let out = port::with_bundled_proto_root(dirs)?;
            Ok(out)
        })
    }

    /// `authTypeOf`.
    #[napi(js_name = "authTypeOf")]
    pub fn auth_type_of(raw: String) -> napi::Result<napi::bindgen_prelude::Either<String, ()>> {
        run(move || {
            let raw = crate::js::from_json(&raw)?;
            let out = port::auth_type_of(raw)?;
            Ok(out.map_or(
                napi::bindgen_prelude::Either::B(()),
                napi::bindgen_prelude::Either::A,
            ))
        })
    }

    /// `readRequestHeader`.
    #[napi(js_name = "readRequestHeader")]
    pub fn read_request_header(file_path: String) -> napi::Result<String> {
        run(move || {
            let out = port::read_request_header(file_path)?;
            crate::js::to_json(&out)
        })
    }

    /// `compareOrderThenName`.
    #[napi(js_name = "compareOrderThenName")]
    pub fn compare_order_then_name(a: String, b: String) -> napi::Result<f64> {
        run(move || {
            let a = crate::js::from_json(&a)?;
            let b = crate::js::from_json(&b)?;
            let out = port::compare_order_then_name(a, b)?;
            Ok(out)
        })
    }

    /// `listRequests`.
    #[napi(js_name = "listRequests")]
    pub fn list_requests(ws: String) -> napi::Result<String> {
        run(move || {
            let ws = crate::js::from_json(&ws)?;
            let out = port::list_requests(ws)?;
            crate::js::to_json(&out)
        })
    }

    /// `listGroups`.
    #[napi(js_name = "listGroups")]
    pub fn list_groups(requests: String) -> napi::Result<String> {
        run(move || {
            let requests = crate::js::from_json(&requests)?;
            let out = port::list_groups(requests)?;
            crate::js::to_json(&out)
        })
    }

    /// `resolveRequest`.
    #[napi(js_name = "resolveRequest")]
    pub fn resolve_request(requests: String, selector: String) -> napi::Result<String> {
        run(move || {
            let requests = crate::js::from_json(&requests)?;
            let out = port::resolve_request(requests, selector)?;
            crate::js::to_json(&out)
        })
    }

    /// `targetPath`.
    #[napi(js_name = "targetPath")]
    pub fn target_path(target: String) -> napi::Result<String> {
        run(move || {
            let target = crate::js::from_json(&target)?;
            let out = port::target_path(target)?;
            Ok(out)
        })
    }

    /// `targetLabel`.
    #[napi(js_name = "targetLabel")]
    pub fn target_label(target: String) -> napi::Result<String> {
        run(move || {
            let target = crate::js::from_json(&target)?;
            let out = port::target_label(target)?;
            Ok(out)
        })
    }

    /// `targetLabels`.
    #[napi(js_name = "targetLabels")]
    pub fn target_labels(targets: String) -> napi::Result<Vec<String>> {
        run(move || {
            let targets = crate::js::from_json(&targets)?;
            let out = port::target_labels(targets)?;
            Ok(out)
        })
    }

    /// `resolveSelector`.
    #[napi(js_name = "resolveSelector")]
    pub fn resolve_selector(requests: String, selector: String) -> napi::Result<String> {
        run(move || {
            let requests = crate::js::from_json(&requests)?;
            let out = port::resolve_selector(requests, selector)?;
            crate::js::to_json(&out)
        })
    }

    /// `premanConfigPath`.
    #[napi(js_name = "premanConfigPath")]
    pub fn preman_config_path(ws: String) -> napi::Result<String> {
        run(move || {
            let ws = crate::js::from_json(&ws)?;
            let out = port::preman_config_path(ws)?;
            Ok(out)
        })
    }

    /// `loadPremanConfig`.
    #[napi(js_name = "loadPremanConfig")]
    pub fn load_preman_config(ws: String) -> napi::Result<String> {
        run(move || {
            let ws = crate::js::from_json(&ws)?;
            let out = port::load_preman_config(ws)?;
            crate::js::to_json(&out)
        })
    }

    /// `readGroupDefinition`.
    #[napi(js_name = "readGroupDefinition")]
    pub fn read_group_definition(
        dir: String,
        parent_path: Option<String>,
        kind: String,
    ) -> napi::Result<String> {
        run(move || {
            let out = port::read_group_definition(dir, parent_path, kind)?;
            crate::js::to_json(&out)
        })
    }

    /// `collectionVariablesOf`.
    #[napi(js_name = "collectionVariablesOf")]
    pub fn collection_variables_of(ancestors: String) -> napi::Result<String> {
        run(move || {
            let ancestors = crate::js::from_json(&ancestors)?;
            let out = port::collection_variables_of(ancestors)?;
            crate::js::to_json(&out)
        })
    }

    /// `findWorkspace`.
    #[napi(js_name = "findWorkspace")]
    pub fn find_workspace(start_dir: String) -> napi::Result<String> {
        run(move || {
            let out = port::find_workspace(start_dir)?;
            crate::js::to_json(&out)
        })
    }

    /// `requireWorkspace`.
    #[napi(js_name = "requireWorkspace")]
    pub fn require_workspace(start_dir: String) -> napi::Result<String> {
        run(move || {
            let out = port::require_workspace(start_dir)?;
            crate::js::to_json(&out)
        })
    }

    /// `listEnvironments`.
    #[napi(js_name = "listEnvironments")]
    pub fn list_environments(ws: String) -> napi::Result<String> {
        run(move || {
            let ws = crate::js::from_json(&ws)?;
            let out = port::list_environments(ws)?;
            crate::js::to_json(&out)
        })
    }

    /// `listEnvironmentsIn`.
    #[napi(js_name = "listEnvironmentsIn")]
    pub fn list_environments_in(dir: String) -> napi::Result<String> {
        run(move || {
            let out = port::list_environments_in(dir)?;
            crate::js::to_json(&out)
        })
    }

    /// `globalsFile`.
    #[napi(js_name = "globalsFile")]
    pub fn globals_file(ws: String) -> napi::Result<String> {
        run(move || {
            let ws = crate::js::from_json(&ws)?;
            let out = port::globals_file(ws)?;
            Ok(out)
        })
    }

    /// `loadGlobals`.
    #[napi(js_name = "loadGlobals")]
    pub fn load_globals(ws: String) -> napi::Result<String> {
        run(move || {
            let ws = crate::js::from_json(&ws)?;
            let out = port::load_globals(ws)?;
            crate::js::to_json(&out)
        })
    }

    /// `loadEnvironment`.
    #[napi(js_name = "loadEnvironment")]
    pub fn load_environment(file_path: String) -> napi::Result<String> {
        run(move || {
            let out = port::load_environment(file_path)?;
            crate::js::to_json(&out)
        })
    }

    /// `findEnvironment`.
    #[napi(js_name = "findEnvironment")]
    pub fn find_environment(ws: String, name: String) -> napi::Result<String> {
        run(move || {
            let ws = crate::js::from_json(&ws)?;
            let out = port::find_environment(ws, name)?;
            crate::js::to_json(&out)
        })
    }

    /// `existingEnvironmentName`.
    #[napi(js_name = "existingEnvironmentName")]
    pub fn existing_environment_name(
        dir: String,
        name: String,
    ) -> napi::Result<napi::bindgen_prelude::Either<String, ()>> {
        run(move || {
            let out = port::existing_environment_name(dir, name)?;
            Ok(out.map_or(
                napi::bindgen_prelude::Either::B(()),
                napi::bindgen_prelude::Either::A,
            ))
        })
    }

    /// `saveEnvironmentValues`.
    #[napi(js_name = "saveEnvironmentValues")]
    pub fn save_environment_values(file_path: String, updates: String) -> napi::Result<()> {
        run(move || {
            let updates = crate::js::from_json(&updates)?;
            port::save_environment_values(file_path, updates)?;
            Ok(())
        })
    }

    /// `setKeyedValues`.
    #[napi(js_name = "setKeyedValues")]
    pub fn set_keyed_values(
        doc: String,
        field: String,
        updates: String,
        file_path: String,
    ) -> napi::Result<()> {
        run(move || {
            let doc = crate::js::from_json(&doc)?;
            let updates = crate::js::from_json(&updates)?;
            port::set_keyed_values(doc, field, updates, file_path)?;
            Ok(())
        })
    }

    /// `resolveAuth`.
    #[napi(js_name = "resolveAuth")]
    pub fn resolve_auth(entry: String, request_auth: String) -> napi::Result<String> {
        run(move || {
            let entry = crate::js::from_json(&entry)?;
            let request_auth = crate::js::from_json(&request_auth)?;
            let out = port::resolve_auth(entry, request_auth)?;
            crate::js::to_json(&out)
        })
    }

    /// `sharedProtoRoot`.
    #[napi(js_name = "sharedProtoRoot")]
    pub fn shared_proto_root() -> napi::Result<String> {
        run(move || {
            let out = port::shared_proto_root()?;
            Ok(out)
        })
    }

    /// `linkRootFor`.
    #[napi(js_name = "linkRootFor")]
    pub fn link_root_for(
        path: String,
        shared_root: String,
    ) -> napi::Result<napi::bindgen_prelude::Either<String, ()>> {
        run(move || {
            let out = port::link_root_for(path, shared_root)?;
            Ok(out.map_or(
                napi::bindgen_prelude::Either::B(()),
                napi::bindgen_prelude::Either::A,
            ))
        })
    }

    /// `linkNameFor`.
    #[napi(js_name = "linkNameFor")]
    pub fn link_name_for(
        path: String,
        shared_root: String,
    ) -> napi::Result<napi::bindgen_prelude::Either<String, ()>> {
        run(move || {
            let out = port::link_name_for(path, shared_root)?;
            Ok(out.map_or(
                napi::bindgen_prelude::Either::B(()),
                napi::bindgen_prelude::Either::A,
            ))
        })
    }

    /// `resolveSharedPath`.
    #[napi(js_name = "resolveSharedPath")]
    pub fn resolve_shared_path(declared: String, shared_root: String) -> napi::Result<String> {
        run(move || {
            let out = port::resolve_shared_path(declared, shared_root)?;
            Ok(out)
        })
    }

    /// `declaredSharedPath`.
    #[napi(js_name = "declaredSharedPath")]
    pub fn declared_shared_path(name: String, rest: String) -> napi::Result<String> {
        run(move || {
            let out = port::declared_shared_path(name, rest)?;
            Ok(out)
        })
    }

    /// `ownCheckoutPath`.
    #[napi(js_name = "ownCheckoutPath")]
    pub fn own_checkout_path(
        declared: String,
        shared_root: String,
        repo_root: String,
    ) -> napi::Result<napi::bindgen_prelude::Either<String, ()>> {
        run(move || {
            let out = port::own_checkout_path(declared, shared_root, repo_root)?;
            Ok(out.map_or(
                napi::bindgen_prelude::Either::B(()),
                napi::bindgen_prelude::Either::A,
            ))
        })
    }

    /// `canonicalSharedPath`.
    #[napi(js_name = "canonicalSharedPath")]
    pub fn canonical_shared_path(
        path: String,
        shared_root: String,
        repo_root: Option<String>,
    ) -> napi::Result<napi::bindgen_prelude::Either<String, ()>> {
        run(move || {
            let out = port::canonical_shared_path(path, shared_root, repo_root)?;
            Ok(out.map_or(
                napi::bindgen_prelude::Either::B(()),
                napi::bindgen_prelude::Either::A,
            ))
        })
    }

    /// `repoRootFor`.
    #[napi(js_name = "repoRootFor")]
    pub fn repo_root_for(path: String) -> napi::Result<napi::bindgen_prelude::Either<String, ()>> {
        run(move || {
            let out = port::repo_root_for(path)?;
            Ok(out.map_or(
                napi::bindgen_prelude::Either::B(()),
                napi::bindgen_prelude::Either::A,
            ))
        })
    }

    /// `readSharedLink`.
    #[napi(js_name = "readSharedLink")]
    pub fn read_shared_link(shared_root: String, name: String) -> napi::Result<String> {
        run(move || {
            let out = port::read_shared_link(shared_root, name)?;
            crate::js::to_json(&out)
        })
    }

    /// `listSharedLinks`.
    #[napi(js_name = "listSharedLinks")]
    pub fn list_shared_links(shared_root: String) -> napi::Result<String> {
        run(move || {
            let out = port::list_shared_links(shared_root)?;
            crate::js::to_json(&out)
        })
    }

    /// `writeSharedLink`.
    #[napi(js_name = "writeSharedLink")]
    pub fn write_shared_link(
        shared_root: String,
        name: String,
        target: String,
        options: String,
    ) -> napi::Result<String> {
        run(move || {
            let options = crate::js::from_json(&options)?;
            let out = port::write_shared_link(shared_root, name, target, options)?;
            crate::js::to_json(&out)
        })
    }

    /// `linkNameForRepo`.
    #[napi(js_name = "linkNameForRepo")]
    pub fn link_name_for_repo(repo_root: String) -> napi::Result<String> {
        run(move || {
            let out = port::link_name_for_repo(repo_root)?;
            Ok(out)
        })
    }

    /// `nodeIdFor`.
    #[napi(js_name = "nodeIdFor")]
    pub fn node_id_for(root: String, absolute: String) -> napi::Result<String> {
        run(move || {
            let out = port::node_id_for(root, absolute)?;
            Ok(out)
        })
    }

    /// `pathForPersonalId`.
    #[napi(js_name = "pathForPersonalId")]
    pub fn path_for_personal_id(
        root: String,
        id: String,
    ) -> napi::Result<napi::bindgen_prelude::Either<String, ()>> {
        run(move || {
            let out = port::path_for_personal_id(root, id)?;
            Ok(out.map_or(
                napi::bindgen_prelude::Either::B(()),
                napi::bindgen_prelude::Either::A,
            ))
        })
    }

    /// `personalDirFor`.
    #[napi(js_name = "personalDirFor")]
    pub fn personal_dir_for(root: String) -> napi::Result<String> {
        run(move || {
            let out = port::personal_dir_for(root)?;
            Ok(out)
        })
    }

    /// `personalEnvironmentsDirFor`.
    #[napi(js_name = "personalEnvironmentsDirFor")]
    pub fn personal_environments_dir_for(root: String) -> napi::Result<String> {
        run(move || {
            let out = port::personal_environments_dir_for(root)?;
            Ok(out)
        })
    }

    /// `sanitiseSegment`.
    #[napi(js_name = "sanitiseSegment")]
    pub fn sanitise_segment(name: String) -> napi::Result<String> {
        run(move || {
            let out = port::sanitise_segment(name)?;
            Ok(out)
        })
    }

    /// `resolveCollision`.
    #[napi(js_name = "resolveCollision")]
    pub fn resolve_collision(dir: String, base: String, suffix: String) -> napi::Result<String> {
        run(move || {
            let out = port::resolve_collision(dir, base, suffix)?;
            Ok(out)
        })
    }

    /// `requestPathFor`.
    #[napi(js_name = "requestPathFor")]
    pub fn request_path_for(dir: String, name: String) -> napi::Result<String> {
        run(move || {
            let out = port::request_path_for(dir, name)?;
            Ok(out)
        })
    }

    /// `groupPathFor`.
    #[napi(js_name = "groupPathFor")]
    pub fn group_path_for(dir: String, name: String) -> napi::Result<String> {
        run(move || {
            let out = port::group_path_for(dir, name)?;
            Ok(out)
        })
    }

    /// `environmentPathFor`.
    #[napi(js_name = "environmentPathFor")]
    pub fn environment_path_for(dir: String, name: String) -> napi::Result<String> {
        run(move || {
            let out = port::environment_path_for(dir, name)?;
            Ok(out)
        })
    }

    /// `definitionPathFor`.
    #[napi(js_name = "definitionPathFor")]
    pub fn definition_path_for(dir: String) -> napi::Result<String> {
        run(move || {
            let out = port::definition_path_for(dir)?;
            Ok(out)
        })
    }

    /// `collectionsDirFor`.
    #[napi(js_name = "collectionsDirFor")]
    pub fn collections_dir_for(root: String) -> napi::Result<String> {
        run(move || {
            let out = port::collections_dir_for(root)?;
            Ok(out)
        })
    }

    /// `collectionDirOf`.
    #[napi(js_name = "collectionDirOf")]
    pub fn collection_dir_of(
        root: String,
        path: String,
    ) -> napi::Result<napi::bindgen_prelude::Either<String, ()>> {
        run(move || {
            let out = port::collection_dir_of(root, path)?;
            Ok(out.map_or(
                napi::bindgen_prelude::Either::B(()),
                napi::bindgen_prelude::Either::A,
            ))
        })
    }

    /// `environmentsDirFor`.
    #[napi(js_name = "environmentsDirFor")]
    pub fn environments_dir_for(root: String) -> napi::Result<String> {
        run(move || {
            let out = port::environments_dir_for(root)?;
            Ok(out)
        })
    }

    /// `nextOrder`.
    #[napi(js_name = "nextOrder")]
    pub fn next_order(existing: String) -> napi::Result<f64> {
        run(move || {
            let existing = crate::js::from_json(&existing)?;
            let out = port::next_order(existing)?;
            Ok(out)
        })
    }

    /// `parseRequestDocument`.
    #[napi(js_name = "parseRequestDocument")]
    pub fn parse_request_document(raw: String, entry: String) -> napi::Result<String> {
        run(move || {
            let raw = crate::js::from_json(&raw)?;
            let entry = crate::js::from_json(&entry)?;
            let out = port::parse_request_document(raw, entry)?;
            crate::js::to_json(&out)
        })
    }

    /// `parseRequestFile`.
    #[napi(js_name = "parseRequestFile")]
    pub fn parse_request_file(entry: String) -> napi::Result<String> {
        run(move || {
            let entry = crate::js::from_json(&entry)?;
            let out = port::parse_request_file(entry)?;
            crate::js::to_json(&out)
        })
    }

    /// `resolveDeclaredSpec`.
    #[napi(js_name = "resolveDeclaredSpec")]
    pub fn resolve_declared_spec(
        declared: String,
        shared_root: String,
        repo_root: Option<String>,
    ) -> napi::Result<String> {
        run(move || {
            let out = port::resolve_declared_spec(declared, shared_root, repo_root)?;
            crate::js::to_json(&out)
        })
    }

    /// `deriveIncludeDirs`.
    #[napi(js_name = "deriveIncludeDirs")]
    pub fn derive_include_dirs(
        spec_paths: Vec<String>,
        root: String,
        shared_root: Option<String>,
        repo_root: Option<String>,
    ) -> napi::Result<Vec<String>> {
        run(move || {
            let out = port::derive_include_dirs(spec_paths, root, shared_root, repo_root)?;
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

    /// `writeFileAtomic` over the binary wire.
    #[napi(js_name = "writeFileAtomicWire")]
    pub fn write_file_atomic_wire() -> napi::Result<f64> {
        wire_io(|r, _w| {
            let file: String = r.string16()?;
            let contents: String = r.string16()?;
            let () = port::write_file_atomic(file, contents)?;
            Ok(())
        })
    }

    /// `bundledProtoRoot` over the binary wire.
    #[napi(js_name = "bundledProtoRootWire")]
    pub fn bundled_proto_root_wire() -> napi::Result<f64> {
        wire_io(|_r, w| {
            let out = &port::bundled_proto_root()?;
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

    /// `withBundledProtoRoot` over the binary wire.
    #[napi(js_name = "withBundledProtoRootWire")]
    pub fn with_bundled_proto_root_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let dirs: Vec<String> = r.list(|r| r.string16())?;
            let out = &port::with_bundled_proto_root(dirs)?;
            w.tag(1);
            w.count(out.len());
            for x0 in out.iter() {
                w.string16(x0);
            }
            Ok(())
        })
    }

    static S_AUTH_TYPE_OF_0: wire::Schema = wire::Schema::Dyn;

    /// `authTypeOf` over the binary wire.
    #[napi(js_name = "authTypeOfWire")]
    pub fn auth_type_of_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let raw: serde_json::Value = wire::read_value(r, &S_AUTH_TYPE_OF_0)?;
            let out = &port::auth_type_of(raw)?;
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

    static S_READ_REQUEST_HEADER_OUT: wire::Schema = wire::Schema::Obj(&[
        ("name", wire::Schema::Str16),
        ("kind", wire::Schema::Str16),
        ("order", wire::Schema::OptJs(&wire::Schema::Num)),
        ("label", wire::Schema::OptJs(&wire::Schema::Str16)),
        ("auth", wire::Schema::OptJs(&wire::Schema::Str16)),
    ]);

    /// `readRequestHeader` over the binary wire.
    #[napi(js_name = "readRequestHeaderWire")]
    pub fn read_request_header_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let file_path: String = r.string16()?;
            let out = &port::read_request_header(file_path)?;
            wire::write_value(w, out, &S_READ_REQUEST_HEADER_OUT)?;
            Ok(())
        })
    }

    static S_COMPARE_ORDER_THEN_NAME_0: wire::Schema = wire::Schema::Dyn;
    static S_COMPARE_ORDER_THEN_NAME_1: wire::Schema = wire::Schema::Dyn;

    /// `compareOrderThenName` over the binary wire.
    #[napi(js_name = "compareOrderThenNameWire")]
    pub fn compare_order_then_name_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let a: serde_json::Value = wire::read_value(r, &S_COMPARE_ORDER_THEN_NAME_0)?;
            let b: serde_json::Value = wire::read_value(r, &S_COMPARE_ORDER_THEN_NAME_1)?;
            let out = &port::compare_order_then_name(a, b)?;
            w.f64(*out);
            Ok(())
        })
    }

    static S_LIST_REQUESTS_0: wire::Schema = wire::Schema::Dyn;
    static S_LIST_REQUESTS_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
        ("filePath", wire::Schema::Str16),
        ("file", wire::Schema::Str16),
        ("name", wire::Schema::Str16),
        ("kind", wire::Schema::Str16),
        ("order", wire::Schema::OptJs(&wire::Schema::Num)),
        ("collection", wire::Schema::Str16),
        ("folders", wire::Schema::List(&wire::Schema::Str16)),
        ("path", wire::Schema::Str16),
        (
            "ancestors",
            wire::Schema::List(&wire::Schema::Obj(&[
                ("path", wire::Schema::Str16),
                ("name", wire::Schema::Str16),
                ("kind", wire::Schema::Dyn),
                ("order", wire::Schema::OptJs(&wire::Schema::Num)),
                ("scripts", wire::Schema::List(&wire::Schema::Dyn)),
                ("auth", wire::Schema::Dyn),
                ("variables", wire::Schema::Dyn),
                ("filePath", wire::Schema::OptJs(&wire::Schema::Str16)),
            ])),
        ),
        ("label", wire::Schema::OptJs(&wire::Schema::Str16)),
    ]));

    /// `listRequests` over the binary wire.
    #[napi(js_name = "listRequestsWire")]
    pub fn list_requests_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let ws: serde_json::Value = wire::read_value(r, &S_LIST_REQUESTS_0)?;
            let out = &port::list_requests(ws)?;
            w.tag(1);
            w.count(out.len());
            for x0 in out.iter() {
                wire::write_value(w, x0, S_LIST_REQUESTS_OUT.inner())?;
            }
            Ok(())
        })
    }

    static S_LIST_GROUPS_0: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
        ("filePath", wire::Schema::Str16),
        ("file", wire::Schema::Str16),
        ("name", wire::Schema::Str16),
        ("kind", wire::Schema::Str16),
        ("order", wire::Schema::OptJs(&wire::Schema::Num)),
        ("collection", wire::Schema::Str16),
        ("folders", wire::Schema::List(&wire::Schema::Str16)),
        ("path", wire::Schema::Str16),
        (
            "ancestors",
            wire::Schema::List(&wire::Schema::Obj(&[
                ("path", wire::Schema::Str16),
                ("name", wire::Schema::Str16),
                ("kind", wire::Schema::Dyn),
                ("order", wire::Schema::OptJs(&wire::Schema::Num)),
                ("scripts", wire::Schema::List(&wire::Schema::Dyn)),
                ("auth", wire::Schema::Dyn),
                ("variables", wire::Schema::Dyn),
                ("filePath", wire::Schema::OptJs(&wire::Schema::Str16)),
            ])),
        ),
        ("label", wire::Schema::OptJs(&wire::Schema::Str16)),
    ]));
    static S_LIST_GROUPS_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
        ("path", wire::Schema::Str16),
        ("name", wire::Schema::Str16),
        ("kind", wire::Schema::Str16),
        (
            "definition",
            wire::Schema::Obj(&[
                ("path", wire::Schema::Str16),
                ("name", wire::Schema::Str16),
                ("kind", wire::Schema::Str16),
                ("order", wire::Schema::OptJs(&wire::Schema::Num)),
                ("scripts", wire::Schema::List(&wire::Schema::Dyn)),
                ("auth", wire::Schema::Dyn),
                ("variables", wire::Schema::Map16(&wire::Schema::Dyn)),
                ("filePath", wire::Schema::OptJs(&wire::Schema::Str16)),
            ]),
        ),
        (
            "requests",
            wire::Schema::List(&wire::Schema::Obj(&[
                ("filePath", wire::Schema::Str16),
                ("file", wire::Schema::Str16),
                ("name", wire::Schema::Str16),
                ("kind", wire::Schema::Str16),
                ("order", wire::Schema::OptJs(&wire::Schema::Num)),
                ("collection", wire::Schema::Str16),
                ("folders", wire::Schema::List(&wire::Schema::Dyn)),
                ("path", wire::Schema::Str16),
                ("ancestors", wire::Schema::List(&wire::Schema::Dyn)),
                ("label", wire::Schema::OptJs(&wire::Schema::Str16)),
            ])),
        ),
    ]));

    /// `listGroups` over the binary wire.
    #[napi(js_name = "listGroupsWire")]
    pub fn list_groups_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let requests: Vec<serde_json::Value> =
                r.list(|r| wire::read_value(r, S_LIST_GROUPS_0.inner()))?;
            let out = &port::list_groups(requests)?;
            w.tag(1);
            w.count(out.len());
            for x0 in out.iter() {
                wire::write_value(w, x0, S_LIST_GROUPS_OUT.inner())?;
            }
            Ok(())
        })
    }

    static S_RESOLVE_REQUEST_0: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
        ("filePath", wire::Schema::Str16),
        ("file", wire::Schema::Str16),
        ("name", wire::Schema::Str16),
        ("kind", wire::Schema::Str16),
        ("order", wire::Schema::OptJs(&wire::Schema::Num)),
        ("collection", wire::Schema::Str16),
        ("folders", wire::Schema::List(&wire::Schema::Str16)),
        ("path", wire::Schema::Str16),
        (
            "ancestors",
            wire::Schema::List(&wire::Schema::Obj(&[
                ("path", wire::Schema::Str16),
                ("name", wire::Schema::Str16),
                ("kind", wire::Schema::Dyn),
                ("order", wire::Schema::OptJs(&wire::Schema::Num)),
                ("scripts", wire::Schema::List(&wire::Schema::Dyn)),
                ("auth", wire::Schema::Dyn),
                ("variables", wire::Schema::Dyn),
                ("filePath", wire::Schema::OptJs(&wire::Schema::Str16)),
            ])),
        ),
        ("label", wire::Schema::OptJs(&wire::Schema::Str16)),
    ]));
    static S_RESOLVE_REQUEST_OUT: wire::Schema = wire::Schema::Obj(&[
        (
            "match",
            wire::Schema::OptJs(&wire::Schema::Obj(&[
                ("filePath", wire::Schema::Str16),
                ("file", wire::Schema::Str16),
                ("name", wire::Schema::Str16),
                ("kind", wire::Schema::Str16),
                ("order", wire::Schema::OptJs(&wire::Schema::Num)),
                ("collection", wire::Schema::Str16),
                ("folders", wire::Schema::List(&wire::Schema::Str16)),
                ("path", wire::Schema::Str16),
                ("ancestors", wire::Schema::List(&wire::Schema::Dyn)),
                ("label", wire::Schema::OptJs(&wire::Schema::Str16)),
            ])),
        ),
        (
            "candidates",
            wire::Schema::List(&wire::Schema::Obj(&[
                ("filePath", wire::Schema::Str16),
                ("file", wire::Schema::Str16),
                ("name", wire::Schema::Str16),
                ("kind", wire::Schema::Str16),
                ("order", wire::Schema::OptJs(&wire::Schema::Num)),
                ("collection", wire::Schema::Str16),
                ("folders", wire::Schema::List(&wire::Schema::Str16)),
                ("path", wire::Schema::Str16),
                ("ancestors", wire::Schema::List(&wire::Schema::Dyn)),
                ("label", wire::Schema::OptJs(&wire::Schema::Str16)),
            ])),
        ),
    ]);

    /// `resolveRequest` over the binary wire.
    #[napi(js_name = "resolveRequestWire")]
    pub fn resolve_request_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let requests: Vec<serde_json::Value> =
                r.list(|r| wire::read_value(r, S_RESOLVE_REQUEST_0.inner()))?;
            let selector: String = r.string16()?;
            let out = &port::resolve_request(requests, selector)?;
            wire::write_value(w, out, &S_RESOLVE_REQUEST_OUT)?;
            Ok(())
        })
    }

    static S_TARGET_PATH_0: wire::Schema = wire::Schema::Dyn;

    /// `targetPath` over the binary wire.
    #[napi(js_name = "targetPathWire")]
    pub fn target_path_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let target: serde_json::Value = wire::read_value(r, &S_TARGET_PATH_0)?;
            let out = &port::target_path(target)?;
            w.string16(out);
            Ok(())
        })
    }

    static S_TARGET_LABEL_0: wire::Schema = wire::Schema::Dyn;

    /// `targetLabel` over the binary wire.
    #[napi(js_name = "targetLabelWire")]
    pub fn target_label_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let target: serde_json::Value = wire::read_value(r, &S_TARGET_LABEL_0)?;
            let out = &port::target_label(target)?;
            w.string16(out);
            Ok(())
        })
    }

    static S_TARGET_LABELS_0: wire::Schema = wire::Schema::List(&wire::Schema::Dyn);

    /// `targetLabels` over the binary wire.
    #[napi(js_name = "targetLabelsWire")]
    pub fn target_labels_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let targets: Vec<serde_json::Value> =
                r.list(|r| wire::read_value(r, S_TARGET_LABELS_0.inner()))?;
            let out = &port::target_labels(targets)?;
            w.tag(1);
            w.count(out.len());
            for x0 in out.iter() {
                w.string16(x0);
            }
            Ok(())
        })
    }

    static S_RESOLVE_SELECTOR_0: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
        ("filePath", wire::Schema::Str16),
        ("file", wire::Schema::Str16),
        ("name", wire::Schema::Str16),
        ("kind", wire::Schema::Str16),
        ("order", wire::Schema::OptJs(&wire::Schema::Num)),
        ("collection", wire::Schema::Str16),
        ("folders", wire::Schema::List(&wire::Schema::Str16)),
        ("path", wire::Schema::Str16),
        (
            "ancestors",
            wire::Schema::List(&wire::Schema::Obj(&[
                ("path", wire::Schema::Str16),
                ("name", wire::Schema::Str16),
                ("kind", wire::Schema::Dyn),
                ("order", wire::Schema::OptJs(&wire::Schema::Num)),
                ("scripts", wire::Schema::List(&wire::Schema::Dyn)),
                ("auth", wire::Schema::Dyn),
                ("variables", wire::Schema::Dyn),
                ("filePath", wire::Schema::OptJs(&wire::Schema::Str16)),
            ])),
        ),
        ("label", wire::Schema::OptJs(&wire::Schema::Str16)),
    ]));
    static S_RESOLVE_SELECTOR_OUT: wire::Schema = wire::Schema::Obj(&[
        ("target", wire::Schema::Dyn),
        ("candidates", wire::Schema::List(&wire::Schema::Dyn)),
    ]);

    /// `resolveSelector` over the binary wire.
    #[napi(js_name = "resolveSelectorWire")]
    pub fn resolve_selector_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let requests: Vec<serde_json::Value> =
                r.list(|r| wire::read_value(r, S_RESOLVE_SELECTOR_0.inner()))?;
            let selector: String = r.string16()?;
            let out = &port::resolve_selector(requests, selector)?;
            wire::write_value(w, out, &S_RESOLVE_SELECTOR_OUT)?;
            Ok(())
        })
    }

    static S_PREMAN_CONFIG_PATH_0: wire::Schema = wire::Schema::Dyn;

    /// `premanConfigPath` over the binary wire.
    #[napi(js_name = "premanConfigPathWire")]
    pub fn preman_config_path_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let ws: serde_json::Value = wire::read_value(r, &S_PREMAN_CONFIG_PATH_0)?;
            let out = &port::preman_config_path(ws)?;
            w.string16(out);
            Ok(())
        })
    }

    static S_LOAD_PREMAN_CONFIG_0: wire::Schema = wire::Schema::Dyn;
    static S_LOAD_PREMAN_CONFIG_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Obj(&[
        (
            "tls",
            wire::Schema::Obj(&[
                ("extraCaCerts", wire::Schema::OptJs(&wire::Schema::Str16)),
                ("clientCert", wire::Schema::OptJs(&wire::Schema::Str16)),
                ("clientKey", wire::Schema::OptJs(&wire::Schema::Str16)),
                (
                    "clientPassphrase",
                    wire::Schema::OptJs(&wire::Schema::Str16),
                ),
                ("insecure", wire::Schema::OptJs(&wire::Schema::Bool)),
            ]),
        ),
        ("safeEval", wire::Schema::Bool),
        ("baseDir", wire::Schema::Str16),
    ]));

    /// `loadPremanConfig` over the binary wire.
    #[napi(js_name = "loadPremanConfigWire")]
    pub fn load_preman_config_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let ws: serde_json::Value = wire::read_value(r, &S_LOAD_PREMAN_CONFIG_0)?;
            let out = &port::load_preman_config(ws)?;
            match out {
                Some(x0) => {
                    w.tag(1);
                    wire::write_value(w, x0, S_LOAD_PREMAN_CONFIG_OUT.inner())?;
                }
                None => w.tag(0),
            }
            Ok(())
        })
    }

    static S_READ_GROUP_DEFINITION_OUT: wire::Schema = wire::Schema::Obj(&[
        ("path", wire::Schema::Str16),
        ("name", wire::Schema::Str16),
        ("kind", wire::Schema::Str16),
        ("order", wire::Schema::OptJs(&wire::Schema::Num)),
        ("scripts", wire::Schema::List(&wire::Schema::Dyn)),
        ("auth", wire::Schema::Dyn),
        ("variables", wire::Schema::Map16(&wire::Schema::Str16)),
        ("filePath", wire::Schema::OptJs(&wire::Schema::Str16)),
    ]);

    /// `readGroupDefinition` over the binary wire.
    #[napi(js_name = "readGroupDefinitionWire")]
    pub fn read_group_definition_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let dir: String = r.string16()?;
            let parent_path: Option<String> = r.opt_js(|r| r.string16())?;
            let kind: String = r.string16()?;
            let out = &port::read_group_definition(dir, parent_path, kind)?;
            wire::write_value(w, out, &S_READ_GROUP_DEFINITION_OUT)?;
            Ok(())
        })
    }

    static S_COLLECTION_VARIABLES_OF_0: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
        ("path", wire::Schema::Str16),
        ("name", wire::Schema::Str16),
        ("kind", wire::Schema::Str16),
        ("order", wire::Schema::OptJs(&wire::Schema::Num)),
        ("scripts", wire::Schema::List(&wire::Schema::Dyn)),
        ("auth", wire::Schema::Dyn),
        ("variables", wire::Schema::Map16(&wire::Schema::Str16)),
        ("filePath", wire::Schema::OptJs(&wire::Schema::Str16)),
    ]));
    static S_COLLECTION_VARIABLES_OF_OUT: wire::Schema = wire::Schema::Map16(&wire::Schema::Str16);

    /// `collectionVariablesOf` over the binary wire.
    #[napi(js_name = "collectionVariablesOfWire")]
    pub fn collection_variables_of_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let ancestors: Vec<serde_json::Value> =
                r.list(|r| wire::read_value(r, S_COLLECTION_VARIABLES_OF_0.inner()))?;
            let out = &port::collection_variables_of(ancestors)?;
            wire::write_value(w, out, &S_COLLECTION_VARIABLES_OF_OUT)?;
            Ok(())
        })
    }

    static S_FIND_WORKSPACE_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Obj(&[
        ("root", wire::Schema::Str16),
        ("resourcesPath", wire::Schema::OptJs(&wire::Schema::Str16)),
        ("postmanDir", wire::Schema::Str16),
    ]));

    /// `findWorkspace` over the binary wire.
    #[napi(js_name = "findWorkspaceWire")]
    pub fn find_workspace_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let start_dir: String = r.string16()?;
            let out = &port::find_workspace(start_dir)?;
            match out {
                Some(x0) => {
                    w.tag(1);
                    wire::write_value(w, x0, S_FIND_WORKSPACE_OUT.inner())?;
                }
                None => w.tag(2),
            }
            Ok(())
        })
    }

    static S_REQUIRE_WORKSPACE_OUT: wire::Schema = wire::Schema::Obj(&[
        ("root", wire::Schema::Str16),
        ("resourcesPath", wire::Schema::OptJs(&wire::Schema::Str16)),
        ("postmanDir", wire::Schema::Str16),
    ]);

    /// `requireWorkspace` over the binary wire.
    #[napi(js_name = "requireWorkspaceWire")]
    pub fn require_workspace_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let start_dir: String = r.string16()?;
            let out = &port::require_workspace(start_dir)?;
            wire::write_value(w, out, &S_REQUIRE_WORKSPACE_OUT)?;
            Ok(())
        })
    }

    static S_LIST_ENVIRONMENTS_0: wire::Schema = wire::Schema::Dyn;
    static S_LIST_ENVIRONMENTS_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
        ("filePath", wire::Schema::Str16),
        ("name", wire::Schema::Str16),
        ("values", wire::Schema::Map16(&wire::Schema::Str16)),
        ("personal", wire::Schema::OptJs(&wire::Schema::Bool)),
    ]));

    /// `listEnvironments` over the binary wire.
    #[napi(js_name = "listEnvironmentsWire")]
    pub fn list_environments_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let ws: serde_json::Value = wire::read_value(r, &S_LIST_ENVIRONMENTS_0)?;
            let out = &port::list_environments(ws)?;
            w.tag(1);
            w.count(out.len());
            for x0 in out.iter() {
                wire::write_value(w, x0, S_LIST_ENVIRONMENTS_OUT.inner())?;
            }
            Ok(())
        })
    }

    static S_LIST_ENVIRONMENTS_IN_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
        ("filePath", wire::Schema::Str16),
        ("name", wire::Schema::Str16),
        ("values", wire::Schema::Map16(&wire::Schema::Str16)),
        ("personal", wire::Schema::OptJs(&wire::Schema::Bool)),
    ]));

    /// `listEnvironmentsIn` over the binary wire.
    #[napi(js_name = "listEnvironmentsInWire")]
    pub fn list_environments_in_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let dir: String = r.string16()?;
            let out = &port::list_environments_in(dir)?;
            w.tag(1);
            w.count(out.len());
            for x0 in out.iter() {
                wire::write_value(w, x0, S_LIST_ENVIRONMENTS_IN_OUT.inner())?;
            }
            Ok(())
        })
    }

    static S_GLOBALS_FILE_0: wire::Schema = wire::Schema::Dyn;

    /// `globalsFile` over the binary wire.
    #[napi(js_name = "globalsFileWire")]
    pub fn globals_file_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let ws: serde_json::Value = wire::read_value(r, &S_GLOBALS_FILE_0)?;
            let out = &port::globals_file(ws)?;
            w.string16(out);
            Ok(())
        })
    }

    static S_LOAD_GLOBALS_0: wire::Schema = wire::Schema::Dyn;
    static S_LOAD_GLOBALS_OUT: wire::Schema = wire::Schema::Map16(&wire::Schema::Str16);

    /// `loadGlobals` over the binary wire.
    #[napi(js_name = "loadGlobalsWire")]
    pub fn load_globals_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let ws: serde_json::Value = wire::read_value(r, &S_LOAD_GLOBALS_0)?;
            let out = &port::load_globals(ws)?;
            wire::write_value(w, out, &S_LOAD_GLOBALS_OUT)?;
            Ok(())
        })
    }

    static S_LOAD_ENVIRONMENT_OUT: wire::Schema = wire::Schema::Obj(&[
        ("filePath", wire::Schema::Str16),
        ("name", wire::Schema::Str16),
        ("values", wire::Schema::Map16(&wire::Schema::Str16)),
        ("personal", wire::Schema::OptJs(&wire::Schema::Bool)),
    ]);

    /// `loadEnvironment` over the binary wire.
    #[napi(js_name = "loadEnvironmentWire")]
    pub fn load_environment_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let file_path: String = r.string16()?;
            let out = &port::load_environment(file_path)?;
            wire::write_value(w, out, &S_LOAD_ENVIRONMENT_OUT)?;
            Ok(())
        })
    }

    static S_FIND_ENVIRONMENT_0: wire::Schema = wire::Schema::Dyn;
    static S_FIND_ENVIRONMENT_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Obj(&[
        ("filePath", wire::Schema::Str16),
        ("name", wire::Schema::Str16),
        ("values", wire::Schema::Map16(&wire::Schema::Str16)),
        ("personal", wire::Schema::OptJs(&wire::Schema::Bool)),
    ]));

    /// `findEnvironment` over the binary wire.
    #[napi(js_name = "findEnvironmentWire")]
    pub fn find_environment_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let ws: serde_json::Value = wire::read_value(r, &S_FIND_ENVIRONMENT_0)?;
            let name: String = r.string16()?;
            let out = &port::find_environment(ws, name)?;
            match out {
                Some(x0) => {
                    w.tag(1);
                    wire::write_value(w, x0, S_FIND_ENVIRONMENT_OUT.inner())?;
                }
                None => w.tag(0),
            }
            Ok(())
        })
    }

    /// `existingEnvironmentName` over the binary wire.
    #[napi(js_name = "existingEnvironmentNameWire")]
    pub fn existing_environment_name_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let dir: String = r.string16()?;
            let name: String = r.string16()?;
            let out = &port::existing_environment_name(dir, name)?;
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

    static S_SAVE_ENVIRONMENT_VALUES_1: wire::Schema = wire::Schema::Dyn;

    /// `saveEnvironmentValues` over the binary wire.
    #[napi(js_name = "saveEnvironmentValuesWire")]
    pub fn save_environment_values_wire() -> napi::Result<f64> {
        wire_io(|r, _w| {
            let file_path: String = r.string16()?;
            let updates: serde_json::Value = wire::read_value(r, &S_SAVE_ENVIRONMENT_VALUES_1)?;
            let () = port::save_environment_values(file_path, updates)?;
            Ok(())
        })
    }

    static S_RESOLVE_AUTH_0: wire::Schema = wire::Schema::Dyn;
    static S_RESOLVE_AUTH_1: wire::Schema = wire::Schema::Dyn;
    static S_RESOLVE_AUTH_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Obj(&[
        ("auth", wire::Schema::Dyn),
        (
            "origin",
            wire::Schema::Obj(&[
                ("level", wire::Schema::Str16),
                ("label", wire::Schema::Str16),
            ]),
        ),
    ]));

    /// `resolveAuth` over the binary wire.
    #[napi(js_name = "resolveAuthWire")]
    pub fn resolve_auth_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let entry: serde_json::Value = wire::read_value(r, &S_RESOLVE_AUTH_0)?;
            let request_auth: serde_json::Value = wire::read_value(r, &S_RESOLVE_AUTH_1)?;
            let out = &port::resolve_auth(entry, request_auth)?;
            match out {
                Some(x0) => {
                    w.tag(1);
                    wire::write_value(w, x0, S_RESOLVE_AUTH_OUT.inner())?;
                }
                None => w.tag(0),
            }
            Ok(())
        })
    }

    /// `sharedProtoRoot` over the binary wire.
    #[napi(js_name = "sharedProtoRootWire")]
    pub fn shared_proto_root_wire() -> napi::Result<f64> {
        wire_io(|_r, w| {
            let out = &port::shared_proto_root()?;
            w.string16(out);
            Ok(())
        })
    }

    /// `linkRootFor` over the binary wire.
    #[napi(js_name = "linkRootForWire")]
    pub fn link_root_for_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let path: String = r.string16()?;
            let shared_root: String = r.string16()?;
            let out = &port::link_root_for(path, shared_root)?;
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

    /// `linkNameFor` over the binary wire.
    #[napi(js_name = "linkNameForWire")]
    pub fn link_name_for_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let path: String = r.string16()?;
            let shared_root: String = r.string16()?;
            let out = &port::link_name_for(path, shared_root)?;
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

    /// `resolveSharedPath` over the binary wire.
    #[napi(js_name = "resolveSharedPathWire")]
    pub fn resolve_shared_path_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let declared: String = r.string16()?;
            let shared_root: String = r.string16()?;
            let out = &port::resolve_shared_path(declared, shared_root)?;
            w.string16(out);
            Ok(())
        })
    }

    /// `declaredSharedPath` over the binary wire.
    #[napi(js_name = "declaredSharedPathWire")]
    pub fn declared_shared_path_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let name: String = r.string16()?;
            let rest: String = r.string16()?;
            let out = &port::declared_shared_path(name, rest)?;
            w.string16(out);
            Ok(())
        })
    }

    /// `ownCheckoutPath` over the binary wire.
    #[napi(js_name = "ownCheckoutPathWire")]
    pub fn own_checkout_path_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let declared: String = r.string16()?;
            let shared_root: String = r.string16()?;
            let repo_root: String = r.string16()?;
            let out = &port::own_checkout_path(declared, shared_root, repo_root)?;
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

    /// `canonicalSharedPath` over the binary wire.
    #[napi(js_name = "canonicalSharedPathWire")]
    pub fn canonical_shared_path_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let path: String = r.string16()?;
            let shared_root: String = r.string16()?;
            let repo_root: Option<String> = r.opt_js(|r| r.string16())?;
            let out = &port::canonical_shared_path(path, shared_root, repo_root)?;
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

    /// `repoRootFor` over the binary wire.
    #[napi(js_name = "repoRootForWire")]
    pub fn repo_root_for_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let path: String = r.string16()?;
            let out = &port::repo_root_for(path)?;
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

    static S_READ_SHARED_LINK_OUT: wire::Schema = wire::Schema::OptJs(&wire::Schema::Obj(&[
        ("name", wire::Schema::Str16),
        ("target", wire::Schema::OptJs(&wire::Schema::Str16)),
        ("resolves", wire::Schema::Bool),
    ]));

    /// `readSharedLink` over the binary wire.
    #[napi(js_name = "readSharedLinkWire")]
    pub fn read_shared_link_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let shared_root: String = r.string16()?;
            let name: String = r.string16()?;
            let out = &port::read_shared_link(shared_root, name)?;
            match out {
                Some(x0) => {
                    w.tag(1);
                    wire::write_value(w, x0, S_READ_SHARED_LINK_OUT.inner())?;
                }
                None => w.tag(0),
            }
            Ok(())
        })
    }

    static S_LIST_SHARED_LINKS_OUT: wire::Schema = wire::Schema::List(&wire::Schema::Obj(&[
        ("name", wire::Schema::Str16),
        ("target", wire::Schema::OptJs(&wire::Schema::Str16)),
        ("resolves", wire::Schema::Bool),
    ]));

    /// `listSharedLinks` over the binary wire.
    #[napi(js_name = "listSharedLinksWire")]
    pub fn list_shared_links_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let shared_root: String = r.string16()?;
            let out = &port::list_shared_links(shared_root)?;
            w.tag(1);
            w.count(out.len());
            for x0 in out.iter() {
                wire::write_value(w, x0, S_LIST_SHARED_LINKS_OUT.inner())?;
            }
            Ok(())
        })
    }

    static S_WRITE_SHARED_LINK_OUT: wire::Schema = wire::Schema::Obj(&[
        ("name", wire::Schema::Str16),
        ("target", wire::Schema::OptJs(&wire::Schema::Str16)),
        ("resolves", wire::Schema::Bool),
    ]);

    /// `writeSharedLink` over the binary wire.
    #[napi(js_name = "writeSharedLinkWire")]
    pub fn write_shared_link_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let shared_root: String = r.string16()?;
            let name: String = r.string16()?;
            let target: String = r.string16()?;
            let options: Option<serde_json::Value> = wire::read_dyn_opt(r)?;
            let out = &port::write_shared_link(shared_root, name, target, options)?;
            wire::write_value(w, out, &S_WRITE_SHARED_LINK_OUT)?;
            Ok(())
        })
    }

    /// `linkNameForRepo` over the binary wire.
    #[napi(js_name = "linkNameForRepoWire")]
    pub fn link_name_for_repo_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let repo_root: String = r.string16()?;
            let out = &port::link_name_for_repo(repo_root)?;
            w.string16(out);
            Ok(())
        })
    }

    /// `nodeIdFor` over the binary wire.
    #[napi(js_name = "nodeIdForWire")]
    pub fn node_id_for_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let root: String = r.string16()?;
            let absolute: String = r.string16()?;
            let out = &port::node_id_for(root, absolute)?;
            w.string16(out);
            Ok(())
        })
    }

    /// `pathForPersonalId` over the binary wire.
    #[napi(js_name = "pathForPersonalIdWire")]
    pub fn path_for_personal_id_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let root: String = r.string16()?;
            let id: String = r.string16()?;
            let out = &port::path_for_personal_id(root, id)?;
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

    /// `personalDirFor` over the binary wire.
    #[napi(js_name = "personalDirForWire")]
    pub fn personal_dir_for_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let root: String = r.string16()?;
            let out = &port::personal_dir_for(root)?;
            w.string16(out);
            Ok(())
        })
    }

    /// `personalEnvironmentsDirFor` over the binary wire.
    #[napi(js_name = "personalEnvironmentsDirForWire")]
    pub fn personal_environments_dir_for_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let root: String = r.string16()?;
            let out = &port::personal_environments_dir_for(root)?;
            w.string16(out);
            Ok(())
        })
    }

    /// `sanitiseSegment` over the binary wire.
    #[napi(js_name = "sanitiseSegmentWire")]
    pub fn sanitise_segment_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let name: String = r.string16()?;
            let out = &port::sanitise_segment(name)?;
            w.string16(out);
            Ok(())
        })
    }

    /// `resolveCollision` over the binary wire.
    #[napi(js_name = "resolveCollisionWire")]
    pub fn resolve_collision_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let dir: String = r.string16()?;
            let base: String = r.string16()?;
            let suffix: String = r.string16()?;
            let out = &port::resolve_collision(dir, base, suffix)?;
            w.string16(out);
            Ok(())
        })
    }

    /// `requestPathFor` over the binary wire.
    #[napi(js_name = "requestPathForWire")]
    pub fn request_path_for_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let dir: String = r.string16()?;
            let name: String = r.string16()?;
            let out = &port::request_path_for(dir, name)?;
            w.string16(out);
            Ok(())
        })
    }

    /// `groupPathFor` over the binary wire.
    #[napi(js_name = "groupPathForWire")]
    pub fn group_path_for_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let dir: String = r.string16()?;
            let name: String = r.string16()?;
            let out = &port::group_path_for(dir, name)?;
            w.string16(out);
            Ok(())
        })
    }

    /// `environmentPathFor` over the binary wire.
    #[napi(js_name = "environmentPathForWire")]
    pub fn environment_path_for_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let dir: String = r.string16()?;
            let name: String = r.string16()?;
            let out = &port::environment_path_for(dir, name)?;
            w.string16(out);
            Ok(())
        })
    }

    /// `definitionPathFor` over the binary wire.
    #[napi(js_name = "definitionPathForWire")]
    pub fn definition_path_for_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let dir: String = r.string16()?;
            let out = &port::definition_path_for(dir)?;
            w.string16(out);
            Ok(())
        })
    }

    /// `collectionsDirFor` over the binary wire.
    #[napi(js_name = "collectionsDirForWire")]
    pub fn collections_dir_for_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let root: String = r.string16()?;
            let out = &port::collections_dir_for(root)?;
            w.string16(out);
            Ok(())
        })
    }

    /// `collectionDirOf` over the binary wire.
    #[napi(js_name = "collectionDirOfWire")]
    pub fn collection_dir_of_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let root: String = r.string16()?;
            let path: String = r.string16()?;
            let out = &port::collection_dir_of(root, path)?;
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

    /// `environmentsDirFor` over the binary wire.
    #[napi(js_name = "environmentsDirForWire")]
    pub fn environments_dir_for_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let root: String = r.string16()?;
            let out = &port::environments_dir_for(root)?;
            w.string16(out);
            Ok(())
        })
    }

    /// `nextOrder` over the binary wire.
    #[napi(js_name = "nextOrderWire")]
    pub fn next_order_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let existing: Vec<Option<f64>> = r.list(|r| r.opt_js(|r| r.f64()))?;
            let out = &port::next_order(existing)?;
            w.f64(*out);
            Ok(())
        })
    }

    static S_PARSE_REQUEST_DOCUMENT_0: wire::Schema = wire::Schema::Dyn;
    static S_PARSE_REQUEST_DOCUMENT_1: wire::Schema = wire::Schema::Dyn;
    static S_PARSE_REQUEST_DOCUMENT_OUT: wire::Schema = wire::Schema::Dyn;

    /// `parseRequestDocument` over the binary wire.
    #[napi(js_name = "parseRequestDocumentWire")]
    pub fn parse_request_document_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let raw: serde_json::Value = wire::read_value(r, &S_PARSE_REQUEST_DOCUMENT_0)?;
            let entry: serde_json::Value = wire::read_value(r, &S_PARSE_REQUEST_DOCUMENT_1)?;
            let out = &port::parse_request_document(raw, entry)?;
            wire::write_value(w, out, &S_PARSE_REQUEST_DOCUMENT_OUT)?;
            Ok(())
        })
    }

    static S_PARSE_REQUEST_FILE_0: wire::Schema = wire::Schema::Dyn;
    static S_PARSE_REQUEST_FILE_OUT: wire::Schema = wire::Schema::Dyn;

    /// `parseRequestFile` over the binary wire.
    #[napi(js_name = "parseRequestFileWire")]
    pub fn parse_request_file_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let entry: serde_json::Value = wire::read_value(r, &S_PARSE_REQUEST_FILE_0)?;
            let out = &port::parse_request_file(entry)?;
            wire::write_value(w, out, &S_PARSE_REQUEST_FILE_OUT)?;
            Ok(())
        })
    }

    static S_RESOLVE_DECLARED_SPEC_OUT: wire::Schema =
        wire::Schema::Obj(&[("path", wire::Schema::Str16), ("via", wire::Schema::Str16)]);

    /// `resolveDeclaredSpec` over the binary wire.
    #[napi(js_name = "resolveDeclaredSpecWire")]
    pub fn resolve_declared_spec_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let declared: String = r.string16()?;
            let shared_root: String = r.string16()?;
            let repo_root: Option<String> = r.opt_js(|r| r.string16())?;
            let out = &port::resolve_declared_spec(declared, shared_root, repo_root)?;
            wire::write_value(w, out, &S_RESOLVE_DECLARED_SPEC_OUT)?;
            Ok(())
        })
    }

    /// `deriveIncludeDirs` over the binary wire.
    #[napi(js_name = "deriveIncludeDirsWire")]
    pub fn derive_include_dirs_wire() -> napi::Result<f64> {
        wire_io(|r, w| {
            let spec_paths: Vec<String> = r.list(|r| r.string16())?;
            let root: String = r.string16()?;
            let shared_root: Option<String> = r.opt_js(|r| r.string16())?;
            let repo_root: Option<String> = r.opt_js(|r| r.string16())?;
            let out = &port::derive_include_dirs(spec_paths, root, shared_root, repo_root)?;
            w.tag(1);
            w.count(out.len());
            for x0 in out.iter() {
                w.string16(x0);
            }
            Ok(())
        })
    }
}
