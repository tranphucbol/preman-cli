//! `long@5` as protobufjs uses it: 64-bit values as two's complement bits.

const TWO_63: f64 = 9_223_372_036_854_775_808.0;
const TWO_64: f64 = 18_446_744_073_709_551_616.0;
const CHUNK: usize = 8;

/// `Long.fromNumber(value, unsigned)`.
pub fn from_number(value: f64, unsigned: bool) -> u64 {
    if value.is_nan() {
        return 0;
    }
    if unsigned {
        if value < 0.0 {
            return 0;
        }
        if value >= TWO_64 {
            return u64::MAX;
        }
        // INFALLIBLE: 0 <= value < 2^64, so the truncation fits.
        return value.trunc() as u64;
    }
    if value <= -TWO_63 {
        return i64::MIN.cast_unsigned();
    }
    if value + 1.0 >= TWO_63 {
        return i64::MAX.cast_unsigned();
    }
    if value < 0.0 {
        return from_number(-value, false).wrapping_neg();
    }
    // INFALLIBLE: 0 <= value < 2^63.
    value.trunc() as u64
}

/// `Long.fromString(text, unsigned)`, radix 10: `Err` carries the `Error` message. The bits do
/// not depend on `unsigned`; only how they print later does.
pub fn from_string(text: &str, _unsigned: bool) -> Result<u64, String> {
    let units: Vec<u16> = text.encode_utf16().collect();
    from_units(&units)
}

fn from_units(units: &[u16]) -> Result<u64, String> {
    if units.is_empty() {
        return Err("empty string".to_string());
    }
    let text = String::from_utf16_lossy(units);
    if matches!(
        text.as_str(),
        "NaN" | "Infinity" | "+Infinity" | "-Infinity"
    ) {
        return Ok(0);
    }
    match units.iter().position(|&u| u == u16::from(b'-')) {
        Some(0) => return Ok(from_units(&units[1..])?.wrapping_neg()),
        Some(_) => return Err("interior hyphen".to_string()),
        None => {}
    }
    let mut result: u64 = 0;
    for chunk in units.chunks(CHUNK) {
        let value = parse_int(&String::from_utf16_lossy(chunk));
        // INFALLIBLE: a chunk has at most 8 units.
        let power = 10u64.pow(chunk.len() as u32);
        result = result
            .wrapping_mul(power)
            .wrapping_add(from_number(value, false));
    }
    Ok(result)
}

/// `parseInt(text, 10)`.
fn parse_int(text: &str) -> f64 {
    let s = text.trim_start_matches(crate::jsval::is_js_space);
    let (sign, digits) = match s.as_bytes().first() {
        Some(b'-') => (-1.0, &s[1..]),
        Some(b'+') => (1.0, &s[1..]),
        _ => (1.0, s),
    };
    let end = digits
        .bytes()
        .position(|b| !b.is_ascii_digit())
        .unwrap_or(digits.len());
    if end == 0 {
        return f64::NAN;
    }
    sign * digits[..end].parse::<f64>().unwrap_or(f64::NAN)
}

/// `Long.prototype.toString()`.
pub fn to_string(bits: u64, unsigned: bool) -> String {
    if unsigned {
        bits.to_string()
    } else {
        bits.cast_signed().to_string()
    }
}

/// `LongBits.fromNumber`: what `Writer.int32` writes for a negative number.
pub fn bits_from_number(value: f64) -> u64 {
    if value == 0.0 || value.is_nan() {
        return 0;
    }
    let negative = value < 0.0;
    let magnitude = value.abs();
    let lo = crate::jsval::to_uint32(magnitude);
    let hi = crate::jsval::to_uint32((magnitude - f64::from(lo)) / 4_294_967_296.0);
    let bits = (u64::from(hi) << 32) | u64::from(lo);
    if negative { bits.wrapping_neg() } else { bits }
}

/// `LongBits.zzEncode`.
pub fn zigzag(bits: u64) -> u64 {
    let n = bits.cast_signed();
    ((n << 1) ^ (n >> 63)).cast_unsigned()
}

/// `LongBits.zzDecode`.
pub fn unzigzag(bits: u64) -> u64 {
    (bits >> 1) ^ (bits & 1).wrapping_neg()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_string_wraps_like_long() {
        assert_eq!(from_string("123", false), Ok(123));
        assert_eq!(from_string("-1", true), Ok(u64::MAX));
        assert_eq!(from_string("18446744073709551617", false), Ok(1));
        assert_eq!(
            from_string("1-2", false),
            Err("interior hyphen".to_string())
        );
        assert_eq!(from_string("", false), Err("empty string".to_string()));
        assert_eq!(from_string("abc", false), Ok(0));
        assert_eq!(from_string("12x45", false), Ok(12));
    }

    #[test]
    fn from_number_saturates() {
        assert_eq!(from_number(-1.0, true), 0);
        assert_eq!(from_number(1e30, false), i64::MAX.cast_unsigned());
        assert_eq!(from_number(-2.7, false), (-2i64).cast_unsigned());
    }
}
