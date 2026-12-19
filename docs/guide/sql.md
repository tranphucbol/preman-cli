# Querying a database

A SQL request runs one statement against MySQL, TiDB, Postgres or SQLite, from the desktop app or
with `preman run`, and its scripts and tests read the rows the way an HTTP request's read its body.
[Decision 131](../decisions/131-sql-requests-are-premans-own-kind.md) explains why it is built this
way.

<img src="../media/sql.gif" alt="Running a SQL request against SQLite and reading the rows it returned" width="900">

Postman has its own data requests, but it keeps their connection string inside each request and
fills `{{variables}}` into the SQL as text. preman's SQL request is its own kind, so Postman does
not open these files.

## Connections

A request names a connection; the connection lives once per workspace, in
`.postman/connections.yaml`:

```yaml
orders_db:
  url: "{{ordersDbUrl}}"
  label: Orders on QC
ledger:
  url: postgres://reader:{{ledgerPassword}}@ledger-qc.db.internal:5432/ledger?sslmode=verify-full
shop:
  url: sqlite:shop.db
```

The url's scheme picks the database:

| Scheme                           | Database                                        |
| -------------------------------- | ----------------------------------------------- |
| `mysql://`, `mariadb://`         | MySQL and MariaDB                               |
| `tidb://`                        | TiDB (`mysql://` works too; the server is read) |
| `postgres://`, `postgresql://`   | Postgres                                        |
| `sqlite:path`, `sqlite::memory:` | a SQLite file, relative to the workspace root   |

The url takes `{{variables}}` from the environment, so a password stays in a personal environment
and the file can be committed. preman never creates a SQLite file: a missing one is an error.

TLS comes from the url: `ssl-mode=DISABLED|REQUIRED|VERIFY_CA|VERIFY_IDENTITY` on MySQL and TiDB,
`sslmode=disable|prefer|require|verify-ca|verify-full` on Postgres. A private certificate authority
or a client certificate comes from the same `--ssl-*` options and `.postman/preman.yaml` as every
other request.

## A request

```yaml
$kind: sql-request
name: Orders By Merchant
connection: orders_db
query: |
  SELECT id, status, amount
  FROM {{table}}
  WHERE merchant_id = {{merchantId}}
  ORDER BY id
settings:
  rowLimit: 1000
  queryTimeoutMs: 30000
  mutationsEnabled: false
scripts:
  - type: test
    code: |
      pm.test("four orders", () => pm.expect(pm.response.json()).to.have.length(4));
```

`connection` may be a `{{variable}}` too, to point the same requests at another database per
environment.

| Setting            | Default | What it does                                                                |
| ------------------ | ------- | --------------------------------------------------------------------------- |
| `rowLimit`         | `1000`  | rows kept; a longer result is cut and says so. `0` keeps every row          |
| `queryTimeoutMs`   | `30000` | the server stops the statement after it. `0` waits for ever                 |
| `mutationsEnabled` | `false` | off, a statement that changes data is refused; on, it runs in a transaction |
| `schema`           | none    | Postgres only: the schema unqualified names resolve against                 |

One request runs one statement. A query with two is an error that names where each starts.

## Variables in a query

A `{{token}}` is never pasted into the SQL as text. Where it stands decides what it becomes:

| Where the token stands                                                 | What is sent                            |
| ---------------------------------------------------------------------- | --------------------------------------- |
| where a value goes: `WHERE id = {{id}}`                                | a bound parameter                       |
| where a name goes: after `FROM`, `JOIN`, `INTO`, `UPDATE`, or by a `.` | a quoted identifier: `` `orders` ``     |
| inside quotes you wrote: `` `{{column}}` ``                            | that identifier, escaped                |
| inside a string: `'%{{q}}%'`                                           | the whole string as one bound parameter |
| after `LIMIT` or `OFFSET`                                              | a bound whole number                    |
| in a comment                                                           | left alone                              |

So `WHERE note = {{note}}` is safe whatever the note holds, and `FROM {{table}}` names the table.
A name token that is empty is an error, and a dotted value such as `shop.orders` is quoted part by
part. `preman lint` warns when a token in the select list will be sent as a value, which shows the
same value on every row instead of naming a column.

## Writes

With `mutationsEnabled` off, preman asks the server for a read-only transaction (and on MySQL and
TiDB also refuses a statement that changes data before sending it), so an `UPDATE` exits `3` and
nothing changes.

With it on, the statement runs in a transaction, and what happens next depends on who ran it:

- in the app, **Run** shows the rows changed with **Commit** and **Roll back**; nothing is kept
  until you commit, and the transaction rolls back by itself after 60 seconds;
- `preman run` rolls back and says so, unless you pass `--commit`;
- a [flow](flows.md) rolls back;
- an agent's `run` and `send_tab` over [MCP](mcp.md) run read-only, whatever the request says.

## In the app

