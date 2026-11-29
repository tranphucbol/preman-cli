# The docs for the Rust tree (Phase E, step E4b)

Branch `rust/phase-e4b`, from `7cd4fa1`, alongside E4a (`rust/phase-e4a`, which deletes the
TypeScript and rewrites CI). Docs only: no code, no recordings, no workflow touched.

## What moved where

- `rust/{MAP,DECISIONS,GLOSSARY,RULES}.md`, `rust/handoff/`, `rust/research/` moved to
  `docs/migration/` by a pure `git mv` (first commit), so `git log --follow` keeps their history.
  `rust/` keeps `cutover.sh` (E4a deletes it, `cargo xtask verify` replaces it) and
  `ts-source.mjs`.
- `docs/migration/README.md` explains the archive. MAP, DECISIONS, GLOSSARY and RULES carry an
  "archived" note on top; RULES' rules are folded into `AGENTS.md`. Handoffs and research are left
  as written: they name the paths of their day.

## Decision records

- New records 064-082 restate every migration ADR still in force, each citing its `ADR-NNN`
  numbers in `docs/migration/DECISIONS.md` and stating its cost. `ADR-NNN` and record numbers are
  separate sequences; `AGENTS.md` says so.
- Status lines of the Electron-era records: 002, 003, 005, 008, 009, 018, 027, 029 superseded;
  012, 014, 016, 017, 020, 021, 022, 026, 030, 035, 040, 054, 060 amended; 063 in effect. The index
  in `docs/decisions/README.md` has the new rows and a paragraph for 064-082.
- 081 describes E4a's end state (CI is `cargo xtask check` + `cases` + JS lint; the release builds
  five CLI targets and four desktop builds and signs the manifests). Check it against E4a's final
  workflows when both land.

## Rewritten

`AGENTS.md`, `README.md` (install, desktop downloads, how it works), `docs/guide/{install,desktop,
diagnostics}.md`, `docs/reference.md` (scripts on QuickJS; the engine protocol from
`preman-protocol`), `docs/design-system.md` (every renderer path mapped to `apps/web` and the
island), `docs/performance.md` (Rust rows only; unasserted rows marked), `docs/plans/TEMPLATE.md`
(Rust commands); `docs/plans/022` marked historical. `docs/media/*.gif` are now the Tauri
recordings from `apps/desktop/media/` (record 080).

Checks: every relative link and anchor in `README.md`, `AGENTS.md`, `CONTRIBUTING.md` and `docs/`
resolves (one pre-existing broken ADR 038 link fixed); Prettier is clean on everything except the
39 archived files under `docs/migration/`, which were never formatted.

## For whoever integrates E4a and E4b

1. `.prettierignore`: replace `rust/` with `docs/migration/`, or Prettier fails on the archive.
2. `AGENTS.md` names `bun run lint` and `bun run format:check`; reconcile with E4a's final root
   `package.json`.
3. Stale paths outside this step's files, to rewrite to `docs/migration/…`:
   `crates/preman-http/examples/roundtrip.rs:1`, `crates/preman-scripts/README.md:5`,
   `crates/preman-scripts/examples/bench.rs:1`, `tests/cases/inputs/cases.mjs:250`,
   `tests/e2e/specs/chrome.e2e.ts:267`, `tests/e2e/specs/visual.e2e.ts:8`,
   `apps/web/src/request_editor.rs:5`. `crates/preman-api/record/scenarios/migrate.mjs` reads
   `../test/fixtures/postman-cloud`, which is `tests/fixtures/` now.
4. `CONTRIBUTING.md` and `.agents/skills/local-testing` still describe `test/app` and the Electron
   media recording.
5. `apps/web/island/shell.css`'s header still speaks of the Electron renderer, and `app.css` keeps a
   dead `[data-panel][data-sliding]` rule and Radix comments.

## Open questions

- Record 032 (the Linux watcher is partial) is about Node's `fs.watch`; the Rust engine uses
  `notify`. Whether Linux now sees every change has not been checked, so 032 is unchanged.
- Nothing pins `preman-protocol`'s copies of `ORDER_STEP`, `ORDER_ABSENT` and
  `GROUP_DEFINITION_SUFFIX` to the engine's values (Electron had `test/desktop.protocol.test.ts`).
- Electron's static checks of the renderer (surface radius and shadow pairs, no layout tween, banner
  height against count, `app.css` defaults against the default theme, highlight exhaustiveness)
  have no Rust or island equivalent.
- No test counts the resource sampler's reads with the tab shut, and the theme and density switch
  rows have no test; `docs/performance.md` marks them not asserted.
- Read from the code, not seen: floating surfaces inside an island (sidebar context menu, the token
  box) may paint the island's canvas instead of the panel colour, since Dioxus has no portal; the
  pane handles' hit area is the 1px line (Electron widened it to 9px); the console drawer is not
  virtualised.
