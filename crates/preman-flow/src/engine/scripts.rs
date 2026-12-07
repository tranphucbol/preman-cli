//! The run's flow scripts (record 110): one [`ScriptHost`] thread, opened by the first block that
//! evaluates a script and shut when the run's shared state goes, which stops a script still
//! running there.

use std::cell::RefCell;
use std::rc::Rc;

use indexmap::IndexMap;
use preman_errors::PremanError;
use preman_scripts::TestResult;
pub use preman_scripts::expression::ScriptLanguage;
use preman_scripts::expression::{ExpressionError, ExpressionJob, LogLine, ScriptHost};
use serde_json::Value;

use super::NodeError;
use super::ctx::NodeCtx;
use crate::wire::{Level, duration};

/// One script for the run's host: plain JavaScript or an FQL query, as the block compiled it, and
/// its variables.
#[derive(Debug, Clone)]
pub struct ScriptJob {
    pub code: String,
    pub language: ScriptLanguage,
    pub globals: IndexMap<String, Value>,
}

/// What a script gave: its value, the `pm.test`s it ran and what it logged.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ScriptOutcome {
    pub value: Value,
    pub tests: Vec<TestResult>,
    pub logs: Vec<LogLine>,
}

#[derive(Default)]
pub(crate) struct Scripts {
    host: RefCell<Option<Rc<ScriptHost>>>,
}

impl Scripts {
    fn host(&self) -> Result<Rc<ScriptHost>, PremanError> {
        if let Some(host) = self.host.borrow().as_ref() {
            return Ok(host.clone());
        }
        let host = Rc::new(ScriptHost::start()?);
        self.host.replace(Some(host.clone()));
        Ok(host)
    }
}

fn level_of(console: &str) -> Level {
    match console {
        "warn" => Level::Warn,
        "error" => Level::Error,
        _ => Level::Info,
    }
}

impl NodeCtx {
    /// Runs `job` on the run's script host. Each `console.*` line becomes a note; a throw, a
    /// time-out or a stop fails the firing.
    pub async fn eval(&self, job: ScriptJob) -> Result<ScriptOutcome, NodeError> {
        let host = self.shared.scripts.host()?;
        let (reply, answer) = tokio::sync::oneshot::channel();
        host.submit(
            ExpressionJob {
                code: job.code,
                language: job.language,
                globals: job.globals,
                timeout_ms: self.shared.args.script_timeout_ms,
            },
            Box::new(move |result| {
                let _ = reply.send(result);
            }),
        );
        let result = tokio::select! {
            result = answer => result,
            () = self.until_stopped() => return Err(NodeError::Stopped),
        };
        let result = result.map_err(|_| PremanError::new("the flow script engine has stopped"))?;
        let say = |logs: &[LogLine]| {
            for line in logs {
                self.note(level_of(&line.level), line.text.clone(), None);
            }
        };
        match result {
            Ok(outcome) => {
                say(&outcome.logs);
                Ok(ScriptOutcome {
                    value: outcome.value,
                    tests: outcome.tests,
                    logs: outcome.logs,
                })
            }
            Err(ExpressionError::Threw { message, gathered }) => {
                say(&gathered.logs);
                Err(PremanError::new(message).into())
            }
            Err(ExpressionError::TimedOut { after_ms, gathered }) => {
                say(&gathered.logs);
                Err(PremanError::new(format!(
                    "script timed out after {}",
                    duration(after_ms as f64)
                ))
                .into())
            }
            Err(ExpressionError::Host(error)) => Err(error.into()),
        }
    }
}
