/**
 * The JavaScript half of the Rust sandbox (`core::scripts::Sandbox`): the pm shim of
 * `packages/core/src/scripts/sandbox.ts`, rewritten against host hooks instead of Node.
 *
 * `create(host)` runs once per realm and returns the internals Rust drives; nothing here is
 * reachable from a script except what `prepare` installs on globalThis for one run. State that
 * outlives the script (variables, the request, logs, tests, side requests) lives in Rust and is
 * reached through `host`; the texts a script can observe are the TypeScript's, byte for byte.
 *
 * ADR-036: a sandbox has one module realm, made with the sandbox, where every `require`d library
 * is evaluated and kept, and each script gets a fresh realm of its own. Both run this file: the
 * module realm hands `realmHost()` to each script realm, so `require` still evaluates in the
 * module realm and every realm's built-in constructors answer `instanceof` for every other's.
 */
/* eslint-disable */
// @ts-nocheck - bundled by bun for QuickJS; the repo's typecheck and lint do not cover crates/.
import { Buffer } from "node:buffer";
import { PremanError } from "./src/errors.ts";
import { installIntl } from "./intl.ts";

const ASYNC_TEST_MESSAGE =
  "async tests are not supported: pm.test callbacks must be synchronous (no done callback, no async function)";
const MAX_SIDE_REQUESTS = 10;
const NO_RESPONSE_STATUS = 0;
const VARIABLES_WRITE_SCOPE = "local";
const DATA_SCOPE = "data";
const SCOPE_ORDER = ["globals", "collection", "data", "environment", "local"];
/** The library globals a script reaches without require, as `sandboxGlobals()` defines them. */
const LAZY_GLOBALS = ["_", "CryptoJS"];
const MODE_CONTENT_HINT = "pass a url string, or { url, method, header, body: { mode, raw } }";
/**
 * The built-in constructors whose `instanceof` answers across realms: a library value made in the
 * module realm is still `instanceof Array` in the script, as it was with one realm (ADR-010).
 */
const REALM_CONSTRUCTORS = [
  "Object",
  "Function",
  "Array",
  "Error",
  "TypeError",
  "RangeError",
  "SyntaxError",
  "ReferenceError",
  "EvalError",
  "URIError",
  "AggregateError",
  "InternalError",
  "Date",
  "RegExp",
  "Map",
  "Set",
  "WeakMap",
  "WeakSet",
  "WeakRef",
  "FinalizationRegistry",
  "Promise",
  "ArrayBuffer",
  "SharedArrayBuffer",
  "DataView",
  "Int8Array",
  "Uint8Array",
  "Uint8ClampedArray",
  "Int16Array",
  "Uint16Array",
  "Int32Array",
  "Uint32Array",
  "Float16Array",
  "Float32Array",
  "Float64Array",
  "BigInt64Array",
  "BigUint64Array",
  "Boolean",
  "Number",
  "String",
  "Symbol",
  "BigInt",
];

/**
 * One realm's half of the cross-realm `instanceof`; the module realm's instance serves every
 * realm. A registered constructor matches any object whose prototype chain reaches the same
 * built-in prototype of any registered realm; anything else (a subclass, a script's own class)
 * keeps the ordinary rule, which `this` tells apart because a subclass inherits the hook.
 */
function makeRealmRegistry() {
  const constructorKeys = new WeakMap();
  const prototypeKeys = new WeakMap();
  const ordinary = Function.prototype[Symbol.hasInstance];
  function hasInstance(value) {
    const key = constructorKeys.get(this);
    if (key === undefined) return ordinary.call(this, value);
    if (value === null || (typeof value !== "object" && typeof value !== "function")) return false;
    for (let proto = Object.getPrototypeOf(value); proto !== null; proto = Object.getPrototypeOf(proto)) {
      if (prototypeKeys.get(proto) === key) return true;
    }
    return false;
  }
  const add = (key, constructor) => {
    if (typeof constructor !== "function" || constructorKeys.has(constructor)) return;
    constructorKeys.set(constructor, key);
    prototypeKeys.set(constructor.prototype, key);
    Object.defineProperty(constructor, Symbol.hasInstance, { value: hasInstance, configurable: true });
  };
  return (realm, buffer) => {
    for (const name of REALM_CONSTRUCTORS) add(name, realm[name]);
    add("TypedArray", Object.getPrototypeOf(realm.Uint8Array));
    add("Buffer", buffer);
  };
}

