// api/specs.ts, mirroring test/specs.test.ts: a checkout under $OUT, the shared root at $SHARED.
const ADMIN = "$OUT/zas-spec/api/zas/admin/admin.proto";
const COMMON = "$OUT/zas-spec/api/zas/common.proto";
const DEFAULT_ROOT = "/Users/Shared/postman-protos";
const ECHO_REL = "src/main/proto/echo/echo.proto";
const COMMON_REL = "src/main/proto/echo/common.proto";

function repo(name) {
  return {
    [`$OUT/${name}/.git/HEAD`]: "ref: refs/heads/main\n",
    [`$OUT/${name}/api/zas/common.proto`]: 'syntax = "proto3";\npackage zas;\nmessage Common { string id = 1; }\n',
    [`$OUT/${name}/api/zas/admin/admin.proto`]: [
      'syntax = "proto3";',
      "package zas.admin;",
      'import "zas/common.proto";',
      "message GetRequest { string id = 1; }",
      "service AdminService { rpc Get(GetRequest) returns (zas.Common); }",
      "",
    ].join("\n"),
  };
}

function siblingRepo(name, type) {
  return {
    [`$OUT/${name}/.git/HEAD`]: "x\n",
    [`$OUT/${name}/protos/common.proto`]: `syntax = "proto3";\npackage shared;\nmessage ${type} { string id = 1; }\n`,
    [`$OUT/${name}/protos/${name}.proto`]: [
      'syntax = "proto3";',
      `package ${name};`,
      'import "common.proto";',
      `service ${type}Service { rpc Call(shared.${type}) returns (shared.${type}); }`,
      "",
    ].join("\n"),
  };
}

/** The clone is a checkout of its own, declaring its protos through `name`. */
function ownCheckout(name) {
  return {
    ".git/HEAD": "x\n",
    ".postman/resources.yaml": [
      "workspace:",
      "  id: 11111111-2222-3333-4444-555555555555",
      "localResources:",
      "  specs:",
      `    - ${DEFAULT_ROOT}/${name}/${ECHO_REL}`,
      `    - ${DEFAULT_ROOT}/${name}/${COMMON_REL}`,
      "",
    ].join("\n"),
  };
}

const call = (fn, ...args) => ({ fn, args });

