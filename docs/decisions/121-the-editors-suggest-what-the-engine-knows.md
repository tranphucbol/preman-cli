# 121: The editors suggest what the engine knows

Status: Accepted; amends 014, 025, 072 and 111 (the two size budgets only); its whole-page budget
is raised by [124](124-the-page-budget-takes-the-mock-pane.md)

## Decision

The request and script editors suggest as you type. The CodeMirror editors use
`@codemirror/autocomplete`, installed in an editable editor only once it has something to offer.
The native inputs get a list of their own, `SuggestList`, drawn on the popover rung. Both offer the
same names in the same order, from one pure model. Four things are suggested:

- variables after `{{`: the persisted names `read_variables` answers, plus the dynamic names
  `preman-vars` supports, in every field that shows token pills;
- HTTP header names in the headers grid's key cells and its New header input, and a few values for
  the headers that have a short list (`Content-Type`, `Accept`, `Accept-Encoding`,
  `Authorization`, `Cache-Control`, `Connection`);
- a gRPC message's fields and enum values, from the schema Send would use;
- in scripts, the `pm` API for the script's protocol and phase, the packages `require()` loads, the
  variable names a `pm.<scope>.get('…')` (and Postman's legacy `postman.*` calls) can read, and the
  members of the JavaScript built-ins the sandbox exposes (`JSON`, `Math`, `Object`, `Array`,
  `String`, `Number`, `Date`, `Promise`, `console`), Lodash's `_` and `CryptoJS`.

Variable names, dynamic names, message fields and enum values, and the names a `pm.<scope>.get`
reads come from the engine. Header names describe HTTP and are a list in the page. The window never
works out a value or a precedence: a variable suggestion shows a name and the scope the engine says
wins, never the value. The `pm` API, the built-ins, `_`, `CryptoJS` and the package list stay the
hand-written tree 014 chose, in the island's `pmSurface.ts`. The engine records
its sandbox's real surface in `crates/preman-scripts/tests/pm-surface.json`, built-ins, libraries
and the packages `require()` really loads included, and the island's tree is held to that file by
a test on each side. The island never infers the type of a user's own expression: there is no type
service, so a user variable's members are not suggested.

The list opens on `{{`, on `.` after a known object, inside a quote where a name goes, and on
Ctrl+Space where a suggestion is legal. Enter accepts, Escape closes, and Tab keeps its meaning.

The protocol gains `EngineCall::DynamicVariables` and `EngineCall::MessageShape`. The island gains
three commands, `setVariables`, `setMessageShape` and `setScriptContext`, and one event, `focus`.

The embedded page is held to 4.5 MiB of wasm (4,718,592 B) and 5.25 MiB in all (5,505,024 B), in
place of 111's 4 and 5 MiB. 106's rule sets them: each is the first quarter MiB at least 4% over the
page with the suggestions (9.5% for the wasm, because 4.25 MiB would leave only 3.4%, and 4.9% for
the whole page), weighed as `tests/e2e/perf/launch.e2e.ts` weighs it on a release web build:

| Build                         | wasm                       | whole page                 |
| ----------------------------- | -------------------------- | -------------------------- |
| `871f8ed`, before suggestions | 4,215,342 B                | 5,133,807 B                |
| with the suggestions          | 4,308,299 B (1.63 MB gzip) | 5,247,536 B (1.94 MB gzip) |
| budget                        | 4,718,592 B (+9.5%)        | 5,505,024 B (+4.9%)        |

Every other budget of 079 and 106 stands as it was.

## Rationale

023 named completion from the variable scope, and 025, which kept the answer to a token in the
engine, left it as the next separate piece of work. This record is that piece. It takes 025's two rules as given: the
window does not resolve, and an extension that cannot report anything is absent rather than inert.
A page asks for names on an editor's first focus, keyed by environment, node, catalog and the
session's variable writes, so an editor nobody types in costs nothing.

A one-line CodeMirror per grid cell would have given one completion mechanism instead of two. It
was refused for 025's reason: a view per cell in a virtualized grid. The cost is a second, smaller
implementation in the page, kept to the same order and wording by the shared model.

A TypeScript language service would type-check scripts, which 014 named as the upgrade. It was
refused on weight. The page had 109,073 B left under its 5 MiB line, and the TypeScript compiler
is several megabytes. 106 and 111 have each raised the line once already. The hand-written tree
costs the island 20 KB, every completion source included. 014's real objection to a hand-written
tree was drift, and the two pins answer that.

A message shape was preferred to completing from the Generate-example skeleton. A skeleton holds
one element of each repeated field and no enum values beyond the zero, so it cannot say what is
legal. It also has to be regenerated whenever the caret moves into a nested message.

The size line was raised rather than met. 111 left 182,997 B of wasm headroom, and the work merged
after it used all of it and 21,038 B more, so `871f8ed` already sat over the line. The suggestions
put the wasm 113,995 B over it. The growth is spread over the page's own code, no dependency
changed: the script, template and message panes that now post names, the native list and its
keyboard handling in every field and grid cell, the headers grid's New header list, and the serde
code for the message shape. A twiggy diff of the wasm before `wasm-opt` finds no function worth
cutting on its own, so getting back under would mean dropping a kind of suggestion, and the
suggestions were chosen over the line. As in 111, a line already broken gates nothing; one reset
over what ships catches the next jump. A quarter MiB step is coarse: the wasm line moves half a
MiB, because the first step would have left less than 106's 4%.

## Consequences

- Every editable script editor now shows `lang-javascript`'s local names and keyword snippets too,
  which it always published and never displayed.
- An auth scheme's credentials, which already show token pills and the token box, get the list
  too, because the list goes wherever a field shows pills. The extra keys a scheme does not read
  get neither.
- A change to `pm.ts`'s surface, or to what the sandbox exposes, fails a test until
  `pm-surface.json` is blessed (`PREMAN_BLESS=1`) and the island's tree follows. The pins prove
  that paths exist and have the same kind in every context, not that a signature or a doc line is
  right.
- The keystroke budget gains a row with the list open, measured against a sample engine that now
  answers `Variables` (200 keys over three layers) and `MessageShape` (50 fields).
- The list hides values. A user who wants to see a value still clicks the token.
- `.proto` edits are picked up on the next focus of the message editor, not by the watcher. The
  shape is not cached: a warm ask of Echo takes 0.16 ms against a 50 ms budget.
- The page grows 113,729 B over the page it started from: 92,957 B of wasm, 20,329 B of island
  JavaScript and 443 B of CSS and glue. That put the wasm 113,995 B over the 4 MiB line 111 drew
  and the whole page 4,656 B over its 5 MiB line; the wasm line moves up half a MiB and the whole
  page a quarter MiB to keep 106's 4% margin over what ships.
  The webview compiles 93 KB more wasm than at `871f8ed`. The next growth of the page has
  410,293 B of wasm and 257,488 B in all before it reopens this.
