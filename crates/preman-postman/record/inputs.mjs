// Writes `record/inputs.jsonl`: the calls the Vitest suites make to the bridged functions
// (test/postman.convert.test.ts, test/postman.auth.test.ts, test/postman.fetch.test.ts), plus the
// edges each has to get right: key order and dropped keys, envelopes, name collisions and
// unsafe names, schema failures at every level, and every way `harvestToken` fails before it
// needs a running Postman. `record` runs elsewhere, so paths are absolute,
// as in core-workspace-rs; `record/errors.mjs` writes them relative again for the replay.
// Run from the repository root:
//
//   node --import ./rust/ts-source.mjs crates/preman-postman/record/inputs.mjs
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, "..", "..", "..");
const CLOUD = join(ROOT, "test", "fixtures", "postman-cloud");
const APPDATA = join(HERE, "..", "tests", "fixtures", "appdata");
const POSTMAN_APPDATA = join(ROOT, "test", "fixtures", "postman-appdata");
const UNDEFINED = { $undefined: true };

function serialize(_key, value) {
  if (value === undefined) return UNDEFINED;
  if (value instanceof Set) return { $set: [...value] };
  return value;
}

const lines = [];
const call = (fn, ...args) => lines.push(JSON.stringify({ fn, args }, serialize));
const detailOf = (name) => JSON.parse(readFileSync(join(CLOUD, `${name}.json`), "utf8")).data;

// shape
const GRPC_ORDER = ["$kind", "name", "description", "url", "methodPath", "schema", "methodDescriptor", "message", "metadata", "auth", "settings", "scripts"];
const HTTP_ORDER = ["$kind", "name", "description", "method", "url", "headers", "queryParams", "body", "auth", "settings", "scripts"];
for (const name of ["item-grpc-exchange", "item-http-login", "item-http-profile", "item-websocket", "collection-adapter"]) {
  call("shape", detailOf(name), GRPC_ORDER);
  call("shape", detailOf(name), HTTP_ORDER);
}
call("shape", {}, []);
call("shape", { b: 1, a: 2, 10: "ten", 2: "two", name: "n", $kind: "k" }, ["name", "missing", "$kind"]);
call("shape", { id: "x", meta: {}, items: [], name: "kept", value: undefined, other: null }, ["name", "other"]);
call("shape", { team: 1, lastUpdatedBy: "0", name: "env", values: [] }, ["name", "values"], new Set(["team", "lastUpdatedBy"]));
call("shape", { team: 1, name: "env" }, ["values", "name"], new Set());
call("shape", { name: "x", nested: { id: "kept inside", items: [1] }, url: "u" }, ["url", "name"]);
call("shape", ["zero", "one"], ["1"]);

// unwrapEnvelope
for (const payload of [
  { data: { workspace: { id: "w" } } },
  { data: null },
  { data: UNDEFINED },
  { other: 1 },
  null,
  UNDEFINED,
  [1, 2],
  ["data"],
  "data",
  42,
  true,
  { data: [1], workspace: "top" },
]) {
  call("unwrapEnvelope", payload, "data");
  call("unwrapEnvelope", payload, "workspace");
}

// planWorkspace
const WORKSPACE_ID = "2a52db72-0b3f-45c5-8242-000000000001";
const leaf = (kind, name, detail) => ({ kind, name, detail, children: [] });
const source = (overrides = {}) => ({ workspaceId: WORKSPACE_ID, name: "Work", collections: [], environments: [], ...overrides });
const grpcCollection = (name = "gRpc - Exchange", request = detailOf("item-grpc-exchange")) => ({
  id: "any",
  detail: { ...detailOf("collection-grpc"), name },
  items: [leaf("grpc-request", "Exchange", request)],
});
const adapter = (items) => ({ id: "any", detail: detailOf("collection-adapter"), items });
const plan = (overrides) => call("planWorkspace", source(overrides));

