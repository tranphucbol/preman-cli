//! `render/env.ts`.

use core_api_rs::environments::{EnvironmentView, EnvironmentWrite};
use serde_json::json;

use super::to_json;
use crate::color::{bold, cyan, dim, yellow};
use crate::text::js_sorted;

pub fn render_environment(env: &EnvironmentView, json: bool) -> String {
    if json {
        return to_json(&json!({ "name": env.name, "file": env.file, "values": env.values }));
    }
    let mut lines = vec![bold(&env.name), dim(&env.file), String::new()];
    if env.values.is_empty() {
        lines.push(yellow("(no variables)"));
    }
    for key in js_sorted(env.values.keys()) {
        let value = &env.values[key];
        let shown = if value.is_empty() {
            dim("(empty)")
        } else {
            value.clone()
        };
        lines.push(format!("  {} = {shown}", cyan(key)));
    }
    lines.join("\n")
}

pub fn render_environment_set(write: &EnvironmentWrite, json: bool) -> String {
    if json {
        return to_json(write);
    }
    format!(
        "set {}={} in {} {}",
        cyan(&write.key),
        write.value,
        write.name,
        dim(&format!("({})", write.file))
    )
}
