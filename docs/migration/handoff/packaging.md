# Packaging (MAP Phase D: Tauri bundles in `release.yml`; perf budgets; bundled google protos)

Branch `rust/packaging`, from `a6364e6`.

## Results

| Check | Result |
| --- | --- |
| `bun run tauri:package` (`build.sh bundle`), macOS arm64 | .app and DMG; 242 s clean (web ~55 s, cargo fat LTO 2m33s) |
| The google protos in the built .app | `preman.app/Contents/Resources/vendor/google-protos/`, 61 files, 452 KB |
| `bun run tauri:perf` (`build.sh perf`), macOS arm64 M4 | 9/9: `specs/perf` 2, `specs/editor-perf` 3, `perf/launch` 4 |
| `cargo test --release --test perf` in `rust/core-api-rs` | 3/3 |
| `cargo test --release -p preman-ui perf` in `rust/desktop` | 2/2 |
| `rust/core-workspace-rs`: `cargo test --test suites` | 74 passed, one new |
| `rust/app` with the new release profile: `env -u CI -u FORCE_COLOR -u NO_COLOR cargo test --release --locked`, then `rust-anything app replay . --build "$PWD/rust/app/target/release/preman"` | green; replay **741/741** |
| `cargo fmt --check` (core-workspace-rs, core-api-rs, app, desktop), `clippy -D warnings` (preman-desktop all targets, preman-ui host and wasm32, core-api-rs tests) | clean |
| `npx tsc -p .` in `rust/desktop/e2e` | clean |
| `bun run typecheck`, `lint`, `format:check` | clean |
| `bun run test` | green with `PREMAN_SKIP_PERF=1` (2413 passed); `test/perf.test.ts` alone 7/7; see the notes |
| `actionlint` on `ci.yml`, `release.yml` | clean |

Not run: the `desktop-tauri` release job itself (macOS x64, Ubuntu 24.04 and Windows runners).
Locally only the macOS arm64 leg of it is proven, through the same `build.sh bundle`.

Pre-existing and not mine: the `core-workspace-rs` lib test
`port::tests::given_recorded_failures_when_replayed_then_messages_details_and_exit_codes_match`
fails on a clean `a6364e6` too (`findEnvironment ws-personal` "did not fail", `pathForPersonalId`
hash `ws-rich-9cb4057c` vs `5db3ebeb`): its recordings depend on the checkout path and
`~/.config/preman`.

## What changed

### Bundled google protos

- `rust/core-workspace-rs/src/port/atomic.rs`: `installed_proto_roots(exe_dir)` lists where an
  installed binary's `vendor/google-protos` is: beside the executable (the CLI archive, Windows),
  then `../Resources` (macOS `.app`), then `../lib/preman` (.deb and AppImage, the directory
  `tauri_utils::platform::resource_dir` resolves on Linux, `$APPDIR/usr/lib/<productName>` for an
  AppImage). `bundled_proto_root()` takes the first that exists, then the checkout's
  `packages/core/vendor/google-protos` as before. Test
  `given_an_installed_executable_when_candidates_are_listed_then_beside_it_comes_before_a_bundle`.
- `rust/desktop/app/tauri.conf.json`: `bundle.resources` maps `packages/core/vendor/google-protos/`
  to `vendor/google-protos/`. So `copy` in the packaged app prints
  `-import-path …/preman.app/Contents/Resources/vendor/google-protos`, and a workspace proto
  importing `google/api/annotations.proto` resolves without a checkout.

### protox's well-known types against protobufjs's (MAP open question)

Dumped protox 0.10.0's `GoogleFileResolver` descriptors (the 11 files core-protobuf-rs serves
from memory) and compared them, type by type and field by field, with what protobufjs 7.6.5 plus
`@grpc/proto-loader` 0.7.15 `addCommonProtos` load. 60 messages, 242 fields.

- `any`, `duration`, `empty`, `field_mask`, `source_context`, `struct`, `timestamp`, `wrappers`:
  identical names, numbers and types. These are the ones a request message uses.
