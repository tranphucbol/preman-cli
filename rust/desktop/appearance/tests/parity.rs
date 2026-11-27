//! The Rust generator against the TypeScript one: the 43 themes the TypeScript wrote are the
//! reference, token for token, and the frame each derives must match `islands.ts` run under Node.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use appearance::islands::frame_colors;
use appearance::palettes::{convert_all, generated_file, palette_dir, render};
use appearance::theme::{COLOR_TOKENS, SYNTAX_TOKENS, Theme};
use appearance::themes::themes;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

fn ts_theme_dir() -> PathBuf {
    repo_root().join("packages/desktop/src/renderer/appearance/themes")
}

/// A theme file the TypeScript generator wrote, flattened to `section.key -> value`.
fn parse_ts_theme(path: &Path) -> BTreeMap<String, String> {
    let text = fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut fields = BTreeMap::new();
    let mut section = String::new();
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_suffix(": {") {
            section = format!("{name}.");
            continue;
        }
        if line == "}," {
            section.clear();
            continue;
        }
        let Some((key, value)) = line.split_once(": ") else {
            continue;
        };
        let Some(value) = value
            .strip_suffix(',')
            .and_then(|v| v.strip_prefix('"'))
            .and_then(|v| v.strip_suffix('"'))
        else {
            continue;
        };
        fields.insert(format!("{section}{}", key.trim_matches('"')), value.to_owned());
    }
    fields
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
    assert_eq!(converted.len(), 42);
    let mut mismatches = Vec::new();
    for entry in &converted {
        assert!(
            entry.violations.is_empty(),
            "{}: {:?}",
            entry.theme.id,
            entry.violations
        );
        let reference = parse_ts_theme(&ts_theme_dir().join(format!("{}.ts", entry.theme.id)));
        let ours = flatten(&entry.theme);
        assert_eq!(reference.len(), ours.len(), "{} field count", entry.theme.id);
        for (key, value) in &reference {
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
    let index = fs::read_to_string(ts_theme_dir().join("index.ts")).expect("index.ts");
    let imports: Vec<&str> = index
        .lines()
        .filter_map(|line| {
            line.strip_prefix("import { ")?
                .split_once(" } from \"./")?
                .1
                .strip_suffix(".js\";")
        })
        .collect();
    let ours: Vec<&str> = themes().map(|t| t.id.as_ref()).collect();
    assert_eq!(ours, imports);
    for theme in themes() {
        let reference = parse_ts_theme(&ts_theme_dir().join(format!("{}.ts", theme.id)));
        assert_eq!(reference, flatten(theme), "{}", theme.id);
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

const FRAME_SCRIPT: &str = r#"
const { THEMES } = await import("@preman/desktop/renderer/appearance/themes/index.js");
const { frameColors } = await import("@preman/desktop/renderer/appearance/islands.js");
console.log(JSON.stringify(THEMES.map((theme) => [theme.id, frameColors(theme)])));
"#;

#[test]
fn given_every_theme_when_framed_then_the_frame_matches_islands_ts() {
    let root = repo_root();
    let loader = root.join("rust/ts-source.mjs");
    let output = Command::new("node")
        .current_dir(&root)
        .arg(format!("--import={}", loader.display()))
        .args(["--input-type=module", "-e", FRAME_SCRIPT])
        .output()
        .expect("node runs (Node 22 strips TypeScript types)");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let reference: serde_json::Value = serde_json::from_slice(&output.stdout).expect("frame JSON");
    let reference = reference.as_array().expect("array");
    assert_eq!(reference.len(), 43);
    for (entry, theme) in reference.iter().zip(themes()) {
        assert_eq!(entry[0], theme.id.as_ref());
        let frame = frame_colors(theme);
        assert_eq!(entry[1]["frame"], frame.frame, "{} frame", theme.id);
        assert_eq!(entry[1]["frameRaised"], frame.frame_raised, "{} frameRaised", theme.id);
        assert_eq!(entry[1]["islandEdge"], frame.island_edge, "{} islandEdge", theme.id);
    }
}
