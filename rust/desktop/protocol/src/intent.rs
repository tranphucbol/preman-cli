use crate::{MutateOp, RequestKind};
use serde::{Deserialize, Serialize};

/// What the sidebar or the tab strip asked for that needs an engine: sending, writing, renaming or
/// moving files. The Electron renderer turns each into a dialog or an engine request; until the
/// Rust shell has an engine, the window sends it to the shell, which logs it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "intent", rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum Intent {
    /// Context menu "Send", and Cmd+Enter on the active tab.
    Send { node_id: String },
    /// "Run…" on a group: opens the collection runner.
    Run { node_id: String },
    /// "Copy as cURL or grpcurl".
    CopyAsCommand { node_id: String },
    /// "New HTTP request" / "New gRPC request": asks for a name, then `create-request`.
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
    /// Cmd+S on the active tab.
    Save { node_id: String },
    /// A drop in the tree, already resolved to the writes it takes.
    Apply { ops: Vec<MutateOp> },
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
}
