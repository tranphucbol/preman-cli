# Mock server

`preman mock` answers HTTP calls with the examples saved beside your requests, and keeps every call
it receives, answered or not. The same port is a stand-in for an API your app calls and a receiver
for the webhooks a provider sends you. The desktop app runs the same listener from its **Mock
server** pane, and an agent can run it over [MCP](mcp.md). Every rule, header and token is in
[the reference](../reference.md#mock-server);
[decision 122](../decisions/122-one-local-listener-mocks-and-captures.md) explains why it is built
this way.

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

The sidebar's **Mock server** section shows whether the workspace's mock is listening, and where.
Click it, or choose **Mock server** in the command palette, to open the pane; **Start mock server**
in the palette starts it at once.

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
