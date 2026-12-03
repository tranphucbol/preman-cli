//! `render/protos.ts`: the declared protos, grouped by the shared link each one is reached through.

use std::cmp::Ordering;

use indexmap::IndexMap;
use preman_api::spec_check::{CheckFailure, SpecCheck, SpecsCheck};
use preman_api::specs::{
    DeclaredSpec, IncludeDir, LinkView, NOTHING_LINKED, SpecsView, UnlinkReport,
};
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
/// Specs declared relative to the workspace's own checkout: nothing to link (record 087).
const IN_WORKSPACE_HEADING: &str = "in this workspace";
const UNLINK_HEADING: &str = "on a link, though in this workspace; name them relative with:";
const UNLINK_KEEPS_LINK: &str = "kept, for other workspaces that declare through it";
/// The include dirs `.postman/preman.yaml` declares (record 090).
const INCLUDE_DIRS_HEADING: &str = "include dirs, from .postman/preman.yaml";
const INCLUDE_DIR_UNLINKED_HINT: &str = "correct the path in .postman/preman.yaml";
const RELINK_HINT: &str = "point the link at its checkout with `preman protos link";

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
        if view.include_dirs.is_empty() {
            return lines.join("\n");
        }
        lines.push(String::new());
    }

    let mut grouped: IndexMap<&str, Vec<&DeclaredSpec>> = IndexMap::new();
    let mut local = Vec::new();
    let mut unlinked = Vec::new();
    for spec in &view.specs {
        match &spec.link {
            None if view.in_workspace(spec) => local.push(spec.declared.as_str()),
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

    if !local.is_empty() {
        lines.push(green(IN_WORKSPACE_HEADING));
        lines.extend(local.iter().map(|one| format!("  {}", dim(one))));
        lines.push(String::new());
    }

    if !unlinked.is_empty() {
        lines.push(yellow("not on a shared link"));
        lines.extend(unlinked.iter().map(|one| format!("  {}", dim(one))));
        lines.push(String::new());
    }

    // Links made before record 087 into this workspace's own checkout: they work here, and only
    // here, so each is named with the command that takes it back.
    let mut through: Vec<&str> = view
        .specs
        .iter()
        .filter(|spec| spec.relative.is_some())
        .filter_map(|spec| spec.link.as_deref())
        .collect();
    through.sort_by(|a, b| locale_cmp(a, b));
    through.dedup();
    if !through.is_empty() {
        lines.push(yellow(UNLINK_HEADING));
        lines.extend(
            through
                .iter()
                .map(|name| format!("  preman protos unlink {name}")),
        );
        lines.push(String::new());
    }

    if !view.include_dirs.is_empty() {
        lines.push(green(INCLUDE_DIRS_HEADING));
        lines.extend(view.include_dirs.iter().map(|dir| {
            if dir.exists {
                format!("  {}", dim(&dir.declared))
            } else {
                format!(
                    "  {} {}",
                    dim(&dir.declared),
                    red(&format!("({} is not on disk)", dir.path))
                )
            }
        }));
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

/// `preman protos unlink`: each declaration and request location rewritten, from and to, then
/// the links it went through, which stay.
pub fn render_unlink(report: &UnlinkReport, json: bool) -> String {
    if json {
        return to_json(report);
    }
    if report.specs.is_empty() && report.requests.is_empty() {
        return yellow(&format!("nothing to unlink: {NOTHING_LINKED}"));
    }
    let mut lines = Vec::new();
    if !report.specs.is_empty() {
        lines.push(dim(&report.view.resources_path));
        for one in &report.specs {
            lines.push(format!("  {}", dim(&one.from)));
            lines.push(format!("    {}", green(&format!("-> {}", one.to))));
        }
    }
    for one in &report.requests {
        let name = one.request.as_deref().unwrap_or(&one.file);
        lines.push(format!("{} {}", cyan(name), dim("schema.location")));
        lines.push(format!("  {}", dim(&one.from)));
        lines.push(format!("    {}", green(&format!("-> {}", one.to))));
    }
    let mut links: Vec<&str> = report
        .specs
        .iter()
        .chain(&report.requests)
        .map(|one| one.link.as_str())
        .collect();
    links.sort_by(|a, b| locale_cmp(a, b));
    links.dedup();
    lines.push(String::new());
    lines.push(format!(
        "{} {}",
        plural(report.specs.len(), "declaration"),
        dim(&format!("and {}", plural(report.requests.len(), "request")))
    ));
    lines.extend(
        links
            .iter()
            .map(|name| dim(&format!("link {name} {UNLINK_KEEPS_LINK}"))),
    );
    lines.join("\n")
}

/// `preman protos link`: the link written, then how many of the specs declared through it
/// compile, each failure with where it breaks (record 087).
pub fn render_link_write(link: &LinkView, check: Option<&SpecsCheck>, json: bool) -> String {
    let through: Option<Vec<&SpecCheck>> = check.map(|check| {
        check
            .specs
            .iter()
            .filter(|s| s.link.as_deref() == Some(link.name.as_str()))
            .collect()
    });
    let counted = through.as_ref().map(|specs| {
        (
            specs.iter().filter(|s| s.failure.is_none()).count(),
            specs.len(),
        )
    });
    if json {
        let (Some(specs), Some((compiled, declared))) = (&through, counted) else {
            return to_json(link);
        };
        let mut value = serde_json::to_value(link).unwrap_or(Value::Null);
        if let Value::Object(map) = &mut value {
            let failed: Vec<&SpecCheck> = specs
                .iter()
                .copied()
                .filter(|s| s.failure.is_some())
                .collect();
            map.insert(
                "specs".to_string(),
                serde_json::json!({
                    "compiled": compiled,
                    "declared": declared,
                    "failed": failed,
                }),
            );
        }
        return value_json(&js_ordered(value));
    }
    let written = format!(
        "linked {} {}",
        cyan(&link.name),
        dim(&format!("-> {}", link.target.as_deref().unwrap_or("")))
    );
    let (Some(specs), Some((compiled, declared))) = (through, counted) else {
        return written;
    };
    let mut lines = vec![written];
    for spec in specs {
        if let Some(failure) = &spec.failure {
            lines.extend(failure_lines(&spec.declared, failure));
        }
    }
    let summary = format!("{compiled} of {declared} specs compile");
    lines.push(if compiled == declared {
        dim(&summary)
    } else {
        yellow(&summary)
    });
    lines.join("\n")
}

/// One spec that did not compile: its declaration, where it breaks, why.
fn failure_lines(declared: &str, failure: &CheckFailure) -> Vec<String> {
    let mut lines = vec![red(&format!("✗ {declared}"))];
    lines.extend(place(failure).map(|at| format!("    {}", cyan(&at))));
    lines.push(format!("    {}", failure.message));
    lines.extend(failure.details.iter().map(|d| format!("    {}", dim(d))));
    lines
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
        if check.include_dirs.is_empty() {
            return lines.join("\n");
        }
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
            Some(failure) => lines.extend(failure_lines(&spec.declared, failure)),
        }
    }
    let missing: Vec<&IncludeDir> = check.missing_include_dirs().collect();
    for dir in &missing {
        lines.extend(missing_include_dir_lines(dir));
    }
    lines.push(String::new());
    if !check.specs.is_empty() {
        let total = plural(check.specs.len(), "proto");
        lines.push(if check.failed == 0 {
            green(&format!("{total} compiled"))
        } else {
            red(&format!("{} of {total} failed to compile", check.failed))
        });
    }
    if !missing.is_empty() {
        lines.push(red(&format!(
            "{} of {} not on disk",
            missing.len(),
            plural(check.include_dirs.len(), "include dir")
        )));
    }
    lines.join("\n")
}

/// A declared include dir this machine does not have, with the repair: its link, or its path.
fn missing_include_dir_lines(dir: &IncludeDir) -> Vec<String> {
    let hint = match &dir.link {
        Some(link) => format!("{RELINK_HINT} {link} {MISSING_TARGET}`"),
        None => INCLUDE_DIR_UNLINKED_HINT.to_owned(),
    };
    vec![
        red(&format!("✗ include dir {}", dir.declared)),
        format!("    {} is not on disk", dir.path),
        format!("    {}", dim(&hint)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use preman_api::spec_check::CheckLocation;
    use preman_api::specs::Unlinked;

    #[test]
    fn given_link_names_when_locale_compared_then_case_and_punctuation_follow_icu() {
        let mut names = vec!["refund-core", "Payments", "acme", "a-b", "ab", "10x"];
        names.sort_by(|a, b| locale_cmp(a, b));
        assert_eq!(
            names,
            ["10x", "a-b", "ab", "acme", "Payments", "refund-core"]
        );
    }

    fn link() -> LinkView {
        LinkView {
            name: "echo".to_string(),
            target: Some("/ws/src/main/proto/echo".to_string()),
            resolves: true,
        }
    }

    fn spec_check(declared: &str, failure: Option<CheckFailure>) -> SpecCheck {
        SpecCheck {
            declared: declared.to_string(),
            path: declared.to_string(),
            link: Some("echo".to_string()),
            methods: Vec::new(),
            failure,
        }
    }

    fn check(specs: Vec<SpecCheck>) -> SpecsCheck {
        let failed = specs.iter().filter(|s| s.failure.is_some()).count();
        SpecsCheck {
            root: "/ws".to_string(),
            resources_path: "/ws/.postman/resources.yaml".to_string(),
            specs,
            failed,
            include_dirs: Vec::new(),
        }
    }

    fn import_failure() -> CheckFailure {
        CheckFailure {
            message: "import 'echo/common.proto' not found".to_string(),
            details: vec!["include dirs: /shared/echo".to_string()],
            location: Some(CheckLocation {
                file: "/shared/echo/echo.proto".to_string(),
                line: Some(7),
                column: Some(1),
                excerpt: None,
            }),
            suggestion: None,
        }
    }

    #[test]
    fn given_a_spec_that_fails_through_the_link_when_rendered_then_the_count_is_what_compiled() {
        let check = check(vec![
            spec_check(
                "/Users/Shared/postman-protos/echo/echo.proto",
                Some(import_failure()),
            ),
            spec_check("/Users/Shared/postman-protos/echo/common.proto", None),
        ]);
        let text = render_link_write(&link(), Some(&check), false);
        assert_eq!(
            text,
            [
                "linked echo -> /ws/src/main/proto/echo",
                "✗ /Users/Shared/postman-protos/echo/echo.proto",
                "    /shared/echo/echo.proto:7:1",
                "    import 'echo/common.proto' not found",
                "    include dirs: /shared/echo",
                "1 of 2 specs compile",
            ]
            .join("\n")
        );
    }

    #[test]
    fn given_a_link_checked_when_rendered_as_json_then_the_failures_ride_along() {
        let check = check(vec![spec_check(
            "/Users/Shared/postman-protos/echo/echo.proto",
            Some(import_failure()),
        )]);
        let json: Value =
            serde_json::from_str(&render_link_write(&link(), Some(&check), true)).unwrap();
        assert_eq!(json["specs"]["compiled"], 0);
        assert_eq!(json["specs"]["declared"], 1);
        assert_eq!(
            json["specs"]["failed"][0]["failure"]["message"],
            "import 'echo/common.proto' not found"
        );
    }

    #[test]
    fn given_no_workspace_when_a_link_is_rendered_then_only_the_link_is_said() {
        assert_eq!(
            render_link_write(&link(), None, false),
            "linked echo -> /ws/src/main/proto/echo"
        );
    }

    #[test]
    fn given_specs_in_and_outside_the_workspace_when_rendered_then_each_has_its_heading() {
        let spec = |declared: &str, path: &str| DeclaredSpec {
            declared: declared.to_string(),
            path: path.to_string(),
            exists: true,
            link: None,
            via: preman_workspace::resources::SpecVia::Link,
            relative: None,
        };
        let view = SpecsView {
            root: "/ws".to_string(),
            resources_path: "/ws/.postman/resources.yaml".to_string(),
            shared_root: "/Users/Shared/postman-protos".to_string(),
            specs: vec![
                spec(
                    "../src/main/proto/echo/echo.proto",
                    "/ws/src/main/proto/echo/echo.proto",
                ),
                spec("../../other/api.proto", "/other/api.proto"),
            ],
            links: Vec::new(),
            unresolved_links: Vec::new(),
            own_checkout: None,
            include_dirs: Vec::new(),
        };
        assert_eq!(
            render_specs(&view, false),
            [
                "/ws/.postman/resources.yaml",
                "",
                "in this workspace",
                "  ../src/main/proto/echo/echo.proto",
                "",
                "not on a shared link",
                "  ../../other/api.proto",
            ]
            .join("\n")
        );
    }

    fn linked_view() -> SpecsView {
        SpecsView {
            root: "/ws".to_string(),
            resources_path: "/ws/.postman/resources.yaml".to_string(),
            shared_root: "/Users/Shared/postman-protos".to_string(),
            specs: vec![DeclaredSpec {
                declared: "/Users/Shared/postman-protos/ws/echo.proto".to_string(),
                path: "/ws/echo.proto".to_string(),
                exists: true,
                link: Some("ws".to_string()),
                via: preman_workspace::resources::SpecVia::Both,
                relative: Some("../echo.proto".to_string()),
            }],
            links: vec![LinkView {
                name: "ws".to_string(),
                target: Some("/ws".to_string()),
                resolves: true,
            }],
            unresolved_links: Vec::new(),
            own_checkout: Some("/ws".to_string()),
            include_dirs: Vec::new(),
        }
    }

    #[test]
    fn given_a_link_into_the_workspace_when_rendered_then_the_unlink_command_is_named() {
        assert_eq!(
            render_specs(&linked_view(), false),
            [
                "/ws/.postman/resources.yaml",
                "",
                "ws -> /ws",
                "  /Users/Shared/postman-protos/ws/echo.proto",
                "",
                "on a link, though in this workspace; name them relative with:",
                "  preman protos unlink ws",
            ]
            .join("\n")
        );
    }

    #[test]
    fn given_an_unlink_report_when_rendered_then_each_rewrite_is_from_and_to_and_the_link_stays() {
        let one = |request: Option<&str>, file: &str, from: &str, to: &str| Unlinked {
            file: file.to_string(),
            request: request.map(str::to_string),
            link: "ws".to_string(),
            from: from.to_string(),
            to: to.to_string(),
        };
        let report = UnlinkReport {
            view: linked_view(),
            specs: vec![one(
                None,
                "/ws/.postman/resources.yaml",
                "/Users/Shared/postman-protos/ws/echo.proto",
                "../echo.proto",
            )],
            requests: vec![one(
                Some("payment/Echo"),
                "/ws/postman/collections/payment/Echo.request.yaml",
                "/Users/Shared/postman-protos/ws/echo.proto",
                "../../../echo.proto",
            )],
        };
        assert_eq!(
            render_unlink(&report, false),
            [
                "/ws/.postman/resources.yaml",
                "  /Users/Shared/postman-protos/ws/echo.proto",
                "    -> ../echo.proto",
                "payment/Echo schema.location",
                "  /Users/Shared/postman-protos/ws/echo.proto",
                "    -> ../../../echo.proto",
                "",
                "1 declaration and 1 request",
                "link ws kept, for other workspaces that declare through it",
            ]
            .join("\n")
        );
    }

    #[test]
    fn given_nothing_unlinked_when_rendered_then_it_says_why() {
        let report = UnlinkReport {
            view: linked_view(),
            specs: Vec::new(),
            requests: Vec::new(),
        };
        assert_eq!(
            render_unlink(&report, false),
            format!("nothing to unlink: {NOTHING_LINKED}")
        );
    }

    fn include_dir(declared: &str, path: &str, exists: bool, link: Option<&str>) -> IncludeDir {
        IncludeDir {
            declared: declared.to_string(),
            path: path.to_string(),
            exists,
            link: link.map(str::to_string),
        }
    }

    #[test]
    fn given_declared_include_dirs_when_rendered_then_each_is_listed_and_a_missing_one_says_where()
    {
        let mut view = linked_view();
        view.specs.clear();
        view.include_dirs = vec![
            include_dir("../vendor/protos", "/ws/vendor/protos", true, None),
            include_dir(
                "/Users/Shared/postman-protos/api/proto",
                "/Users/Shared/postman-protos/api/proto",
                false,
                Some("api"),
            ),
        ];
        view.unresolved_links = vec!["api".to_string()];
        assert_eq!(
            render_specs(&view, false),
            [
                "/ws/.postman/resources.yaml",
                "",
                "(no protos declared)",
                "",
                "include dirs, from .postman/preman.yaml",
                "  ../vendor/protos",
                "  /Users/Shared/postman-protos/api/proto (/Users/Shared/postman-protos/api/proto is not on disk)",
                "",
                "1 link(s) to fix:",
                "  preman protos link api /ws",
                "  the path above is this workspace's own checkout — check it is the one you meant",
            ]
            .join("\n")
        );
    }

    #[test]
    fn given_a_missing_include_dir_when_checked_then_it_fails_with_its_repair() {
        let mut check = check(vec![spec_check("/ws/echo.proto", None)]);
        check.include_dirs = vec![
            include_dir("../vendor/protos", "/ws/vendor/protos", false, None),
            include_dir("../proto", "/ws/proto", true, None),
        ];
        assert!(check.fails());
        assert_eq!(
            render_check(&check, false),
            [
                "/ws/.postman/resources.yaml",
                "",
                "✓ /ws/echo.proto 0 methods",
                "✗ include dir ../vendor/protos",
                "    /ws/vendor/protos is not on disk",
                "    correct the path in .postman/preman.yaml",
                "",
                "1 proto compiled",
                "1 of 2 include dirs not on disk",
            ]
            .join("\n")
        );
    }

    #[test]
    fn given_every_include_dir_on_disk_when_checked_then_only_the_protos_decide() {
        let mut check = check(vec![spec_check("/ws/echo.proto", None)]);
        check.include_dirs = vec![include_dir("../proto", "/ws/proto", true, None)];
        assert!(!check.fails());
        assert!(!render_check(&check, false).contains("include dir"));
    }
}