plan({});
plan({ collections: [grpcCollection()] });
plan({ collections: [grpcCollection(undefined, { ...detailOf("item-grpc-exchange"), schema: { source: "api", apiId: "a", versionId: "v" } })] });
plan({
  collections: [
    adapter([
      { kind: "folder", name: "Legacy", detail: detailOf("item-folder-legacy"), children: [leaf("http-request", "Login", detailOf("item-http-login"))] },
      leaf("http-request", "Profile", detailOf("item-http-profile")),
    ]),
  ],
});
plan({ collections: [grpcCollection("Adapter"), grpcCollection("Adapter"), grpcCollection("adapter")] });
plan({ collections: [grpcCollection("Refund / Core")] });
plan({ collections: [adapter([leaf("websocket-request", "Legacy Socket", detailOf("item-websocket"))])] });
plan({ collections: [adapter([leaf("http-request", "Profile", detailOf("item-http-profile"))])] });
plan({ environments: [detailOf("environment-staging")] });
plan({ environments: [detailOf("environment-staging"), detailOf("environment-staging"), { name: "Staging", values: [{ key: "k", value: 1.5 }, { key: "b", value: false }, { key: "n", value: null }] }] });
plan({ environments: [{ name: "bare" }] });
plan({
  collections: [grpcCollection(), grpcCollection("Second", { ...detailOf("item-grpc-exchange"), schema: { location: "/a/b.proto" } }), grpcCollection("Third", { ...detailOf("item-grpc-exchange"), schema: { source: 7, location: "/a/a.proto" } })],
  environments: [detailOf("environment-staging")],
});
plan({ collections: [grpcCollection("Fourth", { ...detailOf("item-grpc-exchange"), schema: { source: "file", location: "" } })] });
plan({
  collections: [
    adapter([
      leaf("http-request", "Same", detailOf("item-http-profile")),
      leaf("http-request", "same", detailOf("item-http-login")),
      { kind: "folder", name: "Same", detail: { name: "Same" }, children: [] },
      { kind: "collection", name: "Same.request.yaml", detail: { name: "x" }, children: [leaf("graphql-request", "Q", {})] },
      leaf("http-request", "A:b*c?", detailOf("item-http-profile")),
    ]),
  ],
});
plan({ collections: [{ id: "c", detail: { name: "Bare" }, items: [] }] });
plan({ collections: [{ id: "c", detail: { name: "Bare", auth: [], scripts: [], variables: [], items: [{ id: "i", $kind: "x" }], extra: { kept: true } }, items: [] }] });

// The auth boundary (postman.auth.test.ts).
const PROFILE = {
  type: "bearer",
  id: "profile-id",
  name: "Primary",
  custom: { retained: true },
  credentials: [
    { key: "token", value: "first-secret", disabled: true, custom: "retained" },
    { key: "token", value: "second-secret" },
  ],
};
const SCRIPTS = [{ type: "beforeInvoke", code: "pm.variables.set('ready', true);", custom: true }];
function authSource(auth, level = "collection", kind = "grpc-request") {
  const request = detailOf(kind === "grpc-request" ? "item-grpc-exchange" : "item-http-profile");
  const item = { kind, name: "Request", detail: { ...request, auth: level === "request" ? auth : undefined }, children: [] };
  return {
    workspaceId: "workspace",
    name: "Workspace",
    environments: [],
    collections: [
      {
        id: "collection-id",
        detail: { name: "Collection", auth: level === "collection" ? auth : undefined },
        items: [
          {
            kind: "folder",
            name: "Outer",
            detail: { name: "Outer", auth: level === "folder" ? auth : undefined, scripts: SCRIPTS },
            children: [{ kind: "collection", name: "Inner", detail: { name: "Inner" }, children: [item] }],
          },
        ],
      },
    ],
  };
}
for (const kind of ["grpc-request", "http-request"]) {
  for (const level of ["collection", "folder"]) {
    call("planWorkspace", authSource([PROFILE], level, kind));
    call("planWorkspace", authSource([PROFILE, { type: "noauth" }], level, kind));
    call("planWorkspace", authSource(PROFILE, level, kind));
    call("planWorkspace", authSource([{ ...PROFILE, type: { secret: "hidden" } }], level, kind));
    call("planWorkspace", authSource([{ ...PROFILE, type: 123 }], level, kind));
  }
  call("planWorkspace", authSource(PROFILE, "request", kind));
  call("planWorkspace", authSource([PROFILE], "request", kind));
  call("planWorkspace", authSource(null, "request", kind));
}

