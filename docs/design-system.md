# preman design system

`apps/web/island/app.css` is the design system. It names every token and, in its
comments, the reason each value is what it is. What a token _resolves to_ is another matter: colours
come from `crates/preman-appearance/src/themes/` and heights from
`crates/preman-appearance/src/density.rs`, `preman_appearance::apply` says what to write, and
`apps/web/src/style.rs` is the one module that writes it onto the document. This file does not
repeat any of it. It answers the question a token list cannot: **which token do I reach for, and
what breaks if I reach for the wrong one.**

It exists because four bugs shipped in one screen from the same cause — one token doing five jobs,
with nothing written down to say it should not. Every rule below is one of those bugs, generalised.

The page is Dioxus (`apps/web/src/*.rs`) with one CodeMirror island in TypeScript
(`apps/web/island/src/`); a file named below without a directory is one of the page's Rust modules.
Every class string in `apps/web/src` is a whole literal, because Tailwind finds classes by scanning
the sources as text.

The CLI has no design system. It has `apps/cli/src/render/`, and none of this applies to it.

## The one rule

**A container is sized by the tallest control it holds. A control is sized by the tier it is in.**

Everything else here is that sentence applied to a particular place.

## Control tiers

Two heights, and a control belongs to a tier by what it is for, never by where it fits.

| Tier        | Token                  | Height | Default for                                               |
| ----------- | ---------------------- | ------ | --------------------------------------------------------- |
| **content** | `--spacing-control-lg` | 30px   | `Button` primary/neutral/danger, `Field`, `Select`        |
| **chrome**  | `--spacing-control`    | 26px   | `Button` quiet, `IconButton` (`size-control`), menu items |
| **row**     | `--spacing-row`        | 28px   | `CellField`, every virtualized list row, the phase rail   |

Every height in this file is the `default` density. Two other presets exist, and the tiers hold in
all three — that is what makes them presets rather than three designs. `density.rs` in
`preman-appearance` has the numbers; decision 21 has the reason.

Content tier is the thing you came to the pane to operate: the URL, the method, Send. Chrome tier
is everything that acts on the pane rather than being it: toolbars, menus, icon affordances.

Size and paint are separate axes. `Button` and `Select` both take `tier`, and the table above is
only what they do when the caller says nothing; a `neutral` button in a pane toolbar is
`tier="chrome"`, and it is still a `neutral` button. `Field` has no `tier`, because a text input
is always the content it edits.

**Never mix tiers in one row.** A 26px field beside a 30px button is the first bug: they read as
one control, and one of them looks broken.

## Chrome rows

A chrome row is a full-width strip of controls with a hairline. There are two, and which one you
use is decided entirely by the tier of the tallest control inside it.

| Token           | Height | Holds                  | Air per side |
| --------------- | ------ | ---------------------- | ------------ |
| `--spacing-tab` | 32px   | 26px controls, or text | 3px          |
| `--spacing-bar` | 40px   | 30px controls          | 5px          |

Putting a 30px control in `h-tab` leaves 1px top and bottom. That is bugs two and three, and it is
not a judgement call — it is arithmetic. The air is what the presets preserve: `tab` is always
`control + 6` and `bar` is always `control-lg + 10`, in every density.

Current assignment, which is the audit as much as the rule:

- `h-bar` — the title bar (`shell.rs`) and `ImportPane`'s footer. The title bar is the row the macOS
  traffic lights are centred in, which is why a density change has to reach the shell at all
  (`apps/desktop/src/traffic_lights.rs`); see decision 21. The footer is there because it holds a content-tier `Button`, which is the
  rule above and not an exception to it: a dialog's commit is the one control in a band that cannot
  be quiet, and a 30px control makes the row 40px whatever the band is called. `CommandPane` has no
  such band on purpose — its one action is an `IconButton` in the header, because a 40px footer
  holding a single button took a tenth of a narrow aside to say what a glyph beside the title says.
- `h-tab` — everything else: the tab bar and sidebar header and status bar (`shell.rs`), the
  breadcrumb (`DocumentChrome`), the message and body toolbars (`RequestEditor`), `KeyValueGrid`,
  `RunnerPane`, `VariablesPane`, `ConsoleDrawer`, the `CommandPane` header, the `FlowEditor` header, both `BodyViewer`
  strips, and the sub-tab triggers in `RequestEditor`, `GroupEditor` and `ResponsePane`, which are
  text and take the shorter row. `GroupEditor` hangs its Save in that row, because a group has no
  request bar to put it in and the alternative was a footer band for one glyph.

That `h-bar` has two callers and not twelve is the rule working, not a token going spare: a pane
toolbar that wanted `h-bar` was a toolbar that had not been asked which tier its buttons were in.
Both earned it by holding a 30px control, which is the only way to earn it.

One row is neither, on purpose: the request bar (`request_editor.rs`, the `px-gutter py-2` strip) is
`px-gutter py-2` around a 30px field, so 46px. It is the only row in the app that is the subject of
its pane rather than chrome around one, and it is allowed the extra 6px for exactly that reason. Do
not add a second exception without deciding it is one.

Its order is left to right the order the request is read: where it goes, then what it calls. The
gRPC method path sits to the _right_ of the url rather than left of it — the url is the address and
the method path is what is asked of it, and a bar that put the question before the address read
backwards. The method path still takes the flexible width, because it is the longer string and the
identity of the request.

## A field's lead

`Field` takes a `lead`: one control drawn **inside** the field's box, against its left edge. There
is one, the gRPC url's TLS lock, and the rule that put it there is worth stating because it decides
the next one too. A control that owns a _segment of the value_ goes inside the field; an action _on_
the value is a button beside it. The lock owns the url's `grpcs://`, so beside the field it was a
third button in a row that already had a method picker and a Send, and it read as another thing to
press rather than as the first segment of the address.

That ownership is literal: the lock draws the scheme and the field draws the authority, and the
field's text does **not** repeat it. Two controls, one YAML string, and each shows only its own
segment — which is why the gRPC field is keyed on the whole stored url rather than on what it
displays, so a write from either side remounts it. Only gRPC has this. HTTP has no lock, because
`http://` and `https://` are not a segment worth hiding: there `tls` is exactly
`url.protocol === "https:"`, the url text already says which, and a lock would be a second way to
say the same thing.

The geometry is three constants in `controls.rs` and they are one budget: the lead is inset 2px,
may be 24px square, and `FIELD_LEAD_PAD` pads the text to 32px to clear it. 24px because that is
WCAG 2.5.8's minimum target — and it is why a lead is not an `IconButton`, which is 26px and does
not fit inside a 30px field. A lead that outgrows the budget does not clip; it slides under the
text.

Two things hold that arrangement together, and both are load-bearing:

- **The padding is one string.** `FIELD_PAD` and `FIELD_LEAD_PAD` are exclusive, not a base plus an
  override, because a class string is a join and not a merge — `px-2` beside `pl-8` would leave the
  winner to the order Tailwind emitted them in, and losing that puts the text under the lock. The
  same string is handed to `TokenOverlay`, so the `{{token}}` pills move with the text by
  construction.
- **The lead renders after the input.** `follow()` in `token_box.rs` reaches the backdrop as the
  input's `previousElementSibling`. Anything inserted ahead of the input silently breaks the
  horizontal scroll sync on a long value. The input also keeps its own border and rounding, so the
  `:focus-visible` ring still hugs the whole field, lead included.

The lock is one of two places a status colour lands on an icon instead of a tag. Pinned is
`text-ok`, not `text-accent`: the accent is a fill exactly once per pane and that is Send. Unpinned
is `text-ink-dim`, because letting the target decide is a choice and not a fault — `text-warn` there
would nag on every localhost request. `FIELD_LEAD_BUTTON` carries no ink at all, for the reason
`FIELD_METRICS` carries no fill: a lead's colour is what it is saying, so the caller declares it and
there is exactly one declaration.

The other is a mock pane's Start and Stop. `IconButton` takes a `tone`: `IconTone::Ok` for the
play glyph, `IconTone::Danger` for the stop glyph, and the hover is a wash of the same hue
(`hover:bg-ok/15`, `hover:bg-danger/15`), as a banner's ground is, rather than `bg-hover`, so the
button keeps its colour under the pointer. Both hues are the palette's status tones, audited
readable on the panel in every theme. Every other icon button stays `Neutral`.

Both states are a real `<button>`, and a lead should stay that way. A disabled `<button>` emits no
pointer events in WebKit or in Chromium (WebView2), so a lead whose whole content is an _explanation_ of why it cannot be
pressed is a lead whose tooltip never opens. If a lead has a state it cannot act in, that state is a
labelled `text-glyph` span — the tier for a non-text affordance — and not a disabled button.

## The proto chip

The gRPC method field has a neighbour that is not a lead: `ProtoChip` in `proto_chip.rs`, the
request's `.proto` (record 088). It sits **beside** the method field rather than inside it, by the
rule above: a lead owns a segment of the field's value, and the chip owns a different value,
`schema.location`. It wears the field's metrics — `h-control-lg`, `rounded-sm`, `border-line-strong`
over `bg-control`, `font-mono text-xs` — so it reads as the start of the method, and it is capped at
`max-w-48` and truncates, so a long file name never squeezes the method path.

| Chip                   | Mark            | When                                                        |
| ---------------------- | --------------- | ----------------------------------------------------------- |
| `echo.proto`           | `bg-ok` dot     | `schema.location` loads                                     |
| `descriptor only`      | `bg-warn` dot   | no `schema.location`; the embedded `methodDescriptor` is it |
| `ech0.proto · missing` | `bg-danger` dot | the file is not there                                       |
| `echo.proto · line 4`  | `bg-danger` dot | it does not parse or an import does not resolve             |
| `choose a proto`       | `text-glyph`    | neither a file nor a descriptor                             |

