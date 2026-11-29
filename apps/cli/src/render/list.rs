//! `render/list.ts`.

use core_api_rs::inspect::WorkspaceSnapshot;
use serde_json::json;

use super::to_json;
use crate::color::{bold, cyan, dim, yellow};

const GRPC_KIND: &str = "grpc-request";

/// `includeDirs` is deliberately omitted: `--json` has never carried it.
fn list_json(snapshot: &WorkspaceSnapshot) -> String {
    to_json(&json!({
        "root": snapshot.root,
        "workspaceId": snapshot.workspace_id,
        "requests": snapshot.requests.iter().map(|r| json!({
            "path": r.path, "name": r.name, "kind": r.kind, "file": r.file,
        })).collect::<Vec<_>>(),
        "environments": snapshot.environments.iter().map(|e| json!({
            "name": e.name, "file": e.file, "keys": e.keys,
        })).collect::<Vec<_>>(),
        "specs": snapshot.specs,
    }))
}

pub fn render_list(snapshot: &WorkspaceSnapshot, json: bool, verbose: bool) -> String {
    if json {
        return list_json(snapshot);
    }
    let mut lines = vec![dim(&format!("workspace {}", snapshot.root)), String::new()];

    if snapshot.requests.is_empty() {
        lines.push(yellow("no requests found under postman/collections"));
    } else {
        lines.push(bold("requests"));
        let mut current = String::new();
        for request in &snapshot.requests {
            let mut parts = vec![request.collection.as_str()];
            parts.extend(request.folders.iter().map(String::as_str));
            let group = parts.join("/");
            if group != current {
                lines.push(format!("  {}", cyan(&group)));
                current = group;
            }
            let kind = if request.kind == GRPC_KIND {
                dim("grpc")
            } else {
                yellow(&request.kind)
            };
            lines.push(format!("    {}  {kind}", request.name));
        }
    }

    lines.extend([String::new(), bold("environments")]);
    if snapshot.environments.is_empty() {
        lines.push(yellow("  none"));
    } else {
        for env in &snapshot.environments {
            lines.push(format!(
                "  {}  {}",
                env.name,
                dim(&format!("{} vars", env.keys.len()))
            ));
        }
    }

    if verbose {
        lines.extend([
            String::new(),
            bold(&format!("proto specs ({})", snapshot.specs.len())),
        ]);
        lines.extend(snapshot.specs.iter().map(|s| dim(&format!("  {s}"))));
        lines.extend([
            String::new(),
            bold(&format!("include dirs ({})", snapshot.include_dirs.len())),
        ]);
        lines.extend(snapshot.include_dirs.iter().map(|d| dim(&format!("  {d}"))));
    }

    lines.join("\n")
}
