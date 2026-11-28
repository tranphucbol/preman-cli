#!/usr/bin/env bash
# Builds the Tauri shell in the order its pieces depend on each other:
#   web     vite (CodeMirror island + Tailwind) -> ui/public, then dx (Dioxus page) -> target/dx
#   app     web, then the shell binary; extra arguments go to cargo (e.g. --release --features e2e)
#   bundle  web, then `tauri build` -> target/release/bundle (.app and .dmg)
#   e2e     web, the suite's own packages, the WebDriver plugin's page half, then a debug binary
#           with `--features e2e` for `e2e/` to drive (ADR-019)
#   test    e2e, then the WebdriverIO suite against it: the sample catalog, then a real workspace
# The island must exist before dx runs: the page binds it by global name and dx copies ui/public.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
root="$(cd "$here/../.." && pwd)"
tauri_cli="@tauri-apps/cli@2.12.6"
export PATH="$HOME/.cargo/bin:$PATH"

web() {
  (cd "$root" && node_modules/.bin/vite build -c rust/desktop/web/vite.config.ts)
  # dx keeps every hashed asset it ever wrote, and Tauri embeds the whole directory.
  rm -rf "$here/target/dx/preman-ui/release/web"
  (cd "$here" && dx build --release --platform web -p preman-ui)
}

e2e() {
  web
  # The suite keeps its own lockfile so the root workspace never resolves WebdriverIO.
  [ -d "$here/e2e/node_modules" ] || (cd "$here/e2e" && npm ci --no-audit --no-fund)
  (cd "$root" && node_modules/.bin/vite build -c rust/desktop/e2e/vite.plugin.config.ts)
  (cd "$here" && cargo build -p preman-desktop --features e2e)
}

command="${1:-app}"
shift || true
case "$command" in
  web) web ;;
  app) web && (cd "$here" && cargo build -p preman-desktop "$@") ;;
  bundle) web && (cd "$here/app" && npx -y "$tauri_cli" build --bundles app,dmg "$@") ;;
  e2e) e2e ;;
  test)
    e2e
    (cd "$here/e2e" && PREMAN_TAURI_APP=1 npx wdio run wdio.conf.ts "$@")
    (cd "$here/e2e" && PREMAN_TAURI_APP=1 npx wdio run wdio.live.conf.ts "$@")
    ;;
  *)
    echo "usage: build.sh [web|app|bundle|e2e|test] [cargo, tauri or wdio arguments]" >&2
    exit 1
    ;;
esac
