//! Port of `scripts/generate-themes.ts`: one vendored palette in, one theme out that holds every
//! contrast target in `color::target`. The arithmetic follows the TypeScript step for step, in the
//! same order, because the output is compared hex for hex against the themes it generated.

use std::borrow::Cow;

use serde_json::{Map, Value};

use crate::color::{
    BLACK, FLARE, Rgb, WHITE, contrast, flatten, js_round, luminance, mix, parse_color, rgb, target, to_hex,
};
use crate::oklab::{Lch, from_oklch, oklch, perceptual_distance};
use crate::theme::{BRAND_TOKENS, COLOR_TOKENS, FLOW_TOKENS, SYNTAX_TOKENS, Theme, VERB_TOKENS, Variant};

const MARGIN: f64 = 1.02;
const LADDER_STEP: f64 = 1.06;
const LADDER_LAST: usize = 3;
const SELECTION_TINT: f64 = 0.4;
const SOLVER_STEPS: u32 = 40;
const OPAQUE_WHITE_LUMINANCE: f64 = 1.0;
const SHADOW_GEOMETRY: &str = "0 4px 12px";
const HUE_STEPS: u32 = 36;
const TURN: f64 = std::f64::consts::PI * 2.0;
const LIGHTNESS_STEP: f64 = 0.03;
const LIGHTNESS_MOVES: u32 = 12;
const REPAIR_ROUNDS: u32 = 6;
const LIGHTEST: f64 = 1.0;
const DARKEST: f64 = 0.0;
const METHOD_MIN_DISTANCE: f64 = 0.08;
const TEMPLATE_MIN_DISTANCE: f64 = 0.1;
const METHOD_TARGET: f64 = target::METHOD * MARGIN;

struct Shadow {
    toward: f64,
    alpha: f64,
}
const SHADOW_DARK: Shadow = Shadow {
    toward: 0.47,
    alpha: 0.55,
};
const SHADOW_LIGHT: Shadow = Shadow {
    toward: 0.7,
    alpha: 0.16,
};

/// Family -> (source, licence). The longest family a palette id starts with wins.
const ATTRIBUTION: [(&str, &str, &str); 21] = [
    ("aura", "Aura Theme, daltonmenezes", "MIT"),
    ("ayu", "Ayu, dempfi", "MIT"),
    ("carbonfox", "Nightfox, EdenEast", "MIT"),
    ("catppuccin", "Catppuccin", "MIT"),
    ("dracula", "Dracula, Zeno Rocha", "MIT"),
    ("fields-of-the-shire", "Fields of the Shire, openchamber", "MIT"),
    ("flexoki", "Flexoki, Steph Ango", "MIT"),
    ("gruvbox", "gruvbox, morhetz", "MIT"),
    ("jetbrains", "JetBrains Darcula / IntelliJ Light", "Apache-2.0"),
    ("kanagawa", "Kanagawa, rebelot", "MIT"),
    ("mono", "Mono, openchamber", "MIT"),
    ("mono-plus", "Mono+, openchamber", "MIT"),
    ("monokai", "Monokai, Wimer Hazenberg", "MIT"),
    ("nightowl", "Night Owl, Sarah Drasner", "MIT"),
    ("nord", "Nord, Arctic Ice Studio", "MIT"),
    ("onedarkpro", "One Dark Pro, binaryify", "MIT"),
    ("openchamber", "openchamber", "MIT"),
    ("solarized", "Solarized, Ethan Schoonover", "MIT"),
    ("tokyonight", "Tokyo Night, enkia", "MIT"),
    ("vesper", "Vesper, Rauno Freiberg", "MIT"),
    ("vitesse", "Vitesse, Anthony Fu", "MIT"),
];

/// `--syntax-*` token -> (group, key) and its fallback, in the TypeScript's order.
type Slot = (&'static str, &'static str);
const SYNTAX_SOURCES: [(&str, Slot, Option<Slot>); 32] = [
    ("comment", ("base", "comment"), None),
    ("comment-doc", ("tokens", "commentDoc"), Some(("base", "comment"))),
    ("keyword", ("base", "keyword"), None),
    ("keyword-import", ("tokens", "keywordImport"), Some(("base", "keyword"))),
    (
        "storage-modifier",
        ("tokens", "storageModifier"),
        Some(("base", "keyword")),
    ),
    ("atom", ("tokens", "boolean"), Some(("base", "number"))),
    ("number", ("base", "number"), None),
    ("string", ("base", "string"), None),
    ("string-escape", ("tokens", "stringEscape"), Some(("base", "string"))),
    ("regex", ("tokens", "regex"), Some(("base", "string"))),
    ("operator", ("base", "operator"), None),
    ("punctuation", ("tokens", "punctuation"), Some(("base", "foreground"))),
    ("bracket", ("tokens", "punctuation"), Some(("base", "foreground"))),
    ("variable", ("base", "variable"), None),
    ("parameter", ("tokens", "parameter"), Some(("base", "variable"))),
    ("property", ("tokens", "key"), Some(("base", "variable"))),
    ("constant", ("tokens", "constant"), Some(("base", "number"))),
    ("function", ("base", "function"), None),
    ("method", ("tokens", "method"), Some(("base", "function"))),
    ("type", ("base", "type"), None),
    ("class-name", ("tokens", "className"), Some(("base", "type"))),
    ("namespace", ("tokens", "namespace"), Some(("base", "type"))),
    ("decorator", ("tokens", "decorator"), Some(("base", "type"))),
    ("label", ("tokens", "label"), Some(("base", "variable"))),
    ("macro", ("tokens", "macro"), Some(("base", "keyword"))),
    ("tag-name", ("tokens", "tag"), Some(("base", "keyword"))),
    ("attribute-name", ("tokens", "tagAttribute"), Some(("base", "type"))),
    (
        "attribute-value",
        ("tokens", "tagAttributeValue"),
        Some(("base", "string")),
    ),
    ("url", ("tokens", "url"), Some(("base", "string"))),
    ("diff-added", ("highlights", "diffAdded"), Some(("base", "string"))),
    (
        "diff-modified",
        ("highlights", "diffModified"),
        Some(("base", "keyword")),
    ),
    ("diff-removed", ("highlights", "diffRemoved"), Some(("base", "number"))),
];

