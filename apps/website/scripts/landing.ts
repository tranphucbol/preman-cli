// The landing page's words, kept out of the markup so a test can hold every link to a page the
// site carries. They follow the README: a change there that a reader would miss here lands in both.

export const HERO_TITLE = "Run a Postman workspace from the terminal or a desktop app";
export const HERO_LEAD =
  "preman reads the .postman/ and postman/ files checked into your repository and runs them locally: HTTP and gRPC, streams included, Postman scripts and tests, environments and CI reports, without the paid Postman runner.";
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
    text: "Unary and streaming gRPC from a request's .proto, its embedded descriptor or server reflection, multipart, urlencoded, binary and GraphQL bodies, and server-sent events.",
    page: "cli#what-runs",
  },
  {
    title: "Postman's scripts, as written",
    text: "Pre-request, post-response and onMessage scripts, pm.test, pm.sendRequest, and Lodash, CryptoJS and Moment.",
    page: "reference#scripts",
  },
  {
    title: "Made for CI",
    text: "JSON and JUnit reports, iteration data, environment writeback, and exit codes that tell a transport failure from a failed test.",
    page: "cli#in-ci",
  },
  {
    title: "A linter for silent mistakes",
    text: "Fields that parse but are never read, found without sending a request.",
    page: "lint",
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
    title: "History",
    text: "Every request preman sent, from the app, MCP or the CLI, kept with what came back, to compare or send again.",
    page: "history",
  },
  {
    title: "Migrate from Postman cloud",
    text: "A cloud workspace onto disk, gRPC included, borrowing Postman Desktop's session.",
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
    text: "Postman's .flow files run from the terminal, or draw them in the app and run them there. Every run is kept as an event log you can read again.",
    page: "flows",
    file: "flow.gif",
    alt: "Drawing a flow on the canvas and running it",
  },
  {
    title: "Any request by name",
    text: "Cmd+K opens any request in the workspace, and a script's pm.environment.set carries a login token into the next request.",
    page: "desktop",
    file: "palette.gif",
    alt: "Opening Login and Profile from the command palette and sending both",
  },
  {
    title: "Paste a curl or grpcurl",
    text: "A pasted command becomes a request file you can send straight away, and every flag that could not be kept is named.",
    page: "import-and-copy",
    file: "import.gif",
    alt: "Importing a curl command as a request and sending it",
  },
];

export const QUICK_START = `preman list
preman run "payment/Long Chau"
preman run payment -r cli,junit --reporter-junit-export junit.xml`;