A missing or broken file that a `methodDescriptor` backs up wears `bg-warn` instead of `bg-danger`:
Send still goes out, so the chip warns rather than alarms. The dot is `size-1.5 rounded-full`, the
one place a status colour is a dot and not a tag, because the file name is the chip's text and a tag
would be a second label. `data-health` (`ok`, `warn`, `danger`, `none`, and `loading` before the
engine answers) says the state in words for a spec.

Its popover is the popover rung, `TokenBox`'s surface (`CONTENT_CLASS` in `token_box.rs`) with its
dismissal, and it counts the chip as inside, so pressing the chip again closes it rather than
reopening it.

## Virtualized rows

A list that can be long is virtualized, and its row height is read as a number rather than a
class, because the virtualizer places each row at a pixel offset and needs the number. The page has
no virtualizer library: the sidebar places row `i` at `i × row`, and the other lists hand their
heights to `row_window` in `model/stream.rs`, which says which rows are in view plus an overscan.

| List                       | Height | Derivation                                    |
| -------------------------- | ------ | --------------------------------------------- |
| Sidebar, Variables, Runner | 28px   | the density tokens' `row`                     |
| `CommandPalette`           | 34px   | `palette_row_height()` — `row + 6`, two lines |
| `SearchPane`               | 44px   | `search_row_height()` — `row + 16`, plus path |

The two that are not `row` are not drift: both hold more than one line, and both say so as
arithmetic on `row` in `density.rs` rather than as a second constant. A new list that holds one line
reads `row` directly.

The stream viewer is the one whose height is an estimate rather than a fact. A collapsed event is
`row` plus its rule, and an expanded one holds the whole event — many lines of it. So every painted
row reports its measured height, keyed by the frame's sequence, and the estimate only places the
rows nobody has measured yet. A list whose rows are all one line does not need the measurement and
should not carry it.

Read the row height from the appearance store inside the component that lays the list out, never
once into a constant: a density change then re-renders the list at the new height, and a height
read once would leave it at the old one.

## Vertical selection lists

A vertical list with one current entry takes the **row** tier and the sidebar's paint —
`bg-selected` for the current one, `bg-hover` under the pointer — and not the horizontal sub-tab's
accent underline. The Scripts phase rail (`ScriptsPane` in `request_editor.rs`) is a tab list and
still follows this rule, because it is read as a list. The create dialog's type list
(`dialog.rs`) is four native radios, each led by its kind's glyph, and follows it too, and adds the
one glyph the rule does not name: the select list's tick, on the right, in the accent. Two visual languages for "this is the
current one" inside one pane is the confusion; picking by orientation rather than by widget is what
stops it.

The open-request strip is horizontal, so its active tab takes the accent underline too, on top of
its `bg-panel` fill — two greys a step apart are too close to find the current tab at a glance.
`TAB_ACTIVE` in `tab_strip.rs` draws it as an `after:` pseudo-element and does not slide it: the
strip animates never (see Motion), and only `TabTrigger`'s underline travels.

A **command** in a list of values is a `Choice` with an `icon` (in `select.rs`): last, behind
`separator_before`, wearing an icon where the values wear a tick. The tick is the list's word for "the one you are on", so a row
that can never be that must not be able to show one, and the icon says which kind of row it is
before it is pressed. One per list, at the bottom — a list whose middle is commands is a menu, and
`menu.rs` already exists. The environment picker in `shell.rs` is the case: the alternative was a
control the user could not reach while a workspace had nothing to select.

A radio group in a **grid** is the other shape, and it is a card: `rounded-md border p-2`,
`border-accent bg-selected` when on, `border-line-strong bg-control hover:bg-hover` when off — the
`Choice` in `settings.rs`. Both are a native `<input type="radio">` inside a `<label>`
with `sr-only` on the input and `has-[:focus-visible]:ring-1 has-[:focus-visible]:ring-accent` on the
label, because that is what buys arrow keys and the roving tab stop for free. Share the mechanism,
not the markup: one component with a layout prop puts "which one" back in the caller's hands.

