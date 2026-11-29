# Build-time inputs out of packages/, cargo xtask (Phase E, step E3, ADR-066)

Branch `rust/phase-e3` on `29c5236`, eight commits:

1. `51db099` pure `git mv` of every build- and test-time input the Rust tree read from
   `packages/` or `test/`. Nothing edited.
2. `98c610f` the island and the script bundles become workspace packages (`@preman/island`,
   `@preman/scripts-js`); the TS packages read them through one-line re-exports.
3. `af2cd56` every fixture and support reader follows `test/` -> `tests/`.
4. `c493b8f` the bundled google protos come from `crates/preman-workspace/vendor`.
5. `7415005` the appearance parity test compares against a frozen golden; palettes live in the
   crate.
6. `721ef47` the CLI version, the npm manifest and the auth-scheme test stop reading `packages/`.
7. `63e09e0` `cargo xtask`, the `xtask/` crate and `.cargo/config.toml`.
8. `abf6e1b` CI, the release, `rust/cutover.sh`, AGENTS.md and the docs call `cargo xtask`;
   `apps/desktop/scripts/build.sh` and the root `tauri:*` scripts are gone.

No crate `src/` touched except to change a path (E2 runs in parallel); no manifest touched except
the root `members += "xtask"`. No expected value changed; the mechanical path rewrites are listed
below.

## What moved where

| Before | After | Who still reads the old path |
| --- | --- | --- |
| `test/fixtures/` | `tests/fixtures/` | nobody; `test/helpers.ts` `FIXTURES_DIR` points at the new one |
| `test/support/{big-workspace,postman-cloud}.ts` | `tests/support/` | Vitest imports follow |
| `test/app/media/{pace,timeline}.ts` | `tests/e2e/media/` | `test/app/media/*` and `test/readme.test.ts` import from there |
| `packages/core/vendor/` (google protos) | `crates/preman-workspace/vendor/` | `bundled.ts` (source mode) and `vite.vendor.ts` point at it |
| `packages/desktop/scripts/palettes/` | `crates/preman-appearance/palettes/` | `generate-themes.ts` points at it |
| `packages/desktop/src/renderer/app.css` | `apps/web/island/app.css` | the old path is a 3-line CSS shim (`@import` + `@source`) |
| `packages/desktop/src/renderer/{pending.ts, model/{comments,find,tokens}.ts, ui/{Controls,FindBar,TokenOverlay,runGlyphs}.tsx, ui/{cn,editorKeymap,editorTheme,findPanel,highlight,icons,shell,template}.ts}` | `apps/web/island/src/...` (same relative path) | each old path is `export * from "@preman/island/<path>.js"` |
| `apps/web/island/{main,protocol}.ts` | `apps/web/island/src/` | |
| `VARIABLE_TOKEN_SOURCE` in `packages/desktop/src/engine/protocol.ts` | `apps/web/island/src/model/tokenSource.ts` | `protocol.ts` re-exports it |
| `packages/core/src/errors.ts` | `crates/preman-scripts/js/src/errors.ts` | old path re-exports `@preman/scripts-js/errors.js` |
| `packages/core/src/scripts/expect.ts` | `crates/preman-scripts/js/src/expect.ts` | old path re-exports |
| `packages/core/src/vars/dynamic/` | `crates/preman-scripts/js/src/dynamic/` | old `index.ts` re-exports |
| `packages/cli/package.json` (CLI version) | `CARGO_PKG_VERSION` (0.1.0, the same value) | |
| `packages/cli/package.json` (npm name, description, licence, links) | `npm/manifest.json` | |
| `packages/core/src/auth/credentials.ts` (in `apps/web` `auth.rs` test) | `CORE_SCHEMES` constant in the test | |
| `packages/desktop/src/renderer/appearance/themes/*.ts` + `islands.ts` (in `preman-appearance/tests/parity.rs`) | `crates/preman-appearance/tests/golden/themes.json` | |
| `apps/desktop/scripts/build.sh` | `cargo xtask` | deleted |

The two packages are what keeps the TS side reading one copy: root `workspaces` gains
`apps/web/island` and `crates/preman-scripts/js`; `packages/desktop` depends on
`@preman/island`, `packages/core` on `@preman/scripts-js`, both `workspace:*`. Each package
declares the npm dependencies its sources import, at the versions the TS packages already pin, so
`bun.lock` resolves to the same store copies (checked by realpath). The island's `vite.config.ts`
lost its `@preman/desktop`/`@preman/core` aliases and its "resolve from packages/desktop"
plugin; it imports nothing outside `apps/web/island` except three type-only imports (open
question 4).

### Frozen goldens

- `crates/preman-appearance/tests/golden/themes.json`: the 43 bundled themes in bundle order,
  each `{id, fields, frame}` where `fields` is the flattened string fields the old test parsed
  out of the TS (`id, name, variant, source, licence, shadowFloat, colors.*, syntax.*`) and
  `frame` is `frameColors()` from `islands.ts` (`frame, frameRaised, islandEdge`). Recorded once
  from TS with `node --import ./rust/ts-source.mjs` importing `themes/index.js` and `islands.js`.
  `parity.rs` reads it with `serde_json::Value` (already a dev-dependency), same four tests.
