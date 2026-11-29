// Records the TypeScript api/ command side over scenarios, for the cargo tests to replay.
//
//   PREMAN_NATIVE=off node --import ./rust/ts-source.mjs crates/preman-api/record/record.mjs [module...]
//
// Each scenario clones a fixture workspace into a temp directory, writes the files it lists,
// creates the shared links it lists, calls one api function and records what it returned or
// threw and every file it changed. Paths are written as $ROOT (the clone), $SHARED (the shared
// proto root, PREMAN_SHARED_PROTO_ROOT for the call) and $OUT (a directory beside the clone, for
// checkouts outside the workspace), so `tests/recorded.rs` can replay them anywhere.
import {
  cpSync,
  lstatSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  readlinkSync,
  realpathSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { PremanError } from "@preman/core/errors.js";
import { FUNCTIONS } from "./functions.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const repo = join(here, "../../..");
const out = join(here, "../tests/recorded");
const FIXTURES = { ws: join(repo, "test/fixtures/ws"), "http-ws": join(repo, "test/fixtures/http-ws") };
const MODULES = ["lint", "specs", "inspect", "environments", "protos", "import", "command", "migrate"];

function place(text, dirs) {
  return text.replaceAll("$ROOT", dirs.root).replaceAll("$SHARED", dirs.shared).replaceAll("$OUT", dirs.out);
}

function placeDeep(value, dirs) {
  if (typeof value === "string") return place(value, dirs);
  if (Array.isArray(value)) return value.map((item) => placeDeep(item, dirs));
  if (value !== null && typeof value === "object") {
    return Object.fromEntries(Object.entries(value).map(([k, v]) => [place(k, dirs), placeDeep(v, dirs)]));
  }
  return value;
}

function unplace(text, dirs) {
  return text
    .replaceAll(dirs.root, "$ROOT")
    .replaceAll(dirs.shared, "$SHARED")
    .replaceAll(dirs.out, "$OUT")
    .replaceAll(dirs.tmp, "$TMP")
    .replaceAll(process.cwd(), "$CWD");
}

/** Every file and link under each root, as `{placed path: content | "-> target"}`. */
function snapshot(dirs) {
  const files = {};
  const walk = (dir) => {
    let entries;
    try {
      entries = readdirSync(dir);
    } catch {
      return;
    }
    for (const name of entries) {
      const path = join(dir, name);
      const stat = lstatSync(path);
      if (stat.isSymbolicLink()) files[path] = `-> ${readlinkSync(path)}`;
      else if (stat.isDirectory()) walk(path);
      else files[path] = readFileSync(path, "utf8");
    }
  };
  for (const root of [dirs.root, dirs.shared, dirs.out]) walk(root);
  return files;
}

function changed(before, after, dirs) {
  const written = {};
  for (const [path, content] of Object.entries(after)) {
    if (before[path] !== content) written[unplace(path, dirs)] = unplace(content, dirs);
  }
  for (const path of Object.keys(before)) {
    if (!(path in after)) written[unplace(path, dirs)] = null;
  }
  return Object.fromEntries(Object.entries(written).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)));
}

function setUp(scenario) {
  const tmp = realpathSync(mkdtempSync(join(tmpdir(), "preman-rec-")));
  const dirs = { tmp, root: join(tmp, "ws"), shared: join(tmp, "shared"), out: join(tmp, "out") };
  if (scenario.fixture === null) mkdirSync(dirs.root);
  else cpSync(FIXTURES[scenario.fixture ?? "ws"], dirs.root, { recursive: true });
  for (const [where, content] of Object.entries(scenario.files ?? {})) {
    const path = where.startsWith("$") ? place(where, dirs) : join(dirs.root, where);
    if (content === null) {
      rmSync(path, { recursive: true, force: true });
      continue;
    }
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, place(content, dirs));
  }
  for (const [name, target] of Object.entries(scenario.links ?? {})) {
    mkdirSync(dirs.shared, { recursive: true });
    symlinkSync(place(target, dirs), join(dirs.shared, name));
  }
  return dirs;
}

function errorOf(cause, dirs) {
  if (!(cause instanceof PremanError)) throw cause;
  return {
    message: unplace(cause.message, dirs),
    details: cause.details.map((line) => unplace(line, dirs)),
    exitCode: cause.exitCode,
  };
}

async function record(module, scenario) {
  const dirs = setUp(scenario);
  process.env.PREMAN_SHARED_PROTO_ROOT = dirs.shared;
  const fn = FUNCTIONS[scenario.call.fn];
  if (fn === undefined) throw new Error(`${module}: no function ${scenario.call.fn}`);
  const before = snapshot(dirs);
  const line = { name: scenario.name, ...scenario };
  try {
    const result = await fn(...placeDeep(scenario.call.args ?? [], dirs));
    line.result = JSON.parse(unplace(JSON.stringify(result ?? null), dirs));
  } catch (cause) {
    line.error = errorOf(cause, dirs);
  }
  line.written = changed(before, snapshot(dirs), dirs);
  rmSync(dirs.tmp, { recursive: true, force: true });
  return line;
}

const wanted = process.argv.slice(2);
mkdirSync(out, { recursive: true });
for (const module of wanted.length > 0 ? wanted : MODULES) {
  let scenarios;
  try {
    ({ SCENARIOS: scenarios } = await import(`./scenarios/${module}.mjs`));
  } catch (cause) {
    if (cause.code === "ERR_MODULE_NOT_FOUND" && wanted.length === 0) continue;
    throw cause;
  }
  const lines = [];
  for (const scenario of scenarios) lines.push(JSON.stringify(await record(module, scenario)));
  writeFileSync(join(out, `${module}.jsonl`), `${lines.join("\n")}\n`);
  const failed = lines.filter((l) => JSON.parse(l).error !== undefined).length;
  console.log(`${module}: ${lines.length} scenarios (${failed} threw)`);
}
