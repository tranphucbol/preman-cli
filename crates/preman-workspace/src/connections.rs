//! `.postman/connections.yaml`: the databases a workspace's SQL requests name (record 131).
//!
//! A request names a connection instead of holding its url, so the url's `{{vars}}` (a password
//! in a personal environment, say) are written once and the committed request carries no host.

use preman_errors::PremanError;
use preman_yaml::Value;
use preman_yaml::check::safe_parse;
use preman_yaml::parse::{Mode, parse};

use super::discover::{ROOT_PATH, or_empty};
use super::path;
use super::paths::DOT_POSTMAN_DIR;
use super::schemas::CONNECTIONS_FILE;
use super::text::{exists, read_utf8};

pub const CONNECTIONS_FILE_NAME: &str = "connections.yaml";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Connection {
    pub name: String,
    /// The url as written, `{{vars}}` unresolved.
    pub url: String,
    pub label: Option<String>,
}

/// The connections in file order, and the directory a relative `sqlite:` path resolves against:
/// the workspace root, where `postman/` and `.postman/` sit, so `sqlite:shop.db` is beside them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Connections {
    pub list: Vec<Connection>,
    pub base_dir: String,
}

impl Connections {
    /// The connection a request names; an unknown name lists the ones there are.
    pub fn named(&self, name: &str) -> Result<&Connection, PremanError> {
        self.list.iter().find(|c| c.name == name).ok_or_else(|| {
            let known = if self.list.is_empty() {
                format!("{DOT_POSTMAN_DIR}/{CONNECTIONS_FILE_NAME} defines no connections")
            } else {
                format!(
                    "connections: {}",
                    self.list
                        .iter()
                        .map(|c| c.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            };
            PremanError::new(format!("no connection named \"{name}\"")).with_details([
                known,
                format!("add it to {DOT_POSTMAN_DIR}/{CONNECTIONS_FILE_NAME} with a url"),
            ])
        })
    }
}

pub fn connections_path(root: &str) -> String {
    path::join(&[root, DOT_POSTMAN_DIR, CONNECTIONS_FILE_NAME])
}

/// Reads `.postman/connections.yaml`; a workspace without one has no connections.
/// `root` is the workspace root, the directory holding `.postman/`.
pub fn load_connections(root: &str) -> Result<Connections, PremanError> {
    let file = connections_path(root);
    let base_dir = root.to_owned();
    if !exists(&file) {
        return Ok(Connections {
            list: Vec::new(),
            base_dir,
        });
    }
    let raw = read_utf8(&file)
        .and_then(|text| parse(&text, Mode::Strict))
        .map_err(|message| PremanError::new(format!("failed to parse {file}: {message}")))?;
    let data = safe_parse(&CONNECTIONS_FILE, &or_empty(raw)).map_err(|issues| {
        PremanError::new(format!("unexpected shape in {file}"))
            .with_details(issues.iter().map(|i| i.line(ROOT_PATH)))
    })?;
    let list = data
        .as_map()
        .map(|map| {
            map.iter()
                .map(|(name, entry)| Connection {
                    name: name.clone(),
                    url: entry
                        .get("url")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    label: entry
                        .get("label")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Connections { list, base_dir })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace(text: Option<&str>) -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_string_lossy().into_owned();
        std::fs::create_dir_all(dir.path().join(DOT_POSTMAN_DIR)).unwrap();
        if let Some(text) = text {
            std::fs::write(
                dir.path().join(DOT_POSTMAN_DIR).join(CONNECTIONS_FILE_NAME),
                text,
            )
            .unwrap();
        }
        (dir, root)
    }

    #[test]
    fn given_connections_file_when_loaded_then_entries_keep_file_order() {
        let (_dir, ws) = workspace(Some(
            "orders:\n  url: \"mysql://app:{{pw}}@db:3306/orders\"\n  label: Orders\nlocal:\n  url: sqlite:./shop.sqlite\n",
        ));
        let connections = load_connections(&ws).unwrap();
        let names: Vec<_> = connections.list.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["orders", "local"]);
        assert_eq!(connections.list[0].url, "mysql://app:{{pw}}@db:3306/orders");
        assert_eq!(connections.list[0].label.as_deref(), Some("Orders"));
    }

    #[test]
    fn given_unknown_connection_when_run_then_details_list_names() {
        let (_dir, ws) = workspace(Some(
            "orders:\n  url: sqlite:a\nbilling:\n  url: sqlite:b\n",
        ));
        let err = load_connections(&ws).unwrap().named("ledger").unwrap_err();
        assert_eq!(err.message, "no connection named \"ledger\"");
        assert_eq!(err.details[0], "connections: orders, billing");
    }

    #[test]
    fn given_no_connections_file_when_named_then_error_says_none_are_defined() {
        let (_dir, ws) = workspace(None);
        let err = load_connections(&ws).unwrap().named("orders").unwrap_err();
        assert_eq!(
            err.details[0],
            ".postman/connections.yaml defines no connections"
        );
    }

    #[test]
    fn given_connection_without_url_when_loaded_then_shape_error() {
        let (_dir, ws) = workspace(Some("orders:\n  label: x\n"));
        let err = load_connections(&ws).unwrap_err();
        assert!(err.message.starts_with("unexpected shape in"));
    }
}
