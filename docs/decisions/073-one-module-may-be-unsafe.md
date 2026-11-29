# 073: One module may be unsafe: the macOS traffic lights

Status: Accepted

Condenses ADR-029 of the migration ([docs/migration/DECISIONS.md](../migration/DECISIONS.md)).

## Decision

Every crate is `#![forbid(unsafe_code)]` or inherits `unsafe_code = "forbid"` from the workspace
lint table, with one exception: `apps/desktop/src/traffic_lights.rs`, a small module of `objc2`
calls that moves the macOS window buttons when the density changes. Each `unsafe` block there
carries a `// SAFETY:` comment. Because `forbid` cannot be lifted for one module, the desktop crate
copies the lint table with `unsafe_code = "deny"`, and `main.rs` lifts it for that module alone
with `#[expect]`.

## Rationale

Electron moved the buttons as soon as the density changed, so the title bar stays centred on them.
Tauri has no setter for their position, and tao re-applies its own position on every redraw, so the
window is built without it and the buttons are placed by hand, centred in the bar as Electron
placed them.

## Consequences

It is the one place in the app where a wrong Objective-C call can crash the process instead of
returning an error, and it must be re-checked on each Tauri and macOS upgrade. Any second `unsafe`
needs a record of its own.
