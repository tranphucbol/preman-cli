//! Port of `scripts/sandbox.ts` (`runScript`) on rquickjs (ADR-009, ADR-010, ADR-036).
//!
//! One [`Sandbox`] is one QuickJS runtime. Its module realm, made with it, is where every library
//! a script `require`s is evaluated and kept. Each run makes a fresh realm for the script, so
//! built-ins a script patches never reach the next one, loads `js/pm.ts` into it from bytecode
//! compiled once per process, installs that run's globals, evaluates the script, drives the job
//! queue, timers and side requests itself, and drops the realm.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use indexmap::IndexMap;
use preman_errors::{Exit, PremanError};
use preman_vars::interpolate::{DynamicSamples, DynamicSource, interpolate};
use preman_vars::store::{Scope, VariableStore};
use rquickjs::context::EvalOptions;
use rquickjs::function::Rest;
use rquickjs::loader::Loader;
use rquickjs::loader::bundle::Bundle;
use rquickjs::promise::PromiseState;
use rquickjs::{
    CatchResultExt, CaughtError, Context, Ctx, Function, Module, Object, Persistent, Promise,
    Runtime, Value, WriteOptions,
};
use serde::Serialize;
use serde_json::value::RawValue;

use crate::chain::ScriptOrigin;
use crate::faker::FakerSource;
use crate::live::{FormPart, FormSource, LiveRequest, NewProperty, Property, PropertyList};
use crate::modules::{PM_SOURCE, bundle_for, load_failure};
use crate::send::{HeaderValue, HttpOutcome, HttpPort, NoHttp, SendInput, prepare_call};
use crate::tests::{TestResult, TestStatus};

pub const DEFAULT_TIMEOUT_MS: u64 = 5000;
const FIRST_ITERATION: u32 = 0;
const SINGLE_ITERATION: u32 = 1;
/// Globals QuickJS has and a Node vm context does not; scripts never saw them.
const ENGINE_ONLY_GLOBALS: [&str; 4] =
    ["queueMicrotask", "performance", "DOMException", "navigator"];
/// Jobs run after a script ends, interrupted at once, so none reaches the next script.
const MAX_LEFTOVER_JOBS: usize = 100_000;
const PM_MODULE: &str = "sandbox:pm";
const LOCALTIME: &str = "/etc/localtime";
const ZONEINFO: &str = "zoneinfo/";
const UTC: &str = "UTC";
/// A request script runs as the body of an async arrow function, so top-level `await` and `return`
/// are legal. `execute` calls it; the syntax check (`expression::check_request_script`) does not.
pub(crate) const SCRIPT_OPEN: &str = "(async () => {";
pub(crate) const SCRIPT_CLOSE: &str = "\n})";

type ByteCode = &'static [(&'static str, &'static [u8])];

/// One captured console call (`ConsoleLine`); `level` is log, info, warn, error or debug.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsoleLine {
    pub level: String,
    pub text: String,
    pub origin: ScriptOrigin,
}

/// One finished `pm.sendRequest` (`SideRequestRecord`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SideRequestRecord {
    pub method: String,
    pub url: String,
    pub status_code: u16,
    pub status_message: String,
    pub message: String,
    pub ok: bool,
    pub duration_ms: u64,
}

/// What a post-response script reads (`ScriptResponseInfo`).
#[derive(Debug, Clone, PartialEq)]
pub enum ScriptResponse {
    Grpc {
        code: i64,
        code_name: String,
        message: String,
        duration_ms: u64,
        /// The decoded message; `None` when the call returned none. An `onMessage` run of a
        /// stream gets the one message it runs for.
        response: Option<serde_json::Value>,
        /// A stream's kept messages, for its `afterResponse`; `None` for a unary call, whose
        /// one message is `response`.
        messages: Option<Vec<serde_json::Value>>,
        metadata: IndexMap<String, HeaderValue>,
        trailers: IndexMap<String, HeaderValue>,
    },
    Http {
        code: i64,
        code_name: String,
        message: String,
        duration_ms: u64,
        body: String,
        headers: IndexMap<String, HeaderValue>,
    },
    /// What a Kafka produce wrote, one entry per record (record 124).
    Kafka {
        code: i64,
        code_name: String,
        message: String,
        duration_ms: u64,
        records: Vec<serde_json::Value>,
    },
    /// What a Kafka read kept (record 124): `pm.response.json()` is every record in the body, not
    /// the first.
    KafkaRead {
        code: i64,
        code_name: String,
        message: String,
        duration_ms: u64,
        /// The read's response body, a JSON array: handed to the sandbox as its text, so its
        /// records are parsed once, in the sandbox.
        body: Arc<str>,
        read: ReadCounts,
    },
    /// What a SQL statement returned (record 131): `records` are the rows as objects, what
    /// `pm.response.json()` is; `result` is the body the window shows, columns and rows as arrays.
    Sql {
        code: i64,
        code_name: String,
        message: String,
        duration_ms: u64,
        records: Vec<serde_json::Value>,
        result: serde_json::Value,
    },
}

/// How a read's records came to its body: `pm.response.read`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadCounts {
    /// Records read off the topics.
    pub scanned: u64,
    /// Of them, the ones the filter kept.
    pub kept: u64,
    /// Of those, the newest ones in the body.
    pub in_response: u64,
    /// Kept records older than them, left out of the body.
    pub left_out: u64,
}

/// Told about each line, test and side request as it happens (`ScriptObserver`).
pub trait ScriptObserver {
    fn on_log(&self, _line: &ConsoleLine) {}
    fn on_test(&self, _result: &TestResult) {}
    fn on_side_request(&self, _record: &SideRequestRecord) {}
}

/// One script to run (`RunScriptOptions`). Build with [`ScriptRun::new`], then set what differs.
pub struct ScriptRun<'a> {
    pub code: &'a str,
    pub store: &'a mut VariableStore,
    pub request: &'a mut LiveRequest,
    pub request_name: &'a str,
    pub event_name: &'a str,
    pub origin: ScriptOrigin,
    pub response: Option<&'a ScriptResponse>,
    pub timeout_ms: u64,
    /// The side requests' own timeout; the script's when `None`.
    pub request_timeout_ms: Option<u64>,
    pub iteration: u32,
    pub iteration_count: u32,
    pub safe_eval: bool,
    pub http: Rc<dyn HttpPort>,
    pub observer: Option<Rc<dyn ScriptObserver>>,
}

