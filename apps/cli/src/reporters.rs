//! `packages/cli/src/reporters/`: cli, json and junit, and which of them writes to stdout.

use preman_errors::PremanError;
use preman_report::{RunReport, stringify, to_group_json_report, to_json_report, to_junit_report};

use crate::render::outcome::{render_group_outcome, render_run_outcome};

const DEFAULT_REPORTER: &str = "cli";
const REPORTER_SEPARATOR: char = ',';
const JSON_INDENT: usize = 2;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Reporter {
    Cli,
    Json,
    Junit,
}

/// In `REPORTERS` order, which `--help` and the unknown-reporter error list.
pub const REPORTERS: [Reporter; 3] = [Reporter::Cli, Reporter::Json, Reporter::Junit];

impl Reporter {
    pub fn name(self) -> &'static str {
        match self {
            Reporter::Cli => "cli",
            Reporter::Json => "json",
            Reporter::Junit => "junit",
        }
    }

    fn exportable(self) -> bool {
        self != Reporter::Cli
    }

    fn render(self, result: RunReport<'_>, verbose: bool) -> String {
        match (self, result) {
            (Reporter::Cli, RunReport::Single(outcome)) => render_run_outcome(outcome, verbose),
            (Reporter::Cli, RunReport::Group(group)) => render_group_outcome(group, verbose),
            (Reporter::Json, RunReport::Single(outcome)) => {
                stringify(&to_json_report(outcome), JSON_INDENT)
            }
            (Reporter::Json, RunReport::Group(group)) => {
                stringify(&to_group_json_report(group), JSON_INDENT)
            }
            (Reporter::Junit, result) => to_junit_report(result),
        }
    }
}

pub fn reporter_names() -> String {
    REPORTERS.map(Reporter::name).join(", ")
}

#[derive(Clone, Debug)]
pub struct ResolvedReporter {
    pub reporter: Reporter,
    pub export_path: Option<String>,
}

pub struct RenderedReports {
    /// The one reporter without an export path, if any.
    pub output: String,
    pub files: Vec<(String, String)>,
}

pub fn render_reports(
    result: RunReport<'_>,
    reporters: &[ResolvedReporter],
    verbose: bool,
) -> RenderedReports {
    let mut output = String::new();
    let mut files = Vec::new();
    for resolved in reporters {
        let content = resolved.reporter.render(result, verbose);
        match &resolved.export_path {
            None => output = content,
            Some(path) => files.push((path.clone(), content)),
        }
    }
    RenderedReports { output, files }
}

/// True when a person is reading stdout, which is the only time warnings are shown.
pub fn has_human_reporter(reporters: &[ResolvedReporter]) -> bool {
    reporters.iter().any(|r| r.reporter == Reporter::Cli)
}

pub fn resolve_reporters(names: &[String]) -> Result<Vec<Reporter>, PremanError> {
    let requested: Vec<String> = names
        .iter()
        .flat_map(|name| name.split(REPORTER_SEPARATOR))
        .map(|name| preman_protobuf::jsval::js_trim(name).to_string())
        .collect();
    let requested = if requested.is_empty() {
        vec![DEFAULT_REPORTER.to_string()]
    } else {
        requested
    };
    let mut unique: Vec<String> = Vec::new();
    for name in requested {
        if !unique.contains(&name) {
            unique.push(name);
        }
    }
    unique
        .iter()
        .map(|name| {
            REPORTERS
                .into_iter()
                .find(|r| r.name() == name)
                .ok_or_else(|| {
                    PremanError::new(format!("unknown reporter \"{name}\""))
                        .with_details([format!("available reporters: {}", reporter_names())])
                })
        })
        .collect()
}

/// `exportPaths` is `{ json, junit }`, in that order.
pub fn resolve_reporter_targets(
    names: &[String],
    export_paths: &[(Reporter, Option<String>)],
) -> Result<Vec<ResolvedReporter>, PremanError> {
    let reporters = resolve_reporters(names)?;
    for (reporter, path) in export_paths {
        if path.is_some() && !reporters.contains(reporter) {
            let name = reporter.name();
            return Err(PremanError::new(format!(
                "--reporter-{name}-export requires reporter \"{name}\" to be enabled"
            )));
        }
    }
    let mut resolved = Vec::new();
    for reporter in reporters {
        let export_path = export_paths
            .iter()
            .find(|(r, _)| *r == reporter)
            .and_then(|(_, path)| path.clone());
        if export_path.is_some() && !reporter.exportable() {
            return Err(PremanError::new(format!(
                "reporter \"{}\" cannot be exported to a file",
                reporter.name()
            )));
        }
        resolved.push(ResolvedReporter {
            reporter,
            export_path,
        });
    }
    let stdout: Vec<String> = resolved
        .iter()
        .filter(|r| r.export_path.is_none())
        .map(|r| format!("\"{}\"", r.reporter.name()))
        .collect();
    if stdout.len() > 1 {
        return Err(
            PremanError::new(format!("reporters {} all target stdout", stdout.join(", ")))
                .with_details(["give each additional reporter an export path"]),
        );
    }
    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|n| (*n).to_string()).collect()
    }

    #[test]
    fn given_no_reporter_when_resolved_then_cli_is_the_default() {
        let resolved = resolve_reporter_targets(&[], &[]).unwrap_or_default();
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].reporter, Reporter::Cli);
    }

    #[test]
    fn given_two_stdout_reporters_when_resolved_then_it_is_refused() {
        let error = resolve_reporter_targets(&names(&["cli, json"]), &[])
            .err()
            .unwrap_or_default();
        assert_eq!(
            error.message,
            "reporters \"cli\", \"json\" all target stdout"
        );
        let error =
            resolve_reporter_targets(&names(&["cli"]), &[(Reporter::Junit, Some("x".into()))])
                .err()
                .unwrap_or_default();
        assert_eq!(
            error.message,
            "--reporter-junit-export requires reporter \"junit\" to be enabled"
        );
        let error = resolve_reporters(&names(&["xml"]))
            .err()
            .unwrap_or_default();
        assert_eq!(error.details, ["available reporters: cli, json, junit"]);
    }
}
