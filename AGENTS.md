# preman - Agent Guidelines

CLI and desktop app that run requests from a Postman filesystem-format workspace (`.postman/` +
`postman/`). gRPC, unary and streaming, and HTTP. See `README.md` for behaviour; this file is about
how to change the code.

preman is one Cargo workspace (record 064). The engine is the libraries under `crates/`;
`apps/cli` is the `preman` binary in front of it, and `apps/desktop` is the Tauri window in front
of it, painting the Dioxus page in `apps/web`. Both front ends read and write the same files.

preman was TypeScript until it was ported to Rust; `docs/migration/` is the archived paperwork of
that port. Read it for history, never as current guidance.

## Commands

Put `~/.cargo/bin` on `PATH`. `cargo xtask` is the one build tool (record 064); `cargo xtask help`
lists every command.

- `cargo xtask check` - fmt, clippy in three configurations, then `test`. Must be clean
- `cargo xtask test` - `cargo test --workspace`, the recorded goldens included; builds the page
  first when it is missing, because the desktop embeds it. `cargo xtask test -p <crate>` for one
- `cargo xtask cases` - the 741 recorded CLI cases against a release build of `preman`
- `cargo xtask web` - the island (Vite) and the page (`dx build`) into `target/dx/`
- `cargo xtask desktop [run|build|package]` - run the app, build it, or package it (DMG on macOS,
  AppImage and `.deb` on Linux, NSIS on Windows)
- `cargo xtask e2e [build|sample|live]` - the WebdriverIO suites in `tests/e2e`; both by default
- `cargo xtask e2e headless [build|sample|live]` - the same suites in a Linux Docker box with
  virtual displays, several apps at once, nothing on this screen (record 098). Local e2e runs use
  it by default; the on-screen `cargo xtask e2e` is only for looking at the app. A
  `PREMAN_SCREENSHOT_DIR` on this machine is mounted into the box, so specs' screenshots land there
- `cargo xtask perf` - the budgets that need a window (`docs/performance.md`)
- `cargo xtask media [--theme <id>]` - re-record the README GIFs in `catppuccin-dark` into
  `apps/desktop/media/`; when every scene passes it copies them over `docs/media/`, which the
  README shows. Commit both in the same commit (records 080, 119)
- `cargo xtask evidence [--out DIR] [--scale 1|2] --spec ./media/<scene>.e2e.ts` - record one media
  scene in the headless box at 30 fps for a pull request's evidence video, into `DIR` and never
  into the repo (record 132; the local-testing skill's `ui-evidence.md`)
- `cargo xtask dist [--target T] [--out DIR]` - CLI binaries and archives into `target/dist`
- `cargo xtask npm <version> <binaries-dir> <out-dir>` - the npm packages from built binaries
- `cargo xtask codegen [--check]` - regenerate the themes, the website's tokens.css and the sandbox
  bundles; `--check` fails when a generated file is stale
- `cargo xtask verify` - everything a release needs, the way `ci.yml` and `release.yml` run it
- `bun run website`, `bun run website:build` - the docs website (`apps/website`) on a dev server, or
  built into `apps/website/dist/` with its broken-link check (record 120)
- `cargo run -p preman -- <args>` - run the CLI from source
- `bun install` - the TypeScript that remains: the CodeMirror island (`apps/web/island`), the
  sandbox's library bundles (`crates/preman-scripts/js`), and the e2e suites (`tests/e2e`, which
  `cargo xtask e2e` installs with `npm ci`)
- `bun run lint`, `bun run format:check` - ESLint and Prettier over that TypeScript and the docs

Tools: `dx` is dioxus-cli and its version must equal the `dioxus` crate's exactly (0.7.10 now); bump
both together. Bun builds the island and the sandbox bundles; Node runs WebdriverIO and the npm
packaging.

Never mark work done without a clean `cargo xtask check`, a green `cargo xtask cases` when the CLI
changed, the e2e suite a desktop change touches, and clean `lint` and `format:check`.

## Layout