impl<'a> ScriptRun<'a> {
    pub fn new(
        code: &'a str,
        store: &'a mut VariableStore,
        request: &'a mut LiveRequest,
        request_name: &'a str,
        event_name: &'a str,
    ) -> Self {
        Self {
            code,
            store,
            request,
            request_name,
            event_name,
            origin: ScriptOrigin::request(),
            response: None,
            timeout_ms: DEFAULT_TIMEOUT_MS,
            request_timeout_ms: None,
            iteration: FIRST_ITERATION,
            iteration_count: SINGLE_ITERATION,
            safe_eval: false,
            http: Rc::new(NoHttp),
            observer: None,
        }
    }
}

/// What a run produced (`RunScriptResult`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScriptOutcome {
    pub logs: Vec<ConsoleLine>,
    pub tests: Vec<TestResult>,
    pub side_requests: Vec<SideRequestRecord>,
}

type SendMessage = (u64, u64, Result<HttpOutcome, PremanError>);

struct RunState {
    store: VariableStore,
    request: LiveRequest,
    outcome: ScriptOutcome,
    origin: ScriptOrigin,
    observer: Option<Rc<dyn ScriptObserver>>,
    http: Rc<dyn HttpPort>,
    side_timeout_ms: u64,
    timers: BTreeMap<(Instant, u64), ()>,
    sends: HashMap<u64, (Persistent<Function<'static>>, Persistent<Function<'static>>)>,
}

impl RunState {
    /// `gathered()`: the logs and tests so far, as error details.
    fn gathered(&self) -> Vec<String> {
        let logs = self
            .outcome
            .logs
            .iter()
            .map(|l| format!("{}: {}", l.level, l.text));
        let tests = self.outcome.tests.iter().map(|t| {
            let error = t
                .error
                .as_ref()
                .map(|e| format!(" — {e}"))
                .unwrap_or_default();
            format!("test {}: {}{error}", t.status.as_str(), t.name)
        });
        logs.chain(tests).collect()
    }

    /// `scriptError`: an inherited script's error names its owner and stops the group.
    fn script_error(&self, message: String) -> PremanError {
        let inherited = self.origin.inherited();
        let message = if inherited {
            format!("{} {message}", self.origin.label)
        } else {
            message
        };
        let error = PremanError::new(message).with_details(self.gathered());
        if inherited {
            error.aborting_group()
        } else {
            error
        }
    }
}

struct Shared {
    /// The running script realm's `pm.ts` internals; `None` between runs.
    internals: RefCell<Option<Persistent<Object<'static>>>>,
    /// The module realm's, which outlive every run.
    module_internals: RefCell<Option<Persistent<Object<'static>>>>,
    modules: RefCell<HashMap<&'static str, Persistent<Value<'static>>>>,
    run: RefCell<Option<RunState>>,
    dynamic: RefCell<Box<dyn DynamicSource>>,
    generation: Cell<u64>,
    next_id: Cell<u64>,
    sender: Sender<SendMessage>,
}

/// The script engine (`core::scripts::Sandbox`): reuse one for every script of a run, so the
/// libraries a script loads are evaluated once.
pub struct Sandbox {
    shared: Rc<Shared>,
    receiver: Receiver<SendMessage>,
    deadline: Rc<Cell<Option<Instant>>>,
    interrupted: Rc<Cell<bool>>,
    // Held so the realm the modules live in outlives every script realm that reaches them.
    _module_realm: Context,
    // Dropped last: every value above belongs to it.
    runtime: Runtime,
}

pub(crate) fn js_error(ctx: &Ctx<'_>, message: &str) -> rquickjs::Error {
    rquickjs::Exception::throw_type(ctx, message)
}

fn exit_of(code: i32) -> Exit {
    match code {
        0 => Exit::Ok,
        2 => Exit::Transport,
        3 => Exit::Business,
        4 => Exit::Test,
        _ => Exit::Cli,
    }
}

impl Shared {
    /// The running script's internals, or the module realm's between runs.
    fn internals<'js>(&self, ctx: &Ctx<'js>) -> rquickjs::Result<Object<'js>> {
        let saved = self.internals.borrow().clone();
        match saved {
            Some(saved) => saved.restore(ctx),
            None => self.module_internals(ctx),
        }
    }

    fn module_internals<'js>(&self, ctx: &Ctx<'js>) -> rquickjs::Result<Object<'js>> {
        let saved = self.module_internals.borrow().clone();
        saved
            .ok_or_else(|| js_error(ctx, "the sandbox is not ready"))?
            .restore(ctx)
    }

    fn call<'js, R: rquickjs::FromJs<'js>>(
        &self,
        ctx: &Ctx<'js>,
        name: &str,
        args: impl rquickjs::function::IntoArgs<'js>,
    ) -> rquickjs::Result<R> {
        let function: Function = self.internals(ctx)?.get(name)?;
        function.call(args)
    }

    fn module_call<'js, R: rquickjs::FromJs<'js>>(
        &self,
        ctx: &Ctx<'js>,
        name: &str,
        args: impl rquickjs::function::IntoArgs<'js>,
    ) -> rquickjs::Result<R> {
        let function: Function = self.module_internals(ctx)?.get(name)?;
        function.call(args)
    }

    /// The JS `PremanError` for `error`, to throw or to reject with.
    fn preman_value<'js>(
        &self,
        ctx: &Ctx<'js>,
        error: &PremanError,
    ) -> rquickjs::Result<Value<'js>> {
        let details = error.details.clone();
        self.call(
            ctx,
            "makeError",
            (
                error.message.clone(),
                details,
                error.exit_code.code(),
                error.aborts_group,
            ),
        )
    }

    fn throw(&self, ctx: &Ctx<'_>, error: &PremanError) -> rquickjs::Error {
        match self.preman_value(ctx, error) {
            Ok(value) => ctx.throw(value),
            Err(failed) => failed,
        }
    }

    fn with_run<'js, R>(
        &self,
        ctx: &Ctx<'js>,
        f: impl FnOnce(&mut RunState) -> R,
    ) -> rquickjs::Result<R> {
        let mut run = self.run.borrow_mut();
        let state = run
            .as_mut()
            .ok_or_else(|| js_error(ctx, "the script has already finished"))?;
        Ok(f(state))
    }

    /// `require`: evaluates a bundle once per sandbox. `ctx` is the module realm's: a script
    /// realm reaches this hook only through `realmHost`'s module-realm wrapper.
    fn load_module<'js>(&self, ctx: &Ctx<'js>, name: Option<&str>) -> rquickjs::Result<Value<'js>> {
        let bundle = bundle_for(name).map_err(|e| self.throw(ctx, &e))?;
        let cached = self.modules.borrow().get(bundle.name).cloned();
        if let Some(saved) = cached {
            return saved.restore(ctx);
        }
        let loaded = (|| {
            let factory: Function = ctx.eval_with_options(
                bundle.source,
                eval_options(format!("sandbox:{}", bundle.name)),
            )?;
            self.module_call::<Value>(ctx, "instantiate", (factory,))
        })();
        let exports = match loaded.catch(ctx) {
            Ok(exports) => exports,
            Err(CaughtError::Exception(e)) => {
                return Err(self.throw(
                    ctx,
                    &load_failure(bundle.name, &e.message().unwrap_or_default()),
                ));
            }
            Err(other) => {
                return Err(self.throw(ctx, &load_failure(bundle.name, &other.to_string())));
            }
        };
        self.modules
            .borrow_mut()
            .insert(bundle.name, Persistent::save(ctx, exports.clone()));
        Ok(exports)
    }
}

