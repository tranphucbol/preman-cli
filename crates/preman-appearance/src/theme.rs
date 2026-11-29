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
    pub syntax: [Text; SYNTAX_TOKENS.len()],
    pub shadow_float: Text,
}

impl Theme {
    pub fn color(&self, token: &str) -> Option<&str> {
        let at = COLOR_TOKENS.iter().position(|t| *t == token)?;
        Some(&self.colors[at])
    }

    pub fn syntax_color(&self, token: &str) -> Option<&str> {
        let at = SYNTAX_TOKENS.iter().position(|t| *t == token)?;
        Some(&self.syntax[at])
    }
}
