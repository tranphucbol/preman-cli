#!/usr/bin/env bash
# Builds the Tauri shell in the order its pieces depend on each other:
#   web     vite (CodeMirror island + Tailwind) -> apps/web/public, then dx (Dioxus page) -> target/dx
#   app     web, then the shell binary; extra arguments go to cargo (e.g. --release --features e2e)
#   bundle  web, then `tauri build` -> target/release/bundle: .app and .dmg on macOS, .deb and
#           AppImage on Linux (ADR-024), the NSIS installer on Windows (ADR-023)
#   e2e     web, the suite's own packages, the WebDriver plugin's page half, then a debug binary
#           with `--features e2e` for `tests/e2e/` to drive (ADR-019)
#   test    e2e, then the WebdriverIO suite against it: the sample catalog, then a real workspace
#   perf    e2e as a release build, then the performance gate (`tests/e2e/wdio.perf.conf.ts`) against it
#   media   e2e, then the README scenes (`tests/e2e/wdio.media.conf.ts`) -> apps/desktop/media/*.gif; needs ffmpeg, and
#           the window on screen: a hidden page paints nothing
# The island must exist before dx runs: the page binds it by global name and dx copies apps/web/public.
# Every cargo and dx command runs from the repository root, the one workspace (ADR-066).
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
root="$(cd "$here/../.." && pwd)"
suite="$root/tests/e2e"
tauri_cli="@tauri-apps/cli@2.12.6"
export PATH="$HOME/.cargo/bin:$PATH"

web() {
  (cd "$root" && node_modules/.bin/vite build -c apps/web/island/vite.config.ts)
  # dx keeps every hashed asset it ever wrote, and Tauri embeds the whole directory.
  rm -rf "$root/target/dx/preman-web/release/web"
  (cd "$root" && dx build --release --platform web -p preman-web)
}

# What `bundle` asks Tauri for on the machine it runs on; a bundle format only builds on its own OS.
bundles() {
  case "$(uname -s)" in
    Darwin) echo app,dmg ;;
    Linux) echo deb,appimage ;;
    MINGW* | MSYS* | CYGWIN*) echo nsis ;;
    *) echo "build.sh: no Tauri bundle for $(uname -s)" >&2; return 1 ;;
  esac
}

# Extra arguments go to cargo: `perf` builds the same binary with --release.
e2e() {
  web
  # The suite keeps its own lockfile so the root workspace never resolves WebdriverIO.
  [ -d "$suite/node_modules" ] || (cd "$suite" && npm ci --no-audit --no-fund)
  (cd "$root" && node_modules/.bin/vite build -c tests/e2e/vite.plugin.config.ts)
  (cd "$root" && cargo build -p preman-desktop --features e2e "$@")
}

command="${1:-app}"
shift || true
case "$command" in
  web) web ;;
  app) web && (cd "$root" && cargo build -p preman-desktop "$@") ;;
  bundle)
    formats="$(bundles)"
    web && (cd "$here" && npx -y "$tauri_cli" build --bundles "$formats" "$@")
    ;;
  e2e) e2e ;;
  test)
    e2e
    (cd "$suite" && PREMAN_TAURI_APP=1 npx wdio run wdio.conf.ts "$@")
    (cd "$suite" && PREMAN_TAURI_APP=1 npx wdio run wdio.live.conf.ts "$@")
    ;;
  perf)
    e2e --release
    (cd "$suite" && PREMAN_TAURI_APP=1 PREMAN_PERF=1 \
      PREMAN_TAURI_BINARY="${PREMAN_TAURI_BINARY:-$root/target/release/preman-desktop}" \
      npx wdio run wdio.perf.conf.ts "$@")
    ;;
  media)
    e2e
    (cd "$suite" && PREMAN_TAURI_APP=1 PREMAN_README_MEDIA=1 npx wdio run wdio.media.conf.ts "$@")
    ;;
  *)
    echo "usage: build.sh [web|app|bundle|e2e|test|perf|media] [cargo, tauri or wdio arguments]" >&2
    exit 1
    ;;
esac