/// `js/pm.ts` compiled once per process: a realm loads it in a tenth of the time parsing it takes,
/// which is most of what a fresh realm per script costs (ADR-036). Leaked, because QuickJS reads
/// the strings of bytecode loaded this way in place for as long as the functions live.
fn pm_bytecode() -> Result<ByteCode, String> {
    static COMPILED: OnceLock<Result<ByteCode, String>> = OnceLock::new();
    COMPILED
        .get_or_init(|| {
            let runtime = Runtime::new().map_err(|e| e.to_string())?;
            let context = Context::full(&runtime).map_err(|e| e.to_string())?;
            let bytes = context.with(|ctx| {
                Module::declare(ctx.clone(), PM_MODULE, PM_SOURCE)
                    .and_then(|module| module.write(WriteOptions::default()))
                    .catch(&ctx)
                    .map_err(|e| e.to_string())
            })?;
            let bytes: &'static [u8] = Box::leak(bytes.into_boxed_slice());
            Ok(Box::leak(Box::new([(PM_MODULE, bytes)])))
        })
        .clone()
}

/// Loads `js/pm.ts` into the realm of `ctx` and returns its internals, made with `host`.
pub(crate) fn boot<'js>(ctx: &Ctx<'js>, host: Object<'js>) -> rquickjs::Result<Object<'js>> {
    let bytecode = pm_bytecode().map_err(|e| js_error(ctx, &e))?;
    let (module, evaluated) = Bundle(bytecode).load(ctx, PM_MODULE, None)?.eval()?;
    evaluated.finish::<()>()?;
    let create: Function = module.namespace()?.get("create")?;
    create.call((host,))
}

/// `host.randomBytes`: the bytes behind `crypto.getRandomValues` and friends.
pub(crate) fn random_bytes_hook<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<Function<'js>> {
    Function::new(ctx.clone(), |ctx: Ctx<'js>, size: f64| {
        let mut bytes = vec![0u8; size.max(0.0) as usize];
        getrandom::fill(&mut bytes).map_err(|e| js_error(&ctx, &e.to_string()))?;
        Ok::<_, rquickjs::Error>(bytes)
    })
}

/// `host.localTimeZone`: the zone `Intl` formats in when a script names none (ADR-036). QuickJS
/// reads its local time from the C library, which follows `TZ` and then `/etc/localtime`; this
/// names the same zone the same way, so a date's wall clock and its zone name agree.
pub(crate) fn local_time_zone_hook<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<Function<'js>> {
    Function::new(ctx.clone(), || local_time_zone().to_owned())
}

fn local_time_zone() -> &'static str {
    static ZONE: OnceLock<String> = OnceLock::new();
    ZONE.get_or_init(|| {
        let named = match std::env::var("TZ") {
            Ok(tz) => Some(tz.trim_start_matches(':').to_owned()),
            Err(_) => std::fs::read_link(LOCALTIME)
                .ok()
                .map(|target| target.to_string_lossy().into_owned()),
        };
        match named {
            Some(name) if !name.is_empty() => match name.rfind(ZONEINFO) {
                Some(at) => name[at + ZONEINFO.len()..].to_owned(),
                None => name,
            },
            _ => UTC.to_owned(),
        }
    })
}

pub(crate) fn eval_options(filename: String) -> EvalOptions {
    let mut options = EvalOptions::default();
    options.global = true;
    options.strict = false;
    options.filename = Some(filename);
    options
}

fn object_of<'js>(
    ctx: &Ctx<'js>,
    entries: impl IntoIterator<Item = (String, String)>,
) -> rquickjs::Result<Object<'js>> {
    let object = Object::new(ctx.clone())?;
    for (key, value) in entries {
        object.set(key, value)?;
    }
    Ok(object)
}

fn json_value<'js>(ctx: &Ctx<'js>, value: &impl Serialize) -> rquickjs::Result<Value<'js>> {
    let text = serde_json::to_string(value).map_err(|e| js_error(ctx, &e.to_string()))?;
    ctx.json_parse(text)
}

fn string_arg(args: &[Value<'_>], index: usize) -> Option<String> {
    args.get(index)
        .and_then(|v| v.as_string())
        .and_then(|s| s.to_string().ok())
}

fn strings_arg(args: &[Value<'_>], index: usize) -> Vec<String> {
    let array = args.get(index).and_then(|v| v.as_array());
    array
        .map(|a| a.iter::<String>().filter_map(Result::ok).collect())
        .unwrap_or_default()
}

fn entry_value<'js>(ctx: &Ctx<'js>, entry: &Property) -> rquickjs::Result<Value<'js>> {
    let object = Object::new(ctx.clone())?;
    object.set("key", entry.key.as_str())?;
    object.set("value", entry.value.as_str())?;
    if entry.disabled {
        object.set("disabled", true)?;
    }
    if let Some(part) = &entry.part {
        if let Some(kind) = &part.kind {
            object.set("type", kind.as_str())?;
        }
        match &part.src {
            Some(FormSource::One(src)) => object.set("src", src.as_str())?,
            Some(FormSource::Many(srcs)) => object.set("src", strings_value(ctx, srcs)?)?,
            None => {}
        }
        if let Some(content_type) = &part.content_type {
            object.set("contentType", content_type.as_str())?;
        }
    }
    Ok(object.into_value())
}

