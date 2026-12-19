//! The native pickers the page asks the shell for: Electron's `preman:pick-*` and
//! `preman:save-report` channels, as one command. Not an engine call: a dialog belongs to the
//! window, and the engine never names a place on disk the reader did not pick.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "dialog", rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum DialogAsk {
    /// A `.json` or `.csv` file for the runner to iterate over.
    DataFile,
    /// `.proto` files to declare, any number.
    ProtoFiles,
    /// The one `.proto` a request reads its method from, opening in `start_in`.
    ProtoFile { start_in: Option<String> },
    /// A directory the engine sweeps for `.proto` files.
    ProtoFolder,
    /// A folder to declare as an include dir (record 090), opening in `start_in`.
    IncludeDir { start_in: Option<String> },
    /// The checkout a shared link named `name` should point at, opening in `start_in`.
    Checkout { name: String, start_in: Option<String> },
    /// Where to write a report the engine already rendered; the shell writes `text` there.
    SaveReport { suggested_name: String, text: String },
    /// A directory to open as a workspace: `main.ts`'s `openWorkspaceDialog`.
    Workspace,
    /// The file a SQLite connection opens (record 134), opening in `start_in`.
    SqliteFile { start_in: Option<String> },
}

/// What was picked, in order; empty when the reader cancelled.
pub type DialogAnswer = Vec<String>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_each_ask_when_serialized_then_the_tag_and_fields_are_kebab_and_camel() {
        let checkout = DialogAsk::Checkout {
            name: "protos".to_owned(),
            start_in: None,
        };
        let save = DialogAsk::SaveReport {
            suggested_name: "a.json".to_owned(),
            text: "{}".to_owned(),
        };
        assert_eq!(
            serde_json::to_string(&checkout).ok().as_deref(),
            Some(r#"{"dialog":"checkout","name":"protos","startIn":null}"#)
        );
        assert_eq!(
            serde_json::to_string(&save).ok().as_deref(),
            Some(r#"{"dialog":"save-report","suggestedName":"a.json","text":"{}"}"#)
        );
        assert_eq!(
            serde_json::from_str::<DialogAsk>(r#"{"dialog":"proto-files"}"#).ok(),
            Some(DialogAsk::ProtoFiles)
        );
        assert_eq!(
            serde_json::to_string(&DialogAsk::ProtoFile {
                start_in: Some("/w/protos".to_owned()),
            })
            .ok()
            .as_deref(),
            Some(r#"{"dialog":"proto-file","startIn":"/w/protos"}"#)
        );
    }
}
