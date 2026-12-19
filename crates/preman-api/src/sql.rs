//! What a front end asks about SQL requests outside a run (record 131): the connections a picker
//! lists, and the end of a transaction a run from the editor left open.

use preman_errors::PremanError;
use preman_sql::{Dialect, mask_password};
use preman_workspace::connections::load_connections;
use serde::Serialize;

/// A connection of `.postman/connections.yaml`, its password masked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SqlConnectionInfo {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Absent while the url's scheme comes from a variable: only a run resolves it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dialect: Option<&'static str>,
    pub url: String,
}

/// Every connection the workspace at `root` names, in the file's order.
pub fn list_connections(root: &str) -> Result<Vec<SqlConnectionInfo>, PremanError> {
    let connections = load_connections(root)?;
    Ok(connections
        .list
        .iter()
        .map(|connection| SqlConnectionInfo {
            name: connection.name.clone(),
            label: connection.label.clone(),
            dialect: Dialect::of_url(&connection.url).ok().map(Dialect::name),
            url: mask_password(&connection.url),
        })
        .collect())
}

/// Commits or rolls back the transaction `hold_id` holds; the answer is how it ended.
pub fn finish_transaction(hold_id: u64, commit: bool) -> Result<&'static str, PremanError> {
    Ok(preman_sql::finish_hold(hold_id, commit)?.name())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_connections_file_when_listed_then_passwords_are_masked_and_dialects_read() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().to_str().expect("utf-8 path");
        std::fs::create_dir_all(dir.path().join(".postman")).expect("dot postman");
        std::fs::write(
            dir.path().join(".postman/connections.yaml"),
            "orders:\n  url: mysql://app:secret@db:3306/orders\n  label: Orders on QC\nlocal:\n  url: \"{{scheme}}://x\"\n",
        )
        .expect("connections");
        let listed = list_connections(root).expect("listed");
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].dialect, Some("mysql"));
        assert_eq!(listed[0].url, "mysql://app:•••••@db:3306/orders");
        assert_eq!(listed[0].label.as_deref(), Some("Orders on QC"));
        assert_eq!(listed[1].dialect, None);
    }
}
