import js from "@eslint/js";
import prettier from "eslint-config-prettier";
import reactHooks from "eslint-plugin-react-hooks";
import globals from "globals";
import tseslint from "typescript-eslint";

/**
 * The TypeScript left in a Rust repository, one program each: the editor island and its tests,
 * the JavaScript the script sandbox embeds, the desktop's WebDriver suites with the workspace
 * generator they share, and the website's build scripts. Every file here belongs to exactly one of these tsconfigs.
 */
const TS_PROJECTS = [
  "apps/web/island/tsconfig.json",
  "apps/web/island/test/tsconfig.json",
  "crates/preman-scripts/js/tsconfig.json",
  "tests/e2e/tsconfig.json",
  "apps/website/tsconfig.json",
];
const TYPED_FILES = [
  "apps/web/island/src/**/*.{ts,tsx}",
  "apps/web/island/test/**/*.ts",
  "crates/preman-scripts/js/*.ts",
  "crates/preman-scripts/js/src/**/*.ts",
  "tests/e2e/**/*.ts",
  "tests/support/**/*.ts",
  "apps/website/astro.config.ts",
  "apps/website/{src,scripts,test}/**/*.ts",
];
const TYPED_IGNORES = ["**/vite*.config.ts"];
/** Node scripts and build configs that no tsconfig describes: linted, but not type-aware. */
const SCRIPT_FILES = ["**/*.{js,mjs,cjs}", "**/vite*.config.ts"];
/** `// @ts-nocheck`: the Intl shim is checked by `tests/intl.rs` replaying Node's answers, not by tsc. */
const UNCHECKED_FILES = ["crates/preman-scripts/js/intl.ts"];
const E2E_FILES = ["tests/e2e/**/*.ts"];
const ISLAND_FILES = ["apps/web/island/src/**/*.{ts,tsx}"];
/**
 * The island runs in the webview beside the wasm page. It has no engine to reach and no Node to
 * call: what it knows of the workspace arrives over the bridge `src/protocol.ts` describes.
 */
const ISLAND_FENCE_IMPORTS = ["node:*"];
const ISLAND_FENCE_GLOBALS = ["process", "Buffer", "require", "__dirname", "__filename", "global"];
const ISLAND_FENCE_RULE = "The island is a browser bundle. Reach the page through src/protocol.ts.";
/**
 * DOM globals that read like props. `onClose={close}` type-checks, because `close` is
 * `window.close`, and then the button silently does nothing: this shipped once already. A local
 * binding of the same name shadows the global and is not reported, so callbacks and destructured
 * props are unaffected. Say `window.open(...)` when the window is genuinely what you meant.
 */
const ISLAND_SHADOWED_GLOBALS = [
  "close",
  "open",
  "name",
  "status",
  "length",
  "top",
  "parent",
  "self",
  "focus",
  "blur",
  "print",
  "stop",
  "origin",
  "event",
  "find",
  "scroll",
  "history",
  "location",
];
const ISLAND_SHADOW_RULE =
  "This is a DOM global, not a prop. Pass the value you meant, or reach through `window.` to be explicit.";

export default tseslint.config(
  {
    // Everything else in the tree is Rust, generated, recorded or vendored. The sandbox's bundles
    // under `crates/preman-scripts/src/js/` are `build.ts`'s output, checked by `codegen --check`.
    ignores: [
      "**/node_modules/**",
      "target/**",
      "rust/**",
      "docs/**",
      "crates/preman-scripts/src/js/**",
      "crates/preman-scripts/js/.build/**",
      "crates/preman-scripts/js/intl-data.ts",
      "crates/preman-scripts/tests/**",
      "apps/web/public/**",
      "apps/desktop/gen/**",
      "apps/desktop/e2e/generated/**",
      "tests/fixtures/**",
      "tests/cases/files/**",
      "apps/website/.astro/**",
      "apps/website/dist/**",
    ],
  },
  js.configs.recommended,
  {
    files: SCRIPT_FILES,
    languageOptions: { globals: globals.node },
  },
  {
    files: TYPED_FILES,
    ignores: TYPED_IGNORES,
    extends: [...tseslint.configs.recommendedTypeChecked],
    languageOptions: {
      parserOptions: {
        project: TS_PROJECTS,
        tsconfigRootDir: import.meta.dirname,
      },
    },
    rules: {
      "@typescript-eslint/consistent-type-imports": ["error", { fixStyle: "inline-type-imports" }],
      "@typescript-eslint/no-unused-vars": ["error", { argsIgnorePattern: "^_", varsIgnorePattern: "^_" }],
    },
  },
  {
    files: ["**/vite*.config.ts"],
    extends: [...tseslint.configs.recommended],
  },
  {
    files: UNCHECKED_FILES,
    extends: [tseslint.configs.disableTypeChecked],
    rules: { "@typescript-eslint/ban-ts-comment": "off" },
  },
  {
    files: E2E_FILES,
    rules: {
      // WebdriverIO's `$()` returns a chainable that is awaited by design but typed as no thenable.
      "@typescript-eslint/await-thenable": "off",
      // `held.ts` wraps `Element.prototype.animate` and calls the original with the element's `this`.
      "@typescript-eslint/unbound-method": "off",
    },
  },
  {
    files: ISLAND_FILES,
    // The island is the only React in the tree. `exhaustive-deps` is promoted from a warning
    // because a stale closure over a store action is a bug that only shows up under a race.
    extends: [reactHooks.configs.flat["recommended-latest"]],
    rules: {
      "react-hooks/exhaustive-deps": "error",
      // React Compiler is not enabled (no babel plugin in vite.config.ts), so its "this library
      // cannot be auto-memoized" advisories describe an optimisation we do not run.
      "react-hooks/incompatible-library": "off",
      "no-restricted-imports": ["error", { patterns: [{ group: ISLAND_FENCE_IMPORTS, message: ISLAND_FENCE_RULE }] }],
      "no-restricted-globals": [
        "error",
        ...ISLAND_FENCE_GLOBALS.map((name) => ({ name, message: ISLAND_FENCE_RULE })),
        ...ISLAND_SHADOWED_GLOBALS.map((name) => ({ name, message: ISLAND_SHADOW_RULE })),
      ],
    },
  },
  prettier,
);