```
Cargo.toml                       the one virtual workspace: one target/, one Cargo.lock, shared
                                 lints (unsafe_code forbidden) and the release profiles
crates/                          the engine; no crate here depends on preman-protocol or apps/
  preman-errors/                 PremanError and the exit codes
  preman-workspace/              discovery, resources, collections and groups, environments, links,
                                 atomic writes; vendor/ is the google protos every build ships
  preman-yaml/                   reading YAML, splicing one value into it, writing it back, schemas
  preman-json/                   the comment mask every body preman parses runs through
  preman-vars/                   scoped store, {{token}} interpolation, dynamic variables
  preman-scripts/                the pm sandbox on QuickJS; js/ holds pm.ts and build.ts, which
                                 bundles the libraries scripts may require into src/js/
  preman-auth/, preman-data/     auth rendering; --iteration-data rows (JSON, CSV)
  preman-tls/                    the --ssl-* layers and the rustls config both transports share
  preman-http/                   target and URL, bodies, cookies, redirects, compression, SSE
  preman-protobuf/, preman-grpc/ .proto loading as protobufjs did it; schema, target, server
                                 reflection, the unary call and the streaming call
  preman-grpc-fake/              test support only: a gRPC server with unary and streaming methods
                                 and server reflection, for the tests and the e2e suites
  preman-runner/                 run a selection end to end: scripts, interpolate, invoke, write back
  preman-report/                 the json, junit and xml reports of a finished run
  preman-api/                    what a front end calls: catalog, edits, mutations, inspect, lint,
                                 specs, select (the only ambiguity escape), watch, git, grep
  preman-postman/, preman-import/  Postman cloud migration; pasted curl and grpcurl commands
  preman-appearance/             themes, density, fonts; palettes/ are vendored upstream (NOTICE)
                                 and the generate-themes binary turns them into themes
  preman-history/                what preman sent, from the app, MCP or the CLI: types, and with
                                 `store` the history.sqlite file in the profile (record 095)
  preman-protocol/               the front ends' contract: engine-to-window messages
  preman-golden/                 test support only: replays recorded cases; tests/layering.rs
apps/cli/                        `preman`; render/ paints outcomes, lists and envs; tests/app_cases.rs
apps/desktop/                    `preman-desktop`, the Tauri shell; holds no workspace state
  src/hosts.rs                   one engine process per open workspace (record 068)
  src/engine_host.rs             that process: the app's own binary started without a window
  src/store.rs                   app data: workspaces, tabs, drafts, window bounds (record 074)
  src/diagnostics.rs             the one log file and the engine output tail (record 077)
  src/mcp/                       the MCP server agents call, and its `--mcp` stdio bridge (record 092)
  src/update/                    the app replacing itself: a signed manifest per target, the
                                 eligibility guards and the swap (record 075)
  src/traffic_lights.rs          the one module allowed `unsafe` (record 073)
  media/                         the README GIFs, recorded by `cargo xtask media`
apps/web/                        the page: Dioxus 0.7 on wasm, served by the shell (record 072)
  src/model/                     pure, no DOM: request fields, tabs, responses, search, perf
  src/style.rs                   the one module that writes tokens onto documentElement
  src/bridge.rs                  the page's side of the shell: window.__TAURI__ and the engine calls
  island/                        @preman/island: the CodeMirror island, app.css (the tokens and
                                 their why) and shell.css
apps/website/                    the docs website: Astro + Starlight, deployed to GitHub Pages by
                                 `website.yml` on a release (record 120). scripts/sync.ts turns
                                 docs/guide, docs/reference.md and the README index into its pages;
                                 its colours are tokens.css, which `cargo xtask codegen` writes
xtask/                           `cargo xtask`; `.cargo/config.toml` holds the alias
tests/cases/                     the CLI's recorded cases; `replay.sh` replays a build against them
tests/e2e/                       the desktop's WebdriverIO suites: specs/ (sample engine), live/
                                 (real engine), perf/, media/; launch.ts starts one app per spec
tests/fixtures/ws/               a real Postman workspace + .proto used by every suite
tests/fixtures/http-ws/          the HTTP workspace; `Legacy Http` in `ws/` is a skipped websocket
tests/fixtures/ssl/              committed certificates; regenerate with `generate.sh`
tests/support/big-workspace.ts   generates an N-request workspace in a temp dir; never committed
npm/                             the one npm package the CLI ships in: all five binaries + launcher
docs/decisions/                  the decision records
docs/migration/                  the port's archived paperwork
.github/workflows/               ci.yml gates every push; release.yml turns a `v*` tag into the
                                 CLI binaries, the npm packages, the desktop builds and their
                                 signed update manifests. The tag is the only version (record 081)
```

