//! `scriptSink`: the scripts of one request, run in file order, collecting logs and tests.

use std::rc::Rc;

use core_errors_rs::PremanError;
use core_scripts_rs::TestResult;
use core_scripts_rs::TestStatus;
use core_scripts_rs::chain::OwnedScript;
use core_scripts_rs::live::LiveRequest;
use core_scripts_rs::sandbox::{
    ConsoleLine, ScriptObserver, ScriptResponse, ScriptRun, SideRequestRecord,
};
use core_vars_rs::port::store::VariableStore;

use crate::emit::{Collector, RequestEvents};
use crate::runner::{Machine, RunOptions};

/// What `run` does with a throw from a request's own script (decision 041). Before the call
/// there is nothing to report but the failure, so it propagates; after it the response is in
/// hand, so the throw is recorded as a failed test and the request still reports. An inherited
/// script propagates either way: decision 6 stops the whole group on it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ThrowPolicy {
    Propagate,
    Record,
}

/// `runScript` wraps a throw as `script "<phase>" failed: <message>`; the recorded test already
/// names the phase, so the prefix is dropped rather than printed twice.
fn script_failure_detail(raw_type: &str, message: &str) -> String {
    let prefix = format!("script \"{raw_type}\" failed: ");
    message.strip_prefix(&prefix).unwrap_or(message).to_owned()
}

pub(crate) struct ScriptSink<'a> {
    scripts: &'a [OwnedScript],
    request_name: &'a str,
    collector: Rc<Collector>,
    timeout_ms: u64,
    request_timeout_ms: u64,
    safe_eval: bool,
    iteration: u32,
    iteration_count: u32,
}

/// What the scripts of one request produced.
pub(crate) struct Collected {
    pub(crate) console_lines: Vec<ConsoleLine>,
    pub(crate) tests: Vec<TestResult>,
    pub(crate) side_requests: Vec<SideRequestRecord>,
}

impl<'a> ScriptSink<'a> {
    pub(crate) fn new(
        scripts: &'a [OwnedScript],
        request_name: &'a str,
        options: &RunOptions<'_>,
        iteration: u32,
        iteration_count: u32,
        events: &RequestEvents,
    ) -> Self {
        Self {
            scripts,
            request_name,
            collector: Rc::new(Collector::new(events.clone())),
            timeout_ms: options.script_timeout_ms,
            request_timeout_ms: options.timeout_ms,
            safe_eval: options.safe_eval,
            iteration,
            iteration_count,
        }
    }

    /// The failed tests so far, which decide exit code 4.
    pub(crate) fn failed_tests(&self) -> usize {
        self.collector
            .tests
            .borrow()
            .iter()
            .filter(|test| test.status == TestStatus::Failed)
            .count()
    }

    pub(crate) fn collected(&self) -> Collected {
        Collected {
            console_lines: self.collector.console_lines.borrow().clone(),
            tests: self.collector.tests.borrow().clone(),
            side_requests: self.collector.side_requests.borrow().clone(),
        }
    }

    pub(crate) fn run(
        &self,
        machine: &mut Machine,
        store: &mut VariableStore,
        request: &mut LiveRequest,
        types: &[&str],
        response: Option<&ScriptResponse>,
        on_throw: ThrowPolicy,
    ) -> Result<(), PremanError> {
        for script in self.scripts {
            if !types.contains(&script.event.as_str()) {
                continue;
            }
            // `raw_type`, not `event`: `pm.info.eventName` must read what the file says.
            let mut run = ScriptRun::new(
                &script.code,
                store,
                request,
                self.request_name,
                &script.raw_type,
            );
            run.origin = script.origin.clone();
            run.response = response;
            run.timeout_ms = self.timeout_ms;
            run.request_timeout_ms = Some(self.request_timeout_ms);
            run.safe_eval = self.safe_eval;
            run.iteration = self.iteration;
            run.iteration_count = self.iteration_count;
            run.http = machine.http.clone();
            run.observer = Some(self.collector.clone() as Rc<dyn ScriptObserver>);
            if let Err(error) = machine.sandbox.run(run) {
                if on_throw == ThrowPolicy::Propagate || error.aborts_group {
                    return Err(error);
                }
                self.collector.on_test(&TestResult {
                    name: format!("script \"{}\"", script.raw_type),
                    status: TestStatus::Failed,
                    error: Some(script_failure_detail(&script.raw_type, &error.message)),
                    origin: script.origin.clone(),
                });
                // The scripts of one phase build on each other, so the rest would only report
                // cascades of this same failure.
                return Ok(());
            }
        }
        Ok(())
    }
}
