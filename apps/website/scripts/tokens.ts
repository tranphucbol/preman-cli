// Reads the tokens `cargo xtask codegen` writes from the app's themes (record 120). The stylesheet
// uses them as custom properties; Expressive Code needs the values themselves, since it builds its
// code themes at build time.

const BLOCK = /([^{}]+)\{([^}]*)\}/g;
const DECLARATION = /^\s*(--[a-z0-9-]+|color-scheme):\s*([^;]+);\s*$/;
const DARK_SELECTOR = ":root";
const LIGHT_SELECTOR = ':root[data-theme="light"]';

export type Tokens = Readonly<Record<string, string>>;

export class TokensError extends Error {
  override name = "TokensError";
}

function comments(css: string): string {
  return css.replace(/\/\*[\s\S]*?\*\//g, "");
}

/** Each scheme's declarations, by name: `--color-canvas`, `--syntax-keyword` and the rest. */
export function readTokens(css: string): { dark: Tokens; light: Tokens } {
  const blocks = new Map<string, Record<string, string>>();
  for (const [, selector = "", body = ""] of comments(css).matchAll(BLOCK)) {
    const declarations: Record<string, string> = {};
    for (const line of body.split("\n")) {
      const match = DECLARATION.exec(line);
      if (match) declarations[match[1] ?? ""] = (match[2] ?? "").trim();
    }
    blocks.set(selector.trim(), declarations);
  }
  const dark = blocks.get(DARK_SELECTOR);
  const light = blocks.get(LIGHT_SELECTOR);
  if (!dark || !light) {
    throw new TokensError(
      `tokens.css needs a "${DARK_SELECTOR}" and a '${LIGHT_SELECTOR}' block; run cargo xtask codegen.`,
    );
  }
  return { dark, light };
}

function token(tokens: Tokens, name: string): string {
  const value = tokens[name];
  if (value === undefined) throw new TokensError(`tokens.css has no ${name}; run cargo xtask codegen.`);
  return value;
}

export interface CodeTheme {
  name: string;
  type: "dark" | "light";
  colors: Record<string, string>;
  tokenColors: { scope: string[]; settings: { foreground: string; fontStyle?: string } }[];
}

/** TextMate scopes for each app syntax token, so a code block reads as the app's editor does. */
const SCOPES: readonly (readonly [string, readonly string[], string?])[] = [
  ["punctuation", ["punctuation", "meta.brace"]],
  ["operator", ["keyword.operator"]],
  ["keyword", ["keyword", "storage", "storage.type", "keyword.control"]],
  ["storage-modifier", ["storage.modifier"]],
  ["atom", ["constant.language", "support.type.primitive"]],
  ["string", ["string", "punctuation.definition.string", "markup.inline.raw"]],
  ["string-escape", ["constant.character.escape"]],
  ["number", ["constant.numeric"]],
  ["property", ["variable.other.property", "support.type.property-name", "meta.object-literal.key"]],
  ["variable", ["variable", "variable.other.readwrite", "variable.parameter"]],
  ["function", ["entity.name.function", "support.function"]],
  ["type", ["entity.name.type", "support.type", "support.class"]],
  ["tag-name", ["entity.name.tag"]],
  ["attribute-name", ["entity.other.attribute-name"]],
  ["url", ["markup.underline.link"]],
  ["heading", ["markup.heading", "entity.name.section"]],
  ["comment", ["comment", "punctuation.definition.comment"], "italic"],
];

/** An Expressive Code theme from one scheme's tokens. */
export function codeTheme(name: string, type: CodeTheme["type"], tokens: Tokens): CodeTheme {
  const color = (name: string) => token(tokens, `--color-${name}`);
  return {
    name,
    type,
    colors: {
      "editor.background": color("panel"),
      "editor.foreground": color("ink"),
      "editor.selectionBackground": color("selected"),
      "editorLineNumber.foreground": color("ink-faint"),
      "editorGroupHeader.tabsBackground": color("panel"),
      "tab.activeBackground": color("panel"),
      "tab.activeForeground": color("ink"),
      "tab.activeBorderTop": color("accent"),
      "titleBar.border": color("line"),
      "terminal.background": color("panel"),
      "terminal.foreground": color("ink"),
      focusBorder: color("line"),
    },
    tokenColors: SCOPES.map(([syntax, scope, fontStyle]) => ({
      scope: [...scope],
      settings: { foreground: token(tokens, `--syntax-${syntax}`), ...(fontStyle ? { fontStyle } : {}) },
    })),
  };
}

export function codeThemes(css: string): [CodeTheme, CodeTheme] {
  const { dark, light } = readTokens(css);
  return [codeTheme("preman-catppuccin-dark", "dark", dark), codeTheme("preman-catppuccin-light", "light", light)];
}
