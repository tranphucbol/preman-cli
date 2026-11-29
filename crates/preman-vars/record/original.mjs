// The module `rust-anything record` imports in place of the TypeScript source (`--module`).
//
// A recording crosses as JSON, and a `VariableStore` serializes to its fields
// (`{"scopes": {<scope>: Map}, "dirty": {<scope>: Set}}`) without its prototype, so replayed as is
// every call that reads a variable would fail with `store.get is not a function`. This module gives
// such a value its prototype back before handing it to the original, and changes nothing else:
// any other `store` reaches the original untouched, failures included. The Rust port reads the
// same field shape (`port::store_from_js`).
//
//   rust-anything record crates/preman-vars --module crates/preman-vars/record/original.mjs \
//     --node-arg=--import=<abs>/rust/ts-source.mjs ...
import * as original from "@preman/core/vars/interpolate.js";
import { VariableStore } from "@preman/core/vars/store.js";

export { VariableStore };
export { Template, resolveList, resolveListAgain } from "@preman/core/vars/template.js";

const FIELDS = ["scopes", "dirty"];

function revive(store) {
  const serialized =
    store !== null &&
    typeof store === "object" &&
    !(store instanceof VariableStore) &&
    FIELDS.every((field) => Object.hasOwn(store, field));
  return serialized ? Object.setPrototypeOf(store, VariableStore.prototype) : store;
}

export function interpolate(text, store, ...rest) {
  return original.interpolate(text, revive(store), ...rest);
}

export function interpolateStrict(text, store, ...rest) {
  return original.interpolateStrict(text, revive(store), ...rest);
}
