//! What `island/app.css` promises and nothing else checks: that its literals are the first frame
//! the default preferences apply, and that its motion tokens keep the rules `docs/design-system.md`
//! states. Read as text on purpose; the questions are about the source, and a CSS parser here would
//! be a bigger thing to trust than the strings it reads.
//!
//! Ported from the TypeScript renderer's `appearance` and `motion` suites when they were deleted.

use std::fs;
use std::path::{Path, PathBuf};

use appearance::apply::{density_declarations, window_style_declarations};
use appearance::density::Density;
use appearance::islands::WindowStyle;
use appearance::themes::preman_dark;

const APP_CSS: &str = include_str!("../island/app.css");
/// What one `rem` is: the browser default, which the page never overrides on `:root`.
const ROOT_FONT_PX: f64 = 16.0;
const EASINGS: [&str; 3] = ["--ease-out", "--ease-in-out", "--ease-drawer"];
/// Long enough to read as motion, short enough that nobody waits for it: the dialog's.
const DURATION_CEILING_MS: f64 = 200.0;
const EASE_OUT: &str = "--ease-out: cubic-bezier(0.23, 1, 0.32, 1)";
/// The one layout tween `docs/design-system.md` allows, spelled exactly as the rule that is it.
const SIDEBAR_SLIDE: &str = "transition: flex-grow var(--duration-panel) var(--ease-drawer)";
const LAYOUT_PROPERTIES: [&str; 4] = ["width", "top", "left", "all"];
const LAYOUT_PROPERTIES_CSS: [&str; 5] = ["width", "top", "left", "flex-grow", "all"];

fn without_block_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        rest = match rest[start + 2..].find("*/") {
            Some(end) => &rest[start + 2 + end + 2..],
            None => "",
        };
    }
    out.push_str(rest);
    out
}

fn without_line_comments(text: &str) -> String {
    text.lines()
        .map(|line| line.split_once("//").map_or(line, |(code, _)| code))
        .collect::<Vec<_>>()
        .join("\n")
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-'
}

/// `ease-in` as a whole word: `ease-in-out` and `ease-in-expo` are other easings, not this one.
fn uses_ease_in(text: &str) -> bool {
    const WORD: &str = "ease-in";
    text.match_indices(WORD).any(|(at, _)| {
        let bytes = text.as_bytes();
        let before = at.checked_sub(1).map(|i| bytes[i]);
        let after = bytes.get(at + WORD.len()).copied();
        !before.is_some_and(is_word_byte) && !after.is_some_and(is_word_byte)
    })
}

fn has_word(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(at, _)| {
        let bytes = text.as_bytes();
        let before = at.checked_sub(1).map(|i| bytes[i]);
        let after = bytes.get(at + word.len()).copied();
        let boundary = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
        !before.is_some_and(boundary) && !after.is_some_and(boundary)
    })
}

/// The literal `app.css` declares for `variable`, as `variable: value;` on its own line.
fn stylesheet_literal<'a>(css: &'a str, variable: &str) -> Option<&'a str> {
    let prefix = format!("{variable}:");
    css.lines()
        .map(str::trim_start)
        .find_map(|line| line.strip_prefix(prefix.as_str()))
        .and_then(|rest| rest.split_once(';'))
        .map(|(value, _)| value.trim())
}

/// A length as pixels, so `0.6875rem` and the `11px` the preset writes compare equal; anything
/// that is not a length is compared as written.
fn in_pixels(value: &str) -> String {
    let number = |suffix: &str, scale: f64| value.strip_suffix(suffix)?.parse::<f64>().ok().map(|n| n * scale);
    number("rem", ROOT_FONT_PX)
        .or_else(|| number("px", 1.0))
        .map_or_else(|| value.to_owned(), |px| format!("{px}px"))
}

fn page_sources() -> Vec<(PathBuf, String)> {
    fn walk(dir: &Path, out: &mut Vec<(PathBuf, String)>) {
        for entry in fs::read_dir(dir).expect("apps/web/src is readable") {
            let path = entry.expect("a directory entry").path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let text = fs::read_to_string(&path).expect("a source file is readable");
                out.push((path, without_line_comments(&text)));
            }
        }
    }
    let mut out = Vec::new();
    walk(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut out);
    out
}

