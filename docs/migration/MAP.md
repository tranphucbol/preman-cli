# Rust migration map

> Archived. The migration is finished and this file is history: paths in it are the names of their
> day (see [README.md](README.md)). What still governs the code is in
> [`docs/decisions/`](../decisions/README.md) from 063 on, and in [`AGENTS.md`](../../AGENTS.md).

**Status 2026-11-29: every phase done, A-E.** The Rust tree is the repository (ADR-066): `packages/`,
`test/`, Electron and their tooling are deleted, and CI and the release are Rust only. Final
verification from the main checkout on `rust-migration`: `cargo xtask verify` exit 0 (bun
typecheck/lint/format:check/test with the island's 54 tests, `codegen --check`, fmt, clippy in three
configurations, `cargo test --workspace` 1264 passed / 0 failed with every golden, the CLI's 741/741
recorded cases, WebdriverIO sample 13/13 and live 8/8 spec files). What is left is the user's:
merge `rust-migration` into `main` and push a `v*` tag (record 081).

Goal: preman as a pure Rust app, CLI and Tauri 2 desktop app with a Rust UI, the TypeScript kept
only as reference until the cutover. Branch `rust-migration`.

Read next: `DECISIONS.md` (the ADRs), `GLOSSARY.md`, `RULES.md` (`rust-anything rules .`),
`research/`, and `HANDOFF.md` when it exists. `PORT_MAP.md` is generated
(`rust-anything map --write`): the measured state; this file is the plan and the claims.

## Decisions

| ADR | Decision |
| --- | --- |
| 001 | Port the whole app, UI included |
| 002 | Tauri 2 is the desktop shell |
| 003 | Same bytes, except error text from libraries |
| 004 | Keep every external contract |
| 005 | npm with one package per platform |
| 006 | Stop after each wave |
| 007 | Switch at once |
| 008 | Work on the `rust-migration` branch |
| 009 | pm scripts run in rquickjs |
| 010 | Fix the two sandbox bugs |
| 011 | gRPC with protox, prost-reflect, tonic, rustls; HTTP with hyper |
| 012 | Keep the wire details we control |
| 013 | YAML edits change only the edited value |
| 014 | The UI is Dioxus 0.7 in Tauri's webview |
| 015 | CodeMirror 6 stays as a JavaScript island |
| 016 | One engine process per workspace |
| 017 | Our own updater, in Rust |
| 018 | Desktop on macOS, Windows and Linux |
| 019 | WebdriverIO drives the desktop app |
| 020 | New performance budgets for the Tauri app |
| 021 | README GIFs by screen capture |
| 022 | A repo ADR supersedes ADR 001 (written at the cutover) |
| 023 | Desktop builds: macOS arm64 + x64, Windows x64, Linux x64 |
| 024 | Linux ships as AppImage and .deb |
| 025 | The updater runs on macOS, Windows and AppImage |
| 026 | The Windows build is unsigned |
| 027 | Five CLI targets on npm |
| 028 | Port the test suites with their units |
| 029 | Traffic lights move live, through isolated unsafe in the app crate |
| 030 | Engine work leaves the page as typed intents (stub until the engine round) |
| 031 | Tauri keeps tree arrow keys, tab reorder and its selected-row shade |
| 032 | The live request is Rust state behind a JS wrapper |
| 033 | `expect.ts` and `vars/dynamic/` run as JS bundled from their TS sources |
| 034 | The Rust catalog reads request files in parallel, errors in tree order |
| 035 | Dynamic variables come from faker-js inside rquickjs |
| 036 | Script sandbox: en-US Intl shim, fresh built-ins per script |
| 037 | Broken environment YAML loads with no values, as today |
| 038 | Refused Postman Desktop upgrade: TS left crashing, Rust returns a transport error |
| 039 | One run thread owns sandbox, pools and events; events are `preman-protocol` types; warm thread in the desktop |
| 040 | Replay normalizes library error text in the cases |
| 041 | The CLI's interactive picker is drawn by `inquire` |
| 042 | Desktop native dialogs through `tauri-plugin-dialog`, behind one command |
| 043 | The CLI is lifted by hand; the 741 replay cases are its proof |
| 044 | npm platform packages under `@preman`; the Rust build does not block releases before the cutover |
| 045 | Engine hosts are processes of the app's own binary |
| 046 | Electron's `state.json` in place; one app per app data directory |
| 047 | The CLI's cases are replayed on macOS only |
| 048 | One signed manifest per target; the swap is the installer's own file |
| 049 | No Node diagnostics in the Rust app; panics are logged at `fatal` |
| 050 | Resources counts WebKit's helper processes by start time |
| 051 | The layout lives in `state.json` |
| 052 | Postman migration runs in the shell; import planning in the engine host |
| 053 | Script motion runs on the Web Animations API |
| 054 | The missing-font check measures a probe |
| 055 | The Tauri README GIFs are recorded on the macOS host |
| 056 | Banners leave through one presence wrapper |
| 057 | Reduced-motion specs override `matchMedia` |
| 058 | The sidebar slides by script and unmounts once shut |
| 059 | The title bar drags through the page, not Tauri's drag region |
| 060 | `Select` draws its own list, like Radix |
| 061 | One popover module places every menu |
| 062 | The editor keeps its per-request remount; underline and response tab carry over |
| 063 | The method picker is the command palette's dialog |
| 064 | Motion specs hold the animation and set its time |
| 065 | Select dismissal follows Radix, focus included |
| 066 | The Rust tree becomes the repository: root workspace, crates/ + apps/, merges, golden tests, xtask, TS deleted before cutover |
| 067 | Until E2, Rust tests ran per crate (ended by E2: `cargo test --workspace` is the one command) |
| 068 | The desktop binary is `preman-desktop` in `target/`; bundles keep `mainBinaryName = preman` |
| 069 | `preman-golden` replaces `rust-anything gate`: every recorded corpus replays as a cargo test, same counts |
| 070 | Recordings name locations with `$ROOT`-style tokens; path rewrites are mechanical, values never change |
| 071 | Run events live in `preman_runner::wire` behind the `engine` feature; protocol re-exports them |
| 072 | `preman-golden/tests/layering.rs`: no crate depends on `preman-protocol` or `apps/` |
| 073 | Node-API builds and ADR 062 loading deleted; updater is `apps/desktop/src/update/` |
| 074 | `preman-data` reads out-of-range JSON numbers as Infinity without `arbitrary_precision` |
| 075 | Until E4, TS packages read moved inputs through `@preman/island` / `@preman/scripts-js` and re-export shims |
| 076 | Parity tests against TS become frozen goldens; no Rust test reads TS source |
| 077 | `cargo xtask` is std-only and shells out to the existing tools |

## Research

| Topic | File | State |
| --- | --- | --- |
| Running Postman JS scripts from Rust | `research/script-engine.md` | done |
| Dynamic gRPC, TLS and HTTP | `research/grpc-and-http.md` | done |
| YAML editing and zod | `research/yaml-and-schemas.md` | done |
| Rust UI in Tauri 2, editor, testing | `research/desktop-ui.md` | done |

