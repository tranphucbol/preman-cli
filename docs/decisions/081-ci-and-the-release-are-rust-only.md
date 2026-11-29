# 081: CI and the release are Rust only, and the cutover was a merge

Status: Accepted; amends 030

Condenses ADR-007, ADR-008, ADR-043, ADR-044, ADR-047 and ADR-066 of the migration
([docs/migration/DECISIONS.md](../migration/DECISIONS.md)).

## Decision

The migration happened on the `rust-migration` branch, which deleted the TypeScript, Electron and
their tooling before it was merged. There was no side-by-side beta and no release switch: the
merge into `main` and the next `v*` tag replaced the TypeScript CLI and the Electron app at once.

The two workflows keep 030's shape, with Rust steps:

- `ci.yml` runs `cargo xtask check` (fmt, the page, clippy in three configurations, every test
  including the recorded goldens), the CLI's 741 recorded cases on macOS (`cargo xtask cases`; 066
  says why macOS), and the lint and format of the remaining JavaScript.
- `release.yml`, on a `v*` tag, builds the five CLI targets and four desktop builds (076), signs the
  update manifests (075), creates the GitHub release with the archives, DMGs, installer, AppImage and
  `.deb`, then publishes the platform packages and `preman` to npm.
- `cargo xtask verify` runs what a release depends on, locally, in one command.

The tag is still the version. Nothing commits a version between releases: the release sets
`PREMAN_VERSION` from the tag for the binaries (`apps/cli/build.rs`, `cargo xtask dist`) and writes
it into the bundle and npm manifests just before each is built.

## Rationale

A switch in the release that could pick the TypeScript or the Rust build was useful while both
existed. Once the Rust tree became the repository there was nothing left to switch to, and keeping
the paths would have kept two pipelines alive to protect a fallback nobody could run. The CLI has no
`rust-anything gate` stamp, because it was lifted by hand; its proof is the replay job, which is why
that job stays in CI and its cases change only by the rules in 066.

## Consequences

The replay and the desktop end-to-end suites were the only gate before users got the Rust build, so
both had to be complete. Clock budgets are still skipped in CI (`PREMAN_SKIP_PERF=1`, 079). Windows
and Linux desktop bundles, and the Windows CLI archive, are first built by the release workflow.
