#!/usr/bin/env bash
# Replays a build of the CLI against the recorded cases in this folder:
#
#   tests/cases/replay.sh "$PWD/target/release/preman"
#
# rust-anything 5 reads its cases from `<repo>/rust/app-cases/` and has no flag to say otherwise,
# while ADR-066 keeps them here. So this lends it that path for the length of one replay: a
# relative symlink, made only when nothing is there and removed on exit. The report it writes
# lands beside the cases, as tests/cases/replay-report.md. With known-diffs/ the path points at
# an overlaid copy under target/ instead (below).
set -euo pipefail

if [ $# -lt 1 ]; then
  echo "usage: $0 <build command> [rust-anything app replay flags...]" >&2
  exit 1
fi

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
link="$root/rust/app-cases"
build="$1"
shift

if [ -e "$link" ] || [ -L "$link" ]; then
  echo "$link already exists; refusing to replace it" >&2
  exit 1
fi

mkdir -p "$root/rust"
cases="$root/tests/cases"
known="$cases/known-diffs"

# A case preman now answers differently on purpose keeps its recording; known-diffs/ holds the
# output that replaces it (record 085). The replay then reads a copy of the cases with those laid
# over it, so each passes only with its known output, and the report is copied back.
if [ -d "$known" ] && [ -n "$(ls -A "$known")" ]; then
  overlay="$root/target/app-cases-overlay"
  rm -rf "$overlay"
  mkdir -p "$overlay"
  trap 'rm -f "$link"; rm -rf "$overlay"' EXIT
  for diff in "$known"/*; do
    recorded="$cases/$(basename "$diff")"
    if [ ! -e "$recorded" ]; then
      echo "known-diffs/$(basename "$diff") replaces no recorded file" >&2
      exit 1
    fi
    if cmp -s "$diff" "$recorded"; then
      echo "known-diffs/$(basename "$diff") no longer differs from the recording" >&2
      exit 1
    fi
  done
  # cp, not tar: macOS tar decomposes non-ASCII names (trap-111-import writes `héllo wörld`).
  cp -R "$cases"/. "$overlay"/
  rm -rf "$overlay/known-diffs"
  cp "$known"/* "$overlay"/
  ln -s "$overlay" "$link"
  status=0
  (cd "$root" && rust-anything app replay . --build "$build" "$@") || status=$?
  if [ -f "$overlay/replay-report.md" ]; then
    cp "$overlay/replay-report.md" "$cases/replay-report.md"
  fi
  exit "$status"
fi

ln -s ../tests/cases "$link"
trap 'rm -f "$link"' EXIT

cd "$root"
rust-anything app replay . --build "$build" "$@"
