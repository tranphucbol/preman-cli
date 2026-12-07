# 107: Logic blocks take `preman/` ids until Postman's are known

Status: Accepted

## Decision

Nine blocks branch, wait, compute and loop in a flow. One of them is written under Postman's own
type id; the other eight under preman's namespace, with room in their descriptor for the id Postman
uses once it is known.

- **Evaluate is `logic/manipulate@1`**, Postman's block, read and written in the shape the public
  sample files show: `config.language` (`ts` or `fql`), `tscript`, `query`, and `variables` as a list
  of `{ id, key, kind, value, type: "value/reference@2" }`; inputs `variables|<id>`, outputs `out`
  and `tests`.
- **If, Condition, Validate, Delay, OR, Repeat, For and Collect are `preman/<name>@1`**: `if`,
  `condition`, `validate`, `delay`, `or`, `repeat`, `for`, `collect`. Their configs and ports are
  preman's own, named the way Postman names its others (`then`, `else`, `conditions|<id>`,
  `default`, `pass`, `fail`).
- **A descriptor carries `aliases`.** The compiler and the page find a kind by its own id or any
  alias (`KindDescriptor::reads`). When Postman's ids for these blocks are learnt, each gains its
  Postman id as an alias first, so files of both spellings run, and the switch of what preman writes
  is a second, separate change.

## Rationale

Plan 035 began with a phase 0: build each block in the Postman app, export the file, and copy the
type ids and config keys. That phase was not done; the public samples hold only Evaluate among
these nine (101 JSON flows, 32 of them with a TypeScript Evaluate, none with an FQL query or any
other logic block). Guessing the rest under Postman's namespace would write ids that look
authoritative and may name nothing, or worse, name a different block.

Record 104 already keeps preman's own kinds in `flow.nodes` under `preman/`, so the eight are its
case, not a new one. Aliases cost a field and one lookup function, and they turn the eventual
rename into a reading change that old files survive.

## Consequences

- A flow using the eight `preman/` blocks runs in preman and in CI. In the Postman app those nodes
  are whatever Postman does with a type it does not know (record 104 left that unverified), so a
  flow that leans on them is preman's until phase 0 is done.
- Evaluate's file is Postman's, so a flow with only Evaluate among these blocks is meant to open in
  both; its config was learnt from samples and not from an export made here, and changes with the
  first export that disagrees.
- The page and the compiler never name a type id for these blocks: `flow kinds` and the palette
  come from the descriptors, and the fixtures `flow-kinds.json` is regenerated from them.
- Phase 0 is still owed: each block's Postman id, config keys and ports, then an alias per block and
  a record saying which spelling preman writes.
