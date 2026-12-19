//! Port of `renderer/appearance/theme.ts`: what a theme is. A theme is data; `apply` turns it into
//! CSS custom properties, and nothing else reads it.

use std::borrow::Cow;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Variant {
    Dark,
    Light,
}

impl Variant {
    pub const fn as_str(self) -> &'static str {
        match self {
            Variant::Dark => "dark",
            Variant::Light => "light",
        }
    }
}

/// Every `--color-*` token a theme sets, in the order the TypeScript lists them.
pub const COLOR_TOKENS: [&str; 21] = [
    "canvas",
    "panel",
    "control",
    "hover",
    "selected",
    "line",
    "line-strong",
    "ink",
    "ink-dim",
    "ink-faint",
    "glyph",
    "accent",
    "ok",
    "warn",
    "danger",
    "method-get",
    "method-post",
    "method-put",
    "method-patch",
    "method-delete",
    "method-grpc",
];

/// The flow canvas's `--color-*` tokens: its ground, the cards on it and the wires between them.
/// A list of their own rather than more `COLOR_TOKENS`, because those are frozen against the
/// TypeScript generator's output (record 066) and these never had a TypeScript side.
pub const FLOW_TOKENS: [&str; 11] = [
    "flow-ground",
    "flow-dot",
    "flow-data",
    "flow-handle",
    "node",
    "node-head",
    "node-head-hover",
    "node-well",
    "node-border",
    "node-halo",
    "wire",
];

/// The verb colours that came after the TypeScript: Kafka's PRODUCE and CONSUME, and SQL (record
/// 131). A list of their own for the reason `FLOW_TOKENS` is, and held apart from the six in
/// `COLOR_TOKENS` and from each other by the same audit.
pub const VERB_TOKENS: [&str; 2] = ["method-kafka", "method-sql"];

/// The databases a SQL request can reach, in each product's own colour fitted to the theme (record
/// 133). A list of their own because they are not verbs: they are held to the 3:1 of a glyph on
/// every surface a row sits on, never to each other or to the verbs.
pub const BRAND_TOKENS: [&str; 5] = [
    "brand-mysql",
    "brand-mariadb",
    "brand-tidb",
    "brand-postgres",
    "brand-sqlite",
];

/// Every `--syntax-*` token a theme sets, in order; `template` is preman's own `{{variable}}`.
pub const SYNTAX_TOKENS: [&str; 36] = [
    "comment",
    "comment-doc",
    "keyword",
    "keyword-import",
    "storage-modifier",
    "atom",
    "number",
    "string",
    "string-escape",
    "regex",
    "operator",
    "punctuation",
    "bracket",
    "variable",
    "parameter",
    "property",
    "constant",
    "function",
    "method",
    "type",
    "class-name",
    "namespace",
    "decorator",
    "label",
    "macro",
    "tag-name",
    "attribute-name",
    "attribute-value",
    "url",
    "invalid",
    "diff-added",
    "diff-modified",
    "diff-removed",
    "heading",
    "link",
    "template",
];

pub type Text = Cow<'static, str>;

/// One theme. `colors[i]` is `COLOR_TOKENS[i]`, `syntax[i]` is `SYNTAX_TOKENS[i]`, every value a
/// lowercase `#rrggbb`. Bundled themes borrow `'static` text; the generator owns its strings.
#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub id: Text,
    pub name: Text,
    pub variant: Variant,
    pub source: Text,
    pub licence: Text,
    pub colors: [Text; COLOR_TOKENS.len()],
    /// `verbs[i]` is `VERB_TOKENS[i]`.
    pub verbs: [Text; VERB_TOKENS.len()],
    /// `brands[i]` is `BRAND_TOKENS[i]`.
    pub brands: [Text; BRAND_TOKENS.len()],
    pub syntax: [Text; SYNTAX_TOKENS.len()],
    pub shadow_float: Text,
    /// `flow[i]` is `FLOW_TOKENS[i]`.
    pub flow: [Text; FLOW_TOKENS.len()],
    /// A flow card at rest, and lifted: dragged or selected.
    pub shadow_node: Text,
    pub shadow_node_lift: Text,
}

impl Theme {
    pub fn color(&self, token: &str) -> Option<&str> {
        if let Some(at) = FLOW_TOKENS.iter().position(|t| *t == token) {
            return Some(&self.flow[at]);
        }
        if let Some(at) = VERB_TOKENS.iter().position(|t| *t == token) {
            return Some(&self.verbs[at]);
        }
        if let Some(at) = BRAND_TOKENS.iter().position(|t| *t == token) {
            return Some(&self.brands[at]);
        }
        let at = COLOR_TOKENS.iter().position(|t| *t == token)?;
        Some(&self.colors[at])
    }

    pub fn syntax_color(&self, token: &str) -> Option<&str> {
        let at = SYNTAX_TOKENS.iter().position(|t| *t == token)?;
        Some(&self.syntax[at])
    }
}
