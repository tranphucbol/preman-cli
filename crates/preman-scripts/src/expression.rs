//! Flow scripts: the expressions of Evaluate, If and Condition (record 110).
//!
//! A flow script is not a request script. It reads its variables as globals, its value is the
//! completion value of its last statement, as `eval` gives it, and it has no `pm` beyond
//! `pm.test` and `pm.expect`. So it gets a runtime of its own, lighter than [`crate::Sandbox`]:
//! one QuickJS runtime whose library realm holds sucrase and chai, and a fresh realm per job, so
//! nothing a script sets reaches the next.
//!
//! [`Expressions`] is `!Send`, as every QuickJS value is. [`ScriptHost`] is the `Send` handle a
//! flow run keeps: a thread that owns one and takes jobs over a channel.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use indexmap::IndexMap;
use preman_errors::PremanError;
use rquickjs::{
    CatchResultExt, CaughtError, Context, Ctx, Function, Object, Persistent, Runtime, Value,
};
use serde::Deserialize;

use crate::chain::ScriptOrigin;
use crate::sandbox::{SCRIPT_CLOSE, SCRIPT_OPEN, eval_options};
use crate::tests::{TestResult, TestStatus};

const SUCRASE: &str = include_str!("js/sucrase.js");
const CHAI: &str = include_str!("js/chai.js");
const FQL: &str = include_str!("js/fql.js");
/// The file name a script's errors and line numbers carry.
const SCRIPT_FILE: &str = "script";
/// Parses the script as a function body it never calls, on the script's own first line, so a
/// syntax error keeps its line and the column moves by this prefix's length on line 1 only.
const PARSE_PREFIX: &str = "(function(){";
const PARSE_SUFFIX: &str = "\n})";
/// Jobs a finished script left behind (a `.then` that loops) run up to this many, then stop.
const MAX_LEFTOVER_JOBS: usize = 100_000;
const HOST_THREAD: &str = "preman-flow-scripts";

/// What a script realm starts with: `pm`, `console`, and `require` and `fetch` that say why they
/// are missing. `finish` and `failed` hand back what the script recorded, as JSON.
const PRELUDE: &str = r#"(function (loadExpect) {
  "use strict";
  const tests = [];
  const logs = [];
  const text = (value) => {
    if (typeof value === "string") return value;
    try {
      const json = JSON.stringify(value);
      return json === undefined ? String(value) : json;
    } catch {
      return String(value);
    }
  };
  const NATIVE = ["EvalError", "RangeError", "ReferenceError", "SyntaxError", "TypeError", "URIError", "AggregateError"];
  const messageOf = (cause) => {
    if (cause !== null && typeof cause === "object" && "message" in cause) {
      // As pm.ts says it: a built-in error with its name, any other (chai's) by its message.
      return NATIVE.includes(cause.name) ? `${cause.name}: ${cause.message}` : String(cause.message);
    }
    return String(cause);
  };
  const isThenable = (value) =>
    value !== null && (typeof value === "object" || typeof value === "function") && typeof value.then === "function";
  const ASYNC = "async tests are not supported: pm.test callbacks must be synchronous (no done callback, no async function)";
  const record = (name, status, error) => void tests.push({ name, status, error });
  const missing = (name, hint) => () => {
    throw new Error(`${name} is not available in a flow script${hint}`);
  };
  const pm = {
    test(name, fn) {
      const label = String(name);
      if (typeof fn !== "function") return record(label, "skipped", null);
      if (fn.length > 0) return record(label, "failed", ASYNC);
      try {
        const result = fn();
        if (isThenable(result)) {
          result.then(() => undefined, () => undefined);
          return record(label, "failed", ASYNC);
        }
        record(label, "passed", null);
      } catch (cause) {
        record(label, "failed", messageOf(cause));
      }
    },
    get expect() {
      return loadExpect();
    },
    eval() {
      throw new Error("pm.eval runs a Postman eval, and preman does not grade evals");
    },
  };
  pm.test.skip = (name) => record(String(name), "skipped", null);
  globalThis.pm = new Proxy(pm, {
    get(target, key) {
      if (typeof key === "symbol" || key in target) return target[key];
      throw new Error(`pm.${key} is not available in a flow script; it has pm.test and pm.expect`);
    },
  });
  const say = (level) => (...args) => void logs.push({ level, text: args.map(text).join(" ") });
  globalThis.console = { log: say("log"), info: say("info"), warn: say("warn"), error: say("error"), debug: say("debug") };
  globalThis.require = missing("require", "; a flow script has no modules");
  globalThis.fetch = missing("fetch", "; send it with a Request block");
  globalThis.XMLHttpRequest = undefined;
  return {
    finish(value) {
      let json;
      try {
        json = JSON.stringify(value);
      } catch (cause) {
        return JSON.stringify({ message: `the script's value is not JSON: ${messageOf(cause)}`, tests, logs });
      }
      return JSON.stringify({ value: json === undefined ? null : JSON.parse(json), tests, logs });
    },
    failed(cause) {
      return JSON.stringify({ message: messageOf(cause), tests, logs });
    },
    gathered() {
      return JSON.stringify({ tests, logs });
    },
  };
})"#;

