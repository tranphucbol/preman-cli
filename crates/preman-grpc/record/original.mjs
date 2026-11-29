// The module `rust-anything record` imports in place of the TypeScript source (`--module`).
//
// A recording crosses as JSON, which costs four things this module gives back and nothing else:
//
// - a `VariableStore` serializes to its fields without its prototype; it gets it back, as in
//   core-http-rs's adapter;
// - `applyGrpcAuth` answers by mutating a `PropertyList`, which crosses as its rows. The adapter
//   builds the list call.ts builds and returns the rows it was left with next to the warnings;
// - `resolveMethod` and `resolveGrpcCall` take `includeDirsFor`, a function; the adapter takes
//   `includeDirs`, the list every path resolves to, and builds the function;
// - a resolved method holds grpc-js serializers, which do not cross. The adapter reports the
//   method's summary and runs the serializers on the probes the case names (`encode`: request
//   values -> hex, `decode`: response hex -> `JSON.stringify(value, null, 2)`), so the recording
//   holds the protobufjs conversion both ways too. A probe that throws reports `{error}`.
//
//   rust-anything record crates/preman-grpc --module $PWD/crates/preman-grpc/record/original.mjs \
//     --node-arg=--import=$PWD/rust/ts-source.mjs ...
import * as auth from "@preman/core/grpc/auth.js";
import * as call from "@preman/core/grpc/call.js";
import * as schema from "@preman/core/grpc/schema.js";
import { PropertyList } from "@preman/core/scripts/property-list.js";
import { VariableStore } from "@preman/core/vars/store.js";

export { parseMessageBody } from "@preman/core/grpc/message.js";
export { splitMethodPath, listMethods, isServiceDefinition } from "@preman/core/grpc/schema.js";
export { parseAuthority, shouldUseTls, readLocalGrpcPort, resolveTarget } from "@preman/core/grpc/target.js";

const FIELDS = ["scopes", "dirty"];
const METADATA_LIST_OPTIONS = { caseInsensitive: true, label: "request metadata" };

function revive(store) {
  const serialized =
    store !== null &&
    typeof store === "object" &&
    !(store instanceof VariableStore) &&
    FIELDS.every((field) => Object.hasOwn(store, field));
  return serialized ? Object.setPrototypeOf(store, VariableStore.prototype) : store;
}

function rows(list) {
  return list.all().map((entry) => ({ key: entry.key, value: entry.value, disabled: entry.disabled === true }));
}

export function applyGrpcAuth(options) {
  const metadata = new PropertyList(options.metadata ?? [], METADATA_LIST_OPTIONS);
  const warnings = auth.applyGrpcAuth({ ...options, metadata, store: revive(options.store) });
  return { warnings, metadata: rows(metadata) };
}

function probe(run) {
  try {
    return run();
  } catch (error) {
    return { error: error instanceof Error ? error.message : String(error) };
  }
}

function methodSummary(method, options) {
  const { definition } = method;
  return {
    serviceName: method.serviceName,
    methodName: method.methodName,
    source: method.source,
    protoPath: method.protoPath,
    warnings: method.warnings,
    path: definition.path,
    requestStream: definition.requestStream,
    responseStream: definition.responseStream,
    encoded: (options.encode ?? []).map((value) => probe(() => definition.requestSerialize(value).toString("hex"))),
    decoded: (options.decode ?? []).map((hex) =>
      probe(() => JSON.stringify(definition.responseDeserialize(Buffer.from(hex, "hex")), null, 2)),
    ),
  };
}

export function resolveMethod(options) {
  const includeDirs = options.includeDirs ?? [];
  const method = schema.resolveMethod({ ...options, includeDirsFor: () => includeDirs });
  return methodSummary(method, options);
}

export function resolveGrpcCall(options) {
  const includeDirs = options.includeDirs ?? [];
  const resolved = call.resolveGrpcCall({
    ...options,
    store: revive(options.store),
    includeDirsFor: () => includeDirs,
  });
  return {
    target: resolved.target,
    methodPath: resolved.methodPath,
    metadata: resolved.metadata,
    message: resolved.message,
    auth: resolved.auth,
    warnings: resolved.warnings,
    method: methodSummary(resolved.method, options),
  };
}
