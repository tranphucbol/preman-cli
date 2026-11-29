# The TypeScript goes: code, tooling, CI and release (Phase E, step E4a)

Branch `rust/phase-e4a` on `7cd4fa1`: `2c2cfd5` (the change), then this handoff. E4a deletes `packages/`, `test/`, the Electron app, Vitest
and the TypeScript tooling, and leaves CI and the release Rust only. E4b owns the prose: `docs/`,
`README.md`, `AGENTS.md` and everything under `rust/` except this file.

## What went

| Deleted | Why it could go |
| --- | --- |
| `packages/` (core, cli, desktop: 291 files) | every behaviour is in `crates/` and `apps/`; the 20 ADR-075 re-export shims went with it |
| `test/` (114 files: Vitest suites, helpers, Playwright app driver, README media) | audited file by file below; the gaps that mattered are ported |
| `vitest.config.ts`, root `tsconfig.json` | nothing left for them to compile |
| `crates/{preman-api,preman-auth,preman-grpc,preman-http,preman-import,preman-postman,preman-protobuf,preman-runner}/record/`, `crates/preman-workspace/record/errors.mjs` | they import `@preman/core` or `test/helpers.ts`; ADR-073 and ADR-077 delete recorders that run the TS. Their recordings stay as frozen goldens (ADR-076) |
| `crates/preman-protocol/scripts/{fixtures,run-events}.ts`, `apps/desktop/scripts/record-host-protos.ts` | same: TS recorders |
| `rust/ts-source.mjs` | only the deleted recorders loaded it (rust/ is E4b's; flagged, not hidden) |
| `.vscode/launch.json` | Node attach configurations for the Electron main and engine processes |
| `.gitignore` lines for `dist/`, electron-builder `release/`, `packages/cli/{README.md,LICENSE}` | nothing produces them |

Kept on purpose, because they do not run the preman TypeScript:
`crates/preman-workspace/record/make-fixtures.py`, `crates/preman-yaml/golden/generate.mjs` (records
the `yaml` npm library, so the root keeps `yaml`), `crates/preman-scripts/js/intl-{cases,data}.mjs`
(Node `Intl`, ADR-036), `tests/cases/inputs/` and `tests/cases/rust-anything.json` (frozen
recording metadata; replay was checked not to read `run` or `fresh`: both pointed at nonsense,
`--case run-grpc-ping` and `--case list-grpc` still pass), `tests/support/*.ts` (the e2e suites
import them), `tests/cases/servers/*.mjs` (replay effects; the root keeps `@grpc/grpc-js` and
`@grpc/proto-loader` for them).

Moved: `packages/desktop/resources/{icon.png,icon.source.png,generate.swift}` ->
`apps/desktop/icons/source/` (`git mv`). Nothing builds from them; they are the icon's source art.

## What changed

### The island stands alone

- `apps/web/island/src/types.ts` declares the four types it imported from `packages/desktop`
  (`Variant`, `SyntaxToken`, `Scope`, `VariableView` with `VariableLayer`, `VariableBinding`). The
  doc comment names the Rust they mirror (`crates/preman-appearance/src/theme.rs`
  `SYNTAX_TOKENS`, `crates/preman-protocol/src/engine.rs`); kept in step by hand.
- `apps/web/island/tsconfig.json` and `test/tsconfig.json`; `package.json` scripts `test`
  (`bun test`) and `typecheck`, and no `exports` map (nothing imports `@preman/island/*`).
- `apps/web/island/test/`: `template`, `find`, `editor`, `keymap`, `comments` ported from the
  Vitest renderer suites (`vitest` -> `bun:test`, imports made relative) and a new
  `tokenSource.test.ts` that pins `VARIABLE_TOKEN_SOURCE` to `TOKEN_SOURCE` in
  `crates/preman-vars/src/interpolate.rs`. 54 tests.
- Comments that pointed at `packages/` or `test/renderer/` now point at the Rust or the island
  tests (`app.css`, `main.ts`, `vite.config.ts`, `model/{comments,tokenSource}.ts`,
  `ui/editorTheme.ts`).

### A Rust test for the stylesheet

`apps/web/tests/stylesheet.rs` (6 tests) carries what the Vitest `app.css` checks guarded: the
default density and Islands window-style declarations equal the literals in `app.css`; the three
easing tokens and the ease-out curve; durations at most 200 ms; no `ease-in` in `app.css` or the
page's Rust; no `transition-all` or layout-property transitions; one layout tween
(`flex-grow` on the drawer).

### JS tooling

- Root `package.json`: workspaces are the island and scripts-js; scripts `lint`, `lint:fix`,
  `format`, `format:check`, `test` (island `bun test`), `typecheck` (each workspace's `tsc`, then
  `tests/e2e`, installed on demand by `e2e:deps`). Dev dependencies dropped: Vitest,
  playwright-core, xml2js, the `@types/*` the TS packages needed. Added: `globals`. Kept: `vite`
  (xtask's `VITE` path is the root install), `@grpc/*`, `yaml`.
- scripts-js: `typecheck` script, `@types/{bun,chai,node}`, no `exports`; `build.ts` is
  typechecked for the first time. `crates/preman-scripts/src/js/pm.js` regenerated (whitespace
  from Prettier and three unused locals in `intl.ts`); `cargo xtask codegen --check` passes.
- `tests/e2e`: `typecheck` script; its tsconfig includes `../support`; `media/pace.ts` lost the
  Playwright helpers only the deleted Electron recorder used.
- `eslint.config.js` rewritten: typed linting through the island, island test, scripts-js and
  e2e tsconfigs; the island keeps the renderer's fences (React hooks, no `node:*`, no Node
  globals, the 18 shadowed DOM globals); vite configs and `.mjs` linted untyped with Node globals.
  Lint fixes it found are small and listed in the diff (`build.ts`, `ensure.mjs`,
  `generate.mjs`, five e2e files, `intl.ts`).
- `.prettierignore` now formats `apps/web/island`, `crates/preman-scripts/js` and `tests/e2e`
  (15 files reformatted); `rust/`, `npm/`, `target/` stay ignored. `.gitignore` gains
  `/crates/preman-scripts/js/.build/`.

### CI and release

- `ci.yml`: `static` (Prettier, `tsc`, ESLint, island tests, `cargo xtask codegen --check`),
  `rust-macos` (`cargo xtask test`; replaces the Vitest matrix), `cli-replay` and `rust-desktop`
  unchanged. `ELECTRON_SKIP_BINARY_DOWNLOAD` gone; `PREMAN_SKIP_PERF` stays (Rust reads it).
- `release.yml`: `version`, `verify` (JS gate + `cargo xtask codegen --check` + `cargo xtask
  check`), `cases`, `cli` (5 targets), `desktop` (was `desktop-tauri`; artifacts `bundle-<target>`),
  `release` (signs one update manifest per platform; darwin-arm64 also as `update-manifest.json`,
  the name installed Electron builds poll, ADR-048), `npm` (was `npm-cli`). The Electron DMG job,
  the TS npm job and the `PREMAN_CLI`/`PREMAN_DESKTOP` switches are gone. actionlint clean.
- `.github/release-notes-macos.md` names both macOS architectures; `sign-manifest.mjs` comment
  says `PLATFORM` is always set now.

### Other live references

`CONTRIBUTING.md` and `.agents/skills/local-testing/` rewritten for the Rust tree;
`tests/fixtures/ssl/generate.sh` header; `npm/pack.mjs` and `xtask/src/main.rs` comments.

## Vitest audit

102 files: 55 covered by a Rust or island test, 35 partly, 8 not, 4 not applicable
(`core-surface`, `app-box`, `cli-entrypoint`, `readme-media`). Closed here: the island suites
(the largest gap: those modules had no runner) and the `app.css` checks. Left open, in order of
risk:

1. **Big**: engine-host supervision in `apps/desktop/src/{hosts,engine_host}.rs` (respawn limit,
   stderr tail, crash is fatal) has no test.
2. Medium: engine-client pending-request rejection on close (`bridge.rs`, `engine_host.rs`); the
   web model's `log.rs` (5 tests against 48); the command, import and settings panes (WebdriverIO
   only); tab and tree virtualisation; Escape layering; `crates/preman-grpc/src/schema.rs`
   bundled-proto loading.
