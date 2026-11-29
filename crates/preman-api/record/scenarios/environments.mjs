// readEnvironment and writeEnvironmentValue, behind the CLI `env`.
const QA = { "postman/environments/QA.environment.yaml": "name: QA\nvalues:\n  - key: base\n    value: https://qa\n" };
const STEM = { "postman/environments/stage.environment.yaml": "name: Staging\nvalues:\n  - key: a\n    value: b\n" };
const read = (...args) => ({ fn: "readEnvironment", args: ["$ROOT", ...args] });
const write = (...args) => ({ fn: "writeEnvironmentValue", args: ["$ROOT", ...args] });

export const SCENARIOS = [
  { name: "read the sole environment", call: read(null) },
  { name: "read by name", call: read("LOCAL") },
  { name: "read by name in another case, padded", call: read("  local ") },
  { name: "read by filename stem", files: STEM, call: read("stage") },
  { name: "read an unknown name", files: QA, call: read("PROD") },
  { name: "read with two environments and no name", files: QA, call: read(null) },
  { name: "read with no environments", files: { "postman/environments": null }, call: read(null) },
  { name: "read a named one with no environments", files: { "postman/environments": null }, call: read("LOCAL") },
  { name: "read with no workspace", fixture: null, call: read(null) },
  {
    name: "read a malformed environment",
    files: { "postman/environments/Bad.environment.yaml": "values: {a: b}\n" },
    call: read("LOCAL"),
  },
  { name: "write an existing key", call: write(null, "greeting", "bonjour") },
  { name: "write a new key", call: write("LOCAL", "added", "value with: colon") },
  { name: "write a disabled key", call: write("LOCAL", "disabled_var", "yes") },
  { name: "write an empty value", call: write(null, "mode", "") },
  { name: "write a multiline value", call: write(null, "greeting", "line one\nline two") },
  { name: "write a token value", call: write(null, "fresh", "{{greeting}}") },
  { name: "write into the second environment", files: QA, call: write("qa", "base", "https://qa2") },
  { name: "write with two environments and no name", files: QA, call: write(null, "base", "x") },
  { name: "write an unknown environment", call: write("PROD", "base", "x") },
  {
    name: "write into an empty values list",
    files: { "postman/environments/LOCAL.environment.yaml": "name: LOCAL\nvalues: []\n" },
    call: write(null, "a", "b"),
  },
  {
    name: "write into a file with no values",
    files: { "postman/environments/LOCAL.environment.yaml": "name: LOCAL\n" },
    call: write(null, "a", "b"),
  },
  { name: "write http-ws", fixture: "http-ws", call: write("QC", "http_url", "http://127.0.0.1:8080") },
];
