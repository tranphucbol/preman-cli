//! `preman flow`'s text: a run's log lines, the flows a workspace has, their lint, the kinds
//! preman runs and the runs history kept. Every run line is the log's sentence (plan 034, "Run
//! logs"), so the terminal reads like the run drawer.

use preman_flow::kind::KindDescriptor;
use preman_flow::log::{Row, Tone, offset};
use preman_flow::wire::{EnvWrite, FlowView, StopReason};
use preman_history::FlowRunRow;
use serde_json::json;

use super::to_json;
use crate::color::{bold, cyan, dim, green, red, yellow};
use crate::text::{pad_end, plural, utf16_len};

/// A request's sentence is padded to this, so outcomes line up the way the plan's log does.
const DETAIL_COLUMN: usize = 44;
/// `12 nodes`, padded so the state after it lines up.
const NODES_COLUMN: usize = 8;
const OK_MARK: &str = "✓";
const FAILED_MARK: &str = "✗";
const HEARTBEAT_MARK: &str = "…";
/// Lines under a row start under its title: past `+0.018  `.
const WRITE_INDENT: &str = "        ";

fn paint(outcome: &str, tone: Tone) -> String {
    match tone {
        Tone::Ok => green(outcome),
        Tone::Danger => red(outcome),
        Tone::Dim => dim(outcome),
        Tone::Plain => outcome.to_owned(),
    }
}

/// `+0.018  Create order  POST /v2/orders  200 · 182 ms        3 tests passed`.
pub fn render_row(row: &Row, title: &str, width: usize) -> String {
    let head = format!("{}  {}", dim(&offset(row.t_ms)), pad_end(title, width));
    // A firing inside a loop ends with its pass: `[3/10]`.
    let pass = row.pass.as_ref().map_or_else(String::new, |pass| {
        format!("  {}", dim(&format!("[{pass}]")))
    });
    if row.outcome.is_empty() {
        return format!("{head}  {}{pass}", paint(&row.detail, row.tone));
    }
    let detail = if row.tone == Tone::Dim {
        dim(&pad_end(&row.detail, DETAIL_COLUMN))
    } else {
        pad_end(&row.detail, DETAIL_COLUMN)
    };
    format!("{head}  {detail}  {}{pass}", paint(&row.outcome, row.tone))
}

/// A request's environment write under its row: `saved token=jwt → postman/environments/QC…`,
/// dim, or `not saved token=jwt: why` in the warn colour.
pub fn render_write(write: &EnvWrite) -> String {
    let line = format!("{WRITE_INDENT}{}", write.sentence());
    if write.refused.is_some() {
        yellow(&line)
    } else {
        dim(&line)
    }
}

/// `… Wait for IPN waiting 10 s, 2 callbacks seen, none matched`; inside a loop,
/// `… Send waiting 10 s, pass 3/10`.
pub fn render_heartbeat(
    title: &str,
    seconds: u64,
    seen: Option<(u64, u64, &str)>,
    pass: Option<&str>,
) -> String {
    let mut text = format!("{HEARTBEAT_MARK} {title} waiting {seconds} s");
    if let Some(pass) = pass {
        text.push_str(&format!(", pass {pass}"));
    }
    if let Some((items, matched, noun)) = seen {
        let counted = if items == 1 {
            format!("1 {noun}")
        } else {
            format!("{items} {noun}s")
        };
        let matched = if matched == 0 {
            "none matched".to_owned()
        } else {
            format!("{matched} matched")
        };
        text.push_str(&format!(", {counted} seen, {matched}"));
    }
    dim(&text)
}

/// The run's last line: why it stopped.
pub fn render_stop(stop: &StopReason, ok: bool) -> String {
    let sentence = stop.sentence();
    if ok { green(&sentence) } else { red(&sentence) }
}

/// One flow as `flow list` shows it.
pub struct Listed<'a> {
    pub id: &'a str,
    pub view: Result<&'a FlowView, &'a str>,
}

