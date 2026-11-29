/**
 * The four shapes the island reads from the page that hosts it. They were imported from the
 * Electron renderer until it was deleted (ADR-066); the Rust sides that own them now are
 * `crates/preman-appearance/src/theme.rs` (the variant and the syntax tokens) and
 * `crates/preman-protocol/src/engine.rs` (the variable view). Keep them in step with those by
 * hand: the island is compiled by Vite, which cannot read a Rust type.
 */

export type Variant = "dark" | "light";

/** The syntax slots a theme fills, in `SYNTAX_TOKENS` order of `preman-appearance`. */
export type SyntaxToken =
  | "comment"
  | "comment-doc"
  | "keyword"
  | "keyword-import"
  | "storage-modifier"
  | "atom"
  | "number"
  | "string"
  | "string-escape"
  | "regex"
  | "operator"
  | "punctuation"
  | "bracket"
  | "variable"
  | "parameter"
  | "property"
  | "constant"
  | "function"
  | "method"
  | "type"
  | "class-name"
  | "namespace"
  | "decorator"
  | "label"
  | "macro"
  | "tag-name"
  | "attribute-name"
  | "attribute-value"
  | "url"
  | "invalid"
  | "diff-added"
  | "diff-modified"
  | "diff-removed"
  | "heading"
  | "link"
  | "template";

/** Variable scopes, lowest precedence first. */
export type Scope = "globals" | "collection" | "data" | "environment" | "local";

export interface VariableLayer {
  scope: Scope;
  /** The environment's or collection's name, or the globals label. */
  label: string;
  /** Where the values live, whether or not the file exists yet. */
  file: string;
  /** Whether writing here is supported. Environments and collections are; globals are not. */
  writable: boolean;
  values: Record<string, string>;
}

export interface VariableBinding {
  key: string;
  /** The value a `{{key}}` token resolves to. */
  value: string;
  /** The layer that wins. */
  scope: Scope;
  /** Layers that also carry `key` and lose, lowest precedence first. */
  shadowed: readonly Scope[];
}

export interface VariableView {
  /** The environment in play, or `undefined` when none is. */
  environment: string | undefined;
  /** Every layer that exists, lowest precedence first. */
  layers: readonly VariableLayer[];
  /** One row per key, sorted, with the winner already resolved. */
  bindings: readonly VariableBinding[];
}
