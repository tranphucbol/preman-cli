//! A SQL request as the editor reads and writes it, and its result as the grid paints it
//! (record 131). Pure: no DOM, so the grid's arithmetic is tested without a window.

use protocol::{FieldEdit, ResponseBody};
use serde_json::Value;

use crate::model::request::{edit, read_text, steps};

/// The content type the engine gives a SQL result body (`preman_sql::CONTENT_TYPE`).
pub const SQL_CONTENT_TYPE: &str = "application/vnd.preman.sql+json";
pub const CONNECTION: &str = "connection";
pub const QUERY: &str = "query";
pub const SETTINGS: &str = "settings";
pub const ROW_LIMIT: &str = "rowLimit";
pub const QUERY_TIMEOUT_MS: &str = "queryTimeoutMs";
pub const MUTATIONS_ENABLED: &str = "mutationsEnabled";
pub const SCHEMA: &str = "schema";
/// The engine's defaults (`preman_sql::DEFAULT_ROW_LIMIT`, `DEFAULT_TIMEOUT_MS`), shown as the
/// placeholders of the fields that leave them out.
pub const DEFAULT_ROW_LIMIT: &str = "1000";
pub const DEFAULT_TIMEOUT_MS: &str = "30000";
/// `transaction` in a result whose write waits for the window to commit or roll back.
pub const OPEN_TRANSACTION: &str = "open";
/// A cell longer than this is cut in the grid; the whole value is a click away in the body.
const CELL_CHARS: usize = 120;
const ELLIPSIS: char = '…';

pub fn read_connection(data: &Value) -> String {
    read_text(data, &[CONNECTION])
}

pub fn read_query(data: &Value) -> String {
    read_text(data, &[QUERY])
}

pub fn read_setting(data: &Value, key: &str) -> String {
    read_text(data, &[SETTINGS, key])
}

/// `settings.mutationsEnabled` is true only when the file says so: a missing key reads.
pub fn read_mutations(data: &Value) -> bool {
    data.get(SETTINGS)
        .and_then(|settings| settings.get(MUTATIONS_ENABLED))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

pub fn edit_connection(typed: &str) -> FieldEdit {
    edit(steps(&[CONNECTION]), Some(Value::String(typed.to_owned())))
}

pub fn edit_query(typed: &str) -> FieldEdit {
    edit(steps(&[QUERY]), Some(Value::String(typed.to_owned())))
}

/// Writes `settings.mutationsEnabled`, or takes it away when off, so a read-only request keeps
/// the file as short as Postman would.
pub fn edit_mutations(on: bool) -> FieldEdit {
    edit(steps(&[SETTINGS, MUTATIONS_ENABLED]), on.then_some(Value::Bool(true)))
}

pub fn setting_path(key: &str) -> Vec<protocol::PathStep> {
    steps(&[SETTINGS, key])
}

/// The brands the engine names a database by (`preman_sql::Brand::slug`). Each is also the first
/// word of the server label a run of it reports, read without case.
pub const BRAND_SLUGS: [&str; 5] = ["mysql", "mariadb", "tidb", "postgres", "sqlite"];

/// The brand a run's server label names: `TiDB v8.5.1` is `tidb`. The scheme cannot tell TiDB or
/// MariaDB behind a `mysql://` url; the server can.
pub fn brand_after_run(server: &str) -> Option<&'static str> {
    let first = server.split_whitespace().next()?;
    BRAND_SLUGS.into_iter().find(|slug| first.eq_ignore_ascii_case(slug))
}

/// The server label of a finished SQL result. A preview cut short is not whole JSON, so a very
/// wide result teaches nothing: the scheme's brand stays.
pub fn server_of(body: &ResponseBody) -> Option<String> {
    if body.truncated || body.content_type.as_deref() != Some(SQL_CONTENT_TYPE) {
        return None;
    }
    let value: Value = serde_json::from_str(&body.preview).ok()?;
    let server = value.get("server")?.as_str()?;
    (!server.is_empty()).then(|| server.to_owned())
}

/// How one cell reads in the grid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CellKind {
    Null,
    /// Right-aligned, as figures are.
    Number,
    Text,
    /// An object or array, written compactly.
    Json,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    pub kind: CellKind,
    /// The text the grid shows, cut at [`CELL_CHARS`].
    pub shown: String,
    /// The whole value, for the copy and the title.
    pub full: String,
}

