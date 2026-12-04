#!/usr/bin/env bash
# Runs a command inside the headless box (record 098): Linux node_modules into the container's own
# volumes, virtual displays each with a window manager, a session bus, then the command. The host
# checkout is mounted at /work; its macOS node_modules and build output are hidden behind volumes
# and never touched.
set -euo pipefail

bun install --frozen-lockfile >/tmp/bun-install.log 2>&1 || {
  cat /tmp/bun-install.log
  exit 1
}

# One virtual display per worker, `:1` to `:N`, each with its own window manager, so focus and
# keystrokes never cross between apps running at once. wdio.conf.ts gives each app its own.
DISPLAYS="${PREMAN_E2E_WORKERS:-1}"
DISPLAY_WAIT_TRIES=100
# Made up front: X servers starting together race to create it, and the loser exits.
mkdir -p -m 1777 /tmp/.X11-unix
for display in $(seq 1 "$DISPLAYS"); do
  Xvfb ":$display" -screen 0 "${PREMAN_E2E_SCREEN:-1920x1080x24}" -nolisten tcp >"/tmp/xvfb-$display.log" 2>&1 &
done
for display in $(seq 1 "$DISPLAYS"); do
  for _ in $(seq 1 "$DISPLAY_WAIT_TRIES"); do
    [ -S "/tmp/.X11-unix/X$display" ] && break
    sleep 0.1
  done
  [ -S "/tmp/.X11-unix/X$display" ] || {
    cat "/tmp/xvfb-$display.log"
    exit 1
  }
done
export DISPLAY=:1 DISPLAYS

# One session bus serves every display; it dies with the container.
read -r -d '' SESSION <<'INNER' || true
for display in $(seq 1 "$DISPLAYS"); do
  DISPLAY=":$display" openbox >"/tmp/openbox-$display.log" 2>&1 &
done
exec "$@"
INNER

exec dbus-run-session -- bash -c "$SESSION" headless "$@"