/// Tokens with no syntax slot, read from elsewhere in the palette.
const SYNTAX_ELSEWHERE: [(&str, &str, &str); 3] = [
    ("invalid", "status", "error"),
    ("heading", "markdown", "heading1"),
    ("link", "markdown", "link"),
];

const METHOD_SOURCES: [(&str, [&str; 4]); 6] = [
    (
        "method-get",
        [
            "status.success",
            "syntax.base.string",
            "pr.open",
            "syntax.tokens.method",
        ],
    ),
    (
        "method-post",
        [
            "status.warning",
            "syntax.base.number",
            "pr.blocked",
            "syntax.tokens.decorator",
        ],
    ),
    (
        "method-put",
        [
            "primary.base",
            "syntax.base.function",
            "status.info",
            "syntax.tokens.key",
        ],
    ),
    (
        "method-patch",
        [
            "pr.merged",
            "syntax.base.keyword",
            "syntax.tokens.storageModifier",
            "markdown.blockquote",
        ],
    ),
    (
        "method-delete",
        [
            "status.error",
            "syntax.base.operator",
            "syntax.tokens.exception",
            "pr.closed",
        ],
    ),
    (
        "method-grpc",
        [
            "status.info",
            "syntax.tokens.constant",
            "syntax.base.type",
            "markdown.link",
        ],
    ),
];

/// Where `--color-method-kafka` is looked for: the palette's oranges and ambers, when it has them.
const KAFKA_SOURCES: [&str; 6] = [
    "status.warning",
    "pr.blocked",
    "syntax.base.number",
    "syntax.tokens.boolean",
    "syntax.tokens.constant",
    "syntax.tokens.decorator",
];
/// Kafka's orange: the OKLCh hue band, in radians, a palette colour has to sit in to be taken as
/// it, and the colour to start from when the palette has none. preman Dark's own on a dark theme,
/// a deeper one a light theme can darken toward black without it turning brown.
const KAFKA: VerbHue = VerbHue {
    sources: &KAFKA_SOURCES,
    hue: (0.6, 1.3),
    seed_dark: Rgb {
        r: 242.0,
        g: 165.0,
        b: 107.0,
    },
    seed_light: Rgb {
        r: 214.0,
        g: 98.0,
        b: 28.0,
    },
};
/// Where `--color-method-sql` is looked for: the palette's limes and yellow-greens (record 131).
const SQL_SOURCES: [&str; 4] = [
    "status.success",
    "syntax.base.string",
    "syntax.tokens.string",
    "pr.merged",
];
/// SQL's lime, chosen after Kafka and kept apart from it and the six. GET is usually a green
/// already, so the band sits toward yellow and the search moves the lime away from GET's hue.
const SQL: VerbHue = VerbHue {
    sources: &SQL_SOURCES,
    hue: (1.75, 2.35),
    seed_dark: Rgb {
        r: 184.0,
        g: 216.0,
        b: 107.0,
    },
    seed_light: Rgb {
        r: 92.0,
        g: 122.0,
        b: 18.0,
    },
};
/// The chroma below which a palette colour is a grey whatever its hue says.
const VERB_MIN_CHROMA: f64 = 0.06;
/// The last search for a verb colour: every hue, at these chromas and this many lightnesses
/// inside the readable band.
const VERB_CHROMAS: [f64; 4] = [0.06, 0.1, 0.14, 0.18];
const VERB_LIGHTNESS_SAMPLES: u32 = 8;

/// A verb that came after the six: where its colour is looked for and what it is near.
struct VerbHue {
    sources: &'static [&'static str],
    hue: (f64, f64),
    seed_dark: Rgb,
    seed_light: Rgb,
}

/// Each database's colour as Simple Icons 16.36 gives it, in `BRAND_TOKENS` order.
const BRAND_SOURCES: [&str; BRAND_TOKENS.len()] = ["#4479a1", "#003545", "#dc150b", "#4169e1", "#003b57"];
const BRAND_MIN_CONTRAST: f64 = target::BRAND;
/// A brand colour moves toward the theme's ink in twentieths until it holds: a dark navy logo on
/// a dark theme lightens just enough, and a theme where nothing between holds draws it in ink.
const BRAND_STEPS: u32 = 20;
/// The surfaces a logo sits on: the bar, the sidebar, a control, a hovered and a selected row.
const BRAND_SURFACES: [&str; 5] = ["canvas", "panel", "control", "hover", "selected"];

const TEMPLATE_SOURCES: [&str; 6] = [
    "syntax.tokens.macro",
    "syntax.tokens.decorator",
    "syntax.base.variable",
    "markdown.inlineCode",
    "status.info",
    "pr.draft",
];
const TEMPLATE_NEIGHBOURS: [&str; 3] = ["string", "number", "property"];

/// Per-theme token overrides from `palettes/overrides.json`, `{ id: { colors?, syntax? } }`.
pub type Overrides = Map<String, Value>;

fn read<'a>(colors: &'a Value, group: &str, key: &str, id: &str) -> Result<&'a str, String> {
    colors[group][key]
        .as_str()
        .ok_or_else(|| format!("{id}.{group} has no {key}"))
}

fn dotted<'a>(colors: &'a Value, path: &str) -> Option<&'a str> {
    path.split('.').try_fold(colors, |node, key| node.get(key))?.as_str()
}

