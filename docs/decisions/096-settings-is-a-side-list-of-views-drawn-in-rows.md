# 096: Settings is a side list of views, each drawn in rows of a label beside its controls

Status: Accepted

## Decision

Settings is no longer a row of underline tabs over a column of small sections. The pane keeps its
header and its place over the editor, and below that it is two columns:

- **A side list of views**, grouped by what they are for: Preferences (Appearance, Protos, MCP,
  History) and This app (Updates, Diagnostics, Resources). It is a vertical tab list, so
  it takes the row tier and the sidebar's paint, as the Vertical selection lists rule in
  `docs/design-system.md` says, and the arrow keys, Home and End move through it. Updates is a view
  of its own instead of the top of Diagnostics, and its entry says `new` while there is an update to
  act on.
- **One view at a time**, with its name as a heading (`--text-lg`, 16px, the one new type step),
  a short line under it where the view has something to say that its rows do not, and a `Saved`
  stamp beside it for a moment after a typed value is committed.

Every view is drawn in one shape, `SettingRow` in `settings.rs`: a label column on the left with the
setting's name and one line on what it does, and its controls on the right, grouped in a `PANEL` when
there is more than one. A single value stands bare at a content control's height. Side by side the
title shares a baseline with the first line of its controls, or sits on their top edge when they
open on a drawing. The label column stacks above the controls when the view is narrower than
48rem, by container query rather than by window width, because the pane's width depends on the
sidebar.

Inside the rows:

- An on/off setting that applies at once is a `controls::Switch`, drawn by `shell.css` on the same
  checkbox, with its title and what turning it on does beside it. On is `ok` and not the accent.
- A mode that changes how the content below is shown is a `controls::Segmented`: MCP's transport.
- Window style and density keep their `Choice` cards and add a drawing of what they do. The theme
  becomes a `Select`: forty-three cards were the tallest thing in the pane and pushed every row
  under them out of view, a name filter and a Dark/Light filter only made the wall searchable. The
  list keeps the preview, each row ending in the theme's nine swatches, puts the dark themes above
  one separator and the light ones below it, and finds a name by typeahead. The cost is that the
  themes are no longer all visible at once: comparing two means opening the list.
- An action is a word, not a glyph: Updates' `Check now`, the log's `Stream` and `Show folder`.
- The shared proto root gets a folder picker beside the field, and says whether the default is in
  use.
- Regenerating the MCP token and clearing all history are each their view's last row, and both ask
  before they act. Their titles stay in ink: the danger colour is on the button, where the act is.
- A table (MCP's recent activity, History's workspaces) sits in a `PANEL` like any other group of
  values, so its rules stop at the frame instead of running to the view's edge.

Every control still applies the moment it changes, with one exception: the shared proto root
applies on Enter or a picked folder, not when focus leaves the field, because applying it re-opens
the workspace.

## Rationale

The tab row read as a document's tabs and mixed two kinds of page: four that are preferences and
two that are tools for a bug report. Each tab drew its content in its own way (cards, a term column,
loose checkboxes), at 11 and 12px, capped at a third of the pane's width, so most of the pane was
empty while its words were hard to read. Turning the MCP server on was a 12px checkbox labelled in
11px, and the button that cuts every agent off sat beside Copy, unmarked and unasked.

A side list is the shape a settings page has in the tools people already know, and it has room for
the views to come without a second row of tabs. Rows of a label beside controls put every setting's
name on one edge, so a reader scans down one column instead of reading each section's layout.

The alternative was to keep the tabs and restyle what was under them. That fixes the type and the
controls, but not the mixing, and Updates would stay buried under a tab named Diagnostics.

## Consequences

**The e2e suites changed their selectors.** `#settings-tab-<id>` still names each view, but there are
seven, and Updates is `#settings-tab-updates`. `#update-auto-check` and `#history-enabled` are 28x16
switches now, and `visual.e2e.ts` measures the first instead of the 12px box. `#mcp-transport-<id>`
is the segment the pointer presses, not the radio inside it. A theme is picked with
`pick("#settings-theme", <id>)`, the helper every select uses, not by clicking `#theme-<id>`.

**One more type size.** `--text-lg` exists for a view's heading and nothing else; the body stays
13.5px and the chrome 12px. A second use needs its own reason.

**A border is back on a group.** `PANEL` is a frame with no fill, because inside an island
`--color-panel` is re-pointed to canvas and a filled group would vanish under Islands and show under
Classic. The log box already draws the same frame.

**Integrations is not a group.** MCP would be its only member, and a group of one is a heading over
a single link, so MCP sits with the preferences until a second integration exists. History sits
there too: what it records, and for how long, is this machine's choice.

**The version is in two views.** Updates shows the build that runs and Diagnostics every version a
bug report needs, so neither view sends the reader to the other.