A radio group in a **row** of two to four words is `Segmented` in `controls.rs`: one control-tier
frame, the current segment in `bg-selected`. It is for a mode that changes how the content under it
is shown (MCP's transport); a choice of which document or section is open is a `TabTrigger`, and a
choice that is a value worth a picture is a `Choice`. In an `h-tab` row it takes `tier:
Tier::Chrome`, which draws the 26px frame with a 1px inset, so a `rounded-xs` segment stays
concentric with the `rounded-sm` frame around it (the flow run drawer's Timeline / Log).

A choice among more values than a grid can show at once is a `Select`, and a value worth a picture
there carries it on its row: `swatches` on a `select::Choice` draws them at the row's end, and
`detail` adds a faint word that tells two same-named rows apart. The theme picker is the case: 43
cards were a wall to scroll past on the way to the rows below, and the list gives the same preview
with typeahead and one separator between the dark themes and the light ones.

A list too long to scan takes `filter: true`: the open list starts with a field that keeps the rows
holding every typed word in their label or `detail`, in any order, while the arrows and Enter still
work the rows. The list is then at most `max-w-md` wide and long rows truncate, so it stays on screen
at the window's edge, and its height is capped to the room below the trigger so it scrolls. The flow
inspector's request picker is the case: every request in the workspace, named, with its verb and
the collection and folders it lives in as the detail (`Login  POST · admin`, `Echo  gRPC · payment`).

An on/off setting that applies the moment it flips is `Switch` in `controls.rs`: a title, a line
on what turning it on does, and the switch at the right on the title's line. `shell.css` draws it on
the same checkbox, 28x16, and on is `ok`, because a column of switches in the accent would spend the
pane's one accent fill on every row. A checkbox stays a checkbox where it selects rows in a table.

## Settings

Settings is a side list of views and one view at a time (record 096). A view is a `--text-lg`
heading, an optional line, and `SettingRow`s: the name and one line on the left, the controls on the
right, grouped in `PANEL` when there is more than one and bare at `min-h-control-lg` when there is
one value. A table is a group too: it goes in a `PANEL`, so its rules stop at the frame. `on_top` puts the title on the controls' top edge when they open on a drawing, as cards
do. Add a setting as a row in the view it belongs to; a new view is an entry in
`model/settings.rs`'s `GROUPS`. An action is a labelled `Button`, not an `IconButton`: the reader came
to this pane to act. The last row of a view is where an action that cannot be undone goes, with a
`Danger` button and a confirmation; the row's title stays in ink. A typed value committed on blur
calls `Saved::mark`, so the heading says `Saved` for a moment.

A view about the open workspace sits in the `This workspace` group and its line under the heading
names the workspace and the file it writes (`For refund-core. Saved in .postman/preman.yaml, which the CLI also reads.`),
since its values travel with the workspace rather than stay on this machine. Flows is that view: a
`Switch` per setting, and beside it where the value comes from (`Postman's default.` or `Set for
this workspace.`) and a `Use the default` button that takes the key away.

## Ink and surfaces

Five surfaces, darkest to lightest, and each has one job.

| Token         | Use it for                                                           |
| ------------- | -------------------------------------------------------------------- |
| `bg-canvas`   | the window itself, and the two chrome rows that belong to the window |
| `bg-panel`    | a pane that sits on the window, and every floating surface           |
| `bg-control`  | the fill of an input, a select or a neutral button                   |
| `bg-hover`    | pointer hover, and a highlighted menu item or suggestion             |
| `bg-selected` | the selected row — tinted toward the accent, not a lighter grey      |

Two more sit behind them under Islands, and neither is a sixth surface a component reaches for:

| Token                  | What it is                                                             |
| ---------------------- | ---------------------------------------------------------------------- |
| `--color-frame`        | the window around the islands, and the title and status bars on it     |
| `--color-frame-raised` | a hovered or pressed control on the frame — `hover`'s step, from there |

Only the shell's root paints `bg-frame`, behind the islands. The title bar and the status bar wear `FRAME_SURFACE` from `shell.rs`,
which re-points `--color-panel` to the frame and `--color-hover` to `frame-raised` on the bar, and
every button inside inherits that without a variant of its own. Both are derived rather than stored,
and both are held to the same floors as the five: `ink` and `ink-dim` still read on them. The Islands
section below says how.

`bg-selected` is a **row** tint and stops there. It sits at hover luminance so that a 5,000-row tree
does not shimmer, which costs it contrast — about 1.2:1 against the panel — and a row can afford
that because it is full-width and carries its own text. A band drawn behind four characters cannot:
it is the only indicator there is, and 1.4.11 asks 3:1 of exactly that. So the editor's selection
band is the accent mixed down instead (the island's `ui/editorTheme.ts`), which is the one colour every palette is
already audited readable on canvas and panel, and therefore an answer for all forty-three rather
than a forty-fourth token to generate. Reach for `bg-selected` for a row; never for a highlight.

Three ink tiers, all of which clear 4.5:1 on all five surfaces. `text-ink` is content,
`text-ink-dim` is a label, `text-ink-faint` is metadata you still have to read: durations, byte
counts, paths.

Those five surfaces and three tiers are now the same five and three in forty-three themes, which
means the sentence above stopped being a description of one palette and became a constraint on all
of them. `audit.rs` in `preman-appearance` states it as arithmetic — the ink tiers against the
worst of the five surfaces, the surfaces monotonically stepping away from the ink, the seven verbs
pairwise distinct in OKLab, every syntax colour readable on canvas and panel, `--syntax-template`
far enough from `string`, `number` and `property` that a `{{token}}` never reads as one of them — and
`tests/parity.rs` fails on any palette whose theme it does not pass; `generate-themes` reports the
same violations when it writes the themes. A theme is not a set of
preferences; it is a set of numbers that pass. Decision 20 is why.

What that buys the rules below: they still hold. `text-glyph` clears 3:1 in every theme because the
generator solves for it rather than reading it, and the method colours stay seven recognisably
different things because the generator repairs them until they are.

**`text-glyph` is never text.** It clears 3:1, which is WCAG 1.4.11 for a non-text control and is
below AA for anything with words in it. It is for carets, drag handles, the select's own caret, and
a border that is a control's only affordance. `GLYPH_CLASS` in the island's `ui/icons.ts` is the
same value named for that use. If you are about to put `text-glyph` on a string, you want `text-ink-faint`.

**An icon is TableCraft's glyph for the same verb, at 16px, and its weight is a rule.** Decision 59
is why. The page's glyphs are Phosphor's paths, copied into `icons.rs` at the names the island's
`ui/icons.ts` gives them: reach for a constant there, never paste a path at a call site, and never
pick a size unless the glyph is a mark (the 24px failure mark) or a caret (12px). Leave the weight
alone too: a glyph is the regular weight, and the one filled path, `WARNING_FILL`, is
`STATUS_WEIGHT` on a warning that marks one row or notice — not on a heading that names a kind.

**A request kind has one glyph, and `kind_glyph()` in `method.rs` hands it out with its tint.**
Phosphor has no mark per protocol, so `HTTP_REQUEST` (a request out, a response back),
`GRPC_REQUEST` (one plug) and `KAFKA_REQUEST` (a broker and its topics) are drawn for preman on
Phosphor's grid: 256 units, a 16-unit stroke with round ends, one filled path. A new kind glyph is
drawn the same way and checked at 16px beside its Phosphor neighbours. The tint is the kind's method
token: HTTP takes `GET`'s, since a new HTTP request starts as one. The sidebar's **New request**
submenu, the `+` form's Type and a flow's request card all read it, so a kind looks the same
wherever it is picked or shown.

`--color-accent` has no dimmed variant, deliberately: the one that used to exist read at 2.5:1.
The accent is a fill exactly once per pane — the thing you came there to press.

The `--color-method-*` tokens are keyed by verb, and so is the one function that reads them:
`method_class()` in `method.rs`. Never write `text-method-get` at a call site. The sidebar, the
tab strip and the method picker all show the same verb within a few hundred pixels of each other,
and three copies of the map is how one of them ends up a shade off.

`--color-method-kafka` is the seventh verb, Kafka's `PRODUCE` and `CONSUME`. It lives in
`VERB_TOKENS`, not `COLOR_TOKENS`, because the six there are frozen against the TypeScript
generator; `generate.rs` picks it after the six without moving them — the palette's orange when it
stands apart, else the nearest colour that does — and the audit holds all seven pairwise distinct.

The five `--color-brand-*` tokens are the databases a SQL request reaches: MySQL, MariaDB, TiDB,
Postgres and SQLite, in `BRAND_TOKENS` (record 133). A logo is drawn in its product's colour, so
the source is the Simple Icons hex and not the palette; `generate.rs` moves it toward the theme's
ink in twentieths until it holds 3:1 — WCAG's floor for a meaningful glyph — on canvas, panel,
control, hover and selected, and the audit holds every theme to it. They are never verbs and are
not held apart from them: read one only through `brand.rs` in the page, which pairs the logo with
its class, and never write `text-brand-mysql` at a call site.

The 36 `--syntax-*` tokens belong to the editor, and 35 of them are a Lezer tag: the island's
`ui/highlight.ts` is the whole map, and it must stay exhaustive. The thirty-sixth,
`--syntax-template`, has no tag because `{{token}}` is not a language construct — the island's
`ui/template.ts` paints it with a decoration, and the audit holds it further from `string`, `number` and `property`
than any two verbs have to be from each other, because it sits on the same line as all three.
Decision 23 is why.

That map is also the reason a new language costs no theme work. The island's `ui/shell.ts` is a
five-branch
tokenizer over the one-line `curl` and `grpcurl` the command aside shows, and it names four tags —
`variableName.function` for the tool, `attributeName` for a flag, `string` for a quoted word, `url`
for the target. It names no colour at all, so all 43 themes and the contrast audit came with it.
Reach for an existing tag when adding one; a construct that genuinely has no tag is what
`--syntax-template` was, and that is a decision rather than an addition.

`--syntax-template` is now the token for a `{{token}}` **wherever one is editable**, not only in the
editor, and `ui/template.ts` exports it as `TOKEN_COLOR` so the island has one declaration of it;
the page names the same variable. A plain field cannot carry a decoration, so `TokenOverlay` in
`token_box.rs` paints a pill behind the text instead: the same colour at 22% in OKLab, on a backdrop
the input sits transparently on top of. A token is also clickable in both — the box that opens is
`TokenBox`, in the same module, on `menu.rs`'s floating surface below.
An unresolved name gets CodeMirror's own `linter()` underline rather than a colour of its own,
because a warning squiggle is a shape the editor already speaks and a second red would have to be
audited against the other 36. Decision 25 is why. The pill is opt-in per call site: `Field` and
`CellField` paint one only where `on_token` is passed, because the search box and the rename dialog
hold text nothing will ever interpolate; a typed auth credential is interpolated, so it passes one.

The box's field saves itself the way Settings does, on `Enter` or blur with no button, so the label's
line carries its status on the right, `text-2xs`: _Enter to save_ in `ink-faint` while the text
differs from the file, _Saving…_ while the write is out, and a check with _Saved_ in `ok` for
`SAVED_FOR_MS` after. The slot is always there, so a word arriving never moves the field. The write
outlives the box (`spawn_forever`), because the click outside that closes it also commits.

A name defined nowhere gets Postman's box (record 117): _Not defined_ on the label's line, an
_Enter value_ field, then a neutral chrome **Add to** button with a caret on the left and a
`text-2xs` accent link, _Variables in request_, on the right. Add to opens its list inside the box,
never a second floating surface, so the box's own outside press still closes everything: one row
of the density's `h-control` per writable layer, winner first, each with the layer's initial in a
`bg-control` square, its name, and the kind of layer in `ink-faint` on the right. With no
environment chosen a faint line heads the list, _No environment selected._, with **Select** and
**Create one** as accent links. The footer is one faint line, _Variable defined already? Switch
environment_; Select and Switch environment open the environments as the same rows, the chosen one
with a check.

A defined name's label, _Value in QC_, is the layer picker (record 118): the same `text-2xs` words
with a caret, a hover tone and no border, so it still reads as a label first. Its list is the Add
to rows again, each with the layer's value for the name in `ink-faint` mono on the right (or _not
set_) and a check slot that is always there, so values line up. Under it, past a `border-line`
rule, a `LABEL_CLASS` _Move to_ and one neutral chrome button per other layer, named by its kind;
one that would overwrite a value says _Replace in Globals_. A move ends on _Moved_ in the save
status's slot, styled as _Saved_.

## Islands

The default window style (ADR 058). The shell's three panes — sidebar, editor, console — are rounded
cards on a frame, and under Classic they are the edge-to-edge columns they always were. It is one
setting, and switching it never remounts a pane: `island_class` in `shell.rs` gives the same `<div>`
in both styles and only its classes change, so the editor keeps its cursor and the tree its scroll.

**The frame is derived, never picked.** 42 of the 43 themes come from upstream palettes with no
colour for it, so `frame_colors()` in `preman-appearance`'s `islands.rs` makes one: `panel`, stepped away from
`canvas` in the direction the ladder already runs, until it holds 1.2:1 against the island. It stops
early where `ink` or `ink-dim` would stop meeting the audit's floors on it, because the title bar is
read on the frame. `frame-raised` steps on by however far `hover` sits from `panel`, and back toward
the island when going on would cost the text its floor — which in most themes it would.

**An island is canvas, and it says so by re-pointing `--color-panel`.** The sidebar and the console
paint `bg-panel`; inside an island they draw on canvas without either knowing which style is on. That
is the whole mechanism, and it is also the one trap: anything that floats inside an island inherits
the re-pointed `--color-panel`, paints canvas too, and reads as a hole in the island rather than a
surface above it. Dioxus has no portal: a menu, a select list or a `TokenBox` is `position: fixed`
where it is rendered (`popover.rs` places it), so it is a descendant of whatever island rendered
it. A floating surface therefore has to be rendered outside the islands, or put `--color-panel`
back itself. CodeMirror's tooltips are mounted on `document.body` by the island's `main.ts` with
`tooltips({ parent: document.body })` for the same reason.

**The edge is a fallback, not a style.** `--color-island-edge` is `canvas`, the island's own colour,
whenever the frame reached 1.2:1 — no outline at all. Where the readability cap stopped it first
(`ayu-light`, `fields-of-the-shire-light`, `onedarkpro-light`, `tokyonight-dark`) it is `line`, and
the island gets a 1px rule because tone alone cannot separate it. The edge is a `border`, not a ring,
so it moves every row by the same pixel and the sidebar column invariant holds.

| Token                  | compact | default | comfortable | Classic |
| ---------------------- | ------- | ------- | ----------- | ------- |
| `--spacing-island-gap` | 4px     | 5px     | 6px         | unused  |
| `--radius-island`      | 8px     | 10px    | 10px        | 0px     |

The gap and the radius are density tokens, because a 10px corner on a 24px row reads as a toy. The
island clips its corner with `overflow-hidden`, so focus outlines inside it draw inward
(`-outline-offset-2`) rather than being cut in half at the edge.

**The space between two islands is still a handle.** `Handle` takes `gutter` on the two boundaries
that sit between islands, and only those two; under Islands it becomes a transparent strip the width
of the gap with a 2px bar centred in it — `bg-glyph` under the pointer, `bg-accent` while dragging or
focused, and nothing at rest, because at rest the gap is the separation. Every other boundary is the
1px line described under Floating surfaces, in both styles.

**`--spacing-gutter` stays 12px.** It is the inset of every pane, bar and dialog band, it was already
wider than the largest island radius, and it sits outside the density presets on purpose. Tying it
to the island would shrink it to 10px or 8px, move all thirty-odd `px-gutter` sites, and change
Classic, which this style promised not to do.

## Floating surfaces

Menus, select popups, dialogs and tooltips are one visual family, and they look alike because to
the user they are alike. `menu.rs` holds `CONTENT_CLASS` and `ITEM_CLASS`; `select.rs` mirrors them
for the select popup. A new floating list copies those two constants rather than inventing a
surface.

They differ in one thing, how far they float, and that picks a rung of the ladder: a radius and a
shadow, both tokens, never a Tailwind literal.

| Rung    | Is                                                                  | Radius            | Islands      | Classic | Shadow           |
| ------- | ------------------------------------------------------------------- | ----------------- | ------------ | ------- | ---------------- |
| dialog  | a dialog, the import and migrate panes, the palette                 | `rounded-dialog`  | the island's | 8px     | `shadow-dialog`  |
| popover | a list of choices: menu, select popup, `TokenBox`, the proto chip's | `rounded-popover` | 8px          | 6px     | `shadow-popover` |
| popover | a bar that floats on the flow canvas: its toolbar, the node bar     | `rounded-popover` | 8px          | 6px     | `shadow-popover` |
| popover | suggestions as you type, CodeMirror's and `SuggestList`             | `rounded-popover` | 8px          | 6px     | `shadow-popover` |
| tooltip | text and nothing else, CodeMirror's included                        | `rounded-tooltip` | 4px          | 4px     | `shadow-popover` |
| alert   | a notice with no pane, in a corner: `Alert` in `controls.rs`        | `rounded-popover` | 8px          | 6px     | `shadow-popover` |

**Corners step down as the surfaces get smaller.** A dialog takes the island's radius so it never
rounds more than what it floats over; a popover is 8px because its rows are `rounded-sm` inside `p-1`,
and 4 inset by 4 nests in 8 concentrically. Classic keeps the 8/6/4 that `rounded-lg`, `rounded-md`
and `rounded-sm` drew before the ladder, so that style did not move a pixel of radius.

**The shadows follow the theme, not the window style.** `elevation()` in `preman-appearance`'s
`apply.rs` has a light pair and a dark pair, each a soft ambient shadow with a tight contact one under it, and a dark
theme casts three to five times as dark as a light one because a stock black shadow barely reads on a
dark canvas. A rung keeps its shadow wherever it opens — over the frame, over an island — and both
styles changed when it arrived, on purpose. Only what floats casts a shadow at all: a pane, a card or
a control has none. The drag preview is the one exception, and it keeps the theme's own `shadow-float`
because it is a row, not a surface. A flow card is the one surface inside a pane that casts a
shadow, `shadow-node`, because on the canvas it is what floats; the Flow canvas section says why.

**A suggestion list is one surface drawn twice.** The CodeMirror editors draw
`@codemirror/autocomplete`'s list, which `editorTheme.ts` dresses on the popover rung; a native
input draws `SuggestList` in `suggest.rs`, whose classes mirror `menu.rs`'s two constants with three
differences: the list scrolls, a row's name and scope sit `gap-3` apart, and no row is disabled.
Both put a row at
`--spacing-control`, the name in `--font-mono` and its scope after it at `--text-2xs` in
`ink-faint`, show no icons, and draw the highlighted row in `--color-hover`, not `--color-selected`:
it follows the keyboard the way a menu's highlight does
([record 121](decisions/121-the-editors-suggest-what-the-engine-knows.md)).

So the page never writes `rounded-lg`, a step of Tailwind's shadow scale, a literal
`shadow-black/…`, or a `shadow-dialog` that is not `rounded-dialog`. `preman-appearance` is exempt,
because it is where the values are written down. The Electron renderer had a test that scanned for
all four; the page has none yet, so a review is what holds it.

| Layer                                           | Token       |
| ----------------------------------------------- | ----------- |
| sticky pane chrome                              | `z-chrome`  |
| resize handles                                  | `z-handle`  |
| the sidebar drag preview                        | `z-drag`    |
| the window's floating alerts                    | `z-alert`   |
| menus, select popups, suggestion lists, dialogs | `z-menu`    |
| tooltips                                        | `z-tooltip` |

The scale is closed. An arbitrary `z-50` at the point of pain is how a tool ends up with a dropdown
behind a drawer. `z-chrome` is currently unused; it is kept because a sticky pane header is the
obvious next thing and it should not be invented at 10 by hand.

Alerts sit under menus and dialogs because the reader opened those on purpose, and an alert that
arrives later must not cover the thing in their hand; over every pane, because that is where they
float. Tooltips clear menus because a tooltip explaining a menu item has to. The drag preview sits _below_
menus because the two are never on screen at once: a drag begins on pointer-down, which closes any
open menu.

**Every pane boundary is `Handle` in `shell.rs`**, and it is one element a pixel across — except the
two between islands, which the Islands section covers. Reach for it; never draw a separator at a
call site. It paints `bg-line` at rest, `bg-glyph` under the pointer and `bg-accent` while being
dragged, off its own `data-separator` attribute (`inactive`, `hover`, `active`) rather than CSS
`:hover`, and it takes `react-resizable-panels`' keys: an arrow along the axis moves it by a
twentieth of the group, Home and End as far as it goes. In Electron that library set the attribute
and widened the grab to a 9px band around the line; the page's handle sets the attribute from its
own pointer handlers, and its hit area is the element itself.

The Electron history is still the rule. Each boundary there once carried an absolutely-positioned
child that painted `bg-accent/40` across the grab band, which put a full-width nine-pixel
translucent accent bar directly under the code editor — read by everyone who saw it as that
editor's horizontal scrollbar. It is the sharpest illustration in this document of why the accent
has no dimmed variant and is a fill exactly once per pane.

## The flow canvas

The flow tab draws a graph, and a graph is the one place in the app where surfaces sit on a ground
rather than in a pane. It has its own short ladder, written by `preman-appearance` next to every
theme's colours (`FLOW_TOKENS` in `theme.rs`; `generate.rs` derives it for the vendored palettes from
canvas, panel, control and the two lines, and `audit_flow` holds every bundled theme to its
contrasts):

| Token              | What it paints                                                    |
| ------------------ | ----------------------------------------------------------------- |
| `flow-ground`      | the canvas under the cards, a step below `canvas`                 |
| `flow-dot`         | the dot grid on the ground, barely there                          |
| `flow-handle`      | a port handle, the short bar on a card's edge                     |
| `flow-data`        | the dot on a port that carried a packet, and the panel's tab line |
| `node`             | a card's body                                                     |
| `node-head`        | a card's header band, one neutral step from `node` toward ink     |
| `node-head-hover`  | that band under the pointer while editing, one step further       |
| `node-well`        | the inset box that names a card's request                         |
| `node-border`      | a card's 1px border at rest                                       |
| `node-halo`        | the 7px ring around every card, drawn with its shadow             |
| `wire`             | a wire                                                            |
| `shadow-node`      | a card at rest, its halo included                                 |
| `shadow-node-lift` | a selected or dragged card, and its Input and Output panel        |
| `radius-node` 10px | a card's corners; off the island ladder, a card is not a control  |
| `text-card` 15px   | a card's title, and nothing else                                  |

A card follows Postman Flows' block. A dark card is a small step above its ground and its shadow
and halo do the lifting; a light card is white on a grey ground. Every part comes from the kind's
descriptor and the run, never from a type id, and its height is `geometry.rs`'s `Layout::of` from
the density row, never measured:

- the header band on `node-head` over a `line` hairline, rounded at the top inside the card's one
  border: an 18px glyph, the title, and on the right the status or, for a sink with a choice, its
  mode (`Auto ⌄`). A request block's glyph is its kind's (`kind_glyph()`) in its method's
  colour; any other block has its palette group's glyph in `glyph`. The band is a tone, never the
  kind's hue, and steps to `node-head-hover` only while editing. Start (an entry kind: no inputs)
  has no band: a 12px `accent` trigger stripe on its left edge, then its title row and a row per
  input with an output handle, both starting a card's 12px padding past the stripe;
- the request, when the kind names one, in a `node-well` box: the collection in `ink-faint`, then
  the catalog's verb in its colour (`gRPC` for a gRPC request) and the request's name. Never the
  URL, never a `{{variable}}`. A double-click opens the request; a single press selects the card,
  as anywhere else on it, since the box is the card's largest part. A failed request's error line
  keeps a one-press `Open request`. An empty box says `Pick a request`, and a press opens the side
  panel's picker with its list already open;
- the port rows, 32px: inputs on the left, outputs on the right of the same rows, a trigger with the
  signal glyph, a data port with its shape in mono `ink-faint` (`()` object, `[]` list, `Aa` text,
  `123` number, `?` any) and a `flow-data` dot when the run on screen carried a packet through it;
- the variables, any grown input ports, under a folding header on `node-head` (`⌄ 2 request
variables`), a 40px row each with its handle on the left and on the right an inline value, a chip
  naming the wire's source (`Start user`) or the path read from it (`⌖ body.token Aa`). When the
  kind says its entries can read a path (a request's variables), a reading entry always shows its
  chip (`whole value` when wired with no path, `pick a path` when not wired) and a press on it
  opens the path picker; an entry holding its own value reads `= value`; a last row, `+ Add
variable`, adds a reading entry. After a run, a reading entry shows what it read beside its chip,
  one line in `text-2xs` mono `ink-faint` (`danger` for a path that found nothing, `not resolved`
  when the firing ended before reading), the whole value in its tooltip; while editing it shows
  nothing. A request lists every `{{variable}}` it uses here, the ones the flow binds and the ones it
  does not: an unbound one is a reading entry with no wire, its tooltip saying the run takes it from
  the environment, and wiring or picking it writes its entry. A list of more than eight starts
  folded to its header, as Postman folds named inputs; the handles meet on the header, and a press
  turns it. The side panel's Config tab names the unbound ones under the request's variables in
  `text-2xs` `ink-faint`, so it never reads `0` beside a card that lists nine;
- a sink's value: the status as a bordered chip, then the JSON tree, and above the tree a `danger`
  line per error (`/body: "refund_id" is a required property`) when the value is Validate's Fail
  packet;
- a block whose summary field is code (Evaluate, If) in a `node-well` box of mono `text-2xs`, at
  most six lines with `…` after them, `Write the script` when empty. It is read-only: a press opens
  the side panel's CodeMirror editor, where the language is picked and the script written. Before a
  run, the header's right side names the language (`TypeScript ⌄`); after one, the status;
- a schema (Validate) in the same box: a row per top-level key, the name left and its type right in
  `ink-faint`, `?` after an optional key, and a last `Edit schema` line in `accent`. The side panel
  holds the schema's editor and an example field with `Generate from example`;
- a block with grown outputs (Condition) puts one per port row, before its fixed ones: the case's
  name beside its handle and its expression in mono `ink-faint`, truncated, its whole text in the
  tooltip. Cases are added and named in the side panel (`Add condition`); `Default` is the last row;
- a duration (Delay) in a `node-well` row, the value and two 20px stepper buttons that move it one
  step along a fixed ladder (0, 100 ms … 5 min), the shorter one disabled at 0;
- a data block's own value (String, Number, Bool, Date, Date & Time) in the same `node-well` box,
  editable where it sits: a text field in mono `text-xs`; a number with two 20px steppers that move
  it by one (the browser's spinner hidden); a Bool as a switch, its track `line-strong` and `accent`
  when on, with `true`/`false` beside it; a date or date and time as the native picker with a faint
  `UTC` after it. A press inside the box edits and never drags the card;
- a block that names another (Get Variable, Get Configuration) shows the name it points at, or
  `Select a variable` while it points nowhere.

A loop's blocks carry their pass in the header, before the status: `3/10`, mono `text-2xs`,
`ink-dim`, tabular figures on `bg-control`. Collect's verdict is what it gathered, `10 items`.

Handles are `flow-handle` bars, 6×18, half outside the edge, a 20px target around them. Wires are
2px `wire`, orthogonal, with 10px rounded corners. A wire pointed at shows a round remove button at
its middle (`bg-panel`, `border-line-strong`, `danger` on hover, the same size at any zoom); a
right click offers `Delete connection`; a wire's end dragged off its input and dropped on empty
canvas comes off. Values are never written on a card, but for a Data block's last output: after a
run its output row shows what it sent, one line of mono `ink-faint`, truncated. Otherwise the
selected card's Input and Output panel,
8px under it at its width, shows the packets as a JSON tree in the syntax colours, and its pin
keeps it open after the card is deselected. On the Input side an entry that reads a path shows the
value it read, a faint `from Create Order · body.order_no` line, and a `Whole response` toggle for
the packet it came from; the side panel's Last run lists a firing's inputs with the same rendering.
The panel clips its corners, so its tabs and its pin draw their focus ring inward, inside their own
padding, as a toolbar pill's buttons do. Its tree scrolls inside the panel, at most 288px. The panel
hangs under its card at that full size whatever room is left: it never covers the card and never
shrinks to fit above the floating toolbar and the run drawer, it runs on under them and the reader
pans to the rest. Selecting a card pans the canvas just enough to leave the card and 160px of panel
clear (scaled by the zoom). A packet's tree is text a reader takes away, so it
asks for selection the page otherwise withholds, there, in Last run and in the drawer: a drag
selects keys and values across rows and never pans the canvas or moves the card, a double-click
takes one whole value inside its quotes, and only the caret is a button: the rest of an object's
row folds on a click that selected nothing. On the Output side a field shows a quiet `Use` button
on hover, which offers the request blocks after this one and wires the field to a new variable.
Anything else is edited in the side panel's Config tab, where a request variable switches between
`Value` and `From input` with a two-button switch in the chrome tier. A setting a block may leave
unset, as whether its scripts update the environment, is a checkbox with a faint `text-2xs` line
after it naming where its value comes from (`On, from the flow`, `Off, from the workspace`,
`On, Postman's default`, or `set on this block`), and a quiet `Inherit` button while the block has
its own value. The flow's settings panel holds the layer above it as a select, `This flow`, whose
empty choice reads what it inherits (`On, Postman's default`) rather than a bare `Default`. Under
it the workspace's layer is one read-only line, `Workspace default: Off`, ending in a `text-accent`
`Change in Settings` that opens Settings on Flows: a value is edited in one place.

What a request's scripts set in the environment shows on the side panel's Last run tab as a small
table, never as one sentence of `key=value` pairs: a `text-xs` prose heading naming where it went
(`Saved to QC.environment.yaml`) or, in the warn tone with its glyph, why it did not (`Not saved:
scripts may not update the environment (from the flow)`), then rows of the density's `h-row` in a
`border-line` frame with `Variable`, `Before` when the earlier value is known, and `Value` columns.
Names are mono `text-ink`, the earlier value `text-ink-faint` and the new one full ink; an empty
value reads a muted `empty` in the prose font and a variable the file did not have `not set`. A
value keeps to one line with an ellipsis, carries its whole self in the tooltip and copies on a
click, turning `text-ok` for a moment.

The path picker opens at the input a wire was dropped on, or at a chip pressed: a popover surface
titled `Select from <block>`, a filter, the source port's last output as rows of the JSON tree
(the picked row in `bg-selected`), the path field with its completions, the variable's name with
the request's unset `{{variables}}` as quick picks, and Cancel and `Use` (primary). Before the
source has run it shows the path field alone with a line saying to run first. Escape takes back the
wire and the variable the drop made.

State never tints a card, its header included. The status words carry it (`status_tone` for an
HTTP code, `ok` for a done node, `danger` for a failure, `accent` for running, `ink-faint` for
waiting and never ran); the border turns 2px `accent` when selected and `danger` when failed, and a
node a run never reached fades to 42% below its header, its title kept readable in `ink-dim`. A
skipped node, on a branch the run did not take, fades the same way and its header reads `skipped`
in `ink-faint`; its tooltip names the branch (`Skipped: If
did not take Else`). Lineage lights wires and handles in `accent` and nothing else.

**+ Block** opens the palette as groups of tiles, Requests, Logic, Looping, Data, Output,
Messaging and Callbacks: a tile is a control-sized `bg-control` square holding the block's glyph in its
group's colour, then its title in `text-xs` and its one-line blurb in `text-2xs` `ink-faint`
(`Wait, then pass the packet on`). A filter matches the blurb as well as the title. The glyph comes
from the descriptor's `glyph`, a closed set the page maps to Phosphor marks (`arrows-split`,
`brackets-curly`, `code`, `timer`, `git-merge`, `repeat`, `list-numbers`, `tray-arrow-down`, and
for Data `text-aa`, `toggle-left`, `hash`, `empty`, `path`, `clock`, `calendar-blank`,
`calendar-dots`, `brackets-square`, `brackets-round`, `arrow-square-in`, `arrow-square-out`,
`textbox`, `sliders-horizontal`); a kind with none takes its group's. Data lists its blocks in
Postman's order, String first and Get Configuration last. The palette lists only the blocks the
engine runs today, and a group with none is left out.

The Input and Output panel of a block that fired more than once, a loop's, has a pass picker in its
tab row: two mini buttons around `3 of 10`. A step moves the replay to that firing, so the canvas,
the panel and every other card show the run as it was then. The run drawer's log folds a loop's
rows under one line per pass (`⌄ For  pass 3/10  4 rows`), closed unless it holds the picked row,
and the timeline draws a node's loop firings as one bar from the first pass's start to the last
one's end, with a tick where each pass began.

A flow being built is not a flow that went wrong, so what keeps it from running never takes a bar
over the canvas. A required input nothing feeds turns its handle and label `warn`, with the
sentence as their tooltip (`Connect a list to run this block`), and the card's header carries a
`warning-fill` mark beside the title. The header's `N problems` tag is `warn`, never `danger`, and
a button: it opens a popover listing each problem as the block's title over its sentence, and a
row selects that block, pans to it and opens its side panel on Config, where the problem is a
`warn` line under the field it is about (or at the top when it is about an input). Run with a
problem left sends nothing: the same popover opens over Run, headed `Fix 1 problem to run`, and
the first block is shown. Only a flow the engine cannot read at all is a `danger` tag
(`does not compile`) and a banner. A run of
an earlier version of the flow says so in a `warn` tag beside the run picker, `Earlier version`,
its tooltip the whole sentence; the canvas keeps the nodes the file no longer has dashed, and a
closed drawer says nothing.

The rail, the minimap, the toolbar and the run drawer float over the canvas, and the canvas treats
the room they take as an inset: Fit places the flow in what is left, shrinking to no less than 80%,
where a card's `text-2xs` still reads; a larger flow runs off the far edge and Fit pans to its
start card. Selecting a card, or opening the side panel or the drawer while one is selected, pans
just far enough to show it, its toolbar and its Input and Output panel clear of them; with nothing
selected the card the shown run is at, the one running or the one that failed, is panned clear the
same way until the view is moved by hand. The drawer opens at the larger of 220px and
30% of the tab and keeps the height it is dragged to; a log shorter than the drawer leaves room for
the picked row's firing, or for how the run ended, beside it.

## Saying something went wrong

Four things, and they are not interchangeable.

| Shape                | Component                               | For                                                                       |
| -------------------- | --------------------------------------- | ------------------------------------------------------------------------- |
| a strip above a pane | `Banner` in `controls.rs`               | this pane is usable but something is off: a stale file, a run that failed |
| an alert in a corner | `Alert` in `controls.rs`                | no pane of its own: the engine's state, the tree, the palette, a file     |
| the pane's content   | `ResponseFailure` in `response_pane.rs` | there is nothing to show, and why there is nothing is the information     |
| one faint line       | a local hint                            | there is nothing to show and that is unremarkable: no cookies, no tests   |

`Banner` is `border-{tone}/40 bg-{tone}/10`, chrome tier, `px-gutter py-1.5`, and two tones, both
wearing the `WarningIcon`. `ok` and `neutral` still do not warrant a bar, and neither does good
news: there was an `info` tone for one release, for the updater's "a new version is available", and
decision 55 moved that into the title bar and deleted the tone. A bar is the shape this app uses
for a problem, so a tone whose job was to say nothing is wrong was a tone arguing with its own
component. It takes either a `detail` beside the message — monospace and truncated, so an id or a
path — or `details` below it, one prose line each, which is what a `PremanError` carries. It exists
because four panes wanted it and three had already written their own with three different class
strings.

**A fact that is not a problem goes in the chrome, not in a bar.** The update chip (`UpdateChip` in
`update.rs`) is
the one case and the pattern for the next: a chrome-tier control at the trailing end of the title
bar, borrowing the workspace picker's geometry exactly — `h-control rounded-sm px-1.5 text-xs` — so
the row reads as one strip rather than as a strip with a notice bolted onto it. It is the only
accent in that row, and it is the thing you came to press, so it is not an exception to the rule
below. The phase it cannot act in is a `<span>` and not a disabled button, for the reason a field's
lead is: a disabled button emits no pointer events, so its tooltip never opens.

Two things about it generalise. It goes **before** the row's permanent controls, never after: a
transient that arrives last widens the trailing group leftwards and shifts everything that was
already there, while one that arrives first grows into the empty run and shifts nothing. And it
carries its **own** glyph — `icons.rs` is the audit precisely so that the second control to want
a download arrow has to answer why it is not the first one.

The MCP chip (`McpChip` in `mcp_chip.rs`) is the second, in the status bar: the same geometry at
the status bar's `text-2xs`, before the console toggle. Its state is a `size-1.5` dot, one hue at
three strengths — an outline in `glyph` while idle, `ok/50` for agents seen lately, full `ok`
while a call runs — and `danger` only when the server stopped. It has no accent: it reports, and
the thing to press is wherever it leads. The sidebar's sections (`sidebar_sections.rs`) fold under
`h-tab` headers in `text-xs` `ink-dim`, sentence case, with no counts; Collections keeps at least
30% of the height and the sections below it are as tall as their rows. A chosen environment is
said by its check alone, never a fill: the tree's selection is the sidebar's one filled row. The
Agents section steps its levels as the tree does, 12px each, and a call row names its tool in the
monospace face with no verb before it; a refused call says `failed` in `danger` where its duration
would be, and its request counts the failures after its calls, so red is on the word and never the
row. The robot mark on a tree row is `MARK_SIZE` in `glyph`, `ok` while the agent's run is in
flight, in a column of its own before the git mark. A request an agent drafted and no file holds
yet (record 100) is told apart by its name in `ink-dim` italic, not by a badge, and not in
`ink-faint`, which is the colour of a row the app cannot send: a draft can be sent. The row is a
place the request will go, and its menu says how it gets there.

The Flows section (`sidebar_flows.rs`) is a tree on the Collections tree's terms: rows `h-row`,
12px a level, the `7ch` lead column holding a folder's caret and folder glyph or a flow's mark,
folder names `font-medium`. It is not virtualized, as no section below Collections is. A rename
happens in the row: F2, a double-click or Rename puts a `bg-control` field with an accent border in
place of the name, at the row's height, so nothing below moves; Enter or leaving the field renames,
Escape keeps the name. A name another flow or folder there has is refused under the row in `danger`
`text-2xs`, the field still open with what was typed. The flow's title in its header renames the same
way, the field at the title's own size. A dragged row carries the sidebar's drag pill; the folder it
would land in, or the whole list for the top, wears the Collections tree's inside-drop ring, and
nothing wears it where the row cannot go. Move to… lists the same places in a second menu, named
from `Flows` down (`Flows / Archive`), and leaves out the row's own place and anything inside it.
Deleting a folder asks first and names what it holds.

`details` is capped at eight lines and scrolls past that, with the count said beside the message
once there is more than the box shows. It is the box that is bounded and never the list: those lines
come the whole way from the engine's `PremanError`, the CLI prints all of them, and a window that drops
the last fourteen is worse than the terminal. `danger` carries a copy button before its action for
the same reason — being able to paste every line is what makes capping the visible ones honest — and
`warn` and `info` do not, because nothing either says is a bug report. The height and the count are
two spellings of one number — `max-h-32` in `BANNER_DETAILS` and `BANNER_VISIBLE_DETAILS` in
`controls.rs` — and change together; Electron had a test holding them to agreeing, and the page has
not ported it.

A banner takes one optional action as `children`, to the right of the copy button.
`request_editor.rs`'s `ConflictBanner` is the one remaining bar of its own, because it offers two
answers to a question rather than one action, and it arrives inside the same `BannerPresence` as
every other banner, so it at least arrives and leaves the same way.

**Say it where it went wrong; float only what has nowhere to say it** (decision 97). A request's
failure is a banner in its editor (`fail_on` records the request; `#request-failure-banner`), a
setting's is a banner above its view (`ViewFailure`). What is left — the engine's state (a host
that stopped, with Reopen and no close; a degraded watcher), a refused duplicate, rename, move or
delete in the tree, a workspace the palette could not open, a file that would not open — has no
pane, and as a bar under the title bar it pushed the whole workspace down
by its own height. It floats instead, in the `#alerts` stack (`ALERT_STACK` in `shell.rs`) in the
bottom-right corner, a gutter in from the editor's pane (the island gap added under Islands), and
the stack lets clicks through around it. A request's failure floats there too while its editor is
off screen, and goes back to the editor when the editor comes back. Settings → Appearance → Alerts
can move the stack to the top right (`alertPosition`); there it hangs a gutter below the editor's
header, the row marked `data-alert-anchor`, so it never covers the tabs, the environment picker,
Send or Save, and `NoticeEdge` makes it drop in from above instead of rising. An `Alert` is the
banner's content on the alert rung: the same glyph, message, `details` and copy button, on a
popover's `border-line-strong` edge and `--color-alert-{tone}`, the panel mixed toward the tone,
because a translucent wash over the response body would let the body show through. Its whole text
scrolls past `max-h-48` (`ALERT_BODY`), one scroll and not the banner's details box nested in a
second. A path in it wraps between its segments. It closes with its close button or Escape inside
it, never on a timer, because a problem the reader did not see is a problem twice.

A failure that fills a pane is centred in `max-w-lg`: a 24px mark, the headline with its status tag
beside it, one line of guidance, then the server's own words verbatim in a
`rounded-sm border-danger/30 bg-danger/10` block, with any `PremanError` details inside that same
block below a hairline rather than floating under it. The block's own text stays left-aligned — it
is parsed character by character, not read. When the pane is shorter than the failure, the block is what gives:
it shrinks to the room left under the guidance and scrolls inside, so the headline stays in view and
the block's bottom edge says there is more, where a pane that scrolled as a whole was simply cut off.

Centre it with `m-auto` on the child, never `items-center` on the scroll container. A
cross-axis-centred flex child in `overflow-auto` has a top that cannot be scrolled back to, so a
failure with its trailers open would lose its own headline. Auto margins absorb free space when
there is some and collapse to zero when there is not, which is the same composition without the
trap. The block is `select-text`, which is one of
three deliberate exceptions to the app-wide `select-none` in `app.css` — the others being
`CommandPane`'s command and the response Headers rows — and all three are exceptions for the same
reason: a string the reader wants in their clipboard. The console drawer is selectable for the same
reason: a call's target, its metadata, headers and bodies, and every log line. A text that can be
selected is never inside a `<button>`, where a drag selects nothing, so the console opens a request
from an `Open request` icon at the end of the call row, as History does, and the caret alone
expands it. A body that "Show all" may be hiding also takes a copy button, because a selection can
only reach the lines on screen. The highlight everywhere outside the editor is
`--color-match-active`, the fill the editor already draws its selection in. Trailers go in a collapsed native `<details>` — most of what a server
attaches to a rejection is `date` and `content-type`, and five rows of that bury the one line that
matters. No illustration — at these sizes a drawing pushes the informative line below the fold, and
it would be the same drawing for every failure.

## Statuses wear one tag

`status_tag()` in `controls.rs` paints every response status, both transports, in both the response
summary and the failure block: `rounded-sm px-1.5 py-px font-mono text-2xs` over
`tone_tag_class(status_tone(…))`.

The tone is graded, and the grading is not ours: `status_tone` in `model/response.rs` maps each gRPC code name through the
canonical `google/rpc/code.proto` HTTP equivalent, so everything that is a 4xx reads `warn` and
everything that is a 5xx reads `danger`. `NOT_FOUND` and `404` are therefore the same colour,
because they are the same event. A code name this build does not know reads `danger`, since an
unrecognised status is no evidence that the caller can fix it.

The filled pairs are audited like every other: `ok` 8.14:1, `warn` 9.04:1, `danger` 6.35:1 on their
own `/10` tint over `--color-panel`, and `neutral` 8.00:1 on `--color-control` — a grey tint on a
grey surface is a smudge, not a tag.

What the tag grades is the status. What surrounds it does not: the mark and the report block in
`ResponseFailure` stay `danger` whatever the code, because that pane only renders when nothing came
back, so its tone is a constant and carries no information.

`tone_tag()` is the same tag for a fact that is not a response status, given its tone directly. Its
one user is a proto's health in the Protos overlay (`protos_pane.rs`): `2 methods` in `ok`,
`failed · 5:13` in `danger` (`failed · common.proto:5:13` when the line is in an import), `missing`
in `danger`. A row with no answer yet says `checking…` as faint text, not as a tag: a grey tag
would claim a state the engine has not reported. "Used by N" stays faint text beside it, because a
proto no request reads is not a problem.

The row is a disclosure: the caret and path are one button with `aria-expanded`, and its body is a
`border-b` block under the row, not a popover, so several protos can be compared open. The body
holds the failure in the same `rounded-sm border-danger/30 bg-danger/10` `select-text` block the
response pane uses, with the location on its own line under the message, then the requests that
read the proto as plain hover rows that open the request and close the overlay, then the import
roots in order, the bundled one named `(bundled google protos)` rather than by its cache path. The
failure block and the root list are `select-text` for the reason the three exceptions above are:
a path or a message the reader wants in their clipboard.

## The sidebar column invariant

`sidebar.rs` draws every row as the same three columns, and the invariant is that **every name
starts at the same x**, whatever kind of node it is.

| Name                 | Value | What it is                                                               |
| -------------------- | ----- | ------------------------------------------------------------------------ |
| `INDENT_PX`          | 12    | one level of nesting                                                     |
| the lead column      | `7ch` | one right-aligned column: caret + folder for a group, verb for a request |
| the git column       | 10px  | the unsaved mark or the git letter, on the far right                     |
| `DROP_LINE_INSET_PX` | 16    | where a drop indicator starts, so it does not span the lead column       |

`INDENT_PX` and `DROP_LINE_INSET_PX` are constants in `sidebar.rs`; the two column widths are
literals on the row's spans there.

The lead column is **one** column, right-aligned. It was two — a caret column then a verb column —
and that is bug four: a group's caret sat a full `DELETE` width from its own folder icon. Its width
is the longest verb, `OPTIONS`, in `ch` of the label's monospace face, so it follows density and
the mono font and never leaves blank tree to the left of the widest label. Anything
that adds a per-row affordance goes inside the existing column or the invariant is gone. The
unsaved mark below is the case in point: it had nowhere else to go, so it took over the same
git column the git letter already used, rather than opening a fourth column.

### Two facts, one shape, one column

A node can be unsaved (edits sit in this tab, not yet written to disk) and modified in git (the
file on disk differs from the last commit) independently, and the app has always had one glyph
each for them: the accent-filled `size-1.5` disc — the same shape `tab_strip.rs`'s close button
uses for a dirty tab — and the single letter `GitDecoration::mark` in `model/git.rs` gives
(`M`/`A`/`D`/`R`/`U`/`!`/`•`), in a status colour. Plan 016 made that pairing consistent everywhere
a node can show one:

- **The filled accent disc always means "unsaved work of mine, right now."** Nowhere else uses
  that shape for anything else, so seeing it never requires reading a tooltip to know it means
  "you have not saved this."
- **The sidebar's git column shows at most one glyph, and unsaved outranks git.** A row
  with unsaved edits shows the disc, not the letter, even if the file is also modified in git —
  the row in `sidebar.rs` draws the disc first and only falls back to the letter once a tab has
  nothing unsaved. The `title` on that slot still names both facts when both are true
  (`"Unsaved changes · Modified in git"`), because outranking a fact in the glyph is not the same
  as hiding it.
- **The script-phase rail does not spend the disc on "this phase has code."** That fact is shown
  by the label's own ink brightness (`text-ink` once `slot.code` is non-empty, `text-ink-dim`
  otherwise) instead, freeing the disc for the fact that actually needs it: a phase with an
  uncommitted edit shows the disc next to its label, same shape, same meaning as the sidebar and
  the tab strip.

Two vocabularies now separate cleanly, and the plan is explicit that they must not swap: **unsaved**
describes this tab's drafts, is scoped to the running session, and clears the moment `Cmd+S` writes
the file; **git status** describes this file against the repository, is scoped to the working tree,
and clears the moment the change is committed. `M`/`A`/`D`/`R`/`U`/`!` keep their meaning exactly as
before — decision 16 changes what shares a column with them, not what they mean.

## Rust is the source

For anything configurable, `preman-appearance` holds the value and CSS receives it. Electron's
renderer once kept a CSS copy and a TypeScript copy of some tokens, with a warning that changing one
side silently broke the other; that mirror went before the port and did not come back.

| Value                     | Owned by                                       | Written to CSS by                              |
| ------------------------- | ---------------------------------------------- | ---------------------------------------------- |
| the ten density tokens    | `density.rs`                                   | `style.rs`, from `apply::density_declarations` |
| 21 colours, 36 syntax     | `themes/` (generated by `cargo xtask codegen`) | `style.rs`, from `apply::theme_declarations`   |
| `--editor-font-size`      | `Preferences` in `preferences.rs`              | `style.rs`, from `apply::font_declarations`    |
| `--font-user-{mono,sans}` | `Preferences`                                  | `style.rs`, from `apply::font_declarations`    |

The shell reads the same preferences before the page exists: `apps/desktop/src/window.rs` paints the
window's background in the theme's colour and hands the page its boot preferences, so the first
frame is already the right theme and density.

`app.css` still declares all of them, and what it declares is what `default` and `preman-dark` say.
It is a fallback and a reading aid, not a second source. Electron had a test asserting the two
agree; the port has not carried it over, so change both in one commit.

Two things are still literals, because neither is configurable:

| CSS token        | Rust                                                       | Read by                      |
| ---------------- | ---------------------------------------------------------- | ---------------------------- |
| `--z-index-drag` | none: the drag preview wears the `z-drag` class            | the drag preview             |
| —                | `TITLE_BAR_GUTTER_PX = 76` in `apps/desktop/src/window.rs` | the title bar's left padding |

`TITLE_BAR_GUTTER_PX` has no CSS token at all: it is the horizontal room the traffic lights need,
which does not change with density, and only one element depends on it. The shell sends it with the
boot preferences on macOS and sends `0` elsewhere, where the window has no traffic lights.

One consequence is worth stating plainly, because it is the rule the block in `app.css` depends on:
that block is `@theme` and **not** `@theme inline`. `inline` substitutes the literal at build time
and leaves nothing on `:root` for `style.rs` to override, which would silently disable every
preference at once.

## Motion

The app moves, and the "nothing else moves" bullet that used to sit in the next section is gone.
Decision 26 is the reversal and the why; this is which token to reach for.

| Token           | Value                             | For                                                         |
| --------------- | --------------------------------- | ----------------------------------------------------------- |
| `--ease-out`    | `cubic-bezier(0.23, 1, 0.32, 1)`  | anything entering or leaving — which is nearly everything   |
| `--ease-in-out` | `cubic-bezier(0.77, 0, 0.175, 1)` | something moving while it stays on screen                   |
| `--ease-drawer` | `cubic-bezier(0.32, 0.72, 0, 1)`  | a panel                                                     |
| `--ease-in`     | Tailwind's default                | **never.** It starts slow, delaying the frame being watched |

`--ease-out` and `--ease-in-out` are retunes of Tailwind's own keys, for the same reason density is
retuned in place: a class that names Tailwind's own ease picks ours up without being patched. `--ease-in`
is left alone precisely so that a stray `ease-in` in a diff is visibly not one of ours.

Durations are named for the surface, not the number, and none exceeds 200ms: `--duration-press`
120ms, `--duration-tooltip` 125ms, `--duration-menu` 150ms, `--duration-glyph` 120ms,
`--duration-panel` 180ms, `--duration-modal` 200ms. Reach for the name; a `duration-150` at the
point of pain is how one answer becomes three.

What actually animates:

- **Floating surfaces, on enter only.** `.surface-enter`, `.modal-enter` and `.scrim-enter` in
  `app.css`'s `@layer components` fade and scale from the corner nearest what opened them (`popover.rs` sets
  the origin), with
  `@starting-style` and no script. There is no exit animation on a floating surface — see
  decision 26 for why one is worse than none.