**New request** → **SQL** makes one. The bar shows the database the connection points at, the
connection name with the workspace's connections a click away, and **Run**. The tabs are **Query**
(the SQL, with variable autocomplete), **Scripts**, **Settings** and **YAML**.

### Which database

The bar names the product the request reaches, with its logo: MySQL, MariaDB, TiDB, Postgres or
SQLite. It is read in the active environment, so a connection named `{{db}}` shows the database
`db` points at there, and changes when you switch environments. The url's scheme names the product
until a run; after one, the server's own answer wins for that connection and environment until the
window reloads, so a TiDB reached through `mysql://` shows TiDB once it has run.

Hover or focus the chip to see each variable it went through and the url with its password hidden. A variable the
environment does not set shows **Not set**, and the card says which, for example
`{{db}} is not set in Staging`. The connection picker names each connection's product the same way.

The sidebar row and the tab keep **SQL**. To see the database's logo there instead, open **Settings
→ Appearance** and set **SQL requests show** to **Database logo**.

### Editing connections

The sidebar's **Connections** section lists `.postman/connections.yaml`. A row that does not
resolve in the active environment says so, for example `not set in QC`. Click a row to open the
connection in a tab, or `+` to make one; right-click for **Rename**, **Duplicate** and **Delete**.
The picker in a SQL request's bar shows where each connection reaches in the active environment,
a pencil on the current one to open it, and **+ New connection**.

A connection tab holds the url and the same url split into fields: host, port, user, password,
database, TLS, and for Postgres the schema. Edit either and the other follows. Paste a url into a
new connection to fill the fields, and pick the database to set its default port; SQLite takes one
file path, relative to the workspace root. Saving changes only that connection's lines in the
file.

**Test** connects once in the active environment with the same driver a run uses, asks for the
server's version and closes. It shows the server, the url it reached with the password hidden, and
the TLS version and whether the certificate was checked. A failure shows the server's message and
code, and names the variable behind the password or host when there is one, with a button to edit
it.

A password written into the url is allowed but warned about, because the file goes into git.
**Move to personal environment** writes it into the active personal environment as
`<name>Pw` (`ordersPw` for `orders_db`) and puts `{{ordersPw}}` in the url; with a shared
environment selected the button stays off.

**Used by** lists the requests that name the connection, directly or through a variable that
resolves to it in the active environment. Deleting a connection lists them first; they stop
running until they name another one. Renaming does not rewrite them.

### Format

**Format** in the toolbar over the query (`⇧⌥F` in the editor) lays the statement out: keywords in
capitals, one clause per line, two-space indents. It formats the selection when there is one, and
`⌘Z` undoes it in one step. It never changes what runs: every `{{variable}}` and every comment
comes back as written, and when the formatter cannot read the text, or its layout would change a
single token, it leaves the query as it is and says why.

The response's **Rows** tab is a grid: figures right-aligned, `NULL` set apart from an empty
string, a click on a cell shows its whole value, and the copy button copies the rows as
tab-separated text for a spreadsheet. A server error names its code and, when the server says,
the line of the query.

## From the terminal

```console
$ preman run "Orders By Merchant" -e local
shop/Orders By Merchant  →  SQL mysql
MySQL 8.4.13 at mysql://root:•••••@127.0.0.1:13306/shop

✓ OK 4 rows 33ms
id    status    amount     note        created_at
1001  paid      150000.00  NULL        2026-12-01
1002  paid       89000.50  gift wrap   2026-12-02
1003  refunded   42000.00  NULL        2026-12-03
1005  pending    12000.00  retry card  2026-12-04

✓ merchant 1207 has four orders
1 test · 1 passed
```

`--json` carries the columns and rows; `-v` prints the statement as sent and its bound values.

## Scripts and tests

| In a script                | Is                                                        |
| -------------------------- | --------------------------------------------------------- |
| `pm.response.json()`       | the rows, as objects keyed by column name                 |
| `pm.response.columns`      | `[{ name, type }]`                                        |
| `pm.response.rowsAffected` | rows a write changed, or `null` for a read                |
| `pm.response.truncated`    | whether `rowLimit` cut the result                         |
| `pm.response.transaction`  | `read-only`, `rolled-back`, `committed` or `open`         |
| `pm.request.body.raw`      | the query; a pre-request script that changes it runs that |

DECIMAL, dates and integers past 2^53 arrive as strings, so no digit is lost; JSON columns arrive
parsed; binary columns arrive as base64.

## Exit codes

| Code | When                                                                               |
| ---- | ---------------------------------------------------------------------------------- |
| `0`  | the statement ran, including a rollback or a cut result                            |
| `1`  | the request, the connections file or a token is wrong, before anything is sent     |
| `2`  | the server could not be reached, TLS failed, or the statement ran past its timeout |
| `3`  | the server refused the statement: a syntax error, a missing table, a refused write |
| `4`  | the statement ran and a `pm.test` failed                                           |
