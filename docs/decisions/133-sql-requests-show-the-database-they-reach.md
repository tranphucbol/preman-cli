# 133: SQL requests show the database they reach, and Format refuses rather than change a query

Status: Proposed

## Decision

A SQL request shows which database it reaches: the product's logo and name, read by the engine in
the active environment. Its query can be formatted, and Format leaves the text alone rather than
change what runs. Plan 039 has the phases.

- **The engine reads the target.** `EngineCall::SqlTarget` resolves the request's connection
  name and then the connection's url in the active environment, with the layers a run uses, and
  answers the product, the masked url and every `{{token}}` it went through. The page never
  resolves a variable. A `{{db}}` connection therefore shows MySQL in QC and SQLite in local, and
  a token the environment does not set shows `Not set`.
- **The scheme names the product; a run corrects it.** `mysql://`, `mariadb://`, `tidb://`,
  `postgres://` and `sqlite:` give five products. A TiDB reached through `mysql://` looks like
  MySQL until a run: then the server's own label (`TiDB v8.5.1`) wins for that connection and
  environment until the page reloads. It is not saved, because the next run can reach another
  server.
- **Logos are Simple Icons 16.36 in the product's colour, fitted per theme.** Five theme tokens,
  `--color-brand-*`, start at the Simple Icons hex and move toward the theme's ink in twentieths
  until they hold 3:1 on canvas, panel, control, hover and selected; the audit holds every theme
  to it. An unknown product draws the Database glyph in `ink-faint`. The model is TableCraft's
  decision 128.
- **The sidebar and the tab keep `SQL` unless asked.** Settings › Appearance › SQL requests show
  switches them to the logo. Only then does the page ask for every SQL request's product.
- **Format never changes what runs.** `sqlformat` lays the query out with keywords uppercased and
  two-space indents. Each `{{token}}` and each multi-line block comment goes in as a stand-in and
  comes back as written; afterwards the token stream is compared with the input's, keyword case
  aside, and any difference refuses with the text untouched. Words the formatter uppercased that
  are not keywords preman knows go back to how they were written. Dollar quotes, prefixed or
  escaped strings and hex numbers go in as stand-ins too, since the formatter splits them. The
  engine reads the dialect from the request's connection in the environment; with none named it
  reads standard SQL. TableCraft's decisions 042, 061 and 062 are the model.

## Rationale

A connection named `{{db}}` is the common case: one request runs against QC's MySQL and a local
SQLite. A chip that read the authored text could only say `SQL`, and one that resolved variables in
the page would need a second copy of the scope rules that a run uses — two copies is how they come
to disagree. Asking the engine costs one call when the connection or the environment changes.

The brand colour belongs to the product, not to the palette: MariaDB is a dark teal everywhere it
appears. Some of those colours vanish on a dark theme (`#003545` on `#0e1016` is 1.3:1), so they move
toward ink only as far as needed. Holding them apart from the verbs too would have pushed MySQL away
from its blue on half the themes; a logo is never next to a verb on the same row.

Format is the riskiest button in the editor: a formatter that misreads a dialect can join `--`
comments onto the next line or split `$$` bodies, and the user finds out when the query runs.
Refusing is cheaper than a half-format the user has to read through.

## Consequences

- The bar's chip changed from `MYSQL` in the SQL verb colour to the product's logo and name.
- Five theme tokens; `cargo xtask codegen` regenerates them and `app.css` carries preman-dark's.
- `sqlformat` (MIT or Apache-2.0) and its `winnow` and `unicode_categories` join the workspace.
- Logos are trademarks of their owners, and the README says so. A sixth product is a path, a
  colour, a scheme and a server prefix.
- Format has no settings; the aligned layout TableCraft offers is left out.
