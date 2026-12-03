# 093: A proto failure opens at its line in the user's editor, when there is one

Status: Accepted

## Decision

Every place the window shows a proto failure with a location offers **Open <file>**: the method
picker's **Not loaded** row (085), the Protos pane's failed row, the proto chip's popover (088) and
the response pane's failure. The shell opens the file at the failure's line and column when it finds
an editor that takes a line, and in the file's default app, at its top, when it does not. The label
names the place, `Open echo.proto at 4:9`, only in the first case; in the second it is
`Open echo.proto`. The tooltip names the editor or says the default app.

The shell finds the editor in `apps/desktop/src/editor.rs`, in this order:

1. `$VISUAL`, then `$EDITOR`, when it names an editor it knows. A terminal editor there (`vim`,
   `nano`) is passed over: the app has no terminal to give it. `--wait` and `-w` are dropped, other
   flags kept.
2. The first known editor installed: on `PATH` and the folders a desktop launch's `PATH` often lacks
   (`/usr/local/bin`, `/opt/homebrew/bin`, `~/.local/bin`, `/snap/bin`), then where the installers
   leave a CLI off `PATH` (the app bundles in `/Applications` and `~/Applications` on macOS,
   `%LOCALAPPDATA%\Programs` and `%ProgramFiles%` on Windows). The order is VS Code, Cursor,
   Windsurf, VSCodium, VS Code Insiders, Zed, Sublime Text, then the JetBrains IDEs. A GUI Vim is
   used only when named.

Each family is asked the way its CLI takes a place: `code -g file:L:C` for VS Code and its forks,
`zed file:L:C` and `subl file:L:C`, `idea --line L --column C file` for JetBrains, and
`gvim "+call cursor(L, C)" file`. An editor that will not start falls back to the default app, and
the log says why.

The page asks the shell `line_editor` each time an Open button mounts and keeps the last answer for
the whole page, so the label is drawn at once and an editor installed while the app runs is found
the next time a failure shows. `open_file` takes the path, line and column and replaces
`open_in_default_app`.

## Rationale

#41 put `Open <file> at L:C` on the picker's row, but `open`, `start` and `xdg-open` take a path and
nothing else, so the click opened the file at its top under a label that promised the line. The
place is the point of the button: it is where 085 says the loader stopped.

The alternatives were to keep the default app and drop the place from the label, which loses what
085 built, or to ask the user to configure an editor command in Settings. A setting would be exact,
but nobody sets it before the first failure, and `$VISUAL`, `$EDITOR` and the installed CLIs answer
for nearly everyone who edits `.proto` files. A setting can still be added in front of the probe if
it turns out to be needed.

Detection is a pure function over the environment and the file system, passed in, so the tests
stand up a Mac, Linux or Windows machine without touching this one, and the command lines are tested
the same way. The e2e build does not probe at all: `line_editor` answers what a spec set through
`e2e_line_editor` (none by default), and `open_file` records `open <file>:<line>:<column>` when that
editor would have gone to the place, so a run here and one in CI see the same page.

## Consequences

- A Finder-launched app on macOS has neither the login shell's `PATH` nor `$VISUAL`, so it finds
  an editor through the extra folders and app bundles, not through what the user set in their
  shell profile. An editor installed somewhere else is not found there, and the label then says
  `Open <file>` and the default app opens it.
- A terminal editor named in `$VISUAL` is never used, even when it is the user's only editor.
- The probe runs on every ask: a few `stat`s, no process started.
- A new editor family is a row in `KNOWN` with its goto style, and a test for its command line.
