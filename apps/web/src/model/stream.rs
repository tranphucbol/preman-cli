//! What a stream's frame list shows. Port of `packages/desktop/src/renderer/model/stream.ts`.
//!
//! A frame is small and there can be thousands, so every decision here is about one row: what it
//! says collapsed, what it says expanded, and how to be honest about the frames no longer held.

#![allow(dead_code, reason = "the panes that read it land in the same round")]

use protocol::HeaderPairs;
use serde_json::Value;

use crate::model::format::{is_js_whitespace, js_trim, stringify_pretty};

const ONE_EVENT: u64 = 1;
const NOTHING_HIDDEN: u64 = 0;
const CONTENT_TYPE: &str = "content-type";
const ONE_SPACE: &str = " ";
/// The two shapes worth pretty-printing; a bare number parses but no indentation improves it.
const JSON_OPENERS: [char; 2] = ['{', '['];
const NEWLINE: &str = "\n";
/// The expanded editor's floor and ceiling, in lines.
const DETAIL_MIN_LINES: usize = 3;
const DETAIL_MAX_LINES: usize = 18;

const MS_IN_SECOND: i64 = 1000;
const MS_IN_MINUTE: i64 = 60 * MS_IN_SECOND;
const MS_IN_HOUR: i64 = 60 * MS_IN_MINUTE;
const MS_IN_DAY: i64 = 24 * MS_IN_HOUR;

/// What the server called the stream, read off the head because the body event only exists once
/// the stream closes. Case-insensitive, as the header name is.
pub fn stream_content_type(headers: &HeaderPairs) -> Option<&str> {
    headers
        .iter()
        .find(|(name, _)| name.to_lowercase() == CONTENT_TYPE)
        .map(|(_, value)| value.as_str())
}

/// The wall clock of a frame, `HH:MM:SS.mmm` in fixed 24-hour fields: two rows are read against
/// each other, and the interesting difference is usually under a second.
///
/// The TypeScript reads the local zone through `new Date(at)`; this takes it as `offset_minutes`
/// east of UTC (the page passes `-Date.getTimezoneOffset()`), so it is deterministic under test.
pub fn frame_time(at: f64, offset_minutes: i32) -> String {
    // `new Date` truncates a fractional millisecond toward zero.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "epoch milliseconds fit an i64 many times over"
    )]
    let local = at.trunc() as i64 + i64::from(offset_minutes) * MS_IN_MINUTE;
    let of_day = local.rem_euclid(MS_IN_DAY);
    let hours = of_day / MS_IN_HOUR;
    let minutes = of_day % MS_IN_HOUR / MS_IN_MINUTE;
    let seconds = of_day % MS_IN_MINUTE / MS_IN_SECOND;
    let millis = of_day % MS_IN_SECOND;
    format!("{hours:02}:{minutes:02}:{seconds:02}.{millis:03}")
}

/// One line of a frame for the collapsed row: every run of whitespace becomes one space, so the
/// row is one line by construction and a virtualized list can estimate its size.
pub fn frame_summary(data: &str) -> String {
    let mut out = String::with_capacity(data.len());
    let mut in_space = false;
    for character in data.chars() {
        if is_js_whitespace(character) {
            if !in_space {
                out.push_str(ONE_SPACE);
            }
            in_space = true;
        } else {
            out.push(character);
            in_space = false;
        }
    }
    js_trim(&out).to_owned()
}

/// The frame's data indented when it is JSON, `None` when it is not (or is only partial). Guarded
/// on the first character because most streams are not JSON and a failed parse is not free.
///
/// Parsed with `serde_json`, which refuses a lone surrogate escape that `JSON.parse` accepts; such
/// a frame shows raw.
pub fn frame_pretty(data: &str) -> Option<String> {
    let trimmed = js_trim(data);
    if !trimmed.starts_with(JSON_OPENERS) {
        return None;
    }
    serde_json::from_str::<Value>(trimmed)
        .ok()
        .map(|value| stringify_pretty(&value))
}

/// How many frames the list is not showing; always the oldest, the end a reader is not watching.
pub fn hidden_frames(shown: u64, total: u64) -> u64 {
    total.saturating_sub(shown)
}

/// How many frames the stream carried: what arrived, not what is still shown.
pub fn frame_tally(total: u64) -> String {
    format!("{total} {}", if total == ONE_EVENT { "event" } else { "events" })
}

