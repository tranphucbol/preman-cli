#!/usr/bin/env bash
# Lays out what the app's own updater downloads for one built target (ADR-048), for release.yml's
# `release` job to sign and publish:
#
#   update-payload.sh <release-dir> <out-dir> <version>
#
#   <release-dir>  cargo's profile directory the bundle was built in: `target/release` or
#                  `target/<triple>/release`, with Tauri's `bundle/` inside it
#   <out-dir>      gets `<platform>-<arch>/preman-<version>-<platform>-<arch>.<ext>`, one file, the
#                  directory named as Node names the machine because that is what the manifest says
#
# What each platform swaps in is what its installer put down, so that is what is published:
#   macOS    the .app, zipped with `ditto --keepParent` as electron-builder zipped Electron's
#   Linux    the AppImage itself; a .deb install is told about a release and never swaps
#   Windows  preman.exe, the one file the NSIS installer installs
set -euo pipefail

if [ "$#" -ne 3 ]; then
  echo "usage: update-payload.sh <release-dir> <out-dir> <version>" >&2
  exit 1
fi
release_dir="$1"
out_dir="$2"
version="$3"
bundle_dir="$release_dir/bundle"

case "$(uname -m)" in
  arm64 | aarch64) arch=arm64 ;;
  x86_64 | amd64) arch=x64 ;;
  *)
    echo "update-payload.sh: no updater for $(uname -m)" >&2
    exit 1
    ;;
esac
# A cross build names its triple; the machine running this script is then not the payload's.
case "$release_dir" in
  *aarch64-*) arch=arm64 ;;
  *x86_64-*) arch=x64 ;;
esac

case "$(uname -s)" in
  Darwin) platform=darwin ;;
  Linux) platform=linux ;;
  MINGW* | MSYS* | CYGWIN*) platform=win32 ;;
  *)
    echo "update-payload.sh: no updater for $(uname -s)" >&2
    exit 1
    ;;
esac

target_dir="$out_dir/$platform-$arch"
name="preman-$version-$platform-$arch"
rm -rf "$target_dir"
mkdir -p "$target_dir"

one() {
  # Exactly one match, or the payload would be whichever the shell listed first.
  local matches=()
  local candidate
  for candidate in "$@"; do
    [ -e "$candidate" ] && matches+=("$candidate")
  done
  if [ "${#matches[@]}" -ne 1 ]; then
    echo "update-payload.sh: expected one $*, found ${#matches[@]}" >&2
    exit 1
  fi
  printf '%s\n' "${matches[0]}"
}

case "$platform" in
  darwin)
    app="$(one "$bundle_dir"/macos/*.app)"
    ditto -c -k --keepParent "$app" "$target_dir/$name.app.zip"
    ;;
  linux)
    cp "$(one "$bundle_dir"/appimage/*.AppImage)" "$target_dir/$name.AppImage"
    ;;
  win32)
    cp "$(one "$release_dir"/preman.exe)" "$target_dir/$name.exe"
    ;;
esac

ls -l "$target_dir"
