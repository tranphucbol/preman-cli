// The landing page's words, kept out of the markup so a test can hold every link to a page the
// site carries. They follow the README: a change there that a reader would miss here lands in both.

export const HERO_TITLE = "A lightweight API client that keeps your requests in Git";
export const HERO_LEAD =
  "Send gRPC, HTTP, Kafka and SQL requests from a desktop app or the terminal. Requests, environments and tests are plain files in your repository, so you share them with a commit and review them in a pull request. It needs no server and no account.";
export const INSTALL_COMMAND = "npm install -g preman";

export interface Highlight {
  title: string;
  text: string;
  /** A guide slug, with an optional `#anchor`. */
  page: string;
}

export const HIGHLIGHTS: readonly Highlight[] = [
  {
    title: "gRPC and HTTP",
    text: "Unary and streaming gRPC from a .proto, an embedded descriptor or server reflection. Multipart, urlencoded, binary and GraphQL bodies, and server-sent events.",
    page: "cli#what-runs",
  },
  {
    title: "Scripts and tests",
    text: "Pre-request, post-response and onMessage scripts in JavaScript with the pm API: pm.test, pm.sendRequest, Lodash, CryptoJS and Moment.",
    page: "reference#scripts",
  },
  {
    title: "Made for CI",
    text: "JSON and JUnit reports, iteration data, environment writeback, and exit codes that tell a network error from a failed test.",
    page: "cli#in-ci",
  },
  {
    title: "Protos that resolve on every machine",
    text: "Each request names its own .proto, and preman protos --check compiles them all.",
    page: "protos",
  },
  {
    title: "Agents over MCP",
    text: "A coding agent lists, runs and edits requests in the app, and what it writes stays a draft until you save it.",
    page: "mcp",
  },
  {
    title: "Coming from Postman",
    text: "preman reads the folder layout Postman's Local View writes, so an existing workspace opens as it is. A cloud workspace can be moved onto disk.",
    page: "migrate",
  },
];

export interface Feature {
  title: string;
  text: string;
  page: string;
  file: string;
  alt: string;
}

export const FEATURES: readonly Feature[] = [
  {
    title: "Flows on a canvas",
    text: "Chain requests so one response feeds the next. Draw a flow in the app and run it there, or run it with preman flow run. Every run is kept as a log you can read again.",
    page: "flows",
    file: "flow.gif",
    alt: "Running a flow on the canvas, reading the Login block's output and the run log",
  },
  {
    title: "A mock server",
    text: "The examples saved beside your requests answer HTTP calls on a local port, and every call is kept, answered or not, so it also catches webhooks.",
    page: "mock",
    file: "mock.gif",
    alt: "Starting the mock server, sending Login to it, and reading the call it kept",
  },
  {
    title: "SQL requests",
    text: "One statement against MySQL, TiDB, Postgres or SQLite. Scripts and tests read the rows the way they read an HTTP body.",
    page: "sql",
    file: "sql.gif",
    alt: "Running a SQL request against SQLite and reading the rows it returned",
  },
  {
    title: "History",
    text: "Every request preman sent, from the app, the CLI or an agent, kept with its response. Read it again, compare it, or send it once more.",
    page: "history",
    file: "history.gif",
    alt: "Sending Login and Profile, opening History with Cmd+Y, and sending the older Login again",
  },
  {
    title: "Mistakes found as you type",
    text: "The editor checks a body or a script before you send it and names the line. preman lint runs the same checks over the whole workspace.",
    page: "lint",
    file: "lint.gif",
    alt: "A comma deleted from a JSON body is underlined and named, and typing it back clears it",
  },
  {
    title: "Paste a curl or grpcurl",
    text: "A pasted command becomes a request file you can send straight away, and every flag that could not be kept is named.",
    page: "import-and-copy",
    file: "import.gif",
    alt: "Importing a curl command as a request and sending it",
  },
  {
    title: "Any request by name",
    text: "Cmd+K opens any request in the workspace, and a script's pm.environment.set carries a login token into the next request.",
    page: "desktop",
    file: "palette.gif",
    alt: "Opening Login and Profile from the command palette and sending both",
  },
];

export const QUICK_START = `preman list
preman run "payment/Order"
preman run payment -r cli,junit --reporter-junit-export junit.xml`;