fn opaque(value: &str, base: Rgb) -> Result<Rgb, String> {
    Ok(flatten(parse_color(value)?, base))
}

fn worst(colour: Rgb, surfaces: &[Rgb]) -> f64 {
    surfaces
        .iter()
        .map(|s| contrast(colour, *s))
        .fold(f64::INFINITY, f64::min)
}

/// Pushes a colour toward `extreme` until its worst ratio over `surfaces` clears `goal`.
fn escalate(colour: Rgb, surfaces: &[Rgb], goal: f64, extreme: Rgb) -> Rgb {
    if worst(colour, surfaces) >= goal {
        return colour;
    }
    if worst(extreme, surfaces) < goal {
        return extreme;
    }
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..SOLVER_STEPS {
        let middle = (low + high) / 2.0;
        if worst(mix(colour, extreme, middle), surfaces) >= goal {
            high = middle;
        } else {
            low = middle;
        }
    }
    mix(colour, extreme, high)
}

/// Moves a colour toward white or black until its luminance is `goal`.
fn to_luminance(colour: Rgb, goal: f64) -> Rgb {
    let toward_white = goal > luminance(colour);
    let anchor = if toward_white { WHITE } else { BLACK };
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..SOLVER_STEPS {
        let middle = (low + high) / 2.0;
        let candidate = luminance(mix(colour, anchor, middle));
        let overshot = if toward_white {
            candidate > goal
        } else {
            candidate < goal
        };
        if overshot {
            high = middle;
        } else {
            low = middle;
        }
    }
    mix(colour, anchor, (low + high) / 2.0)
}

/// Fades the ink toward the canvas until its worst ratio is just above `goal`.
fn fade_to_target(ink: Rgb, canvas: Rgb, surfaces: &[Rgb], goal: f64) -> Rgb {
    if worst(ink, surfaces) < goal {
        return ink;
    }
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..SOLVER_STEPS {
        let middle = (low + high) / 2.0;
        if worst(mix(ink, canvas, middle), surfaces) >= goal {
            low = middle;
        } else {
            high = middle;
        }
    }
    mix(ink, canvas, low)
}

/// The canvas, panel, control and hover surfaces, spaced so each step shows and ink still solves.
fn respace_ladder(seeds: &[Rgb; 4], lighter: bool) -> [Rgb; 4] {
    let flared = seeds.map(|seed| luminance(seed) + FLARE);
    let first = flared[0];
    let mut values = [first; 4];
    for index in 1..values.len() {
        let previous = values[index - 1];
        values[index] = if lighter {
            flared[index].max(previous * LADDER_STEP)
        } else {
            flared[index].min(previous / LADDER_STEP)
        };
    }
    let limit = if lighter {
        (OPAQUE_WHITE_LUMINANCE + FLARE) / (target::INK * MARGIN)
    } else {
        FLARE * target::INK * MARGIN
    };
    let last = values[LADDER_LAST];
    if if lighter { last > limit } else { last < limit } {
        let span = limit / first;
        for (index, value) in values.iter_mut().enumerate().skip(1) {
            *value = first * libm::pow(span, index as f64 / LADDER_LAST as f64);
        }
    }
    std::array::from_fn(|index| to_luminance(seeds[index], values[index] - FLARE))
}

/// The measurements both separation solvers share, bound to one theme's surfaces.
struct Separator {
    canvas: Rgb,
    panel: Rgb,
    extreme: Rgb,
}

impl Separator {
    fn legible(&self, colour: Rgb) -> Rgb {
        escalate(colour, &[self.canvas, self.panel], METHOD_TARGET, self.extreme)
    }

    fn readable(&self, colour: Rgb) -> bool {
        contrast(colour, self.canvas).min(contrast(colour, self.panel)) >= METHOD_TARGET
    }

    fn spread(colour: Rgb, taken: &[Rgb]) -> f64 {
        taken
            .iter()
            .map(|other| perceptual_distance(colour, *other))
            .fold(f64::INFINITY, f64::min)
    }

    /// Every legible move away from a colour, nearest first: hue both ways, then lightness.
    fn moves(&self, colour: Rgb) -> Vec<Rgb> {
        let polar = oklch(colour);
        let hue = (1..=HUE_STEPS / 2).flat_map(|step| {
            let signed = f64::from(step);
            [signed, -signed].map(|s| {
                from_oklch(Lch {
                    h: polar.h + TURN * s / f64::from(HUE_STEPS),
                    ..polar
                })
            })
        });
        let light = (1..=LIGHTNESS_MOVES).flat_map(|step| {
            let signed = f64::from(step);
            [signed, -signed].map(|s| {
                from_oklch(Lch {
                    l: polar.l + LIGHTNESS_STEP * s,
                    ..polar
                })
            })
        });
        hue.chain(light).filter(|c| self.readable(*c)).collect()
    }

    /// The band of OKLab lightness where `at(l)` still clears the method target.
    fn readable_band(&self, at: &dyn Fn(f64) -> Rgb) -> (f64, f64) {
        let lighter = self.readable(at(LIGHTEST));
        let (mut inside, mut outside) = if lighter {
            (LIGHTEST, DARKEST)
        } else {
            (DARKEST, LIGHTEST)
        };
        for _ in 0..SOLVER_STEPS {
            let middle = (inside + outside) / 2.0;
            if self.readable(at(middle)) {
                inside = middle;
            } else {
                outside = middle;
            }
        }
        if lighter { (inside, LIGHTEST) } else { (DARKEST, inside) }
    }

    fn candidates(&self, colors: &Value, paths: &[&str]) -> Result<Vec<Rgb>, String> {
        paths
            .iter()
            .filter_map(|path| dotted(colors, path))
            .map(|value| Ok(self.legible(flatten(parse_color(value)?, self.canvas))))
            .collect()
    }
}

