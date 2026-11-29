// Writes `record/inputs.jsonl`: the only calls `rust-anything record` replays against the
// original. Generated cases are off (`--count 0`): two of the exports write files and links, and
// a generated path would write them anywhere in the checkout.
//
//   python3 crates/preman-workspace/record/make-fixtures.py
//   node --import ./rust/ts-source.mjs crates/preman-workspace/record/inputs.mjs
//
// Entries, groups and targets are what the original builds from the fixture workspaces, so a case
// carries the shape a caller really passes. Every case reads committed fixtures except the ones
// under `fixtures/scratch/`, which the cases themselves create first (`writeFileAtomic`,
// `writeSharedLink`) and which are idempotent: replaying them in order gives the same results.
import { rmSync, writeFileSync } from "node:fs";
import { dirname, join, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";

import { listGroups, listRequests } from "@preman/core/workspace/collections.js";
import { readGroupDefinition } from "@preman/core/workspace/definitions.js";
import { findWorkspace } from "@preman/core/workspace/discover.js";

const HERE = dirname(fileURLToPath(import.meta.url));
const CRATE = resolve(HERE, "..");
const REPO = resolve(CRATE, "../..");
const FIX = join(CRATE, "fixtures");
const SCRATCH = join(FIX, "scratch");
const SHARED = join(FIX, "shared-root");
const TARGETS = join(FIX, "targets");
const DEFAULT_SHARED = "/Users/Shared/postman-protos";

const UNDEFINED = { $undefined: true };
const cases = [];

function encode(_key, value) {
  if (value === undefined) return UNDEFINED;
  if (typeof value === "number") {
    if (Number.isNaN(value)) return { $num: "NaN" };
    if (value === Infinity) return { $num: "Infinity" };
    if (value === -Infinity) return { $num: "-Infinity" };
    if (Object.is(value, -0)) return { $num: "-0" };
  }
  return value;
}

function add(fn, ...args) {
  cases.push(JSON.stringify({ fn, args }, encode));
}

const fix = (...parts) => join(FIX, ...parts);
const ws = (root) => findWorkspace(root);

const WORKSPACE_ROOTS = [
  fix("ws-rich"),
  fix("ws-collections-only"),
  fix("ws-no-collections"),
  fix("ws-bad-definition-yaml"),
  fix("ws-bad-definition-shape"),
  fix("ws-bad-definition-root"),
  fix("ws-bad-request-yaml"),
  fix("ws-bad-request-docs"),
  fix("ws-bad-resources"),
  fix("ws-bad-resources-yaml"),
  fix("ws-resources-root"),
  fix("ws-bad-config"),
  fix("ws-bad-config-yaml"),
  fix("ws-empty-config"),
  fix("ws-bad-env"),
  fix("ws-bad-env-yaml"),
  fix("ws-bad-globals"),
  join(REPO, "test/fixtures/ws"),
  join(REPO, "test/fixtures/http-ws"),
];
const WORKSPACES = WORKSPACE_ROOTS.map((root) => ws(root) ?? { root, postmanDir: join(root, "postman") });

// --- atomic.ts, bundled.ts -------------------------------------------------------------------
add("writeFileAtomic", join(SCRATCH, "plain.txt"), "hello\n");
add("writeFileAtomic", join(SCRATCH, "deep/er/file.txt"), "ünïcödé ✓\n");
add("writeFileAtomic", join(SCRATCH, "empty.txt"), "");
add("writeFileAtomic", join(SHARED, "plain.txt", "under-a-file.txt"), "x");
add("writeFileAtomic", join(SHARED, "realdir"), "onto a directory");
add("bundledProtoRoot");
add("withBundledProtoRoot", []);
add("withBundledProtoRoot", ["/a", "/b/c", "/a"]);

// --- collections.ts --------------------------------------------------------------------------
for (const raw of [
  undefined,
  null,
  3,
  "bearer",
  [],
  [{ type: "bearer" }],
  {},
  { type: " Bearer " },
  { type: "" },
  { type: "   " },
  { type: 3 },
  { type: null },
  { type: "NoAuth" },
  { type: "apikey", credentials: { key: "k" } },
]) {
  add("authTypeOf", raw);
}

const REQUEST_FILES = [
  "ws-rich/postman/collections/Zeta/Echo.request.yaml",
  "ws-rich/postman/collections/Zeta/Echo (2).request.yaml",
  "ws-rich/postman/collections/Zeta/nested/Deep.request.yaml",
  "ws-rich/postman/collections/Zeta/nested/Other.request.yaml",
  "ws-rich/postman/collections/Zeta/nested/deeper/Leaf.request.yaml",
  "ws-rich/postman/collections/alpha/nan.request.yaml",
  "ws-rich/postman/collections/alpha/inf.request.yaml",
  "ws-rich/postman/collections/alpha/neg.request.yaml",
  "ws-rich/postman/collections/alpha/str-order.request.yaml",
  "ws-rich/postman/collections/alpha/list.request.yaml",
  "ws-rich/postman/collections/alpha/empty.request.yaml",
  "ws-rich/postman/collections/alpha/auth-set.request.yaml",
  "ws-rich/postman/collections/alpha/auth-list.request.yaml",
  "ws-rich/postman/collections/alpha/anchors.request.yaml",
  "ws-bad-request-yaml/postman/collections/c/x.request.yaml",
  "ws-bad-request-docs/postman/collections/c/two.request.yaml",
  "requests/grpc-full.request.yaml",
  "requests/http-full.request.yaml",
  "requests/kind-number.request.yaml",
  "requests/list.request.yaml",
  "requests/scalar.request.yaml",
  "requests/empty.request.yaml",
  "requests/missing.request.yaml",
];
for (const file of REQUEST_FILES) add("readRequestHeader", fix(file));
add("readRequestHeader", fix("requests"));

const ORDERS = [undefined, 0, -0, 1000, -5, 1.5, NaN, Infinity, -Infinity];
const NAMES = ["apple", "Apple", "banana", "Éclair", "élan", "", "a10", "a9", "Z"];
for (let i = 0; i < ORDERS.length; i++) {
  for (let j = 0; j < ORDERS.length; j += 2) {
    add(
      "compareOrderThenName",
      { order: ORDERS[i], name: NAMES[i] },
      { order: ORDERS[j], name: NAMES[(i + j) % NAMES.length] },
    );
  }
}
for (const a of NAMES) for (const b of NAMES) add("compareOrderThenName", { name: a }, { name: b });

const requestsOf = new Map();
for (const workspace of WORKSPACES) {
  add("listRequests", workspace);
  try {
    requestsOf.set(workspace.root, listRequests(workspace));
  } catch {
    // the failing workspaces are cases above; nothing to build from them
  }
}

const RICH = requestsOf.get(fix("ws-rich"));
const TEST_WS = requestsOf.get(join(REPO, "test/fixtures/ws"));
const HTTP_WS = requestsOf.get(join(REPO, "test/fixtures/http-ws"));
const REQUEST_SETS = [RICH, TEST_WS, HTTP_WS, [...TEST_WS, ...HTTP_WS], []];

for (const requests of REQUEST_SETS) add("listGroups", requests);

const SELECTORS = [
  "",
  "   ",
  "echo",
  "Echo",
  " ECHO ",
  "Zeta",
  "Zeta Coll",
  "zeta coll",
  "Zeta Coll/Echo",
  "nested",
  "Nested",
  "Nested/Deep",
  "deep",
  "deeper",
  "leaf",
  "e",
  "/",
  "apple",
  "banana",
  "éclair",
  "ÉCLAIR",
  "alpha",
  "payment",
  "getbalance",
  "admin",
  "users",
  "Echo.request.yaml",
  "Zeta/Echo.request.yaml",
  "zeta/echo (2).request.yaml",
  "postman\\collections\\Zeta\\Echo.request.yaml",
  "nope.request.yaml",
  "loose",
  "missing",
];
for (const requests of REQUEST_SETS.slice(0, 4)) {
  for (const selector of SELECTORS) {
    add("resolveRequest", requests, selector);
    add("resolveSelector", requests, selector);
  }
}

const targets = [];
for (const requests of REQUEST_SETS.slice(0, 3)) {
  for (const entry of requests) targets.push({ kind: "request", entry });
  for (const group of listGroups(requests)) targets.push({ kind: "group", group });
}
for (const target of targets) {
  add("targetPath", target);
  add("targetLabel", target);
}
add("targetLabels", []);
add("targetLabels", targets);
add(
  "targetLabels",
  targets.filter((target) => target.kind === "request"),
);
add(
  "targetLabels",
  RICH.filter((entry) => entry.name === "Echo").map((entry) => ({ kind: "request", entry })),
);

// --- config.ts, discover.ts ------------------------------------------------------------------
for (const workspace of WORKSPACES) {
  add("premanConfigPath", workspace);
  add("loadPremanConfig", workspace);
}

const START_DIRS = [
  fix("ws-rich"),
  fix("ws-rich/postman/collections/Zeta/nested/deeper"),
  fix("ws-rich/.postman"),
  fix("ws-collections-only/postman"),
  fix("ws-collections-only/postman/collections"),
  fix("ws-no-collections"),
  fix("ws-rich/postman/collections/Zeta/missing/dir"),
  join(REPO, "test/fixtures/http-ws/upload"),
  "/",
];
for (const dir of START_DIRS) {
  add("findWorkspace", dir);
  add("requireWorkspace", dir);
}

// --- definitions.ts --------------------------------------------------------------------------
const DEFINITION_DIRS = [
  ["ws-rich/postman/collections/Zeta", undefined, "collection"],
  ["ws-rich/postman/collections/Zeta/nested", "Zeta Coll", "folder"],
  ["ws-rich/postman/collections/Zeta/nested/deeper", "Zeta Coll/Nested", "folder"],
  ["ws-rich/postman/collections/alpha", undefined, "collection"],
  ["ws-rich/postman/collections/missing", "x", "folder"],
  ["ws-bad-definition-yaml/postman/collections/c", undefined, "collection"],
  ["ws-bad-definition-shape/postman/collections/c", undefined, "collection"],
  ["ws-bad-definition-root/postman/collections/c", undefined, "collection"],
];
for (const [dir, parent, kind] of DEFINITION_DIRS) add("readGroupDefinition", fix(dir), parent, kind);

const definitions = [
  readGroupDefinition(fix("ws-rich/postman/collections/Zeta"), undefined, "collection"),
  readGroupDefinition(fix("ws-rich/postman/collections/alpha"), undefined, "collection"),
];
add("collectionVariablesOf", []);
add("collectionVariablesOf", definitions);
add("collectionVariablesOf", definitions.slice(1));

// --- environments.ts -------------------------------------------------------------------------
for (const workspace of WORKSPACES) {
  add("listEnvironments", workspace);
  add("globalsFile", workspace);
  add("loadGlobals", workspace);
}
for (const root of WORKSPACE_ROOTS) {
  add("listEnvironmentsIn", join(root, "postman/environments"));
}
add("listEnvironmentsIn", fix("missing"));
const ENVIRONMENT_FILES = [
  "ws-rich/postman/environments/dev.environment.yaml",
  "ws-rich/postman/environments/Prod.environment.yaml",
  "ws-rich/postman/environments/blank-name.environment.yaml",
  "ws-rich/postman/environments/flags.environment.yaml",
  "ws-rich/postman/environments/dupkeys.environment.yaml",
  "ws-rich/postman/environments/nameless.environment.yaml",
  "ws-rich/postman/environments/empty.environment.yaml",
  "ws-rich/postman/globals/workspace.globals.yaml",
  "ws-bad-env/postman/environments/bad.environment.yaml",
  "ws-bad-env/postman/environments/bad-row.environment.yaml",
  "ws-bad-env-yaml/postman/environments/broken.environment.yaml",
  "ws-rich/postman/environments/missing.environment.yaml",
];
for (const file of ENVIRONMENT_FILES) add("loadEnvironment", fix(file));
const ENVIRONMENT_NAMES = [
  "dev",
  "DEV",
  " dev ",
  "Production",
  "prod",
  "Prod",
  "blank-name",
  "flags",
  "nameless",
  "",
  "missing",
  "LOCAL",
  "local",
  "QC",
];
for (const workspace of WORKSPACES.filter((w) => [fix("ws-rich"), ...WORKSPACE_ROOTS.slice(-2)].includes(w.root))) {
  for (const name of ENVIRONMENT_NAMES) add("findEnvironment", workspace, name);
}
for (const name of ENVIRONMENT_NAMES) {
  add("existingEnvironmentName", fix("ws-rich/postman/environments"), name);
}
add("existingEnvironmentName", fix("missing"), "dev");

// Personal environments live under the user's config dir, keyed by the workspace root's hash; a
// scratch workspace keeps them apart from every other case. This writes into
// `~/.config/preman/workspaces/ws-personal-<hash>/`, the same place preman itself would.
const PERSONAL_WS_ROOT = join(SCRATCH, "ws-personal");
const PERSONAL_WS = { root: PERSONAL_WS_ROOT, resourcesPath: UNDEFINED, postmanDir: join(PERSONAL_WS_ROOT, "postman") };
const { personalEnvironmentsDirFor: personalDirOf } = await import("@preman/core/workspace/paths.js");
const PERSONAL_ENVS = personalDirOf(PERSONAL_WS_ROOT);
add(
  "writeFileAtomic",
  join(PERSONAL_WS_ROOT, "postman/environments/dev.environment.yaml"),
  "name: Dev\nvalues:\n  - key: a\n    value: shared\n",
);
add(
  "writeFileAtomic",
  join(PERSONAL_WS_ROOT, "postman/environments/zed.environment.yaml"),
  "values:\n  - key: z\n    value: 1\n",
);
add("writeFileAtomic", join(PERSONAL_ENVS, "dev.environment.yaml"), "name: dev\nvalues:\n  - key: a\n    value: mine\n");
add("writeFileAtomic", join(PERSONAL_ENVS, "mine.environment.yaml"), "values:\n  - key: b\n    value: personal\n");
add("writeFileAtomic", join(PERSONAL_ENVS, "Alpha.environment.yaml"), "name: alpha\n");
add("listEnvironments", PERSONAL_WS);
for (const name of ["dev", "DEV", "mine", "alpha", "zed", "nope"]) add("findEnvironment", PERSONAL_WS, name);
add("listEnvironmentsIn", PERSONAL_ENVS);
add("existingEnvironmentName", PERSONAL_ENVS, "mine");

const SCRATCH_ENV = join(SCRATCH, "save.environment.yaml");
add(
  "writeFileAtomic",
  SCRATCH_ENV,
  [
    "name: Scratch",
    "values:",
    "  - key: host # where to send",
    "    value: 'localhost'",
    "  - key: port",
    "    value: 8080",
    "    enabled: false",
    "",
  ].join("\n"),
);
add("saveEnvironmentValues", SCRATCH_ENV, {});
add("saveEnvironmentValues", SCRATCH_ENV, { host: "example.com", token: "a: b # not a comment" });
add("saveEnvironmentValues", SCRATCH_ENV, { port: "9090", "": "", multi: "line one\nline two" });
add("loadEnvironment", SCRATCH_ENV);
const SCRATCH_BARE = join(SCRATCH, "bare.environment.yaml");
add("writeFileAtomic", SCRATCH_BARE, "# nothing yet\n");
add("saveEnvironmentValues", SCRATCH_BARE, { a: "1", b: "true" });
add("loadEnvironment", SCRATCH_BARE);
const SCRATCH_FLOW = join(SCRATCH, "flow.environment.yaml");
add("writeFileAtomic", SCRATCH_FLOW, "name: Flow\nvalues: [{ key: a, value: x }]\n");
add("saveEnvironmentValues", SCRATCH_FLOW, { a: "y", c: "z" });
add("loadEnvironment", SCRATCH_FLOW);
const SCRATCH_ROOT_LIST = join(SCRATCH, "list.environment.yaml");
add("writeFileAtomic", SCRATCH_ROOT_LIST, "- a\n- b\n");
add("saveEnvironmentValues", SCRATCH_ROOT_LIST, { a: "1" });
add("saveEnvironmentValues", fix("ws-rich/postman/environments/missing.environment.yaml"), { a: "1" });

// --- inherit.ts ------------------------------------------------------------------------------
const AUTH_ENTRIES = [...RICH, ...TEST_WS, ...HTTP_WS];
for (const entry of AUTH_ENTRIES) {
  add("resolveAuth", entry, undefined);
}
for (const auth of [null, { type: "noauth" }, { type: "basic", credentials: { username: "u" } }]) {
  add("resolveAuth", RICH[0], auth);
}

// --- links.ts --------------------------------------------------------------------------------
add("sharedProtoRoot");
const OTHER_SHARED = "/tmp/protos";
const LINK_PATHS = [
  `${DEFAULT_SHARED}/repo/api/x.proto`,
  `${DEFAULT_SHARED}/repo`,
  DEFAULT_SHARED,
  `${DEFAULT_SHARED}/`,
  `${DEFAULT_SHARED}-other/repo/x.proto`,
  `${DEFAULT_SHARED}/../postman-protos/repo/y.proto`,
  "/Users/Shared",
  `${OTHER_SHARED}/svc/a/b.proto`,
  "/elsewhere/x.proto",
  "relative/x.proto",
  "",
];
const SHARED_ROOTS = [DEFAULT_SHARED, OTHER_SHARED, `${OTHER_SHARED}/`, "/"];
// A relative path resolves against the recording's working directory, a fresh temporary one per
// run: only the calls whose result cannot reach it take one.
const cwdFree = (path, root) => path.startsWith("/") || (root !== "/" && root !== undefined);
for (const path of LINK_PATHS) {
  for (const sharedRoot of SHARED_ROOTS) {
    if (!cwdFree(path, sharedRoot)) continue;
    add("linkRootFor", path, sharedRoot);
    add("linkNameFor", path, sharedRoot);
    add("resolveSharedPath", path, sharedRoot);
    for (const repoRoot of [undefined, "/work/repo", "/work/svc", "/"]) {
      if (!cwdFree(path, repoRoot)) continue;
      if (repoRoot !== undefined) add("ownCheckoutPath", path, sharedRoot, repoRoot);
      add("canonicalSharedPath", path, sharedRoot, repoRoot);
    }
  }
}
for (const path of ["/work/repo/api/x.proto", "/work/repo", "/work/repository/x", "/work/x"]) {
  for (const repoRoot of [undefined, "/work/repo", "/work/repo/"]) {
    add("canonicalSharedPath", path, OTHER_SHARED, repoRoot);
  }
}
for (const [name, rest] of [
  ["repo", "api/x.proto"],
  ["repo", ""],
  ["", "x.proto"],
  ["a/b", "../c"],
]) {
  add("declaredSharedPath", name, rest);
}
for (const path of [fix("ws-rich"), fix("targets/repo/api/proto"), REPO, "/", "/nonexistent/deep/dir"]) {
  add("repoRootFor", path);
}
for (const name of ["repo", "dangling", "Zed", "realdir", "plain.txt", "missing", ""]) {
  add("readSharedLink", SHARED, name);
}
add("readSharedLink", fix("missing-root"), "repo");
add("listSharedLinks", SHARED);
add("listSharedLinks", fix("missing-root"));
add("listSharedLinks", fix("shared-root/plain.txt"));

const SCRATCH_SHARED = join(SCRATCH, "shared");
add("writeSharedLink", SCRATCH_SHARED, "repo", join(TARGETS, "repo"));
add("writeSharedLink", SCRATCH_SHARED, "repo", join(TARGETS, "repo"), {});
add("writeSharedLink", SCRATCH_SHARED, "flip", join(TARGETS, "other"), { repoint: true });
add("writeSharedLink", SCRATCH_SHARED, "repo", join(TARGETS, "other"));
add("writeSharedLink", SCRATCH_SHARED, "repo", `${join(TARGETS, "repo")}/`);
add("writeSharedLink", SHARED, "realdir", join(TARGETS, "repo"));
add("writeSharedLink", SHARED, "Zed", join(TARGETS, "repo"));
add("writeSharedLink", SHARED, "Zed", join(TARGETS, "other"));
add("writeSharedLink", SCRATCH_SHARED, "missing", join(TARGETS, "missing"));
for (const name of ["", "a/b", ".", "..", "/"]) {
  add("writeSharedLink", SCRATCH_SHARED, name, join(TARGETS, "repo"));
}
for (const repoRoot of ["/work/repo", "/work/repo/", "/", "relative/dir", "/a/b/../c"]) {
  add("linkNameForRepo", repoRoot);
}

// --- paths.ts --------------------------------------------------------------------------------
const PERSONAL_ROOT = fix("ws-rich");
const { personalEnvironmentsDirFor } = await import("@preman/core/workspace/paths.js");
const PERSONAL = personalEnvironmentsDirFor(PERSONAL_ROOT);
for (const absolute of [
  fix("ws-rich/postman/environments/dev.environment.yaml"),
  fix("ws-rich"),
  fix("other/x.yaml"),
  join(PERSONAL, "mine.environment.yaml"),
  join(PERSONAL, "sub/mine.environment.yaml"),
  PERSONAL,
]) {
  add("nodeIdFor", PERSONAL_ROOT, absolute);
}
for (const id of [
  "~personal/mine.environment.yaml",
  "~personal/sub/x.yaml",
  "~personal/../escape.yaml",
  "~personal/",
  "~personal",
  "postman/environments/dev.environment.yaml",
  "",
]) {
  add("pathForPersonalId", PERSONAL_ROOT, id);
}
for (const root of [PERSONAL_ROOT, "/", "/work/repo/", join(REPO, "test/fixtures/ws")]) {
  add("personalDirFor", root);
  add("personalEnvironmentsDirFor", root);
}
for (const name of [
  "Echo",
  "  Echo  ",
  "a/b\\c:d*e?f\"g<h>i|j",
  "tab\there\nnew",
  "trailing...",
  "trailing. . .",
  "...",
  "",
  "   ",
  "/",
  "\u0000\u001f",
  "\u00a0nbsp\u00a0",
  "\u2028line\u2029",
  "\ufeffbom",
  "é".repeat(150),
  "a".repeat(300),
  "😀".repeat(80),
  "x".repeat(220) + "😀",
  "con",
  ". hidden",
]) {
  add("sanitiseSegment", name);
  add("requestPathFor", fix("ws-rich/postman/collections/Zeta"), name);
  add("groupPathFor", fix("ws-rich/postman/collections/Zeta"), name);
  add("environmentPathFor", fix("ws-rich/postman/environments"), name);
}
add("requestPathFor", fix("ws-rich/postman/collections/Zeta"), "Echo (2)");
add("environmentPathFor", fix("ws-rich/postman/environments"), "dev");
add("groupPathFor", fix("ws-rich/postman/collections"), "Zeta");
for (const [base, suffix] of [
  ["Echo", ".request.yaml"],
  ["Echo (2)", ".request.yaml"],
  ["nested", ""],
  ["fresh", ".request.yaml"],
  ["", ""],
]) {
  add("resolveCollision", fix("ws-rich/postman/collections/Zeta"), base, suffix);
}
for (const dir of [fix("ws-rich/postman/collections/Zeta"), "/", "relative"]) {
  add("definitionPathFor", dir);
}
for (const root of [fix("ws-rich"), "/", "/work/repo/"]) {
  add("collectionsDirFor", root);
  add("environmentsDirFor", root);
}
for (const path of [
  "postman/collections/Zeta/Echo.request.yaml",
  fix("ws-rich/postman/collections/Zeta/nested/deeper"),
  "postman/collections",
  "postman/collections/",
  "postman/environments/dev.environment.yaml",
  "../outside",
  "",
  "/elsewhere",
]) {
  add("collectionDirOf", fix("ws-rich"), path);
}
for (const existing of [
  [],
  [undefined],
  [1000],
  [1000, 3000, undefined, 2000],
  [-5],
  [1.5],
  [NaN, 1000],
  [Infinity],
  [-Infinity],
  [-0],
]) {
  add("nextOrder", existing);
}

// --- request-file.ts -------------------------------------------------------------------------
const PARSE_ENTRY = RICH.find((entry) => entry.name === "Plain") ?? RICH[0];
const RAWS = [
  {},
  [],
  "text",
  3,
  { $kind: "grpc-request" },
  { $kind: "grpc-request", name: "n", methodPath: "a.B/C" },
  { $kind: "grpc-request", name: 1, methodPath: [], url: null, metadata: [{ key: 1 }], extra: true },
  { $kind: "grpc-request", name: "n", methodPath: "m", order: NaN, scripts: [{}] },
  { $kind: "grpc-request", name: "n", methodPath: "m", order: Infinity, settings: [] },
  { $kind: "http-request" },
  { $kind: "http-request", url: "http://x", headers: { a: 1, b: null } },
  { $kind: "http-request", url: "u", headers: [{ key: 1 }] },
  {
    $kind: "http-request",
    url: "u",
    body: { type: "formdata", formdata: [{ key: "k" }, { key: "f", type: "blob" }] },
  },
  { $kind: "http-request", url: "u", auth: { credentials: 3 } },
  { $kind: "http-request", url: "u", auth: { type: "basic", credentials: [{ key: "u" }] } },
  { $kind: "http-request", url: "u", body: { content: { a: 1 }, graphql: { query: 1 } } },
  { $kind: "websocket-request", name: "ws" },
  { $kind: "websocket-request", name: 3 },
  { $kind: 3 },
  { $kind: ["a", "b"] },
  { $kind: { a: 1 } },
  { $kind: null },
  { name: "no kind" },
];
for (const raw of RAWS) add("parseRequestDocument", raw, PARSE_ENTRY);
for (const entry of [...RICH, ...TEST_WS, ...HTTP_WS]) add("parseRequestFile", entry);
for (const file of [
  "grpc-missing",
  "grpc-full",
  "grpc-bad",
  "http-full",
  "http-bad",
  "other",
  "kind-number",
  "kind-list",
  "kind-map",
  "no-kind",
  "list",
  "scalar",
  "empty",
  "dup",
  "missing",
]) {
  add("parseRequestFile", { ...PARSE_ENTRY, filePath: fix(`requests/${file}.request.yaml`), name: file });
}

// --- resources.ts ----------------------------------------------------------------------------
const REPO_CHECKOUT = join(TARGETS, "repo");
for (const declared of [
  `${DEFAULT_SHARED}/repo/api/proto/x.proto`,
  `${DEFAULT_SHARED}/repo/api/proto/missing.proto`,
  `${DEFAULT_SHARED}/other/x.proto`,
  join(REPO_CHECKOUT, "api/proto/x.proto"),
]) {
  for (const sharedRoot of [DEFAULT_SHARED, SHARED]) {
    for (const repoRoot of [undefined, REPO_CHECKOUT, join(TARGETS, "other")]) {
      add("resolveDeclaredSpec", declared, sharedRoot, repoRoot);
    }
  }
}
const SPEC_SETS = [
  [],
  [fix("ws-rich/protos/a/b.proto")],
  [fix("ws-rich/protos/a/b.proto"), fix("ws-rich/protos/c.proto")],
  [join(REPO, "test/fixtures/ws/src/main/proto/echo/echo.proto")],
  [join(REPO_CHECKOUT, "api/proto/x.proto")],
  [join(SHARED, "repo/api/proto/x.proto")],
  [`${DEFAULT_SHARED}/svc/proto/v1/x.proto`],
  ["/elsewhere/protos/deep/x.proto", "/elsewhere/proto/y.proto", "/elsewhere/a/b/c.proto"],
];
for (const specs of SPEC_SETS) {
  add("deriveIncludeDirs", specs, fix("ws-rich"));
  add("deriveIncludeDirs", specs, fix("ws-rich"), SHARED);
  add("deriveIncludeDirs", specs, fix("ws-rich"), SHARED, REPO_CHECKOUT);
  add("deriveIncludeDirs", specs, "/", DEFAULT_SHARED, undefined);
}

// Recording replays these in a fresh process; leave nothing a first run would not have made.
rmSync(SCRATCH, { recursive: true, force: true });
writeFileSync(join(HERE, "inputs.jsonl"), `${cases.join("\n")}\n`);
console.log(`${cases.length} cases -> ${join(HERE, "inputs.jsonl").split(sep).slice(-3).join(sep)}`);