3. Small, each a few tests: `crates/preman-report/src/junit.rs`, `apps/cli/src/reporters.rs`,
   `preview_text`, `write_file_atomic` failure paths, `open_in_app_with`, `render_progress`,
   `read_variables`/`write_collection_variable`, `path.rs`, `command/shell.rs`, git porcelain
   parsing, desktop diagnostics, catalog auth normalisation, `search.rs`, `create_workspace`, the
   README link check, `live.rs` URLs, gRPC client cache, token rules, the source-scan fences
   (motion, surface radius, banner, shell).

## Provenance left in place

Hundreds of doc comments say "Port of `packages/core/src/...`" or "`test/X.test.ts` ported"; crate
manifests say "Rust port of packages/..."; tests/e2e comments mention Electron. They name where
behaviour came from, and `git show 7cd4fa1:<path>` still reads it. Rewriting them is churn with no
reader; RULES.md's "nothing reads `packages/`" is about build and test inputs, which hold.

## For E4b

- `README.md:3` shows `packages/desktop/resources/icon.png`; it is now
  `apps/desktop/icons/source/icon.png`.
- `rust/cutover.sh` breaks against the new `release.yml`: `switch` edits the
  `PREMAN_CLI: typescript` / `PREMAN_DESKTOP: electron` lines, which are gone, and `publish`
  checks for `PREMAN_CLI: rust`. Drop both; the GIF copy (`apps/desktop/media/*.gif` ->
  `docs/media/`) is the only part of `switch` still needed. `verify` still works (`bun run
  typecheck/lint/format:check` exist with new meanings; add `bun run test`).