- Names differ by case only (protobufjs's common JSON is camelCase even with `keepCase`); already
  handled by core-protobuf-rs `field_key`.
- Real differences, both from the two libraries vendoring different protobuf releases:
  - `type.proto`/`api.proto`: protox has `Type.edition` (7), `Enum.edition` (6) and
    `Syntax.SYNTAX_EDITIONS`; protobufjs lacks them.
  - `descriptor.proto` differs both ways: protobufjs is newer (EDITION_LEGACY/2024/MAX,
    `option_dependency`, `visibility`, `feature_support`, `enforce_naming_style`,
    `default_symbol_visibility`, `overridable_features`/`fixed_features`, Utf8Validation renumbered);
    prost-types 0.14 keeps `php_generic_services` (42), `FeatureSetEditionDefault.features` (2).
  Only a request message that embeds `google.protobuf.Type`, `Enum` or descriptor types sees
  them. Recorded, no action.
- The TypeScript fails where the port does not: proto-loader + protobufjs cannot load a proto
  that imports `google/protobuf/api.proto` alone ("no such Type or Enum 'Any' in Type
  .google.protobuf.Option"), nor one that imports api+source_context, type+source_context,
  api+type or type+any ("duplicate name"). protox loads all of them. Left better rather than
  matched bug for bug.

### Release profile for `rust/app`

`[profile.release] lto = true, codegen-units = 1, strip = true`, as `rust/desktop` already had.
Clean `cargo build --release --locked`, M4:

| Profile | Build | Binary |
| --- | --- | --- |
| none (before) | 50.3 s | 17,879,760 B |
| thin LTO, cgu 1, strip | 62 s | 12,966,704 B |
| fat LTO, cgu 1, strip (chosen) | 83 s | 11,974,864 B |

`preman list` startup did not move (~8 ms per run either way).

### Bundles in `release.yml`

- `PREMAN_DESKTOP: electron|tauri` beside `PREMAN_CLI`, validated in `version` (output `desktop`).
- New job `desktop-tauri`, matrix per ADR-023: `macos-latest` aarch64 and x86_64,
  `ubuntu-24.04` x86_64 (ADR-018's WebKitGTK 2.44), `windows-latest` x86_64. Bun install, stable
  Rust with the target plus wasm32, `dioxus-cli@0.7.10` through `taiki-e/install-action`, Tauri's
  apt packages on Linux, then `build.sh bundle --target $TARGET --config {"version":"$VERSION"}`.
  It checks the bundle carries `vendor/google-protos/google/api/annotations.proto`, stages
  `preman-desktop-$VERSION-$TARGET.{dmg,zip}` (the zip is `ditto` of the .app, the update payload
  the Electron `-mac.zip` is), `.deb` and `.AppImage`, `-setup.exe`, and uploads `tauri-$TARGET`.
- `release` needs it, and requires it only once `PREMAN_DESKTOP` is `tauri` (the same shape as
  `cli` under ADR-044); then it downloads `tauri-*` and attaches them beside the Electron assets.
- Untouched: the "Write and sign the update manifest" step (desktop-update owns it). The Electron
  DMG and ZIP stay in every release while that manifest names them.
- `build.sh bundle` now picks the formats per OS: `app,dmg` on macOS, `deb,appimage` on Linux
  (ADR-024), `nsis` on Windows (ADR-023, unsigned per ADR-026).

### Perf budgets for the Tauri app (ADR-020)

- `rust/core-api-rs/tests/perf.rs`: `buildCatalog` 43 and 1000 requests, warm workspace switch,
  on a Rust port of `test/support/big-workspace.ts` (same files).
- `rust/desktop/ui/src/model/perf.rs`: console merge of 15,000 rows, sidebar filter of 1000.
  Both files skip in a debug build and under `PREMAN_SKIP_PERF=1`, take the best of three after a
  discarded first, as `test/perf.test.ts` does.
- `rust/desktop/e2e/wdio.perf.conf.ts` (gated `PREMAN_PERF=1`) runs `specs/perf.e2e.ts`,
  `specs/editor-perf.e2e.ts` and new `perf/launch.e2e.ts` against a release e2e build:
  launch from spawn to first row (fixture workspace, and 5000 requests), idle RSS of every
  process of the app, and the weight of the embedded page and its wasm.
- `build.sh perf` = `e2e --release` then the perf conf; root script `tauri:perf`.
- `docs/performance.md`: new section "The Rust desktop (Tauri)" with every budget, its
  measurement and where it is asserted, plus the bundle sizes.

Measured, M4, release:

| Budget | Gate | Measured |
| --- | --- | --- |
| Spawn to first row, fixture workspace (best of 3) | 1200 ms; page share 800 ms | 867-879 ms; ~270 ms before the page's `timeOrigin`, 630-700 ms in the page |
| Spawn to first row, 5000 requests | 4000 ms | 1480-1810 ms |
| Idle RSS, all processes | 350 MB | 188-267 MB: shell 91-130, engine host 10-13, WebContent 55-79, GPU 22-30, Networking 9-14 (Electron ~370) |
| wasm | 2.5 MiB | 2,358,340 B (823,325 gzip) |
| Whole embedded page | 3.5 MiB | 3,235,745 B (1,107,088 gzip) |
| `buildCatalog` 43 / 1000 | 50 / 400 ms | 2.7 / 84 ms |
| Warm switch | 100 ms | 0.3 ms |
| Console merge 15,000 | 10 ms | 2.5 ms |
| Filter 1000 | 4 ms | 0.2 ms |
| .app / DMG / shell binary | not gated | 18.13 MiB / 10,446,748 B / 17,523,696 B |

The launch gate is 1200 ms rather than Electron's 800 ms because Electron's is read from its
main process's `timeOrigin`, after the process exists; from spawn the Tauri app is 867 ms best of
three. The part measured the way Electron measures (in the page) is held to 800.

### Small

- `rust/desktop/e2e`: removed the unused `@wdio/tauri-service` (package.json, lock, tsconfig
  `types`); tsconfig includes the new perf files.

## Notes for the next round

- `build.sh perf` writes its e2e binary to `target/release/preman`, the path `bundle` builds; a
  `bundle` afterwards rebuilds without the e2e feature, so nothing ships with it, but do not
  bundle and perf in parallel.
- The full `bun run test` failed `test/perf.test.ts`'s 1000-request `buildCatalog` twice (a 20 s
  timeout, then 1859 ms against 400) with the machine at load average 20 on 10 cores from other
  sessions' rustc. `PREMAN_SKIP_PERF=1 bun run test` is green (2413 passed, 35 skipped) and
  `test/perf.test.ts` alone passes 7/7. Nothing here touches the TypeScript it times.
- `rust/app-cases/replay-report.md` is rewritten by every replay; restore it before committing.
- Linux idle RSS counts the app's descendants (WebKitGTK spawns its processes as children);
  macOS counts `com.apple.WebKit.*` XPC helpers that launchd started after the spawn. Windows is
  skipped (WebView2 processes belong to the Edge runtime).

## Open

- README GIFs for the Tauri app (ADR-021, ffmpeg on the Xvfb box): not done. Two of the three
  scenes (`palette`, `import`) need the command palette and the import window, which the Tauri
  app does not have yet (import is claimed by desktop-finish). The pieces it would use exist: the
  app's WebDriver plugin builds on Linux, and `test/app/docker` has Xvfb, openbox and ffmpeg; the
  box would need Rust, dx, wasm32 and the WebKitGTK dev packages.
- No `ci.yml` job builds or tests `rust/desktop` on push; the release's `desktop-tauri` is the
  first time Linux and Windows compile it. A job on `ubuntu-24.04` with the apt packages above
  running `cargo fmt --check`, `clippy` (host and wasm32) and `cargo test` would catch that
  earlier.
- The update manifest naming a Tauri asset (desktop-update), then flipping `PREMAN_DESKTOP` to
  `tauri` at the cutover.