export function create(host) {
  const realFunction = Function;
  const realEval = eval;
  const queueMicrotaskIntrinsic = globalThis.queueMicrotask;
  // The module realm makes the registry; a script realm is handed the module realm's.
  const registerRealm = host.registerRealm ?? makeRealmRegistry();
  registerRealm(globalThis, Buffer);
  installIntl(globalThis, typeof host.localTimeZone === "function" ? host.localTimeZone() : "UTC");

  // Engine-made errors were the vm realm's and failed the host's `instanceof Error`, so they
  // printed as `TypeError: ...`; the script's own `new Error` was the host's and printed its
  // message. One realm keeps that rule by naming the native classes.
  const NATIVE_ERRORS = [
    TypeError,
    RangeError,
    SyntaxError,
    ReferenceError,
    EvalError,
    URIError,
    globalThis.AggregateError,
    globalThis.InternalError,
  ].filter((c) => typeof c === "function");

  const messageOf = (cause) => {
    if (cause instanceof Error) {
      return NATIVE_ERRORS.some((c) => cause instanceof c) ? String(cause) : cause.message;
    }
    return String(cause);
  };

  // QuickJS's stack holds only the frames; V8's starts with `Name: message`.
  const formatArg = (value) => {
    if (typeof value === "string") return value;
    if (value instanceof Error) {
      const frames = typeof value.stack === "string" ? value.stack.replace(/\s+$/, "") : "";
      return frames.length > 0 ? `${String(value)}\n${frames}` : value.message;
    }
    try {
      return JSON.stringify(value) ?? String(value);
    } catch {
      return String(value);
    }
  };

  const isThenable = (value) =>
    value !== null && (typeof value === "object" || typeof value === "function") && typeof value.then === "function";

  // Library hooks: what a browser bundle reads as free names (see js/build.ts FACTORY_PARAMS).
  const immediates = new Map();
  const timers = new Map();
  const randomBytes = (size) => Buffer.from(host.randomBytes(size));
  const crypto = {
    getRandomValues(array) {
      const bytes = host.randomBytes(array.byteLength);
      new Uint8Array(array.buffer, array.byteOffset, array.byteLength).set(bytes);
      return array;
    },
    randomBytes,
    randomUUID() {
      const b = randomBytes(16);
      b[6] = (b[6] & 0x0f) | 0x40;
      b[8] = (b[8] & 0x3f) | 0x80;
      const h = b.toString("hex");
      return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`;
    },
    randomInt(min, max) {
      if (max === undefined) [min, max] = [0, min];
      const range = max - min;
      const word = randomBytes(6).readUIntBE(0, 6);
      return min + (word % range);
    },
  };
  const delayOf = (ms) => {
    const n = Number(ms);
    return Number.isFinite(n) && n >= 1 ? Math.floor(n) : 1;
  };
  const schedule = (fn, ms, args) => {
    const id = host.setTimer(ms);
    timers.set(id, { fn, args });
    return id;
  };
  const setImmediate = (fn, ...args) => schedule(fn, 0, args);
  const clearImmediate = (id) => {
    timers.delete(id);
    host.clearTimer(id);
  };
  const libraryProcess = {
    env: {},
    browser: true,
    version: "",
    versions: {},
    nextTick: (fn, ...args) => queueMicrotaskIntrinsic(() => fn(...args)),
  };

  const instantiate = (factory, env) => {
    const module = { exports: {} };
    const proc = env === undefined ? libraryProcess : { ...libraryProcess, env };
    // Libraries loaded in Node saw the host's globals, not the script's: lodash's runInContext
    // reads globalThis.Function and picks globalThis._ while loading. For that stretch the hidden
    // constructors come back and the lazy library globals go, or `_` would load lodash into itself.
    const hidden = ["Function", "eval", ...LAZY_GLOBALS].map((key) => [
      key,
      Object.getOwnPropertyDescriptor(globalThis, key),
    ]);
    for (const key of LAZY_GLOBALS) delete globalThis[key];
    Object.defineProperty(globalThis, "Function", { value: realFunction, writable: true, configurable: true });
    Object.defineProperty(globalThis, "eval", { value: realEval, writable: true, configurable: true });
    try {
      return factory(
        module,
        module.exports,
        realFunction,
        realEval,
        crypto,
        setImmediate,
        clearImmediate,
        queueMicrotaskIntrinsic,
        proc,
        Buffer,
      );
    } finally {
      for (const [key, descriptor] of hidden) {
        if (descriptor === undefined) delete globalThis[key];
        else Object.defineProperty(globalThis, key, descriptor);
      }
    }
  };

  class TextEncoder {
    get encoding() {
      return "utf-8";
    }
    encode(input = "") {
      return new Uint8Array(Buffer.from(String(input), "utf8"));
    }
  }
  class TextDecoder {
    get encoding() {
      return "utf-8";
    }
    decode(input) {
      if (input === undefined) return "";
      const view = ArrayBuffer.isView(input) ? input : new Uint8Array(input);
      return Buffer.from(view.buffer, view.byteOffset, view.byteLength).toString("utf8");
    }
  }

  const formEncode = (text) =>
    Array.from(Buffer.from(text, "utf8"), (b) =>
      b === 0x20
        ? "+"
        : (b >= 0x30 && b <= 0x39) ||
            (b >= 0x41 && b <= 0x5a) ||
            (b >= 0x61 && b <= 0x7a) ||
            b === 0x2a ||
            b === 0x2d ||
            b === 0x2e ||
            b === 0x5f
          ? String.fromCharCode(b)
          : `%${b.toString(16).toUpperCase().padStart(2, "0")}`,
    ).join("");
  const formDecode = (text) => {
    const bytes = [];
    const raw = Buffer.from(text.replace(/\+/g, " "), "utf8");
    for (let i = 0; i < raw.length; i++) {
      const hex = raw.length > i + 2 ? String.fromCharCode(raw[i + 1], raw[i + 2]) : "";
      if (raw[i] === 0x25 && /^[0-9a-fA-F]{2}$/.test(hex)) {
        bytes.push(parseInt(hex, 16));
        i += 2;
      } else bytes.push(raw[i]);
    }
    return Buffer.from(bytes).toString("utf8");
  };

  class URLSearchParams {
    #list = [];
    #onChange;
    constructor(init = "", onChange) {
      this.#onChange = onChange;
      if (typeof init === "object" && init !== null) {
        const pairs =
          typeof init[Symbol.iterator] === "function" ? Array.from(init, (p) => Array.from(p)) : Object.entries(init);
        for (const pair of pairs) {
          if (pair.length !== 2) throw new TypeError("Each query pair must be an iterable [name, value] tuple");
          this.#list.push([String(pair[0]), String(pair[1])]);
        }
      } else this.#parse(String(init));
    }
    #parse(text) {
      this.#list = [];
      for (const part of text.replace(/^\?/, "").split("&")) {
        if (part.length === 0) continue;
        const at = part.indexOf("=");
        this.#list.push(
          at < 0 ? [formDecode(part), ""] : [formDecode(part.slice(0, at)), formDecode(part.slice(at + 1))],
        );
      }
    }
    _reset(text) {
      this.#parse(text);
    }
    #changed() {
      this.#onChange?.(this.toString());
    }
    get size() {
      return this.#list.length;
    }
    append(name, value) {
      this.#list.push([String(name), String(value)]);
      this.#changed();
    }
    delete(name, value) {
      this.#list = this.#list.filter(([k, v]) => k !== String(name) || (value !== undefined && v !== String(value)));
      this.#changed();
    }
    get(name) {
      return this.#list.find(([k]) => k === String(name))?.[1] ?? null;
    }
    getAll(name) {
      return this.#list.filter(([k]) => k === String(name)).map(([, v]) => v);
    }
    has(name, value) {
      return this.#list.some(([k, v]) => k === String(name) && (value === undefined || v === String(value)));
    }
    set(name, value) {
      const key = String(name);
      const at = this.#list.findIndex(([k]) => k === key);
      if (at < 0) this.#list.push([key, String(value)]);
      else
        this.#list = this.#list
          .filter(([k], i) => k !== key || i === at)
          .map((p, i) => (p[0] === key ? [key, String(value)] : p));
      this.#changed();
    }
    sort() {
      this.#list = this.#list
        .map((p, i) => [p, i])
        .sort((a, b) => (a[0][0] < b[0][0] ? -1 : a[0][0] > b[0][0] ? 1 : a[1] - b[1]))
        .map(([p]) => p);
      this.#changed();
    }
    forEach(fn, thisArg) {
      for (const [k, v] of this.#list) fn.call(thisArg, v, k, this);
    }
    *entries() {
      for (const [k, v] of this.#list) yield [k, v];
    }
    *keys() {
      for (const [k] of this.#list) yield k;
    }
    *values() {
      for (const [, v] of this.#list) yield v;
    }
    [Symbol.iterator]() {
      return this.entries();
    }
    toString() {
      return this.#list.map(([k, v]) => `${formEncode(k)}=${formEncode(v)}`).join("&");
    }
  }

  const URL_FIELDS = [
    "href",
    "protocol",
    "username",
    "password",
    "host",
    "hostname",
    "port",
    "pathname",
    "search",
    "hash",
  ];
  const urlParts = new WeakMap();
  const parseUrl = (input, base) => host.urlParse(String(input), base === undefined ? undefined : String(base));
  class URL {
    constructor(input, base) {
      const parts = parseUrl(input, base);
      if (parts === undefined) throw new TypeError("Invalid URL");
      const params = new URLSearchParams(parts.search, (search) => {
        urlParts.set(this, { ...host.urlSet(urlParts.get(this).href, "search", search), params });
      });
      urlParts.set(this, { ...parts, params });
    }
    static canParse(input, base) {
      return parseUrl(input, base) !== undefined;
    }
    get origin() {
      return urlParts.get(this).origin;
    }
    get searchParams() {
      return urlParts.get(this).params;
    }
    toString() {
      return urlParts.get(this).href;
    }
    toJSON() {
      return urlParts.get(this).href;
    }
  }
  for (const field of URL_FIELDS) {
    Object.defineProperty(URL.prototype, field, {
      get() {
        return urlParts.get(this)[field];
      },
      set(value) {
        const current = urlParts.get(this);
        const next = host.urlSet(current.href, field, String(value));
        if (next === undefined) {
          if (field === "href") throw new TypeError("Invalid URL");
          return;
        }
        urlParts.set(this, { ...next, params: current.params });
        current.params._reset(next.search);
      },
      enumerable: true,
      configurable: true,
    });
  }

  // --- per-run state -----------------------------------------------------------------------
  let run;
  let baseline;
  let chaiModule;

  const loadChai = () => (chaiModule ??= host.loadModule("chai"));
  const requireModule = (name) => {
    const exports = host.loadModule(name);
    return name === "chai" ? exports.chai : exports;
  };

  const scriptError = (message, details) =>
    new PremanError(run.inherited ? `${run.originLabel} ${message}` : message, {
      details: details ?? host.gathered(),
      abortsGroup: run.inherited,
    });

  const normalise = (value) =>
    value === null
      ? ""
      : ["string", "number", "boolean", "bigint", "symbol"].includes(typeof value)
        ? String(value)
        : (JSON.stringify(value) ?? "");

  const makeReadOnlyScopeApi = (scope) => ({
    get: (key) => host.storeGet(scope, String(key)),
    has: (key) => host.storeGet(scope, String(key)) !== undefined,
    toObject: () => host.storeSnapshot(scope),
  });
  const makeScopeApi = (scope) => ({
    ...makeReadOnlyScopeApi(scope),
    set: (key, value) => host.storeSet(scope, String(key), normalise(value)),
    unset: (key) => host.storeUnset(scope, String(key)),
    clear: () => {
      for (const key of Object.keys(host.storeSnapshot(scope))) host.storeUnset(scope, key);
    },
  });

  const byteLength = (value) => {
    if (value === undefined) return 0;
    try {
      return Buffer.byteLength(JSON.stringify(value) ?? "");
    } catch {
      return 0;
    }
  };

  const makeGrpcResponse = (info) => {
    const { expect, makeHeaderList, makeMessageList } = loadChai();
    // A stream's afterResponse sees every kept message; a unary call, or one onMessage run of a
    // stream, sees its one message.
    const received = info.messages ?? (info.response === undefined ? [] : [info.response]);
    const messages = makeMessageList(received.map((data) => ({ data, timestamp: new Date() })));
    const metadata = makeHeaderList(info.metadata);
    const response = {
      code: info.code,
      status: info.codeName,
      message: info.message,
      responseTime: info.durationMs,
      responseSize: byteLength(info.messages ?? info.response),
      metadata,
      headers: metadata,
      trailers: makeHeaderList(info.trailers),
      messages,
    };
    Object.defineProperty(response, "to", { get: () => expect(response).to, enumerable: false });
    return response;
  };

  const makeHttpResponse = (info) => {
    const { expect, makeHeaderList } = loadChai();
    const response = {
      code: info.code,
      status: info.codeName,
      message: info.message,
      responseTime: info.durationMs,
      responseSize: Buffer.byteLength(info.body),
      headers: makeHeaderList(info.headers),
      text: () => info.body,
      json: () => {
        try {
          return JSON.parse(info.body);
        } catch (cause) {
          throw new Error(`response body is not valid JSON: ${messageOf(cause)}`);
        }
      },
    };
    Object.defineProperty(response, "to", { get: () => expect(response).to, enumerable: false });
    return response;
  };

  // A Kafka produce answers with the records it wrote; `json()` is the first, as Postman's
  // response to a single message is. A read's `json()` is every record in its response body,
  // and `read` counts the kept records the body left out (record 124).
  const makeKafkaResponse = (info) => {
    const { expect, makeMessageList } = loadChai();
    const records = info.records ?? [];
    const consumed = info.read !== undefined;
    const answer = consumed ? records : (records[0] ?? null);
    const messages = makeMessageList(
      records.map((record) => ({ data: record, timestamp: new Date(record.timestamp) })),
    );
    const response = {
      code: info.code,
      status: info.codeName,
      message: info.message,
      responseTime: info.durationMs,
      responseSize: info.responseSize ?? byteLength(records),
      messages,
      text: () => JSON.stringify(answer),
      json: () => answer,
    };
    if (consumed) response.read = { ...info.read };
    Object.defineProperty(response, "to", { get: () => expect(response).to, enumerable: false });
    return response;
  };

  // A SQL request answers with its rows; `json()` is every row as an object keyed by column
  // (record 131). `rows` keeps them as arrays, which survive two columns of one name.
  const makeSqlResponse = (info) => {
    const { expect } = loadChai();
    const records = info.records ?? [];
    const sql = info.sql ?? {};
    const response = {
      code: info.code,
      status: info.codeName,
      message: info.message,
      responseTime: info.durationMs,
      responseSize: byteLength(sql.rows ?? []),
      columns: sql.columns ?? [],
      rows: sql.rows ?? [],
      rowsAffected: sql.rowsAffected ?? null,
      truncated: sql.truncated === true,
      transaction: sql.transaction,
      text: () => JSON.stringify(records),
      json: () => records,
    };
    Object.defineProperty(response, "to", { get: () => expect(response).to, enumerable: false });
    return response;
  };

  const responseFacade = (info) => {
    if (info.protocol === "http") return { response: makeHttpResponse(info) };
    if (info.protocol === "sql") return { response: makeSqlResponse(info) };
    if (info.protocol === "kafka") {
      const response = makeKafkaResponse(info);
      return { response, message: response.messages.idx(0) };
    }
    const response = makeGrpcResponse(info);
    return { response, message: response.messages.idx(0) };
  };

  // --- pm.request: a facade over the Rust `LiveRequest` --------------------------------------
  // A multipart part also carries type, src and contentType; only formdata entries have them.
  const PART_FIELDS = ["type", "src", "contentType"];
  const copyEntry = (e) => {
    const copy = e.disabled === true ? { key: e.key, value: e.value, disabled: true } : { key: e.key, value: e.value };
    for (const name of PART_FIELDS) {
      if (e[name] !== undefined) copy[name] = Array.isArray(e[name]) ? [...e[name]] : e[name];
    }
    return copy;
  };
  const partArg = (e) => {
    if (PART_FIELDS.every((name) => e[name] === undefined)) return undefined;
    const text = (v) => (v === undefined || v === null ? undefined : String(v));
    const src = Array.isArray(e.src) ? e.src.map((p) => String(p)) : text(e.src);
    return { type: text(e.type), src, contentType: text(e.contentType) };
  };
  const entryArgs = (target, entry, value) => {
    const e = typeof entry === "string" ? { key: entry, value: value ?? "" } : { ...entry };
    const raw = e.value ?? "";
    const args = [typeof e.key === "string" ? e.key : null, String(raw), e.disabled === true];
    return target === "formdata" ? [...args, partArg(e)] : args;
  };
  const makeList = (target) => {
    const op = (method, ...args) => host.req("list", target, method, ...args);
    return {
      add: (entry, value) => void op("add", ...entryArgs(target, entry, value)),
      upsert: (entry, value) => void op("upsert", ...entryArgs(target, entry, value)),
      remove: (key) => void op("remove", String(key)),
      get: (key) => op("get", String(key)),
      has: (key) => op("has", String(key)),
      count: () => op("count"),
      idx: (index) => {
        const e = op("idx", Number(index));
        return e === undefined ? undefined : copyEntry(e);
      },
      all: () => op("all").map(copyEntry),
      each(fn) {
        this.all().forEach((e) => fn(e));
      },
      map(fn) {
        return this.all().map((e) => fn(e));
      },
      filter(fn) {
        return this.all().filter((e) => fn(e));
      },
      toObject: () => op("toObject"),
      toJSON() {
        return this.all();
      },
      enabled: () => op("enabled").map(copyEntry),
    };
  };
  const ARRAY_TRAPS = ["set", "deleteProperty", "defineProperty", "setPrototypeOf", "preventExtensions"];
  const makeSegments = (field) => {
    const mirror = [];
    const sync = () =>
      host.req(
        "url.set",
        field,
        mirror.map((part) => String(part)),
      );
    const handler = {};
    for (const trap of ARRAY_TRAPS) {
      handler[trap] = (...args) => {
        host.req("assertMutable");
        const result = Reflect[trap](...args);
        sync();
        return result;
      };
    }
    const proxy = new Proxy(mirror, handler);
    return () => {
      const parts = host.req("url.get", field);
      mirror.splice(0, mirror.length, ...parts);
      return proxy;
    };
  };
  const makeRequestFacade = () => {
    const query = makeList("query");
    const hostParts = makeSegments("host");
    const pathParts = makeSegments("path");
    const url = {
      get protocol() {
        return host.req("url.get", "protocol");
      },
      set protocol(value) {
        host.req("url.set", "protocol", String(value));
      },
      get host() {
        return hostParts();
      },
      set host(value) {
        host.req(
          "url.set",
          "host",
          Array.from(value, (part) => String(part)),
        );
      },
      get port() {
        return host.req("url.get", "port");
      },
      set port(value) {
        host.req("url.set", "port", value === undefined ? undefined : String(value));
      },
      get path() {
        return pathParts();
      },
      set path(value) {
        host.req(
          "url.set",
          "path",
          Array.from(value, (part) => String(part)),
        );
      },
      get query() {
        return query;
      },
      set query(_value) {
        host.req("refuse", "query");
      },
      get hash() {
        return host.req("url.get", "hash");
      },
      set hash(value) {
        host.req("url.set", "hash", value === undefined ? undefined : String(value));
      },
      toString: () => host.req("url.toString"),
    };
    const urlencoded = makeList("urlencoded");
    const formdata = makeList("formdata");
    const body = {
      get mode() {
        return host.req("body.get", "mode");
      },
      set mode(value) {
        host.req("body.set", "mode", value === undefined ? undefined : String(value));
      },
      get raw() {
        return host.req("body.get", "raw");
      },
      set raw(value) {
        host.req("body.set", "raw", String(value));
      },
      get urlencoded() {
        return urlencoded;
      },
      set urlencoded(_value) {
        host.req("refuse", "urlencoded");
      },
      get formdata() {
        return formdata;
      },
      set formdata(_value) {
        host.req("refuse", "formdata");
      },
      get changed() {
        return host.req("body.get", "changed");
      },
      toWire: () => host.req("body.toWire"),
      get contentType() {
        return host.req("body.get", "contentType");
      },
    };
    const protocol = host.req("protocol");
    const grpc = protocol === "grpc";
    const headers = makeList("headers");
    const methodKey = grpc ? "methodPath" : protocol === "kafka" ? "topic" : "method";
    const listKey = grpc ? "metadata" : "headers";
    const request = {
      get url() {
        return url;
      },
      set url(value) {
        if (value === url) host.req("assertMutable");
        else host.req("url=", String(value));
      },
      get body() {
        return body;
      },
      set body(value) {
        if (value === body) host.req("assertMutable");
        else host.req("refuse", "body");
      },
      get protocol() {
        return protocol;
      },
      set protocol(_value) {
        host.req("refuse", "protocol");
      },
    };
    Object.defineProperty(request, methodKey, {
      get: () => host.req("method.get"),
      set: (value) => host.req("method.set", String(value)),
      enumerable: true,
    });
    Object.defineProperty(request, listKey, {
      get: () => headers,
      set: () => host.req("refuse", listKey),
      enumerable: true,
    });
    if (host.req("frozen")) [url, body, query, urlencoded, formdata, headers, request].forEach((o) => Object.freeze(o));
    return request;
  };

  // --- pm.sendRequest --------------------------------------------------------------------------
  const badInput = (detail) =>
    new PremanError("pm.sendRequest could not read the request", { details: [detail, MODE_CONTENT_HINT] });
  const asShape = (input) => {
    if (typeof input === "string") return { url: input };
    if (typeof input === "object" && input !== null) return input;
    throw badInput(`expected a string or an object, got ${typeof input}`);
  };
  const readUrl = (shape) => {
    if (typeof shape.url === "string") return shape.url;
    if (typeof shape.url === "object" && shape.url !== null && typeof shape.url.raw === "string") return shape.url.raw;
    throw badInput("the request has no url");
  };
  const readBody = (body) => {
    if (body === undefined || body === null) return {};
    if (typeof body === "string") return { content: body };
    // Rust raises this one, after the url and headers, where the TypeScript reads the body.
    if (typeof body !== "object") return { bodyType: typeof body };
    return {
      content: typeof body.raw === "string" ? body.raw : undefined,
      mode: typeof body.mode === "string" ? body.mode : undefined,
    };
  };
  const prepareSend = (input) => {
    const shape = asShape(input);
    const method = typeof shape.method === "string" || typeof shape.method === "number" ? String(shape.method) : "GET";
    const url = readUrl(shape);
    const { content, mode, bodyType } = readBody(shape.body);
    const headers = shape.header ?? shape.headers;
    return JSON.stringify({
      method: method.trim().toUpperCase(),
      url,
      headers: headers === undefined ? undefined : JSON.stringify(headers),
      auth: shape.auth === undefined ? undefined : JSON.stringify(shape.auth),
      body: content,
      mode,
      bodyType,
    });
  };

  const performSend = async (input, callback) => {
    if (run.completedSends >= MAX_SIDE_REQUESTS) {
      throw scriptError(`pm.sendRequest was called more than ${MAX_SIDE_REQUESTS} times in one script`, [
        "move the loop out of the script, or split the work across requests",
      ]);
    }
    const result = await host.send(prepareSend(input));
    run.completedSends += 1;
    const done = typeof callback === "function" ? callback : undefined;
    if (result.statusCode === NO_RESPONSE_STATUS) {
      const error = new Error(result.message);
      if (done === undefined) throw error;
      done(error, undefined);
      return undefined;
    }
    const response = makeHttpResponse({
      protocol: "http",
      code: result.statusCode,
      codeName: result.statusMessage,
      message: result.message,
      durationMs: result.durationMs,
      body: result.body,
      headers: result.headers,
    });
    if (done !== undefined) done(null, response);
    return response;
  };

  const sendRequest = (input, callback) => {
    const state = run;
    const task = performSend(input, callback);
    let observed = false;
    const tracked = task.then(
      () => undefined,
      (cause) => {
        if (!observed && !state.hasUnobserved) {
          state.hasUnobserved = true;
          state.unobservedFailure = cause;
        }
      },
    );
    state.inFlight.add(tracked);
    void tracked.then(() => state.inFlight.delete(tracked));
    return {
      then: (onFulfilled, onRejected) => {
        observed = true;
        return task.then(onFulfilled, onRejected);
      },
      catch: (onRejected) => {
        observed = true;
        return task.catch(onRejected);
      },
      finally: (onFinally) => {
        observed = true;
        return task.finally(onFinally);
      },
    };
  };

  const drainSideRequests = async (state) => {
    while (state.inFlight.size > 0) await Promise.all([...state.inFlight]);
    if (state.hasUnobserved) throw new Error(messageOf(state.unobservedFailure), { cause: state.unobservedFailure });
  };

  // --- pm.test -----------------------------------------------------------------------------------
  const test = (name, fn) => {
    const label = String(name);
    if (typeof fn !== "function") return host.test(label, "skipped", undefined);
    if (fn.length > 0) return host.test(label, "failed", ASYNC_TEST_MESSAGE);
    try {
      const result = fn();
      if (isThenable(result)) {
        result.then(
          () => undefined,
          () => undefined,
        );
        return host.test(label, "failed", ASYNC_TEST_MESSAGE);
      }
      host.test(label, "passed", undefined);
    } catch (cause) {
      host.test(label, "failed", messageOf(cause));
    }
  };
  const skip = (name) => void host.test(String(name), "skipped", undefined);

  const record =
    (level) =>
    (...args) =>
      void host.log(level, args.map(formatArg).join(" "));

  const lazyGlobal = (name, module) => ({
    get: () => requireModule(module),
    set(value) {
      Object.defineProperty(globalThis, name, { value, writable: true, enumerable: true, configurable: true });
    },
    enumerable: true,
    configurable: true,
  });

  /** The globals a script and a library both read as free names. */
  const libraryGlobals = () => ({
    console: {
      log: record("log"),
      info: record("info"),
      warn: record("warn"),
      error: record("error"),
      debug: record("debug"),
    },
    Buffer,
    TextEncoder,
    TextDecoder,
    URL,
    URLSearchParams,
    setTimeout: (fn, ms, ...args) => schedule(fn, delayOf(ms), args),
    clearTimeout: (handle) => {
      timers.delete(handle);
      host.clearTimer(handle);
    },
  });

  /** Installs one run's globals; `config` is what Rust knows about the run. */
  const prepare = (config) => {
    run = {
      ...config,
      completedSends: 0,
      inFlight: new Set(),
      hasUnobserved: false,
      unobservedFailure: undefined,
    };
    timers.clear();
    const environment = makeScopeApi("environment");
    const globals = makeScopeApi("globals");
    const collectionVariables = makeScopeApi("collection");
    const pm = {
      environment,
      globals,
      collectionVariables,
      iterationData: makeReadOnlyScopeApi(DATA_SCOPE),
      variables: {
        get: (key) => host.storeGet(null, String(key)),
        set: (key, value) => host.storeSet(VARIABLES_WRITE_SCOPE, String(key), normalise(value)),
        has: (key) => host.storeGet(null, String(key)) !== undefined,
        replaceIn: (text) => host.replaceIn(String(text)),
        toObject: () => Object.assign({}, ...SCOPE_ORDER.map((scope) => host.storeSnapshot(scope))),
      },
      info: {
        requestName: config.requestName,
        eventName: config.eventName,
        iteration: config.iteration,
        iterationCount: config.iterationCount,
      },
      request: makeRequestFacade(),
      cookies: {
        get: (name) => host.cookieGet(String(name)),
        has: (name) => host.cookieGet(String(name)) !== undefined,
        toObject: () => host.cookieObject(),
      },
      sendRequest,
      require: requireModule,
      test: Object.assign(test, { skip, todo: skip }),
      ...(config.response === undefined ? {} : responseFacade(config.response)),
    };
    Object.defineProperty(pm, "expect", { get: () => loadChai().expect, enumerable: true, configurable: true });

    const install = {
      pm,
      postman: {
        setEnvironmentVariable: environment.set,
        getEnvironmentVariable: environment.get,
        setGlobalVariable: globals.set,
      },
      require: requireModule,
      ...libraryGlobals(),
      Function: undefined,
    };
    if (config.safeEval !== true) install.eval = undefined;
    for (const [name, value] of Object.entries(install)) {
      Object.defineProperty(globalThis, name, { value, writable: true, enumerable: true, configurable: true });
    }
    Object.defineProperty(globalThis, "_", lazyGlobal("_", "lodash"));
    Object.defineProperty(globalThis, "CryptoJS", lazyGlobal("CryptoJS", "crypto-js"));
  };

  /**
   * Puts globalThis back as `seal` found it. Only the module realm is sealed: a script realm is
   * thrown away after its run, which is what keeps one script's globals from the next.
   */
  const cleanup = () => {
    timers.clear();
    run = undefined;
    if (baseline === undefined) return;
    for (const key of Reflect.ownKeys(globalThis)) {
      if (!Object.prototype.hasOwnProperty.call(baseline, key)) {
        try {
          delete globalThis[key];
        } catch {}
      }
    }
    for (const key of Reflect.ownKeys(baseline)) {
      try {
        Object.defineProperty(globalThis, key, baseline[key]);
      } catch {}
    }
  };

  /**
   * Called once, in the module realm, after the QuickJS-only globals are gone: what every run
   * starts from. Libraries loaded in Node saw the host's console and timers, and with one realm
   * the script's; here they see the module realm's, which log and schedule into the running script.
   */
  const seal = () => {
    for (const [name, value] of Object.entries(libraryGlobals())) {
      Object.defineProperty(globalThis, name, { value, writable: true, enumerable: false, configurable: true });
    }
    baseline = Object.getOwnPropertyDescriptors(globalThis);
  };

  const fireTimer = (id) => {
    const entry = timers.get(id);
    if (entry === undefined) return;
    timers.delete(id);
    if (typeof entry.fn !== "function") return;
    try {
      entry.fn(...entry.args);
    } catch (cause) {
      host.log("error", messageOf(cause));
    }
  };

  const finish = (completion) => {
    const state = run;
    return Promise.resolve(completion).then(() => drainSideRequests(state));
  };

  const describe = (cause) =>
    cause instanceof PremanError
      ? {
          preman: true,
          message: cause.message,
          details: cause.details.map(String),
          exitCode: cause.exitCode,
          abortsGroup: cause.abortsGroup,
        }
      : { preman: false, message: messageOf(cause) };

  const makeError = (message, details, exitCode, abortsGroup) =>
    new PremanError(message, { details, exitCode, abortsGroup });

  const makeTypeError = (message) => new TypeError(message);

  /**
   * The host a script realm is made with, from the module realm: `loadModule` is wrapped in a
   * module-realm function so Rust evaluates the library here, where it is kept.
   */
  let scriptHost;
  const realmHost = () =>
    (scriptHost ??= Object.freeze({ ...host, loadModule: (name) => host.loadModule(name), registerRealm }));

  return {
    instantiate,
    prepare,
    cleanup,
    seal,
    fireTimer,
    finish,
    describe,
    makeError,
    makeTypeError,
    realmHost,
    Buffer,
  };
}
