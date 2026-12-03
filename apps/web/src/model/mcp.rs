//! The MCP tab's snippets (record 092): what each agent's config needs to reach the app, built from
//! the status the shell reports. Shown with the token masked, copied with it whole.

use protocol::mcp::{MCP_BRIDGE_FLAG, MCP_PATH, McpState, McpStatus};
use serde_json::{Value, json};

/// The name agents list the server under; one name in every snippet so switching keeps history.
pub const SERVER_NAME: &str = "preman";
const MASK: &str = "••••••••";
/// What a shell word may hold and still go unquoted.
const SHELL_SAFE: &str = "/._-:@%+=,";

/// The agents the tab writes a config for, in the order their tabs show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Client {
    ClaudeCode,
    OpenCode,
    Cursor,
    Codex,
}

impl Client {
    pub const ALL: [Self; 4] = [Self::ClaudeCode, Self::OpenCode, Self::Cursor, Self::Codex];

    pub fn label(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::OpenCode => "OpenCode",
            Self::Cursor => "Cursor",
            Self::Codex => "Codex",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code",
            Self::OpenCode => "opencode",
            Self::Cursor => "cursor",
            Self::Codex => "codex",
        }
    }

    /// Where the snippet goes, said under it.
    pub fn hint(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Run it in a terminal. Add --scope user to reach preman from every project.",
            Self::OpenCode => "Merge it into opencode.json, or ~/.config/opencode/opencode.json for every project.",
            Self::Cursor => "Merge it into ~/.cursor/mcp.json, or .cursor/mcp.json in one project.",
            Self::Codex => "Merge it into ~/.codex/config.toml.",
        }
    }
}

/// How the agent reaches the app: straight to the server with the token, or through the app's own
/// binary started as a bridge, which reads the token itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
    Http,
    Stdio,
}

impl Transport {
    pub const ALL: [Self; 2] = [Self::Http, Self::Stdio];

    pub fn label(self) -> &'static str {
        match self {
            Self::Http => "HTTP",
            Self::Stdio => "stdio",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Stdio => "stdio",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Http => "The config carries the token; regenerating it means pasting again.",
            Self::Stdio => "The agent starts this app as a bridge that reads the token; nothing secret is pasted.",
        }
    }

    /// Whether the snippet holds the token, so copying it reveals something.
    pub fn carries_token(self) -> bool {
        self == Self::Http
    }
}

/// The address an agent should use: where the server listens now, or where it will once on.
pub fn url(status: &McpStatus) -> String {
    match &status.state {
        McpState::Listening { url } => url.clone(),
        McpState::Off | McpState::Failed { .. } => format!("http://127.0.0.1:{}{MCP_PATH}", status.settings.port),
    }
}

/// `client`'s config for `transport`. `reveal` is false for what is painted.
pub fn snippet(client: Client, transport: Transport, status: &McpStatus, reveal: bool) -> String {
    let token = if reveal { status.token.as_str() } else { MASK };
    let bearer = format!("Bearer {token}");
    let url = url(status);
    let program = status.bridge_program.as_str();
    match (client, transport) {
        (Client::ClaudeCode, Transport::Http) => format!(
            "claude mcp add --transport http {SERVER_NAME} {} --header \"Authorization: {bearer}\"",
            shell_word(&url)
        ),
        (Client::ClaudeCode, Transport::Stdio) => {
            format!(
                "claude mcp add {SERVER_NAME} -- {} {MCP_BRIDGE_FLAG}",
                shell_word(program)
            )
        }
        (Client::OpenCode, Transport::Http) => pretty(&json!({
            "mcp": { SERVER_NAME: { "type": "remote", "url": url, "headers": { "Authorization": bearer } } }
        })),
        (Client::OpenCode, Transport::Stdio) => pretty(&json!({
            "mcp": { SERVER_NAME: { "type": "local", "command": [program, MCP_BRIDGE_FLAG] } }
        })),
        (Client::Cursor, Transport::Http) => pretty(&json!({
            "mcpServers": { SERVER_NAME: { "url": url, "headers": { "Authorization": bearer } } }
        })),
        (Client::Cursor, Transport::Stdio) => pretty(&json!({
            "mcpServers": { SERVER_NAME: { "command": program, "args": [MCP_BRIDGE_FLAG] } }
        })),
        (Client::Codex, Transport::Http) => format!(
            "[mcp_servers.{SERVER_NAME}]\nurl = {}\nhttp_headers = {{ \"Authorization\" = {} }}",
            toml_string(&url),
            toml_string(&bearer)
        ),
        (Client::Codex, Transport::Stdio) => format!(
            "[mcp_servers.{SERVER_NAME}]\ncommand = {}\nargs = [{}]",
            toml_string(program),
            toml_string(MCP_BRIDGE_FLAG)
        ),
    }
}

fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_default()
}

/// A JSON string is a TOML basic string: the same quotes and the same escapes.
fn toml_string(text: &str) -> String {
    Value::from(text).to_string()
}

/// Double quotes rather than single, because cmd and PowerShell read them too; a path holds no `"`.
fn shell_word(word: &str) -> String {
    let safe = !word.is_empty()
        && word
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || SHELL_SAFE.contains(character));
    if safe { word.to_owned() } else { format!("\"{word}\"") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::mcp::McpSettings;

    const TOKEN: &str = "secret-token";
    const PROGRAM: &str = "/Applications/preman.app/Contents/MacOS/preman";

    fn status(state: McpState) -> McpStatus {
        McpStatus {
            settings: McpSettings::default(),
            state,
            token: TOKEN.to_owned(),
            bridge_program: PROGRAM.to_owned(),
            activity: Vec::new(),
        }
    }

    #[test]
    fn given_any_painted_snippet_when_built_then_the_token_is_masked() {
        let off = status(McpState::Off);
        for client in Client::ALL {
            for transport in Transport::ALL {
                assert!(
                    !snippet(client, transport, &off, false).contains(TOKEN),
                    "{client:?} {transport:?}"
                );
            }
        }
    }

    #[test]
    fn given_a_copied_http_snippet_when_built_then_every_client_carries_the_token_and_the_bound_url() {
        let listening = status(McpState::Listening {
            url: "http://127.0.0.1:5000/mcp".to_owned(),
        });
        for client in Client::ALL {
            let copied = snippet(client, Transport::Http, &listening, true);
            assert!(copied.contains("Bearer secret-token"), "{client:?}");
            assert!(copied.contains("http://127.0.0.1:5000/mcp"), "{client:?}");
        }
    }

    #[test]
    fn given_a_stdio_snippet_when_built_then_every_client_starts_the_app_as_the_bridge() {
        let off = status(McpState::Off);
        for client in Client::ALL {
            let shown = snippet(client, Transport::Stdio, &off, true);
            assert!(shown.contains(PROGRAM), "{client:?}");
            assert!(shown.contains(MCP_BRIDGE_FLAG), "{client:?}");
            assert!(!shown.contains(TOKEN), "{client:?}");
        }
    }

    #[test]
    fn given_the_json_clients_when_built_then_each_uses_its_own_shape() {
        let off = status(McpState::Off);
        let opencode: Value = serde_json::from_str(&snippet(Client::OpenCode, Transport::Stdio, &off, true)).unwrap();
        assert_eq!(opencode["mcp"][SERVER_NAME]["type"], "local");
        assert_eq!(opencode["mcp"][SERVER_NAME]["command"][1], MCP_BRIDGE_FLAG);
        let cursor: Value = serde_json::from_str(&snippet(Client::Cursor, Transport::Http, &off, true)).unwrap();
        assert_eq!(cursor["mcpServers"][SERVER_NAME]["url"], "http://127.0.0.1:47825/mcp");
    }

    #[test]
    fn given_codex_when_built_then_the_snippet_is_a_toml_table() {
        let shown = snippet(Client::Codex, Transport::Http, &status(McpState::Off), true);
        assert_eq!(
            shown,
            "[mcp_servers.preman]\nurl = \"http://127.0.0.1:47825/mcp\"\nhttp_headers = { \"Authorization\" = \"Bearer secret-token\" }"
        );
    }

    #[test]
    fn given_a_program_path_with_spaces_when_claude_code_adds_it_then_the_path_is_quoted() {
        let mut windows = status(McpState::Off);
        windows.bridge_program = r"C:\Program Files\preman\preman.exe".to_owned();
        let shown = snippet(Client::ClaudeCode, Transport::Stdio, &windows, true);
        assert_eq!(
            shown,
            r#"claude mcp add preman -- "C:\Program Files\preman\preman.exe" --mcp"#
        );
    }
}
