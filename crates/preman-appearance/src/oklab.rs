//! OKLab and OKLCh, as `scripts/generate-themes.ts` computes them: the space the method colours and
//! the template colour are kept apart in.

use crate::color::{Rgb, clamp_channel, to_linear};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lab {
    pub l: f64,
    pub a: f64,
    pub b: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lch {
    pub l: f64,
    pub c: f64,
    pub h: f64,
}

type Matrix = [[f64; 3]; 3];

const TO_CONE: Matrix = [
    [0.412_221_470_8, 0.536_332_536_3, 0.051_445_992_9],
    [0.211_903_498_2, 0.680_699_545_1, 0.107_396_956_6],
    [0.088_302_461_9, 0.281_718_837_6, 0.629_978_700_5],
];
const TO_LAB: Matrix = [
    [0.210_454_255_3, 0.793_617_785, -0.004_072_046_8],
    [1.977_998_495_1, -2.428_592_205, 0.450_593_709_9],
    [0.025_904_037_1, 0.782_771_766_2, -0.808_675_766],
];
const INV_CONE: Matrix = [
    [1.0, 0.396_337_777_4, 0.215_803_757_3],
    [1.0, -0.105_561_345_8, -0.063_854_172_8],
    [1.0, -0.089_484_177_5, -1.291_485_548],
];
const INV_LINEAR: Matrix = [
    [4.076_741_662_1, -3.307_711_591_3, 0.230_969_929_2],
    [-1.268_438_004_6, 2.609_757_401_1, -0.341_319_396_5],
    [-0.004_196_086_3, -0.703_418_614_7, 1.707_614_701],
];

const CHANNEL_MAX: f64 = 255.0;
const SRGB_KNEE: f64 = 0.04045;
const SRGB_LINEAR_SLOPE: f64 = 12.92;
const SRGB_SCALE: f64 = 1.055;
const SRGB_OFFSET: f64 = 0.055;
const SRGB_GAMMA: f64 = 2.4;
const CUBE: f64 = 3.0;

/// Left to right, the order JavaScript's `a * x + b * y + c * z` adds in.
fn dot(row: [f64; 3], v: [f64; 3]) -> f64 {
    row[0] * v[0] + row[1] * v[1] + row[2] * v[2]
}

pub fn oklab(colour: Rgb) -> Lab {
    let linear = [to_linear(colour.r), to_linear(colour.g), to_linear(colour.b)];
    let cone = TO_CONE.map(|row| libm::cbrt(dot(row, linear)));
    let [l, a, b] = TO_LAB.map(|row| dot(row, cone));
    Lab { l, a, b }
}

fn from_linear(channel: f64) -> f64 {
    let encoded = if channel <= SRGB_KNEE / SRGB_LINEAR_SLOPE {
        channel * SRGB_LINEAR_SLOPE
    } else {
        SRGB_SCALE * libm::pow(channel, 1.0 / SRGB_GAMMA) - SRGB_OFFSET
    };
    clamp_channel(encoded * CHANNEL_MAX)
}

/// Back to sRGB, clamped and rounded to whole channels as the TypeScript does.
pub fn from_oklab(lab: Lab) -> Rgb {
    let v = [lab.l, lab.a, lab.b];
    let cone = INV_CONE.map(|row| libm::pow(dot(row, v), CUBE));
    let [r, g, b] = INV_LINEAR.map(|row| from_linear(dot(row, cone)));
    Rgb { r, g, b }
}

pub fn oklch(colour: Rgb) -> Lch {
    let lab = oklab(colour);
    Lch {
        l: lab.l,
        c: js_hypot(&[lab.a, lab.b]),
        h: libm::atan2(lab.b, lab.a),
    }
}

pub fn from_oklch(lch: Lch) -> Rgb {
    from_oklab(Lab {
        l: lch.l,
        a: lch.c * libm::cos(lch.h),
        b: lch.c * libm::sin(lch.h),
    })
}

pub fn perceptual_distance(a: Rgb, b: Rgb) -> f64 {
    let (x, y) = (oklab(a), oklab(b));
    js_hypot(&[x.l - y.l, x.a - y.a, x.b - y.b])
}

/// V8's `Math.hypot`: scale by the largest magnitude, then a compensated sum of squares.
pub fn js_hypot(values: &[f64]) -> f64 {
    let max = values.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
    if max == 0.0 {
        return 0.0;
    }
    let (mut sum, mut compensation) = (0.0_f64, 0.0_f64);
    for value in values {
        let scaled = value.abs() / max;
        let summand = scaled * scaled - compensation;
        let preliminary = sum + summand;
        compensation = (preliminary - sum) - summand;
        sum = preliminary;
    }
    sum.sqrt() * max
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::{WHITE, rgb};

    #[test]
    fn given_white_when_converted_then_lightness_is_one() {
        let lab = oklab(WHITE);
        assert!((lab.l - 1.0).abs() < 1e-6);
        assert!(lab.a.abs() < 1e-6 && lab.b.abs() < 1e-6);
    }

    #[test]
    fn given_a_colour_when_round_tripped_then_channels_survive() {
        let colour = rgb("#7c9cff");
        assert_eq!(from_oklch(oklch(colour)), colour);
    }

    #[test]
    fn given_three_four_when_hypot_then_five() {
        assert_eq!(js_hypot(&[3.0, 4.0]), 5.0);
        assert_eq!(js_hypot(&[0.0, 0.0]), 0.0);
    }
}