/// Each `transition: ...` declaration, up to its `;` or `}`.
fn css_transitions(css: &str) -> Vec<&str> {
    css.match_indices("transition:")
        .map(|(at, _)| {
            let rest = &css[at..];
            let end = rest.find([';', '}']).unwrap_or(rest.len());
            rest[..end].trim()
        })
        .collect()
}

/// The stylesheet's literals are the first frame, before any script runs, so they have to be what
/// the default preferences apply - Islands, `default` density, preman-dark - or the window visibly
/// jumps on start.
#[test]
fn given_the_default_preferences_when_declared_then_every_density_and_window_style_literal_matches() {
    let tokens = Density::Default.tokens();
    let declared = density_declarations(&tokens)
        .into_iter()
        .chain(window_style_declarations(WindowStyle::Islands, preman_dark(), &tokens));
    let mut compared = 0;
    for declaration in declared {
        let Some(value) = declaration.value else { continue };
        let literal = stylesheet_literal(APP_CSS, &declaration.name).map(in_pixels);
        assert_eq!(literal, Some(in_pixels(&value)), "{}", declaration.name);
        compared += 1;
    }
    assert!(compared > 0, "nothing was compared");
}

#[test]
fn given_app_css_when_read_then_it_declares_the_three_easing_tokens() {
    for easing in EASINGS {
        assert!(APP_CSS.contains(&format!("{easing}: cubic-bezier(")), "{easing}");
    }
    assert!(APP_CSS.contains(EASE_OUT));
}

#[test]
fn given_app_css_when_read_then_every_duration_token_is_at_most_200ms() {
    let durations: Vec<(&str, f64)> = APP_CSS
        .lines()
        .filter_map(|line| line.trim().strip_prefix("--duration-"))
        .filter_map(|rest| rest.split_once(':'))
        .filter_map(|(name, value)| Some((name, value.trim().strip_suffix("ms;")?.parse().ok()?)))
        .collect();
    assert!(!durations.is_empty(), "the scale exists, or the loop asserts nothing");
    for (name, ms) in durations {
        assert!(ms <= DURATION_CEILING_MS, "--duration-{name} is {ms}ms");
    }
}

/// Both halves of one rule: the stylesheet never declares `--ease-in`, so a stray one would arrive
/// as a Tailwind utility in the page instead.
#[test]
fn given_the_stylesheet_and_the_page_when_scanned_then_nothing_uses_ease_in() {
    assert!(!uses_ease_in(&without_block_comments(APP_CSS)));
    let offenders: Vec<_> = page_sources()
        .into_iter()
        .filter(|(_, text)| uses_ease_in(text))
        .map(|(path, _)| path)
        .collect();
    assert_eq!(offenders, Vec::<PathBuf>::new());
}

/// `width`, `top` and `all` animate nowhere: the budgets are blocking-time medians and those are
/// layout on every frame. A fill scales from its origin.
#[test]
fn given_the_page_when_scanned_then_nothing_tweens_a_layout_property() {
    let offenders: Vec<_> = page_sources()
        .into_iter()
        .filter(|(_, text)| {
            text.contains("transition-all")
                || text.match_indices("transition-[").any(|(at, _)| {
                    let rest = &text[at..];
                    let list = &rest[..rest.find(']').unwrap_or(rest.len())];
                    LAYOUT_PROPERTIES.iter().any(|property| has_word(list, property))
                })
        })
        .map(|(path, _)| path)
        .collect();
    assert_eq!(offenders, Vec::<PathBuf>::new());
}

/// The one place the rule is broken, held to being exactly one place.
#[test]
fn given_app_css_when_read_then_the_only_layout_tween_is_the_sidebar_slide() {
    let css = without_block_comments(APP_CSS);
    let tweens: Vec<&str> = css_transitions(&css)
        .into_iter()
        .filter(|rule| LAYOUT_PROPERTIES_CSS.iter().any(|property| has_word(rule, property)))
        .collect();
    assert_eq!(tweens, vec![SIDEBAR_SLIDE]);
}