/// The `{ type, src, contentType }` the facade passes beside a formdata entry; anything that is
/// not an object leaves the entry a plain field.
fn form_part_arg(args: &[Value<'_>], index: usize) -> Option<FormPart> {
    let object = args.get(index)?.as_object()?;
    let text = |name: &str| -> Option<String> {
        object
            .get::<_, Value>(name)
            .ok()
            .and_then(|v| v.as_string().and_then(|s| s.to_string().ok()))
    };
    let src = object.get::<_, Value>("src").ok().and_then(|v| {
        if let Some(list) = v.as_array() {
            Some(FormSource::Many(
                list.iter::<String>().filter_map(Result::ok).collect(),
            ))
        } else {
            v.as_string()
                .and_then(|s| s.to_string().ok())
                .map(FormSource::One)
        }
    });
    Some(FormPart {
        kind: text("type"),
        src,
        content_type: text("contentType"),
    })
}

/// `pm.request` operations from the facade in `js/pm.ts`; errors are the TypeScript's.
fn request_op<'js>(
    ctx: &Ctx<'js>,
    request: &mut LiveRequest,
    op: &str,
    args: &[Value<'js>],
) -> Result<rquickjs::Result<Value<'js>>, PremanError> {
    let text = |v: Option<&str>| -> rquickjs::Result<Value<'js>> {
        Ok(match v {
            Some(s) => rquickjs::String::from_str(ctx.clone(), s)?.into_value(),
            None => Value::new_undefined(ctx.clone()),
        })
    };
    let field = string_arg(args, 0).unwrap_or_default();
    Ok(match op {
        "protocol" => text(Some(request.protocol())),
        "frozen" => Ok(Value::new_bool(ctx.clone(), request.is_frozen())),
        "assertMutable" => {
            if request.is_frozen() {
                return Err(PremanError::new(crate::live::FROZEN_REQUEST_MESSAGE));
            }
            Ok(Value::new_undefined(ctx.clone()))
        }
        "url.toString" => text(Some(&request.url().to_string())),
        "url.get" => {
            let url = request.url();
            match field.as_str() {
                "protocol" => text(Some(url.protocol())),
                "port" => text(url.port()),
                "hash" => text(url.hash()),
                "host" => strings_value(ctx, url.host()),
                _ => strings_value(ctx, url.path()),
            }
        }
        "url.set" => {
            let url = request.url_mut();
            match field.as_str() {
                "protocol" => url.set_protocol(&string_arg(args, 1).unwrap_or_default())?,
                "port" => url.set_port(string_arg(args, 1).as_deref())?,
                "hash" => url.set_hash(string_arg(args, 1).as_deref())?,
                "host" => url.set_host(strings_arg(args, 1))?,
                _ => url.set_path(strings_arg(args, 1))?,
            }
            Ok(Value::new_undefined(ctx.clone()))
        }
        "url=" => {
            request.set_url(&field)?;
            Ok(Value::new_undefined(ctx.clone()))
        }
        "refuse" => {
            return Err(match field.as_str() {
                "query" => request.url().refuse_query_assignment(),
                "urlencoded" => request.body().refuse_urlencoded_assignment(),
                "formdata" => request.body().refuse_formdata_assignment(),
                other => request.refuse_assignment(other),
            });
        }
        "method.get" => text(Some(request.method())),
        "method.set" => {
            request.set_method(&field)?;
            Ok(Value::new_undefined(ctx.clone()))
        }
        "body.get" => {
            let body = request.body();
            match field.as_str() {
                "mode" => text(body.mode()),
                "changed" => Ok(Value::new_bool(ctx.clone(), body.changed())),
                "contentType" => text(body.content_type()),
                _ => text(Some(body.raw())),
            }
        }
        "body.set" => {
            let body = request.body_mut();
            let value = string_arg(args, 1);
            match field.as_str() {
                "mode" => body.set_mode(value.as_deref())?,
                _ => body.set_raw(&value.unwrap_or_default())?,
            }
            Ok(Value::new_undefined(ctx.clone()))
        }
        "body.toWire" => text(request.body().to_wire().as_deref()),
        "list" => {
            let list: &mut PropertyList = match field.as_str() {
                "query" => request.url_mut().query_mut(),
                "urlencoded" => request.body_mut().urlencoded_mut(),
                "formdata" => request.body_mut().formdata_mut(),
                _ => request.headers_mut(),
            };
            return list_op(
                ctx,
                list,
                &string_arg(args, 1).unwrap_or_default(),
                &args[2.min(args.len())..],
            );
        }
        _ => Err(js_error(ctx, &format!("unknown request operation {op}"))),
    })
}

fn strings_value<'js>(ctx: &Ctx<'js>, items: &[String]) -> rquickjs::Result<Value<'js>> {
    let array = rquickjs::Array::new(ctx.clone())?;
    for (index, item) in items.iter().enumerate() {
        array.set(index, item.as_str())?;
    }
    Ok(array.into_value())
}

fn list_op<'js>(
    ctx: &Ctx<'js>,
    list: &mut PropertyList,
    method: &str,
    args: &[Value<'js>],
) -> Result<rquickjs::Result<Value<'js>>, PremanError> {
    let undefined = || Ok(Value::new_undefined(ctx.clone()));
    let new_entry = || NewProperty {
        key: string_arg(args, 0),
        value: string_arg(args, 1).unwrap_or_default(),
        disabled: args.get(2).and_then(|v| v.as_bool()).unwrap_or(false),
        part: form_part_arg(args, 3),
    };
    let key = string_arg(args, 0).unwrap_or_default();
    Ok(match method {
        "add" => {
            list.add(new_entry())?;
            undefined()
        }
        "upsert" => {
            list.upsert(new_entry())?;
            undefined()
        }
        "remove" => {
            list.remove(&key)?;
            undefined()
        }
        "get" => match list.get(&key) {
            Some(value) => rquickjs::String::from_str(ctx.clone(), value).map(|s| s.into_value()),
            None => undefined(),
        },
        "has" => Ok(Value::new_bool(ctx.clone(), list.has(&key))),
        "count" => Ok(Value::new_number(ctx.clone(), list.count() as f64)),
        "idx" => {
            let index = args.first().and_then(|v| v.as_number()).unwrap_or(f64::NAN);
            let found = (index.fract() == 0.0 && index >= 0.0)
                .then(|| list.idx(index as usize))
                .flatten();
            found.map_or_else(undefined, |entry| entry_value(ctx, entry))
        }
        "all" => entries_value_of(ctx, list.all().iter()),
        "enabled" => entries_value_of(ctx, list.enabled()),
        "toObject" => object_of(ctx, list.to_object()).map(|o| o.into_value()),
        _ => Err(js_error(ctx, &format!("unknown list operation {method}"))),
    })
}

fn entries_value_of<'a, 'js>(
    ctx: &Ctx<'js>,
    entries: impl Iterator<Item = &'a Property>,
) -> rquickjs::Result<Value<'js>> {
    let array = rquickjs::Array::new(ctx.clone())?;
    for (index, entry) in entries.enumerate() {
        array.set(index, entry_value(ctx, entry)?)?;
    }
    Ok(array.into_value())
}

