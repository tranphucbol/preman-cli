//! `render/protos.ts`: the declared protos, grouped by the shared link each one is reached through.

use std::cmp::Ordering;

use indexmap::IndexMap;
use preman_api::spec_check::{CheckFailure, SpecsCheck};
use preman_api::specs::{DeclaredSpec, LinkView, SpecsView};
use preman_protobuf::jsval::is_js_space;
use serde_json::Value;

use super::{js_ordered, to_json, value_json};
use crate::color::{cyan, dim, green, red, yellow};
use crate::text::plural;

const OWN_CHECKOUT_NOTE: &str = "read from this workspace's own checkout";
const OWN_CHECKOUT_LABEL: &str = "(own checkout)";
const OWN_CHECKOUT_HINT: &str =
    "the path above is this workspace's own checkout — check it is the one you meant";
const OWN_CHECKOUT_VIA: &str = "own-checkout";
const MISSING_TARGET: &str = "<path-to-checkout>";

/// `String.prototype.localeCompare` under ICU's root collation, for link names: punctuation, then
/// digits, then letters, case-insensitively, a lower-case letter first on a tie.
fn locale_cmp(a: &str, b: &str) -> Ordering {
    fn key(c: char) -> (u8, Vec<char>) {
        let class = if c.is_alphabetic() {
            2
        } else if c.is_numeric() {
            1
        } else {
            0
        };
        (class, c.to_lowercase().collect())
    }
    let primary = a.chars().map(key).cmp(b.chars().map(key));
    primary.then_with(|| {
        a.chars()
            .map(|c| c.is_uppercase())
            .cmp(b.chars().map(|c| c.is_uppercase()))
    })
}

fn from_own_checkout(spec: &DeclaredSpec) -> bool {
    spec.via.name() == OWN_CHECKOUT_VIA
}

fn render_link(link: Option<&LinkView>) -> String {
    match link {
        None => red("(missing)"),
        Some(LinkView { target: None, .. }) => red("(not a symlink)"),
        Some(LinkView {
            target: Some(target),
            resolves: true,
            ..
        }) => dim(&format!("-> {target}")),
        Some(LinkView {
            target: Some(target),
            ..
        }) => red(&format!("-> {target} (dangling)")),
    }
}

pub fn render_specs(view: &SpecsView, json: bool) -> String {
    if json {
        return to_json(view);
    }
    let mut lines = vec![dim(&view.resources_path), String::new()];
    if view.specs.is_empty() {
        lines.push(yellow("(no protos declared)"));
        return lines.join("\n");
    }

    let mut grouped: IndexMap<&str, Vec<&DeclaredSpec>> = IndexMap::new();
    let mut unlinked = Vec::new();
    for spec in &view.specs {
        match &spec.link {
            None => unlinked.push(spec.declared.as_str()),
            Some(link) => grouped.entry(link.as_str()).or_default().push(spec),
        }
    }
    let mut groups: Vec<(&str, Vec<&DeclaredSpec>)> = grouped.into_iter().collect();
    groups.sort_by(|(a, _), (b, _)| locale_cmp(a, b));

    for (name, specs) in groups {
        let link = view.links.iter().find(|l| l.name == name);
        let whole_group = link.is_none() && specs.iter().all(|s| from_own_checkout(s));
        let status = if whole_group {
            yellow(&format!("({OWN_CHECKOUT_NOTE})"))
        } else {
            render_link(link)
        };
        lines.push(format!("{} {status}", cyan(name)));
        for spec in specs {
            let label = if !whole_group && from_own_checkout(spec) {
                format!(" {}", yellow(OWN_CHECKOUT_LABEL))
            } else {
                String::new()
            };
            lines.push(format!("  {}{label}", dim(&spec.declared)));
        }
        lines.push(String::new());
    }

    if !unlinked.is_empty() {
        lines.push(yellow("not on a shared link"));
        lines.extend(unlinked.iter().map(|one| format!("  {}", dim(one))));
        lines.push(String::new());
    }

    let missing = &view.unresolved_links;
    if !missing.is_empty() {
        lines.push(red(&format!("{} link(s) to fix:", missing.len())));
        let target = view.own_checkout.as_deref().unwrap_or(MISSING_TARGET);
        lines.extend(
            missing
                .iter()
                .map(|name| format!("  preman protos link {name} {target}")),
        );
        if view.own_checkout.is_some() {
            lines.push(dim(&format!("  {OWN_CHECKOUT_HINT}")));
        }
    }
    lines.join("\n").trim_end_matches(is_js_space).to_string()
}

