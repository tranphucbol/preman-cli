//! Port of `scripts/audit.ts`: every rule a converted theme must hold, stated as the sentence the
//! generator prints when it does not. An empty list is a theme that ships.

use crate::color::{Rgb, contrast, luminance, ratio, rgb, target};
use crate::oklab::perceptual_distance;
use crate::theme::{BRAND_TOKENS, SYNTAX_TOKENS, Theme, Variant};

pub const SURFACE_MIN_STEP: f64 = 1.04;
pub const SELECTED_TOLERANCE: f64 = 1.15;
pub const METHOD_MIN_DISTANCE: f64 = 0.08;
pub const TEMPLATE_MIN_DISTANCE: f64 = 0.1;
const TEMPLATE_NEIGHBOURS: [&str; 3] = ["string", "number", "property"];
const SURFACE_TOKENS: [&str; 5] = ["canvas", "panel", "control", "hover", "selected"];
const LADDER_TOKENS: [&str; 4] = ["canvas", "panel", "control", "hover"];
const METHOD_TOKENS: [&str; 8] = [
    "method-get",
    "method-post",
    "method-put",
    "method-patch",
    "method-delete",
    "method-grpc",
    "method-kafka",
    "method-sql",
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

    for token in BRAND_TOKENS {
        for surface in SURFACE_TOKENS {
            let measured = contrast(colour(token), colour(surface));
            if measured < target::BRAND {
                violations.push(format!(
                    "{token} is {} on {surface}, below {}",
                    ratio(measured),
                    ratio(target::BRAND)
                ));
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

/// What the flow canvas needs of a theme: a card that reads as its own surface on the ground, an
/// edge that shows, dots that stay behind everything, and text and verbs readable on the card.
pub mod flow {
    pub const NODE_ON_GROUND: f64 = 1.08;
    pub const HEAD_ON_NODE: f64 = 1.08;
    /// The band's hover has to show as a step of its own, not a repaint of the band.
    pub const HOVER_ON_HEAD: f64 = 1.06;
    pub const BORDER_ON_NODE: f64 = 1.3;
    pub const DOT_ON_GROUND: (f64, f64) = (1.1, 1.5);
    pub const INK_ON_NODE: f64 = 7.0;
    pub const INK_DIM_ON_NODE: f64 = 4.5;
    pub const METHOD_ON_NODE: f64 = 3.0;
    /// A port's handle on the ground it sits half over, and the mark of a port that carried a
    /// packet on the card: both are what a reader looks for, so both hold the non-text minimum.
    pub const HANDLE_ON_GROUND: f64 = 3.0;
    pub const DATA_ON_NODE: f64 = 3.0;
    /// A wire runs over the ground, between cards: it has to read as a line, if a quiet one.
    pub const WIRE_ON_GROUND: f64 = 2.5;
    /// A card's edge where it meets the ground, as against the card it closes.
    pub const BORDER_ON_GROUND: f64 = 1.3;
}

/// Every rule `flow` states, as the sentence a failing theme prints. Part of what ships a theme;
/// kept apart from `audit_theme`, whose sentences the TypeScript generator printed too.
pub fn audit_flow(theme: &Theme) -> Vec<String> {
    let colour = |token: &str| rgb(theme.color(token).unwrap_or_default());
    let mut violations = Vec::new();
    let mut at_least = |fore: &str, back: &str, goal: f64| {
        let measured = contrast(colour(fore), colour(back));
        if measured < goal {
            violations.push(format!(
                "{fore} is {} on {back}, below {}",
                ratio(measured),
                ratio(goal)
            ));
        }
    };
    at_least("node", "flow-ground", flow::NODE_ON_GROUND);
    at_least("node-border", "node", flow::BORDER_ON_NODE);
    at_least("ink", "node", flow::INK_ON_NODE);
    at_least("ink-dim", "node", flow::INK_DIM_ON_NODE);
    at_least("node-head", "node", flow::HEAD_ON_NODE);
    at_least("ink", "node-head", flow::INK_ON_NODE);
    at_least("ink-dim", "node-head", flow::INK_DIM_ON_NODE);
    at_least("node-head-hover", "node-head", flow::HOVER_ON_HEAD);
    at_least("ink", "node-head-hover", flow::INK_ON_NODE);
    at_least("ink-dim", "node-head-hover", flow::INK_DIM_ON_NODE);
    at_least("ink", "node-well", flow::INK_ON_NODE);
    at_least("ink-dim", "node-well", flow::INK_DIM_ON_NODE);
    at_least("flow-handle", "flow-ground", flow::HANDLE_ON_GROUND);
    at_least("wire", "flow-ground", flow::WIRE_ON_GROUND);
    at_least("node-border", "flow-ground", flow::BORDER_ON_GROUND);
    at_least("flow-data", "node", flow::DATA_ON_NODE);
    for token in METHOD_TOKENS {
        at_least(token, "node", flow::METHOD_ON_NODE);
        at_least(token, "node-head", flow::METHOD_ON_NODE);
        at_least(token, "node-well", flow::METHOD_ON_NODE);
    }
    let dot = contrast(colour("flow-dot"), colour("flow-ground"));
    let (low, high) = flow::DOT_ON_GROUND;
    if !(low..=high).contains(&dot) {
        violations.push(format!(
            "flow-dot is {} on flow-ground, outside {} to {}",
            ratio(dot),
            ratio(low),
            ratio(high)
        ));
    }
    violations
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::FLOW_TOKENS;
    use crate::themes::{preman_dark, themes};
    use std::borrow::Cow;

    #[test]
    fn given_every_bundled_theme_when_its_flow_canvas_is_audited_then_it_ships() {
        let failing: Vec<String> = themes()
            .flat_map(|theme| audit_flow(theme).into_iter().map(move |v| format!("{}: {v}", theme.id)))
            .collect();
        assert!(failing.is_empty(), "{}", failing.join("\n"));
    }

    #[test]
    fn given_every_bundled_theme_when_its_card_header_is_measured_then_it_stands_off_the_body_and_its_text_reads() {
        for theme in themes() {
            let colour = |token: &str| rgb(theme.color(token).unwrap_or_default());
            let head = colour("node-head");
            let on_body = contrast(head, colour("node"));
            assert!(
                on_body >= flow::HEAD_ON_NODE,
                "{}: node-head {on_body:.2} on node",
                theme.id
            );
            let ink = contrast(colour("ink"), head);
            assert!(ink >= flow::INK_ON_NODE, "{}: ink {ink:.2} on node-head", theme.id);
            let dim = contrast(colour("ink-dim"), head);
            assert!(
                dim >= flow::INK_DIM_ON_NODE,
                "{}: ink-dim {dim:.2} on node-head",
                theme.id
            );
            let hover = contrast(colour("node-head-hover"), head);
            assert!(
                hover >= flow::HOVER_ON_HEAD,
                "{}: node-head-hover {hover:.2} on node-head",
                theme.id
            );
        }
    }

    #[test]
    fn given_every_bundled_theme_when_its_handles_and_data_marks_are_measured_then_they_show() {
        for theme in themes() {
            let colour = |token: &str| rgb(theme.color(token).unwrap_or_default());
            let handle = contrast(colour("flow-handle"), colour("flow-ground"));
            assert!(
                handle >= flow::HANDLE_ON_GROUND,
                "{}: flow-handle {handle:.2} on flow-ground",
                theme.id
            );
            let data = contrast(colour("flow-data"), colour("node"));
            assert!(data >= flow::DATA_ON_NODE, "{}: flow-data {data:.2} on node", theme.id);
        }
    }

    #[test]
    fn given_a_card_the_colour_of_its_ground_when_audited_then_it_says_so() {
        let mut theme = preman_dark().clone();
        let node = FLOW_TOKENS
            .iter()
            .position(|token| *token == "node")
            .unwrap_or_default();
        theme.flow[node] = theme.flow[0].clone();
        assert!(
            audit_flow(&theme).contains(&"node is 1.00:1 on flow-ground, below 1.08:1".to_owned()),
            "{:?}",
            audit_flow(&theme)
        );
    }

    #[test]
    fn given_preman_dark_when_audited_then_it_ships() {
        assert_eq!(audit_theme(preman_dark()), Vec::<String>::new());
    }

    #[test]
    fn given_a_kafka_verb_equal_to_post_when_audited_then_it_says_so() {
        let mut theme = preman_dark().clone();
        theme.verbs[0] = Cow::Borrowed("#f0c674");
        let violations = audit_theme(&theme);
        assert!(
            violations.contains(&"method-post and method-kafka are 0.0000 apart in OKLab".to_owned()),
            "{violations:?}"
        );
    }

    #[test]
    fn given_a_brand_as_dark_as_its_logo_when_audited_then_it_says_so() {
        let mut theme = preman_dark().clone();
        theme.brands[4] = Cow::Borrowed("#003b57");
        let violations = audit_theme(&theme);
        assert!(
            violations
                .iter()
                .any(|v| v.starts_with("brand-sqlite is ") && v.ends_with(" on canvas, below 3.00:1")),
            "{violations:?}"
        );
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