// Failures at the boundary.
const { methodPath: _dropped, ...withoutMethodPath } = detailOf("item-grpc-exchange");
plan({ collections: [{ id: "any", detail: detailOf("collection-grpc"), items: [leaf("grpc-request", "Exchange", withoutMethodPath)] }] });
plan({ collections: [adapter([leaf("http-request", "Nothing", UNDEFINED)])] });
plan({ collections: [adapter([leaf("http-request", "Null", null)])] });
plan({ collections: [adapter([leaf("http-request", "Number", 5)])] });
plan({ collections: [adapter([leaf("http-request", "Bad url", { ...detailOf("item-http-profile"), url: 7 })])] });
plan({ collections: [adapter([{ kind: "folder", name: "No detail", detail: UNDEFINED, children: [] }])] });
plan({ collections: [adapter([{ kind: "folder", name: "Bad detail", detail: { name: 1 }, children: [] }])] });
plan({ collections: [{ id: "c-1", detail: {}, items: [] }] });
plan({ collections: [{ id: "c-2", detail: null, items: [] }] });
plan({ collections: [{ id: "c-3", detail: { name: "x", items: [{ id: 1 }] }, items: [] }] });
plan({ collections: [{ id: "c-4", detail: { name: "x", variables: [{ value: "no key" }], scripts: "no" }, items: [] }] });
plan({ collections: [grpcCollection("..")] });
plan({ collections: [grpcCollection("/")] });
plan({ collections: [adapter([leaf("http-request", "...", detailOf("item-http-profile"))])] });
plan({ collections: [adapter([{ kind: "folder", name: " / ", detail: { name: "x" }, children: [] }])] });
plan({ environments: [{ values: [] }] });
plan({ environments: [{ name: "e", values: [{ value: "no key" }] }] });
plan({ environments: [{ name: "e", values: [{ key: "k", value: { nested: true } }] }] });
plan({ environments: [null] });
plan({ environments: [{ name: "." }] });

// harvestToken: every failure that does not need Postman running. The fixtures are committed.
const PORT_FILES = {
  "not-a-number": "not-a-port\n/devtools/browser/x\n",
  zero: "0\n",
  negative: "-3\n",
  empty: "",
  hex: "0x10\n",
  "out-of-range": "99999\n",
  refused: "1\n/devtools/browser/x\n",
  "refused-trailing": " 1junk\r\n",
  "refused-plus": "+1\n",
  "refused-exponent": "1e3\n",
  "refused-crlf": "1\r\n",
};
for (const [name, contents] of Object.entries(PORT_FILES)) {
  const dir = join(APPDATA, name);
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, "DevToolsActivePort"), contents);
  call("harvestToken", join(APPDATA, name));
}
mkdirSync(join(APPDATA, "directory", "DevToolsActivePort"), { recursive: true });
writeFileSync(join(APPDATA, "directory", "DevToolsActivePort", ".keep"), "");
call("harvestToken", join(APPDATA, "directory"));
call("harvestToken", POSTMAN_APPDATA);
call("harvestToken", join(POSTMAN_APPDATA, "not-running"));
call("harvestToken", "");

writeFileSync(join(HERE, "inputs.jsonl"), `${lines.join("\n")}\n`);
console.log(`${lines.length} inputs`);
