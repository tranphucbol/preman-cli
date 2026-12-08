//! What the Data blocks share: one output, `value`, and for the blocks that hold their own value,
//! a node that sends it once when the run starts.

use std::borrow::Cow;

use futures::future::LocalBoxFuture;
use serde_json::Value;

use crate::engine::{Inputs, NodeCtx, NodeError, Ports};
use crate::kind::{CompiledNode, KindDescriptor, PortRole, PortSpec, ValueShape, text};

/// The output of every Data block that makes a value, as Postman names String's.
pub(crate) const VALUE: &str = "value";

pub(crate) const fn value_port(label: &'static str, shape: ValueShape) -> PortSpec {
    PortSpec {
        id: text(VALUE),
        label: text(label),
        role: PortRole::Data,
        required: false,
        shape,
    }
}

pub(crate) const fn data_port(id: &'static str, label: &'static str, required: bool) -> PortSpec {
    PortSpec {
        id: text(id),
        label: text(label),
        role: PortRole::Data,
        required,
        shape: ValueShape::Any,
    }
}

pub(crate) const NO_PORTS: Cow<'static, [PortSpec]> = Cow::Borrowed(&[]);

/// A block with nothing to wait for: it fires once, as the run starts, and sends what `make`
/// gives on `value`.
pub(crate) struct Constant {
    pub(crate) descriptor: &'static KindDescriptor,
    pub(crate) make: Box<dyn Fn() -> Value + Send + Sync>,
}

impl Constant {
    pub(crate) fn of(descriptor: &'static KindDescriptor, value: Value) -> Self {
        Self {
            descriptor,
            make: Box::new(move || value.clone()),
        }
    }
}

impl CompiledNode for Constant {
    fn ports(&self) -> Ports {
        Ports::of(self.descriptor)
    }

    fn fire<'a>(
        &'a self,
        ctx: &'a NodeCtx,
        _inputs: Inputs,
    ) -> LocalBoxFuture<'a, Result<(), NodeError>> {
        Box::pin(async move {
            ctx.emit(VALUE, (self.make)());
            Ok(())
        })
    }
}

const MS_PER_DAY: i64 = 86_400_000;
const MS_PER_HOUR: i64 = 3_600_000;
const MS_PER_MINUTE: i64 = 60_000;
const MS_PER_SECOND: i64 = 1_000;

/// Milliseconds since 1970-01-01 UTC for `YYYY-MM-DD`, at midnight, or for
/// `YYYY-MM-DDTHH:MM[:SS[.mmm]][Z]`, read as UTC: what Postman's date blocks send.
pub(crate) fn utc_millis(text: &str) -> Option<i64> {
    let text = text.trim();
    let text = text.strip_suffix('Z').unwrap_or(text);
    let (day, time) = match text.split_once(['T', ' ']) {
        Some((day, time)) => (day, Some(time)),
        None => (text, None),
    };
    let mut parts = day.splitn(3, '-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: i64 = parts.next()?.parse().ok()?;
    let date: i64 = parts.next()?.parse().ok()?;
    if !(1..=12).contains(&month) || date < 1 || date > days_in_month(year, month) {
        return None;
    }
    let mut ms = days_from_civil(year, month, date) * MS_PER_DAY;
    if let Some(time) = time {
        let mut parts = time.splitn(3, ':');
        let hours: i64 = parts.next()?.parse().ok()?;
        let minutes: i64 = parts.next()?.parse().ok()?;
        let seconds: f64 = parts.next().map_or(Ok(0.0), str::parse).ok()?;
        if !(0..24).contains(&hours)
            || !(0..60).contains(&minutes)
            || !(0.0..60.0).contains(&seconds)
        {
            return None;
        }
        ms += hours * MS_PER_HOUR
            + minutes * MS_PER_MINUTE
            + (seconds * MS_PER_SECOND as f64).round() as i64;
    }
    Some(ms)
}

fn is_leap(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if is_leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's `days_from_civil`).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let of_cycle = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    era * 146_097 + of_cycle - 719_468
}

#[cfg(test)]
mod unit {
    use super::utc_millis;

    #[test]
    fn given_days_and_moments_when_read_then_they_are_utc_milliseconds() {
        assert_eq!(utc_millis("1970-01-01"), Some(0));
        assert_eq!(utc_millis("2026-12-07"), Some(1_796_601_600_000));
        assert_eq!(utc_millis("2026-12-07T09:30"), Some(1_796_635_800_000));
        assert_eq!(
            utc_millis("2026-12-07T09:30:15.5Z"),
            Some(1_796_635_815_500)
        );
        assert_eq!(utc_millis("2024-02-29"), Some(1_709_164_800_000));
        assert_eq!(utc_millis("2023-02-29"), None);
        assert_eq!(utc_millis("2026-13-01"), None);
        assert_eq!(utc_millis("yesterday"), None);
    }
}
