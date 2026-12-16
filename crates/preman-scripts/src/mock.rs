//! A code mock's realm (record 125): one QuickJS runtime and one realm that live as long as the
//! mock runs, so what a mock keeps in module scope lasts from one call to the next as it does in
//! Node. `js/pm.ts` gives the realm its console, Buffer, URL and timers; `js/mock.ts` adds the
//! `http` server, the Node modules a mock usually requires and `pm`.
//!
//! The realm is not `Send`: it is made on the thread that drives it. Calls run one at a time;
//! [`MockRealm::call`] hands one to the handler and drives jobs and timers until the handler ends
//! the response, throws, or can no longer answer.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::time::{Duration, Instant};

use rquickjs::{
    CatchResultExt, CaughtError, Context, Ctx, Function, Module, Object, Persistent, Runtime,
    TypedArray, Value,
};
use serde::Serialize;

use crate::modules::{MOCK_SOURCE, bundle_for, load_failure, mock_cannot_require};
use crate::sandbox::{
    boot, eval_options, js_error, local_time_zone_hook, random_bytes_hook, remove_engine_globals,
    url_parts, url_set,
};

/// The most memory one mock's realm may hold; past it the allocation fails inside the script.
pub const MOCK_MEMORY_LIMIT: usize = 64 * 1024 * 1024;
/// How long a call may wait on the handler's timers before it is answered for the handler.
pub const MOCK_CALL_TIMEOUT: Duration = Duration::from_secs(30);
/// The session `pm.state` uses outside a call: a mock's top level and its timers.
pub const SHARED_SESSION: &str = "shared";
const MOCK_MODULE: &str = "sandbox:mock";
/// A scenario's file runs as the body of a CommonJS module function, on the same first line, so
/// an error's line is the file's line.
const FILE_OPEN: &str = "(function (require, module, exports, __filename, __dirname) {";
const FILE_CLOSE: &str = "\n})";
const OUT_OF_MEMORY: &str = "out of memory";

/// What a mock's realm is made with.
#[derive(Clone, Debug)]
pub struct MockRealmOptions {
    /// The port the listener is bound to: `process.env.PORT`.
    pub port: u16,
    /// The mock's folder, absolute: `process.cwd()`.
    pub folder: String,
    /// `pm.environment`'s starting values.
    pub environment: BTreeMap<String, String>,
    /// `pm.globals`' starting values.
    pub globals: BTreeMap<String, String>,
    /// How long the script may run without yielding before it is stopped.
    pub timeout: Duration,
    /// How long a call may wait on timers before it is answered for the handler.
    pub call_timeout: Duration,
    pub memory_limit: usize,
}

impl MockRealmOptions {
    pub fn new(port: u16, folder: impl Into<String>) -> Self {
        MockRealmOptions {
            port,
            folder: folder.into(),
            environment: BTreeMap::new(),
            globals: BTreeMap::new(),
            timeout: Duration::from_millis(crate::sandbox::DEFAULT_TIMEOUT_MS),
            call_timeout: MOCK_CALL_TIMEOUT,
            memory_limit: MOCK_MEMORY_LIMIT,
        }
    }
}

/// Where `pm.state` lives; the realm only forwards each call. `args` is a JSON array.
pub trait MockStateHost {
    fn state(
        &self,
        session: &str,
        op: &str,
        key: Option<&str>,
        args: &str,
    ) -> Result<StateReply, String>;
}

/// What a `pm.state` call answers, and the line it adds to the call's notes when it changed
/// something.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StateReply {
    /// JSON, or `None` for `undefined`.
    pub value: Option<String>,
    pub note: Option<MockNote>,
}

impl From<Option<String>> for StateReply {
    fn from(value: Option<String>) -> Self {
        StateReply { value, note: None }
    }
}

