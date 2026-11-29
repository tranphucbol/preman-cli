//! Port of `renderer/appearance/islands.ts`: the frame the islands float on, derived from a theme
//! so every one of the 43 gets a frame that still reads.

use crate::color::{BLACK, Rgb, WHITE, contrast, mix, parse_color, rgb, target, to_hex};
use crate::theme::{Theme, Variant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WindowStyle {
    Islands,
    Classic,
}

impl WindowStyle {
    pub const ALL: [WindowStyle; 2] = [WindowStyle::Islands, WindowStyle::Classic];

    pub const fn as_str(self) -> &'static str {
        match self {
            WindowStyle::Islands => "islands",
            WindowStyle::Classic => "classic",
        }
    }

    /// An unknown style is islands, the default.
    pub fn parse(name: &str) -> WindowStyle {
        WindowStyle::ALL
            .into_iter()
            .find(|s| s.as_str() == name)
            .unwrap_or(WindowStyle::Islands)
    }
}

pub const ISLAND_MIN_CONTRAST: f64 = 1.2;
const MIX_STEPS: u32 = 100;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameColors {
    pub frame: String,
    pub frame_raised: String,
    pub island_edge: String,
}

/// Walks `start` toward `toward` one hundredth at a time until it holds `ratio` against `against`,
/// stopping at the last step that stays readable.
fn step_away(start: Rgb, against: Rgb, toward: Rgb, ratio: f64, readable: &dyn Fn(Rgb) -> bool) -> Rgb {
    let mut reached = start;
    for step in 0..=MIX_STEPS {
        let candidate = snap(mix(start, toward, f64::from(step) / f64::from(MIX_STEPS)));
        if step > 0 && !readable(candidate) {
            return reached;
        }
        reached = candidate;
        if contrast(candidate, against) >= ratio {
            return candidate;
        }
    }
    reached
}

/// Rounds to whole channels, as the TypeScript's `parseColor(toHex(...))` does.
fn snap(colour: Rgb) -> Rgb {
    parse_color(&to_hex(colour)).map(|c| c.rgb).unwrap_or(colour)
}

pub fn frame_colors(theme: &Theme) -> FrameColors {
    let color = |token: &str| rgb(theme.color(token).unwrap_or_default());
    let (canvas, panel, hover) = (color("canvas"), color("panel"), color("hover"));
    let (ink, ink_dim) = (color("ink"), color("ink-dim"));
    let toward = if theme.variant == Variant::Dark { WHITE } else { BLACK };
    let readable =
        move |surface: Rgb| contrast(ink, surface) >= target::INK && contrast(ink_dim, surface) >= target::INK_DIM;
    let frame = step_away(panel, canvas, toward, ISLAND_MIN_CONTRAST, &readable);
    let raised_step = contrast(hover, panel);
    let away = step_away(frame, frame, toward, raised_step, &readable);
    let frame_raised = if contrast(away, frame) >= raised_step {
        away
    } else {
        step_away(frame, frame, canvas, raised_step, &readable)
    };
    let island_edge = if contrast(frame, canvas) >= ISLAND_MIN_CONTRAST {
        theme.color("canvas")
    } else {
        theme.color("line")
    };
    FrameColors {
        frame: to_hex(frame),
        frame_raised: to_hex(frame_raised),
        island_edge: island_edge.unwrap_or_default().to_owned(),
    }
}

/// What the native window paints before the page does, so a resize never flashes another colour.
pub fn window_background(theme: &Theme, style: WindowStyle) -> String {
    match style {
        WindowStyle::Islands => frame_colors(theme).frame,
        WindowStyle::Classic => theme.color("canvas").unwrap_or_default().to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::themes::preman_dark;

    #[test]
    fn given_preman_dark_when_framed_then_it_matches_the_electron_frame() {
        let frame = frame_colors(preman_dark());
        assert_eq!(frame.frame, "#20232c");
        assert_eq!(frame.frame_raised, "#101219");
        assert_eq!(frame.island_edge, "#0e1016");
    }

    #[test]
    fn given_classic_when_backgrounded_then_canvas() {
        assert_eq!(window_background(preman_dark(), WindowStyle::Classic), "#0e1016");
        assert_eq!(window_background(preman_dark(), WindowStyle::Islands), "#20232c");
    }
}