export const SCENARIOS = [
  { name: "describe the fixture", call: call("describeSpecs", "$ROOT") },
  {
    name: "describe with no resources file",
    files: { ".postman/resources.yaml": null },
    call: call("describeSpecs", "$ROOT"),
  },
  { name: "describe http-ws", fixture: "http-ws", call: call("describeSpecs", "$ROOT") },
  {
    name: "describe a resources file that does not parse",
    files: { ".postman/resources.yaml": "localResources: [\n" },
    call: call("describeSpecs", "$ROOT"),
  },
  {
    name: "describe a resources file that is a directory",
    files: { ".postman/resources.yaml": null, ".postman/resources.yaml/x": "" },
    call: call("describeSpecs", "$ROOT"),
  },
  {
    name: "describe specs that are not a list",
    files: { ".postman/resources.yaml": "localResources:\n  specs: a.proto\n" },
    call: call("describeSpecs", "$ROOT"),
  },
  {
    name: "describe specs with non-strings",
    files: {
      ".postman/resources.yaml":
        "localResources:\n  specs:\n    - 1\n    - ../src/main/proto/echo/echo.proto\n    - null\n    - {a: b}\n",
    },
    call: call("describeSpecs", "$ROOT"),
  },
  {
    name: "describe a scalar resources file",
    files: { ".postman/resources.yaml": "just text\n" },
    call: call("describeSpecs", "$ROOT"),
  },
  { name: "describe no workspace", fixture: null, call: call("describeSpecs", "$ROOT") },
  {
    name: "describe links of every kind",
    files: {
      ...repo("zas-spec"),
      "$SHARED/real-dir/x.proto": "",
      ".postman/resources.yaml": `localResources:\n  specs:\n    - ${DEFAULT_ROOT}/zas-spec/api/zas/admin/admin.proto\n    - ${DEFAULT_ROOT}/dangling/a.proto\n    - ${DEFAULT_ROOT}/dangling/b.proto\n    - ${DEFAULT_ROOT}/absent/c.proto\n    - ${DEFAULT_ROOT}/real-dir/x.proto\n`,
    },
    links: { "zas-spec": "$OUT/zas-spec", dangling: "$OUT/nowhere", alpha: "$OUT/zas-spec" },
    call: call("describeSpecs", "$ROOT"),
  },
  { name: "plan a proto in another checkout", files: repo("zas-spec"), call: call("planSpecs", "$ROOT", [ADMIN]) },
  {
    name: "plan two protos in one checkout",
    files: repo("zas-spec"),
    call: call("planSpecs", "$ROOT", [ADMIN, COMMON]),
  },
  {
    name: "plan a missing file",
    files: repo("zas-spec"),
    call: call("planSpecs", "$ROOT", ["$OUT/zas-spec/api/gone.proto"]),
  },
  { name: "plan a relative path", files: repo("zas-spec"), call: call("planSpecs", "$ROOT", ["relative/a.proto"]) },
  {
    name: "plan a proto that does not load",
    files: { ...repo("zas-spec"), "$OUT/zas-spec/api/bad.proto": 'syntax = "proto3";\nimport "nowhere.proto";\n' },
    call: call("planSpecs", "$ROOT", ["$OUT/zas-spec/api/bad.proto"]),
  },
  {
    name: "plan a proto outside any checkout",
    files: { "$OUT/loose/dir/one.proto": 'syntax = "proto3";\npackage one;\nmessage A {}\n' },
    call: call("planSpecs", "$ROOT", ["$OUT/loose/dir/one.proto"]),
  },
  { name: "plan the workspace's own proto", call: call("planSpecs", "$ROOT", [`$ROOT/${ECHO_REL}`]) },
  {
    name: "plan a duplicate",
    files: {
      ...repo("zas-spec"),
      ".postman/resources.yaml": `localResources:\n  specs:\n    - ${DEFAULT_ROOT}/zas-spec/api/zas/admin/admin.proto\n`,
    },
    links: { "zas-spec": "$OUT/zas-spec" },
    call: call("planSpecs", "$ROOT", [ADMIN]),
  },
  {
    name: "plan over a conflicting link",
    files: { ...repo("zas-spec"), ...repo("other/zas-spec") },
    links: { "zas-spec": "$OUT/other/zas-spec" },
    call: call("planSpecs", "$ROOT", [ADMIN]),
  },
  {
    name: "plan over a real directory",
    files: { ...repo("zas-spec"), "$SHARED/zas-spec/x": "" },
    call: call("planSpecs", "$ROOT", [ADMIN]),
  },
  {
    name: "plan a conflict renamed",
    files: { ...repo("zas-spec"), ...repo("other/zas-spec") },
    links: { "zas-spec": "$OUT/other/zas-spec" },
    call: call("planSpecs", "$ROOT", [ADMIN], { overrides: { "zas-spec": { name: "zas-spec-2" } } }),
  },
  {
    name: "plan a conflict repointed",
    files: { ...repo("zas-spec"), ...repo("other/zas-spec") },
    links: { "zas-spec": "$OUT/other/zas-spec" },
    call: call("planSpecs", "$ROOT", [ADMIN], { overrides: { "zas-spec": { repoint: true } } }),
  },
  { name: "plan with no workspace", fixture: null, call: call("planSpecs", "$ROOT", [ADMIN]) },
  { name: "apply a plan", files: repo("zas-spec"), call: call("planAndApplySpecs", "$ROOT", [ADMIN]) },
  {
    name: "apply two sibling checkouts",
    files: { ...siblingRepo("alpha", "Ping"), ...siblingRepo("beta", "Blip") },
    call: call("planAndApplySpecs", "$ROOT", ["$OUT/alpha/protos/alpha.proto", "$OUT/beta/protos/beta.proto"]),
  },
  {
    name: "apply keeps a comment and an unread key",
    files: {
      ...repo("zas-spec"),
      ".postman/resources.yaml": [
        "# hand-written, and expected to stay that way",
        "workspace:",
        "  id: 11111111-2222-3333-4444-555555555555",
        "resourceNameMappings:",
        "  specs:",
        "    ../src/main/proto/echo/echo.proto: Echo",
        "localResources:",
        "  specs:",
        "    - ../src/main/proto/echo/echo.proto",
        "",
      ].join("\n"),
    },
    call: call("planAndApplySpecs", "$ROOT", [ADMIN]),
  },
  {
    name: "apply into a missing resources file",
    files: { ...repo("zas-spec"), ".postman/resources.yaml": null },
    call: call("planAndApplySpecs", "$ROOT", [ADMIN, COMMON]),
  },
  {
    name: "apply into a resources file with no specs key",
    files: { ...repo("zas-spec"), ".postman/resources.yaml": "workspace:\n  id: abc\n" },
    call: call("planAndApplySpecs", "$ROOT", [ADMIN]),
  },
  {
    name: "apply into an empty specs list",
    files: { ...repo("zas-spec"), ".postman/resources.yaml": "workspace:\n  id: abc\nlocalResources:\n  specs: []\n" },
    call: call("planAndApplySpecs", "$ROOT", [ADMIN]),
  },
  {
    name: "apply into a flow specs list",
    files: { ...repo("zas-spec"), ".postman/resources.yaml": "localResources: {specs: [a.proto]}\n" },
    call: call("planAndApplySpecs", "$ROOT", [ADMIN]),
  },
  {
    name: "apply a duplicate",
    files: {
      ...repo("zas-spec"),
      ".postman/resources.yaml": `localResources:\n  specs:\n    - ${DEFAULT_ROOT}/zas-spec/api/zas/admin/admin.proto\n`,
    },
    links: { "zas-spec": "$OUT/zas-spec" },
    call: call("planAndApplySpecs", "$ROOT", [ADMIN, COMMON]),
  },
  {
    name: "apply refuses a conflict",
    files: { ...repo("zas-spec"), ...repo("other/zas-spec") },
    links: { "zas-spec": "$OUT/other/zas-spec" },
    call: call("planAndApplySpecs", "$ROOT", [ADMIN]),
  },
  {
    name: "apply a renamed conflict",
    files: { ...repo("zas-spec"), ...repo("other/zas-spec") },
    links: { "zas-spec": "$OUT/other/zas-spec" },
    call: call("planAndApplySpecs", "$ROOT", [ADMIN], { overrides: { "zas-spec": { name: "zas-spec-2" } } }),
  },
  {
    name: "apply a repoint",
    files: { ...repo("zas-spec"), ...repo("other/zas-spec") },
    links: { "zas-spec": "$OUT/other/zas-spec" },
    call: call("planAndApplySpecs", "$ROOT", [ADMIN], { overrides: { "zas-spec": { repoint: true } } }),
  },
  {
    name: "apply over a real directory",
    files: { ...repo("zas-spec"), "$SHARED/zas-spec/x": "" },
    call: call("planAndApplySpecs", "$ROOT", [ADMIN]),
  },
  {
    name: "apply with a missing file",
    files: repo("zas-spec"),
    call: call("planAndApplySpecs", "$ROOT", ["$OUT/zas-spec/gone.proto", ADMIN]),
  },
  { name: "plan conversion of the fixture", call: call("planSpecConversion", "$ROOT") },
  { name: "convert the fixture", call: call("convertAndApplySpecs", "$ROOT") },
  {
    name: "convert the fixture inside a checkout",
    files: { ".git/HEAD": "x\n" },
    call: call("convertAndApplySpecs", "$ROOT"),
  },
  {
    name: "plan conversion of a spec on another machine",
    files: {
      ".postman/resources.yaml":
        "workspace:\n  id: x\nlocalResources:\n  specs:\n    - /Users/nobody/repos/asset-exchange-v2/src/main/proto/user/user-profile.proto\n",
    },
    call: call("planSpecConversion", "$ROOT"),
  },
  {
    name: "convert a spec on another machine",
    files: {
      ".postman/resources.yaml":
        "workspace:\n  id: x\nlocalResources:\n  specs:\n    - /Users/nobody/repos/zas-spec/api/zas/admin/hotspot.proto\n",
    },
    call: call("convertAndApplySpecs", "$ROOT"),
  },
  { name: "convert with nothing stale", files: ownCheckout("ws"), call: call("planSpecConversion", "$ROOT") },
  { name: "remove a spec", call: call("removeSpec", "$ROOT", "../src/main/proto/echo/common.proto") },
  {
    name: "remove the last spec",
    files: { ".postman/resources.yaml": "# keep me\nlocalResources:\n  specs:\n    - a.proto\nworkspace:\n  id: z\n" },
    call: call("removeSpec", "$ROOT", "a.proto"),
  },
  { name: "remove an undeclared spec", call: call("removeSpec", "$ROOT", "nowhere.proto") },
  {
    name: "remove keeps the link",
    files: {
      ...repo("zas-spec"),
      ".postman/resources.yaml": `localResources:\n  specs:\n    - ${DEFAULT_ROOT}/zas-spec/api/zas/admin/admin.proto\n    - ${DEFAULT_ROOT}/zas-spec/api/zas/common.proto\n`,
    },
    links: { "zas-spec": "$OUT/zas-spec" },
    call: call("removeSpec", "$ROOT", `${DEFAULT_ROOT}/zas-spec/api/zas/admin/admin.proto`),
  },
  { name: "own checkout with no links", files: ownCheckout("ws"), call: call("describeSpecs", "$ROOT") },
  {
    name: "own checkout linked to itself",
    files: ownCheckout("ws"),
    links: { ws: "$ROOT" },
    call: call("describeSpecs", "$ROOT"),
  },
  { name: "renamed clone", files: ownCheckout("ws-fix"), call: call("describeSpecs", "$ROOT") },
  {
    name: "link and checkout both hold the file",
    files: { ...ownCheckout("ws"), [`$OUT/other/${ECHO_REL}`]: "x", [`$OUT/other/${COMMON_REL}`]: "y" },
    links: { ws: "$OUT/other" },
    call: call("describeSpecs", "$ROOT"),
  },
  {
    name: "a file only under the link",
    files: {
      ...ownCheckout("ws"),
      [ECHO_REL]: null,
      [`$OUT/other/${ECHO_REL}`]: "x",
      [`$OUT/other/${COMMON_REL}`]: "y",
    },
    links: { ws: "$OUT/other" },
    call: call("describeSpecs", "$ROOT"),
  },
  {
    name: "a spec from another repository inside a checkout",
    files: { ...repo("zas-spec"), ".git/HEAD": "x\n" },
    call: call("planAndApplySpecs", "$ROOT", [ADMIN]),
  },
  {
    name: "collect protos",
    files: {
      ...repo("zas-spec"),
      "$OUT/zas-spec/.git/ignored.proto": "",
      "$OUT/zas-spec/node_modules/x.proto": "",
      "$OUT/zas-spec/api/b.PROTO": "",
      "$OUT/zas-spec/api/Z.proto": "",
      "$OUT/zas-spec/api/a.proto.txt": "",
      "$OUT/zas-spec/build/b.proto": "",
      "$OUT/zas-spec/sub/builds/c.proto": "",
    },
    call: call("collectProtoFiles", "$OUT/zas-spec"),
  },
  { name: "collect protos from a missing folder", call: call("collectProtoFiles", "$OUT/missing") },
  { name: "collect protos from the workspace", call: call("collectProtoFiles", "$ROOT") },
  { name: "is a proto file", call: call("isProtoFile", `$ROOT/${ECHO_REL}`) },
  { name: "is not a proto file", call: call("isProtoFile", "$ROOT/.postman/resources.yaml") },
  { name: "is a missing proto file", call: call("isProtoFile", "$ROOT/gone.proto") },
  { name: "is a proto directory", files: { "dir.proto/x": "" }, call: call("isProtoFile", "$ROOT/dir.proto") },
  { name: "link a checkout", files: repo("zas-spec"), call: call("linkCheckout", "zas", "$OUT/zas-spec", false) },
  {
    name: "link a checkout again",
    files: repo("zas-spec"),
    links: { zas: "$OUT/zas-spec" },
    call: call("linkCheckout", "zas", "$OUT/zas-spec", false),
  },
  {
    name: "link over another",
    files: { ...repo("zas-spec"), ...repo("other") },
    links: { zas: "$OUT/other" },
    call: call("linkCheckout", "zas", "$OUT/zas-spec", false),
  },
  {
    name: "repoint a link",
    files: { ...repo("zas-spec"), ...repo("other") },
    links: { zas: "$OUT/other" },
    call: call("linkCheckout", "zas", "$OUT/zas-spec", true),
  },
  { name: "link a missing checkout", call: call("linkCheckout", "zas", "$OUT/missing", false) },
  { name: "link a bad name", files: repo("zas-spec"), call: call("linkCheckout", "a/b", "$OUT/zas-spec", false) },
];