/// One call, as the handler's `req` reads it.
#[derive(Clone, Debug, Default)]
pub struct MockRequest {
    pub scenario: String,
    pub session: String,
    pub method: String,
    /// The path and the query, as the request line had them.
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub remote_address: String,
    pub remote_port: u16,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CallHead<'a> {
    method: &'a str,
    url: &'a str,
    headers: &'a [(String, String)],
    remote_address: &'a str,
    remote_port: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MockResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// How a call ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MockEnd {
    Answered(MockResponse),
    /// The handler threw, or its promise rejected, before it answered.
    Failed {
        message: String,
        stack: Option<String>,
    },
    /// Nothing left to run could answer: no timer, no job.
    NoAnswer,
    /// The handler's timers ran past the call timeout.
    TimedOut,
    /// The script ran past its time without yielding; the realm cannot be trusted after it.
    Interrupted,
    /// The realm ran out of memory; it cannot be trusted after it.
    OutOfMemory,
}

impl MockEnd {
    /// The realm has to be made again before the next call.
    pub fn spoils_realm(&self) -> bool {
        matches!(self, MockEnd::Interrupted | MockEnd::OutOfMemory)
    }
}

/// A line the script wrote while a call ran or between calls: console output, a `pm.test`
/// result, or an error after the answer left.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MockNote {
    /// log, info, warn, error or debug for the console; passed, failed or skipped for a test.
    pub kind: String,
    pub text: String,
    pub detail: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MockCallReport {
    pub end: MockEnd,
    pub notes: Vec<MockNote>,
}

/// What a scenario's file did when it ran.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MockLoad {
    pub notes: Vec<MockNote>,
}

/// Why a scenario's file did not load.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MockLoadError {
    pub message: String,
    pub notes: Vec<MockNote>,
    /// The realm ran past its time or memory while loading and has to be made again.
    pub spoiled: bool,
}

struct Slot {
    id: u64,
    answer: Option<MockResponse>,
    failure: Option<(String, Option<String>)>,
}

struct Shared {
    internals: RefCell<Option<Persistent<Object<'static>>>>,
    mock: RefCell<Option<Persistent<Object<'static>>>>,
    modules: RefCell<HashMap<&'static str, Persistent<Value<'static>>>>,
    timers: RefCell<BTreeMap<(Instant, u64), ()>>,
    next_id: Cell<u64>,
    notes: RefCell<Vec<MockNote>>,
    slot: RefCell<Option<Slot>>,
    session: RefCell<String>,
    state: Rc<dyn MockStateHost>,
}

impl Shared {
    fn note(&self, kind: &str, text: String, detail: Option<String>) {
        self.notes.borrow_mut().push(MockNote {
            kind: kind.to_string(),
            text,
            detail,
        });
    }

    fn internals<'js>(&self, ctx: &Ctx<'js>) -> rquickjs::Result<Object<'js>> {
        let saved = self.internals.borrow().clone();
        saved
            .ok_or_else(|| js_error(ctx, "the mock realm is not ready"))?
            .restore(ctx)
    }

    fn mock<'js>(&self, ctx: &Ctx<'js>) -> rquickjs::Result<Object<'js>> {
        let saved = self.mock.borrow().clone();
        saved
            .ok_or_else(|| js_error(ctx, "the mock realm is not ready"))?
            .restore(ctx)
    }

    fn load_module<'js>(&self, ctx: &Ctx<'js>, name: Option<&str>) -> rquickjs::Result<Value<'js>> {
        let Ok(bundle) = bundle_for(name) else {
            let asked = name.unwrap_or_default();
            return Err(throw_message(ctx, &mock_cannot_require(asked)));
        };
        let cached = self.modules.borrow().get(bundle.name).cloned();
        if let Some(saved) = cached {
            return saved.restore(ctx);
        }
        let loaded = (|| {
            let factory: Function = ctx.eval_with_options(
                bundle.source,
                eval_options(format!("sandbox:{}", bundle.name)),
            )?;
            let instantiate: Function = self.internals(ctx)?.get("instantiate")?;
            instantiate.call::<_, Value>((factory,))
        })();
        let exports = match loaded.catch(ctx) {
            Ok(exports) => exports,
            Err(caught) => {
                let failure = load_failure(bundle.name, &caught_text(caught).0);
                let text = format!("{}: {}", failure.message, failure.details.join(" "));
                return Err(throw_message(ctx, &text));
            }
        };
        self.modules
            .borrow_mut()
            .insert(bundle.name, Persistent::save(ctx, exports.clone()));
        Ok(exports)
    }
}