- **Controls, on hover and press.** Colour transitions everywhere, plus `active:scale-[0.97]` on
  buttons and icon buttons. Never on a text field, and never on a disabled control.
- **The in-flight request.** `.inflight-bar` sweeps the top of the response pane; `.body-enter`
  fades a response body in once. That sweep is now also the indeterminate half of `Progress` in `controls.rs`,
  at `--inflight-thickness: 4px` instead of the 2px an edge hairline wants. The thickness is a
  variable rather than a second rule: a copy of the keyframe at another height would be a copy.
- **A migration's progress bar.** `Progress`, in `MigratePane` and nowhere else. The
  determinate fill is `scaleX` from `origin-left` at `--duration-panel`, never an animated `width` —
  see the paragraph below, which this would otherwise be the exception to.
- **A workspace that is opening.** `.skeleton-block` pulses the placeholder bars `skeleton_block` in
  `controls.rs` fills the sidebar and the editor with. Opacity only, and no `transform`: a skeleton is a promise
  about where things will be, and a bar that also slides breaks that promise once a second. It only
  appears at all after 150ms of waiting (`SKELETON_DELAY_MS` in `model/opening.rs`) — a workspace of a normal size opens inside that and paints
  no placeholder, which is the whole reason the delay is there. `docs/performance.md` gates both
  halves of that.
