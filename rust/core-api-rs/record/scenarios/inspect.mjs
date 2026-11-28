// describeWorkspace, behind the CLI `list`.
const call = { fn: "describeWorkspace", args: ["$ROOT"] };

export const SCENARIOS = [
  { name: "ws fixture", call },
  { name: "http-ws fixture", fixture: "http-ws", call },
  { name: "from a subdirectory", call: { fn: "describeWorkspace", args: ["$ROOT/postman/collections/payment"] } },
  { name: "no workspace", fixture: null, call },
  { name: "no resources file", files: { ".postman/resources.yaml": null }, call },
  {
    name: "resources without an id",
    files: { ".postman/resources.yaml": "localResources:\n  specs:\n    - a.proto\n" },
    call,
  },
  {
    name: "a second environment with no values",
    files: { "postman/environments/QA.environment.yaml": "name: QA\nvalues: []\n" },
    call,
  },
  {
    name: "a malformed environment",
    files: { "postman/environments/Bad.environment.yaml": "name: [a, b]\nvalues: []\n" },
    call,
  },
];
