//! The last runs' outcomes, kept so a finished run can be exported (Electron's `remember` and
//! `runReport` in `engine/host.ts`). The bytes come from `core-report-rs`, the reporters the CLI
//! writes with, behind `ReportWriter` so a test can hand in its own.

use std::collections::VecDeque;
use std::sync::Mutex;

use core_api_rs::PremanError;
use core_report_rs::{RunReport, stringify, to_group_json_report, to_json_report, to_junit_report};
use core_runner_rs::outcome::{GroupRunOutcome, RunOutcome};
use core_runner_rs::run::RunSelectionResult;
use protocol::{EngineError, ReportFormat, RunReportText};

use crate::live::engine_error;

/// How many finished runs stay exportable; the oldest goes first.
const RETAINED_REPORTS: usize = 20;
const SELECTOR_SEPARATOR: char = '/';
const NAME_SEPARATOR: &str = "-";
const NO_REPORT_DETAIL: &str = "only the most recent runs can be exported";
const JSON_INDENT: usize = 2;

/// What a run produced, as a reporter reads it.
#[derive(Debug, Clone)]
pub enum HeldReport {
    Single(RunOutcome),
    Group(GroupRunOutcome),
}

impl HeldReport {
    /// What ran: the request's path or the group's, as the catalog writes it.
    fn subject(&self) -> &str {
        match self {
            Self::Single(outcome) => &outcome.report().entry.path,
            Self::Group(outcome) => &outcome.group_path,
        }
    }
}

/// Core's `toJsonReport`/`toGroupJsonReport` (pretty-printed as `JSON.stringify(_, null, 2)`) and
/// `toJunitReport`.
pub trait ReportWriter: Send + Sync {
    fn render(&self, report: &HeldReport, format: ReportFormat) -> Result<String, PremanError>;
}

/// `renderReport` in `engine/host.ts`, on the same writers the CLI's reporters use.
pub struct CoreWriter;

impl ReportWriter for CoreWriter {
    fn render(&self, report: &HeldReport, format: ReportFormat) -> Result<String, PremanError> {
        let run = match report {
            HeldReport::Single(outcome) => RunReport::Single(outcome),
            HeldReport::Group(outcome) => RunReport::Group(outcome),
        };
        Ok(match (format, run) {
            (ReportFormat::Junit, run) => to_junit_report(run),
            (ReportFormat::Json, RunReport::Single(outcome)) => stringify(&to_json_report(outcome), JSON_INDENT),
            (ReportFormat::Json, RunReport::Group(outcome)) => stringify(&to_group_json_report(outcome), JSON_INDENT),
        })
    }
}

pub struct Reports {
    held: Mutex<VecDeque<(String, HeldReport)>>,
    writer: Box<dyn ReportWriter>,
}

impl Reports {
    pub fn new(writer: Box<dyn ReportWriter>) -> Self {
        Self {
            held: Mutex::new(VecDeque::new()),
            writer,
        }
    }

    /// Keeps what `run_id` produced; a cancelled run is kept too, it has a partial outcome.
    pub fn remember(&self, run_id: &str, result: &RunSelectionResult) {
        let report = match (&result.group, &result.outcome) {
            (Some(group), _) => HeldReport::Group(group.clone()),
            (None, Some(outcome)) => HeldReport::Single(outcome.clone()),
            (None, None) => return,
        };
        let Ok(mut held) = self.held.lock() else { return };
        held.retain(|(id, _)| id != run_id);
        held.push_back((run_id.to_owned(), report));
        while held.len() > RETAINED_REPORTS {
            held.pop_front();
        }
    }

    pub fn report(&self, run_id: &str, format: ReportFormat) -> Result<RunReportText, EngineError> {
        let report = self
            .held
            .lock()
            .ok()
            .and_then(|held| {
                held.iter()
                    .find(|(id, _)| id == run_id)
                    .map(|(_, report)| report.clone())
            })
            .ok_or_else(|| {
                engine_error(
                    PremanError::new(format!("no report is held for {run_id}"))
                        .with_details(vec![NO_REPORT_DETAIL.to_owned()]),
                )
            })?;
        let text = self.writer.render(&report, format).map_err(engine_error)?;
        Ok(RunReportText {
            format,
            text,
            suggested_name: report_name(report.subject(), run_id, format),
        })
    }
}

/// `payment/nested` run as `run-3` -> `payment-nested-run-3.json`: every run of the subject unsafe
/// characters folded to one separator.
pub fn report_name(subject: &str, run_id: &str, format: ReportFormat) -> String {
    let joined = subject
        .split(SELECTOR_SEPARATOR)
        .collect::<Vec<_>>()
        .join(NAME_SEPARATOR);
    let mut name = String::with_capacity(joined.len());
    let mut unsafe_run = false;
    for ch in joined.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-') {
            name.push(ch);
            unsafe_run = false;
        } else if !unsafe_run {
            name.push_str(NAME_SEPARATOR);
            unsafe_run = true;
        }
    }
    format!("{name}{NAME_SEPARATOR}{run_id}.{}", format.extension())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_a_subject_when_named_then_separators_and_unsafe_runs_fold_to_one_dash() {
        assert_eq!(
            report_name("payment/nested", "run-3", ReportFormat::Json),
            "payment-nested-run-3.json"
        );
        assert_eq!(
            report_name("payment/Echo Two ✓", "run-1", ReportFormat::Junit),
            "payment-Echo-Two--run-1.xml"
        );
        assert_eq!(report_name("a b/c", "run-9", ReportFormat::Json), "a-b-c-run-9.json");
    }

    #[test]
    fn given_no_run_when_exported_then_the_engine_says_only_recent_runs_are_held() {
        let reports = Reports::new(Box::new(CoreWriter));
        let error = reports.report("run-1", ReportFormat::Json).unwrap_err();
        assert_eq!(error.message, "no report is held for run-1");
        assert_eq!(error.details, vec![NO_REPORT_DETAIL.to_owned()]);
    }
}
