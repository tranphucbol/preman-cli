// The api functions a scenario may call, by the name `tests/recorded.rs` dispatches on.
import { utimesSync, writeFileSync } from "node:fs";
import { readEnvironment, writeEnvironmentValue } from "@preman/core/api/environments.js";
import { describeWorkspace } from "@preman/core/api/inspect.js";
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

export const FUNCTIONS = {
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
