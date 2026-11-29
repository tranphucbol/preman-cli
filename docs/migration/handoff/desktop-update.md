# Desktop updater (MAP Phase C wave 9, `main/update/`)

Branch `rust/desktop-update`. Electron's self-updater is Rust; ADR-048 records the choices.

## Results

| Check | Result |
| --- | --- |
| `cargo test --workspace` in `rust/desktop` | green (`preman-update` 22, `preman-protocol` 25, ui 294 incl. 3 update model tests) |
| `cargo clippy --workspace --all-targets`, `-p preman-desktop --features e2e`, ui on wasm32; `cargo fmt --check` | clean |
| wdio `wdio.conf.ts` + `wdio.live.conf.ts` (`build.sh e2e` first) | 10/10 and 5/5 spec files green, incl. new `specs/update.e2e.ts` (4 tests) |
| `actionlint release.yml`, `shellcheck update-payload.sh` | clean |

## What was built

- `rust/desktop/update` (`preman-update`): `manifest.rs` (`verify_manifest`, ring Ed25519 + SHA-256,
  same key and rejection texts as `manifest.ts`, optional `platform`), `eligibility.rs` (Electron's
  order plus `packageManaged`), `swap.rs` (macOS script as `swap.ts` but one comment, AppImage sh,
  Windows PowerShell; unit tests run the real sh scripts), `updater.rs` (`Updater<H: Host>`: check,
  download, install, skip, schedule 10 s then 2 h, stop).
- `protocol/src/update.rs`: `UpdateStatus` (Electron's phases + `released` for a .deb),
  `Ineligibility`, `UpdateView`.
- `app/src/updates.rs`: `AppHost` (ureq/rustls, install facts per OS, detached launch), commands
  `update_view`, `check_for_update`, `download_update`, `install_update`, `skip_update`,
  `set_auto_check`, `open_update_notes`; event `update-state`; scheduled on `page_ready`, stopped
  on window destroy and exit. Menu "Check for Updates…" enabled: checks and opens Settings.
  `autoCheckUpdates` (default true), `skippedUpdateVersion`, `lastUpdateCheckAt` in `state.json`.
- ui: `update.rs` (title bar chip `#update-chip` before the gear; `UpdatesSection` `#updates` at
  the end of Settings), `model/update.rs`, `icons::UPDATE` (Phosphor ArrowCircleUp).
- e2e-only env: `PREMAN_UPDATE_MANIFEST_URL`, `PREMAN_UPDATE_PUBLIC_KEY`,
  `PREMAN_UPDATE_INSTALL_PATH`; the e2e build schedules no check without the first.
- Release: `.github/sign-manifest.mjs` optional `PLATFORM`/`ARCH`; `release.yml` downloads
  `desktop-update-*` artifacts, signs `update-manifest-<platform>-<arch>.json` and uploads it with
  its payload. `rust/desktop/scripts/update-payload.sh <release-dir> <out-dir> <version>`.

## For the next rounds

- packaging: after `tauri build`, run `update-payload.sh target/<triple>/release desktop-update
  <version>` and upload `desktop-update/` as artifact `desktop-update-<platform>-<arch>`.
- cutover (ADR-007): drop Electron's `mac` steps; the loop then signs darwin-arm64 as
  `update-manifest.json` and uploads its zip, which is how Electron arm64 installs move to Tauri.
- desktop-finish: the Updates section sits at the end of the single Settings column; move it into
  the Diagnostics tab above the diagnostics section when that tab exists.
- Not verified on Windows or Linux hosts: the PowerShell swap is covered by text only, the
  AppImage swap by the sh unit tests on macOS.
