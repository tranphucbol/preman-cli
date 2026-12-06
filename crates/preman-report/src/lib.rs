//! The Rust port of `packages/core/src/report/`: what a finished run looks like to a machine.
//!
//! `json` is the `--json` document, `junit` the JUnit XML, `xml` the writer under it and
//! `origin` the `[collection payment]` tag every reporter puts after an inherited test. The
//! values are `serde_json::Value`s written with [`stringify`], which is `JSON.stringify`: the same
//! key order and number text as the TypeScript, `{"$num": ...}` markers included.

pub mod flow;
pub mod json;
pub mod junit;
pub mod origin;
pub mod xml;

pub use flow::{to_flow_json_report, to_flow_junit_report};
pub use json::{to_group_json_report, to_json_report};
pub use junit::{RunReport, to_junit_report};
pub use origin::origin_tag;
pub use preman_protobuf::json::{parse as parse_json, stringify};
pub use xml::{XmlElement, escape_xml, render_xml};

/// `Number(x.toFixed(digits))`: the duration a report carries, three decimals at most.
pub fn fixed_number(x: f64, digits: usize) -> f64 {
    to_fixed(x, digits).parse::<f64>().unwrap_or(x)
}

/// `x.toFixed(digits)`: the nearest decimal, a tie going away from zero as in JS.
pub fn to_fixed(x: f64, digits: usize) -> String {
    if !x.is_finite() {
        return preman_protobuf::jsval::number_to_string(x);
    }
    let formatted = format!("{x:.digits$}");
    // Rust rounds an exact tie to even; JS takes the larger magnitude. A tie is exact only when
    // the value printed with every digit ends in a 5 right after the kept ones.
    let exact = format!("{x:.60}");
    let Some((_, fraction)) = exact.split_once('.') else {
        return formatted;
    };
    let tail = &fraction[digits.min(fraction.len())..];
    let is_tie = tail.starts_with('5') && tail[1..].bytes().all(|b| b == b'0');
    if !is_tie {
        return formatted;
    }
    let scale = 10f64.powi(i32::try_from(digits).unwrap_or(0));
    let away = (x.abs() * scale).floor() + 1.0;
    let signed = if x < 0.0 { -away } else { away } / scale;
    format!("{signed:.digits$}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_a_tie_when_fixed_then_it_rounds_away_from_zero_like_js() {
        assert_eq!(to_fixed(0.0625, 3), "0.063");
        assert_eq!(to_fixed(2.5, 0), "3");
        assert_eq!(to_fixed(1.005, 2), "1.00");
        assert_eq!(to_fixed(12.3456, 3), "12.346");
        assert_eq!(to_fixed(-0.5, 0), "-1");
        assert_eq!(fixed_number(12.0004, 3), 12.0);
    }
}