/// `host.urlParse` / `host.urlSet`: WHATWG URL parts from the `url` crate.
pub(crate) fn url_parts<'js>(
    ctx: &Ctx<'js>,
    url: Option<url::Url>,
) -> rquickjs::Result<Value<'js>> {
    let Some(url) = url else {
        return Ok(Value::new_undefined(ctx.clone()));
    };
    use url::quirks;
    object_of(
        ctx,
        [
            ("href", quirks::href(&url)),
            ("origin", &quirks::origin(&url)),
            ("protocol", quirks::protocol(&url)),
            ("username", quirks::username(&url)),
            ("password", quirks::password(&url)),
            ("host", quirks::host(&url)),
            ("hostname", quirks::hostname(&url)),
            ("port", quirks::port(&url)),
            ("pathname", quirks::pathname(&url)),
            ("search", quirks::search(&url)),
            ("hash", quirks::hash(&url)),
        ]
        .map(|(k, v)| (k.to_string(), v.to_string())),
    )
    .map(|o| o.into_value())
}

pub(crate) fn url_set(href: &str, field: &str, value: &str) -> Option<url::Url> {
    use url::quirks;
    let mut url = url::Url::parse(href).ok()?;
    match field {
        "href" => quirks::set_href(&mut url, value).ok()?,
        "protocol" => drop(quirks::set_protocol(&mut url, value)),
        "username" => drop(quirks::set_username(&mut url, value)),
        "password" => drop(quirks::set_password(&mut url, value)),
        "host" => drop(quirks::set_host(&mut url, value)),
        "hostname" => drop(quirks::set_hostname(&mut url, value)),
        "port" => drop(quirks::set_port(&mut url, value)),
        "pathname" => quirks::set_pathname(&mut url, value),
        "search" => quirks::set_search(&mut url, value),
        _ => quirks::set_hash(&mut url, value),
    }
    Some(url)
}

impl Sandbox {
    /// A sandbox whose `{{$random...}}` values come from faker, seeded by `PREMAN_FAKER_SEED`.
    pub fn new() -> Result<Self, PremanError> {
        Self::with_dynamic_source(Box::new(FakerSource::from_env()))
    }

    /// A sandbox whose `pm.variables.replaceIn` draws dynamic values from `source`.
    pub fn with_dynamic_source(source: Box<dyn DynamicSource>) -> Result<Self, PremanError> {
        let setup = |e: rquickjs::Error| {
            PremanError::new(format!("the script sandbox could not start: {e}"))
        };
        let runtime = Runtime::new().map_err(setup)?;
        let deadline: Rc<Cell<Option<Instant>>> = Rc::new(Cell::new(None));
        let interrupted = Rc::new(Cell::new(false));
        {
            let (deadline, interrupted) = (deadline.clone(), interrupted.clone());
            runtime.set_interrupt_handler(Some(Box::new(move || {
                let due = deadline.get().is_some_and(|d| Instant::now() >= d);
                if due {
                    interrupted.set(true);
                }
                due
            })));
        }
        let module_realm = Context::full(&runtime).map_err(setup)?;
        let (sender, receiver) = channel();
        let shared = Rc::new(Shared {
            internals: RefCell::new(None),
            module_internals: RefCell::new(None),
            modules: RefCell::new(HashMap::new()),
            run: RefCell::new(None),
            dynamic: RefCell::new(source),
            generation: Cell::new(0),
            next_id: Cell::new(1),
            sender,
        });
        module_realm.with(|ctx| -> Result<(), PremanError> {
            let result = (|| {
                let internals = boot(&ctx, host_object(&ctx, &shared)?)?;
                shared
                    .module_internals
                    .replace(Some(Persistent::save(&ctx, internals.clone())));
                remove_engine_globals(&ctx)?;
                let seal: Function = internals.get("seal")?;
                seal.call::<_, ()>(())
            })();
            result
                .catch(&ctx)
                .map_err(|e| PremanError::new(format!("the script sandbox could not start: {e}")))
        })?;
        Ok(Self {
            shared,
            receiver,
            deadline,
            interrupted,
            _module_realm: module_realm,
            runtime,
        })
    }

    /// Makes the run's script realm current: `pm.ts` loaded into it with the module realm's
    /// `realmHost`, and the QuickJS-only globals gone.
    fn enter(&self, ctx: &Ctx<'_>) -> Result<(), PremanError> {
        let entered = (|| {
            let host: Object = self.shared.module_call(ctx, "realmHost", ())?;
            let internals = boot(ctx, host)?;
            remove_engine_globals(ctx)?;
            self.shared
                .internals
                .replace(Some(Persistent::save(ctx, internals)));
            Ok::<_, rquickjs::Error>(())
        })();
        entered
            .catch(ctx)
            .map_err(|e| PremanError::new(format!("the script realm could not start: {e}")))
    }

    /// `runScript`: run one script against `run.store` and `run.request`, which it edits in place.
    pub fn run(&mut self, run: ScriptRun<'_>) -> Result<ScriptOutcome, PremanError> {
        let generation = self.shared.generation.get() + 1;
        self.shared.generation.set(generation);
        let timeout = Duration::from_millis(run.timeout_ms);
        let state = RunState {
            store: std::mem::take(run.store),
            request: run.request.clone(),
            outcome: ScriptOutcome::default(),
            origin: run.origin.clone(),
            observer: run.observer.clone(),
            http: run.http.clone(),
            side_timeout_ms: run.request_timeout_ms.unwrap_or(run.timeout_ms),
            timers: BTreeMap::new(),
            sends: HashMap::new(),
        };
        self.shared.run.replace(Some(state));
        let config = RunConfig {
            request_name: run.request_name,
            event_name: run.event_name,
            iteration: run.iteration,
            iteration_count: run.iteration_count,
            origin_label: &run.origin.label,
            inherited: run.origin.inherited(),
            safe_eval: run.safe_eval,
            response: run.response.map(ResponseConfig::from),
        };
        let result = match Context::full(&self.runtime) {
            Ok(realm) => realm.with(|ctx| {
                let result = self
                    .enter(&ctx)
                    .and_then(|()| self.execute(&ctx, &config, run.code, run.event_name, timeout));
                self.finish_run(&ctx);
                result
            }),
            Err(e) => Err(PremanError::new(format!(
                "the script realm could not start: {e}"
            ))),
        };
        let state = self.shared.run.take();
        let Some(state) = state else {
            return Err(PremanError::new("the script run lost its state"));
        };
        *run.store = state.store;
        *run.request = state.request;
        result.map(|()| state.outcome)
    }

    fn failure(&self, event_name: &str, message: &str) -> PremanError {
        self.script_error(format!("script \"{event_name}\" failed: {message}"))
    }

    fn script_error(&self, message: String) -> PremanError {
        match self.shared.run.borrow().as_ref() {
            Some(state) => state.script_error(message),
            None => PremanError::new(message),
        }
    }

