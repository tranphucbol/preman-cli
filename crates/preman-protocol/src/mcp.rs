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
}

impl Default for McpSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            port: MCP_DEFAULT_PORT,
            allow_run: true,
            allow_edit: false,
        }
    }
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

/// How a tool call ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum McpOutcome {
    Ok,
    /// The tool answered with an error: a name that resolved to nothing, a file that would not load.
    Refused,
    /// The request carried no token, or the wrong one; it reached no tool.
    Unauthorized,
}

impl McpOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Refused => "refused",
            Self::Unauthorized => "unauthorized",
        }
    }
}

/// One call an agent made: what, on what, and how it ended. Never its arguments or its answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpActivity {
    /// Unix milliseconds.
    pub at: u64,
    pub tool: String,
    pub outcome: McpOutcome,
    pub duration_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
    /// The request, folder or variable the call named.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}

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