/// What a job's code is written in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ScriptLanguage {
    /// Plain JavaScript, as [`Expressions::strip_types`] returns it.
    #[default]
    Script,
    /// An FQL query, as [`Expressions::check_query`] passed it.
    Query,
}

/// One script to evaluate.
#[derive(Debug, Clone)]
pub struct ExpressionJob {
    pub code: String,
    pub language: ScriptLanguage,
    /// The script's variables, set as globals before it runs.
    pub globals: IndexMap<String, serde_json::Value>,
    pub timeout_ms: u64,
}

/// One `console.*` call; `level` is log, info, warn, error or debug.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct LogLine {
    pub level: String,
    pub text: String,
}

/// What a script gave: its completion value (`null` for `undefined`), its tests and its logs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExpressionOutcome {
    pub value: serde_json::Value,
    pub tests: Vec<TestResult>,
    pub logs: Vec<LogLine>,
}

/// Why a script gave no value. `gathered` holds the tests and logs it recorded before.
#[derive(Debug, Clone, PartialEq)]
pub enum ExpressionError {
    Threw {
        message: String,
        gathered: Box<ExpressionOutcome>,
    },
    TimedOut {
        after_ms: u64,
        gathered: Box<ExpressionOutcome>,
    },
    Host(PremanError),
}

/// A script that does not parse, at its 1-based line and column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntaxError {
    pub line: u32,
    pub column: u32,
    pub message: String,
}

impl std::fmt::Display for SyntaxError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "line {}, column {}: {}",
            self.line, self.column, self.message
        )
    }
}

/// Why an FQL query cannot run, at its 1-based line and column: a syntax error, or a call to a
/// function FQL does not have, which `unknown` names.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct QueryProblem {
    pub line: u32,
    pub column: u32,
    pub message: String,
    #[serde(default)]
    pub unknown: Option<String>,
}

#[derive(Deserialize)]
struct Recorded {
    #[serde(default)]
    value: serde_json::Value,
    message: Option<String>,
    #[serde(default)]
    tests: Vec<RecordedTest>,
    #[serde(default)]
    logs: Vec<LogLine>,
}

#[derive(Deserialize)]
struct RecordedTest {
    name: String,
    status: String,
    error: Option<String>,
}

impl Recorded {
    fn outcome(self) -> (ExpressionOutcome, Option<String>) {
        let tests = self
            .tests
            .into_iter()
            .map(|test| TestResult {
                name: test.name,
                status: match test.status.as_str() {
                    "passed" => TestStatus::Passed,
                    "failed" => TestStatus::Failed,
                    _ => TestStatus::Skipped,
                },
                error: test.error,
                origin: ScriptOrigin::request(),
            })
            .collect();
        let outcome = ExpressionOutcome {
            value: self.value,
            tests,
            logs: self.logs,
        };
        (outcome, self.message)
    }
}

/// The flow script engine. Make one per thread and reuse it: the libraries load once.
pub struct Expressions {
    deadline: Rc<Cell<Option<Instant>>>,
    interrupted: Rc<Cell<bool>>,
    sucrase: RefCell<Option<Persistent<Function<'static>>>>,
    expect: Rc<RefCell<Option<Persistent<Value<'static>>>>>,
    fql: RefCell<Option<Persistent<Object<'static>>>>,
    library: Context,
    // Dropped last: every value above belongs to it.
    runtime: Runtime,
}

fn setup(error: impl std::fmt::Display) -> PremanError {
    PremanError::new(format!("the flow script engine could not start: {error}"))
}

fn caught_text(error: CaughtError<'_>) -> String {
    match error {
        CaughtError::Exception(e) => e.message().unwrap_or_default(),
        CaughtError::Value(v) => format!("{v:?}"),
        CaughtError::Error(e) => e.to_string(),
    }
}

impl Expressions {
    pub fn new() -> Result<Self, PremanError> {
        Self::stopping_on(Arc::new(AtomicBool::new(false)))
    }

