//! How a `sql-request` run reads in a terminal (record 131): the connection above, the rows as
//! a table below, the server's refusal in its own words.

use preman_errors::Exit;
use preman_runner::SqlRunOutcome;
use serde_json::Value;

use crate::color::{bold, cyan, dim, green, red, yellow};
use crate::text::{pad_end, pad_start, slice_utf16, utf16_len};

const SQL_METHOD_LABEL: &str = "SQL";
const NULL_LABEL: &str = "NULL";
/// A cell wider than this is cut, so one long text column does not push the rest off screen.
const MAX_CELL_WIDTH: usize = 48;
const CUT_MARK: &str = "…";
const COLUMN_GAP: &str = "  ";
const NO_ROWS_LABEL: &str = "no rows";

/// The heading: which request, on which connection, at which url.
pub fn sql_header_lines(path: &str, outcome: &SqlRunOutcome) -> Vec<String> {
    let call = format!("{SQL_METHOD_LABEL} {}", outcome.connection);
    // The server names itself once connected; before that the url is all there is.
    let target = match &outcome.result {
        Some(result) => format!("{} at {}", result.server, outcome.url),
        None => outcome.url.clone(),
    };
    vec![
        format!("{}  {}  {}", bold(path), dim("→"), cyan(&call)),
        dim(&target),
    ]
}

/// What the status line says after the mark: the status, then what the statement did.
pub fn sql_label(outcome: &SqlRunOutcome) -> String {
    let Some(result) = &outcome.result else {
        return outcome.status().to_owned();
    };
    let what = match result.rows_affected {
        Some(changed) if result.columns.is_empty() => rows(changed, "changed"),
        _ => rows(result.rows.len() as u64, ""),
    };
    format!("{} {what}", outcome.status())
}

fn rows(count: u64, verb: &str) -> String {
    let noun = if count == 1 { "row" } else { "rows" };
    if verb.is_empty() {
        format!("{count} {noun}")
    } else {
        format!("{count} {noun} {verb}")
    }
}

pub fn sql_status_label(outcome: &SqlRunOutcome, exit: Exit, ms: &str) -> String {
    let label = sql_label(outcome);
    if outcome.failure.is_some() {
        return format!("{} {}", red(&format!("✗ {label}")), dim(ms));
    }
    if exit == Exit::Ok {
        format!("{} {}", green(&format!("✓ {label}")), dim(ms))
    } else {
        format!("{} {}", yellow(&format!("✗ {label}")), dim(ms))
    }
}

/// Under `--verbose`: the statement as the server received it, and what was bound to it.
pub fn sql_request_lines(outcome: &SqlRunOutcome, out: &mut Vec<String>) {
    out.push(dim("request query:"));
    for line in outcome.query.lines() {
        out.push(dim(&format!("  {line}")));
    }
    for (index, param) in outcome.params.iter().enumerate() {
        out.push(dim(&format!("request param {}: {}", index + 1, param)));
    }
}

pub fn sql_response_lines(outcome: &SqlRunOutcome, out: &mut Vec<String>) {
    if let Some(result) = &outcome.result
        && !result.columns.is_empty()
    {
        let names: Vec<&str> = result.columns.iter().map(|c| c.name.as_str()).collect();
        table_lines(&names, &result.rows, out);
    }
    if let Some(failure) = &outcome.failure {
        out.push(red(&failure.message));
        for detail in &failure.details {
            out.push(dim(&format!("  {detail}")));
        }
        if let Some(at) = failure.location()
            && let Some(line) = at.line
        {
            out.push(dim(&format!("  at line {line} of the query")));
        }
    }
}

/// The rows as aligned columns: numbers to the right, `NULL` dimmed, long text cut.
fn table_lines(names: &[&str], rows: &[Vec<Value>], out: &mut Vec<String>) {
    let cells: Vec<Vec<String>> = rows
        .iter()
        .map(|row| row.iter().map(cell_text).collect())
        .collect();
    let widths: Vec<usize> = names
        .iter()
        .enumerate()
        .map(|(index, name)| {
            cells
                .iter()
                .filter_map(|row| row.get(index))
                .map(|cell| utf16_len(cell))
                .chain([utf16_len(name)])
                .max()
                .unwrap_or(0)
        })
        .collect();
    let header: Vec<String> = names
        .iter()
        .zip(&widths)
        .map(|(name, width)| pad_end(name, *width))
        .collect();
    // A column of figures reads right-aligned, DECIMAL and big integers too, which arrive as text.
    let numeric: Vec<bool> = (0..names.len())
        .map(|index| {
            let column = || rows.iter().filter_map(|row| row.get(index));
            column().all(|value| value.is_null() || is_figure(value))
                && column().any(|value| !value.is_null())
        })
        .collect();
    out.push(bold(header.join(COLUMN_GAP).trim_end()));
    if rows.is_empty() {
        out.push(dim(NO_ROWS_LABEL));
        return;
    }
    for (row, texts) in rows.iter().zip(&cells) {
        let line: Vec<String> = row
            .iter()
            .zip(texts)
            .zip(widths.iter().zip(&numeric))
            .map(|((value, text), (width, figures))| match value {
                Value::Null => dim(&pad_end(text, *width)),
                _ if *figures => pad_start(text, *width),
                _ => pad_end(text, *width),
            })
            .collect();
        out.push(line.join(COLUMN_GAP).trim_end().to_owned());
    }
}

fn is_figure(value: &Value) -> bool {
    match value {
        Value::Number(_) => true,
        Value::String(text) => {
            let digits = text.strip_prefix('-').unwrap_or(text);
            let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
            !whole.is_empty()
                && whole.bytes().all(|byte| byte.is_ascii_digit())
                && fraction.bytes().all(|byte| byte.is_ascii_digit())
        }
        _ => false,
    }
}

fn cell_text(value: &Value) -> String {
    let text = match value {
        Value::Null => NULL_LABEL.to_owned(),
        Value::String(text) => text.replace('\n', "\\n").replace('\t', "\\t"),
        other => other.to_string(),
    };
    if utf16_len(&text) > MAX_CELL_WIDTH {
        format!("{}{CUT_MARK}", slice_utf16(&text, MAX_CELL_WIDTH - 1))
    } else {
        text
    }
}
