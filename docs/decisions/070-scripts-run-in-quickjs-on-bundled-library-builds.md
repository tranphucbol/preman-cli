# 070: Scripts run in QuickJS, on bundled builds of the same libraries

Status: Accepted

Condenses ADR-009, ADR-010, ADR-032, ADR-033, ADR-035 and ADR-036 of the migration
([docs/migration/DECISIONS.md](../migration/DECISIONS.md)).

## Decision

Pre-request and test scripts run in QuickJS-ng through `rquickjs` (`crates/preman-scripts`).

- The `pm` and legacy `postman` objects are the TypeScript shim (`crates/preman-scripts/js/pm.ts`),
  bundled at build time; Rust supplies the host hooks: variables, cookies, console, tests, async
  `pm.sendRequest`, timers, the missing web globals, and an event loop with a deadline and a memory
  cap. Errors map to `PremanError`.
- The twelve libraries a script may `require` are their own browser builds, bundled. Chai with the
  gRPC assertions (`js/src/expect.ts`) and faker-js 9.9 (en) for `{{$random…}}` values and
  `PREMAN_FAKER_SEED` sequences (`js/src/dynamic/`) run inside the sandbox too, bundled from their
  TypeScript by `crates/preman-scripts/js/build.ts` into `src/js/`; `cargo xtask codegen --check`
  fails when a bundle is stale. One `FakerSource` per process keeps a seeded sequence going across
  requests.
- Each script runs against fresh built-ins, so a patched `Array.prototype` does not reach the next
  script; loaded libraries stay cached in one module realm per sandbox, and `instanceof` holds
  between the realms through a shared `Symbol.hasInstance` on the intrinsic constructors.
- QuickJS has no `Intl`, so the sandbox installs an en-US shim (`Intl.DateTimeFormat`,
  `NumberFormat`, `Collator`, `PluralRules`, `toLocaleString` and friends), with tables generated
  from Node's ICU; other locales format as en-US.
- `pm.request` is Rust state (`preman_scripts::live`) behind a thin JavaScript wrapper, because the
  HTTP and gRPC engines read it from Rust.
- The two `node:vm` defects are fixed rather than copied: `[] instanceof Array` is true, and the
  deadline stops a script that loops after an `await`.

## Rationale

The script sandbox is the product: Postman's scripts and the libraries they lean on have to behave
as they do in Postman. Rewriting the libraries in Rust, or shipping a Node sidecar, were both
refused when Electron was chosen (001) and are refused still. Embedding a JavaScript engine runs the
same library code without either. Hand-porting faker would mean thousands of lines kept
byte-identical; the `fake` crate gives different values. The full formatjs polyfill costs 1-2 MB and
a slow first use; no `Intl` at all breaks working scripts.

## Consequences

Engine error and stack text differ from V8's (065). Non-en-US formatting differs from Node, `-u-`
extension values the shim cannot honour are dropped, and named zones before 2010 use the 2010 rules.
A warm script costs about 0.95 ms instead of 0.05 ms for its fresh realm; building a sandbox costs
about 1.2 ms (`pm.js` loads from bytecode compiled once per process) and loading chai about 3 ms.
The bundled JavaScript is about 1 MB of faker plus 160 KB of `Intl` shim and tables. Every property
access on `pm.request` crosses into Rust, values are stored as strings, and extra fields on a list
entry are dropped. Bun is needed to regenerate the bundles.