    /// An engine whose running script stops as soon as `closing` turns true.
    fn stopping_on(closing: Arc<AtomicBool>) -> Result<Self, PremanError> {
        let runtime = Runtime::new().map_err(setup)?;
        let deadline: Rc<Cell<Option<Instant>>> = Rc::new(Cell::new(None));
        let interrupted = Rc::new(Cell::new(false));
        {
            let (deadline, interrupted) = (deadline.clone(), interrupted.clone());
            runtime.set_interrupt_handler(Some(Box::new(move || {
                let due = closing.load(Ordering::Relaxed)
                    || deadline.get().is_some_and(|d| Instant::now() >= d);
                if due {
                    interrupted.set(true);
                }
                due
            })));
        }
        let library = Context::full(&runtime).map_err(setup)?;
        Ok(Self {
            deadline,
            interrupted,
            sucrase: RefCell::new(None),
            expect: Rc::new(RefCell::new(None)),
            fql: RefCell::new(None),
            library,
            runtime,
        })
    }

    /// Evaluates a library bundle in the library realm and returns its exports.
    fn load<'js>(ctx: &Ctx<'js>, name: &str, source: &str) -> rquickjs::Result<Value<'js>> {
        let factory: Function =
            ctx.eval_with_options(source, eval_options(format!("flow:{name}")))?;
        let module = Object::new(ctx.clone())?;
        module.set("exports", Object::new(ctx.clone())?)?;
        let globals = ctx.globals();
        // The bundle's wrapper takes the host values a browser build reads as free names
        // (`build.ts` `FACTORY_PARAMS`); these two libraries need only the constructors.
        let (function, eval): (Value, Value) = (globals.get("Function")?, globals.get("eval")?);
        factory.call::<_, ()>((
            module.clone(),
            module.get::<_, Value>("exports")?,
            function,
            eval,
        ))?;
        module.get("exports")
    }

    /// The script with its TypeScript types removed, after checking it parses. Lines stay where
    /// they were, so an error later still points at the line the user wrote.
    pub fn strip_types(&self, source: &str) -> Result<String, SyntaxError> {
        let internal = |message: String| SyntaxError {
            line: 1,
            column: 1,
            message,
        };
        let stripped = self.library.with(|ctx| {
            let transform = self.sucrase_transform(&ctx).map_err(internal)?;
            let options = Object::new(ctx.clone()).map_err(|e| internal(e.to_string()))?;
            let transforms =
                rquickjs::Array::new(ctx.clone()).map_err(|e| internal(e.to_string()))?;
            transforms
                .set(0, "typescript")
                .and_then(|()| options.set("transforms", transforms))
                .and_then(|()| options.set("disableESTransforms", true))
                .map_err(|e| internal(e.to_string()))?;
            let result = transform.call::<_, Object>((source, options)).catch(&ctx);
            match result {
                Ok(result) => result
                    .get::<_, String>("code")
                    .map_err(|e| internal(e.to_string())),
                Err(CaughtError::Exception(e)) => Err(sucrase_error(e.as_object())),
                Err(other) => Err(internal(caught_text(other))),
            }
        })?;
        self.check_syntax(&stripped)?;
        Ok(stripped)
    }

    fn sucrase_transform<'js>(&self, ctx: &Ctx<'js>) -> Result<Function<'js>, String> {
        if let Some(saved) = self.sucrase.borrow().clone() {
            return saved.restore(ctx).map_err(|e| e.to_string());
        }
        let exports = Self::load(ctx, "sucrase", SUCRASE)
            .catch(ctx)
            .map_err(|e| format!("sucrase did not load: {}", caught_text(e)))?;
        let transform: Function = exports
            .as_object()
            .ok_or("sucrase did not load")?
            .get("transform")
            .map_err(|e| e.to_string())?;
        self.sucrase
            .replace(Some(Persistent::save(ctx, transform.clone())));
        Ok(transform)
    }

    /// QuickJS parses what sucrase let through: sucrase skips what it need not understand.
    fn check_syntax(&self, code: &str) -> Result<(), SyntaxError> {
        self.parse_wrapped(PARSE_PREFIX, code, PARSE_SUFFIX)
    }

    /// Parses `code` between `open` and `close` without calling what that defines, so nothing in
    /// the script runs. The position is the script's own: `open` sits on its first line.
    fn parse_wrapped(&self, open: &str, code: &str, close: &str) -> Result<(), SyntaxError> {
        self.library.with(|ctx| {
            let wrapped = format!("{open}{code}{close}");
            let parsed = ctx
                .eval_with_options::<Value, _>(wrapped, eval_options(SCRIPT_FILE.to_owned()))
                .catch(&ctx);
            match parsed {
                Ok(_) => Ok(()),
                Err(CaughtError::Exception(e)) => {
                    let (line, column) = e
                        .stack()
                        .and_then(|stack| position_in(&stack))
                        .unwrap_or((1, 1));
                    let column = if line == 1 {
                        column.saturating_sub(open.len() as u32).max(1)
                    } else {
                        column
                    };
                    Err(SyntaxError {
                        line,
                        column,
                        message: e.message().unwrap_or_default(),
                    })
                }
                Err(other) => Err(SyntaxError {
                    line: 1,
                    column: 1,
                    message: caught_text(other),
                }),
            }
        })
    }

    /// chai, loaded in the library realm the first time a script reads `pm.expect`.
    fn ensure_expect(&self) -> Result<(), PremanError> {
        if self.expect.borrow().is_some() {
            return Ok(());
        }
        self.library.with(|ctx| {
            let exports = Self::load(&ctx, "chai", CHAI)
                .catch(&ctx)
                .map_err(|e| PremanError::new(format!("chai did not load: {}", caught_text(e))))?;
            let expect: Value = exports
                .as_object()
                .and_then(|o| o.get("expect").ok())
                .ok_or_else(|| PremanError::new("chai did not load: it has no expect"))?;
            self.expect.replace(Some(Persistent::save(&ctx, expect)));
            Ok(())
        })
    }

    /// The FQL bundle's exports, loaded into the library realm the first time a query needs them.
    fn fql<'js>(&self, ctx: &Ctx<'js>) -> Result<Object<'js>, String> {
        if let Some(saved) = self.fql.borrow().clone() {
            return saved.restore(ctx).map_err(|e| e.to_string());
        }
        let exports = Self::load(ctx, "fql", FQL)
            .catch(ctx)
            .map_err(|e| format!("FQL did not load: {}", caught_text(e)))?;
        let exports = exports.into_object().ok_or("FQL did not load")?;
        self.fql
            .replace(Some(Persistent::save(ctx, exports.clone())));
        Ok(exports)
    }

    /// Why `query` cannot run, if it cannot: it does not parse, or it calls a function FQL lacks.
    pub fn check_query(&self, query: &str) -> Result<(), QueryProblem> {
        let internal = |message: String| QueryProblem {
            line: 1,
            column: 1,
            message,
            unknown: None,
        };
        self.library.with(|ctx| {
            let check: Function = self
                .fql(&ctx)
                .and_then(|fql| fql.get("check").map_err(|e| e.to_string()))
                .map_err(internal)?;
            let problem: Value = check
                .call((query,))
                .catch(&ctx)
                .map_err(|e| internal(caught_text(e)))?;
            if problem.is_null() || problem.is_undefined() {
                return Ok(());
            }
            let json = ctx
                .json_stringify(problem)
                .ok()
                .flatten()
                .and_then(|s| s.to_string().ok())
                .unwrap_or_default();
            Err(serde_json::from_str(&json).unwrap_or_else(|e| internal(e.to_string())))
        })
    }

    /// Evaluates an FQL query in the library realm, where JSONata stays loaded: a query reaches
    /// nothing but its input, so jobs cannot see each other there.
    fn query(&self, job: &ExpressionJob) -> Result<ExpressionOutcome, ExpressionError> {
        let host = |e: String| {
            ExpressionError::Host(PremanError::new(format!(
                "the flow query could not start: {e}"
            )))
        };
        let gathered = || Box::new(ExpressionOutcome::default());
        let input = serde_json::to_string(&job.globals).map_err(|e| host(e.to_string()))?;
        let timeout = Duration::from_millis(job.timeout_ms);
        self.library.with(|ctx| {
            let run: Function = self
                .fql(&ctx)
                .and_then(|fql| fql.get("run").map_err(|e| e.to_string()))
                .map_err(host)?;
            self.interrupted.set(false);
            self.deadline.set(Some(Instant::now() + timeout));
            let started = run
                .call::<_, Object>((job.code.as_str(), input))
                .catch(&ctx);
            let done = |state: &Object| state.get::<_, bool>("done").unwrap_or(false);
            let mut leftover = 0;
            if let Ok(state) = &started {
                while !done(state)
                    && !self.interrupted.get()
                    && leftover < MAX_LEFTOVER_JOBS
                    && ctx.execute_pending_job()
                {
                    leftover += 1;
                }
            }
            let timed_out = self.interrupted.get();
            self.deadline.set(None);
            self.interrupted.set(false);
            if timed_out {
                return Err(ExpressionError::TimedOut {
                    after_ms: job.timeout_ms,
                    gathered: gathered(),
                });
            }
            let state = started.map_err(|e| ExpressionError::Threw {
                message: caught_text(e),
                gathered: gathered(),
            })?;
            if let Ok(message) = state.get::<_, String>("message") {
                return Err(ExpressionError::Threw {
                    message,
                    gathered: gathered(),
                });
            }
            let json: String = state.get("json").map_err(|_| ExpressionError::Threw {
                message: "the query never finished".to_owned(),
                gathered: gathered(),
            })?;
            let value = serde_json::from_str(&json).map_err(|e| host(e.to_string()))?;
            Ok(ExpressionOutcome {
                value,
                ..ExpressionOutcome::default()
            })
        })
    }

    /// Runs `job` and returns its value, tests and logs: a script in a fresh realm, a query in
    /// the library realm.
    pub fn eval(&self, job: &ExpressionJob) -> Result<ExpressionOutcome, ExpressionError> {
        if job.language == ScriptLanguage::Query {
            return self.query(job);
        }
        // chai loads outside the job's realm: a realm cannot enter another while it runs.
        if job.code.contains("expect") {
            self.ensure_expect().map_err(ExpressionError::Host)?;
        }
        let realm = Context::full(&self.runtime).map_err(|e| ExpressionError::Host(setup(e)))?;
        let timeout = Duration::from_millis(job.timeout_ms);
        realm.with(|ctx| {
            let state = self.prepare(&ctx, job).map_err(|e| {
                ExpressionError::Host(PremanError::new(format!(
                    "the flow script could not start: {e}"
                )))
            })?;
            self.interrupted.set(false);
            self.deadline.set(Some(Instant::now() + timeout));
            let completion = ctx
                .eval_with_options::<Value, _>(
                    job.code.as_str(),
                    eval_options(SCRIPT_FILE.to_owned()),
                )
                .catch(&ctx);
            let mut leftover = 0;
            while !self.interrupted.get()
                && leftover < MAX_LEFTOVER_JOBS
                && ctx.execute_pending_job()
            {
                leftover += 1;
            }
            let timed_out = self.interrupted.get();
            self.deadline.set(None);
            self.interrupted.set(false);
            let recorded = |method: &str, args| recorded(&ctx, &state, method, args);
            if timed_out {
                let (gathered, _) = recorded("gathered", None).outcome();
                return Err(ExpressionError::TimedOut {
                    after_ms: job.timeout_ms,
                    gathered: Box::new(gathered),
                });
            }
            let (outcome, message) = match completion {
                Ok(value) => recorded("finish", Some(value)).outcome(),
                Err(CaughtError::Exception(e)) => {
                    recorded("failed", Some(e.into_value())).outcome()
                }
                Err(CaughtError::Value(v)) => recorded("failed", Some(v)).outcome(),
                Err(CaughtError::Error(e)) => {
                    let (gathered, _) = recorded("gathered", None).outcome();
                    return Err(ExpressionError::Threw {
                        message: e.to_string(),
                        gathered: Box::new(gathered),
                    });
                }
            };
            match message {
                Some(message) => Err(ExpressionError::Threw {
                    message,
                    gathered: Box::new(outcome),
                }),
                None => Ok(outcome),
            }
        })
    }

    /// Runs the prelude in the job's realm and sets the job's globals.
    fn prepare<'js>(&self, ctx: &Ctx<'js>, job: &ExpressionJob) -> rquickjs::Result<Object<'js>> {
        let expect = self.expect.clone();
        let load_expect = Function::new(ctx.clone(), move |ctx: Ctx<'js>| {
            let saved = expect.borrow().clone();
            match saved {
                Some(saved) => saved.restore(&ctx),
                None => Err(rquickjs::Exception::throw_message(
                    &ctx,
                    "pm.expect is not loaded",
                )),
            }
        })?;
        let prelude: Function =
            ctx.eval_with_options(PRELUDE, eval_options("flow:prelude".to_owned()))?;
        let state: Object = prelude.call((load_expect,))?;
        let globals = ctx.globals();
        for (key, value) in &job.globals {
            let text = serde_json::to_string(value).unwrap_or_else(|_| "null".to_owned());
            globals.set(key.as_str(), ctx.json_parse(text)?)?;
        }
        Ok(state)
    }
}

