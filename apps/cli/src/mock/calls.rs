//! `preman mock calls`: what the workspace's mock listeners received, read back from the app's
//! history (record 122). The listener keeps each call there as it answers; this only reads.

use std::time::Duration;

use preman_api::command::curl::render_received_curl;
use preman_api::command::shell::quote_words;
use preman_api::flow_file::iso_from_ms;
use preman_errors::{Exit, PremanError};
use preman_history::{History, MockCallQuery, MockCallRecord, MockCallRow};
use preman_mock::{BodyEncoding, DEFAULT_HOST};
use preman_workspace::discover::require_workspace;
use serde_json::json;

use super::{Answered, METHOD_COLUMN, answered, answered_by, clock, invalid, status, target};
use crate::args::Parsed;
use crate::cli::{err, out};
use crate::color::{bold, cyan, dim, yellow};
use crate::history::reader_for;
use crate::render::to_json;
use crate::text::{pad_end, pad_start, utf16_len};

/// How often `--follow` looks for new calls: `flow log --follow`'s tick.
const FOLLOW_TICK: Duration = Duration::from_millis(250);
/// The newest calls a list prints when `--limit` is not given.
const SHOWN_CALLS: u32 = 50;
const CALLS_KEPT: &str = "turn it on in the app's Settings → History; mock calls are kept there";
const HOST_HEADER: &str = "host";
/// Whole milliseconds are kept, so 0 is a call answered in less than one.
const UNDER_A_MILLISECOND: &str = "<1 ms";

fn took(ms: u64) -> String {
    if ms == 0 {
        UNDER_A_MILLISECOND.to_string()
    } else {
        format!("{ms} ms")
    }
}

pub fn command(
    values: &Parsed,
    dir: &str,
    rest: &[String],
    json: bool,
) -> Result<Exit, PremanError> {
    match rest {
        [] => list(values, dir, json),
        [id] => one(values, id, json),
        [_, extra, ..] => Err(PremanError::new(format!("unexpected argument \"{extra}\""))
            .with_details(["usage: preman mock calls [<id>] [options]"])),
    }
}

fn list(values: &Parsed, dir: &str, json: bool) -> Result<Exit, PremanError> {
    let limit = match values.string("limit") {
        None => SHOWN_CALLS,
        Some(raw) => raw
            .parse::<u32>()
            .ok()
            .filter(|limit| *limit > 0)
            .ok_or_else(|| invalid("--limit", raw, "expected a number of calls, such as 20"))?,
    };
    let follow = values.flag("follow");
    let ws = require_workspace(dir)?;
    let history = reader_for(values.flag("verbose"), CALLS_KEPT)?;
    let query = MockCallQuery {
        root: ws.root.clone(),
        limit: Some(limit),
        ..MockCallQuery::default()
    };
    let rows = history.mock_calls(&query).map_err(PremanError::new)?;
    if json && !follow {
        out(&format!(
            "{}\n",
            to_json(&json!({ "root": ws.root, "calls": rows }))
        ));
        return Ok(Exit::Ok);
    }
    if rows.is_empty() && !follow {
        out(&format!(
            "{}\n",
            yellow("no mock calls kept for this workspace; `preman mock` keeps them")
        ));
        return Ok(Exit::Ok);
    }
    print_rows(&rows, json);
    if follow {
        follow_calls(&history, query, rows.last().map_or(0, |row| row.id), json)?;
    }
    Ok(Exit::Ok)
}

/// Prints each call kept after `last` as it is kept, until interrupted.
fn follow_calls(
    history: &History,
    query: MockCallQuery,
    mut last: i64,
    json: bool,
) -> Result<(), PremanError> {
    loop {
        std::thread::sleep(FOLLOW_TICK);
        let rows = history
            .mock_calls(&MockCallQuery {
                after: Some(last),
                limit: None,
                ..query.clone()
            })
            .map_err(PremanError::new)?;
        if let Some(row) = rows.last() {
            last = row.id;
        }
        print_rows(&rows, json);
    }
}

fn print_rows(rows: &[MockCallRow], json: bool) {
    let width = rows
        .iter()
        .map(|row| utf16_len(&row.id.to_string()))
        .max()
        .unwrap_or(0);
    for row in rows {
        if json {
            out(&format!(
                "{}\n",
                serde_json::to_string(row).unwrap_or_default()
            ));
        } else {
            out(&format!("{}\n", row_line(row, width)));
        }
    }
}