    /// The error a rejected or thrown value stands for: a `PremanError` as it is, anything else
    /// as a script failure.
    fn error_of<'js>(&self, ctx: &Ctx<'js>, value: Value<'js>, event_name: &str) -> PremanError {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Described {
            preman: bool,
            message: String,
            #[serde(default)]
            details: Vec<String>,
            #[serde(default)]
            exit_code: i32,
            #[serde(default)]
            aborts_group: bool,
        }
        let described = self
            .shared
            .call::<Value>(ctx, "describe", (value,))
            .and_then(|v| ctx.json_stringify(v))
            .ok()
            .flatten()
            .and_then(|s| s.to_string().ok())
            .and_then(|s| serde_json::from_str::<Described>(&s).ok());
        match described {
            Some(d) if d.preman => {
                let error = PremanError::new(d.message)
                    .with_details(d.details)
                    .with_exit_code(exit_of(d.exit_code));
                if d.aborts_group {
                    error.aborting_group()
                } else {
                    error
                }
            }
            Some(d) => self.failure(event_name, &d.message),
            None => self.failure(
                event_name,
                "the script threw a value that could not be read",
            ),
        }
    }

    fn execute(
        &self,
        ctx: &Ctx<'_>,
        config: &RunConfig<'_>,
        code: &str,
        event_name: &str,
        timeout: Duration,
    ) -> Result<(), PremanError> {
        let prepared =
            json_value(ctx, config).and_then(|c| self.shared.call::<()>(ctx, "prepare", (c,)));
        if let Err(e) = prepared.catch(ctx) {
            return Err(self.caught(ctx, e, event_name));
        }
        self.interrupted.set(false);
        self.deadline.set(Some(Instant::now() + timeout));
        let wrapped = format!("{SCRIPT_OPEN}{code}{SCRIPT_CLOSE}()");
        let filename = format!("{}:{event_name}", config.request_name);
        let completion = ctx.eval_with_options::<Value, _>(wrapped, eval_options(filename));
        let completion = match completion.catch(ctx) {
            Ok(value) => value,
            Err(_) if self.interrupted.get() => {
                // vm throws from the context realm: `messageOf` falls to `String(cause)`, name included.
                let message = format!(
                    "Error: Script execution timed out after {}ms",
                    timeout.as_millis()
                );
                return Err(self.failure(event_name, &message));
            }
            Err(e) => return Err(self.caught(ctx, e, event_name)),
        };
        let finished: Promise = match self.shared.call(ctx, "finish", (completion,)).catch(ctx) {
            Ok(promise) => promise,
            Err(e) => return Err(self.caught(ctx, e, event_name)),
        };
        self.deadline.set(Some(Instant::now() + timeout));
        let timed_out = || {
            self.script_error(format!(
                "script \"{event_name}\" timed out after {}ms",
                timeout.as_millis()
            ))
        };
        loop {
            while ctx.execute_pending_job() {
                if self.interrupted.get() {
                    return Err(timed_out());
                }
            }
            match finished.state() {
                PromiseState::Resolved => return Ok(()),
                PromiseState::Rejected => {
                    let rejected = finished.result::<Value>().map(|r| r.catch(ctx));
                    return Err(match rejected {
                        Some(Err(CaughtError::Exception(e))) => {
                            self.error_of(ctx, e.into_value(), event_name)
                        }
                        Some(Err(CaughtError::Value(v))) => self.error_of(ctx, v, event_name),
                        _ => self.failure(event_name, "the script was rejected"),
                    });
                }
                PromiseState::Pending => {}
            }
            let now = Instant::now();
            let Some(deadline) = self.deadline.get() else {
                return Err(timed_out());
            };
            if self.interrupted.get() || now >= deadline {
                return Err(timed_out());
            }
            if let Some(id) = self.due_timer(now) {
                // The script's realm or the module realm (a library's setImmediate) set it; the
                // other has no such id and ignores it.
                let fired: rquickjs::Result<()> = self
                    .shared
                    .call(ctx, "fireTimer", (id as f64,))
                    .and_then(|()| self.shared.module_call(ctx, "fireTimer", (id as f64,)));
                if fired.catch(ctx).is_err() && self.interrupted.get() {
                    return Err(timed_out());
                }
                continue;
            }
            let (next_timer, sends_pending) = {
                let run = self.shared.run.borrow();
                let state = run.as_ref();
                (
                    state.and_then(|s| s.timers.keys().next().map(|(due, _)| *due)),
                    state.is_some_and(|s| !s.sends.is_empty()),
                )
            };
            if next_timer.is_none() && !sends_pending {
                // Nothing left can settle it: the TypeScript waited out the deadline to say so.
                return Err(timed_out());
            }
            let wake = next_timer.map_or(deadline, |t| t.min(deadline));
            match self
                .receiver
                .recv_timeout(wake.saturating_duration_since(now))
            {
                Ok(message) => self.complete_send(ctx, message),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Err(timed_out()),
            }
        }
    }

    fn caught<'js>(
        &self,
        ctx: &Ctx<'js>,
        error: CaughtError<'js>,
        event_name: &str,
    ) -> PremanError {
        match error {
            CaughtError::Exception(e) => self.error_of(ctx, e.into_value(), event_name),
            CaughtError::Value(v) => self.error_of(ctx, v, event_name),
            CaughtError::Error(e) => self.failure(event_name, &e.to_string()),
        }
    }

    fn due_timer(&self, now: Instant) -> Option<u64> {
        let mut run = self.shared.run.borrow_mut();
        let timers = &mut run.as_mut()?.timers;
        let (&(due, id), ()) = timers.iter().next()?;
        if due > now {
            return None;
        }
        timers.remove(&(due, id));
        Some(id)
    }

    /// A side request came back: record it, then settle the script's promise.
    fn complete_send(&self, ctx: &Ctx<'_>, (generation, id, result): SendMessage) {
        if generation != self.shared.generation.get() {
            return;
        }
        let entry = {
            let mut run = self.shared.run.borrow_mut();
            let Some(state) = run.as_mut() else { return };
            let Some(entry) = state.sends.remove(&id) else {
                return;
            };
            if let Ok(outcome) = &result {
                let record = SideRequestRecord {
                    method: outcome.method.clone(),
                    url: outcome.final_url.clone(),
                    status_code: outcome.status_code,
                    status_message: outcome.status_message.clone(),
                    message: outcome.message.clone(),
                    ok: outcome.ok,
                    duration_ms: outcome.duration_ms,
                };
                if let Some(observer) = &state.observer {
                    observer.on_side_request(&record);
                }
                state.outcome.side_requests.push(record);
            }
            entry
        };
        let settled = (|| -> rquickjs::Result<()> {
            let (resolve, reject) = (entry.0.restore(ctx)?, entry.1.restore(ctx)?);
            match result {
                Ok(outcome) => resolve.call((json_value(ctx, &OutcomeJs::from(&outcome))?,)),
                Err(error) => reject.call((self.shared.preman_value(ctx, &error)?,)),
            }
        })();
        let _ = settled.catch(ctx);
    }

    /// Lets no job, timer or side request of this run reach the next, and puts the module
    /// realm's globals back; the script realm goes with the run.
    fn finish_run(&self, ctx: &Ctx<'_>) {
        let _ = self.shared.call::<()>(ctx, "cleanup", ()).catch(ctx);
        let _ = self.shared.module_call::<()>(ctx, "cleanup", ()).catch(ctx);
        self.deadline.set(Some(Instant::now()));
        for _ in 0..MAX_LEFTOVER_JOBS {
            if !ctx.execute_pending_job() {
                break;
            }
        }
        self.deadline.set(None);
        self.interrupted.set(false);
        if let Some(state) = self.shared.run.borrow_mut().as_mut() {
            state.sends.clear();
            state.timers.clear();
        }
        self.shared.internals.borrow_mut().take();
    }
}