impl Drop for Expressions {
    fn drop(&mut self) {
        // Persistent values must go before the runtime that owns them, and a realm a job left
        // may still hold the `Rc` to chai.
        self.expect.borrow_mut().take();
        self.sucrase.borrow_mut().take();
        self.fql.borrow_mut().take();
    }
}

/// What the prelude's `method` hands back: the script's value, tests and logs, or why not.
fn recorded<'js>(
    ctx: &Ctx<'js>,
    state: &Object<'js>,
    method: &str,
    args: Option<Value<'js>>,
) -> Recorded {
    let call = state
        .get::<_, Function>(method)
        .and_then(|f| match args {
            Some(value) => f.call::<_, String>((value,)),
            None => f.call::<_, String>(()),
        })
        .catch(ctx)
        .map_err(caught_text);
    match call.and_then(|json| serde_json::from_str(&json).map_err(|e| e.to_string())) {
        Ok(recorded) => recorded,
        Err(error) => Recorded {
            value: serde_json::Value::Null,
            message: Some(format!("the script's result could not be read: {error}")),
            tests: Vec::new(),
            logs: Vec::new(),
        },
    }
}

/// sucrase's error: `Unexpected token (2:4)`, with `loc.line` and `loc.column`.
fn sucrase_error(error: &Object<'_>) -> SyntaxError {
    let message: String = error.get("message").unwrap_or_default();
    let loc: Option<Object> = error.get("loc").ok();
    let at = |key: &str| loc.as_ref().and_then(|l| l.get::<_, f64>(key).ok());
    let (line, column) = match (at("line"), at("column")) {
        (Some(line), Some(column)) => (line as u32, column as u32),
        _ => position_in(&message).unwrap_or((1, 1)),
    };
    let message = match message.rfind(" (") {
        Some(at) if message.ends_with(')') => message[..at].to_owned(),
        _ => message,
    };
    SyntaxError {
        line,
        column,
        message,
    }
}

