//! Port of `scripts/audit.ts`: every rule a converted theme must hold, stated as the sentence the
//! generator prints when it does not. An empty list is a theme that ships.

use crate::color::{Rgb, contrast, luminance, ratio, rgb, target};
use crate::oklab::perceptual_distance;
use crate::theme::{SYNTAX_TOKENS, Theme, Variant};

pub const SURFACE_MIN_STEP: f64 = 1.04;
pub const SELECTED_TOLERANCE: f64 = 1.15;
pub const METHOD_MIN_DISTANCE: f64 = 0.08;
pub const TEMPLATE_MIN_DISTANCE: f64 = 0.1;
const TEMPLATE_NEIGHBOURS: [&str; 3] = ["string", "number", "property"];
const SURFACE_TOKENS: [&str; 5] = ["canvas", "panel", "control", "hover", "selected"];
const LADDER_TOKENS: [&str; 4] = ["canvas", "panel", "control", "hover"];
const METHOD_TOKENS: [&str; 6] = [
    "method-get",
    "method-post",
    "method-put",
    "method-patch",
    "method-delete",
    "method-grpc",
];
const ON_SURFACES: [&str; 2] = ["canvas", "panel"];
/// The order the generator inserts syntax tokens in, which is the order the TypeScript audits them.
const AUDIT_ORDER_TAIL: [&str; 4] = ["invalid", "heading", "link", "template"];

pub fn audit_theme(theme: &Theme) -> Vec<String> {
    let colour = |token: &str| rgb(theme.color(token).unwrap_or_default());
    let mut violations = Vec::new();
    let lighter = theme.variant == Variant::Dark;

    let tiers = [
        ("ink", target::INK),
        ("ink-dim", target::INK_DIM),
        ("ink-faint", target::INK_FAINT),
        ("glyph", target::GLYPH),
    ];
    for (token, goal) in tiers {
        for surface in SURFACE_TOKENS {
            let measured = contrast(colour(token), colour(surface));
            if measured < goal {
                violations.push(format!(
                    "{token} is {} on {surface}, below {}",
                    ratio(measured),
                    ratio(goal)
                ));
            }
        }
    }

    for pair in LADDER_TOKENS.windows(2) {
        let (previous, current) = (colour(pair[0]), colour(pair[1]));
        let rose = luminance(current) > luminance(previous);
        if rose != lighter {
            violations.push(format!("{} does not continue the ladder away from the ink", pair[1]));
        } else if contrast(previous, current) < SURFACE_MIN_STEP {
            violations.push(format!(
                "{} is {} from {}, below {}",
                pair[1],
                ratio(contrast(previous, current)),
                pair[0],
                ratio(SURFACE_MIN_STEP)
            ));
        }
    }

    let selected_step = contrast(colour("selected"), colour("hover"));
    if selected_step > SELECTED_TOLERANCE {
        violations.push(format!(
            "selected is {} from hover, so it is a lighter grey rather than a tint",
            ratio(selected_step)
        ));
    }

    for token in METHOD_TOKENS {
        for surface in ON_SURFACES {
            let measured = contrast(colour(token), colour(surface));
            if measured < target::METHOD {
                violations.push(format!(
                    "{token} is {} on {surface}, below {}",
                    ratio(measured),
                    ratio(target::METHOD)
                ));
            }
        }
    }
    for (first, left) in METHOD_TOKENS.iter().enumerate() {
        for right in &METHOD_TOKENS[first + 1..] {
            let distance = perceptual_distance(colour(left), colour(right));
            if distance < METHOD_MIN_DISTANCE {
                violations.push(format!("{left} and {right} are {distance:.4} apart in OKLab"));
            }
        }
    }

    for surface in ON_SURFACES {
        let measured = contrast(colour("accent"), colour(surface));
        if measured < target::ACCENT_FILL {
            violations.push(format!(
                "accent is {} on {surface}, below {}",
                ratio(measured),
                ratio(target::ACCENT_FILL)
            ));
        }
    }
    let on_accent = contrast(colour("canvas"), colour("accent"));
    if on_accent < target::ACCENT_FOREGROUND {
        violations.push(format!(
            "canvas is {} on accent, below {}",
            ratio(on_accent),
            ratio(target::ACCENT_FOREGROUND)
        ));
    }

    let syntax = |token: &str| -> Rgb { rgb(theme.syntax_color(token).unwrap_or_default()) };
    for neighbour in TEMPLATE_NEIGHBOURS {
        let distance = perceptual_distance(syntax("template"), syntax(neighbour));
        if distance < TEMPLATE_MIN_DISTANCE {
            violations.push(format!("template and {neighbour} are {distance:.4} apart in OKLab"));
        }
    }

    let in_order = SYNTAX_TOKENS
        .iter()
        .filter(|t| !AUDIT_ORDER_TAIL.contains(t))
        .chain(AUDIT_ORDER_TAIL.iter());
    for token in in_order {
        for surface in ON_SURFACES {
            let measured = contrast(syntax(token), colour(surface));
            if measured < target::METHOD {
                violations.push(format!(
                    "syntax-{token} is {} on {surface}, below {}",
                    ratio(measured),
                    ratio(target::METHOD)
                ));
            }
        }
    }
    violations
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::themes::preman_dark;
    use std::borrow::Cow;

    #[test]
    fn given_preman_dark_when_audited_then_it_ships() {
        assert_eq!(audit_theme(preman_dark()), Vec::<String>::new());
    }

    #[test]
    fn given_a_template_equal_to_string_when_audited_then_it_says_so() {
        let mut theme = preman_dark().clone();
        let template = SYNTAX_TOKENS.iter().position(|t| *t == "template").unwrap_or_default();
        theme.syntax[template] = Cow::Borrowed("#6fd49b");
        let violations = audit_theme(&theme);
        assert!(
            violations.contains(&"template and string are 0.0000 apart in OKLab".to_owned()),
            "{violations:?}"
        );
    }
}
