/**
 * The script editor's tree is the sandbox's, path for path.
 *
 * The island may not reach the engine, so it carries a hand-written tree (record 014). The engine
 * walks its live sandbox in every script context and records what it found in
 * `crates/preman-scripts/tests/pm-surface.json`; this holds the tree to that file, so a member the
 * sandbox gains or loses fails here instead of being offered wrongly.
 */
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "bun:test";

import {
  BUILTINS,
  LIBRARIES,
  PM_SURFACE,
  REQUIRABLE,
  visibleIn,
  type Member,
  type MemberKind,
  type ScriptContext,
} from "../src/model/pmSurface.js";

const SURFACE_JSON = resolve(import.meta.dir, "../../../../crates/preman-scripts/tests/pm-surface.json");

interface Recorded {
  readonly surface: Record<string, { kind: MemberKind; in: string[] }>;
  readonly libraries: Record<string, MemberKind>;
  readonly builtins: Record<string, MemberKind>;
  readonly requirable: readonly string[];
}

const recorded = JSON.parse(readFileSync(SURFACE_JSON, "utf8")) as Recorded;

/** The four places a script runs, named as the engine's recording names them. */
type NamedContext = ScriptContext & { readonly name: string };
const CONTEXTS: readonly NamedContext[] = [
  { name: "grpc.after", protocol: "grpc", phase: "after" },
  { name: "grpc.before", protocol: "grpc", phase: "before" },
  { name: "http.after", protocol: "http", phase: "after" },
  { name: "http.before", protocol: "http", phase: "before" },
];

/** Every path in a tree with its kind; a member is reached only where all its parents are. */
function flatten(
  members: readonly Member[],
  prefix = "",
  reachable: readonly NamedContext[] = CONTEXTS,
): Map<string, { kind: MemberKind; reachable: readonly NamedContext[] }> {
  const out = new Map<string, { kind: MemberKind; reachable: readonly NamedContext[] }>();
  for (const member of members) {
    const path = prefix + member.label;
    const here = reachable.filter((context) => visibleIn(member, context));
    out.set(path, { kind: member.kind, reachable: here });
    for (const [child, entry] of flatten(member.members ?? [], `${path}.`, here)) out.set(child, entry);
  }
  return out;
}

function kinds(members: readonly Member[]): Record<string, MemberKind> {
  return Object.fromEntries([...flatten(members)].map(([path, entry]) => [path, entry.kind]));
}

describe("the script editor's tree", () => {
  it("givenTheEnginesSurface_whenTheIslandTreeIsFlattened_thenEveryPathIsTheSame", () => {
    const island = Object.fromEntries(
      [...flatten(PM_SURFACE)].map(([path, entry]) => [
        path,
        { kind: entry.kind, in: entry.reachable.map((context) => context.name).sort() },
      ]),
    );
    expect(island).toEqual(recorded.surface);
  });

  it("givenTheEnginesLibraries_whenTheIslandLibrariesAreFlattened_thenEveryPathIsTheSame", () => {
    expect(kinds(LIBRARIES)).toEqual(recorded.libraries);
  });

  it("givenTheEnginesBuiltins_whenTheIslandBuiltinsAreFlattened_thenEveryPathIsTheSame", () => {
    expect(kinds(BUILTINS)).toEqual(recorded.builtins);
  });

  it("givenTheEnginesPackages_whenCompared_thenRequirableIsTheSame", () => {
    expect([...REQUIRABLE]).toEqual([...recorded.requirable]);
  });
});