- `rust/ts-source.mjs` was deleted with its only users.
- `AGENTS.md` Commands and Layout describe `packages/`, `test/`, Vitest and Electron throughout;
  the new commands are in `CONTRIBUTING.md`.
- E3 open questions now closed: 4 (island types), 5 (lint and format coverage), 7 (codegen in
  CI), 9 (`run-events.ts` deleted), 10 (`.build/` ignored). Still open: 1 (only if anyone records
  again), 2, 3, 6, 8.

## Proposed ADR (not written; E4b's call)

**Provenance comments outlive their source.** Comments naming a deleted TS file stay; the commit
before E4 is the reference. Rejected: rewriting them (hundreds of edits, no new information) and
deleting them (loses why a deviation exists). Cost: links that do not resolve in the tree.

## Commands

```
PATH=$HOME/.cargo/bin:$PATH
bun install --frozen-lockfile
bun run format:check && bun run typecheck && bun run lint && bun run test
cargo xtask codegen --check
cargo xtask check
cargo xtask cases
actionlint .github/workflows/ci.yml .github/workflows/release.yml
```

## Numbers

- 444 files deleted: 291 under `packages/`, 114 under `test/`, 31 record and fixture scripts under
  `crates/`, plus `apps/desktop/scripts/record-host-protos.ts`, `rust/ts-source.mjs`,
  `tsconfig.json`, `vitest.config.ts` and `.vscode/launch.json`. 3 files moved (icon source).
- `cargo xtask check`: 1240 tests pass, 0 fail (6 new in `apps/web/tests/stylesheet.rs`).
- `cargo xtask cases`: 741 of 741 recorded cases pass.
- Island `bun test`: 54 tests across 6 files (5 ported from Vitest, 1 new).
- `bun.lock`: about 760 lines shorter.
