# Install

preman comes in two forms that read and write the same files: the `preman` CLI, a native binary
published to npm and attached to every release, and the desktop app, published on the
[Releases](https://github.com/tranphucbol/preman-cli/releases) page for macOS, Windows and Linux.
What each release ships is [record 076](../decisions/076-what-ships-five-cli-targets-and-four-desktop-builds.md).

## The CLI

```sh
npm install -g preman
preman --help
```

The `preman` package is one package, as it was before the port: it holds the binaries for
`darwin-arm64`, `darwin-x64`, `linux-x64`, `linux-arm64` and `win32-x64` and a small launcher that
runs the one for your machine ([record 083](../decisions/083-npm-ships-one-unscoped-package.md)).
Node 18 or later runs the launcher; nothing else of preman runs on Node. The Linux binaries are
static, so they run on any glibc or musl distribution. On another platform the launcher says it has
no build, and `PREMAN_BINARY_PATH` points it at one you built yourself.

Without npm, each release attaches `preman-<version>-<target>.tar.gz` (`.zip` on Windows) for
`aarch64-apple-darwin`, `x86_64-apple-darwin`, `x86_64-unknown-linux-musl`,
`aarch64-unknown-linux-musl` and `x86_64-pc-windows-msvc`. It holds the binary, the README, the
license and `vendor/`, the Google protos (`google/api/annotations.proto` and the rest) that preman
looks for beside itself when a `.proto` imports them. Extract it, keep `vendor/` next to the binary,
and put the directory on your `PATH`.

`preman` searches upward from the current directory for `.postman/resources.yaml` or a
`postman/collections` directory. Use `-d <path>` to point it at another repository.

## The desktop app

| Platform              | Download from the [latest release](https://github.com/tranphucbol/preman-cli/releases/latest) |
| :-------------------- | :-------------------------------------------------------------------------------------------- |
| macOS (Apple silicon) | `preman-desktop-<version>-aarch64-apple-darwin.dmg`                                           |
| macOS (Intel)         | `preman-desktop-<version>-x86_64-apple-darwin.dmg`                                            |
| Windows (x64)         | `preman-desktop-<version>-x86_64-pc-windows-msvc-setup.exe`                                   |
| Linux (x64)           | `preman-desktop-<version>-x86_64-unknown-linux-gnu.AppImage` or `.deb`                        |

macOS needs 14.5 or later. Linux needs WebKitGTK 2.44 or later, which Ubuntu 24.04 has; the `.deb`
is built there and declares what it links. There is no Linux or Windows arm64 build yet.

`preman open` hands the workspace to the app from the terminal on macOS only.

### The CLI from the app

The app carries the `preman` CLI of its own version, so installing the app is enough to get the
command too ([record 101](../decisions/101-the-app-carries-the-cli-and-keeps-it-updated.md)).
Settings → Command line → **Install** copies it, with its protos, into the app's data folder and
makes it reachable:

- on macOS and Linux as the link `~/.local/bin/preman`, with no administrator prompt. If a new
  terminal does not look in `~/.local/bin`, Settings shows the line to add to your shell's profile,
  such as `export PATH="$HOME/.local/bin:$PATH"` in `~/.zshrc`;
- on Windows by putting that folder at the front of your user `Path`.

An npm install of `preman` keeps working; the one that comes first on the PATH runs, and Settings
names the other when it comes first. **Remove** takes the command away again.

### Running the unsigned macOS app

The app is ad-hoc signed rather than notarized, because a Developer ID belongs to whoever ships the
build and not to this repository ([ADR 018](../decisions/018-what-goes-in-the-packaged-bundle.md),
kept by [record 076](../decisions/076-what-ships-five-cli-targets-and-four-desktop-builds.md)).
macOS quarantines anything a browser downloaded, and Gatekeeper reports a quarantined
ad-hoc-signed app as `"preman" is damaged and can't be opened` rather than as merely unsigned — so
drag `preman.app` to `/Applications`, then clear the attribute the download added:

```sh
xattr -dr com.apple.quarantine /Applications/preman.app
```

Nothing inside the app changes; only that attribute is removed.

### Windows

The installer is not code-signed, so SmartScreen warns the first time you run it: **More info ▸ Run
anyway**. It installs for the current user and needs no administrator.

### Linux

Make the AppImage executable and run it, or install the `.deb`:

```sh
chmod +x preman-desktop-<version>-x86_64-unknown-linux-gnu.AppImage
sudo apt install ./preman-desktop-<version>-x86_64-unknown-linux-gnu.deb
```

## Updates

That is the first install only. From then on the app checks for new versions itself — the app
menu's **Check for Updates**, or Settings → Diagnostics → Updates, which also carries the switch
that turns the automatic check off. What it downloads is verified against an Ed25519 signature the
app ships the public half of, rather than by the platform's updater, which cannot update an
ad-hoc-signed or unsigned app ([ADR 054](../decisions/054-the-app-signs-its-own-updates.md),
[record 075](../decisions/075-the-updater-signs-one-manifest-per-target.md)). Nothing installs
itself: the check is automatic, the download and the restart are two separate presses.

- On macOS the update replaces `preman.app`. macOS may ask for Local Network access again after an
  update, because the new build is a different signature to it.
- On Windows it replaces `preman.exe`; **Apps & features** keeps showing the version the installer
  wrote until you next run an installer.
- The AppImage replaces itself.
- A `.deb` install is the package manager's, so the app only tells you a release exists and links
  to it; install the new `.deb` the way you installed the first.

The CLI installed from the app updates with it: the first time a newer app starts, it replaces the
copy on your PATH. Installed from npm, it updates the way any npm package does:
`npm install -g preman@latest`.

## Building from source

Requires a stable Rust toolchain with the `wasm32-unknown-unknown` target, dioxus-cli at the exact
version of the `dioxus` crate (0.7.10), Bun, and Node.js for the end-to-end suites. On Linux the
desktop app also needs WebKitGTK's development packages (`libwebkit2gtk-4.1-dev` and the others
`.github/workflows/release.yml` installs).

```sh
git clone https://github.com/tranphucbol/preman-cli.git
cd preman-cli
rustup target add wasm32-unknown-unknown
cargo install dioxus-cli --version 0.7.10 --locked
bun install
cargo install --path apps/cli   # the CLI, as ~/.cargo/bin/preman
```

`cargo run -p preman -- <args>` runs the CLI without installing it. A binary built from source finds
the Google protos in the checkout (`crates/preman-workspace/vendor`), so it needs nothing beside it.

To build and launch the desktop app instead:

```sh
cargo xtask desktop          # build the page and the shell, then launch the app
cargo xtask desktop package  # DMG on macOS, AppImage and .deb on Linux, NSIS on Windows
```

`cargo xtask help` lists every command; [AGENTS.md](../../AGENTS.md) says which checks a change
needs.
