//! The Rust generator against the TypeScript one, frozen: `golden/themes.json` is the 43 themes
//! the TypeScript generator wrote and the frame `islands.ts` derives for each, recorded once from
//! `packages/desktop` under Node so these tests read nothing outside this crate (ADR-066).
//! Re-record only from the TypeScript, never from this crate.

use std::collections::BTreeMap;
use std::fs;
use std::sync::OnceLock;

use serde_json::Value;

use appearance::islands::frame_colors;
use appearance::palettes::{convert_all, generated_file, palette_dir, render};
use appearance::theme::{COLOR_TOKENS, SYNTAX_TOKENS, Theme};
use appearance::themes::themes;

const GOLDEN: &str = include_str!("golden/themes.json");
const PALETTE_COUNT: usize = 42;
const BUNDLE_COUNT: usize = 43;

struct Frame {
    frame: String,
    frame_raised: String,
    island_edge: String,
}

/// One theme as the TypeScript wrote it, flattened to `section.key -> value`.
struct Recorded {
    id: String,
    fields: BTreeMap<String, String>,
    frame: Frame,
}

fn text(value: &Value, key: &str) -> String {
    value[key]
        .as_str()
        .unwrap_or_else(|| panic!("golden/themes.json: {key} is not a string"))
        .to_owned()
}

/// The bundle, in the TypeScript's order.
fn golden() -> &'static [Recorded] {
    static GOLDEN_THEMES: OnceLock<Vec<Recorded>> = OnceLock::new();
    GOLDEN_THEMES.get_or_init(|| {
        let themes: Value = serde_json::from_str(GOLDEN).expect("golden/themes.json");
        themes
            .as_array()
            .expect("golden/themes.json is an array")
            .iter()
            .map(|theme| Recorded {
                id: text(theme, "id"),
                fields: theme["fields"]
                    .as_object()
                    .expect("fields")
                    .keys()
                    .map(|key| (key.clone(), text(&theme["fields"], key)))
                    .collect(),
                frame: Frame {
                    frame: text(&theme["frame"], "frame"),
                    frame_raised: text(&theme["frame"], "frameRaised"),
                    island_edge: text(&theme["frame"], "islandEdge"),
                },
            })
            .collect()
    })
}

fn recorded(id: &str) -> &'static Recorded {
    golden()
        .iter()
        .find(|theme| theme.id == id)
        .unwrap_or_else(|| panic!("{id} is not in golden/themes.json"))
}

fn flatten(theme: &Theme) -> BTreeMap<String, String> {
    let mut fields = BTreeMap::new();
    for (key, value) in [
        ("id", &theme.id),
        ("name", &theme.name),
        ("source", &theme.source),
        ("licence", &theme.licence),
        ("shadowFloat", &theme.shadow_float),
    ] {
        fields.insert(key.to_owned(), value.to_string());
    }
    fields.insert("variant".to_owned(), theme.variant.as_str().to_owned());
    for (token, value) in COLOR_TOKENS.iter().zip(&theme.colors) {
        fields.insert(format!("colors.{token}"), value.to_string());
    }
    for (token, value) in SYNTAX_TOKENS.iter().zip(&theme.syntax) {
        fields.insert(format!("syntax.{token}"), value.to_string());
    }
    fields
}

#[test]
fn given_every_palette_when_converted_then_each_token_matches_the_typescript_output() {
    let converted = convert_all(&palette_dir()).expect("palettes convert");
    assert_eq!(converted.len(), PALETTE_COUNT);
    let mut mismatches = Vec::new();
    for entry in &converted {
        assert!(
            entry.violations.is_empty(),
            "{}: {:?}",
            entry.theme.id,
            entry.violations
        );
        let reference = &recorded(&entry.theme.id).fields;
        let ours = flatten(&entry.theme);
        assert_eq!(reference.len(), ours.len(), "{} field count", entry.theme.id);
        for (key, value) in reference {
            if ours.get(key) != Some(value) {
                mismatches.push(format!(
                    "{} {key}: ts {value}, rust {:?}",
                    entry.theme.id,
                    ours.get(key)
                ));
            }
        }
    }
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}

#[test]
fn given_the_bundle_when_compared_then_it_is_the_typescript_bundle_in_its_order() {
    let ours: Vec<&str> = themes().map(|t| t.id.as_ref()).collect();
    let reference: Vec<&str> = golden().iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ours, reference);
    for (theme, reference) in themes().zip(golden()) {
        assert_eq!(reference.fields, flatten(theme), "{}", theme.id);
    }
}

#[test]
fn given_the_palettes_when_rendered_then_generated_rs_is_current() {
    let converted = convert_all(&palette_dir()).expect("palettes convert");
    let themes: Vec<Theme> = converted.into_iter().map(|c| c.theme).collect();
    let current = fs::read_to_string(generated_file()).expect("generated.rs");
    assert!(
        current == render(&themes),
        "generated.rs is stale; run `cargo run -p preman-appearance --bin generate-themes`"
    );
}

#[test]
fn given_every_theme_when_framed_then_the_frame_matches_islands_ts() {
    assert_eq!(golden().len(), BUNDLE_COUNT);
    for (reference, theme) in golden().iter().zip(themes()) {
        assert_eq!(reference.id, theme.id.as_ref());
        let frame = frame_colors(theme);
        assert_eq!(reference.frame.frame, frame.frame, "{} frame", theme.id);
        assert_eq!(
            reference.frame.frame_raised, frame.frame_raised,
            "{} frameRaised",
            theme.id
        );
        assert_eq!(
            reference.frame.island_edge, frame.island_edge,
            "{} islandEdge",
            theme.id
        );
    }
}
