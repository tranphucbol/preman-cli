//! Cells as JSON, and the rows a result keeps.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::Value;

/// The kept cells of one result, in bytes: the history keeps a body up to this size (record 095),
/// and Kafka reads stop at the same mark.
pub const MAX_RESULT_BYTES: usize = 10 * 1024 * 1024;
/// The largest integer a JavaScript number holds exactly; past it a cell is its digits as text, so
/// `pm.response.json()` never rounds an id.
const MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;
/// What a cell costs besides its text, so a result of many tiny cells still meets the mark.
const CELL_OVERHEAD_BYTES: usize = 8;

/// A whole number as a JSON number when JavaScript holds it exactly, else as its digits.
pub(crate) fn integer(value: i64) -> Value {
    if (-MAX_SAFE_INTEGER..=MAX_SAFE_INTEGER).contains(&value) {
        Value::from(value)
    } else {
        Value::String(value.to_string())
    }
}

pub(crate) fn unsigned(value: u64) -> Value {
    match i64::try_from(value) {
        Ok(signed) => integer(signed),
        Err(_) => Value::String(value.to_string()),
    }
}

/// A float as a JSON number; NaN and the infinities, which JSON has no number for, as text.
pub(crate) fn float(value: f64) -> Value {
    serde_json::Number::from_f64(value)
        .map_or_else(|| Value::String(value.to_string()), Value::Number)
}

/// Bytes that are not text, as base64.
pub(crate) fn blob(bytes: &[u8]) -> Value {
    Value::String(STANDARD.encode(bytes))
}

/// Text when the bytes are UTF-8, else base64.
pub(crate) fn text_or_blob(bytes: &[u8]) -> Value {
    match std::str::from_utf8(bytes) {
        Ok(text) => Value::String(text.to_owned()),
        Err(_) => blob(bytes),
    }
}

/// A JSON column's text parsed, so a script reads an object; text that does not parse stays text.
pub(crate) fn json_text(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.to_owned()))
}

/// The civil date of `days` after 1970-01-01 (Howard Hinnant's `civil_from_days`).
pub(crate) fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// `YYYY-MM-DD`.
pub(crate) fn format_date(year: i64, month: u32, day: u32) -> String {
    format!("{year:04}-{month:02}-{day:02}")
}

/// `HH:MM:SS`, with `.ffffff` when there are microseconds.
pub(crate) fn format_time(hours: u64, minutes: u32, seconds: u32, micros: u32) -> String {
    if micros == 0 {
        format!("{hours:02}:{minutes:02}:{seconds:02}")
    } else {
        format!("{hours:02}:{minutes:02}:{seconds:02}.{micros:06}")
    }
}

/// A count of microseconds in a day as `HH:MM:SS[.ffffff]`.
pub(crate) fn format_micros_of_day(micros: i64) -> String {
    let micros = micros.max(0) as u64;
    let seconds = micros / 1_000_000;
    format_time(
        seconds / 3600,
        ((seconds / 60) % 60) as u32,
        (seconds % 60) as u32,
        (micros % 1_000_000) as u32,
    )
}

/// The rows a result keeps: up to the row limit and [`MAX_RESULT_BYTES`]; whatever is past either is
/// cut and marks the result truncated.
pub(crate) struct Collector {
    limit: Option<usize>,
    pub rows: Vec<Vec<Value>>,
    bytes: usize,
    pub truncated: bool,
}

impl Collector {
    /// A collector for `row_limit` rows; 0 keeps every row up to the byte mark.
    pub fn new(row_limit: u64) -> Self {
        Self {
            limit: usize::try_from(row_limit).ok().filter(|limit| *limit > 0),
            rows: Vec::new(),
            bytes: 0,
            truncated: false,
        }
    }

    /// Keeps `row` and says whether to read on; a row past a mark is dropped instead.
    pub fn push(&mut self, row: Vec<Value>) -> bool {
        if self.limit.is_some_and(|limit| self.rows.len() >= limit) {
            self.truncated = true;
            return false;
        }
        let size = row.iter().map(cell_bytes).sum::<usize>();
        if self.bytes + size > MAX_RESULT_BYTES {
            self.truncated = true;
            return false;
        }
        self.bytes += size;
        self.rows.push(row);
        true
    }
}

fn cell_bytes(value: &Value) -> usize {
    CELL_OVERHEAD_BYTES
        + match value {
            Value::String(text) => text.len(),
            Value::Null | Value::Bool(_) | Value::Number(_) => 0,
            other => other.to_string().len(),
        }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_big_integer_when_converted_then_it_is_text() {
        assert_eq!(integer(42), Value::from(42));
        assert_eq!(
            integer(9_007_199_254_740_993),
            Value::String("9007199254740993".into())
        );
        assert_eq!(unsigned(u64::MAX), Value::String(u64::MAX.to_string()));
    }

    #[test]
    fn given_days_since_epoch_when_converted_then_civil_date_follows() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(10_957), (2000, 1, 1));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
        assert_eq!(civil_from_days(20_819), (2027, 1, 1));
    }

    #[test]
    fn given_row_limit_when_more_rows_arrive_then_the_rest_are_cut() {
        let mut collector = Collector::new(2);
        assert!(collector.push(vec![Value::from(1)]));
        assert!(collector.push(vec![Value::from(2)]));
        assert!(!collector.push(vec![Value::from(3)]));
        assert!(collector.truncated);
        assert_eq!(collector.rows.len(), 2);
    }
}
