/**
 * The Node that a Postman code mock expects, as far as preman keeps it (record 125): `http`
 * with `createServer`, the request and response objects a handler reads and writes, `pm.state`,
 * `pm.environment`, `pm.globals`, `pm.test` and `pm.expect`, and the small Node modules a mock
 * usually requires. Everything else a mock might require is refused by name, so the mock says
 * what it needs instead of failing later.
 *
 * `create(host, internals)` runs once per mock realm, after `pm.ts` has sealed the realm's
 * library globals (console, Buffer, URL, timers). The realm stays alive while the mock runs, so
 * what a mock keeps in module scope lives from one call to the next, as it does in Node.
 *
 * Calls run one at a time: Rust hands a call to `dispatch` and drives jobs and timers until the
 * handler ends the response. The listener, the socket and the bytes on the wire are Rust's.
 */
/* eslint-disable */
// @ts-nocheck - bundled by bun for QuickJS; the repo's typecheck and lint do not cover crates/.

const NODE_PREFIX = "node:";
const HANDLER_ERROR = "Handler error";
const LISTEN_NOTE = (asked, port) => `server.listen(${asked}) answers on ${port}: preman owns the port`;
const UNSUPPORTED = (what) => `${what} is not supported in preman's code mocks`;
const STATUS_CODES = {
  100: "Continue",
  101: "Switching Protocols",
  102: "Processing",
  103: "Early Hints",
  200: "OK",
  201: "Created",
  202: "Accepted",
  203: "Non-Authoritative Information",
  204: "No Content",
  205: "Reset Content",
  206: "Partial Content",
  207: "Multi-Status",
  208: "Already Reported",
  226: "IM Used",
  300: "Multiple Choices",
  301: "Moved Permanently",
  302: "Found",
  303: "See Other",
  304: "Not Modified",
  305: "Use Proxy",
  307: "Temporary Redirect",
  308: "Permanent Redirect",
  400: "Bad Request",
  401: "Unauthorized",
  402: "Payment Required",
  403: "Forbidden",
  404: "Not Found",
  405: "Method Not Allowed",
  406: "Not Acceptable",
  407: "Proxy Authentication Required",
  408: "Request Timeout",
  409: "Conflict",
  410: "Gone",
  411: "Length Required",
  412: "Precondition Failed",
  413: "Payload Too Large",
  414: "URI Too Long",
  415: "Unsupported Media Type",
  416: "Range Not Satisfiable",
  417: "Expectation Failed",
  418: "I'm a Teapot",
  421: "Misdirected Request",
  422: "Unprocessable Entity",
  423: "Locked",
  424: "Failed Dependency",
  425: "Too Early",
  426: "Upgrade Required",
  428: "Precondition Required",
  429: "Too Many Requests",
  431: "Request Header Fields Too Large",
  451: "Unavailable For Legal Reasons",
  500: "Internal Server Error",
  501: "Not Implemented",
  502: "Bad Gateway",
  503: "Service Unavailable",
  504: "Gateway Timeout",
  505: "HTTP Version Not Supported",
  506: "Variant Also Negotiates",
  507: "Insufficient Storage",
  508: "Loop Detected",
  509: "Bandwidth Limit Exceeded",
  510: "Not Extended",
  511: "Network Authentication Required",
};
const METHODS = ["DELETE", "GET", "HEAD", "OPTIONS", "PATCH", "POST", "PUT"];

