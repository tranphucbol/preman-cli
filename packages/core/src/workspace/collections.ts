import { existsSync, readFileSync, readdirSync } from "node:fs";
import { basename, join } from "node:path";
import { parse as parseYaml } from "yaml";
import { PremanError } from "@preman/core/errors.js";
import { loadNative } from "@preman/core/native/load.js";
import { readGroupDefinition } from "./definitions.js";
import type { GroupDefinition } from "./definitions.js";
import type { Workspace } from "./discover.js";
import { nodeIdFor } from "./paths.js";

const REQUEST_SUFFIX = ".request.yaml";
const RESOURCES_DIR = ".resources";
const COLLECTIONS_DIR = "collections";

export interface RequestEntry {
  /** Absolute path of the `*.request.yaml` file. */
  filePath: string;
  /**
   * Posix path relative to the workspace root, e.g.
   * `postman/collections/payment/Echo.request.yaml`. The same string as `CatalogNode.id`.
   *
   * The only field here that is guaranteed unique, and that is why it exists. `name` is
   * whatever the YAML declares and `path` is the chain of those declared names, so two
   * sibling requests can share both — preman's own import writes `Echo (2).request.yaml`
   * while keeping `name: Echo`, exactly as Postman allows. When that happens `path` can no
   * longer tell the two apart, and a selector, a picker row and an ambiguity error all need
   * something that can.
   */
  file: string;
  /** `name` from the YAML, falling back to the filename. */
  name: string;
  /** e.g. `grpc-request`, `http-request`. */
  kind: string;
  /** Postman sort key; missing values sort last. */
  order: number | undefined;
  /** Owning collection display name. */
  collection: string;
  /** Nested folder display names between collection and request. */
  folders: string[];
  /** Slash-joined `collection/folders.../name`, used for lookup and display. */
  path: string;
  /** Collection first, then each folder outermost to innermost. Never empty. */
  ancestors: GroupDefinition[];
  /**
   * The badge an interface shows beside the name: the HTTP verb, or the trailing
   * segment of a gRPC `methodPath`. Absent for kinds with nothing to show.
   */
  label?: string;
}

const HTTP_KIND = "http-request";
const GRPC_KIND = "grpc-request";
const DEFAULT_HTTP_METHOD = "GET";
/** What core makes of a declared but empty `auth.type`; see `renderAuth`. */
const NO_AUTH_TYPE = "noauth";

function readLabel(kind: string, raw: Record<string, unknown>): string | undefined {
  if (kind === HTTP_KIND) {
    return (typeof raw.method === "string" && raw.method.length > 0 ? raw.method : DEFAULT_HTTP_METHOD).toUpperCase();
  }
  if (kind === GRPC_KIND && typeof raw.methodPath === "string") {
    return raw.methodPath.split(".").pop();
  }
  return undefined;
}

/**
 * The declared `auth.type`, normalised, or `undefined` when no block is declared at all.
 *
 * The distinction matters more than the value: a missing block is what `resolveAuth` walks the
 * ancestor chain for, while a block with an empty `type` is `noauth` and stops the walk. So an
 * empty type is reported as the word core makes of it rather than as the absence.
 */
export function authTypeOf(raw: unknown): string | undefined {
  if (typeof raw !== "object" || raw === null || Array.isArray(raw)) return undefined;
  const declared = (raw as Record<string, unknown>).type;
  const type = typeof declared === "string" ? declared.trim().toLowerCase() : "";
  return type.length === 0 ? NO_AUTH_TYPE : type;
}

export interface RequestHeader {
  name: string;
  kind: string;
  order: number | undefined;
  label: string | undefined;
  /** See {@link authTypeOf}. */
  auth: string | undefined;
}

/**
 * The fields needed to place and label a request without interpreting it.
 *
 * Deliberately parses the whole document and keeps five fields: the parse is the
 * expensive part and a second reader would drift from this one's fallbacks. `auth` is
 * the type only, for the reason `CatalogNode.auth` gives.
 */