/// The first `line:column` pair in `text`, as `script:2:4` or `(2:4)` carry it.
fn position_in(text: &str) -> Option<(u32, u32)> {
    let digits = |s: &str| -> Option<(u32, usize)> {
        let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
        (end > 0).then(|| s[..end].parse().ok().map(|n| (n, end)))?
    };
    let file = format!("{SCRIPT_FILE}:");
    text.char_indices().find_map(|(at, _)| {
        let rest = &text[at..];
        let after = rest
            .strip_prefix(&file)
            .or_else(|| rest.strip_prefix('('))?;
        let (line, used) = digits(after)?;
        let (column, _) = digits(after[used..].strip_prefix(':')?)?;
        Some((line, column))
    })
}

type Reply = Box<dyn FnOnce(Result<ExpressionOutcome, ExpressionError>) + Send>;

/// A thread that owns an [`Expressions`] and runs the jobs a flow run sends it, one at a time.
/// Dropping it stops a running script at once and ends the thread.
pub struct ScriptHost {
    jobs: Option<Sender<(ExpressionJob, Reply)>>,
    closing: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl ScriptHost {
    pub fn start() -> Result<Self, PremanError> {
        let closing = Arc::new(AtomicBool::new(false));
        let (jobs, receiver) = channel::<(ExpressionJob, Reply)>();
        let (ready, started) = channel::<Result<(), PremanError>>();
        let stop = closing.clone();
        let thread = std::thread::Builder::new()
            .name(HOST_THREAD.to_owned())
            .spawn(move || {
                let engine = match Expressions::stopping_on(stop) {
                    Ok(engine) => {
                        let _ = ready.send(Ok(()));
                        engine
                    }
                    Err(error) => {
                        let _ = ready.send(Err(error));
                        return;
                    }
                };
                while let Ok((job, reply)) = receiver.recv() {
                    reply(engine.eval(&job));
                }
            })
            .map_err(setup)?;
        started
            .recv()
            .map_err(|_| setup("its thread ended before it was ready"))??;
        Ok(Self {
            jobs: Some(jobs),
            closing,
            thread: Some(thread),
        })
    }

    /// Queues `job`; `reply` gets its result on the host's thread.
    pub fn submit(&self, job: ExpressionJob, reply: Reply) {
        let sent = match &self.jobs {
            Some(jobs) => jobs.send((job, reply)),
            None => return,
        };
        if let Err(returned) = sent {
            let (_, reply) = returned.0;
            reply(Err(ExpressionError::Host(PremanError::new(
                "the flow script engine has stopped",
            ))));
        }
    }
}

impl Drop for ScriptHost {
    fn drop(&mut self) {
        self.closing.store(true, Ordering::Relaxed);
        self.jobs.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

thread_local! {
    static STRIPPER: RefCell<Option<Expressions>> = const { RefCell::new(None) };
}

/// `use_engine` on an engine this thread keeps, for compiling flows.
fn with_engine<T>(
    failed: impl FnOnce(PremanError) -> T,
    use_engine: impl FnOnce(&Expressions) -> T,
) -> T {
    STRIPPER.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            match Expressions::new() {
                Ok(engine) => *slot = Some(engine),
                Err(error) => return failed(error),
            }
        }
        match slot.as_ref() {
            Some(engine) => use_engine(engine),
            None => unreachable!("set above"),
        }
    })
}

