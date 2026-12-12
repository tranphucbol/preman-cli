/**
 * What a script may reach, as the script editor offers it (record 014: a hand-written tree, not a
 * type service). The engine records what its sandbox really exposes in
 * `crates/preman-scripts/tests/pm-surface.json`, and `pmSurface.test.ts` holds this tree to that
 * file path for path, so a member the sandbox gains or loses fails a test before it reaches here.
 */

export type MemberKind = "property" | "method" | "namespace";
export type ScriptProtocol = "http" | "grpc";
export type ScriptPhase = "before" | "after";

/** Where a script runs. An absent part is unknown, and then every member is offered. */
export interface ScriptContext {
  readonly protocol?: ScriptProtocol;
  readonly phase?: ScriptPhase;
}

export interface Member {
  readonly label: string;
  readonly kind: MemberKind;
  /** Drawn faint beside the label: a call's arguments or what a property holds. */
  readonly detail?: string;
  readonly info?: string;
  readonly members?: readonly Member[];
  /** The contexts the member exists in; absent means every one. */
  readonly only?: ScriptContext;
}

const WORD_SEPARATOR = /\s+/;

const method = (label: string, detail?: string, info?: string): Member => ({ label, kind: "method", detail, info });
const property = (label: string, detail?: string, info?: string): Member => ({
  label,
  kind: "property",
  detail,
  info,
});
const namespace = (label: string, members: readonly Member[] = [], detail?: string): Member => ({
  label,
  kind: "namespace",
  detail,
  members,
});
/** A function that also carries members, as `pm.test.skip` or `_.chunk`. */
const callable = (label: string, members: readonly Member[], detail?: string): Member => ({
  label,
  kind: "method",
  detail,
  members,
});
const only = (context: ScriptContext, member: Member): Member => ({ ...member, only: context });
const words = (names: string): string[] => names.trim().split(WORD_SEPARATOR);
const methods = (names: string): Member[] => words(names).map((label) => method(label));
const properties = (names: string): Member[] => words(names).map((label) => property(label));
const namespaces = (names: string, members: readonly Member[] = []): Member[] =>
  words(names).map((label) => namespace(label, members));

const HTTP = { protocol: "http" } as const;
const GRPC = { protocol: "grpc" } as const;
const AFTER = { phase: "after" } as const;
const GRPC_AFTER = { protocol: "grpc", phase: "after" } as const;

const KEY = "(key)";
const KEY_VALUE = "(key, value)";
const NONE = "()";
const ENTRY = "(entry, value?)";
const CALLBACK = "(fn)";

/** `pm.environment`, `pm.globals` and `pm.collectionVariables`. */
const SCOPE: readonly Member[] = [
  method("get", KEY),
  method("set", KEY_VALUE),
  method("has", KEY),
  method("unset", KEY),
  method("clear", NONE),
  method("toObject", NONE),
];

/** The request's editable lists: headers, metadata, query and the body's form fields. */
const LIST: readonly Member[] = [
  method("add", ENTRY),
  method("upsert", ENTRY),
  method("remove", KEY),
  method("get", KEY),
  method("has", KEY),
  method("count", NONE),
  method("idx", "(index)"),
  method("all", NONE),
  method("each", CALLBACK),
  method("map", CALLBACK),
  method("filter", CALLBACK),
  method("toObject", NONE),
  method("toJSON", NONE),
  method("enabled", NONE),
];

/** A response's headers, metadata and trailers, which a script reads and never edits. */
const READ_LIST: readonly Member[] = [method("get", KEY), method("has", KEY), method("toObject", NONE)];

const REQUEST: Member = namespace(
  "request",
  [
    namespace("url", [
      property("protocol", "string"),
      property("host", "string[]"),
      property("port", "string"),
      property("path", "string[]"),
      namespace("query", LIST),
      property("hash", "string"),
      method("toString", NONE),
    ]),
    namespace("body", [
      property("mode", "string"),
      property("raw", "string"),
      namespace("urlencoded", LIST),
      namespace("formdata", LIST),
      property("changed", "boolean"),
      method("toWire", NONE),
      property("contentType", "string"),
    ]),
    property("protocol", "http | grpc"),
    only(HTTP, property("method", "string")),
    only(GRPC, property("methodPath", "string")),
    only(HTTP, namespace("headers", LIST)),
    only(GRPC, namespace("metadata", LIST)),
  ],
  "the request about to be sent",
);