export function readRequestHeader(filePath: string): RequestHeader {
  const fallbackName = basename(filePath).slice(0, -REQUEST_SUFFIX.length);
  let raw: Record<string, unknown>;
  try {
    raw = (parseYaml(readFileSync(filePath, "utf8")) ?? {}) as Record<string, unknown>;
  } catch (cause) {
    throw new PremanError(`failed to parse ${filePath}: ${(cause as Error).message}`);
  }
  const kind = typeof raw.$kind === "string" ? raw.$kind : "unknown";
  return {
    name: typeof raw.name === "string" && raw.name.length > 0 ? raw.name : fallbackName,
    kind,
    order: typeof raw.order === "number" ? raw.order : undefined,
    label: readLabel(kind, raw),
    auth: authTypeOf(raw.auth),
  };
}

/** The crate under `crates/` that ports {@link readRequestHeader}, recorded against it. */
const REQUEST_HEADER_CRATE = "preman-read-request-header";

interface RequestHeaderPort {
  readRequestHeader(filePath: string): RequestHeader;
}

const requestHeaderPort = loadNative<RequestHeaderPort>(REQUEST_HEADER_CRATE);

/**
 * What every caller reads a header through: the Rust port when this build has one, else
 * {@link readRequestHeader}. The port is the hot path of opening a workspace and of `lint`, and
 * answers every case recorded from the TypeScript (ADR 062).
 *
 * `readRequestHeader` stays the reference the port is recorded and diffed against, so it is kept
 * whole rather than wrapped. The port's failures arrive as plain `Error`s with the same message;
 * they become a `PremanError` here, which is what the TypeScript throws and what callers catch.
 */
export const readHeader: (filePath: string) => RequestHeader =
  requestHeaderPort === undefined
    ? readRequestHeader
    : (filePath) => {
        try {
          return requestHeaderPort.readRequestHeader(filePath);
        } catch (cause) {
          throw new PremanError((cause as Error).message);
        }
      };

/** The two keys Postman sorts siblings by, for anything that has them. */
export interface Ordered {
  order: number | undefined;
  name: string;
}

/**
 * One entry at a level of the tree: a request, or a folder to descend into.
 * Both carry the two keys Postman sorts siblings by.
 */
interface Sibling extends Ordered {
  emit: (out: RequestEntry[]) => void;
}

/**
 * Postman sibling order: `order` ascending with missing last, then name.
 *
 * Exported because the catalog walks the same tree for a different shape, and two
 * comparators would eventually disagree about where a request sits.
 */
export function compareOrderThenName(a: Ordered, b: Ordered): number {
  const ao = a.order ?? Number.POSITIVE_INFINITY;
  const bo = b.order ?? Number.POSITIVE_INFINITY;
  if (ao !== bo) return ao - bo;
  return a.name.localeCompare(b.name);
}

function walk(root: string, dir: string, ancestors: GroupDefinition[], out: RequestEntry[]): void {
  const parent = ancestors[ancestors.length - 1]!;
  const siblings: Sibling[] = [];

  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    if (entry.name === RESOURCES_DIR || entry.name.startsWith(".")) continue;
    const full = join(dir, entry.name);

    if (entry.isDirectory()) {
      // Depth decides `kind`, not `$kind`: real workspaces write `$kind: collection`
      // on folders too, so the file cannot discriminate.
      const definition = readGroupDefinition(full, parent.path, "folder");
      siblings.push({
        order: definition.order,
        name: definition.name,
        emit: (target) => walk(root, full, [...ancestors, definition], target),
      });
      continue;
    }
    if (!entry.isFile() || !entry.name.endsWith(REQUEST_SUFFIX)) continue;

    const header = readHeader(full);
    const [collection, ...folders] = ancestors;
    const request: RequestEntry = {
      filePath: full,
      file: nodeIdFor(root, full),
      name: header.name,
      kind: header.kind,
      order: header.order,
      collection: collection!.name,
      folders: folders.map((folder) => folder.name),
      path: `${parent.path}/${header.name}`,
      ancestors,
      label: header.label,
    };
    siblings.push({ order: header.order, name: header.name, emit: (target) => target.push(request) });
  }

  siblings.sort(compareOrderThenName);
  for (const sibling of siblings) sibling.emit(out);
}

/**
 * All requests in the workspace, in Postman run order.
 *
 * Run order is a tree walk, not a flat sort: at every level requests and
 * subfolders interleave by `order`, so a folder with `order: 1000` runs before a
 * sibling request with `order: 3000`.
 */
