// Writes `record/inputs.jsonl`: every `auth` block the test workspaces hold, the blocks the Vitest
// suites build, and the edges of each credential shape, against stores that do and do not resolve
// them. Run from the repository root:
//
//   node --import ./rust/ts-source.mjs crates/preman-auth/record/inputs.mjs
import { readFileSync, readdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { parse } from "yaml";
import { VariableStore } from "@preman/core/vars/store.js";

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO = join(HERE, "..", "..", "..");
const WORKSPACES = ["test/fixtures/ws", "test/fixtures/http-ws", "crates/preman-workspace/fixtures"];
const UNDEFINED = { $undefined: true };

function* yamlFiles(dir) {
  let entries;
  try {
    entries = readdirSync(dir, { withFileTypes: true });
  } catch {
    return;
  }
  for (const entry of entries) {
    const full = join(dir, entry.name);
    if (entry.isDirectory() && entry.name !== "scratch") yield* yamlFiles(full);
    else if (entry.isFile() && entry.name.endsWith(".yaml")) yield full;
  }
}

const fromWorkspaces = [];
for (const workspace of WORKSPACES) {
  for (const file of yamlFiles(join(REPO, workspace))) {
    try {
      const raw = parse(readFileSync(file, "utf8"));
      if (raw !== null && typeof raw === "object" && "auth" in raw) fromWorkspaces.push(raw.auth);
    } catch {
      // a fixture that is broken on purpose
    }
  }
}

const credentialsOf = (type, credentials) => ({ type, credentials });
const asList = (credentials) => Object.entries(credentials).map(([key, value]) => ({ key, value }));

const BEARERS = [
  { token: "abc" },
  { token: "{{token}}" },
  { token: "{{missing}}" },
  { token: "" },
  { token: null },
  { token: 42 },
  { token: 1e21 },
  { token: true },
  { token: ["a", 1] },
  { token: { nested: "x", 2: "y", 1: "z" } },
  { token: "  spaced  " },
  { token: "{{empty}}" },
  { token: "{{$notAThing}}" },
  { token: "{{deep}}" },
  { token: "{{cycle_a}}" },
  {},
];
const BASICS = [
  { username: "alice", password: "s3cret" },
  { username: "{{user}}", password: "{{pass}}" },
  { username: "élan", password: "pässwörd😀" },
  { username: "", password: "" },
  { username: "only" },
  { password: "only" },
  { username: "{{missing}}", password: "{{pass}}" },
  { username: "a:b", password: ":" },
  {},
];
const API_KEYS = [
  { key: "X-Api-Key", value: "abc" },
  { key: "api_key", value: "{{token}}", in: "query" },
  { key: "api_key", value: "{{token}}", in: " QUERY " },
  { key: "api_key", value: "v", in: "header" },
  { key: "api_key", value: "v", in: "{{where}}" },
  { key: "api_key", value: "v", in: "{{missing}}" },
  { key: "api_key", value: "v", in: 5 },
  { key: "", value: "abc" },
  { key: "{{empty}}", value: "{{missing}}" },
  { key: "{{key_name}}", value: "{{token}}" },
  { key: "k" },
  { value: "v" },
  {},
];

const blocks = [
  ...fromWorkspaces,
  undefined,
  { type: "noauth" },
  { type: "NoAuth" },
  { type: "" },
  { type: "   " },
  { type: "\u00a0bearer\ufeff", credentials: { token: "t" } },
  { type: " Bearer ", credentials: { token: "t" } },
  { type: "BASIC", credentials: { username: "u", password: "p" } },
  { type: "ApiKey", credentials: { key: "k", value: "v" } },
  { type: "oauth2", credentials: { token: "t" } },
  { type: "digest" },
  { type: "awsv4", credentials: [] },
  { type: "bearer" },
  { type: "bearer", credentials: {} },
  { type: "bearer", credentials: [] },
  { type: "bearer", credentials: [{ key: "token" }] },
  { type: "bearer", credentials: [{ key: "other", value: "x" }, { key: "token", value: "first" }, { key: "token", value: "second" }] },
  { type: "bearer", credentials: [5, "token", { key: "token", value: "after primitives" }] },
  { type: "bearer", credentials: [{ key: "token", value: "{{token}}", disabled: true }] },
  { type: "bearer", credentials: "token" },
  { type: "bearer", credentials: 7 },
  { type: "bearer", credentials: null },
  { type: "bearer", credentials: [null] },
  { type: "bearer", token: "misplaced" },
  { type: 5 },
  { type: null },
  { type: ["bearer"] },
  {},
  null,
  "bearer",
  7,
  [],
  ...BEARERS.flatMap((c) => [credentialsOf("bearer", c), credentialsOf("bearer", asList(c))]),
  ...BASICS.flatMap((c) => [credentialsOf("basic", c), credentialsOf("basic", asList(c))]),
  ...API_KEYS.flatMap((c) => [credentialsOf("apikey", c), credentialsOf("apikey", asList(c))]),
];

const RICH = new VariableStore({
  globals: { token: "global-token", user: "global-user" },
  collection: { pass: "{{secret}}" },
  environment: {
    token: "env-token",
    user: "ada",
    secret: "p@ss:word",
    empty: "",
    where: "Query",
    key_name: "X-Key",
    deep: "{{deeper}}",
    deeper: "bottom",
    cycle_a: "{{cycle_b}}",
    cycle_b: "{{cycle_a}}",
  },
  local: { jwt_token: "jwt" },
});
const EMPTY = new VariableStore();
const MOVED = new VariableStore({ environment: { token: "only-here" } });
MOVED.set("local", "token", "overridden");

const stores = [RICH, EMPTY, MOVED];
const notStores = [{}, null, UNDEFINED, 5, "store"];

function serialize(_key, value) {
  if (value === undefined) return UNDEFINED;
  if (value instanceof Map) return { $map: [...value] };
  if (value instanceof Set) return { $set: [...value] };
  return value;
}

const lines = [];
const add = (auth, store) => lines.push(JSON.stringify({ fn: "renderAuth", args: [auth === undefined ? UNDEFINED : auth, store] }, serialize));
for (const auth of blocks) for (const store of stores) add(auth, store);
for (const auth of blocks.slice(0, 40)) for (const store of notStores) add(auth, store);
for (const c of [...BEARERS, ...BASICS, ...API_KEYS]) {
  for (const type of ["bearer", "basic", "apikey"]) for (const store of notStores) add(credentialsOf(type, c), store);
}

writeFileSync(join(HERE, "inputs.jsonl"), `${lines.join("\n")}\n`);
console.log(`${lines.length} cases`);
