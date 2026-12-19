---
name: local-testing
description: Run and verify preman locally - the Rust CLI, the Tauri desktop app, the cargo tests, the recorded CLI cases and the WebdriverIO suites - including driving a built app to prove a page change by eye and building a subtitled evidence video (MP4 and GIF) of a UI/UX change for a pull request. Use when the user says "local testing" or "e2e testing", asks how to run or debug this app, asks to verify a change before opening a PR, asks for a screenshot of the running app, or asks for evidence, a video or a GIF of a UI change.
---

# Local testing

preman is a Rust workspace. `apps/cli` is the `preman` binary, `apps/desktop` is the Tauri shell,
`apps/web` is the Dioxus page it shows, and `crates/preman-*` are the libraries both share. A
change to a crate is provable by a cargo test; a change to the page usually is not, and the last
step is your eyes.

Put `~/.cargo/bin` on `PATH` first: `cargo xtask` calls `dx`, and the system cargo may be older
than the workspace's `rust-version`.

## The gate

Nothing is done until all of these are clean. This is not advice, it is `AGENTS.md`.

```sh
cargo xtask check        # fmt, clippy in three configurations, then `cargo xtask test`
cargo xtask cases        # the release CLI against the 741 recorded cases
bun run typecheck        # the island, its tests, the script sandbox, the WebdriverIO suites
bun run test             # the island's bun tests
bun run lint
bun run format:check
```

`cargo xtask cases` needs `rust-anything` 5.0.1 on `PATH` (`npm i -g rust-anything@5.0.1`) and the
root `bun install`, because its fixture servers import `@grpc/grpc-js` from there.

## Pick the path by what changed

| Changed                             | Do this                                                                                                                                             |
| ----------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------- |
| `crates/preman-*`                   | `cargo xtask test -p <crate>`, then the whole gate. See [automated-tests.md](references/automated-tests.md).                                        |
| `apps/cli/`                         | `cargo xtask cases`: the recorded cases assert exact output, so a rendering change fails there first.                                               |
| `apps/desktop/src/`                 | `cargo test -p preman-desktop`, then launch the app and read the log. See [diagnostics.md](references/diagnostics.md).                              |
| `apps/web/` or `apps/web/island/`   | The page's cargo tests and the island's bun tests prove the logic, not the pixels. Finish with [ui-verification.md](references/ui-verification.md). |
| A UI/UX change a reviewer must see  | Look first, then build the subtitled evidence video. See [ui-evidence.md](references/ui-evidence.md).                                               |
| A flow a user clicks through        | `cargo xtask e2e`. See the e2e section of [automated-tests.md](references/automated-tests.md).                                                      |
| Anything on a hot path              | `cargo xtask perf`, and the clock budgets of `cargo xtask test` without `PREMAN_SKIP_PERF`.                                                         |
| Something a README GIF shows        | `cargo xtask media` and commit the GIFs.                                                                                                            |
| A theme palette or the sandbox's JS | `cargo xtask codegen`, then commit what it regenerated; CI runs `codegen --check`.                                                                  |

## What the suites cannot tell you

The page's tests are model tests: they call the pure functions under `apps/web/src/model/` and
assert on returned values. The WebdriverIO suites click through flows in a built app, but no suite
asserts what a pane looks like. A change to a label, a colour token, a truncation rule or a layout
passes a green suite while being visibly wrong, so a page change is verified by launching the app
and looking at it. [ui-verification.md](references/ui-verification.md) is how.

## Rules

- The desktop app's state is global, not per-checkout: a source build and an installed one share
  `<config dir>/preman/state.json`. Set `PREMAN_PROFILE_DIR` to a temp directory to isolate a run.
- Localhost is not a guarantee of no side effects. A request in a workspace goes wherever its
  environment points. Read the environment before running a request you did not write, and ask
  before running one that mutates anything.
- Never print or paste an environment file, a variable value, or a raw request or response. The
  engine resolves `{{token}}` before it sends, so anything captured after that point can hold a
  credential.
- `preman.log` names files inside the workspace, which puts your home directory in it. Read it
  before attaching it to anything.
- Do not run `cargo xtask desktop package` to verify a change. It bundles an installer and proves
  nothing `cargo xtask desktop build` does not.
- Do not add a request file to `tests/fixtures/ws` to test something. Several suites assert the
  exact request list. Add a script or a variable to an existing request instead.
- Never re-record a golden (`cases*.jsonl`, `tests/cases/*.toml`) from Rust output; they are the
  TypeScript's frozen behaviour (ADR-076).
- Screenshots, logs and scratch workspaces go in a temp directory, never in the repo.
- Evidence shows only what the app produced: never draw a screen you did not capture, and never
  show a chain of actions as a row of screenshots when a clip can show it.

## References

- [running.md](references/running.md) - build outputs, launching the app and the CLI, where app
  data lives, isolating and resetting it
- [automated-tests.md](references/automated-tests.md) - cargo tests and goldens, the recorded CLI
  cases, the island's bun tests, the WebdriverIO suites, perf and README media
- [ui-verification.md](references/ui-verification.md) - seeing and screenshotting a page change in
  the built app
- [ui-evidence.md](references/ui-evidence.md) - the subtitled video (MP4 and GIF) that shows a
  reviewer a UI change: stills for a state, a recorded clip for a chain of actions, and
  `scripts/evidence_video.mjs` to render and check it
- [diagnostics.md](references/diagnostics.md) - `preman.log`, the engine host output, the
  inspector, and what a crash leaves behind