const RESPONSE: Member = only(
  AFTER,
  namespace(
    "response",
    [
      property("code", "number"),
      property("status", "string"),
      property("message", "string"),
      property("responseTime", "ms"),
      property("responseSize", "bytes"),
      namespace("headers", READ_LIST),
      property("to", "chai assertion"),
      only(HTTP, method("text", NONE)),
      only(HTTP, method("json", NONE)),
      only(GRPC, namespace("metadata", READ_LIST)),
      only(GRPC, namespace("trailers", READ_LIST)),
      only(
        GRPC,
        namespace("messages", [
          method("idx", "(index)"),
          method("count", NONE),
          method("all", NONE),
          method("each", CALLBACK),
          method("map", CALLBACK),
          method("filter", CALLBACK),
          property("to", "chai assertion"),
        ]),
      ),
    ],
    "the response just received",
  ),
);

export const PM_SURFACE: readonly Member[] = [
  namespace(
    "pm",
    [
      namespace("environment", SCOPE, "the selected environment"),
      namespace("globals", SCOPE, "the workspace globals"),
      namespace("collectionVariables", SCOPE, "the collection's variables"),
      namespace("iterationData", [method("get", KEY), method("has", KEY), method("toObject", NONE)], "read only"),
      namespace(
        "variables",
        [
          method("get", KEY, "The value the request would send: the narrowest scope that has the key."),
          method("set", KEY_VALUE),
          method("has", KEY),
          method("replaceIn", "(text)"),
          method("toObject", NONE),
        ],
        "every scope, narrowest first",
      ),
      namespace("info", [
        property("requestName", "string"),
        property("eventName", "string"),
        property("iteration", "number"),
        property("iterationCount", "number"),
      ]),
      REQUEST,
      RESPONSE,
      only(GRPC_AFTER, namespace("message", [property("data"), property("timestamp", "Date")], "the first message")),
      namespace("cookies", [method("get", "(name)"), method("has", "(name)"), method("toObject", NONE)]),
      method("sendRequest", "(request, callback?)"),
      method("require", "(name)"),
      callable("test", [method("skip", "(name)"), method("todo", "(name)")], "(name, fn)"),
      method("expect", "(value)", "chai's expect"),
    ],
    "Postman's script API",
  ),
  namespace("postman", [
    method("getEnvironmentVariable", KEY),
    method("setEnvironmentVariable", KEY_VALUE),
    method("setGlobalVariable", KEY_VALUE),
  ]),
  method("require", "(name)"),
];

/** A constructor's statics and its `prototype`, as `Array.from` and `Array.prototype.map`. */
const constructor = (label: string, statics: readonly Member[], prototype: string): Member =>
  callable(label, [...statics, namespace("prototype", methods(prototype))]);

