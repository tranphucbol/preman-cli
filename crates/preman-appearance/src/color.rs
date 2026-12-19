//! Port of `renderer/appearance/contrast.ts`: hex parsing, WCAG luminance and contrast, and the
//! targets every theme is held to.

/// An sRGB colour with channels on 0..=255, unrounded.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgb {
    pub r: f64,
    pub g: f64,
    pub b: f64,
}

/// A parsed `#rrggbbaa` value; `a` is 0..=1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub rgb: Rgb,
    pub a: f64,
}

pub const BLACK: Rgb = Rgb { r: 0.0, g: 0.0, b: 0.0 };
pub const WHITE: Rgb = Rgb {
    r: 255.0,
    g: 255.0,
    b: 255.0,
};

/// Veiling glare added to both luminances in the WCAG ratio.
pub const FLARE: f64 = 0.05;

/// The ratio each foreground tier must hold on every surface it is drawn on.
pub mod target {
    pub const INK: f64 = 10.8;
    pub const INK_DIM: f64 = 6.7;
    pub const INK_FAINT: f64 = 4.6;
    pub const GLYPH: f64 = 3.3;
    pub const METHOD: f64 = 4.5;
    /// A database's logo: WCAG's floor for a glyph that carries meaning (1.4.11).
    pub const BRAND: f64 = 3.0;
    pub const ACCENT_FILL: f64 = 3.0;
    pub const ACCENT_FOREGROUND: f64 = 4.5;
}

const CHANNEL_MAX: f64 = 255.0;
const SHORT_HEX: usize = 3;
const HEX: usize = 6;
const HEX_WITH_ALPHA: usize = 8;
const SRGB_KNEE: f64 = 0.04045;
const SRGB_LINEAR_SLOPE: f64 = 12.92;
const SRGB_OFFSET: f64 = 0.055;
const SRGB_GAMMA: f64 = 2.4;
const LUMA: [f64; 3] = [0.2126, 0.7152, 0.0722];

/// JavaScript's `Math.round`: halves go up, also below zero.
pub fn js_round(value: f64) -> f64 {
    let floor = value.floor();
    if value - floor >= 0.5 { floor + 1.0 } else { floor }
}

pub fn parse_color(value: &str) -> Result<Rgba, String> {
    let hex = value.strip_prefix('#').unwrap_or(value);
    let expanded: String = if hex.len() == SHORT_HEX {
        hex.chars().flat_map(|c| [c, c]).collect()
    } else {
        hex.to_owned()
    };
    let malformed = || format!("not a hex colour: {value}");
    if !(expanded.len() == HEX || expanded.len() == HEX_WITH_ALPHA) || !expanded.is_ascii() {
        return Err(malformed());
    }
    let channel = |at: usize| {
        u8::from_str_radix(&expanded[at..at + 2], 16)
            .map(f64::from)
            .map_err(|_| malformed())
    };
    let rgb = Rgb {
        r: channel(0)?,
        g: channel(2)?,
        b: channel(4)?,
    };
    let a = if expanded.len() == HEX_WITH_ALPHA {
        channel(6)? / CHANNEL_MAX
    } else {
        1.0
    };
    Ok(Rgba { rgb, a })
}

/// Parses a colour the caller already knows is valid: a token of a converted theme.
pub fn rgb(value: &str) -> Rgb {
    parse_color(value).map(|c| c.rgb).unwrap_or(BLACK)
}

pub fn clamp_channel(value: f64) -> f64 {
    js_round(value).clamp(0.0, CHANNEL_MAX)
}

pub fn to_hex(colour: Rgb) -> String {
    let byte = |v: f64| clamp_channel(v) as u8;
    format!("#{:02x}{:02x}{:02x}", byte(colour.r), byte(colour.g), byte(colour.b))
}

pub fn to_linear(channel: f64) -> f64 {
    let s = channel / CHANNEL_MAX;
    if s <= SRGB_KNEE {
        s / SRGB_LINEAR_SLOPE
    } else {
        libm::pow((s + SRGB_OFFSET) / (1.0 + SRGB_OFFSET), SRGB_GAMMA)
    }
}

pub fn luminance(colour: Rgb) -> f64 {
    LUMA[0] * to_linear(colour.r) + LUMA[1] * to_linear(colour.g) + LUMA[2] * to_linear(colour.b)
}

pub fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + FLARE) / (la.min(lb) + FLARE)
}

pub fn mix(from: Rgb, to: Rgb, amount: f64) -> Rgb {
    Rgb {
        r: from.r + (to.r - from.r) * amount,
        g: from.g + (to.g - from.g) * amount,
        b: from.b + (to.b - from.b) * amount,
    }
}

/// Composites a translucent colour over an opaque one.
pub fn flatten(over: Rgba, base: Rgb) -> Rgb {
    let a = over.a;
    Rgb {
        r: over.rgb.r * a + base.r * (1.0 - a),
        g: over.rgb.g * a + base.g * (1.0 - a),
        b: over.rgb.b * a + base.b * (1.0 - a),
    }
}

/// `ratio.toFixed(2) + ":1"`, the way the audit prints a contrast.
pub fn ratio(value: f64) -> String {
    format!("{value:.2}:1")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_short_hex_when_parsed_then_channels_double() {
        let c = parse_color("#abc").unwrap();
        assert_eq!(
            c.rgb,
            Rgb {
                r: 170.0,
                g: 187.0,
                b: 204.0
            }
        );
        assert_eq!(c.a, 1.0);
    }

    #[test]
    fn given_alpha_hex_when_parsed_then_alpha_is_a_fraction() {
        let c = parse_color("FF000080").unwrap();
        assert_eq!(c.rgb.r, 255.0);
        assert!((c.a - 128.0 / 255.0).abs() < 1e-12);
    }

    #[test]
    fn given_wrong_length_when_parsed_then_it_says_so() {
        assert_eq!(parse_color("#12345").unwrap_err(), "not a hex colour: #12345");
    }

    #[test]
    fn given_half_when_rounded_then_it_goes_up_like_javascript() {
        assert_eq!(js_round(2.5), 3.0);
        assert_eq!(js_round(-2.5), -2.0);
        assert_eq!(js_round(0.499_999_999_999_999_94), 0.0);
    }

    #[test]
    fn given_black_and_white_when_compared_then_twenty_one() {
        assert!((contrast(BLACK, WHITE) - 21.0).abs() < 1e-12);
        assert_eq!(to_hex(mix(BLACK, WHITE, 0.5)), "#808080");
    }
}