- **Three surfaces with real presence**, on the Web Animations API through `motion.rs`: the banner,
  the overlay-pane swap, and the title bar's update chip. A floating alert is the banner's presence
  with the travel toward its corner — 8px up from below at the bottom (`alert_rise_in`,
  `alert_sink_out`), 8px down from above at the top (`alert_drop_in`, `alert_lift_out`) —
  so it is the one floating surface with an exit, for the banner's reason: it leaves on its own
  while the reader is looking elsewhere, and a notice that vanishes in one frame reads as a
  glitch. The chip arrives on the banner's timing
  rather than restating the curve — it is the same gesture, a notice arriving. These run from
  script because each starts from a value read at that moment, so `app.css`'s reduced-motion block
  does not reach them and `motion.rs` restates it: a height, a transform and a layout snap, an
  opacity still fades.
- **The disclosure caret**, in the sidebar and the console drawer.
- **The active tab's underline**, which travels rather than blinking. `TabTrigger` in `controls.rs` owns
  the trigger and the underline for all four tab groups — the request editor's sections, its Edit/Preview
  switch, the response tabs, and Settings' MCP agent picker; reach for
  `TabTrigger`, never for a bottom border on a trigger, or the underline will look right and not
  move.
- **Disclosures that open by height**: the console's call detail, and the sidebar's Environments
  and Agents sections with the agent and request folds inside Agents. They share one gesture,
  `open_height` and `shut_height` in `motion.rs` at `DETAIL_MS`; the sidebar's go through
  `use_fold` in `fold.rs`, which animates only a toggle, never a fold that is open when it first
  renders. A section keeps its open shape until its rows have shut, so they fold inside it rather
  than past its border, and its list clips instead of scrolling while it moves. Collections does
  not animate its fold: the tree is virtualized and fills what the lower sections leave. These and
  the banner are the only exit animations.
