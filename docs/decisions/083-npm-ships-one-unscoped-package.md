# 083: npm ships one unscoped package with every binary

Status: Accepted; supersedes the npm layout of 076

## Decision

`npm i -g preman` installs one package, `preman`, as every release up to 0.9.0 did. It holds the
five CLI binaries under `bin/<platform>-<arch>/`, each with the Google protos in `vendor/` beside
it, and `bin/preman.js`, a launcher that runs the binary for `process.platform`-`process.arch` and
hands it the terminal. `PREMAN_BINARY_PATH` points the launcher at a binary of your own.
`npm/pack.mjs` lays the package out and `cargo xtask npm` runs it; the release publishes it last.

## Rationale

076 chose the esbuild layout: a launcher plus one `@preman/cli-<os>-<cpu>` optional dependency per
platform, so each install downloads one binary. The first Rust release, 0.10.0, could not publish
it: npm answered `404 Not Found` to the first scoped package because the account that publishes
`preman` does not own the `@preman` scope. Up to 0.9.0 the CLI was a JavaScript bundle in one
unscoped package and needed no scope. Publishing the same way keeps the one name the account
already owns, and no install depends on a package manager honouring optional dependencies.

## Consequences

Every install downloads all five binaries: about 30 MB packed and 68 MB unpacked, where one
platform package would be about 6 MB packed. A platform outside the five installs and then fails
with the launcher's "no build for" message instead of being refused by npm. 0.10.0 never reached
npm; 0.10.1 is the first Rust `preman` there. Going back to per-platform packages only needs a
scope the publishing account owns and a revert of `npm/pack.mjs` and `npm/launcher.cjs`.