## Units

States: `open`, `claimed by <session> <date>`, `done (<gate>, <replay>)`. Waves come from
`rust-anything analyze --whole-app`; a unit's imports are in earlier waves.

### Phase A: record and front door

| Step | State |
| --- | --- |
| `app record` the CLI (every command, error paths, traps) | done (741 cases in `app-cases/`: 426 inputs, 15 doc examples, 300 traps) |
| `app replay` against the original: 100% | done (741/741) |
| `app front-door`: clap parser, everything falls back | done (`apps/cli`, 741/741, fallback 100%) |

### Phase B: core and CLI

| Wave | Unit | Lines | State |
| ---: | --- | ---: | --- |
| 0 | `packages/core/src/errors.ts` | 20 | done (`preman-errors`, plain crate: bridge refuses a class extending Error, so no gate; cargo tests) |
| 0 | `packages/core/src/json/` | 71 | done (`preman-json`, gate, 498/498) |
| 0 | `packages/cli/src/postman.ts` | 15 | done (`preman-cli-postman`, gate, 1/1, macOS branch only recorded) |
| 1 | `packages/core/src/data/` | 80 | done (`preman-data`, gate, 496/496) |
| 1 | `packages/core/src/tls/` | 191 | done (`preman-tls`, gate, 710/710, at its size limit; rustls glue in plain `preman-tls-rustls`: `secureContextOptions`/`httpsRequestOptions` = `client_config`, `grpcChannelCredentials` = `client_config` with h2 ALPN in wave 4) |
| 1 | `packages/core/src/vars/dynamic/` | 302 | done (`preman-vars-dynamic`, gate, 2231/2231; faker generators run as faker-js in rquickjs per ADR-035: `preman_scripts::FakerSource`) |
| 2 | `packages/core/src/vars/` | 211 | done (`preman-vars`, gate, 981/981; `Template`, `resolveList` cargo-tested only: not bridgeable) |
| 3 | `auth/` + `http/` + `scripts/` + `workspace/` (tangled, one piece) | 3995 | split: `workspace/` done (`preman-workspace`, gate, 1538/1538 incl. 3 known diffs; `fileReader`, `resolveCollisionWith`, `loadResources`, `setKeyedValues` Rust-only, not bridgeable), `auth/` done (`preman-auth`, gate, 1154/1154), both on the new shared `preman-yaml` (YAML parse/emit/edit + zod checker, cargo tests); `scripts/` done (`preman-scripts`, plain crate on rquickjs, 119 cargo tests, not wired; workspace converts into `chain::ScriptGroup`, `http/` implements `send::HttpPort`); `http/` done (`preman-http`, gate, 969/969, 145 cargo tests incl. 57 Node wire cases and 89 TS-written errors; `HttpEngine` implements `send::HttpPort`; own HTTP/1.1 transport, no connection reuse yet, ADR-011 amendment) |
| 4 | `packages/core/src/grpc/` | 476 | done (`preman-grpc`, gate, 282/282 with 1 ADR-003 known diff, coverage 100%; plain `preman-grpc-client` (hyper HTTP/2 unary client, 39 grpc-js wire scenarios) and `preman-protobuf` (protobufjs port, 774 conversions); bench 2.5x slower through napi, so a library for the runner, not enabled) |
| 4 | `packages/core/src/postman/` | 892 | done (`preman-postman`, gate, 118/118, coverage 85%; bench 7.9x slower through napi, so a library for wave 5 `api/migrate.ts`, not enabled) |
| 5 | `api/` + `command/` + `import/` + `runner.ts` (tangled, one piece) | 5250 | read side done as plain ports in `preman-api` (catalog, mutate, variables, preview, grep, git, watch; cargo tests against TS-generated fixtures, `mutate` errors byte-identical); done. Split: 5a done: `runner.ts` + `api/{run,events,bodies}` in plain `preman-runner` (20/20 TS runSelection scenarios, 5/5 protocol runs, 56 ported Vitest cases), `api/{select,selection}` in `preman-api` (14 tests); 5b done: `api/{lint,protos,specs,import,command,migrate,inspect,environments}` + `command/` as `preman-api` modules (`tests/recorded.rs`, 537/537 TS-recorded scenarios incl. 134 errors and every file written), `import/` as bridged `preman-import` (gate, 756/756, 185 TS errors replayed; 1.1x slower through napi, not enabled) |
| 6 | `packages/core/src/report/` | 241 | done (plain `preman-report`: json, junit, xml, origin; 6 cargo tests + replay; desktop report export uses it) |
| 6 | `packages/cli/src/import.ts`, `prompt.ts` | 147 | done (`apps/cli`; TTY picker on `inquire`, see open questions) |
| 7 | `packages/core/src/index.ts` (the library surface) | 149 | done (`crates/preman-core` = `preman-core`, re-exports the surface in `index.ts` order, a test names every item; shape differences listed in its crate doc) |
| 8 | `packages/cli/src/render/` | 665 | done (`apps/cli`, own picocolors copy) |
| 9 | `packages/cli/src/progress.ts`, `reporters/` | 158 | done (`apps/cli`) |
| 10 | `packages/cli/src/main.ts` | 503 | done (`apps/cli`, wired with `app wire . apps/cli --command preman --command copy ... --command run`, kill switch `RUST_ANYTHING_UNIT_CLI=original`; replay 730/741, fallback 0%) |
| 11 | `packages/cli/src/bin.ts` | 24 | done (`apps/cli` main hands every argv to `preman::run`) |

`packages/core/src/native/`, `vite.*.ts` and the build scripts are not ported: they exist to load
Rust from TypeScript and go away with the lift.

### Phase C: desktop

