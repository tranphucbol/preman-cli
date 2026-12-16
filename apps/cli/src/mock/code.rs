//! `preman mock list` and `preman mock endpoints <name>`: Postman 12's code mocks under
//! `postman/mocks/` (record 125), read without running them.

use preman_api::code_mocks::{MockReport, MockSummary, find_code_mock, list_code_mocks};
use preman_errors::{Exit, PremanError};

use super::METHOD_COLUMN;
use crate::cli::out;
use crate::color::{bold, cyan, dim, yellow};
use crate::render::to_json;
use crate::text::{pad_end, utf16_len};

pub const LIST_COMMAND: &str = "list";
pub const ENDPOINTS_COMMAND: &str = "endpoints";

pub fn list(dir: &str, json: bool) -> Result<Exit, PremanError> {
    let report = list_code_mocks(dir)?;
    let text = if json {
        to_json(&report)
    } else {
        render_list(&report)
    };
    out(&format!("{text}\n"));
    Ok(Exit::Ok)
}

pub fn endpoints(dir: &str, rest: &[String], json: bool) -> Result<Exit, PremanError> {
    let [name] = rest else {
        return Err(
            PremanError::new("preman mock endpoints takes one mock name")
                .with_exit_code(Exit::Cli)
                .with_details(["preman mock list names them"]),
        );
    };
    let report = list_code_mocks(dir)?;
    let summary = find_code_mock(&report, name)?;
    let text = if json {
        to_json(&summary.mock.endpoints)
    } else {
        render_endpoints(&report.root, &summary)
    };
    out(&format!("{text}\n"));
    Ok(Exit::Ok)
}

fn render_list(report: &MockReport) -> String {
    let mut lines = vec![dim(&format!("workspace {}", report.root)), String::new()];
    if report.mocks.is_empty() {
        lines.push(yellow("no code mocks under postman/mocks"));
    } else {
        lines.push(bold("code mocks"));
        let name_width = widest(report, |s| utf16_len(&s.mock.name));
        let title_width = widest(report, |s| utf16_len(&s.mock.title));
        for summary in &report.mocks {
            let mock = &summary.mock;
            let what = match summary.needs_node.first() {
                Some(site) => yellow(&format!(
                    "needs Node: require(\"{}\") at {}:{}",
                    site.module, site.file, site.line
                )),
                None => format!(
                    "{} endpoints, scenarios {}",
                    mock.endpoints.len(),
                    mock.scenarios
                        .iter()
                        .map(|s| s.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            };
            lines.push(format!(
                "  {}  {}  {}  {}",
                cyan(&pad_end(&mock.name, name_width)),
                pad_end(&mock.title, title_width),
                what,
                dim(&mock.folder)
            ));
        }
    }
    if !report.problems.is_empty() {
        lines.push(String::new());
        lines.push(bold("skipped"));
        for problem in &report.problems {
            lines.push(format!(
                "  {}  {}",
                yellow(&problem.message),
                dim(&problem.file)
            ));
        }
    }
    lines.join("\n")
}

fn widest(report: &MockReport, width: impl Fn(&MockSummary) -> usize) -> usize {
    report.mocks.iter().map(width).max().unwrap_or(0)
}

fn render_endpoints(root: &str, summary: &MockSummary) -> String {
    let mock = &summary.mock;
    let file = &mock.default_scenario().file;
    let mut lines = vec![
        dim(&format!("workspace {root}")),
        String::new(),
        format!("{}  {}", bold(&mock.name), dim(file)),
    ];
    if mock.endpoints.is_empty() {
        lines.push(yellow(
            "  no // @endpoint METHOD /path comments in the default scenario",
        ));
    }
    let path_width = mock
        .endpoints
        .iter()
        .map(|e| utf16_len(&e.path))
        .max()
        .unwrap_or(0);
    for endpoint in &mock.endpoints {
        lines.push(format!(
            "  {}{}  {}",
            cyan(&pad_end(&endpoint.method, METHOD_COLUMN)),
            pad_end(&endpoint.path, path_width),
            dim(&format!("line {}", endpoint.line))
        ));
    }
    lines.join("\n")
}