/** JavaScript's own globals as the QuickJS sandbox has them, and pm's console. */
export const BUILTINS: readonly Member[] = [
  namespace("JSON", [
    method("parse", "(text)"),
    method("stringify", "(value, replacer?, space?)"),
    ...methods("isRawJSON rawJSON"),
  ]),
  namespace("Math", [
    ...properties("E LN10 LN2 LOG10E LOG2E PI SQRT1_2 SQRT2"),
    ...methods(`abs acos acosh asin asinh atan atan2 atanh cbrt ceil clz32 cos cosh exp expm1 f16round
      floor fround hypot imul log log10 log1p log2 max min pow random round sign sin sinh sqrt
      sumPrecise tan tanh trunc`),
  ]),
  constructor(
    "Object",
    methods(`assign create defineProperties defineProperty entries freeze fromEntries
      getOwnPropertyDescriptor getOwnPropertyDescriptors getOwnPropertyNames getOwnPropertySymbols
      getPrototypeOf groupBy hasOwn is isExtensible isFrozen isSealed keys preventExtensions seal
      setPrototypeOf values`),
    "hasOwnProperty isPrototypeOf propertyIsEnumerable toLocaleString toString valueOf",
  ),
  constructor(
    "Array",
    methods("from fromAsync isArray of"),
    `at concat copyWithin entries every fill filter find findIndex findLast findLastIndex flat flatMap
      forEach includes indexOf join keys lastIndexOf map pop push reduce reduceRight reverse shift
      slice some sort splice toLocaleString toReversed toSorted toSpliced toString unshift values with`,
  ),
  constructor(
    "String",
    methods("fromCharCode fromCodePoint raw"),
    `anchor at big blink bold charAt charCodeAt codePointAt concat endsWith fixed fontcolor fontsize
      includes indexOf isWellFormed italics lastIndexOf link localeCompare match matchAll normalize
      padEnd padStart repeat replace replaceAll search slice small split startsWith strike sub substr
      substring sup toLocaleLowerCase toLocaleUpperCase toLowerCase toString toUpperCase toWellFormed
      trim trimEnd trimLeft trimRight trimStart valueOf`,
  ),
  constructor(
    "Number",
    [
      ...properties(`EPSILON MAX_SAFE_INTEGER MAX_VALUE MIN_SAFE_INTEGER MIN_VALUE NEGATIVE_INFINITY NaN
        POSITIVE_INFINITY`),
      ...methods("isFinite isInteger isNaN isSafeInteger parseFloat parseInt"),
    ],
    "toExponential toFixed toLocaleString toPrecision toString valueOf",
  ),
  constructor(
    "Date",
    methods("UTC now parse"),
    `getDate getDay getFullYear getHours getMilliseconds getMinutes getMonth getSeconds getTime
      getTimezoneOffset getUTCDate getUTCDay getUTCFullYear getUTCHours getUTCMilliseconds
      getUTCMinutes getUTCMonth getUTCSeconds getYear setDate setFullYear setHours setMilliseconds
      setMinutes setMonth setSeconds setTime setUTCDate setUTCFullYear setUTCHours setUTCMilliseconds
      setUTCMinutes setUTCMonth setUTCSeconds setYear toDateString toGMTString toISOString toJSON
      toLocaleDateString toLocaleString toLocaleTimeString toString toTimeString toUTCString valueOf`,
  ),
  constructor("Promise", methods("all allSettled any race reject resolve try withResolvers"), "catch finally then"),
  namespace("console", methods("debug error info log warn"), "lines land in the run's console"),
];

const CIPHER: readonly Member[] = [
  method("encrypt", "(message, key, options?)"),
  method("decrypt", "(ciphertext, key, options?)"),
];
const ENCODER: readonly Member[] = [method("parse", "(text)"), method("stringify", "(words)")];

