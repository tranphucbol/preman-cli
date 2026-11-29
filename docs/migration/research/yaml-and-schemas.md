# YAML reading, writing and schema validation: what a Rust port has to match

Research for the TypeScript→Rust migration. Scope: every place `packages/core` reads, edits or
writes YAML with the `yaml` npm package (eemeli/yaml, installed **2.9.0**, declared `^2.6.1` in
`package.json:53` and `packages/core/package.json:90`), the zod schemas that validate the parsed
files (zod installed **3.25.76**, declared `^3.24.1` in `packages/core/package.json:36`), and the
Rust crates that could take each job over.

Behaviour marked **(probe)** was checked by running yaml 2.9.0 / zod 3.25.76 from this repo's
`node_modules` (scratch scripts, not committed). Everything about a crate cites its docs.rs page or
repository. Versions are the `latest` on docs.rs on 2026-11-28.

---

## 1. What the code does with YAML today

### 1.1 Readers (no writing)

| Call | Where | Notes |
| --- | --- | --- |
| `parse(text)` | `workspace/request-file.ts`, `resources.ts`, `collections.ts`, `definitions.ts`, `config.ts`, `grpc/target.ts`; desktop `engine/host.ts:229,519` | then `?? {}` and `schema.safeParse` |
| `parseDocument(text).toJS()` | `workspace/environments.ts:79` (`loadEnvironment`) | same, through the Document API |
| `parseDocument(text, { lineCounter })` | `api/grep.ts` | needs node **ranges** and line/col, see 1.4 |

A Rust reader already exists for one function: `rust/read-request-header-rs/src/port.rs`. It
pulls events from `yaml_rust2::parser::Parser` (0.13.2) and composes them itself so that scalar
resolution follows eemeli's YAML 1.2 **core** schema (`~`/`null`/`Null`/`NULL`, `true`/`True`/
`TRUE`, `0o`/`0x` ints, `.inf`/`.nan`, `yes` stays a string, `1_000` and `0b1` stay strings),
explicit `!!str`/`!!int`/… tags apply, aliases resolve, `!!set`/`!!omap`/`!!binary`/`!!timestamp`
become an opaque "other", duplicate keys fail with `Map keys must be unique`, a second document
fails with eemeli's `Source contains multiple documents; please use YAML.parseAllDocuments()`, a
BOM is stripped, and a tab after `:` (which yaml-rust2 refuses but YAML 1.2 and eemeli accept) is
retried as a space. That composer is the right base for every reader; it is ~250 lines.

Its known gap: error **messages**. Other than the two strings above it forwards yaml-rust2's
`ScanError` text, while eemeli's read like **(probe)**

```
Map keys must be unique at line 2, column 1:

a: 1
a: 2
^
```
```
Nested mappings are not allowed in compact mappings at line 2, column 4: …
Flow sequence in block collection must be sufficiently indented and end with a ] at line 2, column 1: …
```

