# Desktop protos round (Phase C)

Branch `rust/desktop-protos`, from `3c1542a`. Commits: `9c8ec19` (engine wiring), `1d217f7`
(overlays, command aside, dialogs, live specs), plus this handoff.

## What landed

### Engine (`rust/desktop/app`, `rust/desktop/protocol`)

- `protocol/src/specs.rs` (new): the wire types of the proto calls, field for field with
  `packages/desktop/src/engine/protocol.ts`: `DeclaredSpec`, `LinkView`, `SpecsView`, `LinkAction`,
  `PlannedLink`, `PlannedSpec`, `SpecPlan`, `LinkOverride(s)`, `CommandPlan` (`Unexpressed`,
  `Revealed`, `CommandFormat`), `ReportFormat` (`ALL`, `extension()`), `RunReportText`.
- `EngineCall` gains `run-report`, `specs`, `collect-protos`, `plan-specs`, `plan-conversion`,
  `apply-specs`, `remove-spec`, `link-checkout`. `plan-import` and the import phases are still not
  mirrored.
- `app/src/protos.rs` (new): one lazy `ProtoCache` per live host, dropped after every spec write
  (apply, remove, link), as `host.ts` does. `list-methods` labels each spec with `node_id_for` and
  locates it from the request's directory (`canonical_shared_path` first, else a posix relative
  path); warnings go to stderr as `preman: proto not loaded: `. `message-skeleton` feeds the sorted
  binding keys of `host.variables(environment, at)` as tokens. `plan-command` runs
  `core_api_rs::command::copy_selection` with the window selection port and the same arguments as
  `host.ts` (cert base and working dir = root, no url/tls/vars, insecure file read off); a text
  draft is parsed as YAML (empty -> `{}`, bad -> usage `the draft is not valid YAML`).
- `app/src/reports.rs` (new): `Reports` keeps the newest 20 results (`RETAINED_REPORTS`), group
  preferred over single, cancelled runs too; `LiveRunner` remembers after `run_selection`.
  `run-report` answers `{format, text, suggestedName}`; the name follows `reportName`
  (`payment-nested-run-3.xml`). A missing run is usage `no report is held for <id>`.
