// The module `rust-anything record` imports in place of the TypeScript source (`--module`).
//
// A recording crosses as JSON, and a `VariableStore` serializes to its fields
// (`{"scopes": {<scope>: Map}, "dirty": {<scope>: Set}}`) without its prototype, so replayed as is
// every credential that reads a variable would fail with `store.get is not a function`. This module
// gives such a value its prototype back before handing it to the original, and changes nothing
// else. The Rust port reads the same field shape (`port::store_from_js`).
//
//   rust-anything record crates/preman-auth --module $PWD/crates/preman-auth/record/original.mjs \
//     --node-arg=--import=$PWD/rust/ts-source.mjs ...
import * as original from "@preman/core/auth/credentials.js";
import { VariableStore } from "@preman/core/vars/store.js";

export { SUPPORTED_AUTH_TYPES } from "@preman/core/auth/credentials.js";

const FIELDS = ["scopes", "dirty"];

function revive(store) {
  const serialized =
    store !== null &&
    typeof store === "object" &&
    !(store instanceof VariableStore) &&
    FIELDS.every((field) => Object.hasOwn(store, field));
  return serialized ? Object.setPrototypeOf(store, VariableStore.prototype) : store;
}

export function renderAuth(auth, store) {
  return original.renderAuth(auth, revive(store));
}