export function create(host, internals) {
  const { Buffer } = internals;

  // ---- events -------------------------------------------------------------------------------

  class EventEmitter {
    constructor() {
      this._events = new Map();
    }
    _list(name) {
      let list = this._events.get(name);
      if (list === undefined) {
        list = [];
        this._events.set(name, list);
      }
      return list;
    }
    on(name, listener) {
      if (name !== "newListener") this.emit("newListener", name, listener);
      this._list(name).push({ listener, once: false });
      return this;
    }
    addListener(name, listener) {
      return this.on(name, listener);
    }
    prependListener(name, listener) {
      this._list(name).unshift({ listener, once: false });
      return this;
    }
    once(name, listener) {
      if (name !== "newListener") this.emit("newListener", name, listener);
      this._list(name).push({ listener, once: true });
      return this;
    }
    prependOnceListener(name, listener) {
      this._list(name).unshift({ listener, once: true });
      return this;
    }
    off(name, listener) {
      const list = this._events.get(name);
      if (list === undefined) return this;
      const at = list.findIndex((entry) => entry.listener === listener);
      if (at >= 0) list.splice(at, 1);
      return this;
    }
    removeListener(name, listener) {
      return this.off(name, listener);
    }
    removeAllListeners(name) {
      if (name === undefined) this._events.clear();
      else this._events.delete(name);
      return this;
    }
    emit(name, ...args) {
      const list = this._events.get(name);
      if (list === undefined || list.length === 0) {
        if (name === "error") throw args[0] instanceof Error ? args[0] : new Error(String(args[0]));
        return false;
      }
      for (const entry of [...list]) {
        if (entry.once) this.off(name, entry.listener);
        entry.listener.apply(this, args);
      }
      return true;
    }
    listeners(name) {
      return (this._events.get(name) ?? []).map((entry) => entry.listener);
    }
    rawListeners(name) {
      return this.listeners(name);
    }
    listenerCount(name) {
      return (this._events.get(name) ?? []).length;
    }
    eventNames() {
      return [...this._events.keys()].filter((name) => this.listenerCount(name) > 0);
    }
    setMaxListeners() {
      return this;
    }
    getMaxListeners() {
      return Infinity;
    }
  }
  EventEmitter.EventEmitter = EventEmitter;
  EventEmitter.defaultMaxListeners = 10;
  EventEmitter.once = (emitter, name) =>
    new Promise((resolve, reject) => {
      emitter.once(name, (...args) => resolve(args));
      if (name !== "error") emitter.once("error", reject);
    });

  // ---- util, path, querystring, url ---------------------------------------------------------

  const inspect = (value) => {
    if (typeof value === "string") return `'${value}'`;
    if (value instanceof Error) return value.stack ? `${String(value)}\n${value.stack}` : String(value);
    try {
      return JSON.stringify(value, null, 2) ?? String(value);
    } catch {
      return String(value);
    }
  };
  const format = (first, ...rest) => {
    if (typeof first !== "string")
      return [first, ...rest].map((v) => (typeof v === "string" ? v : inspect(v))).join(" ");
    let index = 0;
    const text = first.replace(/%[sdifjoO%]/g, (token) => {
      if (token === "%%") return "%";
      if (index >= rest.length) return token;
      const value = rest[index++];
      switch (token) {
        case "%s":
          return typeof value === "string" ? value : inspect(value);
        case "%d":
        case "%i":
          return String(token === "%i" ? parseInt(value, 10) : Number(value));
        case "%f":
          return String(parseFloat(value));
        case "%j":
          return JSON.stringify(value);
        default:
          return inspect(value);
      }
    });
    return [text, ...rest.slice(index).map((v) => (typeof v === "string" ? v : inspect(v)))].join(" ");
  };
  const isDeepStrictEqual = (a, b) => {
    if (Object.is(a, b)) return true;
    if (typeof a !== "object" || typeof b !== "object" || a === null || b === null) return false;
    if (Object.getPrototypeOf(a) !== Object.getPrototypeOf(b)) return false;
    if (Array.isArray(a)) return a.length === b.length && a.every((item, i) => isDeepStrictEqual(item, b[i]));
    const keys = Object.keys(a);
    if (keys.length !== Object.keys(b).length) return false;
    return keys.every((key) => Object.prototype.hasOwnProperty.call(b, key) && isDeepStrictEqual(a[key], b[key]));
  };
  const util = {
    format,
    inspect,
    isDeepStrictEqual,
    promisify:
      (fn) =>
      (...args) =>
        new Promise((resolve, reject) => fn(...args, (error, value) => (error ? reject(error) : resolve(value)))),
    inherits(child, parent) {
      Object.setPrototypeOf(child.prototype, parent.prototype);
      Object.setPrototypeOf(child, parent);
    },
    deprecate: (fn) => fn,
    types: {
      isPromise: (v) => v instanceof Promise,
      isDate: (v) => v instanceof Date,
      isRegExp: (v) => v instanceof RegExp,
    },
    TextEncoder: globalThis.TextEncoder,
    TextDecoder: globalThis.TextDecoder,
  };

  const normalizeParts = (parts, absolute) => {
    const out = [];
    for (const part of parts) {
      if (part === "" || part === ".") continue;
      if (part === "..") {
        if (out.length > 0 && out[out.length - 1] !== "..") out.pop();
        else if (!absolute) out.push("..");
      } else out.push(part);
    }
    return out;
  };
  const path = {
    sep: "/",
    delimiter: ":",
    normalize(p) {
      const absolute = p.startsWith("/");
      const joined = normalizeParts(p.split("/"), absolute).join("/");
      const trailing = p.endsWith("/") && joined !== "" ? "/" : "";
      return (absolute ? "/" : "") + (joined === "" && !absolute ? "." : joined) + trailing;
    },
    join(...parts) {
      const joined = parts.filter((p) => p !== "").join("/");
      return joined === "" ? "." : path.normalize(joined);
    },
    resolve(...parts) {
      let resolved = "";
      for (let i = parts.length - 1; i >= 0 && !resolved.startsWith("/"); i--) {
        resolved = parts[i] + (resolved === "" ? "" : `/${resolved}`);
      }
      if (!resolved.startsWith("/")) resolved = `${process.cwd()}/${resolved}`;
      const normal = `/${normalizeParts(resolved.split("/"), true).join("/")}`;
      return normal;
    },
    isAbsolute: (p) => p.startsWith("/"),
    dirname(p) {
      const trimmed = p.replace(/\/+$/, "");
      const at = trimmed.lastIndexOf("/");
      if (at < 0) return ".";
      return at === 0 ? "/" : trimmed.slice(0, at);
    },
    basename(p, ext) {
      const base = p.replace(/\/+$/, "").split("/").pop() ?? "";
      return ext !== undefined && base.endsWith(ext) && base !== ext ? base.slice(0, -ext.length) : base;
    },
    extname(p) {
      const base = path.basename(p);
      const at = base.lastIndexOf(".");
      return at <= 0 ? "" : base.slice(at);
    },
    relative(from, to) {
      const a = path.resolve(from).split("/").filter(Boolean);
      const b = path.resolve(to).split("/").filter(Boolean);
      let common = 0;
      while (common < a.length && common < b.length && a[common] === b[common]) common++;
      return [...a.slice(common).map(() => ".."), ...b.slice(common)].join("/");
    },
    parse(p) {
      const base = path.basename(p);
      const ext = path.extname(p);
      return {
        root: p.startsWith("/") ? "/" : "",
        dir: path.dirname(p),
        base,
        ext,
        name: ext ? base.slice(0, -ext.length) : base,
      };
    },
    format: (parts) => `${parts.dir ? `${parts.dir}/` : ""}${parts.base ?? `${parts.name ?? ""}${parts.ext ?? ""}`}`,
  };
  path.posix = path;

  const decode = (text) => {
    try {
      return decodeURIComponent(text.replace(/\+/g, " "));
    } catch {
      return text;
    }
  };
  const querystring = {
    parse(text, sep = "&", eq = "=") {
      const out = Object.create(null);
      if (typeof text !== "string" || text === "") return out;
      for (const pair of text.split(sep)) {
        if (pair === "") continue;
        const at = pair.indexOf(eq);
        const key = decode(at < 0 ? pair : pair.slice(0, at));
        const value = at < 0 ? "" : decode(pair.slice(at + eq.length));
        if (key in out) out[key] = [].concat(out[key], value);
        else out[key] = value;
      }
      return out;
    },
    stringify(object, sep = "&", eq = "=") {
      if (object === null || typeof object !== "object") return "";
      return Object.entries(object)
        .flatMap(([key, value]) =>
          (Array.isArray(value) ? value : [value]).map(
            (item) =>
              `${encodeURIComponent(key)}${eq}${encodeURIComponent(item === undefined || item === null ? "" : String(item))}`,
          ),
        )
        .join(sep);
    },
    escape: encodeURIComponent,
    unescape: decode,
  };
  querystring.decode = querystring.parse;
  querystring.encode = querystring.stringify;

  const url = {
    URL: globalThis.URL,
    URLSearchParams: globalThis.URLSearchParams,
    parse(text, parseQuery = false) {
      const match = /^(?:([a-z][a-z0-9+.-]*:)?\/\/([^/?#]*))?([^?#]*)(\?[^#]*)?(#.*)?$/i.exec(String(text)) ?? [];
      const [, protocol = null, authority = null, pathname = "", search = null, hash = null] = match;
      const host = authority === null ? null : authority.replace(/^.*@/, "");
      const at = host === null ? -1 : host.lastIndexOf(":");
      const query =
        search === null
          ? parseQuery
            ? Object.create(null)
            : null
          : parseQuery
            ? querystring.parse(search.slice(1))
            : search.slice(1);
      return {
        protocol,
        slashes: authority !== null,
        auth: authority !== null && authority.includes("@") ? authority.slice(0, authority.indexOf("@")) : null,
        host,
        port: at >= 0 && !host.endsWith("]") ? host.slice(at + 1) : null,
        hostname: at >= 0 && !host.endsWith("]") ? host.slice(0, at) : host,
        hash,
        search,
        query,
        pathname: pathname === "" && authority !== null ? "/" : pathname || null,
        path: `${pathname}${search ?? ""}` || null,
        href: String(text),
      };
    },
    format(parts) {
      if (typeof parts === "string") return parts;
      if (parts instanceof globalThis.URL) return parts.href;
      const search =
        parts.search ??
        (parts.query && typeof parts.query === "object" ? `?${querystring.stringify(parts.query)}` : "");
      const origin =
        parts.host || parts.hostname
          ? `${parts.protocol ?? "http:"}//${parts.host ?? `${parts.hostname}${parts.port ? `:${parts.port}` : ""}`}`
          : "";
      return `${origin}${parts.pathname ?? ""}${search}${parts.hash ?? ""}`;
    },
  };

  // ---- crypto -------------------------------------------------------------------------------

  let cryptoJs;
  const cryptoLib = () => (cryptoJs ??= host.loadModule("crypto-js"));
  const ALGORITHMS = {
    md5: "MD5",
    sha1: "SHA1",
    sha256: "SHA256",
    sha224: "SHA224",
    sha384: "SHA384",
    sha512: "SHA512",
  };
  const algorithm = (name) => {
    const key = ALGORITHMS[String(name).toLowerCase().replace(/-/g, "")];
    if (key === undefined) throw new Error(`Digest method not supported: ${name}`);
    return key;
  };
  const wordsOf = (data, encoding) => {
    const bytes =
      Buffer.isBuffer(data) || data instanceof Uint8Array
        ? Buffer.from(data)
        : Buffer.from(String(data), encoding ?? "utf8");
    return cryptoLib().enc.Hex.parse(bytes.toString("hex"));
  };
  const digestOf = (words, encoding) => {
    const bytes = Buffer.from(cryptoLib().enc.Hex.stringify(words), "hex");
    return encoding === undefined || encoding === "buffer" ? bytes : bytes.toString(encoding);
  };
  const hashing = (make) => {
    const chunks = [];
    const hash = {
      update(data, encoding) {
        chunks.push(wordsOf(data, encoding));
        return hash;
      },
      digest(encoding) {
        const all = cryptoLib().lib.WordArray.create();
        for (const chunk of chunks) all.concat(chunk);
        return digestOf(make(all), encoding);
      },
    };
    return hash;
  };
  const randomBytes = (size) => Buffer.from(host.randomBytes(size));
  const crypto = {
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
      return min + (randomBytes(6).readUIntBE(0, 6) % (max - min));
    },
    getRandomValues(array) {
      new Uint8Array(array.buffer, array.byteOffset, array.byteLength).set(host.randomBytes(array.byteLength));
      return array;
    },
    createHash: (name) => {
      const key = algorithm(name);
      return hashing((words) => cryptoLib()[key](words));
    },
    createHmac: (name, secret) => {
      const key = algorithm(name);
      const secretWords = wordsOf(secret);
      return hashing((words) => cryptoLib()[`Hmac${key}`](words, secretWords));
    },
    timingSafeEqual: (a, b) => a.length === b.length && Buffer.compare(Buffer.from(a), Buffer.from(b)) === 0,
  };
  crypto.webcrypto = { getRandomValues: crypto.getRandomValues, randomUUID: crypto.randomUUID };

  // ---- timers -------------------------------------------------------------------------------

  const intervals = new Map();
  let nextInterval = 1;
  const setInterval = (fn, ms, ...args) => {
    const id = { interval: nextInterval++ };
    const tick = () => {
      if (!intervals.has(id)) return;
      intervals.set(id, globalThis.setTimeout(tick, ms));
      fn(...args);
    };
    intervals.set(id, globalThis.setTimeout(tick, ms));
    return id;
  };
  const clearInterval = (id) => {
    const timer = intervals.get(id);
    intervals.delete(id);
    if (timer !== undefined) globalThis.clearTimeout(timer);
  };
  const setImmediate = (fn, ...args) => globalThis.setTimeout(fn, 0, ...args);
  const clearImmediate = (id) => globalThis.clearTimeout(id);
  const timers = {
    setTimeout: globalThis.setTimeout,
    clearTimeout: globalThis.clearTimeout,
    setInterval,
    clearInterval,
    setImmediate,
    clearImmediate,
  };
  timers.promises = {
    setTimeout: (ms, value) => new Promise((resolve) => globalThis.setTimeout(() => resolve(value), ms)),
    setImmediate: (value) => new Promise((resolve) => setImmediate(() => resolve(value))),
  };

  // ---- assert -------------------------------------------------------------------------------

  class AssertionError extends Error {
    constructor(message, actual, expected, operator) {
      super(message);
      this.name = "AssertionError";
      this.code = "ERR_ASSERTION";
      this.actual = actual;
      this.expected = expected;
      this.operator = operator;
    }
  }
  const fail = (message, actual, expected, operator, fallback) => {
    if (message instanceof Error) throw message;
    throw new AssertionError(message ?? fallback, actual, expected, operator);
  };
  const assert = (value, message) => {
    if (!value) fail(message, value, true, "==", "The expression evaluated to a falsy value");
  };
  Object.assign(assert, {
    AssertionError,
    ok: assert,
    fail: (message) => fail(message, undefined, undefined, "fail", "Failed"),
    equal: (a, b, message) => a == b || fail(message, a, b, "==", `${inspect(a)} == ${inspect(b)}`),
    notEqual: (a, b, message) => a != b || fail(message, a, b, "!=", `${inspect(a)} != ${inspect(b)}`),
    strictEqual: (a, b, message) =>
      Object.is(a, b) ||
      fail(message, a, b, "strictEqual", `Expected values to be strictly equal:\n\n${inspect(a)} !== ${inspect(b)}`),
    notStrictEqual: (a, b, message) =>
      !Object.is(a, b) ||
      fail(message, a, b, "notStrictEqual", `Expected "actual" to be strictly unequal to: ${inspect(b)}`),
    deepEqual: (a, b, message) =>
      isDeepStrictEqual(a, b) ||
      JSON.stringify(a) === JSON.stringify(b) ||
      fail(message, a, b, "deepEqual", "Expected values to be loosely deep-equal"),
    deepStrictEqual: (a, b, message) =>
      isDeepStrictEqual(a, b) || fail(message, a, b, "deepStrictEqual", "Expected values to be strictly deep-equal"),
    notDeepStrictEqual: (a, b, message) =>
      !isDeepStrictEqual(a, b) ||
      fail(message, a, b, "notDeepStrictEqual", "Expected values not to be strictly deep-equal"),
    throws(fn, _expected, message) {
      try {
        fn();
      } catch {
        return;
      }
      fail(
        typeof _expected === "string" ? _expected : message,
        undefined,
        undefined,
        "throws",
        "Missing expected exception.",
      );
    },
    async rejects(promise, _expected, message) {
      try {
        await (typeof promise === "function" ? promise() : promise);
      } catch {
        return;
      }
      fail(
        typeof _expected === "string" ? _expected : message,
        undefined,
        undefined,
        "rejects",
        "Missing expected rejection.",
      );
    },
    match: (text, pattern, message) =>
      pattern.test(text) ||
      fail(message, text, pattern, "match", `The input did not match the regular expression ${pattern}`),
  });
  assert.strict = assert;

  // ---- process ------------------------------------------------------------------------------

  const env = {};
  const process = {
    env,
    argv: ["preman", "mock"],
    platform: "preman",
    version: "",
    versions: {},
    pid: 0,
    cwd: () => cwd,
    nextTick: (fn, ...args) => Promise.resolve().then(() => fn(...args)),
    exit: () => {
      throw new Error(UNSUPPORTED("process.exit"));
    },
    on: () => process,
    hrtime: Object.assign(
      (previous) => {
        const now = Date.now();
        const time = [Math.floor(now / 1000), (now % 1000) * 1e6];
        return previous === undefined ? time : [time[0] - previous[0], time[1] - previous[1]];
      },
      { bigint: () => BigInt(Date.now()) * 1000000n },
    ),
    memoryUsage: () => ({ rss: 0, heapTotal: 0, heapUsed: 0, external: 0 }),
    uptime: () => (Date.now() - started) / 1000,
  };
  const started = Date.now();
  let cwd = "/";

  // ---- http ---------------------------------------------------------------------------------

  const servers = new Map();
  let loading;
  let port = 0;

  class Server extends EventEmitter {
    constructor(scenario) {
      super();
      this._scenario = scenario;
      this._listening = false;
      this.timeout = 0;
      this.keepAliveTimeout = 5000;
    }
    listen(...args) {
      const callback = args.find((arg) => typeof arg === "function");
      const asked = typeof args[0] === "object" && args[0] !== null ? args[0].port : args[0];
      if (asked !== undefined && asked !== null && Number(asked) !== 0 && Number(asked) !== port) {
        host.log("warn", LISTEN_NOTE(asked, port));
      }
      this._listening = true;
      if (callback !== undefined) this.once("listening", callback);
      Promise.resolve().then(() => this.emit("listening"));
      return this;
    }
    address() {
      return this._listening ? { address: "127.0.0.1", family: "IPv4", port } : null;
    }
    get listening() {
      return this._listening;
    }
    close(callback) {
      this._listening = false;
      if (typeof callback === "function") Promise.resolve().then(() => callback());
      return this;
    }
    setTimeout() {
      return this;
    }
    ref() {
      return this;
    }
    unref() {
      return this;
    }
  }

  const createServer = (options, handler) => {
    if (typeof options === "function") handler = options;
    const scenario = loading ?? "default";
    const server = new Server(scenario);
    if (typeof handler === "function") server.on("request", handler);
    // The first server a scenario's file makes answers its calls, as Postman's worker does.
    if (!servers.has(scenario)) servers.set(scenario, server);
    return server;
  };

  const refused = (name) => () => {
    throw new Error(UNSUPPORTED(`http.${name}`));
  };
  const http = {
    createServer,
    Server,
    STATUS_CODES,
    METHODS,
    request: refused("request"),
    get: refused("get"),
    Agent: class Agent {},
    globalAgent: {},
  };

  class IncomingMessage extends EventEmitter {
    constructor(call, body) {
      super();
      this.method = call.method;
      this.url = call.url;
      this.httpVersion = "1.1";
      this.httpVersionMajor = 1;
      this.httpVersionMinor = 1;
      this.headers = {};
      this.rawHeaders = [];
      for (const [key, value] of call.headers) {
        const name = key.toLowerCase();
        this.rawHeaders.push(key, value);
        if (name === "set-cookie") this.headers[name] = [...(this.headers[name] ?? []), value];
        else if (name in this.headers) this.headers[name] = `${this.headers[name]}, ${value}`;
        else this.headers[name] = value;
      }
      this.socket = { remoteAddress: call.remoteAddress, remotePort: call.remotePort, encrypted: false };
      this.connection = this.socket;
      this.complete = false;
      this.aborted = false;
      this.readable = true;
      this.rawBodyBuffer = Buffer.from(body);
      const query = call.url.includes("?") ? call.url.slice(call.url.indexOf("?") + 1) : "";
      this.query = querystring.parse(query);
      this.body = parsedBody(this.headers["content-type"], this.rawBodyBuffer);
      this._encoding = undefined;
      this._flowing = false;
      this._ended = false;
    }
    on(name, listener) {
      super.on(name, listener);
      if (name === "data" || name === "end" || name === "readable") this._flow();
      return this;
    }
    once(name, listener) {
      super.once(name, listener);
      if (name === "data" || name === "end") this._flow();
      return this;
    }
    // A handler that awaits before it listens still gets its body, as Postman's interceptor
    // replays it.
    _flow() {
      if (this._flowing || this._ended) return;
      this._flowing = true;
      Promise.resolve().then(() => {
        if (this.rawBodyBuffer.length > 0) {
          this.emit("data", this._encoding ? this.rawBodyBuffer.toString(this._encoding) : this.rawBodyBuffer);
        }
        this._ended = true;
        this.complete = true;
        this.readable = false;
        this.emit("end");
        this.emit("close");
      });
    }
    setEncoding(encoding) {
      this._encoding = encoding;
      return this;
    }
    resume() {
      this._flow();
      return this;
    }
    pause() {
      return this;
    }
    read() {
      if (this._ended) return null;
      this._ended = true;
      this.complete = true;
      Promise.resolve().then(() => this.emit("end"));
      return this.rawBodyBuffer.length > 0 ? this.rawBodyBuffer : null;
    }
    pipe(destination) {
      this.on("data", (chunk) => destination.write(chunk));
      this.on("end", () => (typeof destination.end === "function" ? destination.end() : undefined));
      return destination;
    }
    setTimeout() {
      return this;
    }
    destroy() {
      this.aborted = true;
      return this;
    }
    async *[Symbol.asyncIterator]() {
      this._ended = true;
      this.complete = true;
      if (this.rawBodyBuffer.length > 0) yield this.rawBodyBuffer;
    }
  }

  const parsedBody = (type, bytes) => {
    if (bytes.length === 0) return undefined;
    const text = bytes.toString("utf8");
    if (typeof type === "string" && /\bjson\b/i.test(type)) {
      try {
        return JSON.parse(text);
      } catch {
        return text;
      }
    }
    // A form body stays a string, as Postman's worker leaves it.
    return text;
  };

  const chunkOf = (chunk, encoding) => {
    if (chunk === undefined || chunk === null) return Buffer.alloc(0);
    if (typeof chunk === "string") return Buffer.from(chunk, encoding ?? "utf8");
    if (chunk instanceof Uint8Array) return Buffer.from(chunk);
    if (chunk instanceof ArrayBuffer) return Buffer.from(new Uint8Array(chunk));
    throw new TypeError(
      `The "chunk" argument must be of type string or an instance of Buffer or Uint8Array. Received ${typeof chunk}`,
    );
  };

  class ServerResponse extends EventEmitter {
    constructor(id, req) {
      super();
      this._id = id;
      this.req = req;
      this.statusCode = 200;
      this.statusMessage = undefined;
      this._headers = new Map();
      this._chunks = [];
      this.headersSent = false;
      this.writableEnded = false;
      this.writableFinished = false;
      this.finished = false;
      this.sendDate = true;
      this.socket = req.socket;
      this.connection = req.socket;
    }
    setHeader(name, value) {
      if (this.headersSent) throw new Error("Cannot set headers after they are sent to the client");
      this._headers.set(String(name).toLowerCase(), [String(name), value]);
      return this;
    }
    appendHeader(name, value) {
      const current = this.getHeader(name);
      const values = current === undefined ? [] : [].concat(current);
      return this.setHeader(name, values.concat(value));
    }
    getHeader(name) {
      return this._headers.get(String(name).toLowerCase())?.[1];
    }
    getHeaders() {
      const out = Object.create(null);
      for (const [key, [, value]] of this._headers) out[key] = value;
      return out;
    }
    getHeaderNames() {
      return [...this._headers.keys()];
    }
    hasHeader(name) {
      return this._headers.has(String(name).toLowerCase());
    }
    removeHeader(name) {
      this._headers.delete(String(name).toLowerCase());
    }
    writeHead(status, message, headers) {
      if (typeof message === "object" && message !== null) {
        headers = message;
        message = undefined;
      }
      this.statusCode = Number(status);
      if (typeof message === "string") this.statusMessage = message;
      if (Array.isArray(headers)) {
        for (let i = 0; i + 1 < headers.length; i += 2) this.setHeader(headers[i], headers[i + 1]);
      } else if (headers) {
        for (const [key, value] of Object.entries(headers)) this.setHeader(key, value);
      }
      this.headersSent = true;
      return this;
    }
    flushHeaders() {
      this.headersSent = true;
    }
    write(chunk, encoding, callback) {
      if (typeof encoding === "function") [callback, encoding] = [encoding, undefined];
      if (this.writableEnded) throw new Error("write after end");
      this._chunks.push(chunkOf(chunk, encoding));
      this.headersSent = true;
      if (typeof callback === "function") Promise.resolve().then(() => callback());
      return true;
    }
    end(chunk, encoding, callback) {
      if (typeof chunk === "function") [callback, chunk] = [chunk, undefined];
      if (typeof encoding === "function") [callback, encoding] = [encoding, undefined];
      if (this.writableEnded) return this;
      if (chunk !== undefined && chunk !== null) this._chunks.push(chunkOf(chunk, encoding));
      this.headersSent = true;
      this.writableEnded = true;
      this.finished = true;
      const headers = [];
      for (const [, [name, value]] of this._headers) {
        for (const item of [].concat(value)) headers.push([name, String(item)]);
      }
      host.respond(this._id, this.statusCode, headers, Buffer.concat(this._chunks).toString("latin1"));
      this._chunks = [];
      Promise.resolve().then(() => {
        this.writableFinished = true;
        this.emit("finish");
        this.emit("close");
        if (typeof callback === "function") callback();
      });
      return this;
    }
    setTimeout() {
      return this;
    }
    cork() {}
    uncork() {}
    destroy() {
      if (!this.writableEnded) this.end();
      return this;
    }
  }

  // ---- pm -----------------------------------------------------------------------------------

  const messageOf = (cause) =>
    cause instanceof Error
      ? cause.name && cause.name !== "Error"
        ? `${cause.name}: ${cause.message}`
        : cause.message
      : String(cause);
  const isThenable = (value) =>
    value !== null && (typeof value === "object" || typeof value === "function") && typeof value.then === "function";

  const variableScope = (values) => ({
    get: (key) => values.get(String(key)),
    set: (key, value) => void values.set(String(key), value),
    unset: (key) => void values.delete(String(key)),
    has: (key) => values.has(String(key)),
    clear: () => values.clear(),
    toObject: () => Object.fromEntries(values),
    replaceIn: (text) =>
      String(text).replace(/\{\{([^{}]+)\}\}/g, (whole, key) => (values.has(key) ? String(values.get(key)) : whole)),
  });
  const environment = new Map();
  const globalValues = new Map();

  const stateCall = (op, key, args) =>
    new Promise((resolve, reject) => {
      try {
        const answer = host.state(op, key === undefined ? undefined : String(key), JSON.stringify(args ?? []));
        resolve(answer === undefined ? undefined : JSON.parse(answer));
      } catch (cause) {
        reject(cause);
      }
    });
  const plain = (value) => (value === undefined ? null : JSON.parse(JSON.stringify(value)));
  const state = Object.freeze({
    get: (key) => stateCall("get", key),
    set: (key, value) => stateCall("set", key, [plain(value)]),
    delete: (key) => stateCall("delete", key),
    has: (key) => stateCall("has", key),
    clear: () => stateCall("clear"),
    keys: () => stateCall("keys"),
    size: () => stateCall("size"),
    toObject: () => stateCall("toObject"),
    increment: (key, delta = 1) => stateCall("increment", key, [Number(delta)]),
    push: (key, ...values) => stateCall("push", key, values.map(plain)),
    addToSet: (key, value) => stateCall("addToSet", key, [plain(value)]),
    reset: () => stateCall("reset"),
  });

  let chai;
  const expect = (...args) => (chai ??= host.loadModule("chai")).expect(...args);
  const test = (name, fn) => {
    const label = String(name);
    try {
      const result = typeof fn === "function" ? fn() : undefined;
      if (isThenable(result)) {
        result.then(
          () => host.test(label, "passed", undefined),
          (cause) => host.test(label, "failed", messageOf(cause)),
        );
        return;
      }
      host.test(label, "passed", undefined);
    } catch (cause) {
      host.test(label, "failed", messageOf(cause));
    }
  };
  test.skip = (name) => void host.test(String(name), "skipped", undefined);

  const notHere = (name) => {
    const thrower = () => {
      throw new Error(UNSUPPORTED(name));
    };
    return new Proxy(Object.create(null), { get: () => thrower });
  };
  const pm = Object.freeze({
    state,
    environment: variableScope(environment),
    globals: variableScope(globalValues),
    test,
    expect,
    mock: notHere("pm.mock"),
    datasets: notHere("pm.datasets"),
  });

  // ---- require ------------------------------------------------------------------------------

  const NODE = {
    assert,
    buffer: { Buffer },
    crypto,
    events: EventEmitter,
    http,
    path,
    querystring,
    timers,
    "timers/promises": timers.promises,
    url,
    util,
  };
  const modules = new Map();
  const require = (name) => {
    const bare = String(name).startsWith(NODE_PREFIX) ? String(name).slice(NODE_PREFIX.length) : String(name);
    if (Object.prototype.hasOwnProperty.call(NODE, bare)) return NODE[bare];
    if (!modules.has(bare)) modules.set(bare, host.loadModule(bare));
    return modules.get(bare);
  };

  Object.defineProperty(globalThis, "pm", { value: pm, writable: false, enumerable: false, configurable: false });
  for (const [name, value] of Object.entries({
    process,
    setInterval,
    clearInterval,
    setImmediate,
    clearImmediate,
    global: globalThis,
  })) {
    Object.defineProperty(globalThis, name, { value, writable: true, enumerable: false, configurable: true });
  }

  // ---- what Rust drives ---------------------------------------------------------------------

  /** Sets what the mock reads before its files run: the port, the folder, the variables. */
  const configure = (config) => {
    port = config.port;
    cwd = config.folder;
    env.PORT = String(config.port);
    for (const [key, value] of Object.entries(config.environment ?? {})) environment.set(key, value);
    for (const [key, value] of Object.entries(config.globals ?? {})) globalValues.set(key, value);
  };

  /** Runs one scenario's file; the server it makes answers that scenario's calls. */
  const load = (scenario, factory, filename, dirname) => {
    loading = scenario;
    try {
      const module = { exports: {}, id: filename, filename, loaded: false };
      factory.call(module.exports, require, module, module.exports, filename, dirname);
      module.loaded = true;
    } finally {
      loading = undefined;
    }
    return servers.has(scenario);
  };

  /** Hands one call to the scenario's server. Rust learns the answer through `host.respond`. */
  const dispatch = (id, scenario, head, body) => {
    const server = servers.get(scenario);
    const call = JSON.parse(head);
    const req = new IncomingMessage(call, body);
    const res = new ServerResponse(id, req);
    if (server === undefined) {
      host.fail(id, `scenario "${scenario}" made no server`);
      return;
    }
    for (const handler of server.listeners("request")) {
      try {
        const result = handler.call(server, req, res);
        if (isThenable(result)) result.then(undefined, (cause) => host.fail(id, failureOf(cause), stackOf(cause)));
      } catch (cause) {
        host.fail(id, failureOf(cause), stackOf(cause));
      }
    }
  };
  // Postman's worker answers `{ error: "Handler error", message }` with the bare message.
  const failureOf = (cause) => (cause instanceof Error ? cause.message : String(cause));
  const stackOf = (cause) =>
    cause instanceof Error && typeof cause.stack === "string" ? cause.stack.replace(/\s+$/, "") : undefined;

  return { configure, load, dispatch, handlerError: HANDLER_ERROR };
}