export function listRequests(ws: Workspace): RequestEntry[] {
  const collectionsDir = join(ws.postmanDir, COLLECTIONS_DIR);
  if (!existsSync(collectionsDir)) return [];

  const collections: Sibling[] = [];
  for (const entry of readdirSync(collectionsDir, { withFileTypes: true })) {
    if (!entry.isDirectory() || entry.name.startsWith(".")) continue;
    const dir = join(collectionsDir, entry.name);
    const definition = readGroupDefinition(dir, undefined, "collection");
    collections.push({
      order: definition.order,
      name: definition.name,
      emit: (target) => walk(ws.root, dir, [definition], target),
    });
  }

  collections.sort(compareOrderThenName);
  const out: RequestEntry[] = [];
  for (const collection of collections) collection.emit(out);
  return out;
}

export interface RequestGroup {
  /** Slash-joined `collection/folders...`, e.g. `payment` or `payment/nested`. */
  path: string;
  /** Display name of the deepest segment. */
  name: string;
  kind: "collection" | "folder";
  /** The group's own `.resources/definition.yaml`: scripts, auth and `order`. */
  definition: GroupDefinition;
  /** Every request beneath the group, nested folders included, in run order. */
  requests: RequestEntry[];
}

/**
 * Every collection and folder that holds at least one request, keyed by path.
 *
 * A request contributes to each of its ancestors, so `payment/nested/Deep Echo`
 * produces both a `payment` group and a `payment/nested` group. `requests` keeps
 * the incoming order, which {@link listRequests} has already sorted into run order.
 */
export function listGroups(requests: RequestEntry[]): RequestGroup[] {
  const byPath = new Map<string, RequestGroup>();

  for (const request of requests) {
    for (const ancestor of request.ancestors) {
      let group = byPath.get(ancestor.path);
      if (group === undefined) {
        group = {
          path: ancestor.path,
          name: ancestor.name,
          kind: ancestor.kind,
          definition: ancestor,
          requests: [],
        };
        byPath.set(ancestor.path, group);
      }
      group.requests.push(request);
    }
  }

  return [...byPath.values()].sort((a, b) => a.path.localeCompare(b.path));
}

export interface ResolveResult {
  match: RequestEntry | undefined;
  /** Populated when the selector was ambiguous. */
  candidates: RequestEntry[];
}

/**
 * Resolve a user selector against the request list.
 *
 * Tries, in order: exact full path, exact name, path suffix, then substring —
 * all case-insensitive. Stops at the first tier that produces any match so a
 * precise selector is never diluted by fuzzy hits.
 */
export function resolveRequest(requests: RequestEntry[], selector: string): ResolveResult {
  const needle = selector.trim().toLowerCase();
  if (needle.length === 0) return { match: undefined, candidates: [] };

  const tiers: Array<(r: RequestEntry) => boolean> = [
    (r) => r.path.toLowerCase() === needle,
    (r) => r.name.toLowerCase() === needle,
    (r) => r.path.toLowerCase().endsWith(`/${needle}`),
    (r) => r.path.toLowerCase().includes(needle),
  ];

  for (const predicate of tiers) {
    const hits = requests.filter(predicate);
    if (hits.length === 1) return { match: hits[0], candidates: hits };
    if (hits.length > 1) return { match: undefined, candidates: hits };
  }
  return { match: undefined, candidates: [] };
}

/** What a selector resolved to: one request, or a whole collection/folder. */
export type RunTarget = { kind: "request"; entry: RequestEntry } | { kind: "group"; group: RequestGroup };

export function targetPath(target: RunTarget): string {
  return target.kind === "request" ? target.entry.path : target.group.path;
}

/** Human label used in pickers and ambiguity errors. */
export function targetLabel(target: RunTarget): string {
  if (target.kind === "request") {
    return target.entry.kind === "grpc-request" ? target.entry.path : `${target.entry.path} (${target.entry.kind})`;
  }
  const { group } = target;
  const count = group.requests.length;
  return `${group.path} (${group.kind}, ${count} ${count === 1 ? "request" : "requests"})`;
}

const SOLE_OCCURRENCE = 1;
const NO_OCCURRENCE = 0;

