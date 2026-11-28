//! `model/log.ts`: the streamed log as the Diagnostics tab keeps and searches it.

use protocol::session::{LogBatch, LogLevel, LogLine};

use super::format::js_round;
use super::response::{Tone, tone_class};

/// As many lines as the shell sends as its tail: a stream left on overnight keeps the newest.
pub const LOG_CAPACITY: usize = 500;
pub const LOG_HEIGHT_DEFAULT: f64 = 256.0;
pub const LOG_HEIGHT_MIN: f64 = 96.0;

/// The lines after `batch` arrived; a `replace` batch is the tail of the file, which starts over.
pub fn remember(lines: &mut Vec<LogLine>, batch: LogBatch) {
    if batch.replace {
        lines.clear();
    }
    lines.extend(batch.lines);
    let over = lines.len().saturating_sub(LOG_CAPACITY);
    lines.drain(..over);
}

/// `HH:MM:SS` in local time, which is what a person comparing the log with a clock reads.
pub fn format_clock(hours: u32, minutes: u32, seconds: u32) -> String {
    format!("{hours:02}:{minutes:02}:{seconds:02}")
}

pub fn level_name(level: LogLevel) -> &'static str {
    match level {
        LogLevel::Info => "info",
        LogLevel::Warn => "warn",
        LogLevel::Error => "error",
        LogLevel::Fatal => "fatal",
    }
}

pub fn level_class(level: LogLevel) -> &'static str {
    tone_class(match level {
        LogLevel::Info => Tone::Neutral,
        LogLevel::Warn => Tone::Warn,
        LogLevel::Error | LogLevel::Fatal => Tone::Danger,
    })
}

pub fn resize_log(height: f64, ceiling: f64) -> f64 {
    let highest = ceiling.max(LOG_HEIGHT_MIN);
    js_round(height).max(LOG_HEIGHT_MIN).min(highest)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogSegment {
    pub text: String,
    pub hit: bool,
}

/// Lowercased a character at a time, so a match's position in the folded text is its position
/// in the original. A character whose lowercase is longer than itself is kept as it is.
fn fold(text: &str) -> Vec<char> {
    text.chars()
        .map(|letter| {
            let mut lower = letter.to_lowercase();
            match (lower.next(), lower.next()) {
                (Some(single), None) => single,
                _ => letter,
            }
        })
        .collect()
}

fn find(haystack: &[char], needle: &[char], from: usize) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    (from..=haystack.len() - needle.len()).find(|&at| haystack[at..at + needle.len()] == *needle)
}

pub fn split_matches(text: &str, query: &str) -> Vec<LogSegment> {
    let needle = fold(query);
    if needle.is_empty() {
        return vec![LogSegment {
            text: text.to_owned(),
            hit: false,
        }];
    }
    let original: Vec<char> = text.chars().collect();
    let haystack = fold(text);
    let piece = |from: usize, to: usize| original[from..to].iter().collect::<String>();
    let mut segments = Vec::new();
    let mut cursor = 0;
    while let Some(at) = find(&haystack, &needle, cursor) {
        if at > cursor {
            segments.push(LogSegment {
                text: piece(cursor, at),
                hit: false,
            });
        }
        segments.push(LogSegment {
            text: piece(at, at + needle.len()),
            hit: true,
        });
        cursor = at + needle.len();
    }
    if cursor < original.len() {
        segments.push(LogSegment {
            text: piece(cursor, original.len()),
            hit: false,
        });
    }
    segments
}

/// The lines whose time, level or text holds `query`, case-insensitively. `clock` formats a
/// line's time the way the row shows it, so a search for `14:02` finds what is on screen.
pub fn matching_lines(lines: &[LogLine], query: &str, clock: impl Fn(f64) -> String) -> Vec<usize> {
    let needle = fold(query);
    if needle.is_empty() {
        return Vec::new();
    }
    let holds = |column: &str| find(&fold(column), &needle, 0).is_some();
    lines
        .iter()
        .enumerate()
        .filter(|(_, line)| holds(&clock(line.at)) || holds(level_name(line.level)) || holds(&line.text))
        .map(|(index, _)| index)
        .collect()
}

/// The next match from `active` by `delta`, wrapping; from none, the first or the last.
pub fn step_match(count: usize, active: Option<usize>, delta: i64) -> Option<usize> {
    if count == 0 {
        return None;
    }
    let Some(active) = active else {
        return Some(if delta < 0 { count - 1 } else { 0 });
    };
    let count = i64::try_from(count).ok()?;
    let active = i64::try_from(active).ok()?;
    usize::try_from((active + delta).rem_euclid(count)).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(seq: u64, text: &str) -> LogLine {
        LogLine {
            seq,
            at: 0.0,
            level: LogLevel::Info,
            text: text.to_owned(),
        }
    }

    #[test]
    fn given_more_than_the_capacity_when_remembered_then_the_newest_are_kept() {
        let mut lines = vec![line(0, "old")];
        let arrived = (1..=600).map(|seq| line(seq, "new")).collect();
        remember(
            &mut lines,
            LogBatch {
                replace: false,
                lines: arrived,
            },
        );
        assert_eq!(lines.len(), LOG_CAPACITY);
        assert_eq!(lines.first().map(|line| line.seq), Some(101));
        remember(
            &mut lines,
            LogBatch {
                replace: true,
                lines: vec![line(700, "tail")],
            },
        );
        assert_eq!(lines.len(), 1);
    }

    #[test]
    fn given_a_query_when_split_then_every_hit_is_marked_whatever_its_case() {
        let segments = split_matches("Engine ENGINE engine", "engine");
        assert_eq!(segments.iter().filter(|segment| segment.hit).count(), 3);
        assert_eq!(
            segments.iter().map(|segment| segment.text.as_str()).collect::<String>(),
            "Engine ENGINE engine"
        );
        assert_eq!(
            split_matches("abc", ""),
            vec![LogSegment {
                text: "abc".to_owned(),
                hit: false
            }]
        );
    }

    #[test]
    fn given_lines_when_matched_then_time_level_and_text_are_searched() {
        let mut warn = line(1, "nothing here");
        warn.level = LogLevel::Warn;
        let lines = vec![line(0, "engine started"), warn];
        let clock = |_: f64| "14:02:00".to_owned();
        assert_eq!(matching_lines(&lines, "ENGINE", clock), vec![0]);
        assert_eq!(matching_lines(&lines, "warn", clock), vec![1]);
        assert_eq!(matching_lines(&lines, "14:02", clock), vec![0, 1]);
        assert!(matching_lines(&lines, "", clock).is_empty());
    }

    #[test]
    fn given_matches_when_stepped_then_they_wrap_both_ways() {
        assert_eq!(step_match(0, None, 1), None);
        assert_eq!(step_match(3, None, 1), Some(0));
        assert_eq!(step_match(3, None, -1), Some(2));
        assert_eq!(step_match(3, Some(2), 1), Some(0));
        assert_eq!(step_match(3, Some(0), -1), Some(2));
    }

    #[test]
    fn given_a_height_when_resized_then_it_stays_between_the_floor_and_the_ceiling() {
        assert_eq!(resize_log(10.0, 500.0), LOG_HEIGHT_MIN);
        assert_eq!(resize_log(900.0, 500.0), 500.0);
        assert_eq!(resize_log(300.4, 50.0), LOG_HEIGHT_MIN);
        assert_eq!(format_clock(9, 5, 0), "09:05:00");
    }
}
