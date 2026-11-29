/**
 * The wire's own copy of core's token pattern, as a source string rather than a `RegExp`: a global
 * regex carries `lastIndex`, so a shared instance is a bug two callers apart. Pinned to
 * `TOKEN_SOURCE` in `crates/preman-vars/src/interpolate.rs` by `test/tokenSource.test.ts`.
 *
 * Deliberately not `ui/template.ts`'s `MASK_PATTERN`, which is wider — it masks `{{}}` too, and it
 * has no capture group, because the masker needs a length and not a name.
 *
 * It lives in the island because the island bundles it and may not reach the engine (ADR-066).
 */
export const VARIABLE_TOKEN_SOURCE = String.raw`\{\{\s*([^{}]+?)\s*\}\}`;
