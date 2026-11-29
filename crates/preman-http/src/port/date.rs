//! The part of V8's `Date.parse` a cookie's `Expires` reaches.
//!
//! Covered: the ECMAScript ISO format and the legacy forms servers send (RFC 1123, RFC 850,
//! asctime), with month names, `GMT`/`UTC`/`Z` and numeric offsets. A date without a zone is read
//! as UTC where V8 reads local time: cookie dates carry `GMT` by RFC 6265, and the jar has no
//! time zone database.

const MS_PER_DAY: f64 = 86_400_000.0;
const MS_PER_HOUR: f64 = 3_600_000.0;
const MS_PER_MINUTE: f64 = 60_000.0;
const MS_PER_SECOND: f64 = 1000.0;
const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];
const WEEKDAYS: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];
const UTC_WORDS: [&str; 4] = ["ut", "utc", "gmt", "z"];
/// V8 widens a two-digit year below this into the 2000s, and from it into the 1900s.
const CENTURY_PIVOT: f64 = 50.0;

/// Days from 1970-01-01 to the first of `month` (1-based) in `year`.
fn days_from_civil(year: i64, month: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn compose(year: f64, month: f64, day: f64, time_ms: f64, offset_ms: f64) -> Option<f64> {
    if !(1.0..=12.0).contains(&month) || !(1.0..=31.0).contains(&day) {
        return None;
    }
    let days = days_from_civil(year as i64, month as i64) as f64 + day - 1.0;
    let ms = days * MS_PER_DAY + time_ms - offset_ms;
    (ms.abs() <= 8.64e15).then_some(ms)
}

fn time_ms(hour: f64, minute: f64, second: f64, milli: f64) -> Option<f64> {
    let valid = (0.0..60.0).contains(&minute)
        && (0.0..60.0).contains(&second)
        && ((0.0..24.0).contains(&hour) || (hour == 24.0 && minute + second + milli == 0.0));
    valid.then_some(hour * MS_PER_HOUR + minute * MS_PER_MINUTE + second * MS_PER_SECOND + milli)
}

/// `Date.parse(text)`, `None` for NaN.
pub fn date_parse(text: &str) -> Option<f64> {
    parse_iso(text).or_else(|| parse_legacy(text))
}

fn digits(text: &str, at: usize, count: usize) -> Option<f64> {
    let slice = text.get(at..at + count)?;
    slice
        .bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| slice.parse().ok())
        .flatten()
}

fn parse_iso(text: &str) -> Option<f64> {
    let bytes = text.as_bytes();
    let (year, mut at) = match bytes.first()? {
        b'+' | b'-' => {
            let y = digits(text, 1, 6)?;
            (if bytes[0] == b'-' { -y } else { y }, 7)
        }
        _ => (digits(text, 0, 4)?, 4),
    };
    let mut month = 1.0;
    let mut day = 1.0;
    if bytes.get(at) == Some(&b'-') {
        month = digits(text, at + 1, 2)?;
        at += 3;
        if bytes.get(at) == Some(&b'-') {
            day = digits(text, at + 1, 2)?;
            at += 3;
        }
    }
    if at == bytes.len() {
        return compose(year, month, day, 0.0, 0.0);
    }
    if bytes.get(at) != Some(&b'T') {
        return None;
    }
    let hour = digits(text, at + 1, 2)?;
    if bytes.get(at + 3) != Some(&b':') {
        return None;
    }
    let minute = digits(text, at + 4, 2)?;
    at += 6;
    let (mut second, mut milli) = (0.0, 0.0);
    if bytes.get(at) == Some(&b':') {
        second = digits(text, at + 1, 2)?;
        at += 3;
        if bytes.get(at) == Some(&b'.') {
            let run = bytes[at + 1..]
                .iter()
                .take_while(|b| b.is_ascii_digit())
                .count();
            if run == 0 {
                return None;
            }
            let frac = &text[at + 1..at + 1 + run.min(3)];
            milli = frac.parse::<f64>().ok()? * 10f64.powi(3 - frac.len() as i32);
            at += 1 + run;
        }
    }
    let offset = match bytes.get(at) {
        None => 0.0,
        Some(b'Z') if at + 1 == bytes.len() => 0.0,
        Some(sign @ (b'+' | b'-')) if at + 6 == bytes.len() && bytes[at + 3] == b':' => {
            let minutes = digits(text, at + 1, 2)? * 60.0 + digits(text, at + 4, 2)?;
            if *sign == b'-' { -minutes } else { minutes }
        }
        _ => return None,
    };
    compose(
        year,
        month,
        day,
        time_ms(hour, minute, second, milli)?,
        offset * MS_PER_MINUTE,
    )
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Token<'a> {
    Number(f64, usize),
    Word(&'a str),
    Symbol(u8),
}

fn tokens(text: &str) -> Vec<Token<'_>> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    let mut depth = 0;
    while at < bytes.len() {
        let b = bytes[at];
        let start = at;
        if b == b'(' {
            depth += 1;
            at += 1;
        } else if b == b')' && depth > 0 {
            depth -= 1;
            at += 1;
        } else if depth > 0 || b.is_ascii_whitespace() {
            at += 1;
        } else if b.is_ascii_digit() {
            at += bytes[at..]
                .iter()
                .take_while(|c| c.is_ascii_digit())
                .count();
            let width = at - start;
            out.push(Token::Number(
                text[start..at].parse().unwrap_or(f64::NAN),
                width,
            ));
        } else if b.is_ascii_alphabetic() {
            at += bytes[at..]
                .iter()
                .take_while(|c| c.is_ascii_alphabetic())
                .count();
            out.push(Token::Word(&text[start..at]));
        } else {
            let width = text[at..].chars().next().map_or(1, char::len_utf8);
            out.push(Token::Symbol(if width == 1 { b } else { 0 }));
            at += width;
        }
    }
    out
}

