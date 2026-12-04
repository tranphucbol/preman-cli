# 102: The desktop app carries the CLI and keeps it up to date

Status: Accepted

## Decision

Installing the desktop app is enough to get the `preman` command too. The app carries the release
CLI built for its own target, puts it on the user's PATH when asked, and brings that copy up to date
every time a newer app starts.

- **Inside the app's binary.** `cargo xtask desktop package` builds the release CLI for the same
  target first and passes it to the desktop build in `PREMAN_BUNDLED_CLI`; `apps/desktop/build.rs`
  turns that into `cfg(bundled_cli)` and `include_bytes!` holds the bytes
  (`apps/desktop/src/cli.rs`). A build without the variable (`cargo build`, the e2e build) carries
  none, and Settings says so. The release workflow sets `PREMAN_VERSION` on the desktop job too, so
  the embedded CLI reports the tag, and checks that it does.
- **Where the copy lives.** The app writes the CLI to its local data folder, `preman/cli/` (macOS
  `~/Library/Application Support`, Linux `~/.local/share`, Windows `%LOCALAPPDATA%`), with the
  bundled google protos beside it in `vendor/google-protos/`, the layout `cargo xtask dist` gives an
  archive. Every write is staged in the same folder and renamed into place; on Windows a running
  `preman.exe` is renamed aside first.
- **How a terminal reaches it.** On macOS and Linux a symlink, `~/.local/bin/preman`, which needs no
  administrator. Whatever was at that name before (an npm launcher's link, say) is replaced. On
  Windows the folder itself goes at the front of the user's `Path`, through the registry, so it wins
  over an npm copy the same way.
- **Asked for, not assumed.** Settings → Command line shows whether the command is installed and
  has **Install** and **Remove**. It also says whether a new terminal will find it: the app asks the
  user's login shell for its PATH (an app opened from the Finder inherits none of the profile),
  names another `preman` that comes first, and when `~/.local/bin` is not on the PATH gives the line
  to add to the file that shell reads (`~/.zshrc`, `~/.bash_profile` or `~/.bashrc`,
  `config.fish`, else `~/.profile`). Remove takes away the link, only if it is still ours, the
  folder, and on Windows the `Path` entry.
- **Updated with the app.** On every start, off the main thread, the app compares the bytes it
  carries with the installed copy and rewrites the copy and its protos when they differ. Installed
  means our copy exists in the data folder; the app keeps no flag of its own.
- **Protos through a link.** `bundled_proto_root` looks beside the canonical path of the running
  executable before the path it was started by, so a CLI started through `~/.local/bin/preman`
  finds the protos beside the real file.

## Rationale

The CLI shipped only as an npm package and release archives, so a desktop user who wanted the
command had a second install and a second update to remember, and the two drifted apart. The
updater (record 075) already moves the app on every platform, so the CLI rides on it.

Embedding the bytes is what makes it ride for free. The update payload is the whole `.app` on
macOS and the AppImage on Linux, but only `preman.exe` on Windows; a CLI shipped as a separate file
in the bundle would need a new Windows payload, and every Windows install from 0.12 on would swap
in an app without the file beside it. Inside the binary it arrives with every update, on every
platform, in every format, including a `.deb` installed by hand.

The alternatives:

- **The app binary as the CLI** (one binary that acts as either, by name or argument). The Windows
  GUI binary is a `windows` subsystem executable and has no console to write to, and the desktop
  binary would pull in all of the CLI's crates and its terminal rendering.
- **A symlink into the bundle.** The `.app` moves, the AppImage is any file the user put anywhere,
  and the updater renames them during a swap; a link into either breaks without saying so. A copy in
  the data folder does not.
- **`/usr/local/bin`, as VS Code does.** Needs an administrator prompt on macOS and does not exist
  for the user on Linux. `~/.local/bin` needs none and is on the default PATH of most Linux
  distributions; on macOS the app gives the line to add.
- **Install on first launch, unasked.** Writing to the user's PATH or shell profile without asking
  is the kind of surprise an app should not make, and it would replace an npm install the user
  chose.

## Consequences

- The packaged app grows by the CLI's size (about 12 MB on macOS), and so does every update
  download.
- The CLI on the PATH is the app's version. A user who also installs `preman` from npm gets
  whichever comes first on the PATH; Settings names the other one when it is first, and Install
  takes over `~/.local/bin/preman` (or the front of `Path`).
- A newer CLI arrives when the newer app first starts, not when the update downloads.
- The Linux `.deb` installs the app as `/usr/bin/preman`. `~/.local/bin` comes before `/usr/bin`
  on Ubuntu's default PATH, so the CLI wins in a terminal; where it does not, Settings says the
  `.deb`'s binary runs first.
- The e2e build reads stand-ins for the carried CLI, the data folder, the link folder and the
  terminal's PATH (`PREMAN_CLI_*`), so `tests/e2e/specs/cli.e2e.ts` never touches the user's own;
  it does not run on Windows, where install edits the registry.
