# 076: What ships: five CLI targets on npm and in archives, four desktop builds

Status: Accepted; supersedes 018. Its npm layout, one scoped package per platform, is superseded
by 083

Condenses ADR-005, ADR-018, ADR-023, ADR-024, ADR-026, ADR-027 and ADR-044 of the migration
([docs/migration/DECISIONS.md](../migration/DECISIONS.md)).

## Decision

**The CLI** is one binary per target: macOS arm64 and x64, Linux x64 and arm64 (static musl), and
Windows x64. `npm i -g preman` installs `preman`, a small launcher (`npm/launcher.cjs`) with one
optional dependency per platform, `@preman/cli-<os>-<cpu>`, holding the binary (the esbuild layout;
`npm/pack.mjs` lays the packages out, `cargo xtask npm` runs it). Each binary is also attached to
the GitHub release as `preman-<version>-<triple>.tar.gz` (`.zip` on Windows), staged by
`cargo xtask dist` with the README, the licence and the bundled google protos (045).

**The desktop app** is four builds: macOS arm64 and x64 DMGs, a Windows x64 NSIS installer, and
Linux x64 as an AppImage and a `.deb`. macOS needs 14.5 or later and is signed ad hoc, as 018
signed the Electron DMG; the Windows build is unsigned; Linux needs WebKitGTK 2.44 or later
(Ubuntu 24.04 and later). Every bundle carries the google protos (`bundle.resources`), which the
binary finds beside itself, in `../Resources` on macOS, or in `../lib/preman` on Linux.
`cargo xtask desktop package` builds the bundle for the host.

## Rationale

The CLI no longer needs Node, so the npm package carries a native binary; one package per platform
keeps each install to one binary instead of five, and npm's `os`/`cpu` fields pick it. The archives
serve everyone who does not use npm. The desktop targets are the platforms Tauri's webviews cover
today; Windows and Linux arm64 can be added later without a new decision.

## Consequences

The release publishes the five platform packages before `preman`, or a fresh install would resolve
a launcher with no binary. There is no Windows code-signing certificate, so SmartScreen warns on
first install (075). The macOS build needs 14.5 where Electron ran on older releases. Windows and
Linux bundles are first built by the release workflow, not on a developer's machine.