/// How many messages a gRPC stream carried, both directions counted.
pub fn message_tally(total: u64) -> String {
    format!("{total} {}", if total == ONE_EVENT { "message" } else { "messages" })
}

/// What the frame list says about itself, naming the hidden part rather than implying it.
pub fn frame_count_label(shown: u64, total: u64) -> String {
    count_label(frame_tally(total), hidden_frames(shown, total))
}

/// `frame_count_label` for a gRPC stream, whose frames are messages.
pub fn message_count_label(shown: u64, total: u64) -> String {
    count_label(message_tally(total), hidden_frames(shown, total))
}

fn count_label(tally: String, hidden: u64) -> String {
    if hidden == NOTHING_HIDDEN {
        tally
    } else {
        format!("{tally} · first {hidden} not kept")
    }
}

/// The event a gRPC stream gives a message this side sent; every other frame was received.
pub const SENT_EVENT: &str = "sent";

/// Whether a gRPC stream's frame went out rather than came in.
pub fn is_sent(event: &str) -> bool {
    event == SENT_EVENT
}

/// How many lines tall the expanded frame's editor is, stated before layout so a virtualized row
/// measures the box it will keep. Clamped: a one-line `[DONE]` should not be a sliver, and past
/// the ceiling scrolling inside the row beats pushing the list. Wrapping is not counted.
pub fn frame_detail_lines(text: &str) -> usize {
    text.split(NEWLINE).count().clamp(DETAIL_MIN_LINES, DETAIL_MAX_LINES)
}

/// The rows of a variable-height list a viewport paints: `@tanstack/react-virtual` with measured
/// rows, reduced to what the frame list asks of it.
#[derive(Debug, PartialEq)]
pub struct RowWindow {
    /// The first painted row.
    pub first: usize,
    /// One past the last painted row.
    pub last: usize,
    /// Every row's top, so a painted row is placed without summing again.
    pub tops: Vec<f64>,
    /// The scroll height.
    pub total: f64,
}