impl Cell {
    fn of(value: &Value) -> Self {
        let (kind, full) = match value {
            Value::Null => (CellKind::Null, "NULL".to_owned()),
            Value::Bool(flag) => (CellKind::Text, flag.to_string()),
            Value::Number(number) => (CellKind::Number, number.to_string()),
            // The engine sends DECIMAL and big integers as text; they still read as figures.
            Value::String(text) if is_figure(text) => (CellKind::Number, text.clone()),
            Value::String(text) => (CellKind::Text, text.clone()),
            Value::Array(_) | Value::Object(_) => (CellKind::Json, value.to_string()),
        };
        Self {
            shown: cut(&full),
            kind,
            full,
        }
    }
}

fn is_figure(text: &str) -> bool {
    let digits = text.strip_prefix('-').unwrap_or(text);
    let mut parts = digits.splitn(2, '.');
    let whole = parts.next().unwrap_or_default();
    let fraction = parts.next();
    !whole.is_empty()
        && whole.bytes().all(|byte| byte.is_ascii_digit())
        && fraction.is_none_or(|fraction| !fraction.is_empty() && fraction.bytes().all(|byte| byte.is_ascii_digit()))
}

fn cut(text: &str) -> String {
    let single: String = text.replace(['\n', '\r', '\t'], " ");
    if single.chars().count() <= CELL_CHARS {
        return single;
    }
    let mut shown: String = single.chars().take(CELL_CHARS).collect();
    shown.push(ELLIPSIS);
    shown
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GridColumn {
    pub name: String,
    pub type_name: String,
    /// Every cell of the column is a figure or NULL, so the column aligns right.
    pub numeric: bool,
}

/// A SQL result body, read for the grid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqlGrid {
    pub server: String,
    pub columns: Vec<GridColumn>,
    pub rows: Vec<Vec<Cell>>,
    pub rows_affected: Option<u64>,
    pub truncated: bool,
    pub transaction: String,
    pub hold: Option<Hold>,
}

/// A transaction left open for the window to finish.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hold {
    pub id: u64,
    pub seconds: u64,
}

impl SqlGrid {
    /// `None` when the body is not a SQL result, so the pane falls back to the plain viewer.
    pub fn parse(body: &str) -> Option<Self> {
        let value: Value = serde_json::from_str(body).ok()?;
        let object = value.as_object()?;
        let columns = object.get("columns")?.as_array()?;
        let rows: Vec<Vec<Cell>> = object
            .get("rows")?
            .as_array()?
            .iter()
            .map(|row| {
                row.as_array()
                    .map(|cells| cells.iter().map(Cell::of).collect())
                    .unwrap_or_default()
            })
            .collect();
        let columns = columns
            .iter()
            .enumerate()
            .map(|(at, column)| GridColumn {
                name: text(column.get("name")),
                type_name: text(column.get("type")),
                numeric: !rows.is_empty()
                    && rows.iter().all(|row| {
                        row.get(at)
                            .is_none_or(|cell| matches!(cell.kind, CellKind::Number | CellKind::Null))
                    })
                    && rows
                        .iter()
                        .any(|row| row.get(at).is_some_and(|cell| cell.kind == CellKind::Number)),
            })
            .collect();
        let hold = object.get("holdId").and_then(Value::as_u64).map(|id| Hold {
            id,
            seconds: object.get("holdSeconds").and_then(Value::as_u64).unwrap_or_default(),
        });
        Some(Self {
            server: text(object.get("server")),
            columns,
            rows,
            rows_affected: object.get("rowsAffected").and_then(Value::as_u64),
            truncated: object.get("truncated").and_then(Value::as_bool).unwrap_or(false),
            transaction: text(object.get("transaction")),
            hold,
        })
    }

    /// What the statement came to, in the words the pane shows beside the grid.
    pub fn summary(&self) -> String {
        match self.rows_affected {
            Some(1) if self.columns.is_empty() => "1 row changed".to_owned(),
            Some(count) if self.columns.is_empty() => format!("{count} rows changed"),
            _ => rows_label(self.rows.len(), self.truncated),
        }
    }

    /// The grid as tab-separated text with a header line, for the clipboard.
    pub fn as_tsv(&self) -> String {
        let mut lines = vec![
            self.columns
                .iter()
                .map(|column| column.name.as_str())
                .collect::<Vec<_>>()
                .join("\t"),
        ];
        lines.extend(self.rows.iter().map(|row| {
            row.iter()
                .map(|cell| match cell.kind {
                    CellKind::Null => String::new(),
                    _ => cell.full.replace(['\t', '\n', '\r'], " "),
                })
                .collect::<Vec<_>>()
                .join("\t")
        }));
        lines.join("\n")
    }
}

