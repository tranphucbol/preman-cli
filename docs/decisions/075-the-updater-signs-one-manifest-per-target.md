# 075: The updater is ours, with one signed manifest per target

Status: Accepted; amends 054

Condenses ADR-017, ADR-025, ADR-026 and ADR-048 of the migration
([docs/migration/DECISIONS.md](../migration/DECISIONS.md)).

## Decision

The app replaces itself under 054's rules, in Rust (`apps/desktop/src/update/`: manifest,
eligibility, swap, updater; `apps/desktop/src/updates.rs` for the commands and the title-bar state):
the same Ed25519 key, manifest schema 1, the same four eligibility guards in the same order, staging
beside the install, and a detached swap script that outlives the app. HTTP is `ureq` on the rustls
and webpki roots the engine already links.

darwin-arm64 reads `update-manifest.json`, the name the Electron app reads, so an Electron install
upgrades to the Rust app. Every other target reads `update-manifest-<platform>-<arch>.json`, the
same document plus a `platform` field the app checks against its own. Payloads are what each
installer put down: the `.app` zipped with `ditto --keepParent`, the AppImage file, the
NSIS-installed `preman.exe` (`apps/desktop/scripts/update-payload.sh`). macOS and AppImage swap with
`/bin/sh`, Windows with PowerShell. A `.deb` install never swaps: it shows that a release exists and
links to it.

## Rationale

Tauri's updater plugin has its own key format and manifest and no path from the Electron app's,
and 054's reason for owning the signature (an ad-hoc-signed app cannot use the platform updater)
still holds on macOS and now on Windows, whose build is unsigned. A Windows installer as payload
would mean a UAC prompt and a second install location. A `.deb` lives under `/usr/`, owned by the
package manager.

## Consequences

On Windows the swap replaces only `preman.exe`, so Apps & features shows the version the installer
wrote until the next installer run. SmartScreen warns on first install of the unsigned Windows
build; updates stay protected by the manifest signature. The PowerShell and AppImage swaps were
tested as scripts, not yet on real machines, before the first release that uses them. The e2e build
reads a manifest URL, a public key and a fake install path from its environment, and
`tests/e2e/specs/update.e2e.ts` watches a published release start the new copy.