- `app/src/live.rs` answers the calls above; `run`/`cancel` sent through `engine` are handled in
  `main.rs` (run returns `{runId}` like Electron's `run`), the rest stays `not_ported`.
- Native dialogs: `tauri-plugin-dialog 2.8` (pulls `rfd 0.17`, `tauri-plugin-fs 2.7`), used from
  Rust only, no JS permission. `protocol/src/dialog.rs` `DialogAsk` (`data-file`, `proto-files`,
  `proto-folder`, `checkout {name, startIn}`, `save-report {suggestedName, text}`), answer
  `Vec<String>` (empty = cancelled). `app/src/dialogs.rs` takes a queued answer first
  (`e2e_answer_dialog`, feature `e2e` only), else opens the native dialog; `save-report` writes the
  text to the chosen path. Titles and filters copied from Electron's `main.ts`.

### The report seam (for the orchestrator)

`core/report` is being ported by cli-front-door; this branch does not port it. The seam is
`app/src/reports.rs`:

```rust
pub trait ReportWriter: Send + Sync {
    fn render(&self, report: &HeldReport, format: ReportFormat) -> Result<String, PremanError>;
}
pub enum HeldReport { Single(RunOutcome), Group(GroupRunOutcome) }
```

`Live::with_host` installs `UnportedWriter`, which fails with
`the desktop app cannot write reports yet` / `the JSON and JUnit writers wait for the port of
core/report`. After both branches merge, implement `ReportWriter` with the report crate (junit ->
`toJunitReport`; json -> `toJsonReport` / `toGroupJsonReport`, `JSON.stringify(_, null, 2)`) and
pass it in `Live::with_host`. Everything else (retention, naming, the save dialog) already works;
the live spec `protos.e2e.ts` asserts the unported alert and must then assert the saved file.

### Renderer (`rust/desktop/ui`)

- `Overlay` is `Variables | Protos | Runner { node_id } | Settings` (one at a time), and
  `SessionStore.command_open` is the command aside.
- `protos_pane.rs` (ProtosPane.tsx), `runner_pane.rs` (RunnerPane.tsx), `command_pane.rs`
  (CommandPane.tsx), with `model/protos.rs` (14 tests from `test/renderer/protos.test.ts`) and
  `model/command.rs`. Classes are the React ones, token for token.
- Entry points: request toolbar "Manage protos" (`#request-manage-protos`) and the command toggle
  (`#request-command`, label `Copy as cURL`/`Copy as grpcurl`, `Hide the command` while open);
  sidebar "Run…" opens the runner overlay and "Copy as cURL or grpcurl" opens the aside. Neither
  sends an intent any more (`Intent::Run`/`CopyAsCommand` are now unused by the window).
- `ResponseView { run }` split out of `ResponsePane` so the runner's detail reuses it.
- `Handle` takes `column` for a vertical split (the aside and the runner list/detail).
- `MessageSkeleton` now passes `at: <active node>` like Electron's `actions.ts`.

## Checks

- `cargo fmt --all`; `cargo clippy -p preman-ui -p preman-desktop -p preman-protocol --all-targets
  -- -D warnings` and the same for `preman-ui` on `wasm32-unknown-unknown`: clean.
- `cargo test -p preman-ui -p preman-desktop -p preman-protocol`: 291 + 33 + 18 passed.
- Golden parity: `app/src/testdata/host-protos.json` holds Electron's `createEngineHost` answers to
  13 requests (list-methods with and without node, three skeletons incl. an unknown method, specs,
  collect-protos, five plan-commands incl. bad YAML / data draft / empty text, run-report missing);
  `live::tests::given_electrons_answers_when_the_rust_host_is_asked_the_same_then_they_match`
  matches them all after redacting `<root>`, `<repo>`, `<shared>`, guids, emptying `data.links`
  (the machine's shared root may hold links) and clearing YAML-parser details (ADR-003).
  Re-record:
  `PREMAN_NATIVE=off node --experimental-transform-types --import ./rust/ts-source.mjs rust/desktop/scripts/record-host-protos.ts`
  (`--experimental-transform-types` because `protos.ts` uses parameter properties).
- `bun run typecheck`, `bun run lint`, `bun run format:check`: clean; `tsc -p rust/desktop/e2e`:
  clean.
- wdio, after `rust/desktop/scripts/build.sh e2e`, from `rust/desktop/e2e`:
  - `PREMAN_TAURI_APP=1 npx wdio run wdio.conf.ts`: 9/9 spec files.
  - `PREMAN_TAURI_APP=1 npx wdio run wdio.live.conf.ts`: new `live/protos.e2e.ts` 8/8 (method
    picker, skeleton, command aside following an edit, protos overlay list / conversion review /
    empty folder / remove, runner run + detail + export). Full live suite: 4 of 5 runs green; see
    flakes.
  - `wdio.live.conf.ts` now points `PREMAN_SHARED_PROTO_ROOT` at a temp dir when unset, so the
    suite neither reads nor writes the machine's links.
- Screenshots against Electron were not taken this round (no `rust/handoff/*-protos.png`).

## Sizes (open wasm-size-budget question in MAP)

| | before (3c1542a) | after | delta |
|---|---|---|---|
| `preman-ui_bg.wasm` | 2,104,676 B (724,381 gzip -9) | 2,280,369 B (785,950) | +175,693 (+8.3 %), +61,569 gzip |
| `editor.js` | 779,442 B (260,061 gzip) | 779,442 B | 0 (the `shell` language was already in the island) |

Three panes and a dialog client cost ~170 KB raw. No budget is set yet; if one is, 2.3 MB / 800 KB
gzip is where the wasm sits now.

## Flakes

- `live/workspace.e2e.ts` (token pill on "Echo Two", preview `{{greeting}}`): reproduced. Cause:
  after the drag-move test the sidebar rows were still sliding, the click on "Echo Two" landed on
  another row, the tab never became active and both later tests failed. Fixed the waits, no retry:
  `support.ts` `open()` waits for the row to settle (`settled`, moved from workspace.e2e.ts) and
  `pick()` waits until the select offers the value (an unknown value was silently `""` while the
  environments still loaded); the token test waits for `#request-editor` on Echo Two and for the
  pill to stop moving.
- Still open: one in five full live runs failed `live/run.e2e.ts` "the runner reports the failure"
  (`#response-failure` not displayed within 10 s) while the failure was on screen in the
  diagnostic screenshot. The machine was at load 12-14 from other sessions; I could not prove the
  cause. The file passes alone (6/6). Also seen: the e2e profile is not throwaway, so the chosen
  environment leaks between app launches of one suite.

## Deviations

- `tauri-plugin-dialog` has no `buttonLabel`: Electron's "Search here" / "Link to this" are the
  system "Open".
- No "Protos" command palette entry: the Rust window has no palette yet.
- A packaged `.app` does not ship `vendor/google-protos`; `core-workspace-rs` finds them beside the
  exe or in the checkout, so a bundled app lists methods only for protos that import no
  `google/protobuf/*` until packaging copies them.
- Report export fails with the seam's message until the report writers land (above).

## Open questions

1. Native dialogs: `tauri-plugin-dialog` behind one `dialog` command and a queued e2e answer
   (proposed ADR below). The alternative is `rfd` directly; the plugin was picked because it
   parents the dialog to the window and needs no extra JS.
2. wasm size budget: see the table.
3. Should the e2e harness use a throwaway app-data dir per launch (as Electron's `harness.ts`
   does)? It would remove the leaked environment choice.