fn inputs_of(view: &FlowView) -> Vec<String> {
    view.nodes
        .iter()
        .filter(|node| node.type_id.starts_with("ev/endpoint"))
        .flat_map(|node| node.outputs.iter())
        .filter(|port| port.id.contains('|'))
        .map(|port| port.label.clone())
        .collect()
}

pub fn render_flow_list(root: &str, flows: &[Listed<'_>], json: bool) -> String {
    if json {
        return to_json(&json!({
            "root": root,
            "flows": flows.iter().map(|flow| match flow.view {
                Ok(view) => json!({
                    "id": flow.id,
                    "name": view.name,
                    "nodes": view.nodes.len(),
                    "inputs": inputs_of(view),
                    "scenarios": view.scenarios.iter().map(|s| &s.name).collect::<Vec<_>>(),
                    "problems": view.problems,
                }),
                Err(error) => json!({ "id": flow.id, "error": error }),
            }).collect::<Vec<_>>(),
        }));
    }
    let mut lines = vec![dim(&format!("workspace {root}")), String::new()];
    if flows.is_empty() {
        lines.push(yellow("no flows found under postman/flows"));
        return lines.join("\n");
    }
    lines.push(bold("flows"));
    let width = flows
        .iter()
        .map(|flow| {
            flow.view
                .map_or(utf16_len(flow.id), |view| utf16_len(&view.name))
        })
        .max()
        .unwrap_or(0);
    let id_width = flows
        .iter()
        .map(|flow| utf16_len(flow.id))
        .max()
        .unwrap_or(0);
    for flow in flows {
        match flow.view {
            Ok(view) => {
                let state = if view.problems.is_empty() {
                    green("ok")
                } else {
                    red(&plural(view.problems.len(), "problem"))
                };
                let mut line = format!(
                    "  {}  {}  {}  {state}",
                    cyan(&pad_end(&view.name, width)),
                    dim(&pad_end(flow.id, id_width)),
                    pad_end(&plural(view.nodes.len(), "node"), NODES_COLUMN),
                );
                let inputs = inputs_of(view);
                if !inputs.is_empty() {
                    line.push_str(&dim(&format!("  inputs {}", inputs.join(", "))));
                }
                if !view.scenarios.is_empty() {
                    let names: Vec<&str> = view.scenarios.iter().map(|s| s.name.as_str()).collect();
                    line.push_str(&dim(&format!("  scenarios {}", names.join(", "))));
                }
                lines.push(line);
            }
            Err(error) => lines.push(format!(
                "  {}  {}  {}",
                cyan(&pad_end(flow.id, width)),
                dim(&pad_end(flow.id, id_width)),
                red(error)
            )),
        }
    }
    lines.join("\n")
}

pub fn render_flow_lint(root: &str, flows: &[Listed<'_>], json: bool) -> String {
    if json {
        return to_json(&json!({
            "root": root,
            "flows": flows.iter().map(|flow| match flow.view {
                Ok(view) => json!({
                    "id": flow.id,
                    "name": view.name,
                    "ok": view.problems.is_empty(),
                    "problems": view.problems,
                    "warnings": view.warnings,
                }),
                Err(error) => json!({ "id": flow.id, "ok": false, "problems": [error], "warnings": [] }),
            }).collect::<Vec<_>>(),
        }));
    }
    let mut lines = vec![dim(&format!("workspace {root}")), String::new()];
    let mut failed = 0;
    for flow in flows {
        let (name, problems, warnings): (&str, Vec<&str>, Vec<&str>) = match flow.view {
            Ok(view) => (
                &view.name,
                view.problems.iter().map(String::as_str).collect(),
                view.warnings.iter().map(String::as_str).collect(),
            ),
            Err(error) => (flow.id, vec![error], Vec::new()),
        };
        let mark = if problems.is_empty() {
            green(OK_MARK)
        } else {
            failed += 1;
            red(FAILED_MARK)
        };
        lines.push(format!("  {mark} {}  {}", cyan(name), dim(flow.id)));
        for problem in problems {
            lines.push(format!("      {}  {problem}", red("error")));
        }
        for warning in warnings {
            lines.push(format!("      {}  {warning}", yellow("warn ")));
        }
    }
    lines.push(String::new());
    if failed == 0 {
        lines.push(green(&format!(
            "clean — {} checked",
            plural(flows.len(), "flow")
        )));
    } else {
        lines.push(format!(
            "{} in {} checked",
            red(&format!("{failed} with problems")),
            plural(flows.len(), "flow")
        ));
    }
    lines.join("\n")
}

pub fn render_kinds(kinds: &[&KindDescriptor], json: bool) -> String {
    if json {
        return to_json(kinds);
    }
    let width = kinds
        .iter()
        .map(|kind| kind.type_id.len())
        .max()
        .unwrap_or(0);
    let mut lines = vec![bold("node kinds preman runs")];
    for kind in kinds {
        let group = serde_json::to_value(kind.group)
            .ok()
            .and_then(|group| group.as_str().map(str::to_owned))
            .unwrap_or_default();
        lines.push(format!(
            "  {}  {}  {}",
            cyan(&pad_end(&kind.type_id, width)),
            kind.title,
            dim(&group)
        ));
    }
    lines.join("\n")
}

/// `2026-12-06 10:22:03`, UTC, from the ISO text.
fn when(started: u64) -> String {
    let iso = preman_api::flow_file::iso_from_ms(started);
    iso.get(..19).unwrap_or(&iso).replace('T', " ")
}

fn outcome_of(row: &FlowRunRow) -> String {
    match row.exit_code {
        None => yellow("running"),
        Some(0) => green(row.outcome.as_deref().unwrap_or("completed")),
        Some(code) => red(&format!(
            "{} (exit {code})",
            row.outcome.as_deref().unwrap_or("failed")
        )),
    }
}

pub fn render_runs(root: &str, runs: &[FlowRunRow], json: bool) -> String {
    if json {
        return to_json(runs);
    }
    let mut lines = vec![dim(&format!("workspace {root}")), String::new()];
    if runs.is_empty() {
        lines.push(yellow("no flow runs in history"));
        return lines.join("\n");
    }
    let width = runs
        .iter()
        .map(|run| utf16_len(&run.name))
        .max()
        .unwrap_or(0);
    for run in runs {
        let took = run
            .duration_ms
            .map(preman_flow::wire::duration)
            .unwrap_or_default();
        let by = match &run.agent {
            Some(agent) => format!("{} · {agent}", via_name(run)),
            None => via_name(run),
        };
        lines.push(format!(
            "  {}  {}  {}  {}  {}  {}",
            bold(&format!("#{}", run.id)),
            dim(&when(run.started)),
            cyan(&pad_end(&run.name, width)),
            outcome_of(run),
            took,
            dim(&format!("{by} · {}", run.run_id)),
        ));
    }
    lines.join("\n")
}

fn via_name(run: &FlowRunRow) -> String {
    serde_json::to_value(run.via)
        .ok()
        .and_then(|via| via.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// `flow log`'s first line: which run this is.
pub fn render_log_header(run: &FlowRunRow) -> String {
    let mut parts = vec![
        bold(&run.name),
        format!("run #{}", run.id),
        when(run.started),
        format!("via {}", via_name(run)),
    ];
    if let Some(scenario) = &run.scenario {
        parts.push(format!("scenario {scenario}"));
    }
    if let Some(environment) = &run.environment {
        parts.push(format!("environment {environment}"));
    }
    parts.join(&dim(" · "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_flow_names_in_many_bytes_a_character_when_listed_then_their_columns_line_up() {
        let flows = [
            Listed {
                id: "postman/flows/café ✓.flow",
                view: Err("broken"),
            },
            Listed {
                id: "postman/flows/plain-words.flow",
                view: Err("broken"),
            },
        ];
        let text = render_flow_list("/ws", &flows, false);
        let ends: Vec<usize> = text
            .lines()
            .filter(|line| line.ends_with("broken"))
            .map(|line| line.encode_utf16().count())
            .collect();
        assert_eq!(ends.len(), 2, "{text}");
        assert_eq!(ends[0], ends[1], "{text}");
    }
}