#[derive(Default)]
struct Legacy {
    numbers: Vec<(f64, usize)>,
    month: Option<f64>,
    time: Option<[f64; 4]>,
    pm: Option<bool>,
    offset: Option<f64>,
}

fn parse_legacy(text: &str) -> Option<f64> {
    let tokens = tokens(text);
    let mut state = Legacy::default();
    let mut index = 0;
    while index < tokens.len() {
        match tokens[index] {
            Token::Number(n, width) => {
                if tokens.get(index + 1) == Some(&Token::Symbol(b':')) && state.time.is_none() {
                    let mut parts = [n, 0.0, 0.0, 0.0];
                    let mut slot = 1;
                    index += 1;
                    while slot < 3 && tokens.get(index) == Some(&Token::Symbol(b':')) {
                        let Some(Token::Number(v, _)) = tokens.get(index + 1) else {
                            return None;
                        };
                        parts[slot] = *v;
                        slot += 1;
                        index += 2;
                    }
                    if slot == 3
                        && tokens.get(index) == Some(&Token::Symbol(b'.'))
                        && let Some(Token::Number(v, w)) = tokens.get(index + 1)
                    {
                        parts[3] = (v / 10f64.powi(*w as i32 - 3)).floor();
                        index += 2;
                    }
                    state.time = Some(parts);
                    continue;
                }
                state.numbers.push((n, width));
            }
            Token::Symbol(sign @ (b'+' | b'-'))
                if (state.time.is_some() || state.offset == Some(0.0))
                    && matches!(tokens.get(index + 1), Some(Token::Number(..))) =>
            {
                let Some(Token::Number(v, width)) = tokens.get(index + 1) else {
                    return None;
                };
                let mut minutes = if *width <= 2 {
                    v * 60.0
                } else {
                    (v / 100.0).floor() * 60.0 + v % 100.0
                };
                index += 2;
                if *width <= 2
                    && tokens.get(index) == Some(&Token::Symbol(b':'))
                    && let Some(Token::Number(m, _)) = tokens.get(index + 1)
                {
                    minutes += m;
                    index += 2;
                }
                state.offset = Some(if sign == b'-' { -minutes } else { minutes });
                continue;
            }
            Token::Symbol(_) => {}
            Token::Word(word) => {
                let lower = word.to_ascii_lowercase();
                let prefix = lower.get(..3).unwrap_or(&lower);
                if lower == "am" || lower == "pm" {
                    state.pm = Some(lower == "pm");
                } else if UTC_WORDS.contains(&lower.as_str()) {
                    state.offset = Some(0.0);
                } else if let Some(m) = MONTHS.iter().position(|m| *m == prefix) {
                    state.month = Some(m as f64 + 1.0);
                } else if !WEEKDAYS.contains(&prefix) && !state.numbers.is_empty() {
                    return None;
                }
            }
        }
        index += 1;
    }

    let (year, month, day) = match (state.month, state.numbers.as_slice()) {
        (Some(month), [(a, aw), (b, _)]) if *a > 31.0 || *aw > 2 => (*a, month, *b),
        (Some(month), [(a, _), (b, bw)]) => (widen(*b, *bw), month, *a),
        (None, [(a, aw), (b, _), (c, _)]) if *a > 31.0 || *aw > 2 => (*a, *b, *c),
        (None, [(a, _), (b, _), (c, cw)]) => (widen(*c, *cw), *a, *b),
        _ => return None,
    };
    let [mut hour, minute, second, milli] = state.time.unwrap_or_default();
    match state.pm {
        Some(true) if hour < 12.0 => hour += 12.0,
        Some(false) if hour == 12.0 => hour = 0.0,
        _ => {}
    }
    let offset = state.offset.unwrap_or(0.0) * MS_PER_MINUTE;
    compose(
        year,
        month,
        day,
        time_ms(hour, minute, second, milli)?,
        offset,
    )
}

fn widen(year: f64, width: usize) -> f64 {
    match year {
        y if width <= 2 && y < CENTURY_PIVOT => y + 2000.0,
        y if width <= 2 && y < 100.0 => y + 1900.0,
        y => y,
    }
}

#[cfg(test)]
mod tests {
    use super::date_parse;

    #[test]
    fn given_cookie_dates_when_parsed_then_epoch_ms_match_v8() {
        let cases = [
            ("Wed, 21 Oct 2015 07:28:00 GMT", 1_445_412_480_000.0),
            ("Wednesday, 21-Oct-15 07:28:00 GMT", 1_445_412_480_000.0),
            ("Wed Oct 21 07:28:00 2015 GMT", 1_445_412_480_000.0),
            ("Thu, 01 Jan 1970 00:00:00 GMT", 0.0),
            ("2015-10-21T07:28:00Z", 1_445_412_480_000.0),
            ("2015-10-21", 1_445_385_600_000.0),
            ("Wed, 21 Oct 2015 09:28:00 +0200", 1_445_412_480_000.0),
        ];
        for (text, want) in cases {
            assert_eq!(date_parse(text), Some(want), "{text}");
        }
        assert_eq!(date_parse("not a date"), None);
        assert_eq!(date_parse(""), None);
    }
}