/// A running code mock's realm. Dropping it drops everything the mock kept.
pub struct MockRealm {
    shared: Rc<Shared>,
    deadline: Rc<Cell<Option<Instant>>>,
    interrupted: Rc<Cell<bool>>,
    timeout: Duration,
    call_timeout: Duration,
    context: Context,
    _runtime: Runtime,
}

impl MockRealm {
    pub fn new(options: &MockRealmOptions, state: Rc<dyn MockStateHost>) -> Result<Self, String> {
        let runtime = Runtime::new().map_err(|e| e.to_string())?;
        runtime.set_memory_limit(options.memory_limit);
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
        let context = Context::full(&runtime).map_err(|e| e.to_string())?;
        let shared = Rc::new(Shared {
            internals: RefCell::new(None),
            mock: RefCell::new(None),
            modules: RefCell::new(HashMap::new()),
            timers: RefCell::new(BTreeMap::new()),
            next_id: Cell::new(1),
            notes: RefCell::new(Vec::new()),
            slot: RefCell::new(None),
            session: RefCell::new(SHARED_SESSION.to_string()),
            state,
        });
        context.with(|ctx| {
            let made = (|| {
                let host = host_object(&ctx, &shared)?;
                let internals = boot(&ctx, host.clone())?;
                shared
                    .internals
                    .replace(Some(Persistent::save(&ctx, internals.clone())));
                remove_engine_globals(&ctx)?;
                let seal: Function = internals.get("seal")?;
                seal.call::<_, ()>(())?;
                let (module, evaluated) =
                    Module::declare(ctx.clone(), MOCK_MODULE, MOCK_SOURCE)?.eval()?;
                evaluated.finish::<()>()?;
                let create: Function = module.namespace()?.get("create")?;
                let mock: Object = create.call((host, internals))?;
                shared
                    .mock
                    .replace(Some(Persistent::save(&ctx, mock.clone())));
                let config = Object::new(ctx.clone())?;
                config.set("port", options.port)?;
                config.set("folder", options.folder.as_str())?;
                config.set("environment", string_map(&ctx, &options.environment)?)?;
                config.set("globals", string_map(&ctx, &options.globals)?)?;
                let configure: Function = mock.get("configure")?;
                configure.call::<_, ()>((config,))
            })();
            made.catch(&ctx)
                .map_err(|e| format!("the mock realm could not start: {e}"))
        })?;
        Ok(MockRealm {
            shared,
            deadline,
            interrupted,
            timeout: options.timeout,
            call_timeout: options.call_timeout,
            context,
            _runtime: runtime,
        })
    }

    /// Runs a scenario's file. `file` names it in errors and stacks, `absolute` is its
    /// `__filename`. The first server the file makes answers the scenario's calls.
    pub fn load(
        &mut self,
        scenario: &str,
        file: &str,
        absolute: &str,
        source: &str,
    ) -> Result<MockLoad, MockLoadError> {
        self.shared.notes.borrow_mut().clear();
        *self.shared.session.borrow_mut() = SHARED_SESSION.to_string();
        self.interrupted.set(false);
        let dirname = absolute
            .rsplit_once('/')
            .map_or(".", |(folder, _)| folder)
            .to_string();
        let ran = self.context.with(|ctx| {
            self.arm();
            let ran = (|| {
                let factory: Function = ctx.eval_with_options(
                    format!("{FILE_OPEN}{source}{FILE_CLOSE}"),
                    eval_options(file.to_string()),
                )?;
                let load: Function = self.shared.mock(&ctx)?.get("load")?;
                load.call::<_, bool>((scenario, factory, absolute, dirname.as_str()))
            })();
            let ran = ran.catch(&ctx).map_err(caught_text);
            self.disarm();
            ran
        });
        let made_server = match ran {
            Ok(made) => made,
            Err((message, _)) => return Err(self.load_error(message)),
        };
        // `server.listen`'s callback and the file's own promises settle before the first call.
        self.settle(Instant::now());
        if self.spoiled() {
            return Err(self.load_error(self.spoiled_message()));
        }
        if !made_server {
            return Err(self.load_error(format!(
                "{file} made no server: a code mock calls http.createServer"
            )));
        }
        Ok(MockLoad {
            notes: self.take_notes(),
        })
    }

