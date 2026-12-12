# Contributing

Bug reports and pull requests are welcome. [AGENTS.md](AGENTS.md) is the full reference for the
layout, commands and conventions; this file is the short version.

## Setting up

The CLI and the app are Rust. The editor island and the script sandbox are TypeScript that the
build bundles, so it needs:

- Rust 1.97 or later with the `wasm32-unknown-unknown` target, and `~/.cargo/bin` on `PATH`
- [dioxus-cli](https://dioxuslabs.com) 0.7.10 (`dx`), which builds the app's page
- Bun 1.3.4 (`.bun-version`) and Node.js 22, which runs npm for the WebdriverIO suites
- on Linux, the WebKitGTK packages Tauri builds against: `libwebkit2gtk-4.1-dev libgtk-3-dev
libayatana-appindicator3-dev librsvg2-dev libxdo-dev libssl-dev`

```sh
bun install
cargo run -p preman -- <args>   # run the CLI from source
cargo xtask desktop             # build the page and the app, then launch it
cargo xtask help                # every build step, in the order CI runs them
```

## Before you open a pull request

```sh
cargo xtask check        # rustfmt, clippy in its three configurations, every cargo test
cargo xtask cases        # the 741 recorded CLI cases; needs `npm i -g rust-anything@5.0.1`
bun run typecheck        # the island, its tests, the sandbox, the website and the WebdriverIO suites
bun run test             # the island's and the website's bun tests
bun run website:build    # the website, with its check for broken links
bun run lint
bun run format:check
```

All of them must be clean. `bun run lint:fix` and `bun run format` are the fixing variants, and
`cargo xtask codegen` regenerates the themes, the website's colours and the sandbox's script
bundles when you change their sources; CI fails when any of them is stale.

## Branches

Work on a branch cut from an up-to-date `main`; nothing is pushed to `main` directly. Name it
`<kind>/<what-it-does>`, in lower-case words joined by hyphens:

| Kind       | For                                                  | Example                                   |
| ---------- | ---------------------------------------------------- | ----------------------------------------- |
| `feature/` | new or changed behaviour                             | `feature/event-stream-and-response-timer` |
| `fix/`     | a bug in something that already shipped              | `fix/tab-activation-and-token-anchor`     |
| `chore/`   | tooling, CI, docs or dependencies, with no behaviour | `chore/readme-media`                      |

- One branch per change, merged through a pull request. Rebase on `main` before you open it and
  whenever it falls behind, and renumber a decision record whose number `main` took meanwhile.
- `pr-evidence` is the one exception: it holds the screenshots pull requests link to, under
  `evidence/`, and is never merged or deleted.

## Commits

A commit is one step a reviewer can read on its own: a change and its tests together, with the
checks still passing after it.

The subject follows [Conventional Commits](https://www.conventionalcommits.org/), without a scope:
`<type>: <summary>`, as in `feat: add pasted command import`.

| Type       | For                                                                   |
| ---------- | --------------------------------------------------------------------- |
| `feat`     | something the CLI, the engine or the app can now do                   |
| `fix`      | a behaviour that was wrong and now is right                           |
| `docs`     | the README, the guide, CONTRIBUTING, AGENTS.md, decision records      |
| `test`     | tests, fixtures and the test harness, with no change to the product   |
| `refactor` | a change to the code that keeps its behaviour                         |
| `perf`     | a change made to meet or measure a performance budget                 |
| `ci`       | `.github/workflows/` and the release scripts beside them              |
| `style`    | formatting only                                                       |
| `chore`    | anything else a user cannot see: agent skills, repo and editor config |

- The summary is imperative and lower case, with no full stop: _fix: report a response cut short
  as a failure_. Name the behaviour, not the files.
- Keep the subject within 72 characters.
- Add a body, wrapped at about 80 columns, when the why or a limit is not obvious from the subject
  and the diff: what the user sees, what it costs, which decision it follows.
- A new decision record goes in its own commit: _docs: record decision 042 for the second resolver
  root_.
- Never commit `docs/plans/` (only its template is tracked), `gdb/` drafts or anything under
  `target/`.

## Releases

A `v*` tag on `main` is the version: [`release.yml`](.github/workflows/release.yml) runs the same
gate as CI, then publishes the CLI to npm and attaches the CLI archives and the desktop bundles for
macOS, Linux and Windows to a GitHub release. Nothing else carries a version number;
[decision 030](docs/decisions/030-ci-asserts-everything-but-the-clock.md) says why.

## App tests

`tests/e2e/` drives the built app through WebdriverIO. It keeps its own `package-lock.json`, and
`cargo xtask` installs it on first use:

```sh
cargo xtask e2e           # the sample suite, then the live one
cargo xtask e2e sample    # one of them; arguments after it go to wdio
```

## README media

The README's GIFs are recorded from the built app, not by hand. Re-record them after a change that
shows in them; it needs ffmpeg:

```sh
cargo xtask media
```

The scenes are in `tests/e2e/media/` and are painted in the `catppuccin-dark` theme; pass
`--theme <id>` to record them in another one. Each GIF must stay under 2 MiB and 25 seconds. When
every scene passes, the command copies the GIFs from `apps/desktop/media/` over `docs/media/`, which
the README shows. Commit both copies with the change.

## The guide and the website

The website at <https://tranphucbol.github.io/preman-cli/> is built from `docs/guide/`,
`docs/reference.md`, `docs/media/` and the README's Documentation index, so it has no copy of the
docs to keep in step ([120](docs/decisions/120-the-website-is-built-from-the-guide.md)). A new
guide page goes in that index too, or the build fails. Run it locally with:

```sh
bun run website          # http://localhost:4321/preman-cli/, rebuilt as you edit
```

Publishing a release publishes the site. Behaviour lives in the guide page; the README changes only
for a Highlight, the Quick start or the Documentation index.

### Write the guide

A guide page is read by someone who wants one answer, so it is written as tasks they can follow:

- Open with one or two sentences on what the feature is and where it sits, then the GIF of its main
  scene when it has one.
- A `##` heading names an area with a noun ("Flows section", "Runs"). Keep the text of one that
  exists: links and the website point at its anchor. A `###` heading names a task with a verb, in
  sentence case ("Create a flow").
- A task with three or more actions is a numbered list, one action per step, ending with what you
  see. Name the control first and the shortcut second: "Click **Send** or press `⌘↩`." A task with
  one or two actions stays a sentence.
- Modes and options are a list of `**Name**` and what it does, with "Use it when ..." where the
  choice is not obvious.
- Say a limit where it applies, in one plain sentence. Write menu paths with `→`:
  **Settings → Flows**.
- Write to the reader in the present tense, with preman or the control as the subject. Skip openers
  such as "In preman, you can", "This section describes" and "Note that".
- Keep prose paragraphs under 120 words. `apps/website/test/docs.test.ts` checks this, the index
  and every relative link.

## Performance budgets

The budgets that are a function call are cargo tests and run with `cargo xtask test`; CI sets
`PREMAN_SKIP_PERF=1` because it cannot hold the clock. The ones that need a real window run
against a release build:

```sh
cargo xtask perf
```

[`docs/performance.md`](docs/performance.md) is the budget itself, and what each number counts.

## Decisions

[`docs/decisions/`](docs/decisions/README.md) is why the app is shaped the way it is. Read the
record before changing the process model, how files are written or how a budget is read, and add
the next-numbered one when you make a decision of that weight.
