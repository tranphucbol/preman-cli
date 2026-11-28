//! `render/command.ts`: a copied command, then what it does not carry and what it reveals.

use core_api_rs::command::plan::{AUTH_SCOPE, CommandPlan, Revealed};

use super::to_json;
use crate::color::{cyan, dim, yellow};
use crate::text::{pad_end, utf16_len};

/// Two spaces past the widest field, so the reasons line up without a table.
const REASON_GAP: usize = 2;
const REQUEST_ORIGIN_LABEL: &str = "request";
const OWN_AUTH_SOURCE: &str = "the request's own auth block";

fn source_of(entry: &Revealed) -> String {
    if entry.scope != AUTH_SCOPE {
        return entry.scope.to_string();
    }
    match entry.origin.as_deref() {
        None | Some(REQUEST_ORIGIN_LABEL) => OWN_AUTH_SOURCE.to_string(),
        Some(origin) => format!("inherited from {origin}"),
    }
}

/// `field`/`reason` pairs aligned under a heading.
pub fn aligned_lines(heading: &str, rows: &[(String, String)]) -> Vec<String> {
    let Some(widest) = rows.iter().map(|(field, _)| utf16_len(field)).max() else {
        return Vec::new();
    };
    let width = widest + REASON_GAP;
    std::iter::once(format!("  {heading}"))
        .chain(
            rows.iter().map(|(field, reason)| {
                format!("    {}{}", cyan(&pad_end(field, width)), dim(reason))
            }),
        )
        .collect()
}

pub fn warning_lines(warnings: &[String]) -> Vec<String> {
    if warnings.is_empty() {
        return Vec::new();
    }
    std::iter::once(format!("  {}", yellow("Warnings")))
        .chain(warnings.iter().map(|w| format!("    {}", dim(w))))
        .collect()
}

pub fn render_command(plan: &CommandPlan, json: bool) -> String {
    if json {
        return to_json(plan);
    }
    let unexpressed: Vec<(String, String)> = plan
        .unexpressed
        .iter()
        .map(|e| (e.field.clone(), e.reason.clone()))
        .collect();
    let revealed: Vec<(String, String)> = plan
        .revealed
        .iter()
        .map(|e| (e.name.clone(), source_of(e)))
        .collect();
    let sections = [
        aligned_lines(&yellow("Not in this command"), &unexpressed),
        aligned_lines(&yellow("In cleartext"), &revealed),
        warning_lines(&plan.warnings),
    ];
    let mut lines = vec![plan.command.clone()];
    for section in sections.into_iter().filter(|s| !s.is_empty()) {
        lines.push(String::new());
        lines.extend(section);
    }
    lines.join("\n")
}
