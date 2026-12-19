//! A SQL request's result (record 131): the rows as a grid, what a write changed, and the
//! Commit and Roll back of a write the editor's Send left open.

use std::collections::HashSet;

use dioxus::prelude::*;
use protocol::EngineCall;

use crate::bridge;
use crate::controls::{Button, IconButton, Variant, hint};
use crate::dom;
use crate::icons::{self, ICON_SIZE, glyph};
use crate::model::response::{SQL_COMMITTED, SQL_ROLLED_BACK};
use crate::model::sql::{Cell, CellKind, GridColumn, Hold, OPEN_TRANSACTION, SqlGrid};
use crate::session::SessionStore;
use crate::virtual_rows::VirtualRows;

const NO_ROWS: &str = "No rows match.";
const COPY_LABEL: &str = "Copy rows as TSV";
const COPIED_LABEL: &str = "Copied";
const COMMIT_LABEL: &str = "Commit";
const ROLL_BACK_LABEL: &str = "Roll back";
const COMMITTED_NOTE: &str = "Committed.";
const ROLLED_BACK_NOTE: &str = "Rolled back. Nothing changed.";
const ROLLED_BACK_ENDING: &str = "rolled-back";
const COMMITTED_ENDING: &str = "committed";
const COLUMN_HEAD: &str = "text-2xs text-ink-faint";
/// Widths in `ch` of the mono face, so a column is as wide as what it holds, within bounds.
const MIN_COLUMN_CH: usize = 4;
const MAX_COLUMN_CH: usize = 40;
const COLUMN_PADDING_CH: usize = 3;
/// The row-number column: wide enough for 99,999.
const INDEX_CH: usize = 6;

/// What finishing a held transaction came to.
#[derive(Clone, PartialEq)]
enum Finishing {
    Waiting,
    Asking,
    Done(String),
    Failed(String),
}

/// `body` is the engine's SQL result; `history` is set when the run is a past one, which has no
/// transaction left to finish.
#[component]
pub fn SqlResultView(grid: SqlGrid, run_id: String, history: Option<i64>) -> Element {
    let mut copied = use_signal(|| false);
    let mut selected = use_signal(|| None::<(usize, usize)>);
    let expanded = use_signal(HashSet::<String>::new);
    let widths: Vec<usize> = grid
        .columns
        .iter()
        .enumerate()
        .map(|(at, column)| width_of(column, &grid.rows, at))
        .collect();
    let total_ch: usize = INDEX_CH + widths.iter().sum::<usize>();
    let summary = grid.summary();
    let tsv = grid.as_tsv();
    let keys: Vec<String> = (0..grid.rows.len()).map(|index| index.to_string()).collect();
    let picked = selected().and_then(|(row, column)| grid.rows.get(row).and_then(|cells| cells.get(column)).cloned());
    let held = grid
        .hold
        .filter(|_| history.is_none() && grid.transaction == OPEN_TRANSACTION);
    let paint = {
        let rows = grid.rows.clone();
        let widths = widths.clone();
        Callback::new(move |index: usize| {
            let cells = rows.get(index).cloned().unwrap_or_default();
            let on = selected();
            rsx! {
                div { class: "flex h-row items-center border-b border-line font-mono text-xs", "data-row": "{index}",
                    span { class: "shrink-0 pr-3 text-right text-ink-faint tabular-nums", style: "width: {INDEX_CH}ch", "{index + 1}" }
                    for (column, cell) in cells.into_iter().enumerate() {
                        {
                            let here = on == Some((index, column));
                            let width = widths.get(column).copied().unwrap_or(MIN_COLUMN_CH);
                            rsx! {
                                button {
                                    key: "{column}",
                                    r#type: "button",
                                    class: cell_class(&cell, here),
                                    style: "width: {width}ch",
                                    title: "{cell.full}",
                                    "data-cell": "{index}:{column}",
                                    onclick: move |_| selected.set(Some((index, column))),
                                    "{cell.shown}"
                                }
                            }
                        }
                    }
                }
            }
        })
    };
    rsx! {
        div { id: "sql-result", class: "flex min-h-0 flex-1 flex-col",
            if let Some(hold) = held {
                HoldBar { hold, run_id: run_id.clone() }
            }
            div { class: "flex h-tab shrink-0 items-center gap-2 border-b border-line px-gutter text-xs",
                span { id: "sql-summary", class: "text-ink tabular-nums", "{summary}" }
                if !grid.server.is_empty() {
                    span { class: "truncate text-ink-faint", "{grid.server}" }
                }
                span { class: "ml-auto", }
                if !grid.columns.is_empty() {
                    IconButton {
                        id: "sql-copy",
                        label: if copied() { COPIED_LABEL } else { COPY_LABEL },
                        onclick: move |_| {
                            let tsv = tsv.clone();
                            spawn(async move {
                                if dom::copy_text(&tsv).await {
                                    copied.set(true);
                                }
                            });
                        },
                        {glyph(if copied() { icons::CHECK } else { icons::COPY }, ICON_SIZE, "")}
                    }
                }
            }
            if grid.columns.is_empty() {
                if let Some(note) = ending_note(&grid) {
                    {hint(note)}
                }
            } else {
                div { class: "flex min-h-0 flex-1 flex-col overflow-x-auto",
                    div { class: "flex min-h-0 flex-1 flex-col", style: "min-width: {total_ch}ch",
                        div { id: "sql-columns", class: "flex h-row shrink-0 items-center border-b border-line font-mono",
                            span { class: "shrink-0", style: "width: {INDEX_CH}ch" }
                            for (at, column) in grid.columns.iter().enumerate() {
                                span {
                                    key: "{at}",
                                    class: if column.numeric { "shrink-0 truncate px-2 text-right {COLUMN_HEAD}" } else { "shrink-0 truncate px-2 {COLUMN_HEAD}" },
                                    style: "width: {widths[at]}ch",
                                    title: "{column.type_name}",
                                    "{column.name}"
                                }
                            }
                        }
                        if grid.rows.is_empty() {
                            {hint(NO_ROWS)}
                        } else {
                            VirtualRows { id: "sql-rows", keys, expanded, row: paint }
                        }
                    }
                }
                if let Some(cell) = picked {
                    div { id: "sql-cell", class: "max-h-24 shrink-0 overflow-auto border-t border-line px-gutter py-1.5 font-mono text-xs break-all text-ink select-text",
                        if cell.kind == CellKind::Null {
                            span { class: "text-ink-faint italic", "NULL" }
                        } else {
                            "{cell.full}"
                        }
                    }
                }
            }
        }
    }
}