/** The two libraries a script reads as globals without `require`: lodash and crypto-js. */
export const LIBRARIES: readonly Member[] = [
  callable(
    "_",
    [
      property("VERSION", "string"),
      namespace("templateSettings"),
      ...methods(`add after ary assign assignIn assignInWith assignWith at attempt before bind bindAll
        bindKey camelCase capitalize castArray ceil chain chunk clamp clone cloneDeep cloneDeepWith
        cloneWith compact concat cond conforms conformsTo constant countBy create curry curryRight
        debounce deburr defaultTo defaults defaultsDeep defer delay difference differenceBy
        differenceWith divide drop dropRight dropRightWhile dropWhile each eachRight endsWith entries
        entriesIn eq escape escapeRegExp every extend extendWith fill filter find findIndex findKey
        findLast findLastIndex findLastKey first flatMap flatMapDeep flatMapDepth flatten flattenDeep
        flattenDepth flip floor flow flowRight forEach forEachRight forIn forInRight forOwn
        forOwnRight fromPairs functions functionsIn get groupBy gt gte has hasIn head identity
        inRange includes indexOf initial intersection intersectionBy intersectionWith invert invertBy
        invoke invokeMap isArguments isArray isArrayBuffer isArrayLike isArrayLikeObject isBoolean
        isBuffer isDate isElement isEmpty isEqual isEqualWith isError isFinite isFunction isInteger
        isLength isMap isMatch isMatchWith isNaN isNative isNil isNull isNumber isObject
        isObjectLike isPlainObject isRegExp isSafeInteger isSet isString isSymbol isTypedArray
        isUndefined isWeakMap isWeakSet iteratee join kebabCase keyBy keys keysIn last lastIndexOf
        lowerCase lowerFirst lt lte map mapKeys mapValues matches matchesProperty max maxBy mean
        meanBy memoize merge mergeWith method methodOf min minBy mixin multiply negate noConflict
        noop now nth nthArg omit omitBy once orderBy over overArgs overEvery overSome pad padEnd
        padStart parseInt partial partialRight partition pick pickBy property propertyOf pull pullAll
        pullAllBy pullAllWith pullAt random range rangeRight rearg reduce reduceRight reject remove
        repeat replace rest result reverse round runInContext sample sampleSize set setWith shuffle
        size slice snakeCase some sortBy sortedIndex sortedIndexBy sortedIndexOf sortedLastIndex
        sortedLastIndexBy sortedLastIndexOf sortedUniq sortedUniqBy split spread startCase
        startsWith stubArray stubFalse stubObject stubString stubTrue subtract sum sumBy tail take
        takeRight takeRightWhile takeWhile tap template throttle thru times toArray toFinite
        toInteger toLength toLower toNumber toPairs toPairsIn toPath toPlainObject toSafeInteger
        toString toUpper transform trim trimEnd trimStart truncate unary unescape union unionBy
        unionWith uniq uniqBy uniqWith uniqueId unset unzip unzipWith update updateWith upperCase
        upperFirst values valuesIn without words wrap xor xorBy xorWith zip zipObject zipObjectDeep
        zipWith`),
    ],
    "lodash",
  ),
  namespace(
    "CryptoJS",
    [
      ...namespaces("AES Blowfish DES RC4 RC4Drop Rabbit RabbitLegacy TripleDES", CIPHER),
      ...methods(`EvpKDF HmacMD5 HmacRIPEMD160 HmacSHA1 HmacSHA224 HmacSHA256 HmacSHA3 HmacSHA384
        HmacSHA512 MD5 PBKDF2 RIPEMD160 SHA1 SHA224 SHA256 SHA3 SHA384 SHA512`),
      namespace(
        "algo",
        namespaces(`AES Blowfish DES EvpKDF HMAC MD5 PBKDF2 RC4 RC4Drop RIPEMD160 Rabbit RabbitLegacy SHA1
          SHA224 SHA256 SHA3 SHA384 SHA512 TripleDES`),
      ),
      namespace("enc", namespaces("Base64 Base64url Hex Latin1 Utf16 Utf16BE Utf16LE Utf8", ENCODER)),
      namespace("format", namespaces("Hex OpenSSL")),
      namespace("kdf", namespaces("OpenSSL")),
      namespace(
        "lib",
        namespaces(`Base BlockCipher BlockCipherMode BufferedBlockAlgorithm Cipher CipherParams Hasher
          PasswordBasedCipher SerializableCipher StreamCipher WordArray`),
      ),
      namespace("mode", namespaces("CBC CFB CTR CTRGladman ECB OFB")),
      namespace("pad", namespaces("AnsiX923 Iso10126 Iso97971 NoPadding Pkcs7 ZeroPadding")),
      namespace("x64", namespaces("Word WordArray")),
    ],
    "crypto-js",
  ),
];

/** What `require('…')` loads: `SANDBOX_PACKAGES` in `crates/preman-scripts/src/modules.rs`. */
export const REQUIRABLE: readonly string[] = [
  "ajv",
  "atob",
  "btoa",
  "chai",
  "cheerio",
  "crypto-js",
  "csv-parse/lib/sync",
  "lodash",
  "moment",
  "tv4",
  "uuid",
  "xml2js",
];

/** Whether a member exists where a script runs; an unknown part of the context hides nothing. */
export function visibleIn(member: Member, context: ScriptContext): boolean {
  const wanted = member.only;
  if (wanted === undefined) return true;
  const protocolFits =
    wanted.protocol === undefined || context.protocol === undefined || wanted.protocol === context.protocol;
  const phaseFits = wanted.phase === undefined || context.phase === undefined || wanted.phase === context.phase;
  return protocolFits && phaseFits;
}

/** Every name a script may start an expression with, in the order the list draws ties. */
export const ROOTS: readonly Member[] = [...PM_SURFACE, ...LIBRARIES, ...BUILTINS];
