// api/migrate.ts: migrateThroughProxy against a table proxy built from test/fixtures/postman-cloud.
import { readFileSync } from "node:fs";
import { join, resolve } from "node:path";

const CLOUD = resolve(import.meta.dirname, "../../../../test/fixtures/postman-cloud");
const fixture = (name) => JSON.parse(readFileSync(join(CLOUD, `${name}.json`), "utf8"));

const WORKSPACE_ID = "2a52db72-0b3f-45c5-8242-000000000001";
const OTHER_WORK_ID = "55555555-5555-4555-8555-555555555555";
const MY_WORKSPACE_ID = "44444444-4444-4444-8444-444444444444";
const ADAPTER_ID = "11111111-1111-4111-8111-111111111111";
const GRPC_COLLECTION_ID = "22222222-2222-4222-8222-222222222222";
const ENVIRONMENT_ID = "33333333-3333-4333-8333-333333333333";
const ITEMS = {
  "a0000000-0000-4000-8000-000000000001": "item-folder-legacy",
  "a0000000-0000-4000-8000-000000000002": "item-http-login",
  "a0000000-0000-4000-8000-000000000003": "item-websocket",
  "a0000000-0000-4000-8000-000000000004": "item-http-profile",
  "b0000000-0000-4000-8000-000000000001": "item-grpc-exchange",
};
const TARGET = "$OUT/work";

const workspacePath = (id) => `/workspace/${id}?populate=true`;
const ok = (payload) => ({ payload });
const refused = (message, details = [], exitCode = 2) => ({ error: { message, details, exitCode } });

/** Every item fixture under every collection id, so the walk finds whatever it asks for. */
function collectionRoutes(collections) {
  const routes = {};
  for (const [id, payload] of Object.entries(collections)) {
    routes[`collection /v3/collections/${id}`] = ok(payload);
    for (const [item, name] of Object.entries(ITEMS)) {
      routes[`collection /v3/collections/${id}/items/${item}`] = ok(fixture(name));
    }
  }
  return routes;
}

function workspacePayload(id, name, dependencies) {
  const payload = fixture("workspace");
  return { ...payload, model_id: id, data: { ...payload.data, id, name, dependencies } };
}

const BASE = {
  "workspaces /workspaces": ok(fixture("workspaces")),
  [`sync ${workspacePath(WORKSPACE_ID)}`]: ok(fixture("workspace")),
  [`sync /environment/${ENVIRONMENT_ID}`]: ok(fixture("environment-staging")),
  ...collectionRoutes({
    [ADAPTER_ID]: fixture("collection-adapter"),
    [GRPC_COLLECTION_ID]: fixture("collection-grpc"),
  }),
};

const routes = (changes = {}) => {
  const all = { ...BASE, ...changes };
  for (const [key, value] of Object.entries(all)) if (value === null) delete all[key];
  return all;
};

/** A workspace of `count` copies of the gRPC collection, enough reads for the every-25th report. */
function manyCollections(count) {
  const ids = Array.from({ length: count }, (_, i) => `c${String(i).padStart(7, "0")}-0000-4000-8000-000000000000`);
  const collections = {};
  for (const [i, id] of ids.entries()) {
    const payload = fixture("collection-grpc");
    collections[id] = { ...payload, data: { ...payload.data, id, name: `Service ${i % 4}` } };
  }
  return routes({
    [`sync ${workspacePath(WORKSPACE_ID)}`]: ok(
      workspacePayload(WORKSPACE_ID, "Many", { collections: ids, environments: [ENVIRONMENT_ID] }),
    ),
    ...collectionRoutes(collections),
  });
}

const migrate = (name, args, extra = {}) => ({
  name,
  fixture: null,
  ...extra,
  call: { fn: "migrateThroughProxy", args },
});