- `apps/web/src/model/auth.rs`: `CORE_SCHEMES = ["noauth", "bearer", "basic", "apikey"]`, the
  `SUPPORTED_AUTH_TYPES` list at `29c5236`.

### Mechanical path rewrites in recordings

| File | Rewrite | Count |
| --- | --- | --- |
| `crates/preman-api/tests/recorded/command.jsonl` | `$CWD/packages/core/vendor` -> `$CWD/crates/preman-workspace/vendor` | 18 |
| `apps/desktop/src/testdata/host-protos.json` | `<repo>/packages/core/vendor` -> `<repo>/crates/preman-workspace/vendor` | 2 |
| `crates/preman-postman/tests/errors.jsonl` | `$REPO/test/fixtures` -> `$REPO/tests/fixtures` | 2 entries |

Left as recorded: the rust-anything golden `cases.jsonl`, `known-diffs`, `test-inputs.jsonl`,
`run-selection.jsonl` and `errors.jsonl` files that hold the absolute
`/Users/lap16078/Documents/repos/preman/test/fixtures/...` path of the recording machine (open
question 2), and all 741 `tests/cases` (open question 1).

## cargo xtask

`xtask/` is a std-only binary in the workspace (`members`, not `default-members`);
`.cargo/config.toml` aliases `cargo xtask` to `run --quiet --package xtask --`. Every step
prints `==> <command>` and runs from the repository root.

| Command | Does | Replaces |
| --- | --- | --- |
| `check` | `cargo fmt --all --check`; `web`; clippy `--workspace --all-targets`, `-p preman-desktop --all-targets --features e2e`, `-p preman-web --target wasm32-unknown-unknown`, all `-D warnings`; `test` | ci.yml `rust-desktop` steps |
| `test [cargo args]` | builds the page if `target/dx/preman-web/release/web/public` is missing, then `cargo test --locked -p preman-protocol -p preman-appearance -p preman-update -p preman-web -p preman-desktop`; with `-p` in the args, only those (ADR-067) | `cargo test` in ci.yml |
| `cases [replay args]` | `cargo build --release -p preman`, `cargo test --release -p preman` (trycmd), `tests/cases/replay.sh` with `CI`/`FORCE_COLOR`/`NO_COLOR` removed | ci.yml `cli-replay` steps |
| `web` | island `vite build`, `dx build --release --platform web -p preman-web` | `build.sh web` |
| `desktop [run\|build\|package] [args]` | `web` + `cargo build -p preman-desktop` (+ run it); `package` = `@tauri-apps/cli@2.12.6 build --bundles <per OS>` | `tauri:run`, `tauri:package`, `build.sh app/bundle` |
| `e2e [build\|sample\|live\|all]` | `web`, WebDriver plugin, `--features e2e` build, wdio sample and/or live | `tauri:test`, `build.sh e2e/test` |
| `perf` | release e2e build, `wdio.perf.conf.ts` | `tauri:perf` |
| `media` | e2e build, `wdio.media.conf.ts` | `tauri:media` |
| `dist [--target T] [--out DIR]` | release CLI, stages `cli/<triple>/preman` and `archive/preman-<version>-<triple>.tar.gz` (`.zip` on Windows) with README, LICENSE, `vendor/` | release.yml "Stage the binary and its archive" |
| `npm <args>` | `node npm/pack.mjs <args>` | direct `node npm/pack.mjs` in release.yml |
| `codegen [--check]` | `generate-themes` and `crates/preman-scripts/js/build.ts` | the two commands by hand |

Root `package.json` keeps what the JS parts need (the island and scripts-js workspaces, the e2e
suite installs itself) and every TS script until E4.

## Commands

```
PATH=$HOME/.cargo/bin:$PATH
cargo xtask check
cargo xtask cases
cargo xtask e2e all
cargo xtask codegen --check
bun run typecheck && bun run lint && bun run format:check && bun run build
PREMAN_SKIP_PERF=1 bun run test
actionlint .github/workflows/ci.yml .github/workflows/release.yml
```

## Numbers