- **Sidebar rows, on a folder toggle.** Each row is placed by `translateY` at `index * rowHeight`, so
  opening or closing a folder slides everything below it. The offset is absolute, which is why this
  never runs on a scroll. Position a row with `top` and the slide silently stops happening.
- **The sidebar itself, opening and shutting.** `flex-grow` on the sidebar and the pane beside it,
  at `--duration-panel` on `--ease-drawer`, animated by `slide_grow` in `motion.rs` while the
  sidebar carries `data-sliding`. The one width-ish animation in the app, and the only place
  allowed to tween a layout property — see the paragraph below and decision 34. It is armed only
  for the length of a toggle, never standing: the handle drags the same property, and a standing
  transition would put the pane 180ms behind the pointer. (`app.css` still carries Electron's
  `[data-panel][data-sliding]` rule; the page sets no `data-panel`, so the rule matches nothing.)

Everything on that list but the last two animates `opacity`, `transform` or colour, because decision
17's budgets are blocking-time medians and motion is mostly only affordable as compositor work. The
height disclosures are one exception and are allowed to be one: the console detail is inside a
drawer that carries no budget, the sidebar's folds tween one short list at a time on a click with
nothing else in flight, and a disclosure that opens by fading reads as a different gesture than one
that opens. The
sidebar is the other, and is the harder case, because a horizontally collapsing pane has no
transform that expresses it — translate it and it covers the editor, scale it and the text distorts,
and either way the editor beside it still has to hand the width back. What makes it affordable is
that it is bounded: one pane, 180ms, on a gesture with nothing else in flight. That is the test to
apply to the next one, and it is the test a progress fill fails, which is why `Progress` still uses
`scaleX`.

