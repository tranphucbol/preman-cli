# 087: Protos in the workspace stay relative, links are opt-in, and a link is compiled when made

Status: Accepted; supersedes 038 in part; reopens 045

## Decision

- A `.proto` inside the workspace's own checkout — the repository the workspace is in, or the
  workspace folder when no `.git` is above it — is declared relative to `.postman/`
  (`../src/main/proto/echo/echo.proto`) and goes on no link. `SpecsView::in_workspace` names those
  specs; `preman protos` lists them under _in this workspace_, the Protos pane marks them in the ok
  tone, and neither calls them "not linked" or offers to move them. A request that picks one writes
  its `schema.location` relative to its own file, which a grpcurl import with `-proto` does too.
- A link is opt-in for those protos: `PlanOptions::links` (the engine call's `links`) plans them as
  038 did, behind the pane's **Put on shared links…** for declared protos, and the review of newly
  picked ones switches between the two with one button. Conversion offers only specs outside the
  checkout unless links are asked for.
- A proto outside the checkout still goes through 038's shared link. The plan says why, once:
  "Protos outside this workspace go through a shared link, so teammates' checkouts resolve the same
  path." The pane's header no longer shows the raw shared root; it explains it in one line, and only
  when some spec is on a link.
- A link's root is derived from the chosen file, not its folder. Inside a repository it is the
  repository root, as before. In a workspace with no `.git` it is the workspace folder. Outside both,
  it is the deepest folder above the file that holds every file the proto imports, so root-relative
  imports (`import "echo/common.proto"`) resolve through the link. When no folder does, the plan
  refuses that file with the import it could not place and the `preman protos link` that would.
- `preman protos link` compiles every spec declared through the link it wrote, with the include
  directories a run would use, and prints `N of M specs compile`, each failure with 085's
  `file:line:column` and cause. It exits `1` when one fails. `--json` adds the same under `specs`.
  The pane's link rows show the count from the health it already reads.
- A plan's preview compiles each proto with the roots the plan would declare, not only those on
  disk: the workspace's include directories plus every planned entry's own. Protos found in a
  workspace that declares none, or two checkouts linked in one plan, preview as they will run.

## Rationale

The proto UX review (item 5) found 038's uniform rule hurting the case it priced and more: a healthy
workspace whose protos sit next to it showed two warning rows and a call to "Move 2 onto links…",
and adding a third proto beside them wrote `/Users/Shared/postman-protos/echo/streaming.proto`, a
path no teammate's clone resolves until each of them links it. In a folder with no `.git`, 038's
link pointed at the proto's own folder, so `import "echo/common.proto"` could not resolve through
it. `preman protos link echo …/proto/echo` printed "2 of 2 specs now resolve" and exited `0`, and
the next run failed with `import 'echo/common.proto' not found`: the count said the files existed,
not that they compiled.

038 rejected "relative when inside" because one answer to "where does a declared proto live" was
worth a regression for repository-local workspaces. The review measured the other side of that
trade. The repository-local workspace is the common one, and a fresh clone is exactly where a link
is missing, so the rule moved the setup cost onto everyone in order to keep the display uniform.
A relative path inside a checkout is not machine-local, which was 038's objection to relative paths
out of the workspace (`../../../zas-spec`); it resolves the same on every clone. So the line is drawn
at the checkout instead of applied everywhere.

Counting what compiles, rather than what exists, is the only count that answers "will it send".
045 settled that include directories are derived and never user-set, which left nothing to do when
derivation failed. This keeps them derived, but from the chosen file's imports, and makes the escape
hatch the link: a person names the folder with `preman protos link`, and the compile says at once
whether that folder works.

The alternatives were a user-set include directory per workspace, which 045 rejected on 038's
per-machine ground and nothing here changes, and keeping links uniform while fixing only the root
bug, which leaves the warnings and the clone-time setup the review was about.

## Consequences

**A workspace holds two path styles.** Relative declarations for its own protos and canonical shared
paths for everything else sit in one `resources.yaml`; "where does it live" has two answers, which is
what 038 was written to avoid. Workspaces already converted by 038 keep their links and work as
before; nothing converts them back.

**`preman protos link` can now fail.** A script that ran it and relied on exit `0` with a broken
link sees exit `1`, and the command reads the workspace's protos, which costs one compile per spec
through that link.

**A plan can refuse a file.** A proto outside any repository whose imports no folder above it
satisfies is left alone, with the reason, instead of being linked at a folder that cannot compile it.

The recordings are not re-recorded (066). The new text and plans are kept as known differences
(085):

- `tests/cases/known-diffs/`: `protos-show`, `protos-show-explicit`, `protos-show-missing-link`
  and `color-force-protos` print _in this workspace_ for the fixture's relative specs;
  `protos-link-in-workspace` prints `0 of 0 specs compile`; `import-grpcurl-stdin-json` and
  `import-grpcurl-stdin-write` plan the fixture's proto as already declared and write a relative
  `schema.location`.
- `crates/preman-api/tests/recorded/specs.known-diffs.jsonl`: planning the workspace's own proto
  and the three conversion scenarios. `recorded.rs` now accepts a known difference in what a
  scenario writes, not only in what it returns.
- `crates/preman-api/tests/recorded/import.known-diffs.jsonl`: the five grpcurl scenarios whose
  `-proto` is in the workspace.
