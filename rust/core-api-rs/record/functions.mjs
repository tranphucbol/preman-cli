// The api functions a scenario may call, by the name `tests/recorded.rs` dispatches on.
import { utimesSync, writeFileSync } from "node:fs";
import { copySelection } from "@preman/core/api/command.js";
import { readEnvironment, writeEnvironmentValue } from "@preman/core/api/environments.js";
import { describeWorkspace } from "@preman/core/api/inspect.js";
import { applyImportPlan, planImport } from "@preman/core/api/import.js";
import { lintWorkspace } from "@preman/core/api/lint.js";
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

export const FUNCTIONS = {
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
