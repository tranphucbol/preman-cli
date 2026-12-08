# 110: Flow expressions run in preman's own sandbox

Status: Accepted

## Decision

Evaluate, If and Condition run their TypeScript or FQL in the same QuickJS that runs request
scripts, on a thread of their own, in a fresh context per expression.

- **One script host per run**, started the first time a block needs it: a thread that owns the
  QuickJS runtime (which is not `Send`) and takes jobs over a channel. Each job gets a new context,
  so one block's globals never reach another's.
- **The variables are globals.** A script's last statement is its value. `pm.test` and `pm.expect`
  record tests (a failed one fails the block with exit `4`); `console` lines become the block's
  notes; `require`, `fetch` and every other `pm.*` throw a sentence saying what a flow script has.
  `pm.eval` throws: preman does not grade Postman evals.
- **TypeScript is stripped, not checked.** A sucrase bundle (built by
  `crates/preman-scripts/js/build.ts`) removes types when the flow compiles; a syntax error is a
  compile error with its line and column.
- **FQL is JSONata 2.3 with Postman's added functions** registered as extensions, from Postman's
  function reference. Its date functions read Luxon tokens, as that reference says, from a formatter
  and parser written here. A call to a function FQL does not have is a compile error naming it and
  where.
- **One budget.** An expression stops after `--timeout-script` (5 s), the option request scripts
  already have, with `script timed out after 5 s`. Truthiness is JavaScript's for TypeScript and
  JSONata's `$boolean` for FQL; a throw fails the block.
- **Validate's schemas** are checked by the Rust `jsonschema` crate, drafts 4 to 2020-12, with no
  network and no disk for `$ref`. A Fail packet is `{ data, errors }`, each error in Ajv's shape
  (`instancePath`, `schemaPath`, `keyword`, `params`, `message`), since that is what a Postman
  script author has seen.

## Rationale

preman already ships a QuickJS sandbox built to Postman's script semantics (record 070); a second
JavaScript engine for one-line expressions would be a second set of semantics to keep in step.
A thread of its own keeps the flow scheduler async and `Send` while the runtime stays on one thread,
and a fresh context per job is what makes the blocks independent without a second runtime each.

Stripping TypeScript instead of type-checking it means a type error does not stop a run, which is
the trade every transpile-only toolchain makes; the TypeScript checker alone would weigh more than
the whole page. Bundling JSONata rather than
writing an FQL interpreter keeps preman to one definition of the language, and the extra functions
are checked against a fixture of 159 examples from Postman's reference
(`crates/preman-scripts/tests/fixtures/fql-reference.json`). Where the reference's own example is
wrong (`$append` drops an item, `$asinh` repeats `$asin`, `$uuid` without parentheses), the fixture
keeps preman's answer and says why.

The plan named a new `--script-timeout`; the existing `--timeout-script` already meant each
script's budget, and two options for one number would have been one too many.

## Consequences

- The binary carries sucrase (298 KB) and FQL (106 KB) as script text, loaded only when a flow
  first needs them.
- The FQL editor's `$` menu and the engine's compile check read the same list of functions, so the
  editor cannot offer what a compile rejects.
- An expression cannot reach the network, the files or another block's state; a block that needs a
  request has a Request block for it.
- preman's JSONata may differ from the version Postman runs, and the Luxon subset is the tokens the
  reference uses; a query that leans on either edge can answer differently in the two apps.
