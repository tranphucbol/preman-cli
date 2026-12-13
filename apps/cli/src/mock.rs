//! `preman mock`: the workspace's saved examples as mock routes (record 122). Phase 0 prints
//! what would answer, and the conflicts, without opening a socket.

use std::collections::HashMap;
use std::path::Path;

use indexmap::IndexMap;
use preman_api::select::FAIL_ON_AMBIGUITY;
use preman_api::selection::{select_environment, select_target};
use preman_errors::{Exit, PremanError};
use preman_mock::{Conflict, RouteTable, build_routes, conflicts};
use preman_workspace::collections::{RequestEntry, RunTarget, list_requests};
use preman_workspace::definitions::{GroupDefinition, collection_variables_of};
use preman_workspace::discover::require_workspace;
use preman_workspace::environments::load_globals;
use serde_json::{Value, json};

use crate::args::Parsed;
use crate::cli::{environment_choice, out, selector};
use crate::color::{bold, cyan, dim, red, yellow};
use crate::render::to_json;
use crate::text::{pad_end, utf16_len};

pub const MOCK_COMMAND: &str = "mock";
const SUBCOMMANDS: &str = "expected `routes`";
/// Wide enough for `DELETE` and `OPTIONS`, so paths line up across methods.
const METHOD_COLUMN: usize = 7;

/// `preman mock --help`. Kept apart from the global help, whose text is recorded.
pub fn help() -> String {
    "preman mock — answer calls with the workspace's saved examples
(postman/collections/**/.resources/<Request>.resources/examples/*.example.yaml)

Usage
  preman mock routes [<request or folder>] [options]   what would answer each call, and the
                                                       calls two requests would both answer

Options
  -e, --env <name>   environment the example URLs resolve {{variables}} from
                     (auto-selected if only one exists)
  --json             the route table as JSON

A route is an example's method, path and query. An unresolved {{variable}} and a :name segment
match any one segment; the origin is dropped. Two requests with examples on the same route are a
conflict: the mock answers such a call 500 and lists both instead of picking one.

HTTP only: a gRPC client cannot call the mock.

Exit codes
  0 printed (conflicts included), 1 a bad selector, example file or environment"
        .to_string()
}

pub fn command(
    values: &Parsed,
    dir: &str,
    rest: &[String],
    json: bool,
) -> Result<Exit, PremanError> {
    let Some((sub, rest)) = rest.split_first() else {
        out(&format!("{}\n", help()));
        return Ok(Exit::Cli);
    };
    match sub.as_str() {
        "routes" => routes(values, dir, rest, json),
        other => Err(
            PremanError::new(format!("unknown mock command \"{other}\""))
                .with_details([SUBCOMMANDS]),
        ),
    }
}

fn routes(values: &Parsed, dir: &str, rest: &[String], json: bool) -> Result<Exit, PremanError> {
    let ws = require_workspace(dir)?;
    let all = list_requests(&ws)?;
    let requests = match selector(rest) {
        None => all,
        Some(given) => match select_target(&all, Some(&given), &FAIL_ON_AMBIGUITY)? {
            RunTarget::Request(entry) => vec![entry],
            RunTarget::Group(group) => group.requests,
        },
    };
    let environment = select_environment(&ws, &environment_choice(values), &FAIL_ON_AMBIGUITY)?
        .map(|entry| entry.values)
        .unwrap_or_default();
    let globals = load_globals(&ws)?;
    let collections: HashMap<&str, IndexMap<String, String>> = requests
        .iter()
        .map(|entry| (entry.file.as_str(), collection_variables(entry)))
        .collect();
    // The runner's order: environment over collection over globals.
    let resolve = |entry: &RequestEntry, name: &str| {
        environment
            .get(name)
            .or_else(|| collections.get(entry.file.as_str())?.get(name))
            .or_else(|| globals.get(name))
            .cloned()
    };
    let table = build_routes(Path::new(&ws.root), &requests, &resolve)?;
    let conflicts = conflicts(&table);
    out(&format!(
        "{}\n",
        render_routes(&ws.root, &table, &conflicts, json)
    ));
    Ok(Exit::Ok)
}

fn collection_variables(entry: &RequestEntry) -> IndexMap<String, String> {
    let ancestors: Vec<GroupDefinition> = entry
        .ancestors
        .iter()
        .map(|ancestor| GroupDefinition::clone(ancestor))
        .collect();
    collection_variables_of(&ancestors)
}

fn render_routes(root: &str, table: &RouteTable, conflicts: &[Conflict], json: bool) -> String {
    if json {
        return to_json(&routes_json(root, table, conflicts));
    }
    let mut lines = vec![dim(&format!("workspace {root}")), String::new()];
    if table.routes.is_empty() {
        lines.push(yellow("no examples found"));
    } else {
        lines.push(bold("routes"));
        let widest = |width: &dyn Fn(&preman_mock::Route) -> usize| {
            table.routes.iter().map(width).max().unwrap_or(0)
        };
        let path_width = widest(&|route| utf16_len(&route.shown()));
        let request_width = widest(&|route| utf16_len(&route.request));
        let name_width = table
            .examples
            .iter()
            .map(|example| utf16_len(&example.name))
            .max()
            .unwrap_or(0);
        for route in &table.routes {
            for id in &route.examples {
                let example = table.example(*id);
                lines.push(format!(
                    "  {}{}  {}  {}  {}",
                    cyan(&pad_end(&route.method, METHOD_COLUMN)),
                    pad_end(&route.shown(), path_width),
                    dim(&pad_end(&route.request, request_width)),
                    pad_end(&example.name, name_width),
                    example.status,
                ));
            }
        }
    }
    if !table.warnings.is_empty() {
        lines.push(String::new());
        lines.push(bold("skipped"));
        for warning in &table.warnings {
            lines.push(format!(
                "  {}  {}",
                yellow(&warning.message),
                dim(&warning.file)
            ));
        }
    }
    for conflict in conflicts {
        lines.push(String::new());
        lines.push(format!(
            "{}  {} {}",
            red("conflict"),
            conflict.method,
            conflict.path
        ));
        let request_width = conflict
            .routes
            .iter()
            .map(|id| utf16_len(&table.route(*id).request))
            .max()
            .unwrap_or(0);
        for id in &conflict.routes {
            let route = table.route(*id);
            let first = table.example(route.examples[0]);
            lines.push(format!(
                "  {}  {}",
                pad_end(&route.request, request_width),
                dim(&first.name)
            ));
        }
    }
    lines.join("\n")
}

fn routes_json(root: &str, table: &RouteTable, conflicts: &[Conflict]) -> Value {
    json!({
        "root": root,
        "routes": table.routes.iter().map(|route| json!({
            "method": route.method,
            "path": route.shown(),
            "request": route.request,
            "requestFile": route.request_file,
            "examples": route.examples.iter().map(|id| {
                let example = table.example(*id);
                json!({ "name": example.name, "status": example.status, "file": example.file })
            }).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "conflicts": conflicts.iter().map(|conflict| json!({
            "method": conflict.method,
            "path": conflict.path,
            "candidates": conflict.routes.iter().map(|id| {
                let route = table.route(*id);
                json!({
                    "request": route.request,
                    "example": table.example(route.examples[0]).name,
                })
            }).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "warnings": table.warnings.iter().map(|warning| json!({
            "file": warning.file,
            "message": warning.message,
        })).collect::<Vec<_>>(),
    })
}