(`prettyErrors: true` is the default: "Include line/col position in errors, along with an extract
of the source string" — https://eemeli.org/yaml/#options). These reach users through
`failed to parse ${file}` details (`mutate.ts readDocument`, which lists every `doc.errors[i].message`)
and `failed to parse ${path}: ${doc.errors[0]?.message ?? "invalid YAML"}` (`specs.ts:173-183`), and
as a grep warning (`doc.errors[0].message`).

### 1.2 Document edits (parse → mutate → `doc.toString()`)

| File / function | Operation (eemeli API) | Value passed |
| --- | --- | --- |
| `workspace/environments.ts:144` `saveEnvironmentValues` → `setKeyedValues(doc, "values", updates)` (L160-175) | `doc.get("values")`; if not a seq: `doc.set("values", doc.createNode([]))`; for each `{key,value}`: find seq item map with `item.get("key") === key` → `item.set("value", value)`; else `seq.add(doc.createNode({ key, value }))` | **raw** string for the set (keeps the old scalar node), node for the append |
| `api/mutate.ts` `setDefinitionVariable` | the same `setKeyedValues` on `variables` | as above |
| `api/mutate.ts:115` `applyEdits` (every `FieldEdit` from the desktop renderer) | `value === undefined` → `doc.deleteIn(path)`; else `doc.setIn(path, doc.createNode(value))`; empty path → usage error `an edit must name a field` | **node** (string, number, bool, object, array) |
| `mutate.ts` duplicate / create-from-contents / rename / reorder | `doc.setIn(["name"], name)`, `doc.setIn(["order"], n)` | **raw** scalar |
| `mutate.ts` `editDefinitionFile` on a missing file | seeds `parseDocument(stringify({ $kind: "collection" }))`, then `applyEdits` | |
| `mutate.ts` `replaceFileText` | parses only to validate (`the text is not valid YAML for ${basename}`), writes the **given bytes** verbatim | — |
| `api/specs.ts:479` | `doc.setIn(["localResources","specs"], doc.createNode(string[]))` (missing file → `parseDocument("")`), `writeFileAtomic(doc.toString())` | whole list replaced |

Paths the renderer sends (`packages/desktop/src/renderer/model/request.ts`, `auth.ts`):

- scalar set: `[name]`, `[url]`, `[method]`, `[methodPath]`, `[message,content]`, `[body,type]`,
  `[body,content]`, `[body,graphql,query|variables]`, `[body,file,src]`, `[schema,location|source]`,
  `[auth,type]`;
- key/value lists, map shape: set or delete `[field, key]`; array shape: set `[field, i, "key"|"value"]`;
  add / remove / toggle-disabled replace the **whole** list `[field]` with an array of
  `{…carried, key, value, disabled?}`;
- scripts: set `["scripts", i, "code"]`, or append by setting `["scripts", existing.length]` to
  `{ type, language: "javascript", code }`;
- auth: delete `[auth]`, set `[auth,type]`, set `[auth,credentials,key]`, or replace the whole
  credentials map/list.

So the complete set of primitive operations a Rust editor needs is:

1. **set a scalar** at a path, either *keeping* the old node's style and comment (raw value) or
   *replacing* the node (createNode value);
2. **insert a key** at the end of a map (eemeli pushes new pairs at the end; `YAMLMap.add` does no
   sorting unless `sortMapEntries` — https://github.com/eemeli/yaml/blob/v2.9.0/src/nodes/YAMLMap.ts);
3. **delete a key** (the pair and the comments attached to it go);
4. **replace a subtree** (list or map) with a freshly built one;
5. **append a sequence item** (`seq.add`, or `setIn([..., len])`);
6. **create missing intermediates** in `setIn`: a string step creates a map, a numeric step creates
   a sequence; setting index `k` past the end leaves holes that print as `null` items **(probe)**:
   `setIn(["scripts",2], …)` on a file without scripts gives
   `scripts:\n  - null\n  - null\n  - type: test\n    code: x`;
7. **refuse** to walk through a scalar: `Expected YAML collection at a. Remaining path: b` (thrown by
   `Collection.setIn`/`deleteIn` — https://github.com/eemeli/yaml/blob/v2.9.0/src/nodes/Collection.ts).

No code reorders keys, moves a pair, edits a comment, or touches anchors.

The "keep vs replace" rule is in `YAMLMap.add`/`YAMLSeq.set`: the previous scalar node is kept and
only its `.value` changed when `isScalar(prev) && isScalarValue(newValue)` — i.e. only for a *raw*
JS scalar, never for a node from `createNode`
(https://github.com/eemeli/yaml/blob/v2.9.0/src/nodes/YAMLMap.ts). Consequences **(probe)**:

- `setIn(["name"], "Bar")` on `name: 'Foo'` → `name: 'Bar'` (single quotes kept);
- env `value: 'q' # keep` set to `new` → `value: 'new' # keep` (comment kept);
- `setIn(["url"], createNode("https://y"))` on `url: "https://x" # url c` → `url: https://y`
  (quotes **and the inline comment** lost);
- replacing a whole list drops the comments that were on its items (`# hk`, `# between`).

### 1.3 What `doc.toString()` produces — it re-serialises the whole file

`doc.toString()` is **not** a splice. Every write through 1.2 re-prints the entire document from
the node tree with the default ToString options (https://eemeli.org/yaml/#tostring-options):
`indent: 2`, `indentSeq: true`, `lineWidth: 80`, `minContentWidth: 20`, `defaultStringType: PLAIN`,
`singleQuote: null`, `blockQuote: true`, `flowCollectionPadding: true`, `doubleQuotedAsJSON: false`,
`doubleQuotedMinMultiLineLength: 40`, `nullStr: "null"`, `trueStr: "true"`, `falseStr: "false"`.

On an **untouched** part of the file that normalises **(probe)**:

| Source | After any edit elsewhere |
| --- | --- |
| 4-space indentation, `- ` at column of key | 2 spaces, sequences indented under their key |
| `key:   'Foo'` | `key: 'Foo'` |
| `value  #  c` | `value # c` (one space before `#`) |
| `[a,  b]` | `[ a, b ]` |
| `0x1F` | `0x1f` |
| several blank lines | one |
| plain scalar longer than 80 columns | folded onto a continuation line indented 2 |
| CRLF | LF |
| `!!str 5` | `!!str "5"` |

It **keeps**: quote style of each scalar, `|-`/`>` block style, comments (top of file, inline, between
items), `---`/`...` markers, anchors and aliases, `~`. eemeli's own docs warn the comment
attachment "is not completely stable, in particular for trailing comments"
(https://eemeli.org/yaml/#comments-and-blank-lines).

New nodes from `createNode` print with the same rules as `stringify` (1.5), including **(probe)** a
multi-line string with a line longer than 80 columns becoming a *folded* `>-` block, while with
`lineWidth: 0` it stays `|-`:

```yaml
code: >-
  word word word word word word word word word word word word word word word
  word word word word word word word word word word

  short
```

That is the default for every `applyEdits` write, so a script whose `code` has a long line comes
back folded after an unrelated edit to that script.

### 1.4 grep: offsets, not values

`api/grep.ts` parses with a `LineCounter`, walks `doc.contents` (`isMap`/`isSeq`/`isScalar`), names
pair keys with `String(pair.key.value)`, skips the `methodDescriptor` key, and for each scalar
searches the lower-cased **source slice** `text.slice(node.range[0], node.range[1])` — so quotes and
block indicators are part of what matches. `lineCounter.linePos(offset)` gives 1-based `{line, col}`
and `lineStarts[]` builds the preview (`PREVIEW_LIMIT 160`, `LEAD 24`). eemeli ranges are
`[start, valueEnd, nodeEnd]` (https://eemeli.org/yaml/#parsing-documents) in **JS string indices,
i.e. UTF-16 code units**.

### 1.5 `stringify` for new files

- Defaults (`lineWidth: 80`): `mutate.ts` skeletons `{ $kind, name, methodPath|url…, order }`, group
  definition `{ $kind: "collection", name, order }`, environment `{ name, values: [] }`.
- `YAML_OPTIONS = { lineWidth: 0 }` (`postman/convert.ts:124`): `import.ts:204,327`,
  `convert.ts:261,279,284,358`. Key order is insertion order, chosen by
  `shape(obj, KEY_ORDER, DROPPED)` (`GRPC_KEY_ORDER`/`HTTP_KEY_ORDER` start
  `[$kind, name, description, …]`, `DEFINITION_KEY_ORDER = [$kind, name, description, auth, scripts, variables]`,
  `ENVIRONMENT_KEY_ORDER = [name, values]`).
- `import.ts:242` rewrites the first `^name:.*\n` line with `name: ${stringify(name, YAML_OPTIONS).trimEnd()}`.

Output style **(probe)**, which is what a Rust emitter must reproduce:

| Value | Output |
| --- | --- |
| `"a: b"`, `"*a"`, `"a #b"`, `" x"`, `"-"` | `"a: b"`, `"*a"`, `"a #b"`, `" x"`, `"-"` (double-quoted) |
| `"true"`, `"012"`, `"1"`, `"{{jwt}}"`… anything that would resolve to non-string | double-quoted |
| `""` | `""` |
| `it's "q"` | plain (no indicator problem) |
| a string containing `"` but not `'` that needs quoting | single-quoted (`quotedString`) |
| control chars / lone surrogates | forced double-quoted with escapes |
| `"yes"`, `"2020-01-01"` | plain (core schema, not 1.1) |
| `"a\nb"` | `|-` block; trailing `\n` → `|`; several → `|+`; leading space → `|2-` |
| long single-line plain (lineWidth 80) | folded at a space onto `  ` continuation lines |
| `null`, `[]`, `{}` | `null`, `[]`, `{}` |
| `1.0`, `NaN`, `1e21`, `-0`, `Infinity` | `1`, `.nan`, `1e+21`, `-0`, `.inf` (JS `Number#toString`) |
| `undefined` value in an object | key omitted |
| seq of maps | `- a: 1\n  b:\n    - 1` |
| keys `""`, `"a b"`, `"x:y"` | `"": 1`, `a b: []`, `x:y: 2` |

The decisions live in `stringifyString.ts` (`plainString`'s indicator regex
`/^[\n\t ,[\]{}#&*!|>'"%@\`]|^[?-]$|^[?-][ \t]|[\n:][ \t]|[ \t]\n|[\n\t ]#|[\n\t :]$/`, then a test
of every default non-str tag of the schema; `quotedString`'s single-vs-double choice;
`blockString`'s chomp/indent-indicator logic and `literal = !lineLengthOverLimit(…)`) and
`foldFlowLines.ts` —
https://github.com/eemeli/yaml/blob/v2.9.0/src/stringify/stringifyString.ts,
https://github.com/eemeli/yaml/blob/v2.9.0/src/stringify/foldFlowLines.ts.

### 1.6 What the tests pin

`test/mutate.test.ts` asserts mostly with `toContain` (comments survive: `# The name is what a
selector resolves against.`, `# trailing note`, `# why this header exists`; `description: |-`
survives; `methodDescriptor` preserved; `- key: hehe`; `name: Commented`) plus `parse(file)`
`toMatchObject`/`toEqual`. Byte equality is asserted only when an edit is **refused** (file
untouched) and at L299 `toBe(SCRIPTED_REQUEST)`. `test/postman.convert.test.ts:264` and
`test/import.curl.test.ts:56` compare output to itself (plan vs written file). There is no golden
snapshot of `stringify` output. So the test suite tolerates a splice-based writer; only a
rust-anything byte `diff`/`shadow` against the TypeScript would not.

---

## 2. Rust options

| Crate (version) | Model | Comments kept on edit? | Positions | Notes |
| --- | --- | --- | --- | --- |
| **saphyr** 0.4.1 | `Yaml`, `MarkedYaml` (with `Marker`s for start and end), `YamlEmitter` | No | yes, via `MarkedYaml` | "YAML 1.2 implementation in pure Rust" — https://docs.rs/saphyr/latest/saphyr/ |
| **saphyr-parser** 0.4.1 | push/pull events with `Span { start, end }` (end exclusive) | No: `Event` has no comment variant | `Marker::index()` is **in characters**, line 1-based, col 0-based | https://docs.rs/saphyr-parser/latest/saphyr_parser/struct.Marker.html, …/struct.Span.html, …/enum.Event.html |
| **yaml-rust2** 0.13.2 | events + `Yaml` + `YamlEmitter` | No | `Marker::index()` is **in bytes**; `peek`/`next_token` give the event with one `Marker`, no span | https://docs.rs/yaml-rust2/latest/yaml_rust2/scanner/struct.Marker.html, …/parser/struct.Parser.html |
| **serde_yaml** 0.9.34+deprecated | serde over libyaml | No | — | archived; version string from https://crates.io/api/v1/crates/serde_yaml |
| **serde_yaml_ng** 0.10.0 | serde over `unsafe-libyaml` | No | — | "This version only support the YAML Specification 1.1" — https://docs.rs/serde_yaml_ng/latest/serde_yaml_ng/ |
| **serde_norway** 0.9.42 | serde over `unsafe-libyaml-norway` | No | — | https://docs.rs/serde_norway/latest/serde_norway/ |
| **yaml_serde** 0.10.7 | serde-yaml fork by the YAML organisation | No | — | https://docs.rs/yaml_serde/latest/yaml_serde/ |
| **libyaml-safer** 0.3.0 | libyaml translated to safe Rust, parser + emitter | No (libyaml drops comments) | libyaml marks | "precisely matching its behavior"; errors "may look slightly different" — https://docs.rs/libyaml-safer/latest/libyaml_safer/ |
| **serde-saphyr** 2.2.0 | typed deserializer on `granit-parser`, `Commented<T>`, snippet errors, optional garde/validator | Captures/emits comments through a wrapper type, not a lossless edit | yes | https://docs.rs/serde-saphyr/latest/serde_saphyr/ |
| **yaml-edit** 0.3.6 | **rowan lossless CST** | **Yes** | positions, error recovery | `Mapping::set/remove/get/move_after/move_before`, `Sequence::push/insert/set/remove`, `try_set_path` "creates intermediate mappings" — https://docs.rs/yaml-edit/latest/yaml_edit/, …/struct.Mapping.html, …/struct.Sequence.html, https://github.com/jelmer/yaml-edit |
| **nondestructive** 0.0.29 | whitespace-preserving document with ids | **Yes** | — | "incomplete"; anchors, aliases and tags "not supported"; "Duplicate keys in a mapping are not rejected"; `007` is a string — https://docs.rs/nondestructive/latest/nondestructive/yaml/index.html |
| **yamlpath** / **yamlpatch** 1.33.1 (zizmor) | tree-sitter-yaml routes + text patches | **Yes** | exact spans | ops `Replace`, `Add` (block or single-line flow maps only, key must not exist), `MergeInto`, `Remove`, `Append` (block sequences only), `RewriteFragment`, comment ops — https://docs.rs/yamlpatch/latest/yamlpatch/enum.Op.html, https://docs.rs/yamlpath/latest/yamlpath/ |

### 2.1 Which can preserve comments and layout on edit

Only the lossless ones: **yaml-edit** (rowan CST, edits via `splice_children` —
https://github.com/jelmer/yaml-edit), **nondestructive** and **yamlpatch** (text patches over
tree-sitter spans). All three preserve the user's layout *as written*. None reproduces eemeli's
behaviour of re-printing the whole file (1.3). The serde crates and saphyr/yaml-rust2 lose comments
entirely; their emitters cannot be used on an edit path.

Fit for preman's seven operations:

- **yaml-edit** covers all of them except numeric-index intermediates with `null` holes and eemeli's
  exact refusal message; it needs a path walker of our own. Its value formatting for new nodes is
  its own, not eemeli's. 0.3.x, single maintainer, interior mutability through rowan
  (https://docs.rs/yaml-edit/latest/yaml_edit/).
- **nondestructive** has no anchors/aliases/tags and accepts duplicate keys, which would make the
  editor accept files the reader rejects — disqualifying as the parser of record.
- **yamlpatch** pulls in tree-sitter (C) and `yaml_serde`; `Add` refuses an existing key and
  multi-line flow maps; `Append` refuses flow sequences, so `values: []` (what our own environment
  skeleton writes) cannot be appended to without a fallback.

### 2.2 Span-based splicing (own code)

The same result with no new dependency: compose with **saphyr-parser** (which gives a `Span` per
event, unlike yaml-rust2's single `Marker`), keep each node's span, and splice bytes:

- set scalar, *keep style*: re-quote the new value in the old node's style (plain/single/double/
  block) and replace `span`; the trailing comment is outside the span so it survives;
- set scalar, *replace node*: replace `span` with freshly emitted text (the emitter of 2.3);
- insert key / append item: emit `key: value` / `- value` at the indentation of the existing
  siblings, after the last sibling's end-of-line (and its trailing comment lines);
- delete key / item: remove whole lines from the pair's first line to the line before the next
  sibling, taking its own comment lines;
- replace subtree: replace from the value's start to its end-of-last-line with emitted block text;
- intermediates: emit the missing path as nested block text.

Comments are invisible to the parser, so "the comment lines that belong to this pair" must be a
small line scanner of our own (a `#` that is not inside a scalar span starts a comment). Two traps:
saphyr-parser markers count **characters** (https://docs.rs/saphyr-parser/latest/saphyr_parser/struct.Marker.html),
so convert to byte offsets for splicing and to UTF-16 for anything grep reports; and whether a
quoted scalar's span includes its quotes and a block scalar's span includes its header must be
established by test before relying on it (the docs do not say).

### 2.3 Byte-identical `stringify`: none, write a small emitter

No crate emits eemeli's style. saphyr's `YamlEmitter` starts output with `---`, has only
`compact`, `multiline` and `quoted_value` switches (https://docs.rs/saphyr/latest/saphyr/struct.YamlEmitter.html);
yaml-rust2's is the same lineage; the serde crates and libyaml-safer print libyaml style (and
serde_yaml_ng resolves YAML 1.1). The input to every `stringify` call here is plain JSON-like data
(strings, finite and non-finite numbers, booleans, null, arrays, insertion-ordered objects, no
comments, no anchors), so a dedicated emitter is small:

1. block map / block seq writer: `indent 2`, `indentSeq`, `[]`/`{}` for empty, `- ` with the first
   map pair on the dash line, `undefined` keys skipped (use `serde_json::Value` with
   `preserve_order`, as the existing crate already does, plus a sentinel for undefined);
2. numbers: JS `Number#toString` semantics (`1`, `0.1`, `1e+21`, `-0`, `.inf`, `-.inf`, `.nan`) —
   `ryu-js` or a hand port; reuse whatever `crate::js::number` already does;
3. `plainString` decision: control-char → double; indicator regex → quote (or block when
   multi-line and not a key); multi-line → block; would-resolve-as-non-string (reuse
   `resolve_core` from `port.rs`) → quote; else plain, folded with `foldFlowLines(FOLD_FLOW)` when
   `lineWidth > 0`;
4. `quotedString` single-vs-double choice, `doubleQuotedString` escapes (and its own folding when
   `lineWidth > 0`), `singleQuotedString`;
5. `blockString`: chomping `-`/clip/`+`, indent indicator for a leading space, literal unless a
   line exceeds `lineWidth` (then folded `>` with `FOLD_BLOCK`), whitespace-only tail → quoted.

`lineWidth: 0` (convert/import) needs none of the folding; `lineWidth: 80` (skeletons, and every
node printed by an edit) needs `foldFlowLines` in its three modes. Port it line for line from
`foldFlowLines.ts`, counting **UTF-16 units** for widths, since eemeli measures `string.length`.

---

## 3. Replacing zod

### 3.1 What users see

Every schema failure is printed as `${issue.path.join(".") || "<root>"}: ${issue.message}`
(`config.ts:45`, `environments.ts:87`, `resources.ts:112`, `request-file.ts:38`, `mutate.ts:78`,
`import.ts:170`, `postman/model.ts:22`) — except `definitions.ts:75`, which writes **`(root)`**
instead of `<root>`. Headlines: `unexpected shape in ${filePath}` (requests), `the edit would make
${basename} unreadable` + `the original file was left untouched` (mutate), and the per-file
messages in each loader. Unknown `$kind` is not a zod message at all: `"${name}" is a ${kind},
which preman does not support yet` + `supported kinds: …` (`request-file.ts`).

zod 3's English messages (https://github.com/colinhacks/zod/blob/v3.25.76/packages/zod/src/v3/locales/en.ts)
that these schemas can produce:

| Issue | Message |
| --- | --- |
| `invalid_type`, received `undefined` | `Required` |
| `invalid_type` | `Expected ${expected}, received ${received}` |
| `invalid_literal` | `Invalid literal value, expected "grpc-request"` (JSON.stringify of the literal) |
| `invalid_union` | `Invalid input` |
| `invalid_enum_value` | `Invalid enum value. Expected 'text' \| 'file', received 'blob'` |

`received` is `getParsedType`: `undefined`, `string`, `number`, **`nan`** for NaN, `boolean`,
`array`, `null`, `object`, … (https://github.com/colinhacks/zod/blob/v3.25.76/packages/zod/src/v3/helpers/util.ts).

Observed **(probe)** against `packages/core/src/workspace/schemas.ts`:

```
grpc {}                       → $kind: Invalid literal value, expected "grpc-request"
                                name: Required
                                methodPath: Required
grpc name: 5                  → name: Expected string, received number
http headers: "bad"           → headers: Invalid input
http headers: [{key: 1}]      → headers: Invalid input          (not headers.0.key)
http body.content: 5          → body.content: Invalid input
http formdata[0].type: blob   → body.formdata.0.type: Invalid enum value. Expected 'text' | 'file', received 'blob'
http order: "1"               → order: Expected number, received string
http auth: {credentials: 3}   → auth.type: Required
                                auth.credentials: Invalid input
env values[0].value: {}       → values.0.value: Invalid input
definition scripts:[{}], order: .nan
                              → order: Expected number, received nan
                                scripts.0.type: Required
[] at root                    → <root>: Expected object, received array
order: .inf                   → accepted
```

Rules a port must keep:

- **all** issues, not the first: zod collects every failing key;
- **order = schema shape order**, not file order (`order` before `scripts` above);
- a union reports one `Invalid input` at the union's own path whenever every option fails with
  type errors: `ZodUnion` returns the first `valid` option, else the first `dirty` option's issues,
  else `invalid_union` (https://github.com/colinhacks/zod/blob/v3.25.76/packages/zod/src/v3/types.ts,
  `class ZodUnion._parse`). These schemas have no refinements, so "dirty" never happens and the
  rule reduces to "first match wins, else `Invalid input`";
- `.passthrough()` everywhere: unknown keys kept, never reported;
- defaults on success: `url: ""` (grpc), `method: "GET"` (http), formdata `type: "text"`,
  environment `values: []`;
- `z.record` rejects arrays (`getParsedType` says `array`), so a list where a map-or-list is allowed
  goes to the array option, and a map to the record option;
- `z.number()` accepts `±Infinity` and rejects NaN; YAML `.nan` reaches it as NaN;
- an empty file is validated as `{}` (`parse(…) ?? {}`), except `definitions.ts:72` which validates
  `raw` as is;
- what `toJS()` hands zod: `!!binary` becomes a `Uint8Array` (zod: `object`), `!!set` a `Set`
  (`set`), `!!timestamp` a `Date` (`date`), `!!omap` a `Map` (`map`). The existing composer's
  `V::Other` must carry which of these it was to print the same `received`.

### 3.2 Options

- **serde derive** (`#[serde(untagged)]` for the map-or-list unions) stops at the first error and
  its untagged-enum message is serde's own, not `Invalid input`; `serde_path_to_error` adds the path
  of that *one* error (https://docs.rs/serde_path_to_error/latest/serde_path_to_error/). It cannot
  produce zod's list.
- **garde** 0.23.0 (https://docs.rs/garde/latest/garde/) and **validator** 0.21.0
  (https://docs.rs/validator/latest/validator/) validate *already-typed* structs (length, range,
  email, custom fns). Type mismatches happen earlier, in serde, so they never see
  `Expected string, received number` — the bulk of preman's messages.
- **Hand-written checks over the composed value tree** (the `V`/`serde_json::Value` the reader
  already builds): a few combinators — `object(fields)`, `optional`, `string`, `number`, `boolean`,
  `literal`, `enum_of`, `array(of)`, `record(of)`, `union([..])`, `unknown`, with `default` — each
  pushing `{ path, message }` in zod's words and order, and returning the defaulted value. Then
  typed Rust structs are filled from a value already known to be valid (a plain
  `serde_json::from_value` is safe at that point).

---

## 4. Recommendation

1. **Readers first, through the existing composer.** Lift `Composer`/`resolve_core` out of
   `read-request-header-rs/src/port.rs` into a shared module, extend `V::Other` with its JS kind,
   and keep spans (move from yaml-rust2 to saphyr-parser, same authors and event model, to get end
   markers — needed by grep and by any splicer).
2. **Validation by hand** (3.2, last bullet), one function per schema in `schemas.ts`, with a table
   test that feeds the probe cases above through both zod and Rust and compares the joined strings.
3. **Port `stringify` as a small emitter** (2.3) for JSON-like input. This one can be byte-identical
   and gated by `rust-anything diff`, because the input has no comments and no source layout.
4. **Do not port `doc.toString()` faithfully.** Reproducing it means re-implementing eemeli's
   Document model: comment and blank-line attachment, per-node style memory, flow/block
   re-printing, the 80-column folding of *untouched* scalars — the part eemeli itself calls "not
   completely stable". Instead, decide with the owner (an ADR, and a line in `rust/RULES.md`) that the
   Rust writer **splices** (2.2): bytes outside the edited node stay as written; edited nodes are
   printed by the emitter from step 3. That keeps every `toContain` assertion in
   `test/mutate.test.ts`, and is a visible improvement (no re-indent, no CRLF loss, no folding of a
   long script line the user did not touch). Gate the write paths with a semantic check
   (`parse(rust_output)` deep-equals `parse(ts_output)`, comments listed by a line scan equal) rather
   than a byte diff.
5. Hold **yaml-edit** as the fallback if the splicer grows past estimate; it is the only lossless
   crate that covers all operations without tree-sitter and without dropping anchors.

## 5. Semantic traps

- **Offsets.** eemeli ranges and `LineCounter` columns are UTF-16 code units; saphyr-parser
  markers count characters, yaml-rust2 markers count bytes. Any grep position or folding width must
  be converted, and an emoji in a value is the test case.
- **Raw vs node set.** Environment saves, `setDefinitionVariable`, rename, duplicate and reorder
  keep the old quote style and the inline comment; `applyEdits` drops both. A splicer that keeps
  them everywhere changes visible output for the renderer's edits; decide which.
- **Re-print normalisation.** Today *any* edit re-indents the file to 2 spaces, converts CRLF to
  LF, collapses blank lines, rewrites `0x1F` to `0x1f` and folds long plain scalars. A splicer does
  none of that; a byte-diff gate against the TypeScript will flag every such file.
- **Folding at 80.** Edits print new nodes with `lineWidth: 80`, so long one-line values become
  multi-line plain/double-quoted scalars and multi-line code with a long line becomes `>-`.
  Import/convert use `lineWidth: 0` and never fold.
- **Quoting by resolution.** A string is quoted when the core schema would read it as something
  else (`"1"`, `"012"`, `"true"`, `"null"`, `".inf"`, `"0x1f"`, `"1e3"`), but **not** for YAML 1.1-only
  forms: `yes`, `on` and `2020-01-01` stay plain **(probe)**. Reuse `resolve_core` so reader and
  writer agree; an emitter built for YAML 1.1 (serde_yaml_ng says it "only support[s] the YAML
  Specification 1.1" — https://docs.rs/serde_yaml_ng/latest/serde_yaml_ng/) resolves by different
  rules and cannot be trusted to quote the same strings.
- **Holes.** `setIn` past the end of a sequence writes `null` items, which then fail
  `scriptSchema` with `scripts.0: Expected object, received null` **(probe)** and the edit is
  refused — the validation step is what makes this safe; keep it.
- **Duplicate keys.** eemeli rejects them (`uniqueKeys: true` by default —
  https://eemeli.org/yaml/#options); nondestructive and most serde paths accept them, so the reader
  must stay the gate.
- **Multiple documents and `---`.** eemeli keeps markers on re-print; a splicer keeps them for free;
  the reader must still fail on a second document with eemeli's message.
- **`(root)` vs `<root>`** in `definitions.ts:75`, and `?? {}` applied by some loaders and not others.
- **zod ordering and union collapse** (3.1): a Rust validator that reports `headers.0.key: Expected
  string, received number` is *more* helpful but differs from today's `headers: Invalid input`.
- **Error text of YAML syntax errors** (1.1) will not match eemeli's wording or its source excerpt;
  either port the few messages users meet (`Map keys must be unique`, indentation, unclosed flow
  collection, tab indentation) with `at line L, column C:` plus the excerpt, or record the
  divergence in `rust/RULES.md`.

## 6. Hand-written code estimate

| Piece | Lines of Rust (approx.) |
| --- | --- |
| Shared composer with spans (from `port.rs`, moved to saphyr-parser), JS-kind tagging | 350 |
| eemeli-style error messages with line/col and excerpt for the common cases | 150 |
| Validators for the 7 schemas + combinators + zod message table | 500 |
| `stringify` emitter (map/seq, numbers, plain/quoted/block decisions, `foldFlowLines`) | 600 |
| Splice editor (path walk, 7 operations, comment-line scanner, style-preserving re-quote, refusal messages) | 700 |
| grep positions (UTF-16 line/col, previews) | 120 |
| Tests (probe tables against the TypeScript, edit round-trips) | 600 |
| **Total** | **~3,000** |

A faithful port of eemeli's Document re-printer instead of the splice editor would add roughly
3,000–5,000 lines (composer with comment attachment, per-node style state, flow and block
re-stringify) for behaviour the tests do not require.
