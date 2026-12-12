# 072: The window is a Dioxus page in Tauri, with CodeMirror as its one island

Status: Accepted; supersedes 008 and 009; amends 014, 020, 021, 022 and 026; amended by 121

Condenses ADR-001, ADR-002, ADR-014, ADR-015, ADR-042, ADR-053, ADR-060 and ADR-061 of the
migration ([docs/migration/DECISIONS.md](../migration/DECISIONS.md)).

## Decision

The desktop app is a Tauri 2 shell (`apps/desktop`) showing a page written in Dioxus 0.7 and
compiled to wasm (`apps/web`), in the system webview: WKWebView on macOS, WebView2 on Windows,
WebKitGTK on Linux. The page talks to the engine only through the shell's commands (067).

- **The editor stays CodeMirror 6**, as 014 chose, as one JavaScript island: `apps/web/island`
  (`@preman/island`) is built by Vite into a global script exposing `create(parent, init, emit)`,
  which returns `post` and `destroy`. Commands set the document, variant, read-only state,
  unresolved names and focus; events are ready, commit and token click. The island keeps the
  editor theme, highlighting, keymap and `{{token}}` language, and the find bar and token overlay.
- **The tokens stay CSS custom properties** declared in `apps/web/island/app.css` (Tailwind v4);
  what they resolve to is Rust: `crates/preman-appearance` holds the 43 themes (generated from the
  vendored palettes in `crates/preman-appearance/palettes/` by its `generate-themes` binary, run by
  `cargo xtask codegen`), the three density presets, fonts and the audit, and `apps/web/src/style.rs`
  writes them onto the document. Rust owns the token where 021 had TypeScript own it.
- **Preferences are applied before first paint**, as 022 requires: the shell injects them as an
  initialization script (`apps/desktop/src/window.rs` `boot_script`) that runs before any of the
  page's own.
- **Components are the page's own.** There is no Radix: `Select` draws its own list
  (`apps/web/src/select.rs`) and one popover module (`apps/web/src/popover.rs`) places every menu,
  select list and token popup, both restating Radix's placement, keyboard and dismissal rules.
- **Motion runs on the Web Animations API** (`apps/web/src/motion.rs`), with the reduced-motion rule
  restated there (height dropped, opacity kept), because `app.css`'s reduced-motion block reaches
  only CSS. 026's argument stands; framer-motion is gone.
- **Native dialogs** go through one `dialog` command; only Rust calls `tauri-plugin-dialog`.
- The `dx` CLI must be exactly the `dioxus` crate's version (0.7.10); they are bumped together.

## Rationale

The Electron renderer was about thirteen thousand lines of React that `rust-anything` would have
left in TypeScript. Porting it too is what makes the app one language and one toolchain; Dioxus is
the Rust UI framework that renders to a webview's DOM, so `app.css`, the themes and the density
tokens carry over unchanged. CodeMirror is the one exception because no Rust editor comes close, and
1.6k lines behind a small interface is a cheap island to keep.

## Consequences

CSS and behaviour are checked on three webviews, and WebKit differs from Chromium in places (a
`color-mix()` token paints RGB 27,39,65 where Chromium paints 30,39,63; `document.fonts.check`
answers true for undeclared families, so the missing-font hint measures a probe instead). Dioxus
has no portal and no exit phase, so popovers and leaving banners are the page's own code to keep in
step with Radix and framer-motion's behaviour (~470 lines for `Select` alone). In Dioxus a key only
remounts inside a list: to remount one element, wrap it in a one-item `for`. A wait on
`requestAnimationFrame` needs a timeout, because a hidden page never runs one. Native dialogs cannot
relabel their buttons ("Search here" and "Link to this" read "Open"). Building the page needs bun
and Vite for the island and `dx` for the wasm.