/// [`Expressions::strip_types`] on an engine this thread keeps, for compiling flows.
pub fn strip_types(source: &str) -> Result<String, SyntaxError> {
    with_engine(
        |e| {
            Err(SyntaxError {
                line: 1,
                column: 1,
                message: e.message,
            })
        },
        |engine| engine.strip_types(source),
    )
}

/// Whether a request script parses the way the sandbox runs it: as the body of an async arrow
/// function, so top-level `await` and `return` are legal. The function is never called, so nothing
/// in the script runs. On an engine this thread keeps, as lint and the editor's check need.
pub fn check_request_script(code: &str) -> Result<(), SyntaxError> {
    with_engine(
        |e| {
            Err(SyntaxError {
                line: 1,
                column: 1,
                message: e.message,
            })
        },
        |engine| engine.parse_wrapped(SCRIPT_OPEN, code, SCRIPT_CLOSE),
    )
}

/// [`Expressions::check_query`] on an engine this thread keeps, for compiling flows.
pub fn check_query(query: &str) -> Result<(), QueryProblem> {
    with_engine(
        |e| {
            Err(QueryProblem {
                line: 1,
                column: 1,
                message: e.message,
                unknown: None,
            })
        },
        |engine| engine.check_query(query),
    )
}

#[cfg(test)]
mod unit {
    use super::*;
    use serde_json::json;