fn rows_label(count: usize, truncated: bool) -> String {
    let more = if truncated { "first " } else { "" };
    match count {
        1 => format!("{more}1 row"),
        count => format!("{more}{count} rows"),
    }
}

fn text(value: Option<&Value>) -> String {
    value.and_then(Value::as_str).unwrap_or_default().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_a_result_body_when_parsed_then_figures_align_right_and_null_reads_null() {
        let body = r#"{"server":"MySQL 8.4.13","columns":[{"name":"id","type":"BIGINT"},{"name":"total","type":"DECIMAL"},{"name":"note","type":"VARCHAR"}],"rows":[[1,"12.50",null],[2,"7.00","gift"]],"rowsAffected":null,"truncated":false,"transaction":"read-only"}"#;
        let grid = SqlGrid::parse(body).expect("a SQL result");
        assert!(grid.columns[0].numeric);
        assert!(grid.columns[1].numeric);
        assert!(!grid.columns[2].numeric);
        assert_eq!(grid.rows[0][2].kind, CellKind::Null);
        assert_eq!(grid.rows[0][2].shown, "NULL");
        assert_eq!(grid.summary(), "2 rows");
        assert_eq!(grid.as_tsv(), "id\ttotal\tnote\n1\t12.50\t\n2\t7.00\tgift");
    }

    #[test]
    fn given_a_write_left_open_when_parsed_then_the_hold_and_changed_rows_read() {
        let body = r#"{"server":"Postgres 16.16","columns":[],"rows":[],"rowsAffected":3,"truncated":false,"transaction":"open","holdId":7,"holdSeconds":60}"#;
        let grid = SqlGrid::parse(body).expect("a SQL result");
        assert_eq!(grid.hold, Some(Hold { id: 7, seconds: 60 }));
        assert_eq!(grid.transaction, OPEN_TRANSACTION);
        assert_eq!(grid.summary(), "3 rows changed");
    }

    #[test]
    fn given_a_cut_result_when_summarised_then_it_says_first() {
        let body = r#"{"columns":[{"name":"n","type":""}],"rows":[[1]],"truncated":true,"transaction":"read-only"}"#;
        assert_eq!(SqlGrid::parse(body).expect("parsed").summary(), "first 1 row");
    }

    #[test]
    fn given_a_long_cell_when_shown_then_it_is_cut_on_one_line() {
        let long = format!("a\n{}", "b".repeat(CELL_CHARS * 2));
        let cell = Cell::of(&Value::String(long.clone()));
        assert_eq!(cell.shown.chars().count(), CELL_CHARS + 1);
        assert!(!cell.shown.contains('\n'));
        assert_eq!(cell.full, long);
    }

    #[test]
    fn given_plain_json_when_parsed_then_it_is_not_a_sql_result() {
        assert_eq!(SqlGrid::parse(r#"{"rows":3}"#), None);
        assert_eq!(SqlGrid::parse("not json"), None);
    }

    #[test]
    fn given_a_tidb_server_label_when_read_then_the_brand_is_tidb() {
        assert_eq!(brand_after_run("TiDB v8.5.1"), Some("tidb"));
        assert_eq!(brand_after_run("MariaDB 11.4.2"), Some("mariadb"));
        assert_eq!(brand_after_run("MySQL 8.4.13"), Some("mysql"));
        assert_eq!(brand_after_run("Postgres 16.16"), Some("postgres"));
        assert_eq!(brand_after_run("CockroachDB 24"), None);
        assert_eq!(brand_after_run(""), None);
    }

    #[test]
    fn given_a_whole_sql_body_when_read_then_its_server_reads() {
        let body = |preview: &str, truncated: bool| ResponseBody {
            preview: preview.to_owned(),
            truncated,
            content_type: Some(SQL_CONTENT_TYPE.to_owned()),
            handle: String::new(),
            byte_length: preview.len() as u64,
        };
        let whole = r#"{"columns":[],"rows":[],"server":"TiDB v8.5.1"}"#;
        assert_eq!(server_of(&body(whole, false)).as_deref(), Some("TiDB v8.5.1"));
        assert_eq!(server_of(&body(whole, true)), None);
        assert_eq!(server_of(&body(r#"{"server":""}"#, false)), None);
    }

    #[test]
    fn given_mutations_off_when_edited_then_the_key_is_taken_away() {
        assert_eq!(edit_mutations(false).value, None);
        assert_eq!(edit_mutations(true).value, Some(Value::Bool(true)));
        assert!(!read_mutations(&serde_json::json!({ "settings": { "rowLimit": 5 } })));
        assert!(read_mutations(
            &serde_json::json!({ "settings": { "mutationsEnabled": true } })
        ));
    }
}
