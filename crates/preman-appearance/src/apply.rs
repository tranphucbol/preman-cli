//! Port of `renderer/appearance/apply.ts`, split in two: this module decides every custom property
//! and its value; the page (`preman-web`) is the one place that writes them onto
//! `documentElement.style`. Keeping the decision pure is what lets it be tested without a window.

use crate::density::{Density, DensityTokens};
use crate::fonts::{EDITOR_FONT_SIZE_VARIABLE, MONO_VARIABLE, SANS_VARIABLE, user_font_value};
use crate::islands::{WindowStyle, frame_colors};
use crate::theme::{BRAND_TOKENS, COLOR_TOKENS, FLOW_TOKENS, SYNTAX_TOKENS, Theme, VERB_TOKENS, Variant};

/// One custom property: `Some` sets it, `None` removes it so the stylesheet's default applies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declaration {
    pub name: String,
    pub value: Option<String>,
}

fn set(name: impl Into<String>, value: impl Into<String>) -> Declaration {
    Declaration {
        name: name.into(),
        value: Some(value.into()),
    }
}

/// JavaScript's `${n}px`: `13.5px`, `12px`.
fn px(value: f64) -> String {
    format!("{value}px")
}

pub const COLOR_SCHEME_PROPERTY: &str = "color-scheme";
/// Set while every declaration is rewritten, so no transition animates a theme change.
pub const RETHEME_ATTRIBUTE: &str = "data-retheme";

const CLASSIC_DIALOG_RADIUS_PX: f64 = 8.0;
const ISLANDS_POPOVER_RADIUS_PX: f64 = 8.0;
const CLASSIC_POPOVER_RADIUS_PX: f64 = 6.0;
const TOOLTIP_RADIUS_PX: f64 = 4.0;

struct Elevation {
    popover: &'static str,
    dialog: &'static str,
}

const fn elevation(variant: Variant) -> Elevation {
    match variant {
        Variant::Light => Elevation {
            popover: "0 4px 16px -2px rgb(0 0 0 / 0.16), 0 1px 4px rgb(0 0 0 / 0.08)",
            dialog: "0 24px 48px -12px rgb(0 0 0 / 0.3), 0 2px 8px rgb(0 0 0 / 0.08)",
        },
        Variant::Dark => Elevation {
            popover: "0 6px 20px -2px rgb(0 0 0 / 0.5), 0 1px 4px rgb(0 0 0 / 0.4)",
            dialog: "0 24px 64px -12px rgb(0 0 0 / 0.7), 0 2px 8px rgb(0 0 0 / 0.4)",
        },
    }
}

pub fn theme_declarations(theme: &Theme) -> Vec<Declaration> {
    let colors = COLOR_TOKENS
        .iter()
        .zip(&theme.colors)
        .map(|(t, v)| set(format!("--color-{t}"), v.as_ref()));
    let verbs = VERB_TOKENS
        .iter()
        .zip(&theme.verbs)
        .map(|(t, v)| set(format!("--color-{t}"), v.as_ref()));
    let brands = BRAND_TOKENS
        .iter()
        .zip(&theme.brands)
        .map(|(t, v)| set(format!("--color-{t}"), v.as_ref()));
    let flow = FLOW_TOKENS
        .iter()
        .zip(&theme.flow)
        .map(|(t, v)| set(format!("--color-{t}"), v.as_ref()));
    let syntax = SYNTAX_TOKENS
        .iter()
        .zip(&theme.syntax)
        .map(|(t, v)| set(format!("--syntax-{t}"), v.as_ref()));
    colors
        .chain(verbs)
        .chain(brands)
        .chain(flow)
        .chain(syntax)
        .chain([
            set("--shadow-float", theme.shadow_float.as_ref()),
            set("--shadow-node", theme.shadow_node.as_ref()),
            set("--shadow-node-lift", theme.shadow_node_lift.as_ref()),
            set(COLOR_SCHEME_PROPERTY, theme.variant.as_str()),
        ])
        .collect()
}

pub fn density_declarations(tokens: &DensityTokens) -> Vec<Declaration> {
    [
        ("--spacing-row", tokens.row),
        ("--spacing-control", tokens.control),
        ("--spacing-control-lg", tokens.control_large),
        ("--spacing-tab", tokens.tab),
        ("--spacing-bar", tokens.bar),
        ("--text-2xs", tokens.text_2xs),
        ("--text-xs", tokens.text_xs),
        ("--text-sm", tokens.text_sm),
    ]
    .into_iter()
    .map(|(name, value)| set(name, px(value)))
    .collect()
}

