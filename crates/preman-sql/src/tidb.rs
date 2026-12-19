//! TiDB told apart from MySQL by its version string, as TableCraft does.

const TIDB_MARKER: &str = "-tidb-v";
const MARIADB_MARKER: &str = "mariadb";
/// The first version whose `KILL TIDB QUERY` reaches a statement on any TiDB server (Global Kill).
const GLOBAL_KILL_SINCE: (u32, u32) = (6, 1);

/// TiDB's own version from a `VERSION()` like `8.0.11-TiDB-v8.5.1`, or `None` for MySQL.
pub fn tidb_version(server_version: &str) -> Option<(u32, u32, u32)> {
    let lower = server_version.to_ascii_lowercase();
    let start = lower.find(TIDB_MARKER)? + TIDB_MARKER.len();
    let mut parts = lower[start..]
        .split(|c: char| !c.is_ascii_digit())
        .take(3)
        .map(|part| part.parse::<u32>().ok());
    let major = parts.next().flatten()?;
    let minor = parts.next().flatten()?;
    let patch = parts.next().flatten().unwrap_or(0);
    Some((major, minor, patch))
}

/// How a running statement is stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kill {
    /// Send this from a second connection.
    Statement(String),
    /// Close the connection: TiDB before 6.1 may route a second connection to another server,
    /// where the id names nothing or someone else's statement.
    DropConnection,
}

/// How to stop statement `connection_id` on the server whose `VERSION()` is `server_version`.
pub fn kill_for(server_version: &str, connection_id: u64) -> Kill {
    match tidb_version(server_version) {
        None => Kill::Statement(format!("KILL QUERY {connection_id}")),
        Some((major, minor, _)) if (major, minor) >= GLOBAL_KILL_SINCE => {
            Kill::Statement(format!("KILL TIDB QUERY {connection_id}"))
        }
        Some(_) => Kill::DropConnection,
    }
}

/// What the response line calls the server: `TiDB v8.5.1`, or `MySQL 8.4.3`.
pub fn server_label(server_version: &str) -> String {
    match tidb_version(server_version) {
        Some((major, minor, patch)) => format!("TiDB v{major}.{minor}.{patch}"),
        None => {
            let version = server_version.split('-').next().unwrap_or(server_version);
            let name = if server_version.to_ascii_lowercase().contains(MARIADB_MARKER) {
                "MariaDB"
            } else {
                "MySQL"
            };
            format!("{name} {version}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_tidb_version_string_when_parsed_then_kill_choice_follows_6_1() {
        assert_eq!(tidb_version("8.0.11-TiDB-v8.5.1"), Some((8, 5, 1)));
        assert_eq!(tidb_version("5.7.25-TiDB-v4.0.14"), Some((4, 0, 14)));
        assert_eq!(tidb_version("8.4.3"), None);
        assert_eq!(
            kill_for("8.0.11-TiDB-v8.5.1", 7),
            Kill::Statement("KILL TIDB QUERY 7".into())
        );
        assert_eq!(
            kill_for("8.0.11-TiDB-v6.1.0", 7),
            Kill::Statement("KILL TIDB QUERY 7".into())
        );
        assert_eq!(kill_for("5.7.25-TiDB-v6.0.0", 7), Kill::DropConnection);
        assert_eq!(kill_for("8.4.3", 7), Kill::Statement("KILL QUERY 7".into()));
    }

    #[test]
    fn given_version_strings_when_labelled_then_server_is_named() {
        assert_eq!(server_label("8.0.11-TiDB-v8.5.1"), "TiDB v8.5.1");
        assert_eq!(server_label("8.4.3"), "MySQL 8.4.3");
        assert_eq!(server_label("10.11.6-MariaDB-log"), "MariaDB 10.11.6");
    }
}
