# 119: The README GIFs are painted in Catppuccin

Status: Accepted

Amends [080](080-readme-gifs-are-recorded-on-the-macos-host.md).

## Decision

`cargo xtask media` records the five README scenes (send, palette, import, flow, polling) in the
`catppuccin-dark` theme. Before each scene's app starts, `tests/e2e/wdio.media.conf.ts` writes that
theme into the throwaway profile as the saved preference, and `scene()` waits until the page paints
the theme's canvas before it records a frame.

`--theme <id>` records them in another theme. An id the app does not have stops the run before any
app starts and lists the ids it has. The theme ids and their canvas colours come from
`crates/preman-appearance/tests/golden/themes.json`, which the parity test holds to the generator.

When every scene passes its size and length checks, the command copies the GIFs over `docs/media/`.
080 had that copy done by hand.

## Rationale

The GIFs are the first thing a reader sees of the app, and the owner picked Catppuccin Mocha as the
look to show there. One theme for all five keeps them reading as one app. The other option was a
second set in Mocha beside the default ones, which doubles the recording and the repository's GIF
weight for a choice the README does not need.

The theme goes in through the profile because that is how a user's theme reaches the app: the
shell reads `state.json` at start. A theme switched from Settings by the scene would have to be
cut out of every recording.

An unknown theme id falls back to the default without a word, so a typo would quietly record five
GIFs in the wrong colours. Checking the id against the golden list catches it before the build
finishes. Waiting on the canvas colour catches the rest, for example a state file the shell no
longer reads.

The copy waits for a green run because a scene writes its GIF before it checks the caps. Copying
earlier would put a GIF over 2 MiB or 25 s in front of the README.

## Consequences

The README shows a theme preman does not ship as its default, so a new user's first window looks
different from the GIFs. The shell's default theme is unchanged.

The media config reads a file from a crate's tests. Renaming that file breaks the recording, not a
test.

A re-record with `--theme` overwrites `docs/media/` too. To try a theme without touching the
README, discard the GIFs afterwards.
