// The api functions a scenario may call, by the name `tests/recorded.rs` dispatches on.
import { utimesSync, writeFileSync } from "node:fs";
import { PremanError } from "@preman/core/errors.js";
import { copySelection } from "@preman/core/api/command.js";
import { readEnvironment, writeEnvironmentValue } from "@preman/core/api/environments.js";
import { describeWorkspace } from "@preman/core/api/inspect.js";
import { applyImportPlan, planImport } from "@preman/core/api/import.js";
import { lintWorkspace } from "@preman/core/api/lint.js";
import { migrateThroughProxy } from "@preman/core/api/migrate.js";
import { ProtoCache } from "@preman/core/api/protos.js";
import {
  applySpecPlan,
  collectProtoFiles,
  describeSpecs,
  isProtoFile,
  linkCheckout,
  planSpecConversion,
  planSpecs,
  removeSpec,
} from "@preman/core/api/specs.js";

/** Moves a file's mtime well past the first load, so a cache that compares it must reload. */
const LATER = new Date(Date.UTC(2030, 0, 1));

const importArgs = (root, text, format, parentDir) => ({
  root,
  text,
  format: format ?? undefined,
  parentDir: parentDir ?? undefined,
});

/**
 * `copySelection` with JSON-shaped options: an absent key is `undefined`, and `env` keeps its
 * three values (absent asks, `null` is none, a string names one).
 */
const copyArgs = (dir, options) => ({
  dir,
  selector: options.selector,
  env: options.env,
  url: options.url,
  tls: options.tls,
  tlsCerts: options.tlsCerts ?? {},
  certBaseDir: options.certBaseDir ?? dir,
  vars: options.vars ?? {},
  workingDir: options.workingDir,
  insecureFileRead: options.insecureFileRead ?? false,
  draft: options.draft,
});

/** The route a proxy call takes in a scenario's table; the call log adds the entity type. */
const routeKey = (call) => `${call.service} ${call.path}`;

/**
 * A `ProxyClient` over a table of `"service path" -> {payload} | {error}`, recording every call. A
 * missing route is a transport failure, so a walk that asks for something unplanned shows up.
 */
function tableProxy(routes, calls) {
  return async (call) => {
    const key = routeKey(call);
    calls.push(call.entityType === undefined ? key : `${key} ${call.entityType}`);
    const route = routes[key];
    if (route === undefined) throw new PremanError(`no route for ${key}`, { exitCode: 2 });
    if (route.error !== undefined) {
      const { message, details, exitCode } = route.error;
      throw new PremanError(message, { exitCode, details });
    }
    return route.payload;
  };
}

/**
 * `migrateThroughProxy` against a table proxy. Calls are sorted: the walk runs eight at a time,
 * so their order is the scheduler's; the progress reports keep theirs.
 */
async function migrateThrough(target, routes, workspace, dryRun) {
  const calls = [];
  const progress = [];
  const outcome = await migrateThroughProxy(tableProxy(routes, calls), {
    workspace,
    target,
    dryRun,
    onProgress: (report) => progress.push({ ...report, total: report.total ?? null }),
  });
  return { outcome, progress, calls: calls.sort() };
}

export const FUNCTIONS = {
  migrateThroughProxy: migrateThrough,
  copySelection: (dir, options) => copySelection(copyArgs(dir, options ?? {})),
  planImport: (root, text, format, parentDir) => planImport(importArgs(root, text, format, parentDir)),
  /** Plans, then applies that plan into `parentDir`, under `name` when one is given. */
  planAndApplyImport: (root, text, format, parentDir, name) => {
    const plan = planImport(importArgs(root, text, format, parentDir));
    return { plan, ...applyImportPlan({ root, parentDir, plan, name: name ?? undefined }) };
  },
  protoIndex: (dir) => new ProtoCache(dir).index(),
  protoSkeleton: (dir, methodPath, tokens) => new ProtoCache(dir).skeleton(methodPath, tokens ?? []),
  /** Index, change files (null keeps the mtime; a string rewrites and moves it), index again. */
  protoIndexTwice: (dir, edits) => {
    const cache = new ProtoCache(dir);
    const before = cache.index();
    for (const [file, content] of Object.entries(edits)) {
      writeFileSync(file, content);
      utimesSync(file, LATER, LATER);
    }
    return { before, after: cache.index() };
  },
  readEnvironment: (dir, name) => readEnvironment(dir, name ?? undefined),
  writeEnvironmentValue: (dir, name, key, value) => writeEnvironmentValue(dir, name ?? undefined, key, value),
  describeWorkspace,
  lintWorkspace,
  describeSpecs,
  collectProtoFiles,
  isProtoFile,
  linkCheckout: (name, target, repoint) => linkCheckout(name, target, { repoint }),
  planSpecs: (dir, files, options) => planSpecs(dir, files, options ?? {}),
  planSpecConversion: (dir, options) => planSpecConversion(dir, options ?? {}),
  removeSpec,
  /** Plans, then applies what was planned: the plan is the TypeScript's own, not a recorded one. */
  planAndApplySpecs: (dir, files, options) => applySpecPlan(dir, planSpecs(dir, files, options ?? {})),
  convertAndApplySpecs: (dir, options) => applySpecPlan(dir, planSpecConversion(dir, options ?? {})),
};
