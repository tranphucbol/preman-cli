//! `.postman/connections.yaml`: the databases a workspace's SQL requests name (record 131).
//!
//! A request names a connection instead of holding its url, so the url's `{{vars}}` (a password
//! in a personal environment, say) are written once and the committed request carries no host.

use preman_errors::PremanError;
use preman_yaml::check::safe_parse;
use preman_yaml::edit_in::{Step, delete_in, rename_key_in, set_in};
use preman_yaml::emit::{self, Ctx, stringify};
use preman_yaml::parse::{Kind, Mode, parse, parse_document};
use preman_yaml::{Map, Value};

use super::atomic::write_file_atomic;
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

const URL_KEY: &str = "url";
const LABEL_KEY: &str = "label";
const COPY_SUFFIX: &str = "_copy";
const FIRST_NUMBERED_COPY: u32 = 2;
const COPY_LIMIT: u32 = 100;
/// What a request writes around a variable; a connection named with one could never be told
/// from a variable that names it.
const TOKEN_BRACES: [&str; 2] = ["{{", "}}"];

/// Creates a connection (`previous` is `None`) or saves an existing one under `previous`, renamed
/// when `connection.name` differs. Only the values that changed are spliced, so every other byte of
/// `.postman/connections.yaml` stays as it was (record 069).
pub fn save_connection(
    root: &str,
    previous: Option<&str>,
    connection: &Connection,
) -> Result<(), PremanError> {
    let name = checked_name(&connection.name)?;
    let existing = load_connections(root)?;
    let file = connections_path(root);
    let mut text = current_text(&file)?;
    let taken = |n: &str| existing.list.iter().any(|c| c.name == n);
    let before = match previous {
        Some(previous) => {
            let found = existing.named(previous)?.clone();
            if previous != name {
                if taken(name) {
                    return Err(already_exists(name));
                }
                text = edit(&file, rename_key_in(&text, &[key(previous)], name))?;
            }
            Some(found)
        }
        None => {
            if taken(name) {
                return Err(already_exists(name));
            }
            None
        }
    };
    let label = connection.label.as_deref().filter(|l| !l.trim().is_empty());
    let Some(before) = before else {
        write_file_atomic(&file, &appended(&text, name, &connection.url, label))?;
        return Ok(());
    };
    if before.url != connection.url {
        text = set_value(&file, &text, name, URL_KEY, &connection.url)?;
    }
    if label != before.label.as_deref() {
        text = match label {
            Some(label) => set_value(&file, &text, name, LABEL_KEY, label)?,
            None => edit(&file, delete_in(&text, &[key(name), key(LABEL_KEY)]))?,
        };
    }
    write_file_atomic(&file, &text)
}

/// `text` with a new entry after its last line, every byte before it kept: the splice would carry
/// a comment on the last line down to the new entry's.
fn appended(text: &str, name: &str, url: &str, label: Option<&str>) -> String {
    let mut entry = Map::new();
    entry.insert(URL_KEY, Value::Str(url.to_owned()));
    if let Some(label) = label {
        entry.insert(LABEL_KEY, Value::Str(label.to_owned()));
    }
    let mut document = Map::new();
    document.insert(name, Value::Map(entry));
    let block = stringify(&Value::Map(document));
    if text.trim().is_empty() {
        return block;
    }
    let separator = if text.ends_with('\n') { "" } else { "\n" };
    format!("{text}{separator}{block}")
}

/// Replaces the scalar under `name.field` in its own quoting style, or adds the field when the
/// entry has none.
fn set_value(
    file: &str,
    text: &str,
    name: &str,
    field: &str,
    value: &str,
) -> Result<String, PremanError> {
    let doc = parse_document(text, Mode::Strict)
        .map_err(|message| PremanError::new(format!("failed to parse {file}: {message}")))?;
    let scalar = doc
        .root
        .as_ref()
        .and_then(|root| root.pair(name))
        .and_then(|(_, entry)| entry.pair(field))
        .map(|(_, node)| node)
        .filter(|node| matches!(node.kind, Kind::Scalar { .. }));
    let Some(node) = scalar else {
        return edit(
            file,
            set_in(
                text,
                &[key(name), key(field)],
                &Value::Str(value.to_owned()),
            ),
        );
    };
    let Kind::Scalar { style } = node.kind else {
        unreachable!("filtered to scalars")
    };
    let column = text[..node.start]
        .rfind('\n')
        .map_or(node.start, |line| node.start - line - 1);
    let written = emit::string(value, Some(style), &Ctx::block(&" ".repeat(column)));
    Ok(format!(
        "{}{}{}",
        &text[..node.start],
        written,
        &text[node.end..]
    ))
}

