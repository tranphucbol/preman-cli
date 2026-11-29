#!/usr/bin/env bash
# The steps of the migration only a person may take (rust/MAP.md Phase D, repo ADR 063): proving
# the branch once more, switching the release to the Rust CLI and the Tauri desktop, and publishing.
#
#   rust/cutover.sh verify            replay the CLI cases, test the crates and the desktop; no edits
#   rust/cutover.sh switch            verify, then set PREMAN_CLI=rust and PREMAN_DESKTOP=tauri in
#                                     release.yml, put the Tauri GIFs in docs/media, and commit that
#                                     on rust-migration
#   rust/cutover.sh publish <vX.Y.Z>  merge rust-migration into main, push main, tag and push the tag
#                                     (the tag runs release.yml: npm packages, binaries, bundles)
#
# Each command stops at the first failure and changes nothing it has not printed first. `publish`
# is the only one that leaves this machine, and it asks before pushing.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
branch="rust-migration"
release="$root/.github/workflows/release.yml"
export PATH="$HOME/.cargo/bin:$PATH"

step() { printf '\n==> %s\n' "$*"; }
fail() { printf 'cutover: %s\n' "$*" >&2; exit 1; }

need_clean_branch() {
  cd "$root"
  [ "$(git rev-parse --abbrev-ref HEAD)" = "$branch" ] || fail "check out $branch first"
  [ -z "$(git status --porcelain)" ] || fail "the working tree has uncommitted changes"
  for tool in cargo bun node rust-anything dx; do
    command -v "$tool" >/dev/null || fail "$tool is not on PATH"
  done
}

verify() {
  need_clean_branch
  step "Repo checks"
  bun install --frozen-lockfile
  bun run typecheck
  bun run lint
  bun run format:check

  step "The Rust CLI against the 741 recorded cases (ADR-043, ADR-047)"
  cargo build --release --locked -p preman
  env -u CI -u FORCE_COLOR -u NO_COLOR cargo test --release --locked -p preman
  env -u CI -u FORCE_COLOR -u NO_COLOR tests/cases/replay.sh "$root/target/release/preman"

  step "The Tauri desktop: crates, then the WebdriverIO suites"
  cargo test --locked -p preman-protocol -p preman-appearance -p preman-update -p preman-web \
    -p preman-desktop
  bun run tauri:test
  git checkout -- tests/cases/replay-report.md 2>/dev/null || true
}

switch() {
  verify
  grep -q '^  PREMAN_CLI: typescript$' "$release" || fail "release.yml does not set PREMAN_CLI: typescript"
  grep -q '^  PREMAN_DESKTOP: electron$' "$release" || fail "release.yml does not set PREMAN_DESKTOP: electron"
  step "Switch release.yml to the Rust CLI and the Tauri desktop"
  sed -i.bak -e 's/^  PREMAN_CLI: typescript$/  PREMAN_CLI: rust/' \
    -e 's/^  PREMAN_DESKTOP: electron$/  PREMAN_DESKTOP: tauri/' "$release"
  rm -f "$release.bak"
  step "Show the Tauri app in the README (ADR-055)"
  cp "$root"/apps/desktop/media/{send,palette,import}.gif "$root/docs/media/"
  git -C "$root" diff --stat
  git -C "$root" commit -am "chore(release): ship the Rust CLI and the Tauri desktop (ADR 063)"
}

publish() {
  local tag="${1:-}"
  [[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]] || fail "publish takes a tag like v0.9.0"
  need_clean_branch
  grep -q '^  PREMAN_CLI: rust$' "$release" || fail "run 'rust/cutover.sh switch' first"
  git -C "$root" rev-parse -q --verify "refs/tags/$tag" >/dev/null && fail "$tag already exists"
  step "Will merge $branch into main, push main, then tag $tag and push it"
  read -r -p "Type the tag again to go on: " answer
  [ "$answer" = "$tag" ] || fail "stopped; nothing was pushed"
  cd "$root"
  git switch main
  git pull --ff-only
  git merge --no-ff "$branch" -m "Merge $branch: Rust CLI and Tauri desktop (ADR 063)"
  git push origin main
  git tag -a "$tag" -m "$tag"
  git push origin "$tag"
  step "Pushed. Follow the release run: gh run watch \$(gh run list -w release -L 1 --json databaseId -q '.[0].databaseId')"
}

case "${1:-}" in
  verify) verify ;;
  switch) switch ;;
  publish) shift; publish "$@" ;;
  *) sed -n '2,12p' "$0" | sed 's/^# \{0,1\}//'; exit 1 ;;
esac