fn row_line(row: &MockCallRow, width: usize) -> String {
    format!(
        "{}  {}  {}{}  {}  {}",
        dim(&pad_start(&row.id.to_string(), width)),
        dim(&clock(row.at)),
        cyan(&pad_end(&row.method, METHOD_COLUMN)),
        target(&row.path, &row.query),
        status(row.status),
        answered_by(&row_answer(row), row.status)
    )
}

/// A row keeps who answered by kind, the example's request and name, but not an ambiguous call's
/// candidates: those are in the whole call.
fn row_answer(row: &MockCallRow) -> Answered<'_> {
    match row.answer.as_str() {
        "example" => Answered::Example {
            request_file: row.request_file.as_deref().unwrap_or_default(),
            name: row.example.as_deref().unwrap_or_default(),
        },
        "ambiguous" => Answered::Ambiguous(Vec::new()),
        "unmatched" => Answered::Unmatched,
        "refused" => Answered::Refused,
        "preflight" => Answered::Preflight,
        _ => Answered::NoMatch,
    }
}

fn one(values: &Parsed, id: &str, json: bool) -> Result<Exit, PremanError> {
    let number = id.trim_start_matches('#').parse::<i64>().map_err(|_| {
        invalid(
            "call id",
            id,
            "expected a number that `preman mock calls` lists",
        )
    })?;
    let history = reader_for(values.flag("verbose"), CALLS_KEPT)?;
    let record = history
        .mock_call(number)
        .map_err(PremanError::new)?
        .ok_or_else(|| {
            PremanError::new(format!("mock call {number} is not kept")).with_details([
                "`preman mock calls` lists the ones that are; the oldest go past 1000 per workspace",
            ])
        })?;
    if values.flag("as-command") {
        return as_command(&record, json);
    }
    if json {
        out(&format!("{}\n", to_json(&json!(record))));
    } else {
        out(&format!("{}\n", render_record(&record)));
    }
    Ok(Exit::Ok)
}

fn render_record(record: &MockCallRecord) -> String {
    let call = &record.call;
    let row = &record.row;
    let mut lines = vec![
        format!(
            "{}  {}  {}",
            bold(&format!("call {}", row.id)),
            dim(&iso_from_ms(call.at)),
            dim(&format!("session {}", row.session))
        ),
        format!("{} {}", cyan(&call.method), target(&call.path, &call.query)),
        format!(
            "{}  {}  {}",
            status(call.status),
            answered_by(&answered(call), call.status),
            dim(&format!("{}, from {}", took(call.duration_ms), call.remote))
        ),
        String::new(),
        bold("headers"),
    ];
    for header in &call.headers {
        lines.push(format!("  {}: {}", header.key, header.value));
    }
    lines.push(String::new());
    let kept = call.body_bytes().len() as u64;
    let size = if call.clipped {
        format!("{kept} of {} bytes kept", call.body_size)
    } else {
        format!("{} bytes", call.body_size)
    };
    lines.push(format!("{}  {}", bold("body"), dim(&size)));
    match call.body_encoding {
        BodyEncoding::Text => {
            if !call.body.is_empty() {
                lines.push(call.body.clone());
            }
        }
        BodyEncoding::Base64 => lines.push(dim("not text; --json shows it as base64")),
    }
    lines.join("\n")
}

fn as_command(record: &MockCallRecord, json: bool) -> Result<Exit, PremanError> {
    let call = &record.call;
    let host = call
        .headers
        .iter()
        .find(|header| header.key.eq_ignore_ascii_case(HOST_HEADER))
        .map_or_else(|| DEFAULT_HOST.to_string(), |header| header.value.clone());
    let url = format!("http://{host}{}", target(&call.path, &call.query));
    let headers: Vec<(String, String)> = call
        .headers
        .iter()
        .map(|header| (header.key.clone(), header.value.clone()))
        .collect();
    let body = match call.body_encoding {
        BodyEncoding::Text => Some(call.body.as_str()),
        BodyEncoding::Base64 => None,
    };
    let words = render_received_curl(&call.method, &url, &headers, body, call.clipped);
    let command = quote_words(&words.words);
    if json {
        out(&format!(
            "{}\n",
            to_json(
                &json!({ "command": command, "words": words.words, "warnings": words.warnings })
            )
        ));
    } else {
        out(&format!("{command}\n"));
        for warning in &words.warnings {
            err(&format!("{}\n", yellow(&format!("warn: {warning}"))));
        }
    }
    Ok(Exit::Ok)
}
