#!/usr/bin/env bash
# Replays a build of the CLI against the recorded cases in this folder:
#
#   tests/cases/replay.sh "$PWD/target/release/preman"
#
# rust-anything 5 reads its cases from `<repo>/rust/app-cases/` and has no flag to say otherwise,
# while ADR-066 keeps them here. So this lends it that path for the length of one replay: a
# relative symlink, made only when nothing is there and removed on exit. The report it writes
# lands beside the cases, as tests/cases/replay-report.md.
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
ln -s ../tests/cases "$link"
trap 'rm -f "$link"' EXIT

cd "$root"
rust-anything app replay . --build "$build" "$@"