/// The write the editor's Send left open, and the two ways to end it.
#[component]
fn HoldBar(hold: Hold, run_id: String) -> Element {
    let mut runs = use_context::<SessionStore>().runs;
    let mut finishing = use_signal(|| Finishing::Waiting);
    // The view is keyed by its body's handle, so the run it belongs to never changes under it.
    let run_id = use_signal(|| run_id);
    let mut finish = move |commit: bool| {
        finishing.set(Finishing::Asking);
        let run_id = run_id();
        spawn(async move {
            let answer = bridge::engine::<String>(EngineCall::SqlFinish {
                hold_id: hold.id,
                commit,
            })
            .await;
            let (note, status) = match answer {
                Ok(ending) if ending == COMMITTED_ENDING => (Finishing::Done(COMMITTED_NOTE.to_owned()), SQL_COMMITTED),
                Ok(_) => (Finishing::Done(ROLLED_BACK_NOTE.to_owned()), SQL_ROLLED_BACK),
                Err(error) => {
                    finishing.set(Finishing::Failed(error.message));
                    return;
                }
            };
            runs.write().settle_status(&run_id, status);
            finishing.set(note);
        });
    };
    let waiting = format!("Not saved yet. Rolls back after {} s unless you commit.", hold.seconds);
    rsx! {
        div { id: "sql-hold", class: "flex shrink-0 items-center gap-2 border-b border-line px-gutter py-2 text-xs",
            match finishing() {
                Finishing::Waiting | Finishing::Asking => rsx! {
                    span { class: "min-w-0 flex-1 text-ink-dim", "{waiting}" }
                    Button {
                        id: "sql-roll-back",
                        variant: Variant::Neutral,
                        disabled: finishing() == Finishing::Asking,
                        onclick: move |_| finish(false),
                        "{ROLL_BACK_LABEL}"
                    }
                    Button {
                        id: "sql-commit",
                        variant: Variant::Primary,
                        disabled: finishing() == Finishing::Asking,
                        onclick: move |_| finish(true),
                        "{COMMIT_LABEL}"
                    }
                },
                Finishing::Done(note) => rsx! { span { id: "sql-finished", class: "text-ink", "{note}" } },
                Finishing::Failed(message) => rsx! { span { id: "sql-finish-failed", class: "text-danger", "{message}" } },
            }
        }
    }
}

/// How the transaction ended; the count is already in the toolbar above, and an open one has the
/// commit bar.
fn ending_note(grid: &SqlGrid) -> Option<&'static str> {
    match grid.transaction.as_str() {
        ROLLED_BACK_ENDING => Some(ROLLED_BACK_NOTE),
        COMMITTED_ENDING => Some(COMMITTED_NOTE),
        _ => None,
    }
}

fn cell_class(cell: &Cell, selected: bool) -> String {
    let align = if cell.kind == CellKind::Number {
        "text-right tabular-nums"
    } else {
        "text-left"
    };
    let ink = match cell.kind {
        CellKind::Null => "text-ink-faint italic",
        CellKind::Json => "text-ink-dim",
        CellKind::Number | CellKind::Text => "text-ink",
    };
    let ring = if selected { "bg-selected" } else { "hover:bg-hover" };
    format!("h-full shrink-0 truncate px-2 {align} {ink} {ring} focus:outline-none")
}

fn width_of(column: &GridColumn, rows: &[Vec<Cell>], at: usize) -> usize {
    let widest = rows
        .iter()
        .filter_map(|row| row.get(at))
        .map(|cell| cell.shown.chars().count())
        .chain(std::iter::once(column.name.chars().count()))
        .max()
        .unwrap_or(MIN_COLUMN_CH);
    widest.clamp(MIN_COLUMN_CH, MAX_COLUMN_CH) + COLUMN_PADDING_CH
}