/// Copies `name` to the first free `<name>_copy`, `<name>_copy_2`, ... at the end of the file, and
/// returns the new name.
pub fn duplicate_connection(root: &str, name: &str) -> Result<String, PremanError> {
    let existing = load_connections(root)?;
    let source = existing.named(name)?.clone();
    let taken = |n: &str| existing.list.iter().any(|c| c.name == n);
    let mut copy = format!("{name}{COPY_SUFFIX}");
    let mut n = FIRST_NUMBERED_COPY;
    while taken(&copy) {
        if n > COPY_LIMIT {
            return Err(PremanError::new(format!(
                "cannot find a free name for a copy of connection \"{name}\""
            ))
            .with_details([format!("tried up to \"{name}{COPY_SUFFIX}_{COPY_LIMIT}\"")]));
        }
        copy = format!("{name}{COPY_SUFFIX}_{n}");
        n += 1;
    }
    save_connection(
        root,
        None,
        &Connection {
            name: copy.clone(),
            ..source
        },
    )?;
    Ok(copy)
}

/// Takes `name` out of `.postman/connections.yaml`, the rest of the file as it was.
pub fn delete_connection(root: &str, name: &str) -> Result<(), PremanError> {
    let existing = load_connections(root)?;
    existing.named(name)?;
    let file = connections_path(root);
    let text = current_text(&file)?;
    let written = if existing.list.len() == 1 {
        // The splice cannot take a map's last key; the comments above the map are what is left.
        leading_comments(&text)
    } else {
        edit(&file, delete_in(&text, &[key(name)]))?
    };
    write_file_atomic(&file, &written)
}

fn key(name: &str) -> Step {
    Step::Key(name.to_owned())
}

fn current_text(file: &str) -> Result<String, PremanError> {
    if !exists(file) {
        return Ok(String::new());
    }
    read_utf8(file).map_err(|message| PremanError::new(format!("failed to read {file}: {message}")))
}

fn edit(file: &str, result: Result<String, String>) -> Result<String, PremanError> {
    result.map_err(|message| PremanError::new(format!("failed to edit {file}: {message}")))
}

fn leading_comments(text: &str) -> String {
    let mut lines: Vec<&str> = text
        .lines()
        .take_while(|line| line.trim_start().starts_with('#') || line.trim().is_empty())
        .collect();
    while lines.last().is_some_and(|line| line.trim().is_empty()) {
        lines.pop();
    }
    lines.iter().map(|line| format!("{line}\n")).collect()
}

fn already_exists(name: &str) -> PremanError {
    PremanError::new(format!("a connection named \"{name}\" already exists"))
        .with_details(["pick another name, or edit the one there is"])
}

