# Proto UX review: desktop app and on-disk/CLI organization

## Status

Every pain point below has been worked on. The review itself is left as it was written, so the
flows and screenshots it describes are the ones before these changes.

| #   | Pain point                                          | Fixed in                                                                                                                                                                                                                                         |
| --- | --------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| 1   | Send and the picker read different schemas          | #32 (plan C, record 084)                                                                                                                                                                                                                         |
| 2   | The request's proto is invisible and hard to set    | #36 (plan D, record 088), #41 (sidebar Method, **Manage protos**)                                                                                                                                                                                |
| 3   | Compile errors give no line, column or did-you-mean | #34 (plan B, record 085), #38 (plan G: the picker's failed-file rows), #41 (the picker's quoted line, **Open**, **Reveal**, **Retry**), record 093 (**Open** at the line); record 090: `protos.includeDirs`, the import root it said was missing |
| 4   | The picker and Generate hit dead ends               | #32 (Generate), #38 (plan G: grouped rows, **Not loaded**, notices)                                                                                                                                                                              |
| 5   | The shared link is forced onto in-repo protos       | #39 (plan H, record 087), #41 (`preman protos unlink`)                                                                                                                                                                                           |
| 6   | Falling back to the descriptor is silent            | #33 (plan A: the warning strip), #36 (the chip's amber dot)                                                                                                                                                                                      |
| 7   | Error surfaces contradict each other                | #33 (plan A: **Not sent** and its part tag), #34 (the `run` hint), #38 (the banner clears)                                                                                                                                                       |
| 8   | The Protos pane shows no health                     | #37 (plan F)                                                                                                                                                                                                                                     |
| 9   | Moving a request breaks its proto path              | #33 (plan A)                                                                                                                                                                                                                                     |
| 10  | CLI gaps                                            | #35 (plan E, record 089), #33 (the import warning, record 086)                                                                                                                                                                                   |
| 11  | Copy and labels are inconsistent                    | #33 (plan A); #40 (plan I, record 091): `preman copy`'s `onMessage` reason                                                                                                                                                                       |
| 12  | Docs drift                                          | #32, #35, #39 in part; #40 (plan I): the guides rewritten around a request's proto                                                                                                                                                               |

#41 ("proto leftovers") finished what these left open: **Manage protos** on the proto chip, the
Method in the sidebar's **New gRPC request**, the picker's failing line with a caret and **Open**,
**Reveal** and **Retry** on it, and `preman protos unlink` with **Unlink** in the Protos pane.
Record 093 then made that **Open** go to the line and column in the user's editor, and put it on
every other surface that shows a proto failure's place.

Date: 2026-12-02. Scope: everything a user touches to make a unary gRPC request work in preman,
in the desktop app (`apps/web`, `apps/desktop`, `crates/preman-api`) and on disk / in the CLI.
Nothing in product code was changed for this review.

The user's complaint: _"review the UI/UX and the organization of proto, currently it's too hard to
use for users"_.

- Screenshots: `docs/reviews/proto-ux/` (34 PNGs from the built desktop app, 1400 px
  wide, preman-dark, Islands, default density). They are not in the repository; the report names
  each one by its file name.
- Mockups for the top three UI proposals, not in the repository either: `proto-ux/mockups.html`,
  rendered to `proto-ux/mockups.png`. They use the token names and preman-dark values of
  `apps/web/island/app.css`.
