// Runs the TypeScript sources under plain Node (which strips types itself) so rust-anything can
// profile and record them where they are written, not in the bundle. Resolves what vitest's
// aliases and tsconfig `paths` resolve: `@preman/<pkg>/x.js` and sibling `./x.js` to `.ts`.
//   node --import ./rust/ts-source.mjs packages/cli/src/bin.ts <args>
import { existsSync } from "node:fs";
import { register } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");

const hooks = `
import { existsSync } from "node:fs";
import { fileURLToPath, pathToFileURL } from "node:url";
const ROOT = ${JSON.stringify(ROOT)};
const ALIAS = /^@preman\\/(core|cli|desktop)(?:\\/(.*))?$/;
const toTs = (path) => (path.endsWith(".js") && !existsSync(path) && existsSync(path.slice(0, -3) + ".ts") ? path.slice(0, -3) + ".ts" : path);
export async function resolve(specifier, context, next) {
  const alias = ALIAS.exec(specifier);
  if (alias) {
    const file = alias[2] === undefined ? ROOT + "/packages/" + alias[1] + "/src/index.ts" : toTs(ROOT + "/packages/" + alias[1] + "/src/" + alias[2]);
    return next(pathToFileURL(file).href, context);
  }
  if ((specifier.startsWith("./") || specifier.startsWith("../")) && context.parentURL?.startsWith("file:")) {
    const file = toTs(fileURLToPath(new URL(specifier, context.parentURL)));
    return next(pathToFileURL(file).href, context);
  }
  return next(specifier, context);
}
`;

void existsSync;
register(`data:text/javascript,${encodeURIComponent(hooks)}`, pathToFileURL(ROOT + "/"));