So `width`, `top` and `all` animate nowhere, and `flex-grow` animates in exactly one place. `top` is
load-bearing rather than a preference, since it is the one property that would turn the sidebar rows'
slide back off. Electron had a test that scanned for a layout tween; the page's
`tests/e2e/specs/motion.e2e.ts` drives the motions themselves instead — the sidebar slide, the
underline, the banner, and reduced motion for each — and nothing scans the class strings.

## What this system does not have

- **OS following.** There is no system-theme listener, no `prefers-color-scheme`, and no "System" entry in
  the picker. Light themes exist and are chosen; a request tool that repaints itself at sunset is a
  tool that changed under the user's hands mid-debug. This is the surviving half of the original
  dark-only rule, and decision 20 is where the other half was reversed.
- **A free UI scale.** Density is three presets, not a slider. Decision 21.
- **Themes read from disk.** The forty-three are bundled and static. Decision 20 says what a
  loadable theme would cost.
- **A spacing scale of its own.** Tailwind's default 4px scale is used as-is for padding and gaps.
  The named `--spacing-*` tokens above are ours and are heights rather than spacing, with one
  exception: `--spacing-gutter` (12px) is the shared inset of every pane, bar and dialog band, and
  it exists so that a rule drawn across two bands lines their content up. Reach for `px-gutter`
  when the padding is that inset and for the Tailwind scale when it is not — a gap between two
  fields is `gap-3`, not a second gutter. Unlike the heights it sits beside, the gutter does not
  move with density, nor with the window style; `app.css` says why, and so does the Islands section.