/// The rows of `heights` that `viewport` pixels from `scroll_top` show, `overscan` more either side.
pub fn row_window(heights: &[f64], scroll_top: f64, viewport: f64, overscan: usize) -> RowWindow {
    let mut tops = Vec::with_capacity(heights.len());
    let mut total = 0.0;
    for height in heights {
        tops.push(total);
        total += height;
    }
    let bottom = scroll_top + viewport;
    let shown_from = tops
        .iter()
        .zip(heights)
        .position(|(top, height)| top + height > scroll_top)
        .unwrap_or(heights.len());
    let shown_to = tops.iter().position(|top| *top >= bottom).unwrap_or(heights.len());
    RowWindow {
        first: shown_from.saturating_sub(overscan),
        last: (shown_to + overscan).min(heights.len()),
        tops,
        total,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `Date.UTC(2024, 0, 1, 10, 2, 47, 149)`.
    const AT: f64 = 1_704_103_367_149.0;
    const UTC: i32 = 0;

    #[test]
    fn given_a_stream_head_when_read_for_its_type_then_the_type_is_found_case_insensitively() {
        let headers = vec![("Content-Type".to_owned(), "text/event-stream; charset=utf-8".to_owned())];
        assert_eq!(stream_content_type(&headers), Some("text/event-stream; charset=utf-8"));
        assert_eq!(
            stream_content_type(&vec![("accept".to_owned(), "*/*".to_owned())]),
            None
        );
    }

    #[test]
    fn given_a_frame_time_when_formatted_then_it_is_a_fixed_width_clock() {
        let shown = frame_time(AT, UTC);
        assert_eq!(shown, "10:02:47.149");
        assert!(shown.ends_with(":47.149"));
    }

    #[test]
    fn given_an_offset_when_formatted_then_the_local_clock_is_shown_and_wraps_at_midnight() {
        assert_eq!(frame_time(AT, 7 * 60), "17:02:47.149");
        assert_eq!(frame_time(AT, -11 * 60), "23:02:47.149");
        assert_eq!(frame_time(AT + 0.9, UTC), "10:02:47.149");
        assert_eq!(frame_time(0.0, UTC), "00:00:00.000");
    }

    #[test]
    fn given_multiline_data_when_summarised_then_it_is_one_line() {
        assert_eq!(frame_summary("{\n  \"a\": 1,\n  \"b\": 2\n}"), r#"{ "a": 1, "b": 2 }"#);
        assert_eq!(frame_summary("  a\u{a0}\u{2028}b \t"), "a b");
    }

    #[test]
    fn given_json_data_when_expanded_then_it_is_indented() {
        assert_eq!(frame_pretty(r#"{"a":1}"#).as_deref(), Some("{\n  \"a\": 1\n}"));
    }

    #[test]
    fn given_data_that_is_not_json_when_expanded_then_nothing_is_offered() {
        assert_eq!(frame_pretty("[DONE]"), None);
        assert_eq!(frame_pretty("hello"), None);
        assert_eq!(frame_pretty("42"), None);
    }

    #[test]
    fn given_a_partial_frame_when_expanded_then_it_is_left_as_text() {
        assert_eq!(frame_pretty(r#"{"a":"#), None);
    }

    #[test]
    fn given_a_count_when_tallied_then_the_noun_agrees() {
        assert_eq!(frame_tally(0), "0 events");
        assert_eq!(frame_tally(1), "1 event");
        assert_eq!(frame_tally(412), "412 events");
    }

    #[test]
    fn given_a_window_smaller_than_the_stream_when_labelled_then_the_gap_is_stated() {
        assert_eq!(hidden_frames(1000, 1240), 240);
        assert_eq!(frame_count_label(1000, 1240), "1240 events · first 240 not kept");
        assert_eq!(frame_count_label(12, 12), "12 events");
    }

    #[test]
    fn given_a_grpc_stream_when_labelled_then_its_frames_are_messages() {
        assert_eq!(message_count_label(1, 1), "1 message");
        assert_eq!(message_count_label(5, 5), "5 messages");
        assert_eq!(message_count_label(1000, 1003), "1003 messages · first 3 not kept");
        assert!(is_sent("sent"));
        assert!(!is_sent("received"));
    }

    #[test]
    fn given_a_short_frame_when_sized_then_the_box_does_not_collapse_to_it() {
        assert_eq!(frame_detail_lines("[DONE]"), 3);
        assert_eq!(frame_detail_lines("a\nb"), 3);
    }

    #[test]
    fn given_a_frame_within_bounds_when_sized_then_the_box_is_its_line_count() {
        assert_eq!(frame_detail_lines("a\nb\nc\nd"), 4);
        let pretty = stringify_pretty(&serde_json::json!({ "a": 1, "b": 2, "c": 3 }));
        assert_eq!(frame_detail_lines(&pretty), 5);
    }

    #[test]
    fn given_a_long_frame_when_sized_then_the_box_stops_and_scrolls_instead() {
        let long = (0..400).map(|index| index.to_string()).collect::<Vec<_>>().join("\n");
        assert_eq!(frame_detail_lines(&long), 18);
    }

    #[test]
    fn given_a_long_list_when_windowed_then_only_the_rows_in_view_and_the_overscan_are_painted() {
        let heights = vec![25.0; 1000];
        let window = row_window(&heights, 2500.0, 250.0, 2);
        assert_eq!((window.first, window.last), (98, 112));
        assert_eq!(window.tops[100], 2500.0);
        assert_eq!(window.total, 25_000.0);
    }

    #[test]
    fn given_an_expanded_row_when_windowed_then_the_rows_below_it_move_down() {
        let heights = [25.0, 200.0, 25.0, 25.0];
        let window = row_window(&heights, 0.0, 100.0, 0);
        assert_eq!((window.first, window.last), (0, 2));
        assert_eq!(window.tops, vec![0.0, 25.0, 225.0, 250.0]);
        let scrolled = row_window(&heights, 230.0, 100.0, 0);
        assert_eq!((scrolled.first, scrolled.last), (2, 4));
    }

    #[test]
    fn given_the_ends_of_the_list_when_windowed_then_the_window_stays_inside_it() {
        let heights = [25.0; 4];
        assert_eq!(row_window(&heights, 0.0, 1000.0, 12).last, 4);
        assert_eq!(row_window(&heights, 5000.0, 100.0, 1).first, 3);
        assert_eq!(
            row_window(&[], 0.0, 100.0, 12),
            RowWindow {
                first: 0,
                last: 0,
                tops: Vec::new(),
                total: 0.0
            }
        );
    }
}
