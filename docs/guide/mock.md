# Mock server

`preman mock` answers HTTP calls with the examples saved beside your requests, and keeps every call
it receives, answered or not. The same port is a stand-in for an API your app calls and a receiver
for the webhooks a provider sends you. The desktop app runs the same listener from its **Mock
server** pane, and an agent can run it over [MCP](mcp.md). Every rule, header and token is in
[the reference](../reference.md#mock-server);
[decision 122](../decisions/122-one-local-listener-mocks-and-captures.md) explains why it is built
this way.

<img src="../media/mock.gif" alt="Starting the mock server, sending Login to it, and reading the call it kept in the Mock server pane" width="900">

## Examples are the routes

An example is the `.example.yaml` file Postman's Local View writes for a request, under the
request's `.resources` folder:

```text
postman/collections/admin/Login.request.yaml
postman/collections/admin/.resources/Login.resources/examples/Signed in.example.yaml
```

Its request's method and URL say which calls it answers, and its response is the answer. The URL's
origin is dropped, so `{{base_url}}/login` answers `POST /login` whatever `base_url` holds, and a
segment written `{{id}}` or `:id` matches any one segment. Make examples in Postman, write them by
hand, or let preman write one from a response (see [Saving an example](#saving-an-example)).

See what answers what before anything listens:

```sh
preman mock routes -e QC
```

```text
workspace /work/shop-api

routes
  POST   /login             admin/Login (http-request)           Signed in       200
  POST   /login             admin/Login (http-request)           Wrong password  401
  GET    /profile?tab=main  admin/Profile (http-request)         Main tab        200
  GET    /profile           admin/Side Login (http-request)      Side            200
  GET    /profile           admin/Callback Login (http-request)  Callback        200

conflict  GET /profile
  admin/Side Login (http-request)      Side
  admin/Callback Login (http-request)  Callback
```

A conflict is two requests whose examples answer the same call. preman never picks one: such a call
gets a `500` naming both until it sends `x-mock-response-name`. Within one request, the first example
by `order` answers, and `x-mock-response-name: Wrong password` or `x-mock-response-code: 401` picks
another, as in Postman.

## Running it

```sh
preman mock -e QC --port 4010
```

```text
listening on http://127.0.0.1:4010 (5 routes, 1 conflict)
18:41:10  POST   /login     200  Login › Signed in
18:41:12  GET    /profile   500  ambiguous: admin/Side Login (http-request), admin/Callback Login (http-request)
18:41:15  DELETE /login     404  no route
```

Without `--port` the system picks a free port. A selector, `preman mock admin/Login`, limits the
routes to those requests' examples. Editing a request, an example or the environment reloads the
routes while it runs. Ctrl-C stops it.

Every answer says what made it in `x-preman-mock`: `example`, `no-match`, `ambiguous` and so on. An
example's answer also names its file in `x-preman-mock-route`. A call no example answers gets a
`404` whose body lists the routes it nearly hit, the same path with another method or another case,
so a typo is quick to find. `--unmatched 200` answers those calls with a `200` instead, for a
webhook sender that retries anything else.

An example can echo the call: `{{$body 'orderId'}}`, `{{$queryParams 'page'}}`,
`{{$headers 'x-request-id'}}`, `{{id}}` for the segment a `{{id}}` route segment matched, and
Postman's dynamic variables such as `{{$randomUUID}}`, new on every answer.
`x-preman-mock-delay: 2000` holds one answer for two seconds, to see how the app copes with a slow
API.

It listens on `127.0.0.1` and answers only calls addressed to `localhost` or `127.0.0.1`; a page
that rebinds a name of its own to your machine gets `421`. `--host 0.0.0.0` opens it to the network.

## Receiving webhooks

Point the provider at the listener. A tool that forwards to localhost needs nothing more:

```sh
stripe listen --forward-to localhost:4010/hooks/stripe
gh webhook forward --repo=owner/repo --events=push --url=http://localhost:4010/hooks/github
```

A tunnel from the internet has to send `Host: localhost`, or the call is refused with `421`:

```sh
ngrok http 4010 --host-header=rewrite
cloudflared tunnel --url http://127.0.0.1:4010 --http-host-header localhost
```

A webhook needs no example to be caught: it is kept, and answered `404`, or what `--unmatched`
says. Then:

```sh
preman mock calls
preman mock calls 7
preman mock calls 7 --as-command
```

`mock calls` lists the calls kept for this workspace, and `--follow` keeps printing new ones. With an
id it prints that call whole: its headers, its body and the answer it got. `--as-command` prints the
`curl` that sends it again, so a webhook can be replayed at your app as often as you need. The calls
are kept in the app's [History](history.md) file, the newest 1000 per workspace;
`PREMAN_HISTORY=off` keeps them only while the mock runs.

## Asserting a call arrived

A test can ask the listener what it received, with no sleep. `/__preman/calls` lists the calls,
and with `wait` it holds the answer until one arrives. A post-response script of a request that
makes your service send a webhook:

```js
pm.sendRequest(`${pm.environment.get("mock_url")}/__preman/calls?path=/hooks/payment&wait=5000`, (error, res) => {
  pm.test("the payment webhook arrived", () => {
    pm.expect(res.json().calls).to.have.length(1);
  });
});
```

`DELETE /__preman/calls` empties the list between tests. Only calls from this machine reach these
paths.

## In the desktop app

The sidebar's **Mocks** section shows whether the workspace's example mock, its **Examples** row, is
listening, and where. Click it, or choose **Mock server** in the command palette, to open the pane;
**Start mock server** in the palette starts it at once. The [code mocks](#code-mocks) are listed
under it.

- **Start** listens on the **Port** and **Address** under the header, with the environment chosen in
  the window. An empty port lets the system pick. The app remembers the port for the workspace and
  asks for it again next time; if another program took it, the mock moves to a free port and says
  so. A port you type that is busy fails, with **Pick a free port** to try again.
- **Calls** lists what arrived, newest first, with **All**, **Matched** and **No route** to narrow
  it and a filter on the path. Select a call to read its request and the response it got.
- **Copy as curl** copies the command that sends the call again. **Open as request** opens it as a
  draft request in a tab, in the folder of the request that answered it, to edit and send; it is not
  saved into the collection until you save it.
- **Routes** shows the route table, the conflicts above it, and the address of the journal.

The mock keeps running while you switch to another workspace. Closing the workspace or quitting the
app stops it; if the workspace's engine stops, the mock stops with it and the pane says so.

## Saving an example

From a response: send a request in the app and click **Save as example** beside the response, or
from the terminal:

```sh
preman run "admin/Login" -e QC --save-example "Signed in"
```

From a captured call: select it in the pane and click **Save as example**, then pick the request it
belongs to, a name and the status to answer with. A webhook that arrived with no route becomes the
example that answers the next one.

Either way preman writes a new file beside the request, never touches the request file, and puts
the new example after the others, so the request's default answer stays what it was. A name the
request's examples already use is refused, with a free one suggested. The running mock picks the new
example up at once.

## Code mocks

Postman 12 calls a mock written as a script a code mock: a small Node server in a folder under
`postman/mocks/`. preman runs the same folder, so a workspace's code mocks work in both apps
([decision 126](../decisions/126-code-mocks-run-postmans-scripts-in-the-sandbox.md)).

```text
postman/mocks/cart-api/config.yaml
postman/mocks/cart-api/default.js
postman/mocks/cart-api/slow.js
postman/mocks/cart-api/flaky.js
```

`config.yaml` names the mock and lists its scenarios; each scenario is a script, `default.js` for
the default one:

```yaml
name: Cart API
slug: cart-api
enableSession: true
scenarios:
  - name: default
    path: ./default.js
    default: true
  - name: slow
    path: ./slow.js
    conditions:
      latency:
        delay_ms: 300
  - name: flaky
    path: ./flaky.js
    conditions:
      error:
        status_code: 503
```

A script makes a server and answers each call, with `pm.state` to keep what it needs between calls.
A `// @endpoint METHOD /path` comment above a route lists it in the app and in `mock endpoints`:

```js
const http = require("http");

const server = http.createServer(async (req, res) => {
  const cart = (await pm.state.get("cart")) || [];
  // @endpoint POST /cart/items
  if (req.method === "POST" && req.url === "/cart/items") {
    cart.push(req.body);
    await pm.state.set("cart", cart);
    res.writeHead(201, { "content-type": "application/json" });
    return res.end(JSON.stringify({ items: cart.length }));
  }
  res.writeHead(404).end();
});

server.listen(process.env.PORT || 4500);
```

### Running one

```sh
preman mock list
preman mock endpoints cart-api
preman mock cart-api
```

```text
listening on http://127.0.0.1:4500 (code mock cart-api, scenario default, 3 endpoints)
10:42:29  POST   /cart/items  201  cart-api › default
          console  added tea
          state    pm.state set "cart" (shared)
10:42:31  POST   /cart/items  503  cart-api › flaky, error 503
```

A mock is named by its `slug`, its folder or its `name`. It listens on the port its `config.yaml`
gives, else the first free one from 4500; `--port` picks another, and `process.env.PORT` holds the
one it got. What the script writes with `console` and what it keeps in `pm.state` print under the
call that did it. Saving a script reloads it while it runs; a script that no longer loads leaves the
old one answering and says why.

A call picks its scenario with `x-mock-scenario: slow`, as in Postman. A call without it, or naming
a scenario the mock does not have, gets the default one; `--scenario slow` makes another the
default. The answer says which in `x-preman-mock-scenario`, and `x-preman-mock-unknown-scenario`
holds a name that was not found. preman applies a scenario's conditions before its script runs, the
way Postman does:

| Condition                              | What a call gets                                                                                     |
| -------------------------------------- | ---------------------------------------------------------------------------------------------------- |
| `latency: {delay_ms: 300}`             | The script's answer, 300 ms later.                                                                   |
| `error: {status_code: 503}`            | `503` with Postman's error body; the script does not run.                                            |
| `chaos: {failure_rate: 20}`            | One call in five, at random, fails with `status_code` (`500` unless given). `--seed` fixes the dice. |
| `rate_limit: {requests_per_minute: 5}` | `429` with `Retry-After` past five calls a minute, per scenario.                                     |

A script that throws answers `500` with `{"error": "Handler error", "message": …}`, as in Postman,
and the mock goes on answering. One that never answers gets `504` once nothing is left for it to
wait on, or after 30 seconds. A script that runs for 5 seconds without a pause, or grows past
64 MB, is stopped and answers `500`; the next call gets a fresh copy of the script,
with `pm.state` kept and its module's variables lost.

### pm.state

`pm.state` is Postman's: every method returns a promise. `get`, `set`, `delete`, `has`, `keys`,
`size`, `toObject`, `clear`, `reset`, `increment(key, by)`, `push(key, …values)` and
`addToSet(key, value)`. Values are JSON, at most 1 MB each and 16 MB per session.

preman keeps `pm.state` in the app's [History](history.md) file, per workspace, mock and session, so
a mock starts again where it stopped. It is never written into the workspace and never shared with
Postman, which keeps its own. `PREMAN_HISTORY=off` keeps it only while the mock runs.

```sh
preman mock state cart-api
preman mock state cart-api delete orders
preman mock state cart-api clear
```

With `enableSession: true`, a call that sends `x-mock-session: alice` gets its own copy of
`pm.state`; others share the `shared` one. `--session` picks the session `delete` and `clear` work
on.

### What preman runs

A script runs in preman's script sandbox, not in Node. It can `require` `http`, `url`,
`querystring`, `events`, `buffer`, `util`, `path`, `timers`, `assert` and the part of `crypto` a
mock needs (hashes, HMACs, random bytes and UUIDs), with or without `node:`, and the libraries a
request script can: `lodash`, `moment`, `uuid`, `chai`, `ajv` and the rest. `req.body` holds the
call's body already read, JSON parsed, as Postman gives it; `data` and `end` events deliver it too.
`pm.environment` and `pm.globals` start from the environment chosen with `-e`; `pm.test` and
`pm.expect` work as in a request script, their results kept with the call.

Calls into one code mock run one at a time. In Postman's Node a handler waiting on a timer lets the
next call in; in preman it holds the next call until it answers. For the same reason a response
leaves in one piece when the handler calls `res.end()`: what `res.write()` sends before that is
kept and sent with it, so a server-sent event stream arrives whole at the end, not event by event.

Some of Postman's code mocks need Node itself. A script that requires `fs`, `child_process`, `net`,
`tls`, `dns`, `os`, `zlib`, `stream`, `https` or a package from `node_modules` is not started:
`preman mock list` and `preman lint` name it and the line of the `require`. What else preman does
not run:

- `http.request` and `http.get`, which throw when called, and `fetch`, which a script does not
  have: a code mock cannot call out;
- `pm.mock.matchRequest`, `pm.mock.sendExample` and `pm.datasets`, which throw, and `pm.require`,
  which Postman's own local mocks lack too;
- `overrides.bypass` and `origin` in `config.yaml`, which forward calls to a real API; preman lints
  them and answers from the script;
- Postman's simulations, deploying a mock to the cloud, and its per-caller isolated sessions.

preman never writes Postman's files when it reads a mock: a manifest without an `id` keeps none, and
the old flat `*.mock.json` files are linted, not moved.

### In the app

Code mocks are listed under **Mocks** in the sidebar, each with its endpoints. **New mock** makes a
folder with a starter script. A mock's pane shows its script with its scenarios above it: pick one
to edit its file, or **Add scenario** to copy the default script into a new one. **Calls without
the header use** picks the default scenario for the next start, and the header beside it is the one
to send for the scenario chosen. Saving reloads a running mock.

Below the script, **Calls** lists what arrived, each with the scenario that answered, and a **Log**
tab for the lines the script wrote during it; **Log** lists the lines written outside a call;
**State** shows `pm.state` by session, with who set each value, **Delete key** and **Clear session**;
**Endpoints** counts the calls each `@endpoint` got. An agent can do the same over [MCP](mcp.md).