pub fn render_link_write(link: &LinkView, view: Option<&SpecsView>, json: bool) -> String {
    let counted = view.map(|view| {
        let specs: Vec<&DeclaredSpec> = view
            .specs
            .iter()
            .filter(|s| s.link.as_deref() == Some(link.name.as_str()))
            .collect();
        (specs.iter().filter(|s| s.exists).count(), specs.len())
    });
    if json {
        let Some((resolved, declared)) = counted else {
            return to_json(link);
        };
        let mut value = js_ordered(serde_json::to_value(link).unwrap_or(Value::Null));
        if let Value::Object(map) = &mut value {
            map.insert(
                "specs".to_string(),
                serde_json::json!({ "resolved": resolved, "declared": declared }),
            );
        }
        return value_json(&value);
    }
    let written = format!(
        "linked {} {}",
        cyan(&link.name),
        dim(&format!("-> {}", link.target.as_deref().unwrap_or("")))
    );
    let Some((resolved, declared)) = counted else {
        return written;
    };
    let summary = format!("{resolved} of {declared} specs now resolve");
    let painted = if resolved == declared {
        dim(&summary)
    } else {
        yellow(&summary)
    };
    format!("{written}\n{painted}")
}

/// `file:line:column`, as an editor jumps to it; the parts it does not know are left off.
fn place(failure: &CheckFailure) -> Option<String> {
    let at = failure.location.as_ref()?;
    let mut place = at.file.clone();
    for part in [at.line, at.column].into_iter().map_while(|n| n) {
        place.push_str(&format!(":{part}"));
    }
    Some(place)
}

/// `preman protos --check`: each declared proto with the methods it compiles to, or where it
/// breaks.
pub fn render_check(check: &SpecsCheck, json: bool) -> String {
    if json {
        return to_json(check);
    }
    let mut lines = vec![dim(&check.resources_path), String::new()];
    if check.specs.is_empty() {
        lines.push(yellow("(no protos declared)"));
        return lines.join("\n");
    }
    for spec in &check.specs {
        match &spec.failure {
            None => {
                lines.push(format!(
                    "{} {}",
                    green(&format!("✓ {}", spec.declared)),
                    dim(&plural(spec.methods.len(), "method"))
                ));
                lines.extend(spec.methods.iter().map(|m| format!("    {m}")));
            }
            Some(failure) => {
                lines.push(red(&format!("✗ {}", spec.declared)));
                lines.extend(place(failure).map(|at| format!("    {}", cyan(&at))));
                lines.push(format!("    {}", failure.message));
                lines.extend(failure.details.iter().map(|d| format!("    {}", dim(d))));
            }
        }
    }
    lines.push(String::new());
    let total = plural(check.specs.len(), "proto");
    lines.push(if check.failed == 0 {
        green(&format!("{total} compiled"))
    } else {
        red(&format!("{} of {total} failed to compile", check.failed))
    });
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_link_names_when_locale_compared_then_case_and_punctuation_follow_icu() {
        let mut names = vec!["refund-core", "Payments", "acme", "a-b", "ab", "10x"];
        names.sort_by(|a, b| locale_cmp(a, b));
        assert_eq!(
            names,
            ["10x", "a-b", "ab", "acme", "Payments", "refund-core"]
        );
    }
}
