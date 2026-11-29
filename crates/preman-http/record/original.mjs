// The module `rust-anything record` imports in place of the TypeScript source (`--module`).
//
// A recording crosses as JSON, which costs three things this module gives back and nothing else:
//
// - a `VariableStore` serializes to its fields (`{"scopes": {<scope>: Map}, "dirty": {...}}`)
//   without its prototype; it gets the prototype back, as in core-auth-rs's adapter;
// - a `URL` has no own keys, so it crosses as a string (its `href`) both ways;
// - `applyAuth`, `setHeaderIfAbsent`, `replaceHeader` and `mergeQuery` answer by mutating an
//   argument, which a recorded result does not show. Each returns what it mutated next to what
//   it returned, so the port is held to the mutation too.
//
//   rust-anything record crates/preman-http --module $PWD/crates/preman-http/record/original.mjs \
//     --node-arg=--import=$PWD/rust/ts-source.mjs ...
import * as auth from "@preman/core/http/auth.js";
import * as body from "@preman/core/http/body.js";
import * as cookies from "@preman/core/http/cookies.js";
import * as headers from "@preman/core/http/headers.js";
import * as query from "@preman/core/http/query.js";
import * as target from "@preman/core/http/target.js";
import { VariableStore } from "@preman/core/vars/store.js";

export { serializeUrlencoded, readRequestBody } from "@preman/core/http/body.js";
export {
  normalizeKeyValues,
  findHeader,
  hasHeader,
  dropEmptyValues,
  toOutgoingHeaders,
} from "@preman/core/http/headers.js";
export { isEventStream, SseParser } from "@preman/core/http/sse.js";
export { pathPortion } from "@preman/core/http/target.js";

const FIELDS = ["scopes", "dirty"];

function revive(store) {
  const serialized =
    store !== null &&
    typeof store === "object" &&
    !(store instanceof VariableStore) &&
    FIELDS.every((field) => Object.hasOwn(store, field));
  return serialized ? Object.setPrototypeOf(store, VariableStore.prototype) : store;
}

export function applyAuth(options) {
  const url = new URL(options.url);
  const warnings = auth.applyAuth({ ...options, url, store: revive(options.store) });
  return { warnings, headers: options.headers, url: url.href };
}

export function renderBody(requestBody, store) {
  return body.renderBody(requestBody, revive(store));
}

export function setHeaderIfAbsent(list, name, value) {
  headers.setHeaderIfAbsent(list, name, value);
  return list;
}

export function replaceHeader(list, name, value) {
  const displaced = headers.replaceHeader(list, name, value);
  return { displaced, headers: list };
}

export function mergeQuery(href, params) {
  const url = new URL(href);
  const skipped = query.mergeQuery(url, params);
  return { skipped, url: url.href };
}

export function resolveHttpUrl(options) {
  const resolved = target.resolveHttpUrl(options);
  return { ...resolved, url: resolved.url.href };
}

export class CookieJar extends cookies.CookieJar {
  storeFrom(href, setCookieHeaders) {
    return super.storeFrom(new URL(href), setCookieHeaders);
  }

  headerFor(href) {
    return super.headerFor(new URL(href));
  }
}