/// The name as a request will write it: trimmed, not empty, no `{{ }}`, on one line.
fn checked_name(name: &str) -> Result<&str, PremanError> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(PremanError::new("a connection needs a name")
            .with_details(["requests name it in their connection field"]));
    }
    if TOKEN_BRACES.iter().any(|brace| trimmed.contains(brace)) || trimmed.contains('\n') {
        return Err(
            PremanError::new(format!("\"{trimmed}\" cannot name a connection"))
                .with_details(["a name has no {{ }} and fits on one line"]),
        );
    }
    Ok(trimmed)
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

    const COMMENTED: &str = "# The databases.\norders_db:\n  # QC\n  url: \"mysql://app:{{ordersPw}}@orders-qc:3306/orders\"\n  label: Orders\n\nshop:\n  url: sqlite:shop.db   # beside postman/\n";

    fn read(dir: &tempfile::TempDir) -> String {
        std::fs::read_to_string(dir.path().join(DOT_POSTMAN_DIR).join(CONNECTIONS_FILE_NAME))
            .unwrap()
    }

    fn connection(name: &str, url: &str, label: Option<&str>) -> Connection {
        Connection {
            name: name.into(),
            url: url.into(),
            label: label.map(str::to_owned),
        }
    }

    #[test]
    fn given_no_connections_file_when_one_is_created_then_the_file_holds_it() {
        let (dir, ws) = workspace(None);
        save_connection(
            &ws,
            None,
            &connection("orders_db", "mysql://app:{{ordersPw}}@h:3306/orders", None),
        )
        .unwrap();
        assert_eq!(
            read(&dir),
            "orders_db:\n  url: mysql://app:{{ordersPw}}@h:3306/orders\n"
        );
        assert_eq!(
            load_connections(&ws).unwrap().list[0].url,
            "mysql://app:{{ordersPw}}@h:3306/orders"
        );
    }

    #[test]
    fn given_a_commented_file_when_a_connection_is_created_then_it_is_appended_and_the_rest_kept() {
        let (dir, ws) = workspace(Some(COMMENTED));
        save_connection(
            &ws,
            None,
            &connection("ledger", "postgres://h:5432/ledger", Some("Ledger")),
        )
        .unwrap();
        assert_eq!(
            read(&dir),
            format!("{COMMENTED}ledger:\n  url: postgres://h:5432/ledger\n  label: Ledger\n")
        );
    }

    #[test]
    fn given_an_edited_url_when_saved_then_only_that_value_changes() {
        let (dir, ws) = workspace(Some(COMMENTED));
        save_connection(
            &ws,
            Some("orders_db"),
            &connection(
                "orders_db",
                "mysql://app:{{ordersPw}}@orders-qc:3307/orders",
                Some("Orders"),
            ),
        )
        .unwrap();
        assert_eq!(read(&dir), COMMENTED.replace(":3306/", ":3307/"));
    }

    #[test]
    fn given_a_cleared_label_when_saved_then_the_label_line_goes_and_the_rest_stays() {
        let (dir, ws) = workspace(Some(COMMENTED));
        save_connection(
            &ws,
            Some("orders_db"),
            &connection(
                "orders_db",
                "mysql://app:{{ordersPw}}@orders-qc:3306/orders",
                None,
            ),
        )
        .unwrap();
        assert_eq!(read(&dir), COMMENTED.replace("  label: Orders\n", ""));
    }

    #[test]
    fn given_a_new_name_when_saved_then_the_key_is_renamed_in_place() {
        let (dir, ws) = workspace(Some(COMMENTED));
        save_connection(
            &ws,
            Some("orders_db"),
            &connection(
                "orders",
                "mysql://app:{{ordersPw}}@orders-qc:3306/orders",
                Some("Orders"),
            ),
        )
        .unwrap();
        assert_eq!(read(&dir), COMMENTED.replace("orders_db:", "orders:"));
    }

    #[test]
    fn given_a_taken_name_when_saved_then_error_and_file_unchanged() {
        let (dir, ws) = workspace(Some(COMMENTED));
        let err = save_connection(
            &ws,
            Some("orders_db"),
            &connection("shop", "sqlite:a", None),
        )
        .unwrap_err();
        assert_eq!(err.message, "a connection named \"shop\" already exists");
        assert_eq!(read(&dir), COMMENTED);
    }

    #[test]
    fn given_a_name_with_braces_when_saved_then_error() {
        let (_dir, ws) = workspace(None);
        let err = save_connection(&ws, None, &connection("{{db}}", "sqlite:a", None)).unwrap_err();
        assert_eq!(err.message, "\"{{db}}\" cannot name a connection");
        let err = save_connection(&ws, None, &connection("  ", "sqlite:a", None)).unwrap_err();
        assert_eq!(err.message, "a connection needs a name");
    }

    #[test]
    fn given_a_connection_when_duplicated_then_the_copy_is_appended_under_a_free_name() {
        let (dir, ws) = workspace(Some(COMMENTED));
        assert_eq!(duplicate_connection(&ws, "shop").unwrap(), "shop_copy");
        assert_eq!(duplicate_connection(&ws, "shop").unwrap(), "shop_copy_2");
        assert_eq!(
            read(&dir),
            format!(
                "{COMMENTED}shop_copy:\n  url: sqlite:shop.db\nshop_copy_2:\n  url: sqlite:shop.db\n"
            )
        );
    }

    #[test]
    fn given_a_connection_when_deleted_then_its_block_goes_and_the_rest_stays() {
        let (dir, ws) = workspace(Some(COMMENTED));
        delete_connection(&ws, "shop").unwrap();
        let names: Vec<_> = load_connections(&ws)
            .unwrap()
            .list
            .into_iter()
            .map(|c| c.name)
            .collect();
        assert_eq!(names, ["orders_db"]);
        assert!(read(&dir).starts_with("# The databases.\norders_db:\n  # QC\n"));
    }

    #[test]
    fn given_the_last_connection_when_deleted_then_the_leading_comments_remain() {
        let (dir, ws) = workspace(Some("# The databases.\nshop:\n  url: sqlite:shop.db\n"));
        delete_connection(&ws, "shop").unwrap();
        assert_eq!(read(&dir), "# The databases.\n");
        assert!(load_connections(&ws).unwrap().list.is_empty());
    }

    #[test]
    fn given_an_unknown_connection_when_deleted_then_error_lists_names() {
        let (_dir, ws) = workspace(Some(COMMENTED));
        let err = delete_connection(&ws, "ledger").unwrap_err();
        assert_eq!(err.details[0], "connections: orders_db, shop");
    }

    #[test]
    fn given_a_plain_url_when_replaced_by_a_token_then_it_is_quoted_to_stay_a_string() {
        let (dir, ws) = workspace(Some("shop:\n  url: sqlite:shop.db\n"));
        let connection = Connection {
            name: "shop".into(),
            url: "{{shopUrl}}".into(),
            label: None,
        };
        save_connection(&ws, Some("shop"), &connection).unwrap();
        assert_eq!(load_connections(&ws).unwrap().list[0].url, "{{shopUrl}}");
        assert!(read(&dir).contains("url: "), "{}", read(&dir));
    }

    #[test]
    fn given_connection_without_url_when_loaded_then_shape_error() {
        let (_dir, ws) = workspace(Some("orders:\n  label: x\n"));
        let err = load_connections(&ws).unwrap_err();
        assert!(err.message.starts_with("unexpected shape in"));
    }
}
