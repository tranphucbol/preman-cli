use crate::engine::RequestDraft;
use crate::flow::FlowEditOp;
use crate::run::double_option;
use crate::{FieldEdit, MutateOp, RequestKind};
use serde::{Deserialize, Serialize};

/// What the sidebar or the tab strip asked for that needs an engine: sending, writing, renaming or
/// moving files. The Electron renderer turns each into a dialog or an engine request; until the
/// Rust shell has an engine, the window sends it to the shell, which logs it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "intent", rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum Intent {
    /// Context menu "Send", the editor's Send button, and Cmd+Enter on the active tab. The stub
    /// answers with a run's `engine-push` events, as `run` does in Electron.
    Send {
        node_id: String,
        /// The picker's choice: absent for the workspace's default, `null` for none.
        #[serde(default, skip_serializing_if = "Option::is_none", with = "double_option")]
        environment: Option<Option<String>>,
        /// Send this instead of the file, which stays as it is: a tab that holds an agent's
        /// draft is sent without being saved (record 100).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        draft: Option<RequestDraft>,
        /// From the request editor, which can send more messages: a client or bidi stream stays
        /// open (`RunArgs::interactive`).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        interactive: bool,
    },
    /// The editor's Cancel button, while that run is in flight.
    Cancel { run_id: String },
    /// The environment picker's choice, which Electron keeps in the session file.
    SelectEnvironment { environment: Option<String> },
    /// "Run…" on a group: opens the collection runner.
    Run { node_id: String },
    /// "Copy as cURL or grpcurl".
    CopyAsCommand { node_id: String },
    /// "New request" and a kind: asks for a name, then `create-request`.
    CreateRequest { parent_id: String, kind: RequestKind },
    /// "New folder": asks for a name, then `create-folder`.
    CreateFolder { parent_id: String },
    /// The header's "New collection".
    CreateCollection,
    /// "Import from cURL or grpcurl…".
    Import { parent_id: Option<String> },
    /// "Duplicate".
    Duplicate { node_id: String },
    /// "Rename": asks for a name, then `rename`.
    Rename { node_id: String },
    /// "Delete": asks to confirm, then `delete`.
    Delete { node_id: String },
    /// "Reveal in Finder".
    Reveal { file: String },
    /// Enter in the filter box: the workspace-wide search.
    Search { text: String },
    /// Cmd+S or the Save button on the active tab: `write-node` with its field edits, or
    /// `write-text` when the YAML tab holds the whole file.
    Save {
        node_id: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        edits: Vec<FieldEdit>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    /// A drop in the tree, already resolved to the writes it takes.
    Apply { ops: Vec<MutateOp> },
    /// The canvas's changes to one flow, applied in order as splices of its file (plan 034,
    /// decision 4); the answer is a [`crate::flow::FlowEdited`].
    FlowEdit { node_id: String, ops: Vec<FlowEditOp> },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_an_intent_when_serialized_then_it_is_tagged_and_camel_cased() {
        let intent = Intent::CreateRequest {
            parent_id: "p".to_owned(),
            kind: RequestKind::HttpRequest,
        };
        let text = serde_json::to_string(&intent).unwrap();
        assert_eq!(
            text,
            r#"{"intent":"create-request","parentId":"p","kind":"http-request"}"#
        );
        assert_eq!(serde_json::from_str::<Intent>(&text).unwrap(), intent);
        assert_eq!(
            serde_json::to_string(&Intent::CreateCollection).unwrap(),
            r#"{"intent":"create-collection"}"#
        );
    }

    #[test]
    fn given_send_and_save_when_serialized_then_absent_parts_are_left_out() {
        let send = |environment| Intent::Send {
            node_id: "n".to_owned(),
            environment,
            draft: None,
            interactive: false,
        };
        let shapes = [
            (send(None), r#"{"intent":"send","nodeId":"n"}"#),
            (send(Some(None)), r#"{"intent":"send","nodeId":"n","environment":null}"#),
            (
                send(Some(Some("QC".to_owned()))),
                r#"{"intent":"send","nodeId":"n","environment":"QC"}"#,
            ),
            (
                Intent::Save {
                    node_id: "n".to_owned(),
                    edits: Vec::new(),
                    text: None,
                },
                r#"{"intent":"save","nodeId":"n"}"#,
            ),
            (
                Intent::Save {
                    node_id: "n".to_owned(),
                    edits: vec![FieldEdit {
                        path: vec!["url".into()],
                        value: Some(serde_json::json!("u")),
                    }],
                    text: None,
                },
                r#"{"intent":"save","nodeId":"n","edits":[{"path":["url"],"value":"u"}]}"#,
            ),
        ];
        for (intent, json) in shapes {
            assert_eq!(serde_json::to_string(&intent).unwrap(), json);
            assert_eq!(serde_json::from_str::<Intent>(json).unwrap(), intent);
        }
    }
}