    const TIMEOUT_MS: u64 = 1000;

    fn run(code: &str, globals: serde_json::Value) -> Result<ExpressionOutcome, ExpressionError> {
        let engine = Expressions::new().expect("engine");
        let code = engine.strip_types(code).expect("parses");
        let globals = globals
            .as_object()
            .map(|o| o.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default();
        engine.eval(&ExpressionJob {
            code,
            language: ScriptLanguage::Script,
            globals,
            timeout_ms: TIMEOUT_MS,
        })
    }

    #[test]
    fn given_typescript_when_stripped_then_the_value_is_the_last_statement() {
        let outcome = run(
            "const add = (a: number, b: number): number => a + b;\nadd(value, 2)",
            json!({ "value": 40 }),
        )
        .expect("runs");
        assert_eq!(outcome.value, json!(42));
    }

    #[test]
    fn given_a_variable_reassigned_when_it_runs_then_the_global_changes() {
        let outcome = run(
            "value = \"sip:\" + value;\nvalue.includes(\"@\") ? value : `${value}@${domain}`;",
            json!({ "value": "100", "domain": "pbx" }),
        )
        .expect("runs");
        assert_eq!(outcome.value, json!("sip:100@pbx"));
    }

    #[test]
    fn given_a_syntax_error_when_stripped_then_it_names_the_line_and_column() {
        let engine = Expressions::new().expect("engine");
        let error = engine.strip_types("let x = 1;\nx +* 2").expect_err("fails");
        assert_eq!((error.line, error.column), (2, 4), "{error}");
        let error = engine
            .strip_types("let x = 1;\nimport y from 'z';\ny")
            .expect_err("fails");
        assert_eq!(error.line, 2, "{error}");
    }

    #[test]
    fn given_pm_test_and_console_when_it_runs_then_both_are_recorded() {
        let outcome = run(
            "console.log('seen', {a: 1});\npm.test('two', () => pm.expect(1 + 1).to.equal(2));\npm.test('three', () => pm.expect(1).to.equal(3));\n7",
            json!({}),
        )
        .expect("runs");
        assert_eq!(outcome.value, json!(7));
        assert_eq!(
            outcome.logs,
            vec![LogLine {
                level: "log".into(),
                text: "seen {\"a\":1}".into()
            }]
        );
        let statuses: Vec<_> = outcome.tests.iter().map(|t| t.status).collect();
        assert_eq!(statuses, vec![TestStatus::Passed, TestStatus::Failed]);
        assert_eq!(
            outcome.tests[1].error.as_deref(),
            Some("expected 1 to equal 3")
        );
    }

    #[test]
    fn given_a_throw_when_it_runs_then_the_message_comes_back() {
        let error = run("throw new Error('no courts')", json!({})).expect_err("throws");
        match error {
            ExpressionError::Threw { message, .. } => assert_eq!(message, "no courts"),
            other => panic!("expected a throw, got {other:?}"),
        }
        let error = run("missing + 1", json!({})).expect_err("throws");
        match error {
            ExpressionError::Threw { message, .. } => {
                assert!(message.starts_with("ReferenceError: "), "{message}")
            }
            other => panic!("expected a throw, got {other:?}"),
        }
    }

    #[test]
    fn given_an_endless_loop_when_it_runs_then_it_times_out() {
        let started = Instant::now();
        let error = run("while (true) {}", json!({})).expect_err("times out");
        assert!(matches!(
            error,
            ExpressionError::TimedOut {
                after_ms: TIMEOUT_MS,
                ..
            }
        ));
        assert!(started.elapsed() < Duration::from_millis(TIMEOUT_MS * 3));
    }

    #[test]
    fn given_one_job_setting_a_global_when_the_next_runs_then_it_does_not_see_it() {
        let engine = Expressions::new().expect("engine");
        let job = |code: &str| ExpressionJob {
            code: code.to_owned(),
            language: ScriptLanguage::Script,
            globals: IndexMap::new(),
            timeout_ms: TIMEOUT_MS,
        };
        engine
            .eval(&job("globalThis.leak = 1; Array.prototype.x = 2"))
            .expect("runs");
        let outcome = engine
            .eval(&job("typeof leak + typeof [].x"))
            .expect("runs");
        assert_eq!(outcome.value, json!("undefinedundefined"));
    }

    #[test]
    fn given_a_host_when_jobs_are_submitted_then_each_reply_arrives() {
        let host = ScriptHost::start().expect("host");
        let (tx, rx) = channel();
        for n in 0..3 {
            let tx = tx.clone();
            host.submit(
                ExpressionJob {
                    code: "n * 2".to_owned(),
                    language: ScriptLanguage::Script,
                    globals: [("n".to_owned(), json!(n))].into_iter().collect(),
                    timeout_ms: TIMEOUT_MS,
                },
                Box::new(move |result| {
                    let _ = tx.send(result.map(|o| o.value));
                }),
            );
        }
        let values: Vec<_> = (0..3)
            .map(|_| rx.recv().expect("reply").expect("value"))
            .collect();
        assert_eq!(values, vec![json!(0), json!(2), json!(4)]);
    }

    #[test]
    fn given_a_script_with_top_level_await_when_checked_then_it_parses() {
        let checked = check_request_script("const r = await Promise.resolve(1);\nconsole.log(r);");
        assert_eq!(checked, Ok(()));
    }

    #[test]
    fn given_a_script_with_top_level_return_when_checked_then_it_parses() {
        let checked =
            check_request_script("if (pm.response.code !== 200) return;\npm.test('x', () => {});");
        assert_eq!(checked, Ok(()));
    }

    #[test]
    fn given_an_unclosed_call_on_line_3_when_checked_then_the_error_is_at_line_3() {
        let error = check_request_script("const a = 1;\nconst b = 2;\nconsole.log(a, b;\n")
            .expect_err("does not parse");
        assert_eq!(error.line, 3, "{error}");
        assert!(!error.message.is_empty(), "{error}");
    }

    #[test]
    fn given_an_error_on_line_1_when_checked_then_the_column_excludes_the_wrapper() {
        let error = check_request_script("x +* 2").expect_err("does not parse");
        assert_eq!((error.line, error.column), (1, 4), "{error}");
    }

    #[test]
    fn given_a_script_that_throws_when_checked_then_nothing_runs() {
        let engine = Expressions::new().expect("engine");
        let checked = engine.parse_wrapped(
            SCRIPT_OPEN,
            "globalThis.ran = true;\npm.environment.set('token', 'x');\nthrow new Error('ran');",
            SCRIPT_CLOSE,
        );
        assert_eq!(checked, Ok(()));
        let ran = engine
            .library
            .with(|ctx| ctx.eval::<String, _>("typeof globalThis.ran"))
            .expect("reads");
        assert_eq!(ran, "undefined");
    }

    #[test]
    fn given_await_when_parsed_by_each_wrapper_then_only_the_request_wrapper_accepts_it() {
        let engine = Expressions::new().expect("engine");
        let code = "await Promise.resolve(1);";
        assert_eq!(
            engine.parse_wrapped(SCRIPT_OPEN, code, SCRIPT_CLOSE),
            Ok(())
        );
        assert!(engine.check_syntax(code).is_err());
    }
}