export const SCENARIOS = [
  migrate("an id writes the workspace", [TARGET, routes(), WORKSPACE_ID, false]),
  migrate("a dry run writes nothing", [TARGET, routes(), WORKSPACE_ID, true]),
  migrate("an upper-case id is taken at its word", [TARGET, routes(), WORKSPACE_ID.toUpperCase(), true]),
  migrate("an ambiguous name lists the ids", [TARGET, routes(), "Work", false]),
  migrate("an ambiguous name in another case", [TARGET, routes(), "wORK", false]),
  migrate("an unknown name lists what is available", [TARGET, routes(), "Nowhere", false]),
  migrate("no workspaces at all", [
    TARGET,
    routes({ "workspaces /workspaces": ok({ ...fixture("workspaces"), data: [] }) }),
    "Work",
    false,
  ]),
  migrate("a unique name resolves to its id", [
    TARGET,
    routes({
      [`sync ${workspacePath(MY_WORKSPACE_ID)}`]: ok(
        workspacePayload(MY_WORKSPACE_ID, "My Workspace", {
          collections: [GRPC_COLLECTION_ID],
          environments: [],
        }),
      ),
    }),
    "my workspace",
    false,
  ]),
  migrate("an empty workspace", [
    TARGET,
    routes({
      [`sync ${workspacePath(MY_WORKSPACE_ID)}`]: ok(workspacePayload(MY_WORKSPACE_ID, "My Workspace", {})),
    }),
    MY_WORKSPACE_ID,
    false,
  ]),
  migrate("the other Work by id", [
    TARGET,
    routes({
      [`sync ${workspacePath(OTHER_WORK_ID)}`]: ok(
        workspacePayload(OTHER_WORK_ID, "Work", { collections: [ADAPTER_ID], environments: [ENVIRONMENT_ID] }),
      ),
    }),
    OTHER_WORK_ID,
    false,
  ]),
  migrate("a listing the proxy refuses", [
    TARGET,
    routes({
      "workspaces /workspaces": refused("the Postman proxy refused workspaces /workspaces: invalidServiceError", [
        "Postman no longer allows this service through the proxy",
      ]),
    }),
    "Work",
    false,
  ]),
  migrate("a workspace id that does not exist", [
    TARGET,
    routes({
      [`sync ${workspacePath(WORKSPACE_ID)}`]: refused(
        `the Postman proxy refused sync ${workspacePath(WORKSPACE_ID)}: instanceNotFoundError`,
      ),
    }),
    WORKSPACE_ID,
    false,
  ]),
  migrate("a collection the proxy refuses", [
    TARGET,
    routes({ [`collection /v3/collections/${ADAPTER_ID}`]: refused("refused the adapter") }),
    WORKSPACE_ID,
    false,
  ]),
  migrate("an item that is missing", [
    TARGET,
    routes({ [`collection /v3/collections/${ADAPTER_ID}/items/a0000000-0000-4000-8000-000000000002`]: null }),
    WORKSPACE_ID,
    false,
  ]),
  migrate("an environment that is missing", [
    TARGET,
    routes({ [`sync /environment/${ENVIRONMENT_ID}`]: null }),
    WORKSPACE_ID,
    false,
  ]),
  migrate("a workspace payload of the wrong shape", [
    TARGET,
    routes({ [`sync ${workspacePath(WORKSPACE_ID)}`]: ok({ data: { name: 7 } }) }),
    WORKSPACE_ID,
    false,
  ]),
  migrate("a listing of the wrong shape", [TARGET, routes({ "workspaces /workspaces": ok({ data: "no" }) }), "Work", false]),
  migrate("a target that already holds a file", [TARGET, routes(), WORKSPACE_ID, false], {
    files: { "$OUT/work/keep.txt": "mine\n" },
  }),
  migrate("a target that holds two entries", [TARGET, routes(), WORKSPACE_ID, false], {
    files: { "$OUT/work/a.txt": "a\n", "$OUT/work/b/c.txt": "c\n" },
  }),
  migrate("a target holding only OS bookkeeping", [TARGET, routes(), WORKSPACE_ID, false], {
    files: { "$OUT/work/.DS_Store": "" },
  }),
  migrate("a dry run into a non-empty target", [TARGET, routes(), WORKSPACE_ID, true], {
    files: { "$OUT/work/keep.txt": "mine\n" },
  }),
  migrate("a target nested in missing folders", ["$OUT/deep/er/work", routes(), WORKSPACE_ID, false]),
  migrate("many collections report every 25th read", [TARGET, manyCollections(30), WORKSPACE_ID, false]),
  migrate("many collections, dry run", [TARGET, manyCollections(9), WORKSPACE_ID, true]),
];
