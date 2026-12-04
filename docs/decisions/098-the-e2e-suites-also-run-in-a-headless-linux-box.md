# 098: The e2e suites also run in a headless Linux box

Status: Accepted

Amends [078](078-webdriverio-drives-the-desktop-and-motion-is-held.md): the suites still run on the macOS desktop,
and now also in a Linux container that needs no screen.

## Decision

`cargo xtask e2e headless [build|sample|live] [wdio args]` runs the same `cargo xtask e2e` inside a
Docker container built from `tests/e2e/docker`: Ubuntu 24.04 with WebKitGTK 4.1, Rust, `dx`, Node
and Bun, under Xvfb.

- The app draws on a virtual X display, not in a headless browser mode. WebKitGTK has no headless
  mode of its own, and the suites assert real layout, focus and keyboard behaviour, which a real
  display server keeps.
- Each display runs openbox. Without a window manager nothing takes focus, and every spec that types
  into the page would type into nothing. `bringToFront` asks openbox through `xdotool` on Linux, as
  it asks System Events through `osascript` on macOS.
- The checkout is mounted at `/work`. The build output and every `node_modules` live in named
  volumes over their paths, so the box never reads the host's macOS binaries and the host never
  sees Linux ones. Volumes are named per checkout (the compose project is `preman-e2e-<dir>`), and
  the cargo registry, `dx`'s tools and the npm and Bun caches are shared between checkouts.
- Several spec files run at once, each app on its own display (`:1` to `:N`), so keys and focus never
  cross between them. N is `$PREMAN_E2E_WORKERS`, else one per 2 GiB of the Docker VM's memory, at
  most 4, divided among the boxes other checkouts already run. The host run stays at one app, because
  two apps on one screen take each other's focus.
- A worker's variables (its profile, workspace and app pid) reach the spec through a file the
  launcher writes per worker and the worker reads in `beforeSession`, because workers now start
  concurrently and would otherwise inherit whichever spec's variables were set last.
- Shortcuts in specs use `MOD` from `support.ts`: Command on macOS, Control elsewhere, as the native
  menus and the page read them.
- `dx` in the box is the version Cargo.lock holds for `dioxus`, and Bun the one `.bun-version`
  names, passed as build arguments so the image cannot drift from the checkout.

- The box sets `PREMAN_SKIP_PERF=1`, as CI does for the cargo perf tests (ADR-030): software
  rendering in a shared VM cannot hold a 16 ms frame. The specs that measure a clock skip it or keep
  only their structural asserts.
- The box runs as root, which writes through any file mode, so a spec that makes the file system
  refuse a write (`alerts`) skips there. So do the update offers on arm64 Linux, which the updater
  does not serve (ADR-023).

Perf (079) and the README media (080) stay on the macOS host: both measure or show what a user's
Mac draws.

## Rationale

On macOS each spec file opens a real window that takes focus, so a run of the suites is a run
nobody can use the machine during, and a covered or locked screen turns motion checks into warnings
(078). An agent that wants to prove a desktop change has to take over the user's screen for
minutes. The box runs the same suites without a screen, several at once, and is the WebKitGTK run
078 left for later.

`tauri-driver` with `WebKitWebDriver` was the other way to drive WebKitGTK; the embedded WebDriver
plugin the suites already use has a WebKitGTK backend, so the harness is the same on both platforms
and only the window around it changes.

## Consequences

A green headless run proves the flows on WebKitGTK, not on WKWebView: a change that only breaks on
macOS (traffic lights, the app menu, WKWebView quirks) still needs the host run, and the specs that
are macOS only skip in the box. Text renders with Linux fonts (`fonts.conf` maps the system stack to
Liberation Sans), so a measurement tuned to San Francisco can differ. On Linux the app menu is a
GTK bar inside the window, so the viewport is shorter than the pinned window.

The first runs found three Linux bugs the macOS runs could not: the Resources tab listed every
thread of a process as its own row, missed the window process because Linux cuts process names to
15 bytes, and the window grew by its decorations on every launch because the store kept the outer
size and the window is created with the inner one.

The first run builds the image (a few minutes) and then the page and the desktop for Linux from
nothing in the volumes, about ten minutes on an M-series Mac; later runs reuse both, and both suites
then take a few minutes with three workers. The
Docker VM needs about 8 GiB for more than one worker. On a Linux host, files the box writes into
the checkout are owned by root. Nothing in CI runs the box yet.