| Wave | Unit | Lines | State |
| ---: | --- | ---: | --- |
| 7 | `packages/desktop/src/engine/` (Tauri commands and channels) | 1151 | done: read side of `host.ts` done (`preman-api/src/host.rs` + `app/src/live.rs`, opened from `PREMAN_WORKSPACE`; save, mutations, watcher, git status); runs, protos and bodies still on the stub. Engine round 2 done: commands async, host reads outside its lock, run seam `app/src/runs.rs` (`Runner` trait, Electron's 32 ms / 500-frame batching), live wdio suite `e2e/live` (`wdio.live.conf.ts`) on a copy of `test/fixtures/ws`. Desktop runs done: `app/src/run_live.rs` (`LiveRunner`, port of `startRun`) on `preman_runner::RunThread`, cancel through `AbortSignal`, app `bodies.rs` gone, live wdio `e2e/live/run.e2e.ts`. Desktop protos done: `app/src/protos.rs` (`list-methods`, `message-skeleton`, specs, collect/plan/apply/remove specs, link checkout, plan-command, run-report) on `preman_api::protos::ProtoCache`; `app/src/reports.rs` keeps the newest 20 run results and writes reports with `preman-report`; native dialogs behind one `dialog` command. Desktop finish done: `plan-import` and import phases in the engine host, Postman migration in the shell (`app/src/migration.rs`, ADR-052), live log stream and resource sampler (`app/src/diagnostics.rs`, `app/src/resources.rs`) |
| 8 | `packages/desktop/src/preload/` (replaced by Tauri IPC) | 416 | done (desktop-main): replaced by commands and events, mapping table in `handoff/desktop-main.md` |
| 9 | `packages/desktop/src/main/update/` | 493 | done (desktop-update): `crates/preman-update` (`preman-update`: manifest, eligibility, swap scripts, updater; cargo tests run the real sh scripts), `app/src/updates.rs` (ureq host, commands, `update-state` event, menu item), `ui/src/update.rs` (title bar chip, Settings Updates section) + `ui/src/model/update.rs`, wdio `e2e/specs/update.e2e.ts`; per-target manifests and `scripts/update-payload.sh` in `release.yml`, ADR-048. Open: the packaging job must upload `desktop-update-<platform>-<arch>` artifacts from `update-payload.sh` |
| 9 | `packages/desktop/src/renderer/appearance/` | 419 | done (`crates/preman-appearance`, cargo tests + `tests/parity.rs`; no rust-anything gate: not bridgeable) |
| 10 | `packages/desktop/src/main/` | 1415 | done except `update/` (desktop-main): `app/src/{main,store,diagnostics,hosts,engine_host,lifecycle,window,menu,dialogs}.rs`, ADR-045/046; not ported: `resources.ts` sampler, `logstream.ts` live tee, Postman migration handlers, Settings Diagnostics tab |
| 10 | `renderer/appearance/themes/` (regenerate from palettes) | 3099 | done (Rust generator, 43/43 themes token-identical, `generate-themes --check`) |
| 11 | `packages/desktop/src/renderer/model/` | 2410 | done as plain ports in `apps/web` (request, body, response, stream, auth, format, comments, runs, opening, destination, breadcrumb, tabs; cargo tests per ADR-028, no gate: nothing in TS calls them) |
| 11 | renderer `stores/`, `ui/`, `panes/`, root (rebuilt, ADR-001) | 12974 | done: Sidebar, TreeFilterBox, TabStrip, RequestEditor (all sub tabs), ResponsePane (body viewer, stream viewer, failure), ConsoleDrawer, dialogs, drafts, env picker, skeleton, rename/delete prompts, `+` button done on the stub engine (ADR-030); `{{token}}` pills, body Preview, collection/folder editor, variables overlay, stream viewer virtualization done (engine round 2); command aside, runner and Manage protos overlays done (desktop protos round); desktop finish done: Import and Migrate windows, workspace search, ⌘K palette, Settings tabs (Appearance, Protos, Diagnostics with Updates, Resources), orphaned tabs, degraded banner, sidebar resize + layout (ADR-051); find bar covered by specs; parity audit in `handoff/desktop-finish.md`. Desktop polish done: 43 theme swatch cards, density px sub-label, font hint wording, measured missing-font check (ADR-054), overlay crossfade and console call detail on `ui/src/motion.rs` (ADR-053); parity audit re-run in `handoff/desktop-polish.md`. Desktop motion done: banner enter/leave at all 11 sites (ADR-056), tab underline slide, sidebar width slide (ADR-058); deviations in the ADR-006 amendment after ADR-058. Done |
| - | `test/app/` harness and perf budgets replacement | - | harness part done (desktop-main: `e2e/launch.ts`, one app and throwaway profile per spec file, flakes fixed, 3 green runs); perf budgets done (packaging: `bun run tauri:perf` 9/9, cargo perf tests in preman-api and preman-web, `docs/performance.md` Tauri section) |

### Phase D: lift and cutover

| Step | State |
| --- | --- |
| `app lift`: fallback rate 0, every unit gated | done by hand (ADR-043, cli-hand-lift): `apps/cli` is the pure binary (`main` calls `preman::run`; fallback, kill switch and clap gone, manifest `lifted: true`); replay 741/741 on macOS (from this checkout after merge), 734/741 on Linux (platform-only, ADR-047); trycmd subset `apps/cli/tests/app_cases.rs` 175 cases. `preman --version` 4.5 ms vs Node 108 ms; binary 17.9 MB (14.9 MB stripped) |
| npm platform packages and Tauri bundles in `release.yml` | npm platform packages done (`npm/{launcher.cjs,pack.mjs}`, `release.yml` jobs `cli` + `npm-cli`, `PREMAN_CLI: typescript\|rust`, ADR-044; `cli` job non-blocking while `PREMAN_CLI` is `typescript`, done in cli-hand-lift); CI replay job done (`ci.yml` `cli-replay`, macOS, ADR-047); Tauri bundles done (packaging: `desktop-tauri` job, 4 ADR-023 targets, `PREMAN_DESKTOP: electron\|tauri`; orchestrator added the update payload upload and made `tauri` drop the Electron build and sign the Tauri manifests, so the cutover is the two switches); only the macOS arm64 leg proven locally |
| Repo ADR superseding `docs/decisions/001-electron-not-tauri.md` (ADR-022) | done: `docs/decisions/063-rust-and-tauri-replace-node-and-electron.md`, 001 marked superseded, index rows 062 and 063 |
| `rust/cutover.sh` | done: `verify` (repo checks, CLI replay 741 + trycmd, desktop crates + `tauri:test`), `switch` (flips `PREMAN_CLI=rust`, `PREMAN_DESKTOP=tauri`, commits), `publish <tag>` (merge into main, push, tag; asks first). Only the user runs it |

### Phase E: the Rust tree becomes the repository (ADR-066)

| Step | Scope | Status |
| --- | --- | --- |
| E1 | Root workspace; `git mv` into `crates/preman-*`, `apps/{cli,desktop,web}`, `tests/cases`, `tests/e2e`, `npm/`; rename packages; one lockfile; every path reference fixed | done 2026-11-29 (`handoff/layout-move.md`): one root workspace and lock, crates/ apps/ tests/ npm/; CI desktop tests, Vitest 2420, tauri:test 13/13 + 8/8 green; app cases re-recorded with the weekday/date masked (`httpdate`) |
| E2 | Delete the napi era, promote `src/port/`, golden harness for every `cases.jsonl`, merge the pairs, run events into `preman-runner` | done 2026-11-29 (`handoff/phase-e2.md`): napi gone; `crates/preman-golden` replays every corpus at the old gate counts (ADR-069/070); merged tls-rustls, vars-dynamic, grpc-client, cli-postman into their partners, `preman-update` into `apps/desktop/src/update/`, deleted `preman-core` and `preman-read-request-header` (ADR-073); run events in `preman_runner::wire` (ADR-071) fenced by `layering.rs` (ADR-072); `cargo test --workspace` one command (1234 tests); replay 741/741, Vitest 2410, e2e 13/13 + 8/8 after merge |
| E3 | Build-time inputs out of `packages/` (island sources, app.css, expect.ts, faker vars, google protos, palettes, credentials.ts parity); `cargo xtask` replaces package.json scripts and build.sh | done 2026-11-29 (`handoff/phase-e3.md`): fixtures in `tests/fixtures`, island + app.css in `apps/web/island` (`@preman/island`), sandbox JS in `crates/preman-scripts/js` (`@preman/scripts-js`), google protos in `crates/preman-workspace/vendor`, palettes in `crates/preman-appearance/palettes`; parity tests frozen (ADR-076); `cargo xtask` (ADR-077) replaces build.sh and `tauri:*`; replay 741/741 after merge |
| E4 | Delete `packages/`, `test/` TS suites, Electron, Vitest/TS tooling; CI and release Rust only; docs (`docs/migration/`, ADRs, AGENTS.md, README); cutover.sh = merge + tag | E4a (delete the TypeScript and Electron, CI and release Rust only, `cargo xtask verify`) and E4b (this paperwork moved to `docs/migration/`, live decisions as repo records 064-082, AGENTS.md, README and `docs/` for the Rust repository; `handoff/phase-e4b.md`) — done 2026-11-29, see merge notes |

## Orchestration

This session orchestrates; each piece of work runs in its own session, worktree and branch off
`rust-migration`, and is merged back here after review. Sub-sessions never edit this file, write
notes to `handoff/<task>.md`, and return open questions to the orchestrator. Desktop foundation
(Tauri 2 + Dioxus shell, window chrome, CodeMirror island, WebdriverIO smoke test) is done in
`rust/desktop/{app,ui,web,appearance,e2e}`, merged 2026-11-28 (see `handoff/desktop-foundation.md`).
Round 2 (live traffic lights, `crates/preman-protocol` = `preman-protocol`, sidebar, filter box, tab
strip, intent stub) merged 2026-11-28 (see `handoff/desktop-round-2.md`). Round 3 (request editor,
response pane, console, stub engine with `bodies.rs` = Rust `BodyStore`) merged 2026-11-28 (see
`handoff/desktop-round-3.md`). Engine round (live engine on `preman-api`, YAML in-place edits,
conflict banner) merged 2026-11-28 (see `handoff/desktop-engine.md`). Round 4 (CLI waves 6-11 as
`apps/cli` + `preman-report`, wired through the front door; desktop protos, runner overlay, command
aside, native dialogs, report export) merged 2026-11-28 (see `handoff/cli-front-door.md`,
`handoff/desktop-protos.md`).

## Open questions

- Folder reorder in Electron likely broken (`host.ts` -> `reorderSiblings` doubles
  `.resources/definition.yaml`): report to the user as an upstream bug; the Rust port fixes it.
- HTTP connection reuse: the Rust transport dials every request (a TLS handshake per HTTPS
  request; ~390 us vs Node's ~128 us per local GET). Settled: the runner (wave 5) owns a keep-alive
  pool and passes it into `HttpInvokeOptions`.
- Bundled google protos for a Rust binary: settled in packaging. `bundled_proto_root()` looks
  beside the executable, then `../Resources` (macOS), then `../lib/preman` (Linux), then the
  checkout; `copy` prints that path. protox's well-known types match protobufjs's for every type a
  request uses; `type.proto`, `api.proto` and `descriptor.proto` differ by protobuf release
  (recorded in `handoff/packaging.md`, no action). The TypeScript cannot load a proto importing
  `google/protobuf/api.proto` alone and a few pairs; the Rust loads them (left better).
- `read-request-header-rs` keeps its own yaml-rust2 parser. Done in E2: the crate is deleted with
  ADR 062's native loading; its 1316-case corpus replays through `preman-workspace` (ADR-073).
- Desktop wasm size: settled in packaging, budget 2.5 MiB wasm and 3.5 MiB for the whole embedded
  page (2.36 MB and 3.24 MB measured), asserted by `bun run tauri:perf`.

- `app replay` 730/741 with the CLI front door: 11 cases differ only by library error text
  (ADR-003: YAML parser, V8 vs QuickJS, OpenSSL/grpc-js vs rustls) or by the ADR-013 write
  (`env-set-crlf-file`: TS rewrites CRLF as LF and folds two blank lines, the splice keeps both).
  Settled by ADR-040 and done in the lift round: six named masks in `app-cases/rust-anything.json`,
  741/741. `run-grpc-script-modules.stderr` came out as `...` in the re-record (the recorder's two
  runs differed under load) and was restored by hand to the exact stderr; check the noise list after
  any later `app record`.
- The CLI's TTY picker is drawn by `inquire`, not `@inquirer/prompts` (same messages and filter,
  different look; no replay case reaches it): accepted, ADR-041.
- Native dialogs in the Tauri app (`tauri-plugin-dialog` behind one `dialog` command) cannot set
  button labels ("Search here", "Link to this" read "Open"): accepted, ADR-042.
- The packaged Tauri `.app` ships `vendor/google-protos` (61 files, 452 KB, `bundle.resources`);
  `desktop-tauri` checks every bundle carries it. Done in packaging.
- Desktop size and launch budgets (ADR-020): settled in packaging, `docs/performance.md` "The Rust
  desktop (Tauri)": launch to first row 1200 ms from spawn (800 in the page; measured 867-879),
  5000 requests 4000 ms (1480-1810), idle memory of every process 350 MB (188-267; Electron ~370);
  .app 18.13 MiB, DMG 10.4 MB.
- Desktop diagnostics leftovers: Settings Diagnostics tab, live log stream and the resource sampler
  (Electron-only metrics) are not ported. Settled (ADR-006 amendment, orchestrator): port all three;
  the sampler measures the shell, each engine host and the webview. Done in desktop-finish
  (ADR-049, ADR-050).
- Live `lifecycle.e2e.ts` quit-and-relaunch flaked once under load (session snapshot not written
  before quit); watch it in the final runs. Desktop-finish merge: sample 10/10, live 8/8 green.
  Final runs 2026-11-29 (three full `tauri:test` runs incl. `cutover.sh verify`): did not recur.
- `@wdio/tauri-service` removed from `tests/e2e/package.json` in packaging.
- README GIFs for the Tauri app (ADR-021) not recorded: two of the three scenes need the command
  palette and the import window. Settled (orchestrator): record them in the round after
  desktop-finish, once its parity audit says whether the palette is ported. Palette and import
  window ported in desktop-finish; claimed by desktop-polish 2026-11-28. Done: `bun run tauri:media` (now `cargo xtask media`)
  writes `apps/desktop/media/` on the macOS host (ADR-055); `rust/cutover.sh switch` copies them
  over `docs/media/`.
- Desktop-polish found three Electron motions the parity table did not list (banner enter/leave,
  tab underline slide, sidebar width slide). Settled (ADR-006 amendment): port them; claimed by
  desktop-motion 2026-11-28. Done (ADR-056 to ADR-058).
- `ci.yml` has no job that builds or tests `rust/desktop`, so a release would be the first Linux and
  Windows compile. Settled (orchestrator): add an Ubuntu 24.04 job (cargo fmt, clippy, test for
  `rust/desktop`, wasm clippy) in the final round, sketch in `handoff/packaging.md`. Done: `ci.yml`
  job `rust-desktop` (fmt, `build.sh web`, clippy workspace + `e2e` feature + ui on wasm32, tests);
  Windows still compiles first in the release, as the CLI's Windows leg does.

## Merge notes

- `rust/packaging` merged 2026-11-28 (8910ebf, handoff `handoff/packaging.md`; one conflict in
  `release.yml`, both blocks kept). Orchestrator added to `desktop-tauri` the `update-payload.sh`
  step and `desktop-update-<target>` artifact, and made `PREMAN_DESKTOP: tauri` skip the Electron
  `desktop` job, its `mac` download and manifest, and sign the Tauri manifests (darwin-arm64 as
  `update-manifest.json`); under `electron` no Tauri manifest is signed. Checks here: release
  profile `apps/cli` 11,958,352 B (fat LTO, cgu 1, strip; 1m44s), `app replay` 741/741,
  preman-workspace tests pass from the main checkout (its lib test reads the checkout path, so it
  fails in a worktree only), actionlint clean. `bun run test` timing of `buildCatalog` 1000 fails
  under load only (passes alone; `PREMAN_SKIP_PERF=1` green).

- `rust/desktop-update` merged 2026-11-28 (f8e3734, fb734b5, ae95344; handoff
  `handoff/desktop-update.md`). Checks here: rust/desktop fmt + `cargo test --workspace`, repo
  typecheck/lint/format, `bun run tauri:test` sample 10/10, live 4/5 on the first run
  (`lifecycle.e2e.ts` quit-and-relaunch: "the session was never written", with two other rounds
  building on the machine), then that spec 9/9 twice alone. Untested on real Windows/Linux: the
  PowerShell swap (text only) and the AppImage swap (sh tests on macOS). Packaging must upload
  `desktop-update-<platform>-<arch>` from `scripts/update-payload.sh`; the cutover signs the Tauri
  arm64 zip as `update-manifest.json` so Electron arm64 users move over (ADR-007, ADR-048).

- `rust/cli-hand-lift` merged 2026-11-28 (a1c0e7e; handoff `handoff/cli-hand-lift.md`). Checks here:
  `apps/cli` cargo build + trycmd test, `bun run build`, `app replay` 741/741. Orchestrator
  settled its questions: macOS-only replay (ADR-047); `[profile.release]` strip/LTO goes to the
  packaging round; `cli-replay` runs on every push (no path filter); the dead `switch` field stays
  (rust-anything 5.0.1 requires it).

- `rust/desktop-main` merged 2026-11-28 (5b17bc5, 919dd6e, 52ab0cf, e70c716): Electron's
  `state.json` read and written in place (`PREMAN_PROFILE_DIR` overrides; fixture
  `app/tests/fixtures/electron-state.json` from a real Electron 43.4.1 profile), diagnostics per repo
  ADR 035/036, engine host processes (ADR-045), lifecycle, single instance, menu, session snapshot
  (`ui/src/persist.rs`), workspace switcher, host-failure banner; `@wdio/tauri-service` dropped for
  `e2e/launch.ts`; `live/lifecycle.e2e.ts` 9 tests. Checked from the main checkout: rust/desktop
  cargo tests (app 47, protocol 21, appearance 24+4), fmt, repo checks clean, `bun run tauri:test`
  sample 9/9 + live 5/5. Orchestrator settled its questions 1-2 in ADR-046 (keep unknown keys;
  single instance on every OS). Deviations: `null` shared proto root leaves the env var alone;
  throwaway-profile logs under `<profile>/logs`; OS/library message text (ADR-003); non-blocking
  warning box; startup line names tauri/webview; large bodies cross a pipe as JSON (one copy).

- `rust/cli-lift` merged 2026-11-28 (2cddd77: ADR-040 re-record with masks `grpcjsnoconn`,
  `opensslkey`, `openssltls`, `v8notfunction`, `v8syntax`, `yamlerror`; `env-set-crlf-file` input
  has one blank line; `crates/preman-core`; `npm` launcher and pack script, installed from packed
  tarballs only the matching platform package lands, launcher passes version, exit codes and
  signals; `vendor/google-protos` beside the binary in every package and archive; `release.yml` jobs
  `cli` (5 targets, static Linux check, `--version` = tag) and `npm-cli` (platform packages before
  `preman`, skips versions npm has), actionlint clean). Orchestrator replayed from rust-migration:
  741/741, fallback 0%. Every bridged crate's `rust-anything.json` `root` is the main checkout, so
  `gate` run from a worktree checks the main checkout's TypeScript.

- `rust/cli-front-door` merged 2026-11-28 (44ac891: `apps/cli`, `preman-report`, `apps/cli` hands
  every argv to `preman::run`). Fixes to preman's own messages in other crates found by replay:
  `lint --json` key order (preman-api), Node `ENOENT` text for iteration data (preman-data),
  `lstat` error names the first missing path part (preman-workspace), script timeout reads
  `failed: Error: Script execution timed out after Nms` (preman-scripts; `handoff/wave-3b-scripts.md`
  quotes the old text). Checks here: preman-workspace gate 1538/1538, `app replay` 730/741 with
  fallback 0% (`env -u CI -u FORCE_COLOR -u NO_COLOR`), `preman list` ~11 ms vs ~182 ms in Node.
  Gaps (ADR-003/004 risk, small): `protos` group order approximates ICU `localeCompare`; JS-only
  quirks not copied (`--reporter constructor`, integer-like keys sorting first in `--var` and saved
  vars); CLI Vitest suites not ported one by one (23 apps/cli tests + replay). Details in
  `handoff/cli-front-door.md`.

- `rust/desktop-protos` merged 2026-11-28 (9c8ec19 engine, 1d217f7 overlays, command aside, native
  dialogs). Orchestrator then replaced its `UnportedWriter` with `CoreWriter` on `preman-report`
  (`app/src/reports.rs`) and made `e2e/live/protos.e2e.ts` export a JSON report through a queued
  dialog answer. Checks here: preman-desktop 33 tests, ui 291, protocol 18, clippy and fmt clean,
  `bun run tauri:test` sample 9/9 + live 4/4 (second run; see the flake question). wasm 2,280,369 B
  (785,950 gzip), editor.js unchanged. Parity: `app/src/testdata/host-protos.json` (re-record with
  `apps/desktop/scripts/record-host-protos.ts`). Details in `handoff/desktop-protos.md`.

- `rust/desktop-runs` merged 2026-11-28 (875b2c3 preman-runner `prepare`/`execute` +
  `RunThread`; e1a7352 app `LiveRunner`, abort-signal cancel, shared `BodyStore`). Conflict only in
  `rust/desktop/Cargo.lock` (took theirs, rebuilt). Checks here: preman-runner cargo tests
  release pass, rust/desktop workspace tests pass (app 30), clippy with and without `--features
  e2e` and fmt clean, `bun run tauri:test` sample 9/9 + live 3/3 (see open question on the flake).
  Orchestrator settled: ADR-039 amendment (one warm thread, cold threads for overlapping runs).
  Not measured: release binary size and launch time with preman-runner. Details in
  `handoff/desktop-runs.md`.

- `rust/desktop-engine-2` merged 2026-11-28. Checks here: preman-api 89 tests, rust/desktop
  workspace 345 tests, `bun run tauri:test` sample 9/9 spec files + live 2/2 (16 passing), repo
  checks clean. Frame timings on an unlocked screen: launch to first row 412 ms warm, catalog to
  first row 18 ms (5000 requests: 24 ms), sidebar scroll median 17 ms / worst 26 ms, filter
  keystroke 24-33 ms; wasm 2.10 MB (724 KB gzip), editor.js 779 KB. Orchestrator settled: the
  runner adapter hands preman-runner an abort handle (not polling); intent queue recorded in
  ADR-030. Only difference to Electron screenshots: no git branch in the status bar (copy was not
  a repo). Details in `handoff/desktop-engine-2.md`.

- `rust/wave-5a-runner` merged 2026-11-28 (new plain `preman-runner`; select/selection in
  `preman-api`; keep-alive `ConnectionPool` in `preman-http`; `preman-data` napi bindings and
  `serde_json/arbitrary_precision` behind a default `napi` feature, `port::load` public). From this
  checkout: `record/run-selection.ts` re-recorded (20 scenarios), preman-runner cargo tests pass
  (replay 20/20, protocol 5/5, events 37, bodies 19), clippy/fmt clean; gates preman-http 969/969
  and preman-data 912/912; preman-api 87 tests. Bench (release, median of 30): one request 12.9 ms
  vs TS 6.3 ms, group of 9 60 ms vs 21.5 ms, the gap is sandbox/chai/library loading and fresh
  realms (ADR-039). Deviations (ADR-003): a gRPC call rejected before sending throws with no
  details (TS put the stack there); `preman-data` without `napi` reads `1e999` in iteration data
  as a parse error, not Infinity; HTTP pool lives per run thread, not per process (desktop keeps a
  warm thread, ADR-039). Commands in `handoff/wave-5a-runner.md`.

- `rust/wave-3c-http` merged 2026-11-28 (`preman-http`, new plain `preman-tls-rustls`). Gates from
  this checkout: preman-http 969/969 (size 2.9x), preman-tls 710/710, preman-workspace 1538/1538
  (ADR-037 applied, its 3 known diffs gone), preman-json, preman-vars, preman-auth pass; cargo
  tests preman-scripts 119, preman-tls-rustls 7, preman-workspace 78, preman-api 73; desktop
  workspace checks. Bench through napi 6.6x slower (only `normalizeKeyValues` 1.4x and `CookieJar`
  1.1x faster): library, not enabled. Settled copies: `TlsCertInput` in `preman_tls::certs`,
  `ScriptOrigin`/`ScriptLevel` in `preman_workspace::port::files` (`ScriptGroup.kind` is now
  `GroupKind`). `preman-json` bindings moved behind a default `napi` feature. Wire fixtures are
  Node 22's bytes: re-run `record/wire.mjs` after a Node upgrade. Commands in
  `handoff/wave-3c-http.md`; re-rooting needs only `rust-anything.json`. Library or engine text
  differences (ADR-003/012): zone-less ISO dates in cookies read as UTC; all-addresses-refused
  `localhost` gives the first ECONNREFUSED text (Node 22: empty); an unjoinable redirect
  `Location` returns `Invalid URL` instead of throwing; `utf16le` lone surrogates decode lossily;
  GraphQL variable parse errors are serde_json's; a missing client certificate is rustls's text.
  Each `pm.sendRequest` runs on its own OS thread.

- `rust/desktop-engine` merged 2026-11-28 (orchestrator committed the sub-session's work as
  d49e6d3): `preman-api` 73 cargo tests, `preman-yaml` 28 (new `edit_in.rs`: set/delete one
  field in place), app 23, ui 262, `bun run tauri:test` 9/9 spec files (35 passing, 6 skipped;
  round 3's "40" was a miscount). 5000-request catalog 230-280 ms (ADR-034). Found a likely TS bug:
  `host.ts` passes a folder's definition file to `reorderSiblings`, which appends
  `.resources/definition.yaml` again, so folder reorder probably fails in Electron; the port passes
  the directory (report upstream). Risks: one lock around every engine call, so a slow `git status`
  (up to 5 s) can delay a save; watcher paths are mapped back to the root as given, so a root
  reached through another symlink makes own saves look external; no e2e spec runs on a real
  workspace yet. Catalog revision restarts at 1 after a mutation, as in `host.ts`.
- `rust/phase-a-front-door` merged 2026-11-28. Recorded again from this checkout with
  `PREMAN_NATIVE=off` (the first recording had literal `date:` headers, written before the
  `httpdate` rule existed) and a new `grpcdeadline` rule (grpc-js timing text, ADR-012). Record and
  replay commands are in `handoff/phase-a.md`; add `--normalize 'grpcdeadline=Deadline exceeded
  after [^\n]*'`, and keep `PREMAN_NATIVE=off`, `CI`, `FORCE_COLOR` and `NO_COLOR` unset for both.
  With the native `readRequestHeader` on, `list-broken-request-file` differs by YAML library error
  text (ADR-003). Settled from the handoff: written files that a Rust port writes differently
  become known diffs citing ADR-013; the Rust binary reports the `package.json` version (or
  `PREMAN_VERSION` at build time); `copy` prints wherever the binary's bundled google protos are;
  a CI replay job runs with `env -u CI` and joins CI in Phase D.

- `rust/desktop-round-3` merged 2026-11-28: `bun run tauri:test` 9/9 spec files, 40 passing, 6
  skipped (4 screenshot specs on demand, 2 sidebar frame timings skip on a hidden page). Blocking
  time: tab switch median 4-7 ms (Electron 4.7), keystroke median 2 ms (Electron 6.1); 5 MB body
  data to first window 9-11 ms. Protocol fixtures recorded from real `runSelection` runs, round
  trips byte-identical. Waits on an animation frame give up after 250 ms; `wdio.conf.ts` turns CSS
  transitions off only on a hidden page; WebDriver key presses are untrusted, so specs click submit.
  Stub saves write no files. Editor events reach Rust one task later: flush, yield once, then read.

- `rust/wave-3a-workspace` merged 2026-11-28 (`preman-yaml`, `preman-workspace`, `preman-auth`).
  Bench through napi: workspace 3.9x slower (file readers 1.5-2.2x faster, entry/group crossings
  slow), auth 1.7x slower: libraries for `http/`, `grpc/` and the runner, not enabled. `diff` does
  not compare error text, so each crate replays a TS-written `tests/errors.jsonl` in cargo tests
  (workspace 100, auth 250). Recorded again from this checkout with `PREMAN_NATIVE=off` (otherwise
  `readHeader` runs the native port and the recorded messages are the port's); commands in
  `handoff/wave-3a-workspace.md`. Recording personal environments writes into the real
  `~/.config/preman/workspaces/ws-personal-<hash>/`. `preman-vars`, `preman-workspace` and
  `preman-auth` keep napi bindings behind a default `napi` feature: after `refresh`, run the
  crate's `record/napi-feature.py` and `cargo fmt`. Other differences: an explicit tag on a
  replaced environment value is dropped, folded strings save as literal blocks (same parsed value),
  sorting is ICU4X root collation.

- `rust/wave-3b-scripts` merged 2026-11-28 (`preman-scripts`): cold start 2.5-3.1 ms, warm
  script 0.05 ms, first `require('cheerio')` 12.5 ms, +3.27 MB stripped (1.5 MB bundled JS).
  11 known diffs (ADR-003/009/010): engine error texts, stacks, no `Intl`, numeric timer ids, the
  two fixed sandbox bugs. A `Sandbox` is single-threaded and needs a >= 2 MiB stack thread;
  `rquickjs-sys` builds at opt-level 2 in debug. Only macOS arm64 built so far (ADR-009 wants
  Windows + x64 CI before gating). Bundles regenerate with `bun crates/preman-scripts/js/build.ts`.
- `rust/waves-0-1` merged 2026-11-28. Not wired yet (needs the Phase A front door). Every crate's
  `rust-anything.json` root now points at this checkout; `preman-data` (912/912) and `preman-tls`
  (710/710) were recorded again here, and all seven crates pass `gate` from this checkout. A crate
  merged from a worktree needs the same: fix `root`, record again if cases hold worktree paths. `preman-tls/src/wire.rs` carries a hand edit (`carries_bytes`, Buffer
  results go down the JSON path) that `rust-anything refresh` drops. Across napi only the error
  message survives, not `PremanError` details or exit code.
- `rust/desktop-foundation` merged 2026-11-28: `.app` 6.5 MiB, DMG 4.55 MiB, warm launch to first
  render ~405 ms, idle ~96 MiB + ~107 MiB WebKit helpers. Traffic lights move with density only on
  the next launch; live move decided in ADR-029, open in the next desktop round. Root scripts `tauri:run`,
  `tauri:package`, `tauri:test`.
- The two `test/events.test.ts` "givenGrpcCallRejected" failures seen by both sessions come from
  Phase A's fixture server (`tests/cases/servers/serve.mjs`) listening on 19099, the fixture
  workspace's gRPC fallback target, while the suite expects nothing there. Do not run the Vitest
  suite while those fixture servers are up.
- `rust/wave-2-vars` merged 2026-11-28 (`preman-vars`; bench 1.6x slower through napi, so a
  library for waves 3-5, not enabled). Dynamic values come from an injected `DynamicSource`
  (`NoGenerators` errors) until the faker question is answered. `preman-vars-dynamic` now keeps its
  napi bindings behind a default `napi` feature, which `preman-vars` turns off: without it the
  dependency's exports and setup land in the dependent `.node`. `rust-anything refresh` drops that
  edit; any crate depending on another bridged crate needs the same.
- `rust/desktop-round-2` merged 2026-11-28: `bun run tauri:test` 21 passing (+1 screenshot spec on
  demand). 5000 requests: catalog to first row 25-34 ms, scroll median 17 ms/frame with 39 rows
  mounted, filter keystroke to painted tree 28-33 ms. The 14 engine intents are listed in the
  handoff. App crate clippy needs `scripts/build.sh e2e` first (it includes a generated wdio
  script). Added beyond Electron: tree keyboard navigation and tab reorder (asked the user).
- Known TLS key-check gaps: DSA always matches; Ed25519/Ed448 and EC keys without a public point
  are accepted without comparing to the certificate. Noise found by `app record` (lines in another order or count between two runs) comes back
as questions during Phase A.
- `rust/wave-4-postman` merged 2026-11-28 (`preman-postman`; re-recorded from the main checkout
  because `harvestToken` inputs hold absolute paths). Rust API under `src/port/`, bindings behind
  default `napi`. Wave 5 composes `fetch_cloud_workspace` -> `plan_workspace` -> `apply_plan` with
  one progress tracker (see `tests/fetch.rs` `migrate`), and owns proxy connection reuse. Library
  text deviations (ADR-003): non-preman throws (`Invalid URL`, `JSON.parse`, WebSocket URL,
  `EISDIR`) become `PremanError` exit 1 with the same message; rarer `JSON.parse` messages carry
  serde_json text; truncated bodies read "fetch failed"; `wss:` debugger URLs refused. A refused
  WebSocket upgrade crashes Node with a stack overflow (`session.ts` recursion); Rust returns a
  transport error (ADR-038: TS left as is). `tests/session.rs` waits out a real 10 s timeout.
- `rust/sandbox-adr-036` merged 2026-11-28 (ADR-036 built in `preman-scripts`): one module realm
  per `Sandbox` keeps required libraries cached, each script runs in a fresh QuickJS context
  (`pm.js` as an ES module, bytecode compiled once per process, rquickjs `loader` feature), shared
  `Symbol.hasInstance` keeps `instanceof` working across realms. en-US Intl shim `js/intl.ts` with
  tables generated from Node's ICU (`js/intl-data.mjs`), 11,441 Node answers replayed exactly in
  `tests/intl.rs`. Shim is ~63 KB + ~100 KB tables (ADR said ~30 KB). Release: `Sandbox::new`
  4.3 -> 1.2 ms, warm script 0.055 -> 0.95 ms (inside the ADR's 1-3 ms; lazy Intl load could cut
  it). 17 known diffs (current numbers supersede the wave-3b note above). `js/build.ts --check`
  must run from the repo root. Cargo tests 37+33+2+53.
- `rust/wave-4-grpc` merged 2026-11-28 (`preman-grpc`, `preman-grpc-client`, `preman-protobuf`;
  re-recorded from the main checkout, known diff re-copied). Runner API: `resolve_grpc_call` ->
  `ResolvedGrpcCall`, `GrpcEngine::send(&call, timeout_ms, &certs, Option<&AbortSignal>)` ->
  `InvokeResult`; return_code/exit mapping stays with the runner (wave 5). Orchestrator settled
  its questions in the ADR-011 amendment (hyper HTTP/2 + hand codec; keep `trailers: {}`; runner
  uses `SharedChannels`). Library text deviations (ADR-003/012): protox vs protobufjs parse errors,
  prost descriptor errors, TLS text beyond untrusted/wrong host, `Error: <hyper text>` on a failed
  handshake; deadline text stops at `Deadline exceeded after N.NNNs`; no stderr warning for a
  missing import; an unserializable message never reaches the server. Untested: proxies (unit
  tests only), mTLS over gRPC, proto2 `required` on encode, descriptor-set name resolution.
  Generated `index.cjs` drops `__proto__` keys in every bridged crate.
- `rust/wave-5b-commands` merged 2026-11-28 (one conflict: `preman-api/src/lib.rs` module list;
  its cherry-picks of 5a's select and pool commits merged clean). Re-rooted `preman-import`;
  `preman-api` scenarios re-recorded from the main checkout with no change (paths are `$ROOT`
  tokens). Checks here: gates preman-import 756/756, preman-postman 118/118, preman-http
  969/969; preman-api cargo tests (recorded 8 over 537 scenarios), clippy clean; repo checks
  clean. In-process bench vs TS: lint 1.9x, describeWorkspace 2.4x, planImport 3.3x,
  copySelection 2.0x, cold ProtoCache.index 1.9x faster. Postman proxy reuses connections (closes
  wave 4 deviation 5). Deviations: library text masked (YAML, protox, V8 `JSON.parse`); protox
  rejects some `.proto` protobufjs loads (becomes a "cannot load" warning; accepted by ADR-012,
  orchestrator settled: no relaxing); skeleton omits extension fields declared inside a message;
  flow-style `specs: [..]` written back as a block list (ADR-013, compared parsed); migrate
  "still reading" counts compared as phase order + count. Details in `handoff/wave-5b-commands.md`.

- `rust/desktop-finish` (2026-11-28): import and Migrate windows, workspace search, ⌘K palette,
  Settings tabs with the Diagnostics live log and the Resources sampler, orphaned tabs, degraded
  banner, sidebar resize and remembered layout, panic hooks at `fatal`, parity audit table in
  `handoff/desktop-finish.md`. Merged by the orchestrator with conflicts against the updater round
  (menu, handler list, icons, bridge imports); Updates moved to the top of the Diagnostics tab as in
  Electron and Check for Updates… opens that tab (ADR-006 amendment). Checked from the main
  checkout: rust/desktop cargo test (ui 323, app 56, protocol 25, update 25, appearance 24+4),
  clippy clean, `bun run tauri:test` sample 10/10 and live 8/8. Deviations: ADR-042 dialog label,
  ADR-049 to ADR-052, Force Reload = Reload, versions line names Tauri and the WebView; Paste and
  Match Style, Delete, Speech and Bring All to Front have no Tauri 2 menu item.

- rust/desktop-polish (2026-11-28): merged clean. Appearance cards, motion.rs, measured font
  check, `tauri:media` GIFs (send 88 KB, palette 430 KB, import 281 KB). Its checks: cargo
  workspace green, repo checks clean, `bun run test` 2418 passed, `tauri:test` sample 10/10 and
  live 8/8 twice. Questions settled in the ADR-006 amendment after ADR-055.

- rust/desktop-motion (2026-11-28): merged clean. `motion.rs` banner presence, tab underline,
  sidebar slide; `e2e/specs/motion.e2e.ts` 7 tests; its checks: cargo workspace green (ui 324),
  repo checks clean, `tauri:test` sample 11/11 and live 8/8 first try.

- `rust/desktop-bugs-chrome` merged 2026-11-29 (85b047a, 7af4248; handoff
  `handoff/desktop-bugs-chrome.md` with Electron/Tauri screenshots). Fixes the user's bugs: window
  drag + macOS double-click action (ADR-059), environment picker list as Radix (ADR-060), menus
  anchored to their trigger (ADR-061; the Variables duplicate menu sat at 0,0), section underline
  slide and response sub-tab carried across request tabs (ADR-062). New specs `chrome.e2e.ts` +
  motion/response specs (failing before). Its full-run motion failures came from a covered test
  window (another app in front), not load; settled in the ADR-006 amendment of 2026-11-29.
  Checked from the main checkout: rust/desktop fmt, clippy, cargo test (ui 334, app 57).

- `rust/desktop-bugs-panes` merged 2026-11-29 (d76806f; handoff `handoff/desktop-bugs-panes.md`
  with screenshots). Settings Protos/Updates/Diagnostics/log stream/log search laid out as
  `SettingsPane.tsx` (shared `DiagnosticsRow`, handle inside the log box, `bg-match` hits); the
  gRPC method picker is the palette dialog (ADR-063). Specs `live/settings.e2e.ts`,
  `live/protos.e2e.ts` extended (failing before).
- `rust/desktop-bugs-visual` merged 2026-11-29 (3b0f760; handoff `handoff/desktop-bugs-visual.md`).
  Removed the status bar theme text; `web/shell.css` now scans `packages/desktop/src/renderer/ui`
  so the island's find bar, tooltips and token overlay get their Tailwind classes; one Tauri-only
  `@layer base` rule draws every checkbox like Chromium's (WebKit ignores `accent-color`). No ADR.
  Checked both from the main checkout: rust/desktop fmt, clippy (workspace + wasm), cargo test
  (ui 336, app 57).

- `rust/desktop-followups` merged 2026-11-29 (285a1d4, fdc0600, e386b3c, 65ab85c, 40fc5a9;
  handoff `handoff/desktop-followups.md`). Harness brings the app window to the front; motion
  specs hold animations (ADR-064); select closes on blur/resize, follows a scrolling pane,
  refocuses as Electron (ADR-065). Orchestrator after merge: hidden window warns by default,
  lifecycle spec bounds fit a laptop panel. `bun run tauri:test` from the main checkout with the
  screen locked: sample 13/13, live 8/8.

- `rust/phase-e4b` and `rust/phase-e4a` merged 2026-11-29 (ae74509, d4a35fd; handoffs
  `handoff/phase-e4b.md`, `handoff/phase-e4a.md`). E4b moved this paperwork here and wrote records
  064-082, AGENTS.md, README and `docs/`; E4a deleted `packages/`, `test/`, Vitest, the TS record and
  bench scripts and Electron, gave the island, the sandbox's JS and `tests/e2e` their own lint,
  format and types, and made CI and the release Rust only. Orchestrator after merge: added
  `cargo xtask verify` (bun checks, `codegen --check`, `check`, `cases`, both e2e suites), deleted
  `rust/cutover.sh`, `.prettierignore` skips `docs/migration/`, seven stale `rust/` paths point
  here. Left as known gaps, not blockers: no test of engine-host restarts; engine-client, web log
  model, import and command panes thinly tested; Electron's static style checks partly ported
  (`apps/web/tests/stylesheet.rs`); no test pins `preman-protocol`'s copies of `ORDER_STEP`,
  `ORDER_ABSENT`, `GROUP_DEFINITION_SUFFIX`; record 032 (Linux watcher) not re-checked on `notify`;
  three suspected page issues seen in code only (island menus may paint the island background,
  1px resize handles, console drawer not virtualized). Windows and Linux bundles first build in
  the release workflow.

## Out of scope

Nothing yet.