/**
 * Labels for a set of candidates, every one of them distinct.
 *
 * {@link targetLabel} cannot do this on its own, and not because it is missing information:
 * whether two rows read the same is a property of the pair, and it is handed one target. Two
 * sibling requests that declare the same `name` have the same `path`, so an ambiguity error
 * built from `targetLabel` alone lists the selector back to the reader twice and gives them
 * nothing to type — the worst kind of error, one that is right and useless.
 *
 * Only the colliding rows carry their file, so the common case stays as short as it was. The
 * file is printed workspace-relative because that is both the shortest unambiguous name for
 * it and, since {@link resolveSelector}'s first tier, a selector that will run it.
 */
export function targetLabels(targets: readonly RunTarget[]): string[] {
  const labels = targets.map(targetLabel);
  const counts = new Map<string, number>();
  for (const label of labels) counts.set(label, (counts.get(label) ?? NO_OCCURRENCE) + SOLE_OCCURRENCE);

  return labels.map((label, index) => {
    if (counts.get(label) === SOLE_OCCURRENCE) return label;
    const target = targets[index]!;
    // A group's path is its identity — two groups cannot collide without being one group,
    // because `listGroups` keys them by path — so only a request has a file to fall back on.
    return target.kind === "request" ? `${label}  ${target.entry.file}` : label;
  });
}

export interface SelectorResolution {
  target: RunTarget | undefined;
  /** Populated when the selector matched more than one thing. */
  candidates: RunTarget[];
}

const WINDOWS_SEPARATOR = /\\/g;
const POSIX_SEPARATOR = "/";

/**
 * Whether a selector names this request's file.
 *
 * Matched against the absolute path so that the absolute path, the workspace-relative one and
 * any tail of either all resolve — a reader who copied a row out of an ambiguity error, one who
 * tab-completed a path in their shell, and the desktop, which knows the exact file and should
 * never have to describe it by name.
 */
function namesFile(entry: RequestEntry, needle: string): boolean {
  const file = entry.filePath.replace(WINDOWS_SEPARATOR, POSIX_SEPARATOR).toLowerCase();
  return file === needle || file.endsWith(`${POSIX_SEPARATOR}${needle}`);
}

/**
 * Resolve a selector to a single request or to a collection/folder to run whole.
 *
 * Tiers, stopping at the first that produces any match: request file, exact request path,
 * exact group path, exact request name, exact group name, request path suffix,
 * group path suffix, then request substring. Groups deliberately stop before the
 * substring tier — `preman run pay` should still mean the one request whose path
 * contains `pay`, not silently fan out to a whole collection.
 *
 * The file tier is first because it is the only selector that cannot be ambiguous, and it is
 * guarded by the suffix because a display name never ends in `.request.yaml`: a workspace with
 * no duplicate names never reaches it, and one with duplicates has no other way to say which.
 */
export function resolveSelector(requests: RequestEntry[], selector: string): SelectorResolution {
  const needle = selector.trim().toLowerCase();
  if (needle.length === 0) return { target: undefined, candidates: [] };

  const groups = listGroups(requests);
  const asRequest = (entry: RequestEntry): RunTarget => ({ kind: "request", entry });
  const asGroup = (group: RequestGroup): RunTarget => ({ kind: "group", group });
  const file = needle.replace(WINDOWS_SEPARATOR, POSIX_SEPARATOR);

  const tiers: Array<() => RunTarget[]> = [
    () => (file.endsWith(REQUEST_SUFFIX) ? requests.filter((r) => namesFile(r, file)).map(asRequest) : []),
    () => requests.filter((r) => r.path.toLowerCase() === needle).map(asRequest),
    () => groups.filter((g) => g.path.toLowerCase() === needle).map(asGroup),
    () => requests.filter((r) => r.name.toLowerCase() === needle).map(asRequest),
    () => groups.filter((g) => g.name.toLowerCase() === needle).map(asGroup),
    () => requests.filter((r) => r.path.toLowerCase().endsWith(`/${needle}`)).map(asRequest),
    () => groups.filter((g) => g.path.toLowerCase().endsWith(`/${needle}`)).map(asGroup),
    () => requests.filter((r) => r.path.toLowerCase().includes(needle)).map(asRequest),
  ];

  for (const tier of tiers) {
    const hits = tier();
    if (hits.length === 1) return { target: hits[0], candidates: hits };
    if (hits.length > 1) return { target: undefined, candidates: hits };
  }
  return { target: undefined, candidates: [] };
}
