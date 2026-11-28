//! `render/lint.ts`.

use core_api_rs::lint::{LintFinding, LintReport, LintSeverity};

use super::to_json;
use crate::color::{bold, cyan, dim, green, red, yellow};
use crate::text::plural;

/// Two lines per finding: what is wrong, then what to do.
fn paint_finding(item: &LintFinding, verbose: bool, lines: &mut Vec<String>) {
    let badge = match item.severity {
        LintSeverity::Error => red("error"),
        LintSeverity::Warning => yellow("warn "),
    };
    let place = item
        .field
        .as_deref()
        .map_or(String::new(), |f| format!(" {}", cyan(f)));
    let rule = if verbose {
        format!(" {}", dim(&format!("[{}]", item.rule)))
    } else {
        String::new()
    };
    lines.push(format!("    {badge}{place}  {}{rule}", item.message));
    lines.push(format!("           {}", dim(&item.remedy)));
}

pub fn render_lint(report: &LintReport, json: bool, verbose: bool) -> String {
    if json {
        return to_json(report);
    }
    let mut lines = vec![dim(&format!("workspace {}", report.root)), String::new()];

    if !report.workspace.is_empty() {
        lines.push(bold("workspace"));
        for item in &report.workspace {
            paint_finding(item, verbose, &mut lines);
        }
        lines.push(String::new());
    }

    for request in &report.requests {
        lines.push(format!("  {}  {}", cyan(&request.path), dim(&request.file)));
        for item in &request.findings {
            paint_finding(item, verbose, &mut lines);
        }
    }

    if report.errors == 0 && report.warnings == 0 {
        lines.push(green(&format!(
            "clean — {} checked",
            plural(report.checked, "request")
        )));
        return lines.join("\n");
    }

    let mut tally = Vec::new();
    if report.errors > 0 {
        tally.push(red(&plural(report.errors, "error")));
    }
    if report.warnings > 0 {
        tally.push(yellow(&plural(report.warnings, "warning")));
    }
    lines.push(String::new());
    lines.push(format!(
        "{} in {} checked",
        tally.join(", "),
        plural(report.checked, "request")
    ));
    lines.join("\n")
}