## Conventions

- `docs/decisions/` holds the records. Read the record before changing the process model, how
  files are written, what is recorded, or how the perf budget is read. Make a decision of that
  weight — one with a real alternative, or one the next reader would otherwise reopen — and add the
  next-numbered file from `TEMPLATE.md`, listed in the index, stating what it cost and not only what
  was chosen. Numbers are never reused; a reversal keeps its file and changes its status.
  `docs/migration/DECISIONS.md` numbers its ADRs separately; write them as `ADR-NNN`.
- `docs/design-system.md` says which token to reach for. Read it before adding a control, a
  toolbar or a list row. Tokens are configurable: `preman-appearance` owns the value and
  `apps/web/src/style.rs` writes it, so a height a virtualizer needs is read from the density
  tokens and never hardcoded, and a colour is a token and never a hex. Regenerate the themes with
  `cargo xtask codegen`; never hand-edit a generated file.
- The engine may not know what is in front of it: no crate under `crates/` depends on
  `preman-protocol` or on anything under `apps/`, and none prints, prompts or opens a window.
  Terminal and window concerns are arguments. `preman-golden/tests/layering.rs` checks the
  dependencies.
- The page may not reach the engine in process: `apps/web` depends on `preman-protocol` and
  `preman-appearance` only, and talks to the engine through the shell. That one rule is the whole
  architecture; if the page can call `run_selection`, the app becomes Postman.
- A crate must not force features on a shared dependency (`serde_json/arbitrary_precision`, say):
  in one workspace it changes every crate.
- No magic literals in logic: hoist to a named `const` at module scope.
- Errors are `PremanError` with an exit code and actionable `details`. Never return a bare string as
  an error, never swallow a cause.
- preman's own messages (`PremanError` text, details, hints) are byte for byte what they were;
  only text that comes from a library may differ (record 065).
- A YAML edit changes only the edited value and keeps the rest of the file byte for byte
  (record 069).
- Ambiguity is an error that lists the candidates - never guess what the user meant.
- Exit codes: `0` ok, `1` usage/config, `2` transport, `3` business `return_code`, `4` failed
  `pm.test`. Collection runs report the worst outcome in that order.
- Code that reads in parallel raises its errors in traversal order: keep each result in order and
  raise while emitting, so the first error is the one a sequential read would hit.
- Comments explain _why_ (especially deliberate deviations from Postman), not _what_.

## Tests

- Rust tests are named `given_x_when_y_then_z`; WebdriverIO specs read the same in words.
- Recorded goldens are the proof (record 066). A crate's `cases*.jsonl` and the CLI's
  `tests/cases` were recorded from the TypeScript and are never re-recorded from Rust. A new path
  in a recording is a token (`$ROOT`, `$USER_HOME`), never a changed value. The goldens do not
  compare error text; the `errors.jsonl` recordings and their cargo test do. The gRPC wire
  recordings and `preman-protobuf`'s converter cases are frozen: a change there adds a Rust test
  beside them.
- Progress and counters that depend on task interleaving are compared as phase order plus count,
  never by exact value.
- Prefer adding scripts/vars to existing fixtures over adding request files: several suites assert
  the exact 5-request list and its group statuses.
- Copy a fixture workspace to a temp dir before anything that writes to it.
- Nothing under `apps/`, `crates/`, `tests/` or `xtask/` reads a path outside the repository's
  own tree at build or test time.
- WebdriverIO (record 078):
  - each spec file gets its own app and throwaway profile (`tests/e2e/launch.ts`); a spec never
    relies on what another spec left;
  - motion is held while a spec runs, so a screenshot or a measurement never catches a transition;
  - a read of a `data-*` measurement waits until the page has written it;
  - a command that ends the app is sent without awaiting its reply;
  - a click that moves the body viewer retries while a body window is still loading.
- In Dioxus a key only remounts inside a list: to remount one element when a value changes, wrap it
  in a one-item `for`.
- A wait on `requestAnimationFrame` in the page needs a timeout (250 ms): a hidden page never runs
  one.
- Performance budgets live in `docs/performance.md` (record 079). The ones that are a function
  call are cargo tests (`cargo test --release -p preman-api --test perf`,
  `cargo test --release -p preman-web perf`); the ones that need a window run with
  `cargo xtask perf`. CI cannot hold the clock budgets, so a regression there is yours to catch
  locally.