/// `reduce` keeping the first strictly greater score, starting from `from`.
fn best_by(from: Rgb, pool: &[Rgb], score: impl Fn(Rgb) -> f64) -> Rgb {
    pool.iter()
        .fold(from, |best, c| if score(*c) > score(best) { *c } else { best })
}

/// The six verb colours, kept at least `METHOD_MIN_DISTANCE` apart.
fn method_column(colors: &Value, sep: &Separator) -> Result<Vec<Rgb>, String> {
    let mut chosen: Vec<Rgb> = Vec::with_capacity(METHOD_SOURCES.len());
    for (_, paths) in METHOD_SOURCES {
        let candidates = sep.candidates(colors, &paths)?;
        let preferred = candidates.first().copied().unwrap_or_else(|| sep.legible(sep.canvas));
        let spread = |c: Rgb| Separator::spread(c, &chosen);
        let pick = candidates
            .iter()
            .copied()
            .find(|c| spread(*c) >= METHOD_MIN_DISTANCE)
            .unwrap_or_else(|| best_by(preferred, &candidates, spread));
        chosen.push(pick);
    }

    let others = |chosen: &[Rgb], index: usize| -> Vec<Rgb> {
        chosen
            .iter()
            .enumerate()
            .filter(|(other, _)| *other != index)
            .map(|(_, c)| *c)
            .collect()
    };
    for _ in 0..REPAIR_ROUNDS {
        let mut moved = false;
        for index in 0..chosen.len() {
            let colour = chosen[index];
            let rest = others(&chosen, index);
            let spread = |c: Rgb| Separator::spread(c, &rest);
            if spread(colour) >= METHOD_MIN_DISTANCE {
                continue;
            }
            let candidates = sep.moves(colour);
            // The TypeScript compares identity: only "no candidate beat the colour" leaves it.
            let improved = candidates
                .iter()
                .copied()
                .find(|c| spread(*c) >= METHOD_MIN_DISTANCE)
                .or_else(|| {
                    candidates.iter().copied().fold(None, |best: Option<Rgb>, c| {
                        let score = best.map_or(spread(colour), spread);
                        if spread(c) > score { Some(c) } else { best }
                    })
                });
            if let Some(improved) = improved {
                chosen[index] = improved;
                moved = true;
            }
        }
        if !moved {
            break;
        }
    }

    let crowded =
        (0..chosen.len()).any(|index| Separator::spread(chosen[index], &others(&chosen, index)) < METHOD_MIN_DISTANCE);
    if crowded {
        let (low, high) = sep.readable_band(&|l| from_oklch(Lch { l, c: 0.0, h: 0.0 }));
        let mut rank: Vec<(usize, f64)> = chosen.iter().enumerate().map(|(i, c)| (i, oklch(*c).l)).collect();
        rank.sort_by(|a, b| a.1.total_cmp(&b.1));
        let last = (METHOD_SOURCES.len() - 1) as f64;
        for (position, (index, _)) in rank.into_iter().enumerate() {
            let polar = oklch(chosen[index]);
            let share = position as f64 / last;
            chosen[index] = from_oklch(Lch {
                l: low + (high - low) * share,
                ..polar
            });
        }
    }
    Ok(chosen)
}

fn in_band(colour: Rgb, band: (f64, f64)) -> bool {
    let polar = oklch(colour);
    polar.c >= VERB_MIN_CHROMA && (band.0..=band.1).contains(&polar.h)
}

/// Every database's colour fitted to a theme (record 133): the Simple Icons colour mixed toward
/// the theme's ink in `BRAND_STEPS` steps, the first that holds `BRAND_MIN_CONTRAST` on every one
/// of `BRAND_SURFACES`, else the ink. `surface` reads a token of the finished theme, so an
/// override of a surface is measured as written. Each candidate is measured as the hex it will be
/// written as.
pub fn brand_colours(surface: impl Fn(&str) -> Rgb) -> [String; BRAND_TOKENS.len()] {
    let ink = surface("ink");
    let surfaces: Vec<Rgb> = BRAND_SURFACES.iter().map(|name| surface(name)).collect();
    BRAND_SOURCES.map(|source| {
        let brand = rgb(source);
        (0..=BRAND_STEPS)
            .map(|step| rgb(&to_hex(mix(brand, ink, f64::from(step) / f64::from(BRAND_STEPS)))))
            .find(|candidate| surfaces.iter().all(|s| contrast(*candidate, *s) >= BRAND_MIN_CONTRAST))
            .map_or_else(|| to_hex(ink), to_hex)
    })
}

