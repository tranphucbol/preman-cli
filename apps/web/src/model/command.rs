//! `model/command.ts`: the command aside's titles, and the order and wording of its notes.

use protocol::{CommandFormat, CommandPlan, RequestDraft, Revealed};

use crate::model::tabs::Tab;

const AUTH_SCOPE: &str = "auth";
const REQUEST_ORIGIN: &str = "request";

pub const NOT_EXPRESSED_TITLE: &str = "Not in this command";
pub const REVEALED_TITLE: &str = "In cleartext";
pub const WARNINGS_TITLE: &str = "Warnings";
pub const COPY_LABEL: &str = "Copy";
pub const CLOSE_LABEL: &str = "Close";
pub const PLANNING_TITLE: &str = "Command";
pub const HIDE_LABEL: &str = "Hide the command";

/// What the aside shows: nothing yet, a command, or why there is none.
#[derive(Clone, Debug, PartialEq)]
pub enum Preview {
    Planning,
    Planned(CommandPlan),
    Rejected { message: String, details: Vec<String> },
}

pub fn command_title(format: CommandFormat) -> &'static str {
    match format {
        CommandFormat::Curl => "Copy as cURL",
        CommandFormat::Grpcurl => "Copy as grpcurl",
    }
}

pub fn dialect_title(format: CommandFormat) -> &'static str {
    match format {
        CommandFormat::Curl => "cURL",
        CommandFormat::Grpcurl => "grpcurl",
    }
}

/// `formatForKind`, read from the request's document as `is_grpc` already reads it.
pub fn format_for(grpc: bool) -> CommandFormat {
    if grpc {
        CommandFormat::Grpcurl
    } else {
        CommandFormat::Curl
    }
}

/// Where a secret in cleartext came from: its scope, or for auth the request it was set on.
pub fn revealed_label(entry: &Revealed) -> String {
    if entry.scope != AUTH_SCOPE {
        return entry.scope.clone();
    }
    match entry.origin.as_deref() {
        None | Some(REQUEST_ORIGIN) => "this request".to_owned(),
        Some(origin) => format!("inherited from {origin}"),
    }
}

/// Auth first: a credential on the command line is the one a reader most needs to see.
pub fn revealed_order(revealed: &[Revealed]) -> Vec<&Revealed> {
    revealed
        .iter()
        .filter(|entry| entry.scope == AUTH_SCOPE)
        .chain(revealed.iter().filter(|entry| entry.scope != AUTH_SCOPE))
        .collect()
}

pub fn has_notes(plan: &CommandPlan) -> bool {
    !plan.unexpressed.is_empty() || !plan.revealed.is_empty() || !plan.warnings.is_empty()
}

/// The draft the tab shows, picked the way a save picks it: the raw YAML as typed, unless field
/// edits were laid over it since; otherwise the document with the field edits laid over it.
/// `None` while it loads.
pub fn draft_of(tab: &Tab) -> Option<RequestDraft> {
    match &tab.text {
        Some(text) if tab.edits.is_empty() || tab.text_data.is_none() => {
            Some(RequestDraft::Text { text: text.clone() })
        }
        _ => tab.data().map(|data| RequestDraft::Data { data }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn revealed(name: &str, scope: &str, origin: Option<&str>) -> Revealed {
        Revealed {
            name: name.to_owned(),
            scope: scope.to_owned(),
            origin: origin.map(str::to_owned),
        }
    }

    #[test]
    fn given_a_kind_when_choosing_the_dialect_then_only_grpc_is_grpcurl() {
        assert_eq!(format_for(true), CommandFormat::Grpcurl);
        assert_eq!(format_for(false), CommandFormat::Curl);
        assert_eq!(command_title(CommandFormat::Grpcurl), "Copy as grpcurl");
        assert_eq!(dialect_title(CommandFormat::Curl), "cURL");
    }

    #[test]
    fn given_revealed_values_when_labelled_then_auth_names_where_it_was_set() {
        assert_eq!(revealed_label(&revealed("token", "environment", None)), "environment");
        assert_eq!(revealed_label(&revealed("token", "auth", None)), "this request");
        assert_eq!(
            revealed_label(&revealed("token", "auth", Some("request"))),
            "this request"
        );
        assert_eq!(
            revealed_label(&revealed("token", "auth", Some("payment"))),
            "inherited from payment"
        );
    }

    #[test]
    fn given_mixed_scopes_when_ordered_then_auth_comes_first_and_the_rest_keep_their_order() {
        let entries = [
            revealed("a", "environment", None),
            revealed("b", "auth", None),
            revealed("c", "collection", None),
        ];
        let names: Vec<_> = revealed_order(&entries)
            .into_iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert_eq!(names, ["b", "a", "c"]);
    }

    #[test]
    fn given_field_edits_over_a_parsed_yaml_draft_when_drafted_then_both_are_sent() {
        let mut tabs = crate::model::tabs::Tabs::default();
        tabs.open(&crate::model::tests::request("a", "p", 1000.0, 1));
        tabs.loaded(protocol::NodeDocument {
            node_id: "a".to_owned(),
            file: "/ws/a".to_owned(),
            kind: protocol::DocumentKind::Request,
            text: "url: file\n".to_owned(),
            data: serde_json::json!({"url": "file"}),
        });
        tabs.set_text("a", "url: draft\n".into());
        let text_only = draft_of(tabs.get("a").unwrap());
        assert_eq!(
            text_only,
            Some(RequestDraft::Text {
                text: "url: draft\n".into()
            })
        );
        tabs.parsed_text("a", "url: draft\n", serde_json::json!({"url": "draft"}));
        tabs.set_field(
            "a",
            protocol::FieldEdit {
                path: vec!["method".into()],
                value: Some("POST".into()),
            },
        );
        let both = draft_of(tabs.get("a").unwrap());
        let data = serde_json::json!({"url": "draft", "method": "POST"});
        assert_eq!(both, Some(RequestDraft::Data { data }));
    }
}
