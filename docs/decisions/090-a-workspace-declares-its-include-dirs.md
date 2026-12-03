# 090: A workspace declares its include directories in preman.yaml

Status: Accepted; reverses 045's rejection of a user-set include dir, in part

## Decision

A workspace may list extra include directories in `.postman/preman.yaml`:

```yaml
protos:
  includeDirs:
    - ../third_party/proto
    - /Users/Shared/postman-protos/money-api/proto
```

- **Where.** `preman.yaml`, not `resources.yaml`. `resources.yaml` is Postman's file, which the
  Postman app rewrites; `preman.yaml` is preman's own and already holds per-workspace settings
  (`tls`, `safeEval`). A relative path resolves against `.postman/`, as every path in that file does;
  a path under the shared proto root is a declaration read through its link, as a declared spec is
  (038), so the same file works on every clone that has the link.
- **Order.** `--import-path` (089), then the spec's own derived climb, then the pooled derived dirs
  (038), then the declared dirs, then the bundled google protos (045). A declared dir only fills a
  gap: an import that already resolves never changes file because a directory was added, which keeps
  the bug 038's consequences describe, one repository's proto answering another's import, from coming
  back through configuration.
- **Who reads it.** Every consumer already goes through `Resources::include_dirs_for`, so Send,
  Generate, `preman run`, `protos --check`, `copy`'s `-import-path` flags, `lint`, `inspect`, the
  picker, the Protos pane's health and its plan preview all see the same list. The catalog reads
  `resources.yaml` alone, so a `preman.yaml` with the wrong shape fails a send, as a bad `tls` block
  already does, but never hides the requests.
- **A directory that is not on disk** stays in the list (the resolver skips it) and is reported:
  a failed import lists it with `(does not exist)`, `preman protos` and `protos --check` mark it and
  `--check` exits `1`, `lint` warns with `include-dir-absent` naming the link to repair or the file to
  correct, and the pane marks it _not on disk_ in its list and in a spec's import roots.
- **Writing it.** The Protos pane's **Add include dir…** picks a directory and writes it at once,
  without a staged plan, since adding a fallback root changes no declaration and no resolved import;
  each row has a remove button. A directory in the workspace's own checkout is written relative to
  `.postman/` (087); one under the shared root, or reached through a link, is written as its canonical
  shared path; anything else is written relative too. The edit changes that one key and keeps the
  rest of the file byte for byte (069). The CLI gets no write command: the file is a short hand edit,
  and 089 kept the CLI from duplicating the pane's writes.
- **The cache.** The pane's compile cache is keyed by include dirs as well as mtime, so adding or
  removing a directory recompiles what it affects.

## Rationale

The proto UX review's item 3 found no way to add an import root. The workaround was to declare a
file under the missing root, which pulls its methods into every picker to fix an import nobody
calls. 045 rejected a user-set include dir on 038's ground: every user of every workspace would
perform the same setup. That objection was to per-machine configuration. `preman.yaml` is committed
with the workspace, so the setup is done once, by one person, and every clone gets it; a path under
the shared root is resolved through the clone's own link, so no absolute path of one machine reaches
another. Derivation stays the default and covers the common case; this is the escape hatch for
imports from a tree no declared proto sits in, such as a vendored `third_party/` or another
repository's `proto/` root.

The alternatives were a CLI flag only (`--import-path` already exists for one run and is not kept),
a key in `resources.yaml` (Postman's file, which it may rewrite and whose schema is not preman's),
and placing declared dirs ahead of the derived ones (lets a broad directory shadow a spec's own
imports, 038's pooled-dir bug by another route).

## Consequences

**A second place says where imports come from.** A failed import is no longer explained by
`resources.yaml` alone; `include dirs tried:` lists the declared dirs, and `preman protos` prints
them under their own heading, so the list is visible where the failure is.

**A bad `preman.yaml` now stops a gRPC send that it did not before,** when `protos` has the wrong
shape. It is the same error a bad `tls` block gives, with the path of the key, and the catalog is
unaffected.

**Removing the last directory removes the key**, `protos:` with it when nothing else is under it,
and leaves an empty file when nothing else was in it: the YAML splice cannot take a map's last key
without reprinting the file, and reprinting would lose comments.

**`protos --check` can fail with every proto compiling**, when a declared directory is missing. A
script relying on its exit code sees `1` for a directory nobody imports from yet; the point of the
check is that the workspace is as declared.