| Check | Result |
| --- | --- |
| `cargo fmt --all --check` | clean |
| clippy, three configurations, `-D warnings` (in `cargo xtask check`) | clean (pre-existing `unused dependency serde` manifest notes in cli-postman, json, vars-dynamic; not lints) |
| `cargo xtask test` | 474 passed across protocol, appearance, update, web, desktop (web 338, desktop 57, appearance parity 4) |
| other crates by name (workspace, api, tls, grpc-client, data, protobuf, grpc, postman, runner, http, scripts) | pass, except one pre-existing failure (open question 3) |
| `cargo test --release -p preman` (trycmd `app_cases`) | 1/1 |
| `tests/cases/replay.sh` | 635/741; one distinct difference in 106 cases, the known `date: Sat, 28 Nov 2026` |
| `cargo xtask codegen --check` | 42 palettes, 0 violations; bundles current |
| `cargo xtask dist` (`PREMAN_VERSION=9.9.9`) | 79-entry archive; binary says 9.9.9 |
| `bun run typecheck`, `lint`, `format:check`, `build` | clean; `packages/cli/dist/vendor/google-protos` present |
| `PREMAN_SKIP_PERF=1 bun run test` | 99 files passed / 4 skipped; 2413 tests passed / 35 skipped |
| `cargo xtask e2e all` | run 1 green: sample 13/13 specs, live 8/8 specs; no rerun needed |
| actionlint ci.yml, release.yml | clean; `bash -n rust/cutover.sh` clean |
| island `editor.js` vs `29c5236` | smaller only by an unused `protocol.ts` map the old alias pulled in |
| Electron renderer CSS vs `29c5236` | identical hash (`index-C0WzEEBD.css`) |

## Open questions

1. **`tests/cases` still says `test/fixtures`.** In the 741 cases that path is case-internal:
   `rust-anything.json` `fresh` snapshotted the fixtures into `tests/cases/files/test/fixtures/`
   at record time and replay copies them into each case's directory, so replay is unaffected.
   But recording again from TS (the date re-record) reads `fresh` from the repository root, where
   the fixtures now live at `tests/fixtures`. Either point `fresh` at `tests/fixtures` (and accept
   that every case's arguments change, a mechanical rewrite of 727 files) or keep a
   `test/fixtures` symlink while recording. Nothing was changed, so both stay open.
2. Golden-harness recordings (`cases.jsonl` in data, grpc, postman, tls, workspace and their
   siblings) hold the recording machine's absolute `.../repos/preman/test/fixtures` path. E2
   deletes that harness; if any of it survives, those paths need the same rewrite.
3. `preman-workspace` `port::tests::given_recorded_failures_when_replayed_then_messages_details_and_exit_codes_match`
   fails at `29c5236` too: the personal-environment directory hash (`ws-rich-<hash>`) is taken
   from the checkout's absolute path, so it passes only in `/Users/lap16078/Documents/repos/preman`.
4. The island keeps three type-only imports into `@preman/desktop`: `Variant` and `SyntaxToken`
   (`renderer/appearance/theme.ts`, for `editorTheme.ts` and `highlight.ts`) and `Scope`,
   `VariableView` (`engine/protocol.ts`, for `tokens.ts`). They erase at build time, but E4 has to
   move or redeclare them before `packages/` goes.
5. ESLint and Prettier ignore `apps/` and `crates/`, so the island and scripts-js sources left
   their coverage when they left `packages/`; `tsc` still checks them through the re-exports. Add
   both directories to the lint and format scopes, or accept it until E4.
6. The island's `shell.css` lost seven utilities only the Electron renderer used
   (`-inset-y-1`, `bottom-0`, `h-9`, `bg-accent/40`, `bg-glyph`, `-outline-offset-2`, `invert`);
   the Dioxus page uses none of them (it uses variant forms only). The e2e suites pass.
7. `cargo xtask codegen --check` is not in CI (kept ci.yml edits minimal). It needs bun on the
   runner, which `rust-desktop` already has.
8. Untested off macOS: `desktop package` on Linux/Windows (Windows passes the JSON `--config`
   through `npx.cmd`), and `dist` on Windows (`7z`). The release workflow is the first real run.
9. `crates/preman-protocol/scripts/run-events.ts` still imports `packages/desktop` and
   `test/helpers.ts`. It records TS output, so it is not a build input; it goes when the TS does.
10. `.build/` (scripts-js bundling scratch) is removed after each run and not in `.gitignore`.

## Proposed doc edits (not made)

- **ADR-075: TS packages read moved inputs through workspace packages until E4.** The island and
  the sandbox's JS became `@preman/island` and `@preman/scripts-js`; the TS keeps one-line
  re-exports at the old paths. Rejected: copies (two truths), and relative imports from
  `packages/` into `apps/` (break the island's self-containment and the import fences). Cost: two
  more workspaces in `bun.lock`, 20 re-export files (16 renderer, 3 core, one CSS) to delete in E4, and the lint gap (open question 5).
- **ADR-076: parity tests against TS become frozen goldens.** A Rust test may not read TS source;
  record the TS result once into a committed file next to the test. Cost: a TS-side change no
  longer fails the Rust test, which is the point once TS is frozen.
- **ADR-077: cargo xtask is std-only and shells out.** No clap or xshell, so `cargo xtask` builds
  in seconds on a cold runner; it calls cargo, node, npx, dx and bun the way the old scripts did.
- **MAP.md, Phase E:** mark E3 done; list the new homes from the table above; move the README
  GIF question's command to `cargo xtask media`.
- **RULES.md:** "Nothing under `apps/`, `crates/`, `tests/` or `xtask/` reads `packages/` or
  `test/` at build or test time."
- **GLOSSARY.md:** "frozen golden: a TS result recorded once into a committed file, replacing a
  test that read TS source"; "xtask: the Rust tree's build tool, `cargo xtask help`".
