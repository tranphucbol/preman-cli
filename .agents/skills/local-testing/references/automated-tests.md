# Automated tests

Four kinds, each proving something the others cannot.

| Suite                    | Where                                     | Runs with           |
| ------------------------ | ----------------------------------------- | ------------------- |
| cargo tests and goldens  | `crates/*/tests/`, `apps/*/tests/`, `src` | `cargo xtask test`  |
| recorded CLI cases       | `tests/cases/*.toml`                      | `cargo xtask cases` |
| the island's bun tests   | `apps/web/island/test/`                   | `bun run test`      |
| WebdriverIO, a built app | `tests/e2e/`                              | `cargo xtask e2e`   |

## cargo tests and goldens

```sh
cargo xtask test                       # the page first, then cargo test --workspace
cargo xtask test -p preman-http        # one crate
cargo xtask test -p preman-http --test tls   # one integration test file
```

`cargo xtask test` builds the page before testing because the desktop crate embeds it. Plain
`cargo test -p <crate>` works for any crate but `preman-desktop` once the page exists.

A crate's `cases*.jsonl` are what the TypeScript engine did, recorded before it was deleted.
`tests/golden.rs` in that crate replays them through `crates/preman-golden`. They are frozen
(ADR-076): when a golden fails, the Rust is wrong. Never re-record one from Rust output, and never
edit a recorded line to make a test pass.

`crates/preman-golden/tests/layering.rs` enforces that nothing under `crates/` depends on
`preman-protocol` or `apps/`.

## Recorded CLI cases

```sh
cargo xtask cases                                     # release CLI, trycmd, then all 741 cases
bash tests/cases/replay.sh "$PWD/target/release/preman" --case run-grpc-ping   # one case
```

Each case runs the binary in a fresh directory holding a snapshot of the fixtures
(`tests/cases/files/`), against gRPC and HTTP servers started by `tests/cases/servers/`. The args
name `test/fixtures/...` because that is where the fixtures lived when the cases were recorded; the
snapshot keeps that path on purpose. A failing run writes `tests/cases/replay-report.md`; restore it
with `git checkout -- tests/cases/replay-report.md` before committing.

`CI`, `FORCE_COLOR` and `NO_COLOR` are cleared for the run: the cases were recorded without colour.

## The island's bun tests

```sh
bun run test                    # every file in apps/web/island/test/
cd apps/web/island && bun test test/template.test.ts
```

They cover the `{{token}}`-aware JSON language, the find panel, the editor theme and keymap, the
comment mask, and that the island's token regex is the one `crates/preman-vars` compiles.

## WebdriverIO, a built app

```sh
cargo xtask e2e                 # build the e2e binary, then the sample suite, then the live one
cargo xtask e2e sample          # specs/ only, against the sample catalog
cargo xtask e2e live --spec ./live/run.e2e.ts   # one live spec; arguments go to wdio
```

The binary is built with `--features e2e`, which embeds a WebDriver server; a release build has no
such port. `tests/e2e/` keeps its own `package-lock.json`, installed on first use. Every spec file
gets its own app and its own throwaway profile (`tests/e2e/launch.ts`).

- `specs/` run against `PREMAN_SAMPLE_CATALOG` (default `ws`): a catalog with no engine behind it,
  for chrome, tabs, the editor and the response panes.
- `live/` copy `tests/fixtures/ws` to a temp directory and point a real engine host at it through
  `PREMAN_WORKSPACE`, so runs, writes and the watcher are real.

A window launched from a terminal opens behind it; `tests/e2e/front.ts` brings each spec's window
forward. A locked screen pauses transitions, which the suite handles by switching motion off while
the page is hidden.

### Headless, in a Linux box

```sh
cargo xtask e2e headless                       # both suites in Docker, no window on this machine
cargo xtask e2e headless live --spec ./live/run.e2e.ts
PREMAN_E2E_WORKERS=1 cargo xtask e2e headless sample   # one app at a time
```

The host run opens a window per spec file and takes the keyboard, so nobody can use the machine
while it runs. The headless run builds and runs the same suites inside a Docker container
(`tests/e2e/docker/`, record 098): WebKitGTK under Xvfb, openbox for focus, one virtual display per
app so several spec files run at once. Prefer it when you only need the flows to pass, and always
when the user is working on this machine.

- Docker must be running (OrbStack or Docker Desktop), with about 8 GiB for more than one worker.
- The first run builds the image and then the page and the desktop for Linux into named volumes;
  that takes a long while. Later runs reuse them. `docker volume ls | grep preman-e2e` lists them;
  removing a checkout's volumes starts it from nothing.
- It proves WebKitGTK, not WKWebView. The macOS-only specs (traffic lights, the window menu's
  actions) skip, and text renders with Linux fonts. A change to macOS chrome still needs the host
  run, and perf and the README media run only on the host.
- The box skips the clock budgets (`PREMAN_SKIP_PERF=1`, `CLOCK_BUDGETS` in `support.ts`), the
  specs that need a write refused (`AS_ROOT`: it runs as root), and the update offers on arm64,
  which the updater does not serve. A new spec that measures time or chmods a file takes the same
  guard.
- In a spec, press shortcuts with `MOD` from `support.ts`, never `Key.Command`: Linux menus and the
  page take Control there.

## Performance

The clock budgets that are a function call are cargo tests (`crates/preman-api/tests/perf.rs`,
`apps/web/src/model/perf.rs`) and run with `cargo xtask test`. `PREMAN_SKIP_PERF=1` skips them; CI
sets it because it cannot hold the clock, so a regression there is yours to catch locally.

The budgets that need a window are `cargo xtask perf`: a release e2e build, then
`tests/e2e/wdio.perf.conf.ts`. `docs/performance.md` is the budget and what each number counts.

## README media

```sh
cargo xtask media
```

Records the scenes in `tests/e2e/media/` from the built app into `apps/desktop/media/*.gif`. It
needs `ffmpeg`. Each GIF must stay under 2 MiB and 25 seconds. Commit the GIFs with the change.

`cargo xtask evidence --spec ./media/<scene>.e2e.ts` records a scene in the headless box instead,
at 30 fps and outside the repo, for a pull request's evidence video; see
[ui-evidence.md](ui-evidence.md).

## Fixtures

- `tests/fixtures/ws/` - the gRPC workspace and its `.proto`; several suites assert its exact
  request list, so extend an existing request rather than adding one
- `tests/fixtures/http-ws/` - the HTTP workspace
- `tests/fixtures/ssl/` - committed certificates; `generate.sh` regenerates them, which means
  re-checking every test that names a certificate
- `tests/support/big-workspace.ts` - generates an N-request workspace in a temp directory for the
  perf specs; never committed