    /// Hands one call to the scenario's handler and drives it until it ends.
    pub fn call(&mut self, request: &MockRequest) -> MockCallReport {
        self.shared.notes.borrow_mut().clear();
        self.interrupted.set(false);
        let id = self.shared.next_id.get();
        self.shared.next_id.set(id + 1);
        *self.shared.session.borrow_mut() = request.session.clone();
        self.shared.slot.replace(Some(Slot {
            id,
            answer: None,
            failure: None,
        }));
        let head = CallHead {
            method: &request.method,
            url: &request.url,
            headers: &request.headers,
            remote_address: &request.remote_address,
            remote_port: request.remote_port,
        };
        let head = serde_json::to_string(&head).unwrap_or_default();
        let dispatched = self.context.with(|ctx| {
            self.arm();
            let dispatched = (|| {
                let dispatch: Function = self.shared.mock(&ctx)?.get("dispatch")?;
                let body = TypedArray::<u8>::new(ctx.clone(), request.body.clone())?;
                dispatch.call::<_, ()>((id as f64, request.scenario.as_str(), head, body))
            })();
            let dispatched = dispatched.catch(&ctx).map_err(caught_text);
            self.disarm();
            dispatched
        });
        if let Err((message, stack)) = dispatched {
            self.fail_slot(message, stack);
        }
        let end = self.drive(Instant::now() + self.call_timeout);
        // What the handler does after it answered still belongs to this call.
        if !end.spoils_realm() {
            self.settle(Instant::now());
        }
        let end = if self.spoiled() && !end.spoils_realm() {
            self.spoiled_end()
        } else {
            end
        };
        self.shared.slot.replace(None);
        *self.shared.session.borrow_mut() = SHARED_SESSION.to_string();
        MockCallReport {
            end,
            notes: self.take_notes(),
        }
    }

    /// When the next timer the mock set is due, if it set one.
    pub fn next_timer(&self) -> Option<Instant> {
        self.shared
            .timers
            .borrow()
            .keys()
            .next()
            .map(|(due, _)| *due)
    }

    /// Fires the timers due by now, between calls. `true` when the realm has to be made again.
    pub fn run_timers(&mut self) -> (Vec<MockNote>, bool) {
        self.shared.notes.borrow_mut().clear();
        self.interrupted.set(false);
        self.settle(Instant::now());
        (self.take_notes(), self.spoiled())
    }

    fn drive(&self, until: Instant) -> MockEnd {
        loop {
            self.run_jobs();
            if self.spoiled() {
                return self.spoiled_end();
            }
            if let Some(end) = self.slot_end() {
                return end;
            }
            let now = Instant::now();
            if self.fire_due(now) {
                continue;
            }
            let Some(next) = self.next_timer() else {
                return MockEnd::NoAnswer;
            };
            if now >= until {
                return MockEnd::TimedOut;
            }
            std::thread::sleep(next.min(until).saturating_duration_since(now));
        }
    }

    /// Runs the jobs and the timers already due, without waiting for later ones.
    fn settle(&self, now: Instant) {
        loop {
            self.run_jobs();
            if self.spoiled() || !self.fire_due(now) {
                return;
            }
        }
    }

    fn run_jobs(&self) {
        self.context.with(|ctx| {
            self.arm();
            while ctx.execute_pending_job() {
                if self.interrupted.get() {
                    break;
                }
                self.arm();
            }
            self.disarm();
        });
    }

    /// Fires one due timer; `false` when none is due.
    fn fire_due(&self, now: Instant) -> bool {
        let due = {
            let mut timers = self.shared.timers.borrow_mut();
            let first = timers.keys().next().copied();
            match first {
                Some((at, id)) if at <= now => {
                    timers.remove(&(at, id));
                    Some(id)
                }
                _ => None,
            }
        };
        let Some(id) = due else { return false };
        self.context.with(|ctx| {
            self.arm();
            let fired = (|| {
                let fire: Function = self.shared.internals(&ctx)?.get("fireTimer")?;
                fire.call::<_, ()>((id as f64,))
            })();
            if let Err(caught) = fired.catch(&ctx) {
                let (message, _) = caught_text(caught);
                self.shared.note("error", message, None);
            }
            self.disarm();
        });
        true
    }