- How the evidence was gathered is at the end ([Method](#method)).

## Summary

The engine is capable. It resolves root-relative imports, falls back to an embedded descriptor,
lists the methods it found, and plans its file writes before making them. A user still has a hard
time, because:

1. **The proto that matters is hidden, and there are two of them.** Send resolves the method
   through the request's own `schema.location`. The method picker, Generate example and the import
   roots come from `.postman/resources.yaml`. Neither one appears on the request bar. The per-request
   field sits under the fold of the Settings tab, as a typed path relative to the request file.
2. **Failures do not say where or what to do.** A parse error has no line or column, and an
   unresolved import gets no suggestion. Six include directories are printed on every failure,
   including a `target/debug` path. The picker says "Nothing matches." for three different
   problems, and a window banner keeps showing an error that has already been fixed.
3. **The shared-link model is the first thing the Protos pane shows**, even when the workspace
   needs no links. A healthy in-repo workspace gets two "not linked" warnings. Adding a proto from
   the same repo rewrites its path to `/Users/Shared/postman-protos/...`. In one case this review
   reproduced, `preman protos link` reported "2 of 2 specs now resolve" and the next run failed on
   an import.

## Ranked pain points

| #   | Pain point                                                                                                                                                                                                           | Severity | Where   |
| --- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------- | ------- |
| 1   | Send uses `schema.location`, while the picker and Generate use `resources.yaml`. The two disagree, and nothing on screen shows which one is in effect                                                                | High     | both    |
| 2   | The request's proto is invisible and hard to set. The field is buried in Settings and takes a typed path relative to the request file. A new gRPC request never asks for a proto or a method                         | High     | desktop |
| 3   | Proto compile errors give no line or column and no did-you-mean, add include-dir noise, and offer no way to add an import root                                                                                       | High     | both    |
| 4   | The picker and Generate hit dead ends: "Nothing matches." covers three different states, and Generate fails on requests that run                                                                                     | High     | desktop |
| 5   | The shared-link model is forced onto in-repo protos and uses jargon. A link can "resolve" while imports break                                                                                                        | High     | both    |
| 6   | Falling back to the embedded descriptor is silent in the app                                                                                                                                                         | Medium   | desktop |
| 7   | Error surfaces contradict each other or mislabel the failure: a stale banner, response tabs and a "configuration" tag on a request that was never sent, YAML key names, and `run` missing the hint that `lint` gives | Medium   | both    |
| 8   | The Protos pane shows no health: no load status, method count or import roots                                                                                                                                        | Medium   | desktop |
| 9   | Paths use two relative bases, and moving a request breaks its proto path                                                                                                                                             | Medium   | both    |
| 10  | CLI gaps: no `--proto`/`--import-path`, `protos` and `lint` never compile, and `import grpcurl` drops import paths and predicts the wrong error                                                                      | Medium   | CLI     |
| 11  | Copy and labels are inconsistent: the placeholder uses the `/` method form, `{{grpc_host}}` doesn't match `grpc_url`, the link icon stands for "Manage protos", and a trailing `Resolution note:` is empty           | Low      | both    |
| 12  | Docs drift: the guide says `resources.yaml` drives method lookup, and the desktop guide never mentions the picker or Generate                                                                                        | Low      | docs    |

## How the flows look today

### A. Opening a gRPC request (happy path)

| Step                       | What the user sees                                                                                                                                                                                                                                                                        | Evidence                                                                                                                                      |
| -------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------- |
| Open `payment/Ping`        | The request bar shows a TLS lock, a `{{grpc_url}}` field, a method path field `test.echo.EchoService.Ping`, a chevron ("Pick a method"), a link icon ("Manage protos"), Send, Save and a command icon. Nothing says which `.proto` the request uses.                                      | `proto-ux/01-grpc-request-editor.png`                                                                                                         |
| Find the proto file        | Open Settings and scroll past Name and Description to **Proto file** `../../../src/main/proto/echo/echo.proto`, with the hint "Relative to this request file." and "No embedded descriptor. The proto file above is how this method is resolved." It is text only, with no browse button. | `01b-request-settings-proto-file.png`, `01c-request-settings-proto-file-scrolled.png`; `apps/web/src/request_editor.rs:1558-1573`, `:154-158` |
| Pick a method              | A palette dialog titled "Filter methods" lists `test.echo.EchoService.Echo` and `.Ping`, each with `src/main/proto/echo/echo.proto` on the right.                                                                                                                                         | `02-method-picker.png`; `request_editor.rs:707-780`, `model/palette.rs:239-258`                                                               |
| Message → Generate example | The app asks "Replace the message with an example?" and then writes a skeleton. String fields that match variable names become `{{name}}`.                                                                                                                                                | `03a-body-tab.png`, `03b-generate-confirm.png`, `03c-generated-skeleton.png`; `crates/preman-api/src/protos.rs:116-150`                       |
| Send (no server)           | "Could not reach the server / UNAVAILABLE", followed by a verbatim line that ends in an empty `Resolution note: `.                                                                                                                                                                        | `04-send-unavailable.png`                                                                                                                     |

### B. Managing protos

| Step                                                                | What the user sees                                                                                                                                                                                                                                                                                                                                                                             | Evidence                                                                             |
| ------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------ |
| Click the link icon or run the palette's "Protos" command           | The **Protos** pane has a raw shared-root path in mono as its header and a "PROTOS (2)" list: `../src/main/proto/echo/echo.proto` and `common.proto`, each marked **"not linked"** in warning colour with a trash icon. The footer has "Add protos…", "Add a folder…" and "Move 2 onto links…". The rest of the pane is empty, and nothing explains what a link is or whether the protos load. | `05-protos-pane.png`; `apps/web/src/protos_pane.rs:202-328`, `model/protos.rs:12-16` |
| "Move 2 onto links…"                                                | Review: Links `echo → <ws>/src/main/proto/echo` "create". The protos are rewritten to `/Users/Shared/postman-protos/echo/echo.proto` ("was ../src/main/proto/echo/echo.proto"), with "Writes 2 into resources.yaml" and Cancel/Apply.                                                                                                                                                          | `06-protos-convert-review.png`                                                       |
| Add the undeclared `streaming.proto`, which sits in the same folder | The plan creates the link and rewrites the path to `/Users/Shared/postman-protos/echo/streaming.proto`.                                                                                                                                                                                                                                                                                        | `07-protos-add-file-review.png`                                                      |
| Settings → Protos                                                   | "Shared proto root `/Users/Shared/postman-protos`", "Use the default", and the hint "Workspaces always record the default. Overriding it only moves where this machine looks, and re-opens the workspace."                                                                                                                                                                                     | `15-settings-protos.png`; `apps/web/src/settings.rs:104-168`                         |

### C. Creating a gRPC request

| Step                          | What the user sees                                                                                                                                                         | Evidence                                                        |
| ----------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------- |
| `+` → "New request or folder" | Type is HTTP (selected by default) or gRPC, plus Name and In. No proto or method field.                                                                                    | `13a-create-form.png`; `apps/web/src/dialog.rs:183-305`         |
| Sidebar "New gRPC request"    | A name prompt only.                                                                                                                                                        | `13b-new-grpc-name.png`                                         |
| New editor                    | The method path is empty. Message says "Set a method path first: the example comes from its proto."                                                                        | `13c-new-grpc-empty.png`, `13d-new-grpc-message.png`            |
| Send without a method         | "The request could not be built", with `cannot parse methodPath ""` / `expected <package>.<Service>.<Method>`. The placeholder in the field said `package.Service/Method`. | `13e-new-grpc-send-empty.png`; `request_editor.rs:55`           |
| Pick Ping, then save          | The file gets `methodPath`, `url: ""` and `schema.location: ../../../src/main/proto/echo/echo.proto`. The picker wrote the relative location.                              | `13f-new-grpc-picked.png`; `apps/desktop/src/protos.rs:135-140` |

### D. When something is broken

| Case                                               | Desktop                                                                                                                                                                                                                                                                                                 | CLI (`preman run`)                                                                                                  |
| -------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------- |
| Wrong method `Pong`                                | Good: `method "Pong" not found on test.echo.EchoService` plus the available methods (`09-wrong-method.png`).                                                                                                                                                                                            | Same, exit 1. Good.                                                                                                 |
| Missing proto (`ech0.proto`)                       | "The request could not be built" with `no usable schema for … / schema.location resolved to <abs> / and the request has no methodDescriptor to fall back to` (`10a`). **Generate still works** from the declared spec (`10b`).                                                                          | Same text, exit 1, no hint. `lint` reports the same fault with a hint: "correct the path, or run `preman protos`…". |
| Parse error in `echo.proto`                        | Send shows `failed to load <abs>/echo.proto: expected a message field, oneof, reserved range, enum, message, option or '}', but found '{'` and 6 include dirs, including `…/preman/target/debug/vendor/google-protos` (`11a`). The picker shows "Nothing matches." with a window banner (`11b`, `11c`). | Same, exit 1. **No line or column.**                                                                                |
| Import `echo/commons.proto` (typo)                 | Response: `import 'echo/commons.proto' not found` plus 6 dirs. The window banner above it **still shows the old parse error** (`12a`). The Protos pane rows still say only "not linked" (`12b`).                                                                                                        | Same, exit 1. No line, no did-you-mean, although `echo/common.proto` exists.                                        |
| Descriptor-only request (`./does-not-exist.proto`) | Send runs from the descriptor with **no visible warning** (`08d`). Generate fails with `no declared spec defines pe.aev2.ExchangeService.Exchange` and lists the unrelated echo methods (`08c`).                                                                                                        | Run prints a warning. `lint`: `grpc-schema-descriptor-only` warning.                                                |
| `resources.yaml` declares nothing                  | The picker opens empty with "Nothing matches." (`14a`). Generate: `no declared spec defines … / no methods were found; check localResources.specs in .postman/resources.yaml` (`14b`). **Send still works** (`14c`).                                                                                    | `run` works, and `preman protos` prints "(no protos declared)", exit 0.                                             |

## Pain points in detail, with proposals

Each proposal gives its cost (S ≈ a day, M ≈ a few days, L ≈ a week or more), the files it
touches, and its decision-record weight under the conventions in `AGENTS.md`.

### 1. Two sources of truth: `schema.location` and `resources.yaml` (High)

- **What the user tries:** declares a proto in the Protos pane and expects requests to use it, or
  fixes a request's Proto file and expects Generate to follow.
- **What happens:** Send resolves only `schema.location` (`crates/preman-grpc/src/schema.rs:125-138`,
  `:206-244`). The picker and Generate index only `localResources.specs`
  (`crates/preman-api/src/protos.rs:99-150`, `apps/desktop/src/protos.rs:58-105`). The import roots
  come from the declared specs as well (`crates/preman-workspace/src/resources.rs:100-112`).
  - With `specs: []`, Send works and the picker and Generate are empty (`14a`, `14b`, `14c`).
  - With a broken `schema.location`, Generate still fills the body and Send fails (`10a`, `10b`).
  - On a descriptor-only request, Send works and Generate fails (`08c`, `08d`).
- **Why it's hard:** the user cannot predict which file a button reads. `docs/guide/protos.md` says
  the opposite of what Send does: "A gRPC request finds its method through the .proto files the
  workspace declares".
- **Proposal:**
  - Make the request's resolved schema the single input for everything request-scoped. Generate
    builds from the same schema Send would use: its `schema.location`, else the embedded
    descriptor (`load_descriptor_set` already exists, `crates/preman-protobuf/src/schema.rs`).
  - Keep `resources.yaml` as the workspace catalogue that the picker offers and that seeds import
    roots.
  - Whenever the picker or the new proto chip writes a `schema.location` that is not declared,
    plan the declaration with it, so the two stay in sync.
  - Add a lint warning, `grpc-schema-undeclared`, for a `schema.location` that `specs` does not
    list.
- **Cost:** M.
- **Touches:**
  - `crates/preman-api/src/protos.rs` (skeleton per request)
  - `crates/preman-protocol/src/engine.rs` (`MessageSkeleton` takes the request node)
  - `apps/desktop/src/protos.rs`
  - `apps/web/src/request_editor.rs` (Generate)
  - `crates/preman-api/src/lint.rs` (new rule, record 057 style)
  - `docs/guide/protos.md`
- **Decision weight:** yes. It redefines what "declared" means and makes one picker action write
  two files. Add a record ("A request's proto is its schema.location; declarations are a
  catalogue") that amends 038's picker behaviour. The two-file write must go through the existing
  reviewed-plan path (`specs.rs` `plan_specs`/`apply_spec_plan`) and keep the one-value YAML splice
  of record 069.

### 2. The request's proto is invisible and hard to set (High)

- **What the user tries:** to see or change which `.proto` a request uses, or to make a new gRPC
  request work.
- **What happens:** the bar shows only the URL and method (`01`). The file lives in
  Settings → Proto file, under the fold, as free text relative to the request file, with no browse
  button (`01b`, `01c`; `request_editor.rs:1558-1573`). The "Manage protos" link icon opens the
  workspace pane, not the request's file. The create form and the sidebar "New gRPC request" never
  ask for a proto or a method (`13a`, `13b`; `crates/preman-api/src/mutate.rs:199-215`). Sending
  with an empty method gives a parse error instead of "pick a method" (`13e`).
- **Why it's hard:** Postman users expect the service definition next to the method. Here the one
  input that decides whether the request can be built is the hardest one to find.
- **Proposal (mockup P1):**
  - A **proto chip** at the start of the method field: the basename and a health dot (ok, warn for
    descriptor fallback, danger for missing, parse or import errors, glyph for none).
  - The chip opens a popover with the workspace-relative path, method count and the import root
    that worked; other known protos (declared and discovered); "Choose a .proto file…" (native
    dialog); "Open in editor"; and "Manage workspace protos…".
  - The chevron picker stays.
  - The create form gets an optional **Method** field that opens the picker.
  - Send with an empty method shows "Pick a method first" with a button to open the picker.
- **Cost:** M.
- **Touches:**
  - `apps/web/src/request_editor.rs:576-705` (bar), `:54-61` (constants)
  - `apps/web/src/model/request.rs`
  - a new `EngineCall::DescribeSchema { node }` in `crates/preman-protocol/src/engine.rs`
  - `apps/desktop/src/protos.rs` and `live.rs`; `crates/preman-api/src/protos.rs`, cached by mtime
    like `ProtoCache`
  - a new dialog kind in `crates/preman-protocol/src/dialog.rs` and `apps/desktop/src/dialogs.rs`
  - `apps/web/src/dialog.rs` (CreateForm)
  - `docs/design-system.md`: the chip is a new control and needs a token row
- **Decision weight:** low. It is UI plus one read-only engine call, with no process-model change.
  The chip sits inside the 30 px content-tier field, so it doesn't mix tiers.

### 3. Proto compile errors are not actionable (High)

- **What the user tries:** to fix a typo in a `.proto`, or a wrong import.
- **What happens:**
  - Parse error: `failed to load <abs>/echo.proto: expected a message field, oneof, reserved range,
enum, message, option or '}', but found '{'`, with no line or column.
  - Import: `import 'echo/commons.proto' not found`, with no line and no did-you-mean, although
    `echo/common.proto` exists next to it.
  - Both print `include dirs tried:` with 6 absolute dirs. The last one is
    `…/repos/preman/target/debug/vendor/google-protos` in the app and `…/crates/preman-workspace/vendor/google-protos`
    in the CLI (`11a`, `12a`; CLI cases 5 and 6 below; `crates/preman-grpc/src/schema.rs:140-146`).
  - protox's error is a `miette::Diagnostic` with a source span, but preman keeps only
    `e.to_string()` (`crates/preman-protobuf/src/schema.rs:143`). The TypeScript build printed the
    line (`crates/preman-grpc/tests/errors.jsonl:66,86`; `known-diffs.jsonl:1`), so this is a
    regression of the port.
  - There is no way to add an import root. ADR 045 rejected a user-set include dir; the workaround
    is to declare a file under that root (`docs/reference.md:452-455`).
- **Why it's hard:** the user has to open the file and hunt for the error. The include-dir list is
  noise for a parse error, and a build path leaks into user output.
- **Proposal (mockup P2):**
  1. In `load_proto_file`, format protox errors as `path:line:col: message` from the diagnostic's
     label span.
  2. Print `include dirs tried:` only for not-found errors. Show the bundled root as
     `(bundled google protos)` instead of its install path.
  3. For a not-found import, add `did you mean "<x>"?` when a file with the same basename, or within
     a small edit distance, exists under any import root.
  4. In the app, a proto-specific failure body: an excerpt with a caret, "Open <file> at L:C",
     "Choose the file…" (which derives the import root from `chosen path − import string` and
     declares that file, automating the documented workaround), Retry, and the roots folded under
     "Where preman looked".
- **Cost:** S for 1–3, M for 4.
- **Touches:** `crates/preman-protobuf/src/schema.rs:143`, `:286-323`;
  `crates/preman-grpc/src/schema.rs:140-146`; `apps/web/src/response_pane.rs:396-441`;
  `apps/web/src/model/response.rs:186-200`; a structured failure (file, line, col, suggestion) in
  `crates/preman-protocol`.
- **Decision weight:**
  - Record 065 says preman's own messages are byte for byte. `failed to load {proto}: {cause}`
    keeps its shape, and `{cause}` is library text, so adding the location is allowed. Dropping
    `include dirs tried:` for parse errors changes preman's text, so it needs an `errors.jsonl`
    known-diff entry and a line in record 065's spirit ("deliberate deviation").
  - A user-set import root reopens ADR 045. Propose it only as derived-from-a-chosen-file (no new
    config key) unless the team decides otherwise.

### 4. Picker and Generate dead ends (High)

- **What the user tries:** opens the picker in a workspace that declares nothing, or one whose
  proto is broken. Or clicks Generate on a migrated, descriptor-only request.
- **What happens:**
  - The picker shows "Nothing matches." with an empty filter in both cases (`14a`, `11b`). Load
    failures go to a window banner, which outlives the fix (`11c`, `12a`).
  - Generate on a descriptor-only request lists unrelated methods (`08c`). Generate with no specs
    shows `check localResources.specs in .postman/resources.yaml` (`14b`), which points at a YAML
    key when the app has a pane for it.
  - Streaming methods disappear from the list instead of showing as unsupported.
- **Why it's hard:** "Nothing matches." describes the filter, not the cause, and there is no next
  step.
- **Proposal (mockup P3):**
  - Three states: no protos (with "Declare the N found" from a bounded scan of the workspace's repo
    via `collect_proto_files`, plus "Choose .proto files…"), all failed, and filter miss.
  - Group methods by file. A failed file becomes a row with its line and an Open action, not a
    window banner.
  - Show undeclared protos found by the scan dimmed; choosing one of their methods plans the
    declaration.
  - Show streaming methods marked "not supported".
  - Generate on a descriptor-only request uses the descriptor (see #1).
- **Cost:** M.
- **Touches:** `crates/preman-protocol/src/engine.rs:133-154` (`MethodChoices` gains per-spec
  status); `apps/desktop/src/protos.rs:58-90`; `crates/preman-api/src/protos.rs:99-112`, `:161-191`;
  `crates/preman-api/src/specs.rs` (scan); `apps/web/src/model/palette.rs:239-258`;
  `request_editor.rs:707-780`.
- **Decision weight:** low. The scan must be bounded (the walk boundary of `resources.rs:165-175`)
  and must not run on every picker open. Check it against `docs/performance.md`.

### 5. The shared-link model is forced on in-repo protos (High)

- **What the user tries:** to keep the protos that live in their own repo working, or to add one
  more from the same folder.
- **What happens:**
  - A healthy workspace with relative specs shows two warning-coloured **"not linked"** rows and a
    "Move 2 onto links…" call to action (`05`).
  - Adding `streaming.proto`, next to the declared ones, rewrites it to
    `/Users/Shared/postman-protos/echo/streaming.proto` and creates a link (`07`). This is record
    038's uniform rule; the record itself accepted that a repo-local workspace stops being
    self-contained.
  - In a folder without `.git`, the link is named after, and points at, the proto folder
    (`06`: `echo → <ws>/src/main/proto/echo`). The root-relative import `echo/common.proto` then
    cannot resolve. In the CLI, `preman protos link echo <ws>/src/main/proto/echo` printed
    **"2 of 2 specs now resolve"**, and the next `run` failed with
    `import 'echo/common.proto' not found` (CLI case 13).
  - The pane's header is the raw shared root in mono (`05`). The default is macOS-shaped (record
    038 notes Windows and Linux need another).
- **Why it's hard:** a user coming from Postman thinks in "this request uses this file". Links are
  a team-sharing mechanism, but the app presents them as the primary state and flags the normal case
  as a warning.
- **Proposal:**
  - Make links opt-in. A proto inside the workspace's own repo is recorded workspace-relative and
    shown as "in this workspace" (ok tone), not "not linked". Links are offered only for files
    outside the repo, and the plan explains why ("so teammates' checkouts resolve the same path").
  - `protos link` and the pane's "resolve" count should compile each spec and report import
    failures, not only check that a path exists.
  - When the link root would be a proto folder (no `.git`), pick the ancestor that makes the spec's
    imports resolve, or refuse with that reason.
  - Replace the raw root header with a one-line explanation, shown only when links exist.
- **Cost:** M–L.
- **Touches:** `crates/preman-api/src/specs.rs` (plan_specs, describe_specs, link_checkout);
  `crates/preman-workspace/src/links.rs:9-115`; `resources.rs:47-71`;
  `apps/web/src/model/protos.rs:12-16`; `protos_pane.rs`; `apps/cli/src/render/protos.rs:61-122`.
  Recorded cases `protos-*` will change output.
- **Decision weight:** **high**. This reverses the uniform rule of record 038, an alternative that
  record explicitly rejected. It needs a new record that supersedes the relevant part of 038 (change
  038's status rather than editing it) and states the cost: workspaces would hold mixed path styles.
  The recorded `protos-*` CLI cases are TypeScript goldens. Changing `preman protos` output means
  either a new subcommand or flag, or an accepted deviation.

### 6. Descriptor fallback is silent in the app (Medium)

- **What happens:** when the file is missing and the request has an embedded descriptor, the engine
  emits the run warnings `schema file not found` and `using the descriptor embedded in the request;
it may be stale or partial` (`crates/preman-grpc/src/schema.rs:14-15`, `:216-226`). The CLI prints
  them. The desktop writes them only to stderr (`apps/desktop/src/run_live.rs:81-83`), and the
  response pane has no place for warnings (`08d`).
- **Why it's hard:** the user edits the body against a schema that may be truncated. ADR 033 found
  184 of 188 cloud descriptors truncated, and nothing says so.
- **Proposal:** a warn strip above the response body ("Ran from the embedded descriptor: <file> is
  not on disk"), and a warn dot on the proto chip.
- **Cost:** S.
- **Touches:** the run outcome in `crates/preman-protocol` (carry warnings);
  `apps/desktop/src/runs.rs`, `run_live.rs`; `apps/web/src/response_pane.rs`.
- **Decision weight:** none.

### 7. Error surfaces contradict each other or mislabel the failure (Medium)

- **What happens:**
  - The window banner "Some protos could not be loaded." (`SessionStore::fail`,
    `apps/web/src/session.rs:182-184`) stays after the proto is fixed, above a newer, different
    error (`12a`).
  - A build failure still shows Body, Headers, Cookies, Tests and Timeline tabs, with a red
    "configuration" tag (`10a`).
  - Messages say `schema.location` where the UI says "Proto file".
  - `run` says `no usable schema…` without a hint, while `lint` on the same fault says "correct the
    path, or run `preman protos`" (CLI cases 4 and 12).
- **Proposal:**
  - Key the proto banner to its source and clear it on the next successful `ListMethods` or reload.
  - For a build-stage failure, replace the response tabs with "Not sent" and a stage tag ("proto",
    "method").
  - Map YAML keys to UI labels in `failure_copy` (`model/response.rs:186-200`).
  - Give `no usable schema` the hint lint already has, and add the fact that matters: "relative to
    `<request dir>`".
- **Cost:** S.
- **Touches:** `apps/web/src/session.rs`, `shell.rs:384-393`, `response_pane.rs:132-136`;
  `crates/preman-grpc/src/schema.rs:233-244`.
- **Decision weight:** the `run` hint adds a line to preman's own error text. Under record 065 this
  needs an `errors.jsonl` known-diff, or the hint can live in the CLI renderer only.

### 8. The Protos pane shows no health (Medium)

- **What happens:** rows show only the path, "not linked"/"missing" and a trash icon
  (`protos_pane.rs:310-328`). A broken `echo.proto` looks identical to a good one (`12b`). There is
  no method count, no "used by N requests" and no import roots. `describe_workspace` computes
  `include_dirs` (`crates/preman-api/src/inspect.rs:42`, `:76`), but the page never receives it.
- **Proposal:** each row gets a status (ok · N methods / failed · L:C / missing), "used by N
  requests", and a disclosure with the import roots. Load status reuses `ProtoCache`.
- **Cost:** S–M.
- **Touches:** `crates/preman-api/src/specs.rs` (describe_specs), `protos.rs`;
  `crates/preman-protocol`; `apps/web/src/protos_pane.rs`.
- **Decision weight:** none.

### 9. Two relative bases, and moving a request breaks it (Medium)

- **What happens:** `specs` are relative to `.postman/` (`resources.rs:130`), while `schema.location`
  is relative to the request file. The fixture's `Ping` needs `../../../src/…` and
  `nested/Deep Echo` needs `../../../../src/…`. `move_node` rewrites only `order`
  (`crates/preman-api/src/mutate.rs:528-589`), so moving `Ping` into `nested/` resolves to
  `<ws>/postman/src/main/proto/echo/echo.proto` and fails (CLI case 14). Postman itself writes
  absolute paths, which survive a move but not a machine change.
- **Proposal:** when a request or group moves (`move_node`), and when one is duplicated across
  folders, re-relativise a relative `schema.location` as a one-value splice (record 069). Show
  paths in the UI workspace-relative (P1 popover), whatever is stored.
- **Cost:** S.
- **Touches:** `crates/preman-api/src/mutate.rs` (`move_node`, `duplicate_request_file:348`).
- **Decision weight:** a file write in a path that didn't write that key before. Mention it in
  record 069's terms, but no new record is needed.

### 10. CLI gaps (Medium)

- No `--proto` or `--import-path` override on `run`, though grpcurl users expect them.
  `preman copy` emits them (`crates/preman-api/src/command/grpcurl.rs:68-75`), but
  `import grpcurl` drops them (`crates/preman-import/src/grpcurl.rs:58-76`).
- `preman protos` never compiles a spec and exits 0 even with a missing link (CLI cases 1 and 10).
- `lint` never parses protos and never checks that `methodPath` exists (`crates/preman-api/src/lint.rs`).
- **Bug:** the `import grpcurl` warning predicts `no declared spec defines {m}`
  (`crates/preman-api/src/import.rs:307`), but `run` fails with `no usable schema … no
schema.location`.
- `migrate` leaves gRPC requests descriptor-only, and its help says to fix them "by hand"
  (`apps/cli/src/help.txt`).
- **Proposal:**
  - `run --proto <file> [--import-path <dir>]…` (per-run override, no write).
  - `import grpcurl` writes `-proto` into `schema.location` and declares it.
  - `preman protos --check`: compile every spec, print methods or `file:line:col` errors, exit 1 on
    failure.
  - Lint rule `grpc-method-unknown` (opt-in under `--strict` if compile cost matters).
  - Fix the import warning text.
  - After `migrate`, print `preman protos` guidance.
- **Cost:** M.
- **Touches:** `apps/cli/src/args.rs`, `cli.rs`, `help.txt`; `crates/preman-runner`;
  `crates/preman-import`, `crates/preman-api`.
- **Decision weight:** new flags don't alter recorded cases. Changing `protos` exit codes would, so
  keep them behind `--check`.

### 11. Copy and labels (Low)

- `METHOD_PATH_PLACEHOLDER` is `package.Service/Method` (`request_editor.rs:55`), but the error
  says `expected <package>.<Service>.<Method>`. The parser accepts the dotted form and `/pkg.Service/Method`
  (`crates/preman-grpc/src/schema.rs:60-79`), not the placeholder's form.
- `AUTHORITY_PLACEHOLDER` is `{{grpc_host}}` (`:54`), while the fixtures and migrated workspaces use
  `grpc_url`.
- "Manage protos" uses the LINK glyph (`:643-651`), which reads as "copy link".
- The UNAVAILABLE text ends in an empty `Resolution note: ` (`04`; CLI case 3).
- `preman copy` lists `onMessage` with the reason "a script that sets a header is not in this command".
- **Proposal:** one sweep of these strings and icons.
- **Cost:** S.
- **Decision weight:** none, except that the `Resolution note` and `copy` texts are recorded output.
  Check the cases first.

### 12. Docs drift (Low)

- `docs/guide/protos.md` describes declaration as what drives lookup. `docs/guide/desktop.md` never
  mentions the picker, Generate or the Protos pane. The `migrate` help asks users to edit
  `resources.yaml` by hand.
- **Proposal:** rewrite `protos.md` around "a request's proto file", with declaration and links as
  later sections, and add the desktop flow to `desktop.md`.
- **Cost:** S.

## Compared with Postman

Postman's behaviour here is described from its public documentation and the files it writes. It
was not re-run in this session.

| Topic                     | Postman                                                                                                                                               | preman today                                                                                                 | Gap a Postman user feels                                                    |
| ------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------ | --------------------------------------------------------------------------- |
| Where the proto is chosen | Per request, in the service-definition area next to the method selector: import a `.proto`, use an API from the API Builder, or use server reflection | Per request, through Settings → Proto file (typed) or as a side effect of the picker                         | Not next to the method; no browse button                                    |
| How it is stored          | `schema: {source: file, location: <absolute path>}` or `{source: api, apiId, versionId}` (ADR 033)                                                    | The same keys; `location` relative to the request file or under a `/Users/Shared/postman-protos/<repo>` link | Relative paths break on move; links are preman's own idea (ADR 038)         |
| Import paths              | Can be added when importing a `.proto`                                                                                                                | Derived only; never user-set (ADR 045)                                                                       | No escape hatch when derivation fails                                       |
| Server reflection         | Supported                                                                                                                                             | Not supported (`README.md:190`)                                                                              | Out of scope for this review; noted because it is Postman's zero-setup path |
| Example message           | "Generate example message" from the selected definition                                                                                               | Generate example, but from declared specs rather than the request's schema                                   | Can disagree with Send (#1)                                                 |
| Workspace list of specs   | `localResources.specs` holds APIs, OpenAPI included                                                                                                   | `.proto` only; others skipped silently (`resources.rs:137-139`)                                              | Fine, but undocumented in the app                                           |

## Recommended build order

1. **Quick fixes, no decision weight (S each).**
   - #7: banner keyed to its source and cleared; a "Not sent" body for build failures.
   - #6: a warn strip for descriptor fallback.
   - #11: the copy sweep.
   - #9: re-relativise on move.
   - #10: fix the `import grpcurl` warning bug.
   - #12: docs.

   These remove the contradictions on screen without changing the model.

2. **#3 engine half (S):** `file:line:col`, did-you-mean, include dirs only for not-found errors.
   This restores what the TypeScript printed, and everything later displays it.
3. **#1 one source per request (M, new record).** The proto chip's status needs this settled.
4. **#2 proto chip, popover and create-form Method field (M, mockup P1).**
5. **#4 picker states, grouping and the discovery scan (M, mockup P3).** The #3 UI half
   (mockup P2) goes in the same pass, since both render per-file failures.
6. **#8 Protos pane health (S–M).**
7. **#10 CLI:** `run --proto/--import-path`, `protos --check`, the lint rule (M).
8. **#5 links opt-in, and import roots derived from a chosen file (M–L, new record superseding
   part of 038; reopens 045).** This goes last because it changes recorded behaviour and team
   conventions, and it benefits from #1–#4 being in place. It is also the change that most helps
   single-repo users, so decide it early even if it ships late.

## Method

Everything ran locally on macOS. Scratch copies of `tests/fixtures/ws` were made under
`$TMPDIR/opencode/protoux/` for every case that edited files.

- **Builds:** `cargo xtask desktop build`, then `cargo xtask e2e build`.
- **Desktop walk-through:** I wrote a throwaway WebdriverIO spec, `tests/e2e/live/zz-proto-ux-review.e2e.ts`,
  using `tests/e2e/support.ts`. It opened requests, opened the picker and the Protos pane, used
  Generate, and edited the fixture copy to break the proto (missing, parse error, bad import,
  descriptor-only, nothing declared). It also created a request and opened Settings.
  - Run with `PREMAN_SCREENSHOT_DIR=$PWD/docs/reviews/proto-ux cargo xtask e2e live --spec ./live/zz-proto-ux-review.e2e.ts`.
    The live config copies the fixture into a temp dir per spec and isolates the profile and the
    shared proto root.
  - 15 tests passed. **The spec was deleted afterwards**, so only `docs/reviews/` is new in
    `git status`.
  - Screenshots were downscaled to 1400 px with `sips`.
  - The local-testing skill says screenshots belong in a temp dir. This task asked for them under
    `docs/reviews/proto-ux/`, so that is where they were taken; only this report is committed.
- **CLI** (`target/release/preman`; `$T` is the scratch dir):
  1. `preman protos -d ws`: prints "not on a shared link" and the 2 relative specs; exit 0.
  2. `preman lint -d ws --verbose`: `grpc-schema-descriptor-only` warning on Descriptor Only;
     2 warnings in 5 requests; exit 0.
  3. `preman run payment/Ping -d ws` (no server): `✗ UNAVAILABLE … Resolution note: `; exit 2.
  4. `schema.location` changed to `ech0.proto`: `error: no usable schema for test.echo.EchoService.Ping`
     / `schema.location resolved to …/ech0.proto` / `and the request has no methodDescriptor to fall
back to`; exit 1.
  5. `message EchoRequest {{` in `echo.proto`: `error: failed to load …/echo.proto: expected a
message field, oneof, reserved range, enum, message, option or '}', but found '{'` plus
     `include dirs tried:` ×6; exit 1.
  6. `import "echo/commons.proto"`: `error: failed to load …: import 'echo/commons.proto' not found`
     plus 6 dirs; exit 1.
  7. and 8. A wrong method or service: a clear error with the available methods; exit 1.
  8. `specs: []`: `run` still resolves (`schema proto-file`), and `preman protos` prints
     "(no protos declared)".
  9. Shared link: `PREMAN_SHARED_PROTO_ROOT=$T/shared preman protos -d ext` printed
     `svc-repo (missing)` … `1 link(s) to fix` (exit 0); then
     `preman protos link svc-repo $T/other/svc-repo -d ext` printed `1 of 1 specs now resolve`.
  10. `preman copy payment/Ping -d ws`: grpcurl with `-proto` and 6 `-import-path`s, plus the
      "Not in this command" table.
  11. Absolute path from another machine: `run` gives the no-hint error; `lint` gives an error with
      a `preman protos` hint; exit 1 each.
  12. Specs rewritten onto a link at the proto folder (no `.git`):
      `preman protos link echo $T/ws/src/main/proto/echo -d $T/ws` printed `2 of 2 specs now
resolve`, then `preman run payment/Ping` failed with `failed to load $T/shared/echo/echo.proto:
import 'echo/common.proto' not found` and `include dirs tried: $T/shared/echo,
…/vendor/google-protos`.
  13. `mv payment/Ping.request.yaml payment/nested/`, then `preman run payment/nested/Ping`:
      `no usable schema … schema.location resolved to $T/ws/postman/src/main/proto/echo/echo.proto`.
- **Code reading:** two exploration subagents (claude-opus-5-5) traced the desktop proto UI and the
  on-disk/CLI resolution. File and line references above come from them and from direct reads.
  Records 038 and 042, `docs/design-system.md` and `apps/web/island/app.css` were read directly.
  Records 033, 045, 057, 065 and 069 are cited from the subagents' summaries and `AGENTS.md`.
  The `Resolution note: ` text is preman's own, at `crates/preman-grpc/src/client/transport.rs:284`
  (it imitates grpc-js).
- **Mockups:** `docs/reviews/proto-ux/mockups.html`, rendered with headless Chrome to
  `mockups.png` (1400×2330).