/// A verb colour chosen after the six and never moving them: the palette's colour in the verb's
/// band if it stands apart from every colour already taken, else the colour nearest it (or the
/// verb's seed, when the palette has none) among its legible moves and every hue of the readable
/// band that does. `--color-method-kafka` is chosen first, then `--color-method-sql` apart from it.
fn verb_colour(colors: &Value, taken: &[Rgb], sep: &Separator, lighter: bool, verb: &VerbHue) -> Result<Rgb, String> {
    // Measured as the hex it will be written as, so the audit reads the distance the search did.
    let settle = |c: Rgb| rgb(&to_hex(c));
    let spread = |c: Rgb| Separator::spread(c, taken);
    let clear = |c: &Rgb| spread(*c) >= METHOD_MIN_DISTANCE && sep.readable(*c);
    let banded: Vec<Rgb> = sep
        .candidates(colors, verb.sources)?
        .into_iter()
        .map(settle)
        .filter(|c| in_band(*c, verb.hue))
        .collect();
    if let Some(usable) = banded.iter().copied().find(clear) {
        return Ok(usable);
    }
    let seed = if lighter { verb.seed_dark } else { verb.seed_light };
    let preferred = banded.first().copied().unwrap_or_else(|| settle(sep.legible(seed)));
    if clear(&preferred) {
        return Ok(preferred);
    }
    // Not the first legible move, as the repair takes for the six: the post verb is often Kafka's
    // very orange, and turning away from it a hue step at a time ends in a green. The nearest
    // colour that stands apart, in any direction, stays in the verb's hue where one fits.
    let mut places: Vec<Rgb> = sep.moves(preferred).into_iter().map(settle).collect();
    for c in VERB_CHROMAS {
        for step in 0..HUE_STEPS {
            let h = TURN * f64::from(step) / f64::from(HUE_STEPS);
            let at = |l: f64| from_oklch(Lch { l, c, h });
            let (low, high) = sep.readable_band(&at);
            let last = f64::from(VERB_LIGHTNESS_SAMPLES - 1);
            places.extend(
                (0..VERB_LIGHTNESS_SAMPLES)
                    .map(|sample| at(low + (high - low) * f64::from(sample) / last))
                    .map(settle)
                    .filter(|c| sep.readable(*c)),
            );
        }
    }
    let nearest = places
        .iter()
        .copied()
        .filter(clear)
        .min_by(|a, b| perceptual_distance(*a, preferred).total_cmp(&perceptual_distance(*b, preferred)));
    Ok(nearest.unwrap_or_else(|| best_by(preferred, &places, spread)))
}

/// `--syntax-template`: the one colour that must stand apart from string, number and property.
fn template_colour(colors: &Value, neighbours: &[Rgb], sep: &Separator) -> Result<Rgb, String> {
    let spread = |c: Rgb| Separator::spread(c, neighbours);
    let clear = |c: &Rgb| spread(*c) >= TEMPLATE_MIN_DISTANCE;
    let candidates = sep.candidates(colors, &TEMPLATE_SOURCES)?;
    let preferred = candidates.first().copied().unwrap_or_else(|| sep.legible(sep.canvas));
    if let Some(usable) = candidates.iter().copied().find(clear) {
        return Ok(usable);
    }
    let rotated = sep.moves(preferred);
    if let Some(turned) = rotated.iter().copied().find(clear) {
        return Ok(turned);
    }
    let polar = oklch(preferred);
    let at = |l: f64| from_oklch(Lch { l, ..polar });
    let (low, high) = sep.readable_band(&at);
    let mut inside: Vec<f64> = neighbours
        .iter()
        .map(|n| oklch(*n).l)
        .filter(|l| *l > low && *l < high)
        .collect();
    inside.sort_by(f64::total_cmp);
    let edges: Vec<f64> = std::iter::once(low)
        .chain(inside)
        .chain(std::iter::once(high))
        .collect();
    let middles = edges.windows(2).map(|pair| (pair[0] + pair[1]) / 2.0);
    let places: Vec<Rgb> = [low, high].into_iter().chain(middles).map(at).chain(rotated).collect();
    Ok(best_by(preferred, &places, spread))
}

fn shadow_for(canvas: Rgb, lighter: bool) -> String {
    let recipe = if lighter { SHADOW_DARK } else { SHADOW_LIGHT };
    let tinted = mix(canvas, BLACK, recipe.toward);
    format!(
        "{SHADOW_GEOMETRY} rgb({} {} {} / {:.2})",
        js_round(tinted.r),
        js_round(tinted.g),
        js_round(tinted.b),
        recipe.alpha
    )
}

/// The flow canvas's ratios, each the luminance step one surface keeps from the one it sits on.
/// On a dark theme the ground drops a step below the canvas and the card is the panel-to-control
/// midpoint, lifted only if that would sit too close to the ground; on a light theme the card goes
/// toward white and the ground is the step below it. The audit in `audit::flow` holds every
/// bundled theme to these.
mod flow_step {
    pub const GROUND: f64 = 1.03;
    pub const CARD: f64 = 1.1;
    pub const CARD_LIGHT: f64 = 1.16;
    pub const CARD_LIFT: f64 = 0.6;
    /// The header band: one step from the card toward ink, a tone and never a hue.
    pub const HEAD: f64 = 1.12;
    /// The header band under the pointer while the flow is being edited: one more step on.
    pub const HEAD_HOVER: f64 = 1.1;
    pub const DOT: f64 = 1.3;
    pub const BORDER: f64 = 1.32;
    pub const WIRE: f64 = 2.6;
    pub const MIDWAY: f64 = 0.5;
    /// The inset a card draws a request in: one step from the card away from ink.
    pub const WELL: f64 = 1.08;
    /// A port's handle on the card's edge, and the mark of a port that carried a packet: both
    /// have to show against the ground and the card.
    pub const HANDLE: f64 = 3.1;
    pub const DATA: f64 = 3.1;
}

/// The mark of a port that carried a packet is Postman's orange in every theme, a hue no status
/// uses and only Kafka's verb shares; only its lightness moves until it reads on the card.
const FLOW_DATA_DARK: Rgb = Rgb {
    r: 240.0,
    g: 163.0,
    b: 92.0,
};
const FLOW_DATA_LIGHT: Rgb = Rgb {
    r: 232.0,
    g: 113.0,
    b: 31.0,
};
/// The faint ring around every card, the way Postman frames a block: light on a dark ground,
/// shade on a light one.
const NODE_HALO_DARK: &str = "rgb(255 255 255 / 0.035)";
const NODE_HALO_LIGHT: &str = "rgb(16 24 40 / 0.05)";