    fn slot_end(&self) -> Option<MockEnd> {
        let slot = self.shared.slot.borrow();
        let slot = slot.as_ref()?;
        if let Some(answer) = &slot.answer {
            return Some(MockEnd::Answered(answer.clone()));
        }
        slot.failure
            .as_ref()
            .map(|(message, stack)| MockEnd::Failed {
                message: message.clone(),
                stack: stack.clone(),
            })
    }

    fn fail_slot(&self, message: String, stack: Option<String>) {
        if let Some(slot) = self.shared.slot.borrow_mut().as_mut()
            && slot.answer.is_none()
            && slot.failure.is_none()
        {
            slot.failure = Some((message, stack));
        }
    }

    fn arm(&self) {
        self.deadline.set(Some(Instant::now() + self.timeout));
    }

    fn disarm(&self) {
        self.deadline.set(None);
    }

    fn spoiled(&self) -> bool {
        self.interrupted.get() || self.out_of_memory()
    }

    fn out_of_memory(&self) -> bool {
        self.shared
            .notes
            .borrow()
            .iter()
            .any(|note| note.kind == "error" && note.text.contains(OUT_OF_MEMORY))
            || self.shared.slot.borrow().as_ref().is_some_and(|slot| {
                slot.failure
                    .as_ref()
                    .is_some_and(|(message, _)| message.contains(OUT_OF_MEMORY))
            })
    }

    fn spoiled_end(&self) -> MockEnd {
        if self.interrupted.get() {
            MockEnd::Interrupted
        } else {
            MockEnd::OutOfMemory
        }
    }

    fn spoiled_message(&self) -> String {
        if self.interrupted.get() {
            format!("the script ran past {}ms", self.timeout.as_millis())
        } else {
            OUT_OF_MEMORY.to_string()
        }
    }

    fn load_error(&self, message: String) -> MockLoadError {
        MockLoadError {
            message,
            notes: self.take_notes(),
            spoiled: self.spoiled(),
        }
    }

    fn take_notes(&self) -> Vec<MockNote> {
        std::mem::take(&mut *self.shared.notes.borrow_mut())
    }
}

impl Drop for MockRealm {
    fn drop(&mut self) {
        // Persistent values must go before the runtime that owns them.
        self.shared.modules.borrow_mut().clear();
        self.shared.mock.borrow_mut().take();
        self.shared.internals.borrow_mut().take();
    }
}

