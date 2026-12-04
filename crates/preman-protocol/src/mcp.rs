//! The MCP tab's view of the server the app serves agents (record 092): what the user chose, and
//! what the shell made of it. Not mirrored from the TypeScript app, which had no such server.

use serde::{Deserialize, Serialize};

/// Where the server listens when the user has not chosen: high enough to need no privilege, and
/// outside the ranges dev servers usually pick.
pub const MCP_DEFAULT_PORT: u16 = 47_825;
/// The path the server answers on; anything else is a 404.
pub const MCP_PATH: &str = "/mcp";
/// The desktop binary's flag that turns it into the stdio bridge an agent starts.
pub const MCP_BRIDGE_FLAG: &str = "--mcp";

/// What the user chose. Reading is what turning the server on means; running and editing are
/// asked for separately, because they are what can change something.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct McpSettings {
    pub enabled: bool,
    pub port: u16,
    pub allow_run: bool,
    pub allow_edit: bool,
    /// Where a request an agent opens goes (record 099).
    pub open_tabs: McpOpenTabs,
    /// An agent may raise the window when it shows a request; off, because the user may be
    /// typing somewhere else.
    pub allow_focus: bool,
    /// An agent may write the collection's files when it asks to. Off, everything it creates or
    /// edits stays a draft in the app until the user saves it (record 100).
    pub write_collection: bool,
}

impl Default for McpSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            port: MCP_DEFAULT_PORT,
            allow_run: true,
            allow_edit: false,
            open_tabs: McpOpenTabs::default(),
            allow_focus: false,
            write_collection: true,
        }
    }
}

/// What happens to the user's place when an agent opens a request.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum McpOpenTabs {
    /// The tab is added beside the others and the user stays where they are.
    #[default]
    Background,
    /// The tab is added and shown.
    Switch,
    /// The call's `focus` decides.
    Agent,
}

impl McpOpenTabs {
    /// Whether a request opened with the call's `focus` takes the user's place.
    pub fn shows(self, focus: Option<bool>) -> bool {
        match self {
            Self::Background => false,
            Self::Switch => true,
            Self::Agent => focus.unwrap_or(false),
        }
    }
}

/// One tool call as the window shows it: who, what, on which request, and how it went. Never the
/// arguments or the answer (record 035).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpCall {
    /// Unique while the app runs; a list key.
    pub id: u64,
    pub client: Option<String>,
    pub tool: String,
    /// The workspace's root, when the call named or defaulted to one.
    pub root: Option<String>,
    /// What the call named: a request, a tab, a run.
    pub target: Option<String>,
    /// Milliseconds since the epoch.
    pub at: u64,
    /// `None` while the call runs.
    pub outcome: Option<McpOutcome>,
    pub duration_ms: Option<u64>,
}

impl McpCall {
    pub fn running(&self) -> bool {
        self.outcome.is_none()
    }
}

/// The server and its agents now: pushed whole on [`MCP_LIVE_EVENT`] after every change, so the
/// window never asks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpLive {
    pub state: McpState,
    /// Calls in flight first, then the finished ones, newest first.
    pub calls: Vec<McpCall>,
}

impl Default for McpLive {
    fn default() -> Self {
        Self {
            state: McpState::Off,
            calls: Vec::new(),
        }
    }
}

/// The shell event [`McpLive`] arrives on.
pub const MCP_LIVE_EVENT: &str = "mcp-live";
/// The shell event a window tool's request arrives on; the page answers with `mcp_ui_answer`.
pub const MCP_UI_EVENT: &str = "mcp-ui";

/// One text replacement an agent makes in a tab's draft: `old_text` must occur exactly once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpTextEdit {
    pub old_text: String,
    pub new_text: String,
}

/// What a window tool asks the page to do. Each names the request by its node id, which is also
/// its tab's name (a request has one tab at most).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum McpUiRequest {
    /// Open the request's tab, shown or in the background, and mark it as the agent's.
    #[serde(rename_all = "camelCase")]
    Open {
        node_id: String,
        client: String,
        show: bool,
    },
    /// Unfold the tree down to a node, select it and scroll it into view.
    #[serde(rename_all = "camelCase")]
    Reveal { node_id: String },
    /// The open tabs, in strip order.
    Tabs,
    /// One tab: its draft or its file, and the draft's revision.
    #[serde(rename_all = "camelCase")]
    Read { node_id: String },
    /// Replace text in a tab's draft. Never saved.
    #[serde(rename_all = "camelCase")]
    Edit {
        node_id: String,
        client: String,
        edits: Vec<McpTextEdit>,
        revision: Option<String>,
    },
    /// Save a tab's draft, as the user's Save does; answers once it is on disk.
    #[serde(rename_all = "camelCase")]
    Save { node_id: String },
    /// Choose the window's environment; `None` is no environment.
    SelectEnvironment { name: Option<String> },
    /// Close a clean tab the agent opened.
    #[serde(rename_all = "camelCase")]
    Close { node_id: String, client: String },
}

/// The page's answer to one [`McpUiRequest`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "answer")]
pub enum McpUiAnswer {
    Done { data: serde_json::Value },
    Refused { message: String, details: Vec<String> },
}

/// The envelope [`MCP_UI_EVENT`] carries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpUiCall {
    pub request_id: u64,
    pub request: McpUiRequest,
}

/// Whether the server is answering.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "state")]
pub enum McpState {
    Off,
    Listening {
        url: String,
    },
    /// The port could not be bound, most often because something else holds it.
    Failed {
        message: String,
    },
}

/// The tab's whole view: the settings, the server's state, and what an agent is configured with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpStatus {
    pub settings: McpSettings,
    pub state: McpState,
    /// The bearer token every request carries; regenerated on demand, never logged.
    pub token: String,
    /// The app's own executable, which [`MCP_BRIDGE_FLAG`] turns into the stdio bridge.
    pub bridge_program: String,
    /// The latest tool calls, newest first (record 095).
    #[serde(default)]
    pub activity: Vec<McpActivity>,
}

/// The header the stdio bridge names the agent's client in, read from its `initialize`.
pub const MCP_CLIENT_HEADER: &str = "x-preman-client";

pub use preman_history::model::{McpActivity, McpOutcome};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_a_stored_object_missing_keys_when_read_then_the_defaults_fill_them() {
        let settings: McpSettings = serde_json::from_str(r#"{"enabled":true}"#).unwrap();
        assert_eq!(
            settings,
            McpSettings {
                enabled: true,
                ..McpSettings::default()
            }
        );
    }

    #[test]
    fn given_a_listening_state_when_written_then_it_is_tagged() {
        let state = McpState::Listening {
            url: "http://127.0.0.1:1/mcp".to_owned(),
        };
        assert_eq!(
            serde_json::to_string(&state).unwrap(),
            r#"{"state":"listening","url":"http://127.0.0.1:1/mcp"}"#
        );
    }
}
