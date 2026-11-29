# 074: The app keeps Electron's `state.json`, and runs once per profile

Status: Accepted; amends 060

Condenses ADR-004, ADR-046 and ADR-051 of the migration
([docs/migration/DECISIONS.md](../migration/DECISIONS.md)).

## Decision

The desktop app reads and writes `state.json` where the Electron app kept it, in the Electron app's
format, with no migration step (`apps/desktop/src/store.rs`; `PREMAN_PROFILE_DIR` overrides the
directory). Workspaces, tabs, drafts, window bounds and preferences are where an Electron install
left them. Top-level keys the app does not know are kept rather than dropped, so a newer field
survives an older build.

The pane layout (sidebar, console and exchange split) is a `layout` key in the same file, written by
the `save_layout` command, rather than in the webview's storage.

The app is single-instance per profile on every operating system (`<profile>/instance`): a second
launch hands its arguments, such as a folder from `preman open`, to the first and exits.

## Rationale

Users upgrading from the Electron app keep their open tabs and unsaved drafts, and either app can
open the same profile. A webview's storage is per bundle identifier and lost with a reinstall, so the
layout belongs with everything else. One writer per `state.json` is the reason for the
single-instance lock everywhere; 060 had refused it on macOS because LaunchServices already gave
one instance there, and that argument does not reach Windows or Linux.

## Consequences

On Windows and Linux a second window of the same profile is no longer possible; two profiles still
run side by side. A layout set in the Electron app was not carried over, so the first launch of the
Rust app started at the default split.
