// Records what Electron's engine host answers for the proto, specs, command and report calls on
// a copy of tests/fixtures/ws, as the golden file `apps/desktop/src/live.rs`'s tests compare the Rust
// host's answers with. Paths under the copy are written as `<root>`, the shared root as
// `<shared>`, this checkout as `<repo>`, and a `{{$guid}}`'s value as `<guid>`.
//   PREMAN_NATIVE=off node --experimental-transform-types --import ./rust/ts-source.mjs \
//     apps/desktop/scripts/record-host-protos.ts
import { cpSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

import { createEngineHost } from "@preman/desktop/engine/host.js";
import type { EngineRequest } from "@preman/desktop/engine/protocol.js";

const ECHO = "postman/collections/payment/Echo.request.yaml";
const OUT = new URL("../src/testdata/host-protos.json", import.meta.url);
const REPO = fileURLToPath(new URL("../../..", import.meta.url)).replace(/\/$/, "");
const GUID = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g;

const dir = mkdtempSync(join(tmpdir(), "preman-host-"));
const shared = mkdtempSync(join(tmpdir(), "preman-shared-"));
process.env.PREMAN_SHARED_PROTO_ROOT = shared;
cpSync(new URL("../../../tests/fixtures/ws", import.meta.url), join(dir, "ws"), { recursive: true });
const root = realpathSync(join(dir, "ws"));

const requests: Omit<EngineRequest, "id">[] = [
  { kind: "list-methods", nodeId: ECHO },
  { kind: "list-methods" },
  { kind: "message-skeleton", methodPath: "test.echo.EchoService.Echo", environment: "LOCAL", at: ECHO },
  { kind: "message-skeleton", methodPath: "test.echo.EchoService.Echo", environment: null, at: null },
  { kind: "message-skeleton", methodPath: "test.echo.Nope.Echo", environment: null, at: null },
  { kind: "specs" },
  { kind: "collect-protos", dir: join(root, "src") },
  { kind: "plan-command", nodeId: ECHO, environment: "LOCAL" },
  { kind: "plan-command", nodeId: ECHO, environment: null, draft: { text: "$kind: http-request\nname: Draft\nurl: https://example.test/{{path}}\nmethod: POST\n" } },
  { kind: "plan-command", nodeId: ECHO, draft: { text: "url: [" } },
  {
    kind: "plan-command",
    nodeId: ECHO,
    environment: null,
    draft: { data: { $kind: "http-request", name: "Draft", url: "https://example.test/{{$guid}}", method: "POST" } },
  },
  { kind: "plan-command", nodeId: ECHO, environment: null, draft: { text: "" } },
  { kind: "run-report", runId: "run-1", format: "json" },
] as Omit<EngineRequest, "id">[];

const host = createEngineHost({ root, post: () => undefined, log: () => undefined });
const answers = [];
for (const [index, request] of requests.entries()) {
  const response = await host.handle({ id: index + 1, ...request } as EngineRequest);
  answers.push({ request, response });
}
host.dispose();

const text = JSON.stringify(answers, null, 2)
  .replaceAll(root, "<root>")
  .replaceAll(realpathSync(shared), "<shared>")
  .replaceAll(shared, "<shared>")
  .replaceAll(REPO, "<repo>")
  .replace(GUID, "<guid>");
writeFileSync(OUT, `${text}\n`);
rmSync(dir, { recursive: true, force: true });
rmSync(shared, { recursive: true, force: true });
