# 097: A notice with no pane of its own floats in a corner; the rest stay where they are

Status: Accepted

## Decision

A notice with no pane of its own is an `Alert` in `controls.rs`, floating in a corner of the
workspace (the `#alerts` stack, `ALERT_STACK` in `shell.rs`) instead of a bar across the window.
That is a failure raised through `SessionStore::fail` by a gesture with nowhere else to say it — a
refused duplicate, rename, move or delete in the tree, a workspace the palette could not open, a
file that could not be opened or revealed (`#failure-alert`) — and the engine's own state: the
engine that could not open the workspace (`#host-failure-alert`, with Reopen and no close, gone
when the workspace opens again) and the engine running degraded (`#degraded-alert`, a warning
with a close). Every other notice stays a `Banner` where it was or moves next to what it is about:

- **A request's failure is a banner in its editor.** A refused save, a send the engine refused, a
  schema or a Protos source that would not load, a refused beautify: `SessionStore::fail_on`
  records the request on the `Failure`, and that request's editor shows it as
  `#request-failure-banner` between the breadcrumb and the request bar. It floats only while that
  editor is off screen (another tab is active, or a pane covers the editor), so it is not lost,
  and comes back to the editor when the editor does (`floating` in `shell.rs`).
- **A setting's failure is a banner in its view.** History, MCP, Diagnostics and the shared Protos
  root report through `ViewFailure` in `settings.rs` as `#settings-failure-banner` above the open
  view, cleared when another view is picked.
- **Panes' own failures stay as they were:** the conflict and orphan banners, the auth override, a
  run's warnings, the import, runner, variables and protos panes.

How the alert looks and moves:

- **Where.** In the workspace column, a gutter in from the editor's pane (`--alert-inset`: the
  gutter, plus the island gap under Islands, so it keeps clear of the island's rounded corner and
  the response's scrollbar). It sits above the status bar and never covers the console toggle; at
  most `22.5rem` wide and never closer than the inset to either side. The stack lets clicks
  through; only an alert takes them.
- **Which corner.** Bottom right by default; Settings → Appearance → Alerts offers top right, kept
  as `alertPosition` in the preferences file (`AlertPosition` in `preman-appearance`, an unknown
  value reads as bottom right). Pinned to the top of the column it covered the tab strip's end,
  the environment picker and Send as soon as it ran to two lines, so it hangs a gutter below the
  editor's header instead: the row marked `data-alert-anchor` (a request's bar, a group's section
  tabs), else the tab strip. The page measures that row's bottom (`header_end` in `shell.rs`)
  whenever an alert is up and the window, the tabs or an overlay change; the cost is a measurement
  in a page that otherwise lays itself out, and a header that moved for another reason is re-read
  on the next of those changes. The stack is keyed by its corner, so a move remounts it with the
  new corner's travel.
- **What it is.** A floating surface on the popover rung: `rounded-popover`, `shadow-popover`, a
  popover's `border-line-strong` edge, and a solid ground, `--color-alert-{tone}`, the panel mixed
  10% toward the tone. The tint and the glyph say the tone. Not a banner's translucent
  `bg-{tone}/10`: the response body would show through a surface that floats over it. A path in
  its message wraps between segments (a `<wbr>` after each `/`; the text is unchanged). Its text,
  message and details together, scrolls past `max-h-48` (`ALERT_BODY`), so a long error never
  grows it over the pane.
- **Layer.** `--z-index-alert: 28`, between the drag preview and menus: above every pane, below a
  menu or a dialog the reader opened on purpose.
- **Behaviour.** `role=alert` for a failure, `role=status` for the degraded warning; the copy
  button at its top-right for a failure, closed by its close button or Escape inside it. Nothing
  closes on a timer: a problem the reader did not see is a problem twice. The stack holds at most
  three, in a fixed order: the engine's failure, the degraded warning, then a gesture's failure,
  where a new failure still replaces the one before.
- **Motion.** The banner's presence and timing (`BannerPresence`, 180ms, ease-out), with the
  travel toward its corner: 8px, rising and sinking at the bottom, dropping and lifting at the
  top (`NoticeEdge` picks `motion.rs`'s `alert_*` pair); under reduced motion it only fades.

## Rationale

The failure bar sat directly under the title bar. Each failure that arrived pushed the sidebar,
the tabs and the editor down by its own height, and each that left pulled them back up: the
reader lost their place mid-read, which is the cost decision 026 names for a banner that shoves
the tree, and a click aimed at the request line could land on whatever moved under it. It came
from about forty call sites, so it was the notice the reader saw most.

Floating every notice was tried first and was wrong for most of them. A request's failure
floating in a corner is far from the request line it is about, and when two requests are open it
does not say which one. A setting's failure floated over the editor while the settings view it
was about sat beside it. So the rule is the design system's own — say it where it went wrong —
and only what has no pane to say it in floats. The engine's state was kept as a bar for a while,
as the right size for a workspace that does not work, and was floated on review: it has no pane
either, and a bar that arrives while the reader is mid-read moves the whole window under them,
which is the cost this record exists to remove. Reopen stays on the alert, and no close, so it
cannot be put away while the workspace is still down.

The alternatives were a bar that reserves its height (the window loses a row forever to something
that is usually absent), a toast that closes itself (wrong for a failure: it is gone before it is
read, and the copy button with it), and leaving every failure in the bar.

## Consequences

- The workspace no longer moves when a tree action, the palette or a file open fails, or when the
  engine stops or runs degraded; a request's or a setting's failure moves its own pane only.
- `Failure` carries `request: Option<String>`; a failure about one request is raised with
  `fail_on`, everything else with `fail` as before.
- An alert covers up to `22.5rem` by at most `max-h-48` of the bottom-right corner while it is
  shown; at the top it covers the end of the section tabs and the top of the body.
- `#failure-banner`, `#host-failure-banner` and `#degraded-banner` became `#failure-alert`,
  `#host-failure-alert` and `#degraded-alert`, and the host failure's button is Reopen, not Retry:
  the text under it says to check the workspace and reopen it.
  `tests/e2e/live/alerts.e2e.ts` holds the corner, the workspace staying put, the close button,
  Escape, the stack letting clicks through and a request's failure moving between its editor and
  the corner.
- A second floating notice (a success, say) would sit in the same stack. None is planned: good
  news is still not a notice (decision 055).