/// Globals QuickJS has and a Node vm context does not, from the realm of `ctx`.
pub(crate) fn remove_engine_globals(ctx: &Ctx<'_>) -> rquickjs::Result<()> {
    let globals = ctx.globals();
    for name in ENGINE_ONLY_GLOBALS {
        globals.remove(name)?;
    }
    Ok(())
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        // Persistent values must go before the runtime that owns them.
        self.shared.run.borrow_mut().take();
        self.shared.modules.borrow_mut().clear();
        self.shared.internals.borrow_mut().take();
        self.shared.module_internals.borrow_mut().take();
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RunConfig<'a> {
    request_name: &'a str,
    event_name: &'a str,
    iteration: u32,
    iteration_count: u32,
    origin_label: &'a str,
    inherited: bool,
    safe_eval: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    response: Option<ResponseConfig<'a>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ResponseConfig<'a> {
    protocol: &'static str,
    code: i64,
    code_name: &'a str,
    message: &'a str,
    duration_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    response: Option<&'a serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    body: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    headers: Option<&'a IndexMap<String, HeaderValue>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    metadata: Option<&'a IndexMap<String, HeaderValue>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    trailers: Option<&'a IndexMap<String, HeaderValue>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    records: Option<Records<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    read: Option<&'a ReadCounts>,
    #[serde(skip_serializing_if = "Option::is_none")]
    response_size: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    messages: Option<&'a [serde_json::Value]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sql: Option<&'a serde_json::Value>,
}

/// A produce's records, or a read's body spliced into the config as the JSON it already is.
#[derive(Serialize)]
#[serde(untagged)]
enum Records<'a> {
    Values(&'a [serde_json::Value]),
    Body(&'a RawValue),
}

impl<'a> From<&'a ScriptResponse> for ResponseConfig<'a> {
    fn from(response: &'a ScriptResponse) -> Self {
        match response {
            ScriptResponse::Grpc {
                code,
                code_name,
                message,
                duration_ms,
                response,
                messages,
                metadata,
                trailers,
            } => Self {
                protocol: "grpc",
                code: *code,
                code_name,
                message,
                duration_ms: *duration_ms,
                response: response.as_ref(),
                body: None,
                headers: None,
                metadata: Some(metadata),
                trailers: Some(trailers),
                records: None,
                read: None,
                response_size: None,
                messages: messages.as_deref(),
                sql: None,
            },
            ScriptResponse::Http {
                code,
                code_name,
                message,
                duration_ms,
                body,
                headers,
            } => Self {
                protocol: "http",
                code: *code,
                code_name,
                message,
                duration_ms: *duration_ms,
                response: None,
                body: Some(body),
                headers: Some(headers),
                metadata: None,
                trailers: None,
                records: None,
                read: None,
                response_size: None,
                messages: None,
                sql: None,
            },
            ScriptResponse::Kafka {
                code,
                code_name,
                message,
                duration_ms,
                records,
            } => Self {
                protocol: "kafka",
                code: *code,
                code_name,
                message,
                duration_ms: *duration_ms,
                response: None,
                body: None,
                headers: None,
                metadata: None,
                trailers: None,
                records: Some(Records::Values(records)),
                read: None,
                response_size: None,
                messages: None,
                sql: None,
            },
            ScriptResponse::KafkaRead {
                code,
                code_name,
                message,
                duration_ms,
                body,
                read,
            } => Self {
                protocol: "kafka",
                code: *code,
                code_name,
                message,
                duration_ms: *duration_ms,
                response: None,
                body: None,
                headers: None,
                metadata: None,
                trailers: None,
                // Checked, not parsed into values: a body that is not JSON (never one the
                // runner built) reads as no records rather than breaking the config.
                records: serde_json::from_str::<&RawValue>(body)
                    .ok()
                    .map(Records::Body),
                read: Some(read),
                response_size: Some(body.len()),
                messages: None,
                sql: None,
            },
            ScriptResponse::Sql {
                code,
                code_name,
                message,
                duration_ms,
                records,
                result,
            } => Self {
                protocol: "sql",
                code: *code,
                code_name,
                message,
                duration_ms: *duration_ms,
                response: None,
                body: None,
                headers: None,
                metadata: None,
                trailers: None,
                records: Some(Records::Values(records)),
                read: None,
                response_size: None,
                messages: None,
                sql: Some(result),
            },
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OutcomeJs<'a> {
    method: &'a str,
    final_url: &'a str,
    status_code: u16,
    status_message: &'a str,
    message: &'a str,
    ok: bool,
    duration_ms: u64,
    body: &'a str,
    headers: &'a IndexMap<String, HeaderValue>,
}

impl<'a> From<&'a HttpOutcome> for OutcomeJs<'a> {
    fn from(o: &'a HttpOutcome) -> Self {
        Self {
            method: &o.method,
            final_url: &o.final_url,
            status_code: o.status_code,
            status_message: &o.status_message,
            message: &o.message,
            ok: o.ok,
            duration_ms: o.duration_ms,
            body: &o.body,
            headers: &o.headers,
        }
    }
}

fn scope_of(ctx: &Ctx<'_>, name: &str) -> rquickjs::Result<Scope> {
    Scope::parse(name).ok_or_else(|| js_error(ctx, &format!("unknown variable scope {name}")))
}

/// The `host` object `js/pm.ts` `create` receives.
fn host_object<'js>(ctx: &Ctx<'js>, shared: &Rc<Shared>) -> rquickjs::Result<Object<'js>> {
    let host = Object::new(ctx.clone())?;
    macro_rules! hook {
        ($name:literal, |$shared:ident| $body:expr) => {{
            let $shared = shared.clone();
            host.set($name, Function::new(ctx.clone(), $body)?)?;
        }};
    }
    hook!("storeGet", |s| {
        move |ctx: Ctx<'js>, scope: Option<String>, key: String| {
            s.with_run(&ctx, |run| match scope {
                None => run.store.get(&key).map(str::to_string),
                Some(scope) => Scope::parse(&scope)
                    .and_then(|scope| run.store.get_in(scope, &key).map(str::to_string)),
            })
        }
    });
    hook!("storeSet", |s| {
        move |ctx: Ctx<'js>, scope: String, key: String, value: String| {
            let scope = scope_of(&ctx, &scope)?;
            s.with_run(&ctx, |run| run.store.set(scope, &key, value))
        }
    });
    hook!("storeUnset", |s| {
        move |ctx: Ctx<'js>, scope: String, key: String| {
            let scope = scope_of(&ctx, &scope)?;
            s.with_run(&ctx, |run| run.store.unset(scope, &key))
        }
    });
    hook!("storeSnapshot", |s| move |ctx: Ctx<'js>, scope: String| {
        let scope = scope_of(&ctx, &scope)?;
        let snapshot = s.with_run(&ctx, |run| run.store.snapshot(scope))?;
        object_of(&ctx, snapshot)
    });
    hook!("replaceIn", |s| move |ctx: Ctx<'js>, text: String| {
        let resolved = {
            let run = s.run.borrow();
            let state = run
                .as_ref()
                .ok_or_else(|| js_error(&ctx, "the script has already finished"))?;
            let mut source = s.dynamic.borrow_mut();
            interpolate(
                &text,
                &state.store,
                &mut DynamicSamples::new(),
                source.as_mut(),
            )
        };
        resolved.map(|r| r.text).map_err(|e| s.throw(&ctx, &e))
    });
    hook!("log", |s| move |ctx: Ctx<'js>,
                           level: String,
                           text: String| {
        s.with_run(&ctx, |run| {
            let line = ConsoleLine {
                level,
                text,
                origin: run.origin.clone(),
            };
            if let Some(observer) = &run.observer {
                observer.on_log(&line);
            }
            run.outcome.logs.push(line);
        })
    });
    hook!("test", |s| {
        move |ctx: Ctx<'js>, name: String, status: String, error: Option<String>| {
            let status = match status.as_str() {
                "passed" => TestStatus::Passed,
                "failed" => TestStatus::Failed,
                _ => TestStatus::Skipped,
            };
            s.with_run(&ctx, |run| {
                let result = TestResult {
                    name,
                    status,
                    error,
                    origin: run.origin.clone(),
                };
                if let Some(observer) = &run.observer {
                    observer.on_test(&result);
                }
                run.outcome.tests.push(result);
            })
        }
    });
    hook!("gathered", |s| move |ctx: Ctx<'js>| s
        .with_run(&ctx, |run| run.gathered()));
    hook!("loadModule", |s| move |ctx: Ctx<'js>, name: Value<'js>| {
        let name = name.as_string().and_then(|n| n.to_string().ok());
        s.load_module(&ctx, name.as_deref())
    });
    hook!("setTimer", |s| move |ctx: Ctx<'js>, ms: f64| {
        let id = s.next_id.get();
        s.next_id.set(id + 1);
        let due = Instant::now() + Duration::from_millis(ms.max(0.0) as u64);
        s.with_run(&ctx, |run| run.timers.insert((due, id), ()))?;
        Ok::<_, rquickjs::Error>(id as f64)
    });
    hook!("clearTimer", |s| move |ctx: Ctx<'js>, id: Value<'js>| {
        let id = id.as_number().map(|n| n as u64);
        s.with_run(&ctx, |run| {
            run.timers.retain(|(_, timer), ()| Some(*timer) != id)
        })
    });
    hook!("cookieGet", |s| move |ctx: Ctx<'js>, name: String| s
        .with_run(&ctx, |run| run.http.cookie(&name)));
    hook!("cookieObject", |s| move |ctx: Ctx<'js>| {
        let cookies = s.with_run(&ctx, |run| run.http.cookies())?;
        object_of(&ctx, cookies)
    });
    host.set("randomBytes", random_bytes_hook(ctx)?)?;
    host.set("localTimeZone", local_time_zone_hook(ctx)?)?;
    hook!("urlParse", |s| {
        move |ctx: Ctx<'js>, input: String, base: Option<String>| {
            let _ = &s;
            let parsed = match base {
                None => url::Url::parse(&input).ok(),
                Some(base) => url::Url::parse(&base)
                    .ok()
                    .and_then(|b| b.join(&input).ok()),
            };
            url_parts(&ctx, parsed)
        }
    });
    hook!("urlSet", |s| move |ctx: Ctx<'js>,
                              href: String,
                              field: String,
                              value: String| {
        let _ = &s;
        url_parts(&ctx, url_set(&href, &field, &value))
    });
    hook!("req", |s| {
        move |ctx: Ctx<'js>, op: String, args: Rest<Value<'js>>| {
            let outcome = {
                let mut run = s.run.borrow_mut();
                let state = run
                    .as_mut()
                    .ok_or_else(|| js_error(&ctx, "the script has already finished"))?;
                request_op(&ctx, &mut state.request, &op, &args.0)
            };
            match outcome {
                Ok(value) => value,
                Err(error) => Err(s.throw(&ctx, &error)),
            }
        }
    });
    hook!("send", |s| move |ctx: Ctx<'js>, input: String| {
        let (promise, resolve, reject) = ctx.promise()?;
        let prepared = {
            let run = s.run.borrow();
            let state = run
                .as_ref()
                .ok_or_else(|| js_error(&ctx, "the script has already finished"))?;
            let input: SendInput =
                serde_json::from_str(&input).map_err(|e| js_error(&ctx, &e.to_string()))?;
            let mut source = s.dynamic.borrow_mut();
            prepare_call(
                &input,
                &state.store,
                source.as_mut(),
                state.http.as_ref(),
                state.side_timeout_ms,
            )
            .map(|call| (call, state.http.clone()))
        };
        match prepared {
            Err(error) => {
                reject.call::<_, ()>((s.preman_value(&ctx, &error)?,))?;
            }
            Ok((call, http)) => {
                let id = s.next_id.get();
                s.next_id.set(id + 1);
                let saved = (
                    Persistent::save(&ctx, resolve),
                    Persistent::save(&ctx, reject),
                );
                s.with_run(&ctx, |run| run.sends.insert(id, saved))?;
                let (sender, generation) = (s.sender.clone(), s.generation.get());
                http.invoke(
                    call,
                    Box::new(move |result| drop(sender.send((generation, id, result)))),
                );
            }
        }
        Ok::<_, rquickjs::Error>(promise)
    });
    Ok(host)
}
