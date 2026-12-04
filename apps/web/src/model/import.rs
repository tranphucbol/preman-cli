//! The import dialog's arithmetic: which paste to keep, where an import may land, and what the
//! write sends. Port of `model/import.ts`; the chip's label and target are `ImportPlan`'s own.

use protocol::{CatalogNode, CatalogNodeKind, ImportPlan, MutateOp};

pub const PANE_TITLE: &str = "Import from cURL or grpcurl";
pub const PASTE_LABEL: &str = "Paste from clipboard";
pub const IMPORT_LABEL: &str = "Import";
pub const NAME_LABEL: &str = "Name";
pub const DESTINATION_LABEL: &str = "In";
pub const DROPPED_TITLE: &str = "Not imported";
pub const WARNINGS_TITLE: &str = "Warnings";
pub const CLOSE_LABEL: &str = "Close import";
pub const PLANNING_HINT: &str = "Reading the command…";
pub const PASTE_PLACEHOLDER: &str = "curl 'https://api.example.com/orders' -H 'accept: application/json'";
pub const NO_GROUPS_HINT: &str = "Make a collection first. An imported request needs one to live in.";

const COMMANDS: [&str; 4] = ["curl", "curl.exe", "grpcurl", "grpcurl.exe"];
const DEPTH_INDENT: &str = "\u{a0}\u{a0}";

/// What the dialog shows under the box.
#[derive(Debug, Clone, PartialEq)]
pub enum Preview {
    Empty,
    Planning,
    Planned(Box<ImportPlan>),
    Rejected { message: String, details: Vec<String> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportTarget {
    pub id: String,
    pub label: String,
}

/// `pastedCommand`: the clipboard, kept only when its first word is one of the two commands.
pub fn pasted_command(clipboard: &str) -> String {
    let trimmed = clipboard.trim();
    match trimmed.split_whitespace().next() {
        Some(first) if COMMANDS.contains(&first) => trimmed.to_owned(),
        _ => String::new(),
    }
}

/// `importTargets`: every group, in tree order, indented by depth.
pub fn import_targets(nodes: &[CatalogNode]) -> Vec<ImportTarget> {
    nodes
        .iter()
        .filter(|node| node.kind != CatalogNodeKind::Request)
        .map(|node| ImportTarget {
            id: node.id.clone(),
            label: format!("{}{}", DEPTH_INDENT.repeat(node.depth as usize), node.name),
        })
        .collect()
}

/// `defaultTarget`: the group it was asked from, else the selected group, else the first.
pub fn default_target(targets: &[ImportTarget], parent_id: Option<&str>, selected_id: Option<&str>) -> String {
    let held = |id: Option<&str>| {
        id.filter(|id| targets.iter().any(|target| target.id == *id))
            .map(str::to_owned)
    };
    held(parent_id)
        .or_else(|| held(selected_id))
        .or_else(|| targets.first().map(|target| target.id.clone()))
        .unwrap_or_default()
}

/// `importOp`: the name goes only when it was changed to something other than the plan's.
pub fn import_op(plan: &ImportPlan, target: &str, name: &str) -> MutateOp {
    let name = name.trim();
    MutateOp::ImportRequest {
        parent_id: target.to_owned(),
        plan: Box::new(plan.clone()),
        name: (!name.is_empty() && name != plan.name).then(|| name.to_owned()),
    }
}

pub fn can_import(preview: &Preview, target: &str, importing: bool) -> bool {
    matches!(preview, Preview::Planned(_)) && !target.is_empty() && !importing
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::{collection, folder, request};

    fn plan() -> ImportPlan {
        let text = r#"{"format":"curl","kind":"http-request","name":"orders","request":{"method":"GET","url":"https://x/orders"},"contents":"name: orders\n","dropped":[],"warnings":[]}"#;
        serde_json::from_str(text).unwrap_or_else(|error| panic!("plan: {error}"))
    }

    #[test]
    fn given_a_clipboard_when_read_then_only_a_command_is_kept() {
        assert_eq!(pasted_command("  curl https://x\n"), "curl https://x");
        assert_eq!(
            pasted_command("grpcurl.exe -d {} host Svc/M"),
            "grpcurl.exe -d {} host Svc/M"
        );
        assert_eq!(pasted_command("hello curl"), "");
        assert_eq!(pasted_command("   "), "");
    }

    #[test]
    fn given_a_tree_when_targets_are_listed_then_groups_come_indented_in_order() {
        let nodes = vec![
            collection("alpha", 1000.0),
            request("alpha/one", "alpha", 1000.0, 1),
            folder("alpha/inner", "alpha", 2000.0, 1),
        ];
        let targets = import_targets(&nodes);
        assert_eq!(
            targets.iter().map(|target| target.label.as_str()).collect::<Vec<_>>(),
            vec!["alpha", "\u{a0}\u{a0}alpha/inner"]
        );
        assert_eq!(default_target(&targets, Some("alpha/inner"), None), "alpha/inner");
        assert_eq!(default_target(&targets, None, Some("alpha/one")), "alpha");
        assert_eq!(default_target(&targets, None, Some("alpha/inner")), "alpha/inner");
        assert_eq!(default_target(&[], None, None), "");
    }

    #[test]
    fn given_a_name_when_the_op_is_built_then_only_a_changed_name_is_sent() {
        let plan = plan();
        let name_of = |op: MutateOp| match op {
            MutateOp::ImportRequest { name, .. } => name,
            _ => None,
        };
        assert_eq!(name_of(import_op(&plan, "alpha", "orders")), None);
        assert_eq!(name_of(import_op(&plan, "alpha", "  ")), None);
        assert_eq!(name_of(import_op(&plan, "alpha", " list ")), Some("list".to_owned()));
        assert!(can_import(&Preview::Planned(Box::new(plan.clone())), "alpha", false));
        assert!(!can_import(&Preview::Planned(Box::new(plan)), "", false));
        assert!(!can_import(&Preview::Planning, "alpha", false));
    }
}
