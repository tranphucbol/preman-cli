//! What Settings → Command line reads (record 102): whether this app carries the `preman` CLI,
//! whether it has put it on the reader's PATH, and what to do when the shell would not find it.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliView {
    /// False in a build that carries no CLI: a development build, which has `cargo run -p preman`.
    pub bundled: bool,
    /// The app's copy of the CLI is in place and something on PATH reaches it.
    pub installed: bool,
    /// The version the app carries, which is its own.
    pub version: String,
    /// What the reader types reaches: the link on macOS and Linux, the folder on Windows.
    pub command_path: String,
    /// The folder the command is in is on the PATH a new terminal starts with.
    pub on_path: bool,
    /// Another `preman` a new terminal finds before this one, when there is one.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub shadowed_by: Option<String>,
    /// The line that puts the folder on PATH, and the file it goes in, when it is not there.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub path_hint: Option<PathHint>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PathHint {
    pub file: String,
    pub line: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_a_view_without_a_hint_when_serialized_then_the_optional_fields_are_left_out() {
        let view = CliView {
            bundled: true,
            installed: true,
            version: "1.2.3".to_owned(),
            command_path: "/Users/a/.local/bin/preman".to_owned(),
            on_path: true,
            shadowed_by: None,
            path_hint: None,
        };
        assert_eq!(
            serde_json::to_string(&view).ok().as_deref(),
            Some(
                r#"{"bundled":true,"installed":true,"version":"1.2.3","commandPath":"/Users/a/.local/bin/preman","onPath":true}"#
            )
        );
    }

    #[test]
    fn given_a_hint_when_read_back_then_it_is_the_same_view() {
        let view = CliView {
            path_hint: Some(PathHint {
                file: "~/.zshrc".to_owned(),
                line: "export PATH=\"$HOME/.local/bin:$PATH\"".to_owned(),
            }),
            shadowed_by: Some("/opt/homebrew/bin/preman".to_owned()),
            ..CliView::default()
        };
        let text = serde_json::to_string(&view).unwrap_or_default();
        assert_eq!(serde_json::from_str::<CliView>(&text).ok(), Some(view));
    }
}