/// A shadow recipe: its colour, then a contact and an ambient layer. A dark theme's card casts
/// black, which is all a near-black ground can show; a light theme's casts a deep blue-grey that
/// reads as shade rather than dirt.
struct NodeShadow {
    colour: (u8, u8, u8),
    contact: (&'static str, f64),
    ambient: (&'static str, f64),
}
const NODE_REST_DARK: NodeShadow = NodeShadow {
    colour: (0, 0, 0),
    contact: ("0 1px 2px", 0.55),
    ambient: ("0 8px 24px", 0.38),
};
const NODE_LIFT_DARK: NodeShadow = NodeShadow {
    colour: (0, 0, 0),
    contact: ("0 2px 4px", 0.55),
    ambient: ("0 16px 40px", 0.5),
};
const NODE_REST_LIGHT: NodeShadow = NodeShadow {
    colour: (16, 24, 40),
    contact: ("0 1px 2px", 0.10),
    ambient: ("0 6px 18px", 0.09),
};
const NODE_LIFT_LIGHT: NodeShadow = NodeShadow {
    colour: (16, 24, 40),
    contact: ("0 2px 4px", 0.12),
    ambient: ("0 16px 40px", 0.16),
};

fn node_shadow(recipe: &NodeShadow) -> String {
    let (r, g, b) = recipe.colour;
    format!(
        "{} rgb({r} {g} {b} / {:.2}), {} rgb({r} {g} {b} / {:.2})",
        recipe.contact.0, recipe.contact.1, recipe.ambient.0, recipe.ambient.1
    )
}

/// `colour`'s hue at the luminance `ratio` away from `from`: above it when `up`, else below.
fn stepped(colour: Rgb, from: Rgb, ratio: f64, up: bool) -> Rgb {
    let base = luminance(from) + FLARE;
    let goal = if up { base * ratio } else { base / ratio } - FLARE;
    to_luminance(colour, goal.clamp(0.0, OPAQUE_WHITE_LUMINANCE))
}

/// The flow tokens and the two card shadows one theme derives from its surfaces and lines.
pub struct FlowSurfaces {
    /// `colors[i]` is `FLOW_TOKENS[i]`: a `#rrggbb`, but the halo's translucent `rgb()`.
    pub colors: [String; FLOW_TOKENS.len()],
    pub shadow_node: String,
    pub shadow_node_lift: String,
}

/// `lighter` is a dark theme, whose surfaces climb toward white.
pub fn flow_surfaces(
    canvas: Rgb,
    panel: Rgb,
    control: Rgb,
    line: Rgb,
    line_strong: Rgb,
    lighter: bool,
) -> FlowSurfaces {
    let extreme = if lighter { WHITE } else { BLACK };
    let (ground, node) = if lighter {
        let ground = stepped(canvas, canvas, flow_step::GROUND, false);
        let between = mix(panel, control, flow_step::MIDWAY);
        let floor = (luminance(ground) + FLARE) * flow_step::CARD - FLARE;
        (ground, to_luminance(between, luminance(between).max(floor)))
    } else {
        let node = mix(canvas, WHITE, flow_step::CARD_LIFT);
        (stepped(canvas, node, flow_step::CARD_LIGHT, false), node)
    };
    let head = stepped(node, node, flow_step::HEAD, lighter);
    let head_hover = stepped(head, head, flow_step::HEAD_HOVER, lighter);
    let dot = stepped(line, ground, flow_step::DOT, lighter);
    let border = escalate(
        mix(line, line_strong, flow_step::MIDWAY),
        // The edge closes the card against the ground as much as it outlines it on the card.
        &[node, ground],
        flow_step::BORDER,
        extreme,
    );
    let wire = escalate(line_strong, &[ground], flow_step::WIRE, extreme);
    let well = stepped(node, node, flow_step::WELL, !lighter);
    let handle = escalate(wire, &[ground, node], flow_step::HANDLE, extreme);
    let data = escalate(
        if lighter { FLOW_DATA_DARK } else { FLOW_DATA_LIGHT },
        &[node, head],
        flow_step::DATA,
        extreme,
    );
    let halo = if lighter { NODE_HALO_DARK } else { NODE_HALO_LIGHT };
    let (rest, lift) = if lighter {
        (NODE_REST_DARK, NODE_LIFT_DARK)
    } else {
        (NODE_REST_LIGHT, NODE_LIFT_LIGHT)
    };
    FlowSurfaces {
        colors: [
            to_hex(ground),
            to_hex(dot),
            to_hex(data),
            to_hex(handle),
            to_hex(node),
            to_hex(head),
            to_hex(head_hover),
            to_hex(well),
            to_hex(border),
            halo.to_owned(),
            to_hex(wire),
        ],
        shadow_node: node_shadow(&rest),
        shadow_node_lift: node_shadow(&lift),
    }
}

fn family_of(id: &str) -> Result<(&'static str, &'static str), String> {
    ATTRIBUTION
        .iter()
        .filter(|(family, _, _)| id == *family || id.strip_prefix(family).is_some_and(|rest| rest.starts_with('-')))
        .max_by_key(|(family, _, _)| family.len())
        .map(|(_, source, licence)| (*source, *licence))
        .ok_or_else(|| format!("no attribution for {id}"))
}

fn text(value: String) -> Cow<'static, str> {
    Cow::Owned(value)
}

fn apply_overrides(tokens: &[&str], values: &mut [Cow<'static, str>], overrides: Option<&Value>) {
    let Some(Value::Object(map)) = overrides else { return };
    for (token, value) in map {
        if let (Some(at), Some(value)) = (tokens.iter().position(|t| t == token), value.as_str()) {
            values[at] = text(value.to_owned());
        }
    }
}

/// Converts one parsed palette file into a theme.
pub fn convert(palette: &Value, overrides: &Overrides) -> Result<Theme, String> {
    let metadata = &palette["metadata"];
    let id = metadata["id"].as_str().ok_or("palette has no metadata.id")?;
    let name = metadata["name"]
        .as_str()
        .ok_or_else(|| format!("{id} has no metadata.name"))?;
    let lighter = metadata["variant"].as_str() == Some("dark");
    let extreme = if lighter { WHITE } else { BLACK };
    let colors = &palette["colors"];
    let surface = |key: &str| read(colors, "surface", key, id);

    let canvas_seed = opaque(surface("background")?, BLACK)?;
    let seeds = [
        canvas_seed,
        opaque(surface("muted")?, canvas_seed)?,
        opaque(surface("elevated")?, canvas_seed)?,
        opaque(surface("subtle")?, canvas_seed)?,
    ];
    let [canvas, panel, control, hover] = respace_ladder(&seeds, lighter);

    let accent_seed = opaque(read(colors, "primary", "base", id)?, canvas)?;
    let accent = escalate(
        accent_seed,
        &[canvas, panel],
        target::ACCENT_FOREGROUND * MARGIN,
        extreme,
    );
    let selection = opaque(read(colors, "interactive", "selection", id)?, canvas)?;
    let selected = to_luminance(mix(selection, accent, SELECTION_TINT), luminance(hover));

    let surfaces = [canvas, panel, control, hover, selected];
    let ink = escalate(
        opaque(surface("foreground")?, canvas)?,
        &surfaces,
        target::INK * MARGIN,
        extreme,
    );
    let fade = |goal: f64| fade_to_target(ink, canvas, &surfaces, goal * MARGIN);
    let status = |key: &str| -> Result<Rgb, String> {
        Ok(escalate(
            opaque(read(colors, "status", key, id)?, canvas)?,
            &[canvas, panel],
            METHOD_TARGET,
            extreme,
        ))
    };

    let sep = Separator { canvas, panel, extreme };
    let mut color_values = vec![
        canvas,
        panel,
        control,
        hover,
        selected,
        opaque(read(colors, "interactive", "border", id)?, panel)?,
        opaque(read(colors, "interactive", "borderHover", id)?, panel)?,
        ink,
        fade(target::INK_DIM),
        fade(target::INK_FAINT),
        fade(target::GLYPH),
        accent,
        status("success")?,
        status("warning")?,
        status("error")?,
    ];
    color_values.extend(method_column(colors, &sep)?);
    let mut color_hex: [Cow<'static, str>; COLOR_TOKENS.len()] = std::array::from_fn(|i| text(to_hex(color_values[i])));
    apply_overrides(
        &COLOR_TOKENS,
        &mut color_hex,
        overrides.get(id).and_then(|o| o.get("colors")),
    );
    let token = |name: &str| {
        let at = COLOR_TOKENS.iter().position(|t| *t == name).unwrap_or_default();
        rgb(&color_hex[at])
    };
    let mut taken: Vec<Rgb> = METHOD_SOURCES.iter().map(|(name, _)| token(name)).collect();
    let kafka = verb_colour(colors, &taken, &sep, lighter, &KAFKA)?;
    taken.push(rgb(&to_hex(kafka)));
    let sql = verb_colour(colors, &taken, &sep, lighter, &SQL)?;
    let mut verb_hex: [Cow<'static, str>; VERB_TOKENS.len()] = [text(to_hex(kafka)), text(to_hex(sql))];
    apply_overrides(
        &VERB_TOKENS,
        &mut verb_hex,
        overrides.get(id).and_then(|o| o.get("colors")),
    );
    let mut brand_hex: [Cow<'static, str>; BRAND_TOKENS.len()] = brand_colours(token).map(text);
    apply_overrides(
        &BRAND_TOKENS,
        &mut brand_hex,
        overrides.get(id).and_then(|o| o.get("colors")),
    );
    let flow = flow_surfaces(
        token("canvas"),
        token("panel"),
        token("control"),
        token("line"),
        token("line-strong"),
        lighter,
    );

    let on_panel = |raw: &str| -> Result<String, String> {
        Ok(to_hex(escalate(
            opaque(raw, panel)?,
            &[canvas, panel],
            METHOD_TARGET,
            extreme,
        )))
    };
    let mut syntax: Vec<(&str, String)> = Vec::with_capacity(SYNTAX_TOKENS.len());
    for (token, from, or) in SYNTAX_SOURCES {
        let slot = |(group, key): Slot| colors["syntax"][group][key].as_str();
        let raw = slot(from)
            .or_else(|| or.and_then(slot))
            .ok_or_else(|| format!("{id} has no source for --syntax-{token}"))?;
        syntax.push((token, on_panel(raw)?));
    }
    for (token, group, key) in SYNTAX_ELSEWHERE {
        syntax.push((token, on_panel(read(colors, group, key, id)?)?));
    }
    let neighbours = TEMPLATE_NEIGHBOURS
        .iter()
        .map(|token| {
            let hex = syntax
                .iter()
                .find(|(t, _)| t == token)
                .map(|(_, hex)| hex.as_str())
                .unwrap_or_default();
            parse_color(hex).map(|c| c.rgb)
        })
        .collect::<Result<Vec<_>, _>>()?;
    syntax.push(("template", to_hex(template_colour(colors, &neighbours, &sep)?)));

    let mut syntax_hex: [Cow<'static, str>; SYNTAX_TOKENS.len()] = std::array::from_fn(|i| {
        let token = SYNTAX_TOKENS[i];
        text(
            syntax
                .iter()
                .find(|(t, _)| *t == token)
                .map(|(_, hex)| hex.clone())
                .unwrap_or_default(),
        )
    });
    apply_overrides(
        &SYNTAX_TOKENS,
        &mut syntax_hex,
        overrides.get(id).and_then(|o| o.get("syntax")),
    );

    let (source, licence) = family_of(id)?;
    Ok(Theme {
        id: text(id.to_owned()),
        name: text(name.to_owned()),
        variant: if lighter { Variant::Dark } else { Variant::Light },
        source: Cow::Borrowed(source),
        licence: Cow::Borrowed(licence),
        colors: color_hex,
        verbs: verb_hex,
        brands: brand_hex,
        syntax: syntax_hex,
        shadow_float: text(shadow_for(canvas, lighter)),
        flow: flow.colors.map(text),
        shadow_node: text(flow.shadow_node),
        shadow_node_lift: text(flow.shadow_node_lift),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_preman_dark_when_its_flow_is_derived_then_it_is_the_hand_written_one() {
        let theme = crate::themes::preman_dark();
        let token = |name: &str| rgb(theme.color(name).unwrap_or_default());
        let flow = flow_surfaces(
            token("canvas"),
            token("panel"),
            token("control"),
            token("line"),
            token("line-strong"),
            true,
        );
        let derived: Vec<&str> = flow.colors.iter().map(String::as_str).collect();
        let written: Vec<&str> = theme.flow.iter().map(|c| c.as_ref()).collect();
        assert_eq!(derived, written, "{} | {}", flow.shadow_node, flow.shadow_node_lift);
        assert_eq!(flow.shadow_node, theme.shadow_node);
        assert_eq!(flow.shadow_node_lift, theme.shadow_node_lift);
    }

    #[test]
    fn given_every_bundled_theme_when_its_later_verbs_are_measured_then_they_read_and_stand_apart() {
        for theme in crate::themes::themes() {
            let token = |name: &str| rgb(theme.color(name).unwrap_or_default());
            let mut taken: Vec<&str> = METHOD_SOURCES.iter().map(|(name, _)| *name).collect();
            for verb in VERB_TOKENS {
                let colour = token(verb);
                for surface in ["canvas", "panel"] {
                    let measured = contrast(colour, token(surface));
                    assert!(
                        measured >= target::METHOD,
                        "{}: {verb} {measured:.2} on {surface}",
                        theme.id
                    );
                }
                for name in &taken {
                    let distance = perceptual_distance(colour, token(name));
                    assert!(
                        distance >= METHOD_MIN_DISTANCE,
                        "{}: {verb} is {distance:.4} from {name}",
                        theme.id
                    );
                }
                taken.push(verb);
            }
        }
    }

    #[test]
    fn given_preman_dark_when_its_brands_are_derived_then_they_are_the_hand_written_ones() {
        let theme = crate::themes::preman_dark();
        let derived = brand_colours(|name| rgb(theme.color(name).unwrap_or_default()));
        let written: Vec<&str> = theme.brands.iter().map(|c| c.as_ref()).collect();
        assert_eq!(derived.to_vec(), written);
    }

    #[test]
    fn given_every_bundled_theme_when_brands_are_measured_then_each_holds_three_to_one() {
        for theme in crate::themes::themes() {
            let token = |name: &str| rgb(theme.color(name).unwrap_or_default());
            for brand in BRAND_TOKENS {
                for surface in BRAND_SURFACES {
                    let measured = contrast(token(brand), token(surface));
                    assert!(
                        measured >= BRAND_MIN_CONTRAST,
                        "{}: {brand} {measured:.2} on {surface}",
                        theme.id
                    );
                }
            }
        }
    }

    #[test]
    fn given_a_brand_that_already_reads_when_fitted_then_it_keeps_its_own_colour() {
        let light = |name: &str| if name == "ink" { BLACK } else { WHITE };
        assert_eq!(brand_colours(light)[0], "#4479a1");
    }

    #[test]
    fn given_preman_dark_when_its_sql_verb_is_read_then_it_is_its_lime() {
        assert_eq!(crate::themes::preman_dark().color("method-sql"), Some("#b8d86b"));
    }

    #[test]
    fn given_preman_dark_when_its_kafka_verb_is_read_then_it_is_its_orange() {
        assert_eq!(crate::themes::preman_dark().color("method-kafka"), Some("#f2a56b"));
    }

    #[test]
    fn given_a_palette_with_an_orange_of_its_own_when_converted_then_kafka_takes_it() {
        let palette = std::fs::read_to_string(crate::palettes::palette_dir().join("jetbrains-dark.json")).unwrap();
        let theme = convert(&serde_json::from_str(&palette).unwrap(), &Overrides::new()).unwrap();
        assert_eq!(theme.color("method-kafka"), Some("#cf8e6d"));
    }

    #[test]
    fn given_an_override_for_method_kafka_when_converted_then_it_wins() {
        let palette = std::fs::read_to_string(crate::palettes::palette_dir().join("catppuccin-dark.json")).unwrap();
        let overrides = serde_json::json!({"catppuccin-dark": {"colors": {"method-kafka": "#123456"}}});
        let Value::Object(overrides) = overrides else {
            unreachable!()
        };
        let theme = convert(&serde_json::from_str(&palette).unwrap(), &overrides).unwrap();
        assert_eq!(theme.color("method-kafka"), Some("#123456"));
        assert_eq!(
            theme.color("method-grpc"),
            crate::themes::theme("catppuccin-dark").color("method-grpc")
        );
    }

    #[test]
    fn given_family_prefixes_when_attributed_then_the_longest_wins() {
        assert_eq!(family_of("mono-plus-dark").unwrap().0, "Mono+, openchamber");
        assert_eq!(family_of("mono-dark").unwrap().0, "Mono, openchamber");
        assert_eq!(family_of("jetbrains-light").unwrap().1, "Apache-2.0");
        assert_eq!(family_of("monolith").unwrap_err(), "no attribution for monolith");
    }

    #[test]
    fn given_a_palette_without_a_surface_when_converted_then_it_names_the_slot() {
        let palette = serde_json::json!({"metadata": {"id": "nord-dark", "name": "Nord", "variant": "dark"},
            "colors": {"surface": {"background": "#000000"}}});
        assert_eq!(
            convert(&palette, &Overrides::new()).unwrap_err(),
            "nord-dark.surface has no muted"
        );
    }
}
