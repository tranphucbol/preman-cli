// The api functions a scenario may call, by the name `tests/recorded.rs` dispatches on.
import { readEnvironment, writeEnvironmentValue } from "@preman/core/api/environments.js";
import { describeWorkspace } from "@preman/core/api/inspect.js";
import { lintWorkspace } from "@preman/core/api/lint.js";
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

export const FUNCTIONS = {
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