fn host_object<'js>(ctx: &Ctx<'js>, shared: &Rc<Shared>) -> rquickjs::Result<Object<'js>> {
    let host = Object::new(ctx.clone())?;
    macro_rules! hook {
        ($name:literal, |$shared:ident| $body:expr) => {{
            let $shared = shared.clone();
            host.set($name, Function::new(ctx.clone(), $body)?)?;
        }};
    }
    hook!("log", |s| move |level: String, text: String| {
        s.note(&level, text, None);
    });
    hook!("test", |s| {
        move |name: String, status: String, error: Option<String>| {
            s.note(&status, name, error);
        }
    });
    hook!("loadModule", |s| move |ctx: Ctx<'js>, name: Value<'js>| {
        let name = name.as_string().and_then(|n| n.to_string().ok());
        s.load_module(&ctx, name.as_deref())
    });
    hook!("setTimer", |s| move |ms: f64| {
        let id = s.next_id.get();
        s.next_id.set(id + 1);
        let due = Instant::now() + Duration::from_millis(ms.max(0.0) as u64);
        s.timers.borrow_mut().insert((due, id), ());
        id as f64
    });
    hook!("clearTimer", |s| move |id: Value<'js>| {
        let id = id.as_number().map(|n| n as u64);
        s.timers
            .borrow_mut()
            .retain(|(_, timer), ()| Some(*timer) != id);
    });
    host.set("randomBytes", random_bytes_hook(ctx)?)?;
    host.set("localTimeZone", local_time_zone_hook(ctx)?)?;
    host.set(
        "urlParse",
        Function::new(
            ctx.clone(),
            |ctx: Ctx<'js>, input: String, base: Option<String>| {
                let parsed = match base {
                    None => url::Url::parse(&input).ok(),
                    Some(base) => url::Url::parse(&base)
                        .ok()
                        .and_then(|b| b.join(&input).ok()),
                };
                url_parts(&ctx, parsed)
            },
        )?,
    )?;
    host.set(
        "urlSet",
        Function::new(
            ctx.clone(),
            |ctx: Ctx<'js>, href: String, field: String, value: String| {
                url_parts(&ctx, url_set(&href, &field, &value))
            },
        )?,
    )?;
    hook!("respond", |s| {
        move |id: f64, status: f64, headers: Vec<Vec<String>>, body: String| {
            let mut slot = s.slot.borrow_mut();
            let Some(slot) = slot.as_mut().filter(|slot| slot.id == id as u64) else {
                // A call that already ended; what it writes now has nowhere to go.
                return;
            };
            if slot.answer.is_some() || slot.failure.is_some() {
                return;
            }
            let status = if (100.0..1000.0).contains(&status) {
                status as u16
            } else {
                500
            };
            slot.answer = Some(MockResponse {
                status,
                headers: headers
                    .into_iter()
                    .filter_map(|pair| match <[String; 2]>::try_from(pair) {
                        Ok([key, value]) => Some((key, value)),
                        Err(_) => None,
                    })
                    .collect(),
                // `latin1`: one char per byte, the cheapest way bytes cross without `unsafe`.
                body: body.chars().map(|c| c as u32 as u8).collect(),
            });
        }
    });
    hook!("fail", |s| {
        move |id: f64, message: String, stack: Option<String>| {
            let answered = {
                let mut slot = s.slot.borrow_mut();
                match slot.as_mut().filter(|slot| slot.id == id as u64) {
                    Some(slot) if slot.answer.is_none() && slot.failure.is_none() => {
                        slot.failure = Some((message.clone(), stack.clone()));
                        false
                    }
                    _ => true,
                }
            };
            // After the answer left, a throw is the call's error line, as Node logs it.
            if answered {
                s.note("error", message, stack);
            }
        }
    });
    hook!("state", |s| {
        move |ctx: Ctx<'js>, op: String, key: Option<String>, args: String| {
            let session = s.session.borrow().clone();
            let reply = s
                .state
                .state(&session, &op, key.as_deref(), &args)
                .map_err(|message| throw_message(&ctx, &message))?;
            if let Some(note) = reply.note {
                s.notes.borrow_mut().push(note);
            }
            Ok::<_, rquickjs::Error>(reply.value)
        }
    });
    Ok(host)
}

fn string_map<'js>(
    ctx: &Ctx<'js>,
    values: &BTreeMap<String, String>,
) -> rquickjs::Result<Object<'js>> {
    let object = Object::new(ctx.clone())?;
    for (key, value) in values {
        object.set(key.as_str(), value.as_str())?;
    }
    Ok(object)
}

/// Throws a plain `Error` with `message`.
fn throw_message(ctx: &Ctx<'_>, message: &str) -> rquickjs::Error {
    let made = (|| {
        let error: Function = ctx.globals().get("Error")?;
        error.call::<_, Value>((message,))
    })();
    match made {
        Ok(value) => ctx.throw(value),
        Err(failed) => failed,
    }
}

/// A caught JavaScript error as its message and stack.
fn caught_text(caught: CaughtError<'_>) -> (String, Option<String>) {
    match caught {
        CaughtError::Exception(exception) => {
            let message = exception.message().unwrap_or_default();
            let name = exception
                .get::<_, Option<String>>("name")
                .ok()
                .flatten()
                .filter(|name| name != "Error");
            let message = match name {
                Some(name) => format!("{name}: {message}"),
                None => message,
            };
            let stack = exception
                .stack()
                .map(|stack| stack.trim_end().to_string())
                .filter(|stack| !stack.is_empty());
            (message, stack)
        }
        CaughtError::Value(value) => {
            let text = value
                .as_string()
                .and_then(|text| text.to_string().ok())
                .unwrap_or_else(|| format!("{value:?}"));
            (text, None)
        }
        CaughtError::Error(error) => (error.to_string(), None),
    }
}