pub fn window_style_declarations(style: WindowStyle, theme: &Theme, tokens: &DensityTokens) -> Vec<Declaration> {
    let frame = frame_colors(theme);
    let islands = style == WindowStyle::Islands;
    let shadows = elevation(theme.variant);
    vec![
        set("--color-frame", frame.frame),
        set("--color-frame-raised", frame.frame_raised),
        set("--color-island-edge", frame.island_edge),
        set("--spacing-island-gap", px(tokens.island_gap)),
        set("--radius-island", px(if islands { tokens.island_radius } else { 0.0 })),
        set(
            "--radius-dialog",
            px(if islands {
                tokens.island_radius
            } else {
                CLASSIC_DIALOG_RADIUS_PX
            }),
        ),
        set(
            "--radius-popover",
            px(if islands {
                ISLANDS_POPOVER_RADIUS_PX
            } else {
                CLASSIC_POPOVER_RADIUS_PX
            }),
        ),
        set("--radius-tooltip", px(TOOLTIP_RADIUS_PX)),
        set("--shadow-popover", shadows.popover),
        set("--shadow-dialog", shadows.dialog),
    ]
}

pub fn font_declarations(mono: Option<&str>, sans: Option<&str>, editor_font_size: f64) -> Vec<Declaration> {
    vec![
        Declaration {
            name: MONO_VARIABLE.to_owned(),
            value: user_font_value(mono),
        },
        Declaration {
            name: SANS_VARIABLE.to_owned(),
            value: user_font_value(sans),
        },
        set(EDITOR_FONT_SIZE_VARIABLE, px(editor_font_size)),
    ]
}

/// The appearance half of the stored preferences.
#[derive(Clone, Debug, PartialEq)]
pub struct Appearance {
    pub density: Density,
    pub window_style: WindowStyle,
    pub editor_font_size: f64,
    pub font_mono: Option<String>,
    pub font_sans: Option<String>,
}

pub const DEFAULT_EDITOR_FONT_SIZE: f64 = 12.0;

impl Default for Appearance {
    fn default() -> Self {
        Appearance {
            density: Density::Default,
            window_style: WindowStyle::Islands,
            editor_font_size: DEFAULT_EDITOR_FONT_SIZE,
            font_mono: None,
            font_sans: None,
        }
    }
}

/// Everything `applyPreferences` writes, in the order it writes it.
pub fn preference_declarations(theme: &Theme, appearance: &Appearance) -> Vec<Declaration> {
    let tokens = appearance.density.tokens();
    let mut all = theme_declarations(theme);
    all.extend(density_declarations(&tokens));
    all.extend(window_style_declarations(appearance.window_style, theme, &tokens));
    all.extend(font_declarations(
        appearance.font_mono.as_deref(),
        appearance.font_sans.as_deref(),
        appearance.editor_font_size,
    ));
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::themes::preman_dark;

    fn value<'a>(all: &'a [Declaration], name: &str) -> Option<&'a str> {
        all.iter().find(|d| d.name == name).and_then(|d| d.value.as_deref())
    }

    #[test]
    fn given_default_preferences_when_declared_then_every_token_is_set() {
        let all = preference_declarations(preman_dark(), &Appearance::default());
        assert_eq!(all.len(), 21 + 2 + 5 + 11 + 36 + 4 + 8 + 10 + 3);
        assert_eq!(value(&all, "--color-canvas"), Some("#0e1016"));
        assert_eq!(value(&all, "--color-method-kafka"), Some("#f2a56b"));
        assert_eq!(value(&all, "--color-method-sql"), Some("#b8d86b"));
        assert_eq!(value(&all, "--syntax-template"), Some("#ff92d0"));
        assert_eq!(value(&all, "color-scheme"), Some("dark"));
        assert_eq!(value(&all, "--text-sm"), Some("13.5px"));
        assert_eq!(value(&all, "--spacing-bar"), Some("40px"));
        assert_eq!(value(&all, "--color-frame"), Some("#20232c"));
        assert_eq!(value(&all, "--radius-island"), Some("10px"));
        assert_eq!(value(&all, "--font-user-mono"), None);
        assert_eq!(value(&all, "--editor-font-size"), Some("12px"));
    }

    #[test]
    fn given_classic_compact_when_declared_then_islands_flatten() {
        let appearance = Appearance {
            density: Density::Compact,
            window_style: WindowStyle::Classic,
            font_mono: Some("Iosevka".into()),
            ..Appearance::default()
        };
        let all = preference_declarations(preman_dark(), &appearance);
        assert_eq!(value(&all, "--radius-island"), Some("0px"));
        assert_eq!(value(&all, "--radius-dialog"), Some("8px"));
        assert_eq!(value(&all, "--radius-popover"), Some("6px"));
        assert_eq!(value(&all, "--text-2xs"), Some("10.5px"));
        assert_eq!(value(&all, "--font-user-mono"), Some("\"Iosevka\""));
    }
}
