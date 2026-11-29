/**
 * The wire's own copy of core's token pattern, as a source string rather than a `RegExp`: a global
 * regex carries `lastIndex`, so a shared instance is a bug two callers apart. Pinned to core's
 * `TOKEN_SOURCE` by `test/desktop.protocol.test.ts`.
 *
 * Deliberately not `ui/template.ts`'s `MASK_PATTERN`, which is wider — it masks `{{}}` too, and it
 * has no capture group, because the masker needs a length and not a name.
 *
 * It lives in the island because the island bundles it and may not read `packages/` (ADR-066);
 * `@preman/desktop/engine/protocol.js` re-exports it until the Electron app is gone.
 */
export const VARIABLE_TOKEN_SOURCE = String.raw`\{\{\s*([^{}]+?)\s*\}\}`;
