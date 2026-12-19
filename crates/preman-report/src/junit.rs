//! `report/junit.ts`: JUnit XML for a finished run. The only report format preman renders as XML.

use preman_errors::Exit;
use preman_runner::{GroupRunItem, GroupRunOutcome, ItemStatus, RunOutcome};
use preman_scripts::tests::TestStatus;

use crate::origin::origin_tag;
use crate::to_fixed;
use crate::xml::{XmlElement, render_xml};

const SUITES_NAME: &str = "preman";
const SYNTHETIC_CASE_NAME: &str = "request";
const MS_PER_SECOND: f64 = 1000.0;
const ASSERTION_ERROR_TYPE: &str = "AssertionError";
const SECONDS_DIGITS: usize = 3;

/// `RunReport`: either shape a run can end in, and so either shape a report is rendered from.
#[derive(Debug, Clone, Copy)]
pub enum RunReport<'a> {
    Single(&'a RunOutcome),
    Group(&'a GroupRunOutcome),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CaseResult {
    Passed,
    Failed,
    Error,
    Skipped,
}

struct JunitCase {
    result: CaseResult,
    element: XmlElement,
}

struct JunitSuite {
    tests: usize,
    failures: usize,
    errors: usize,
    element: XmlElement,
}

fn seconds(duration_ms: f64) -> String {
    to_fixed(duration_ms / MS_PER_SECOND, SECONDS_DIGITS)
}

fn testcase(
    classname: &str,
    name: &str,
    result: CaseResult,
    message: Option<&str>,
    failure_type: Option<&str>,
) -> JunitCase {
    let child = match result {
        CaseResult::Failed => Some(
            XmlElement::new("failure")
                .optional_attribute("type", failure_type.map(str::to_owned))
                .text(message.unwrap_or("request failed")),
        ),
        CaseResult::Error => {
            Some(XmlElement::new("error").text(message.unwrap_or("request errored")))
        }
        CaseResult::Skipped => Some(XmlElement::new("skipped")),
        CaseResult::Passed => None,
    };
    JunitCase {
        result,
        element: XmlElement::new("testcase")
            .attribute("classname", classname)
            .attribute("name", name)
            .attribute("time", "0")
            .children(child.into_iter().collect()),
    }
}

fn assertion_cases(outcome: &RunOutcome) -> Vec<JunitCase> {
    let report = outcome.report();
    report
        .tests
        .iter()
        .map(|test| {
            let (result, failure_type) = match test.status {
                TestStatus::Passed => (CaseResult::Passed, None),
                TestStatus::Failed => (CaseResult::Failed, Some(ASSERTION_ERROR_TYPE)),
                TestStatus::Skipped => (CaseResult::Skipped, None),
            };
            testcase(
                &report.entry.path,
                &format!("{}{}", test.name, origin_tag(&test.origin)),
                result,
                test.error.as_deref(),
                failure_type,
            )
        })
        .collect()
}

static EMPTY: String = String::new();

/// `outcome.invoke.message || codeName` (gRPC) or `|| "no response"` (HTTP).
fn transport_message(outcome: &RunOutcome) -> String {
    let (message, fallback) = match outcome {
        RunOutcome::Grpc(grpc) => (&grpc.invoke.message, grpc.invoke.code_name.as_str()),
        RunOutcome::Http(http) => (&http.invoke.message, "no response"),
        RunOutcome::Kafka(kafka) => (
            kafka
                .failure
                .as_ref()
                .map_or(&EMPTY, |failure| &failure.message),
            if kafka.consumer {
                "not read"
            } else {
                "not written"
            },
        ),
        RunOutcome::Sql(sql) => (
            sql.failure
                .as_ref()
                .map_or(&EMPTY, |failure| &failure.message),
            "not run",
        ),
    };
    if message.is_empty() {
        fallback.to_owned()
    } else {
        message.clone()
    }
}

fn business_message(outcome: &RunOutcome) -> String {
    match outcome {
        RunOutcome::Grpc(grpc) => format!(
            "return_code: {}",
            grpc.return_code.as_deref().unwrap_or("missing")
        ),
        RunOutcome::Http(http) => format!(
            "HTTP status: {} {}",
            http.invoke.status_code, http.invoke.status_message
        )
        .trim()
        .to_owned(),
        // A Kafka write has no business answer: the broker took it or refused it.
        RunOutcome::Kafka(_) => String::new(),
        // The server refused the statement: its own words are the business answer.
        RunOutcome::Sql(sql) => sql
            .failure
            .as_ref()
            .map_or_else(String::new, |failure| failure.message.clone()),
    }
}

fn outcome_cases(outcome: &RunOutcome) -> Vec<JunitCase> {
    let path = &outcome.report().entry.path;
    if outcome.exit_code() == Exit::Transport {
        return vec![testcase(
            path,
            SYNTHETIC_CASE_NAME,
            CaseResult::Error,
            Some(&transport_message(outcome)),
            None,
        )];
    }
    let mut cases = assertion_cases(outcome);
    if outcome.exit_code() == Exit::Business {
        cases.push(testcase(
            path,
            SYNTHETIC_CASE_NAME,
            CaseResult::Failed,
            Some(&business_message(outcome)),
            None,
        ));
    }
    cases
}

fn suite(name: &str, duration_ms: f64, cases: Vec<JunitCase>) -> JunitSuite {
    let count = |result: CaseResult| cases.iter().filter(|case| case.result == result).count();
    let failures = count(CaseResult::Failed);
    let errors = count(CaseResult::Error);
    let tests = cases.len();
    JunitSuite {
        tests,
        failures,
        errors,
        element: XmlElement::new("testsuite")
            .attribute("name", name)
            .attribute("tests", tests.to_string())
            .attribute("failures", failures.to_string())
            .attribute("errors", errors.to_string())
            .attribute("time", seconds(duration_ms))
            .children(cases.into_iter().map(|case| case.element).collect()),
    }
}

fn group_suite(item: &GroupRunItem) -> JunitSuite {
    let path = &item.entry.path;
    if item.status == ItemStatus::Skipped {
        let skipped = testcase(path, SYNTHETIC_CASE_NAME, CaseResult::Skipped, None, None);
        return suite(path, 0.0, vec![skipped]);
    }
    match &item.outcome {
        Some(outcome) if item.status != ItemStatus::Error => {
            suite(path, outcome.duration_ms(), outcome_cases(outcome))
        }
        _ => {
            let details = item
                .error
                .as_ref()
                .map(|error| {
                    std::iter::once(error.message.clone())
                        .chain(error.details.iter().cloned())
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .unwrap_or_default();
            let errored = testcase(
                path,
                SYNTHETIC_CASE_NAME,
                CaseResult::Error,
                Some(&details),
                None,
            );
            suite(path, 0.0, vec![errored])
        }
    }
}

trait Duration {
    fn duration_ms(&self) -> f64;
}

impl Duration for RunOutcome {
    fn duration_ms(&self) -> f64 {
        match self {
            RunOutcome::Grpc(grpc) => grpc.invoke.duration_ms,
            RunOutcome::Http(http) => http.invoke.duration_ms,
            RunOutcome::Kafka(kafka) => kafka.duration_ms,
            RunOutcome::Sql(sql) => sql.duration_ms,
        }
    }
}

/// `toJunitReport`.
pub fn to_junit_report(result: RunReport<'_>) -> String {
    let (suites, duration_ms) = match result {
        RunReport::Single(outcome) => (
            vec![suite(
                &outcome.report().entry.path,
                outcome.duration_ms(),
                outcome_cases(outcome),
            )],
            outcome.duration_ms(),
        ),
        RunReport::Group(group) => (
            group.items.iter().map(group_suite).collect(),
            group.duration_ms,
        ),
    };
    let tests: usize = suites.iter().map(|suite| suite.tests).sum();
    let failures: usize = suites.iter().map(|suite| suite.failures).sum();
    let errors: usize = suites.iter().map(|suite| suite.errors).sum();
    render_xml(
        &XmlElement::new("testsuites")
            .attribute("name", SUITES_NAME)
            .attribute("tests", tests.to_string())
            .attribute("failures", failures.to_string())
            .attribute("errors", errors.to_string())
            .attribute("time", seconds(duration_ms))
            .children(suites.into_iter().map(|suite| suite.element).collect()),
    )
}