- **A component library boundary.** The controls are the page's own (`controls.rs`, `select.rs`,
  `menu.rs`, `popover.rs`), ported from the vendored shadcn components decision 9 chose with their
  class strings whole. There is no shared UI crate and there should not be one for a single
  consumer.
- **A general progress bar.** `Progress` is drawn in `MigratePane` and nowhere else, because
  a migration is the one operation here that is worth watching and can state a proportion at all.
  A collection run reports `12 of 41` as text in `RunnerPane`'s summary and should keep doing so:
  the run list beside it already _is_ the progress, and `--bail` leaves a bar parked at 30% with no
  way to say why. Reach for `Progress` when the wait is long, opaque, and has a denominator that
  cannot be revised; two of those three is a count.
- **A charting library.** `Sparkline` in `diagnostics_pane.rs` is drawn in Settings' Resources view and nowhere else.
  It is the second indicator, and the first one that is not a proportion — a CPU history has no
  denominator, which is the whole reason it is a separate primitive rather than a `Progress` whose
  total is revised every second. What keeps it affordable is that it never tweens: a fixed
  `viewBox`, `preserveAspectRatio="none"`, and one repaint per sample of a region the size of a
  table cell. It is `aria-hidden`, because the number beside it is the content and the line is the
  gloss. Decision 40 states the test a third indicator has to pass; no `d3`, `recharts` or `visx`
  is going to pass it, because the cost of a chart here was never the arithmetic.

  It also holds **no colour of its own, not even a default**. The stroke and the wash beneath it are
  both `currentColor`, so one `text-*` class on the element paints the pair, and the pane hands it
  the row's CPU band — `text-ink-dim` below a quarter of a core, then `text-warn` or `text-danger`
  through `tone_class()` in `model/response.rs` rather than through a second map. Idle is not
  green: a table of idle processes in `ok` is a wall of colour that says nothing. That is the whole answer to how a data
  visualisation follows forty-three themes: it never learns a value, exactly as the rest of the
  page never does. A component that takes a colour from its caller must not also carry one:
  a class string is a plain join and does not merge, so both classes survive onto the element and the
  stylesheet's declaration order silently picks the winner. Read that as the general rule and not
  as a note about one component, because the Resources table broke it a second time in the same
  change: a shared cell class held `text-ink-faint`, three of the five cells added a tier or a band
  on top, and every one of them shipped wearing two colours. It looked right, which is the danger —
  `ok` is simply declared after `ink-faint` in the generated sheet. A shared class holds shape, and
  each call site names its own tier. Two further rules are worth being
  explicit about, because a chart is where both get broken first. It is not the accent, which is a fill exactly once per pane and belongs to the thing
  you came there to press; a table of readings has nothing to press. And it is not the
  `--color-method-*` family, however tempting seven audited, mutually distinct hues are as per-process
  identity colours: those tokens are keyed by verb, `method_class()` is the one function allowed to
  read them, and a green row that means "this process" in a tool where green means `GET` is a worse
  failure than a monochrome table. The bands say _how big_, not _how bad_, and the legend under the
  table says so in words — colour on a monitor that nobody explained is read as an alarm.

- **Motion on the command palette, or on the open-request strip.** The palette is a 100+/day keyboard
  action and animates never, permanently. Animating the strip would mean a layout
  animation on the interaction the 16ms budget is named after. Decision 26, as amended by plan 019, says what each
  costs; the tab _underline_ moves, and that is a different control from the strip.

## Changing this system

Adding a token is cheap. Adding a _tier_ is not: the tier list above is short so that "which one"
is answerable without reading the call site, and a third height makes every existing answer a
judgement call again.

If a change retunes density app-wide, or reverses a stance recorded in `docs/decisions/`, it is an
ADR, not an edit to this file. This file records what the system currently is; the ADRs record what
it cost to get there.
