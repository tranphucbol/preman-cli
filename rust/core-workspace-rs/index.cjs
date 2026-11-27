// Loads the native module built by `rust-anything build`.
const native = require('./core_workspace_rs.node')

// Structured values cross as JSON text. JSON has no `undefined`, NaN, -0, bigint, Date, Map, Set
// or bytes, and Rust strings no lone surrogates: those travel as one-key marker objects
// (`{"$undefined": true}`, `{"$num": "NaN"}`, `{"$map": [[k, v]]}`, `{"$bytes": [...]}`, ...),
// the same markers recordings use.
const replacer = function (k, v) {
  const raw = this[k]
  if (raw instanceof Date) return { $date: Number.isNaN(raw.getTime()) ? 'Invalid' : raw.toISOString() }
  if (typeof Buffer !== 'undefined' && Buffer.isBuffer(raw)) return { $buffer: Array.from(raw) }
  if (raw instanceof Uint8Array) return { $bytes: Array.from(raw) }
  if (raw instanceof Map) return { $map: [...raw] }
  if (raw instanceof Set) return { $set: [...raw] }
  return v === undefined ? { $undefined: true }
    : typeof v === 'bigint' ? { $bigint: String(v) }
    : typeof v === 'number' ? (Number.isFinite(v) && !Object.is(v, -0) ? v : { $num: Object.is(v, -0) ? '-0' : String(v) })
    : typeof v === 'string' && !v.isWellFormed() ? { $utf16: Array.from({ length: v.length }, (_, i) => v.charCodeAt(i)) }
    : v
}
const encode = v => JSON.stringify(v, replacer)
const single = (v, key) => Object.keys(v).length === 1 && key in v
const revive = v => Array.isArray(v) ? v.map(revive)
  : v !== null && typeof v === 'object'
    ? (single(v, '$undefined') ? undefined
      : single(v, '$utf16') ? fromUnits(v.$utf16)
      : single(v, '$num') ? Number(v.$num)
      : single(v, '$bigint') ? BigInt(v.$bigint)
      : single(v, '$date') ? new Date(v.$date)
      : single(v, '$bytes') ? Uint8Array.from(v.$bytes)
      : single(v, '$buffer') ? Buffer.from(v.$buffer)
      : single(v, '$map') ? new Map(v.$map.map(([k, x]) => [revive(k), revive(x)]))
      : single(v, '$set') ? new Set(v.$set.map(revive))
      : Object.fromEntries(Object.entries(v).map(([k, x]) => [k, revive(x)])))
    : v
// Most results carry no marker: skip the walk unless the text has one.
const decode = text => {
  const value = JSON.parse(text)
  return text.includes('"$') ? revive(value) : value
}
const fromUnits = (units) => {
  let out = ''
  for (let i = 0; i < units.length; i += 8192)
    out += String.fromCharCode.apply(null, Array.prototype.slice.call(units, i, i + 8192))
  return out
}

module.exports = { ...native }
const specs = {
  authTypeOf: [[1], 'raw', false],
  readRequestHeader: [[0], 'json', false],
  compareOrderThenName: [[1, 1], 'raw', false],
  listRequests: [[1], 'json', false],
  listGroups: [[1], 'json', false],
  resolveRequest: [[1, 0], 'json', false],
  targetPath: [[1], 'raw', false],
  targetLabel: [[1], 'raw', false],
  targetLabels: [[1], 'raw', false],
  resolveSelector: [[1, 0], 'json', false],
  premanConfigPath: [[1], 'raw', false],
  loadPremanConfig: [[1], 'json', false],
  readGroupDefinition: [[0, 0, 0], 'json', false],
  collectionVariablesOf: [[1], 'json', false],
  findWorkspace: [[0], 'json', false],
  requireWorkspace: [[0], 'json', false],
  listEnvironments: [[1], 'json', false],
  listEnvironmentsIn: [[0], 'json', false],
  globalsFile: [[1], 'raw', false],
  loadGlobals: [[1], 'json', false],
  loadEnvironment: [[0], 'json', false],
  findEnvironment: [[1, 0], 'json', false],
  saveEnvironmentValues: [[0, 1], 'raw', false],
  setKeyedValues: [[1, 0, 1, 0], 'raw', false],
  resolveAuth: [[1, 1], 'json', false],
  readSharedLink: [[0, 0], 'json', false],
  listSharedLinks: [[0], 'json', false],
  writeSharedLink: [[0, 0, 0, 1], 'json', false],
  nextOrder: [[1], 'raw', false],
  parseRequestDocument: [[1, 1], 'json', false],
  parseRequestFile: [[1], 'json', false],
  resolveDeclaredSpec: [[0, 0, 0], 'json', false],
}
const classes = {

}
const convert = result => result === 'json' ? decode : result === 'units' ? fromUnits : x => x
// An omitted structured argument is `undefined`, not a missing value.
const prepare = (a, structured) => Array.from({ length: Math.max(a.length, structured.length) }, (_, i) => structured[i] ? encode(a[i]) : a[i])
// Functions: [structured arguments, result kind, async].
for (const [name, [structured, result, isAsync]] of Object.entries(specs)) {
  const call = native[name]
  const out = convert(result)
  module.exports[name] = isAsync
    ? async (...a) => out(await call(...prepare(a, structured)))
    : (...a) => out(call(...prepare(a, structured)))
}
// Classes: a JS class around the native one, converting arguments and results.
const INNER = Symbol('native')
for (const [name, [ctor, methods]] of Object.entries(classes)) {
  const Native = native[name]
  const Wrapped = { [name]: class { constructor(...a) { this[INNER] = new Native(...prepare(a, ctor)) } } }[name]
  for (const [method, [structured, result]] of Object.entries(methods)) {
    const out = convert(result)
    Wrapped.prototype[method] = function (...a) { return out(this[INNER][method](...prepare(a, structured))) }
  }
  module.exports[name] = Wrapped
}

// The binary wire (see rust-anything's `wire.rs`): arguments are written into `wIn`, results read
// from `wOut`; both are registered with the native module once.
let wIn = new Uint8Array(1 << 16), wOut = new Uint8Array(1 << 16)
// Its own ArrayBuffer: Bun (JavaScriptCore) may relocate a small typed array whose `.buffer`
// nobody read, and Rust then reads a length of 0 and reports `wire data ended early`.
const wLen = new Uint32Array(new ArrayBuffer(4))
let iv = new DataView(wIn.buffer), ov = new DataView(wOut.buffer), at = 0, p = 0
native.rustAnythingWireInit(wIn, wOut, wLen)
const regrow = () => native.rustAnythingWireInit(wIn, wOut, wLen)
// Runs a wire function; a result larger than `wOut` is fetched once `wOut` has grown.
const wireCall = fn => {
  wLen[0] = at
  const n = fn()
  if (Number.isNaN(n)) return false
  if (n === Infinity) {
    p = 0
    throw new Error(rStr())
  }
  if (n < 0) {
    wOut = new Uint8Array(Math.max(wOut.length * 2, -n))
    ov = new DataView(wOut.buffer)
    native.rustAnythingWireInit(wIn, wOut, wLen)
    native.rustAnythingWireFlush()
  }
  p = 0
  return true
}

const need = n => {
  if (at + n <= wIn.length) return
  const grown = new Uint8Array(Math.max(wIn.length * 2, at + n))
  grown.set(wIn)
  wIn = grown
  iv = new DataView(wIn.buffer)
  regrow()
}
const wU8 = v => { need(1); iv.setUint8(at++, v) }
const wU32 = v => { need(4); iv.setUint32(at, v, true); at += 4 }
const wF64 = v => { need(8); iv.setFloat64(at, v, true); at += 8 }
const wUnits = s => {
  need(4 + 2 * s.length)
  iv.setUint32(at, s.length, true)
  at += 4
  for (let i = 0; i < s.length; i++) { iv.setUint16(at, s.charCodeAt(i), true); at += 2 }
}
const wStr = s => { wU8(4); wUnits(s) }
const wDyn = v => {
  switch (typeof v) {
    case 'undefined': wU8(0); return true
    case 'boolean': wU8(v ? 3 : 2); return true
    case 'number': wU8(4); wF64(v); return true
    case 'string': wU8(5); wUnits(v); return true
    case 'object':
      if (v === null) { wU8(1); return true }
      if (Array.isArray(v)) {
        wU8(6); wU32(v.length)
        for (let i = 0; i < v.length; i++) if (!wDyn(v[i])) return false
        return true
      }
      if (Object.getPrototypeOf(v) !== Object.prototype && Object.getPrototypeOf(v) !== null) return false
      {
        const keys = Object.keys(v)
        wU8(7); wU32(keys.length)
        for (const k of keys) { wUnits(k); if (!wDyn(v[k])) return false }
        return true
      }
  }
  return false
}
const rU8 = () => ov.getUint8(p++)
const rU32 = () => { const v = ov.getUint32(p, true); p += 4; return v }
const rF64 = () => { const v = ov.getFloat64(p, true); p += 8; return v }
// ignoreBOM: a leading U+FEFF is part of the string, not a byte-order mark.
const utf16 = new TextDecoder('utf-16le', { ignoreBOM: true })
const rUnits = (wellFormed) => {
  const n = rU32()
  let s
  if (n > 24 && wellFormed) s = utf16.decode(wOut.subarray(p, p + 2 * n))
  else {
    s = ''
    for (let i = 0; i < n; i++) s += String.fromCharCode(ov.getUint16(p + 2 * i, true))
  }
  p += 2 * n
  return s
}
// Tag 1: a string from Rust (well-formed); 4: raw code units, lone surrogates included.
const rStr = () => rUnits(rU8() === 1)
const rDyn = () => {
  switch (rU8()) {
    case 0: return undefined
    case 1: return null
    case 2: return false
    case 3: return true
    case 4: return rF64()
    case 5: return rUnits(false)
    case 6: { const n = rU32(); const a = new Array(n); for (let i = 0; i < n; i++) a[i] = rDyn(); return a }
    case 7: { const n = rU32(); const o = {}; for (let i = 0; i < n; i++) { const k = rUnits(false); o[k] = rDyn() } return o }
  }
}

// `writeFileAtomic`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.writeFileAtomic
const call = native.writeFileAtomicWire
const encode = (a0, a1) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
if (typeof a1 !== 'string') return false
wStr(a1)
return true
}
const decode = () => {
let t
return t
}
module.exports.writeFileAtomic = function writeFileAtomic (a0, a1) {
  if (illFormed(a0)) throw new TypeError('argument 1 of writeFileAtomic has a lone surrogate, which a Rust String cannot hold')
  if (illFormed(a1)) throw new TypeError('argument 2 of writeFileAtomic has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `bundledProtoRoot`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.bundledProtoRoot
const call = native.bundledProtoRootWire
const encode = () => {
at = 0
return true
}
const decode = () => {
let t
{
const g0 = rU8()
if (g0 === 0) t = undefined
else if (g0 === 2) t = null
else {
t = rStr()
}
}
return t
}
module.exports.bundledProtoRoot = function bundledProtoRoot () {
  try {
    if (arguments.length <= 0 && encode() && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `withBundledProtoRoot`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.withBundledProtoRoot
const call = native.withBundledProtoRootWire
const encode = (a0) => {
at = 0
if (!Array.isArray(a0)) return false
wU8(1)
wU32(a0.length)
for (let i0 = 0; i0 < a0.length; i0++) {
const v0 = a0[i0]
if (typeof v0 !== 'string') return false
wStr(v0)
}
return true
}
const decode = () => {
let t
if (rU8() === 0) t = null
else {
const n0 = rU32()
const a0 = new Array(n0)
for (let i0 = 0; i0 < n0; i0++) {
let v0
v0 = rStr()
a0[i0] = v0
}
t = a0
}
return t
}
module.exports.withBundledProtoRoot = function withBundledProtoRoot (a0) {
  if (illFormed(a0)) throw new TypeError('argument 1 of withBundledProtoRoot has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `authTypeOf`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.authTypeOf
const call = native.authTypeOfWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
{
const g0 = rU8()
if (g0 === 0) t = undefined
else if (g0 === 2) t = null
else {
t = rStr()
}
}
return t
}
module.exports.authTypeOf = function authTypeOf (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `readRequestHeader`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.readRequestHeader
const call = native.readRequestHeaderWire
const encode = (a0) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
return true
}
const decode = () => {
let t
{
const o0 = {}
const n0 = rU8()
for (let j0 = 0; j0 < n0; j0++) {
switch (rU8()) {
case 0: {
let v0
v0 = rStr()
o0["name"] = v0
break
}
case 1: {
let v0
v0 = rStr()
o0["kind"] = v0
break
}
case 2: {
let v0
{
const g1 = rU8()
if (g1 === 0) v0 = undefined
else if (g1 === 2) v0 = null
else {
v0 = rF64()
}
}
o0["order"] = v0
break
}
case 3: {
let v0
{
const g1 = rU8()
if (g1 === 0) v0 = undefined
else if (g1 === 2) v0 = null
else {
v0 = rStr()
}
}
o0["label"] = v0
break
}
case 4: {
let v0
{
const g1 = rU8()
if (g1 === 0) v0 = undefined
else if (g1 === 2) v0 = null
else {
v0 = rStr()
}
}
o0["auth"] = v0
break
}
default: {
const k0 = rStr()
o0[k0] = rDyn()
}
}
}
t = o0
}
return t
}
module.exports.readRequestHeader = function readRequestHeader (a0) {
  if (illFormed(a0)) throw new TypeError('argument 1 of readRequestHeader has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `compareOrderThenName`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.compareOrderThenName
const call = native.compareOrderThenNameWire
const encode = (a0, a1) => {
at = 0
if (!wDyn(a0)) return false
if (!wDyn(a1)) return false
return true
}
const decode = () => {
let t
t = rF64()
return t
}
module.exports.compareOrderThenName = function compareOrderThenName (a0, a1) {
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `listRequests`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.listRequests
const call = native.listRequestsWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
if (rU8() === 0) t = null
else {
const n0 = rU32()
const a0 = new Array(n0)
for (let i0 = 0; i0 < n0; i0++) {
let v0
{
const o1 = {}
const n1 = rU8()
for (let j1 = 0; j1 < n1; j1++) {
switch (rU8()) {
case 0: {
let v1
v1 = rStr()
o1["filePath"] = v1
break
}
case 1: {
let v1
v1 = rStr()
o1["file"] = v1
break
}
case 2: {
let v1
v1 = rStr()
o1["name"] = v1
break
}
case 3: {
let v1
v1 = rStr()
o1["kind"] = v1
break
}
case 4: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
v1 = rF64()
}
}
o1["order"] = v1
break
}
case 5: {
let v1
v1 = rStr()
o1["collection"] = v1
break
}
case 6: {
let v1
if (rU8() === 0) v1 = null
else {
const n2 = rU32()
const a2 = new Array(n2)
for (let i2 = 0; i2 < n2; i2++) {
let v2
v2 = rStr()
a2[i2] = v2
}
v1 = a2
}
o1["folders"] = v1
break
}
case 7: {
let v1
v1 = rStr()
o1["path"] = v1
break
}
case 8: {
let v1
if (rU8() === 0) v1 = null
else {
const n2 = rU32()
const a2 = new Array(n2)
for (let i2 = 0; i2 < n2; i2++) {
let v2
{
const o3 = {}
const n3 = rU8()
for (let j3 = 0; j3 < n3; j3++) {
switch (rU8()) {
case 0: {
let v3
v3 = rStr()
o3["path"] = v3
break
}
case 1: {
let v3
v3 = rStr()
o3["name"] = v3
break
}
case 2: {
let v3
v3 = rDyn()
o3["kind"] = v3
break
}
case 3: {
let v3
{
const g4 = rU8()
if (g4 === 0) v3 = undefined
else if (g4 === 2) v3 = null
else {
v3 = rF64()
}
}
o3["order"] = v3
break
}
case 4: {
let v3
if (rU8() === 0) v3 = null
else {
const n4 = rU32()
const a4 = new Array(n4)
for (let i4 = 0; i4 < n4; i4++) {
let v4
v4 = rDyn()
a4[i4] = v4
}
v3 = a4
}
o3["scripts"] = v3
break
}
case 5: {
let v3
v3 = rDyn()
o3["auth"] = v3
break
}
case 6: {
let v3
v3 = rDyn()
o3["variables"] = v3
break
}
case 7: {
let v3
{
const g4 = rU8()
if (g4 === 0) v3 = undefined
else if (g4 === 2) v3 = null
else {
v3 = rStr()
}
}
o3["filePath"] = v3
break
}
default: {
const k3 = rStr()
o3[k3] = rDyn()
}
}
}
v2 = o3
}
a2[i2] = v2
}
v1 = a2
}
o1["ancestors"] = v1
break
}
case 9: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
v1 = rStr()
}
}
o1["label"] = v1
break
}
default: {
const k1 = rStr()
o1[k1] = rDyn()
}
}
}
v0 = o1
}
a0[i0] = v0
}
t = a0
}
return t
}
module.exports.listRequests = function listRequests (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `listGroups`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.listGroups
const call = native.listGroupsWire
const encode = (a0) => {
at = 0
if (!Array.isArray(a0)) return false
wU8(1)
wU32(a0.length)
for (let i0 = 0; i0 < a0.length; i0++) {
const v0 = a0[i0]
if (v0 === null || typeof v0 !== 'object' || Array.isArray(v0)) return false
{
const at1 = at
wU8(0)
let n1 = 0, r1 = 0
for (const k1 in v0) {
switch (k1) {
case "filePath": {
wU8(0)
r1++
const f1 = v0[k1]
if (typeof f1 !== 'string') return false
wStr(f1)
break
}
case "file": {
wU8(1)
r1++
const f1 = v0[k1]
if (typeof f1 !== 'string') return false
wStr(f1)
break
}
case "name": {
wU8(2)
r1++
const f1 = v0[k1]
if (typeof f1 !== 'string') return false
wStr(f1)
break
}
case "kind": {
wU8(3)
r1++
const f1 = v0[k1]
if (typeof f1 !== 'string') return false
wStr(f1)
break
}
case "order": {
wU8(4)
const f1 = v0[k1]
if (f1 === undefined) {
wU8(0)
} else if (f1 === null) {
return false
wU8(2)
} else {
wU8(1)
if (typeof f1 !== 'number') return false
wF64(f1)
}
break
}
case "collection": {
wU8(5)
r1++
const f1 = v0[k1]
if (typeof f1 !== 'string') return false
wStr(f1)
break
}
case "folders": {
wU8(6)
r1++
const f1 = v0[k1]
if (!Array.isArray(f1)) return false
wU8(1)
wU32(f1.length)
for (let i2 = 0; i2 < f1.length; i2++) {
const v2 = f1[i2]
if (typeof v2 !== 'string') return false
wStr(v2)
}
break
}
case "path": {
wU8(7)
r1++
const f1 = v0[k1]
if (typeof f1 !== 'string') return false
wStr(f1)
break
}
case "ancestors": {
wU8(8)
r1++
const f1 = v0[k1]
if (!Array.isArray(f1)) return false
wU8(1)
wU32(f1.length)
for (let i2 = 0; i2 < f1.length; i2++) {
const v2 = f1[i2]
if (v2 === null || typeof v2 !== 'object' || Array.isArray(v2)) return false
{
const at3 = at
wU8(0)
let n3 = 0, r3 = 0
for (const k3 in v2) {
switch (k3) {
case "path": {
wU8(0)
r3++
const f3 = v2[k3]
if (typeof f3 !== 'string') return false
wStr(f3)
break
}
case "name": {
wU8(1)
r3++
const f3 = v2[k3]
if (typeof f3 !== 'string') return false
wStr(f3)
break
}
case "kind": {
wU8(2)
const f3 = v2[k3]
if (!wDyn(f3)) return false
break
}
case "order": {
wU8(3)
const f3 = v2[k3]
if (f3 === undefined) {
wU8(0)
} else if (f3 === null) {
return false
wU8(2)
} else {
wU8(1)
if (typeof f3 !== 'number') return false
wF64(f3)
}
break
}
case "scripts": {
wU8(4)
r3++
const f3 = v2[k3]
if (!Array.isArray(f3)) return false
wU8(1)
wU32(f3.length)
for (let i4 = 0; i4 < f3.length; i4++) {
const v4 = f3[i4]
if (!wDyn(v4)) return false
}
break
}
case "auth": {
wU8(5)
const f3 = v2[k3]
if (!wDyn(f3)) return false
break
}
case "variables": {
wU8(6)
const f3 = v2[k3]
if (!wDyn(f3)) return false
break
}
case "filePath": {
wU8(7)
const f3 = v2[k3]
if (f3 === undefined) {
wU8(0)
} else if (f3 === null) {
return false
wU8(2)
} else {
wU8(1)
if (typeof f3 !== 'string') return false
wStr(f3)
}
break
}
default: return false
}
if (++n3 > 255) return false
}
if (r3 !== 3) return false
iv.setUint8(at3, n3)
}
}
break
}
case "label": {
wU8(9)
const f1 = v0[k1]
if (f1 === undefined) {
wU8(0)
} else if (f1 === null) {
return false
wU8(2)
} else {
wU8(1)
if (typeof f1 !== 'string') return false
wStr(f1)
}
break
}
default: return false
}
if (++n1 > 255) return false
}
if (r1 !== 8) return false
iv.setUint8(at1, n1)
}
}
return true
}
const decode = () => {
let t
if (rU8() === 0) t = null
else {
const n0 = rU32()
const a0 = new Array(n0)
for (let i0 = 0; i0 < n0; i0++) {
let v0
{
const o1 = {}
const n1 = rU8()
for (let j1 = 0; j1 < n1; j1++) {
switch (rU8()) {
case 0: {
let v1
v1 = rStr()
o1["path"] = v1
break
}
case 1: {
let v1
v1 = rStr()
o1["name"] = v1
break
}
case 2: {
let v1
v1 = rStr()
o1["kind"] = v1
break
}
case 3: {
let v1
{
const o2 = {}
const n2 = rU8()
for (let j2 = 0; j2 < n2; j2++) {
switch (rU8()) {
case 0: {
let v2
v2 = rStr()
o2["path"] = v2
break
}
case 1: {
let v2
v2 = rStr()
o2["name"] = v2
break
}
case 2: {
let v2
v2 = rStr()
o2["kind"] = v2
break
}
case 3: {
let v2
{
const g3 = rU8()
if (g3 === 0) v2 = undefined
else if (g3 === 2) v2 = null
else {
v2 = rF64()
}
}
o2["order"] = v2
break
}
case 4: {
let v2
if (rU8() === 0) v2 = null
else {
const n3 = rU32()
const a3 = new Array(n3)
for (let i3 = 0; i3 < n3; i3++) {
let v3
v3 = rDyn()
a3[i3] = v3
}
v2 = a3
}
o2["scripts"] = v2
break
}
case 5: {
let v2
v2 = rDyn()
o2["auth"] = v2
break
}
case 6: {
let v2
if (rU8() === 0) v2 = null
else {
const n3 = rU32()
const o3 = {}
for (let i3 = 0; i3 < n3; i3++) {
const k3 = rStr()
let v3
v3 = rDyn()
o3[k3] = v3
}
v2 = o3
}
o2["variables"] = v2
break
}
case 7: {
let v2
{
const g3 = rU8()
if (g3 === 0) v2 = undefined
else if (g3 === 2) v2 = null
else {
v2 = rStr()
}
}
o2["filePath"] = v2
break
}
default: {
const k2 = rStr()
o2[k2] = rDyn()
}
}
}
v1 = o2
}
o1["definition"] = v1
break
}
case 4: {
let v1
if (rU8() === 0) v1 = null
else {
const n2 = rU32()
const a2 = new Array(n2)
for (let i2 = 0; i2 < n2; i2++) {
let v2
{
const o3 = {}
const n3 = rU8()
for (let j3 = 0; j3 < n3; j3++) {
switch (rU8()) {
case 0: {
let v3
v3 = rStr()
o3["filePath"] = v3
break
}
case 1: {
let v3
v3 = rStr()
o3["file"] = v3
break
}
case 2: {
let v3
v3 = rStr()
o3["name"] = v3
break
}
case 3: {
let v3
v3 = rStr()
o3["kind"] = v3
break
}
case 4: {
let v3
{
const g4 = rU8()
if (g4 === 0) v3 = undefined
else if (g4 === 2) v3 = null
else {
v3 = rF64()
}
}
o3["order"] = v3
break
}
case 5: {
let v3
v3 = rStr()
o3["collection"] = v3
break
}
case 6: {
let v3
if (rU8() === 0) v3 = null
else {
const n4 = rU32()
const a4 = new Array(n4)
for (let i4 = 0; i4 < n4; i4++) {
let v4
v4 = rDyn()
a4[i4] = v4
}
v3 = a4
}
o3["folders"] = v3
break
}
case 7: {
let v3
v3 = rStr()
o3["path"] = v3
break
}
case 8: {
let v3
if (rU8() === 0) v3 = null
else {
const n4 = rU32()
const a4 = new Array(n4)
for (let i4 = 0; i4 < n4; i4++) {
let v4
v4 = rDyn()
a4[i4] = v4
}
v3 = a4
}
o3["ancestors"] = v3
break
}
case 9: {
let v3
{
const g4 = rU8()
if (g4 === 0) v3 = undefined
else if (g4 === 2) v3 = null
else {
v3 = rStr()
}
}
o3["label"] = v3
break
}
default: {
const k3 = rStr()
o3[k3] = rDyn()
}
}
}
v2 = o3
}
a2[i2] = v2
}
v1 = a2
}
o1["requests"] = v1
break
}
default: {
const k1 = rStr()
o1[k1] = rDyn()
}
}
}
v0 = o1
}
a0[i0] = v0
}
t = a0
}
return t
}
module.exports.listGroups = function listGroups (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `resolveRequest`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.resolveRequest
const call = native.resolveRequestWire
const encode = (a0, a1) => {
at = 0
if (!Array.isArray(a0)) return false
wU8(1)
wU32(a0.length)
for (let i0 = 0; i0 < a0.length; i0++) {
const v0 = a0[i0]
if (v0 === null || typeof v0 !== 'object' || Array.isArray(v0)) return false
{
const at1 = at
wU8(0)
let n1 = 0, r1 = 0
for (const k1 in v0) {
switch (k1) {
case "filePath": {
wU8(0)
r1++
const f1 = v0[k1]
if (typeof f1 !== 'string') return false
wStr(f1)
break
}
case "file": {
wU8(1)
r1++
const f1 = v0[k1]
if (typeof f1 !== 'string') return false
wStr(f1)
break
}
case "name": {
wU8(2)
r1++
const f1 = v0[k1]
if (typeof f1 !== 'string') return false
wStr(f1)
break
}
case "kind": {
wU8(3)
r1++
const f1 = v0[k1]
if (typeof f1 !== 'string') return false
wStr(f1)
break
}
case "order": {
wU8(4)
const f1 = v0[k1]
if (f1 === undefined) {
wU8(0)
} else if (f1 === null) {
return false
wU8(2)
} else {
wU8(1)
if (typeof f1 !== 'number') return false
wF64(f1)
}
break
}
case "collection": {
wU8(5)
r1++
const f1 = v0[k1]
if (typeof f1 !== 'string') return false
wStr(f1)
break
}
case "folders": {
wU8(6)
r1++
const f1 = v0[k1]
if (!Array.isArray(f1)) return false
wU8(1)
wU32(f1.length)
for (let i2 = 0; i2 < f1.length; i2++) {
const v2 = f1[i2]
if (typeof v2 !== 'string') return false
wStr(v2)
}
break
}
case "path": {
wU8(7)
r1++
const f1 = v0[k1]
if (typeof f1 !== 'string') return false
wStr(f1)
break
}
case "ancestors": {
wU8(8)
r1++
const f1 = v0[k1]
if (!Array.isArray(f1)) return false
wU8(1)
wU32(f1.length)
for (let i2 = 0; i2 < f1.length; i2++) {
const v2 = f1[i2]
if (v2 === null || typeof v2 !== 'object' || Array.isArray(v2)) return false
{
const at3 = at
wU8(0)
let n3 = 0, r3 = 0
for (const k3 in v2) {
switch (k3) {
case "path": {
wU8(0)
r3++
const f3 = v2[k3]
if (typeof f3 !== 'string') return false
wStr(f3)
break
}
case "name": {
wU8(1)
r3++
const f3 = v2[k3]
if (typeof f3 !== 'string') return false
wStr(f3)
break
}
case "kind": {
wU8(2)
const f3 = v2[k3]
if (!wDyn(f3)) return false
break
}
case "order": {
wU8(3)
const f3 = v2[k3]
if (f3 === undefined) {
wU8(0)
} else if (f3 === null) {
return false
wU8(2)
} else {
wU8(1)
if (typeof f3 !== 'number') return false
wF64(f3)
}
break
}
case "scripts": {
wU8(4)
r3++
const f3 = v2[k3]
if (!Array.isArray(f3)) return false
wU8(1)
wU32(f3.length)
for (let i4 = 0; i4 < f3.length; i4++) {
const v4 = f3[i4]
if (!wDyn(v4)) return false
}
break
}
case "auth": {
wU8(5)
const f3 = v2[k3]
if (!wDyn(f3)) return false
break
}
case "variables": {
wU8(6)
const f3 = v2[k3]
if (!wDyn(f3)) return false
break
}
case "filePath": {
wU8(7)
const f3 = v2[k3]
if (f3 === undefined) {
wU8(0)
} else if (f3 === null) {
return false
wU8(2)
} else {
wU8(1)
if (typeof f3 !== 'string') return false
wStr(f3)
}
break
}
default: return false
}
if (++n3 > 255) return false
}
if (r3 !== 3) return false
iv.setUint8(at3, n3)
}
}
break
}
case "label": {
wU8(9)
const f1 = v0[k1]
if (f1 === undefined) {
wU8(0)
} else if (f1 === null) {
return false
wU8(2)
} else {
wU8(1)
if (typeof f1 !== 'string') return false
wStr(f1)
}
break
}
default: return false
}
if (++n1 > 255) return false
}
if (r1 !== 8) return false
iv.setUint8(at1, n1)
}
}
if (typeof a1 !== 'string') return false
wStr(a1)
return true
}
const decode = () => {
let t
{
const o0 = {}
const n0 = rU8()
for (let j0 = 0; j0 < n0; j0++) {
switch (rU8()) {
case 0: {
let v0
{
const g1 = rU8()
if (g1 === 0) v0 = undefined
else if (g1 === 2) v0 = null
else {
{
const o2 = {}
const n2 = rU8()
for (let j2 = 0; j2 < n2; j2++) {
switch (rU8()) {
case 0: {
let v2
v2 = rStr()
o2["filePath"] = v2
break
}
case 1: {
let v2
v2 = rStr()
o2["file"] = v2
break
}
case 2: {
let v2
v2 = rStr()
o2["name"] = v2
break
}
case 3: {
let v2
v2 = rStr()
o2["kind"] = v2
break
}
case 4: {
let v2
{
const g3 = rU8()
if (g3 === 0) v2 = undefined
else if (g3 === 2) v2 = null
else {
v2 = rF64()
}
}
o2["order"] = v2
break
}
case 5: {
let v2
v2 = rStr()
o2["collection"] = v2
break
}
case 6: {
let v2
if (rU8() === 0) v2 = null
else {
const n3 = rU32()
const a3 = new Array(n3)
for (let i3 = 0; i3 < n3; i3++) {
let v3
v3 = rStr()
a3[i3] = v3
}
v2 = a3
}
o2["folders"] = v2
break
}
case 7: {
let v2
v2 = rStr()
o2["path"] = v2
break
}
case 8: {
let v2
if (rU8() === 0) v2 = null
else {
const n3 = rU32()
const a3 = new Array(n3)
for (let i3 = 0; i3 < n3; i3++) {
let v3
v3 = rDyn()
a3[i3] = v3
}
v2 = a3
}
o2["ancestors"] = v2
break
}
case 9: {
let v2
{
const g3 = rU8()
if (g3 === 0) v2 = undefined
else if (g3 === 2) v2 = null
else {
v2 = rStr()
}
}
o2["label"] = v2
break
}
default: {
const k2 = rStr()
o2[k2] = rDyn()
}
}
}
v0 = o2
}
}
}
o0["match"] = v0
break
}
case 1: {
let v0
if (rU8() === 0) v0 = null
else {
const n1 = rU32()
const a1 = new Array(n1)
for (let i1 = 0; i1 < n1; i1++) {
let v1
{
const o2 = {}
const n2 = rU8()
for (let j2 = 0; j2 < n2; j2++) {
switch (rU8()) {
case 0: {
let v2
v2 = rStr()
o2["filePath"] = v2
break
}
case 1: {
let v2
v2 = rStr()
o2["file"] = v2
break
}
case 2: {
let v2
v2 = rStr()
o2["name"] = v2
break
}
case 3: {
let v2
v2 = rStr()
o2["kind"] = v2
break
}
case 4: {
let v2
{
const g3 = rU8()
if (g3 === 0) v2 = undefined
else if (g3 === 2) v2 = null
else {
v2 = rF64()
}
}
o2["order"] = v2
break
}
case 5: {
let v2
v2 = rStr()
o2["collection"] = v2
break
}
case 6: {
let v2
if (rU8() === 0) v2 = null
else {
const n3 = rU32()
const a3 = new Array(n3)
for (let i3 = 0; i3 < n3; i3++) {
let v3
v3 = rStr()
a3[i3] = v3
}
v2 = a3
}
o2["folders"] = v2
break
}
case 7: {
let v2
v2 = rStr()
o2["path"] = v2
break
}
case 8: {
let v2
if (rU8() === 0) v2 = null
else {
const n3 = rU32()
const a3 = new Array(n3)
for (let i3 = 0; i3 < n3; i3++) {
let v3
v3 = rDyn()
a3[i3] = v3
}
v2 = a3
}
o2["ancestors"] = v2
break
}
case 9: {
let v2
{
const g3 = rU8()
if (g3 === 0) v2 = undefined
else if (g3 === 2) v2 = null
else {
v2 = rStr()
}
}
o2["label"] = v2
break
}
default: {
const k2 = rStr()
o2[k2] = rDyn()
}
}
}
v1 = o2
}
a1[i1] = v1
}
v0 = a1
}
o0["candidates"] = v0
break
}
default: {
const k0 = rStr()
o0[k0] = rDyn()
}
}
}
t = o0
}
return t
}
module.exports.resolveRequest = function resolveRequest (a0, a1) {
  if (illFormed(a1)) throw new TypeError('argument 2 of resolveRequest has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `targetPath`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.targetPath
const call = native.targetPathWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.targetPath = function targetPath (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `targetLabel`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.targetLabel
const call = native.targetLabelWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.targetLabel = function targetLabel (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `targetLabels`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.targetLabels
const call = native.targetLabelsWire
const encode = (a0) => {
at = 0
if (!Array.isArray(a0)) return false
wU8(1)
wU32(a0.length)
for (let i0 = 0; i0 < a0.length; i0++) {
const v0 = a0[i0]
if (!wDyn(v0)) return false
}
return true
}
const decode = () => {
let t
if (rU8() === 0) t = null
else {
const n0 = rU32()
const a0 = new Array(n0)
for (let i0 = 0; i0 < n0; i0++) {
let v0
v0 = rStr()
a0[i0] = v0
}
t = a0
}
return t
}
module.exports.targetLabels = function targetLabels (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `resolveSelector`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.resolveSelector
const call = native.resolveSelectorWire
const encode = (a0, a1) => {
at = 0
if (!Array.isArray(a0)) return false
wU8(1)
wU32(a0.length)
for (let i0 = 0; i0 < a0.length; i0++) {
const v0 = a0[i0]
if (v0 === null || typeof v0 !== 'object' || Array.isArray(v0)) return false
{
const at1 = at
wU8(0)
let n1 = 0, r1 = 0
for (const k1 in v0) {
switch (k1) {
case "filePath": {
wU8(0)
r1++
const f1 = v0[k1]
if (typeof f1 !== 'string') return false
wStr(f1)
break
}
case "file": {
wU8(1)
r1++
const f1 = v0[k1]
if (typeof f1 !== 'string') return false
wStr(f1)
break
}
case "name": {
wU8(2)
r1++
const f1 = v0[k1]
if (typeof f1 !== 'string') return false
wStr(f1)
break
}
case "kind": {
wU8(3)
r1++
const f1 = v0[k1]
if (typeof f1 !== 'string') return false
wStr(f1)
break
}
case "order": {
wU8(4)
const f1 = v0[k1]
if (f1 === undefined) {
wU8(0)
} else if (f1 === null) {
return false
wU8(2)
} else {
wU8(1)
if (typeof f1 !== 'number') return false
wF64(f1)
}
break
}
case "collection": {
wU8(5)
r1++
const f1 = v0[k1]
if (typeof f1 !== 'string') return false
wStr(f1)
break
}
case "folders": {
wU8(6)
r1++
const f1 = v0[k1]
if (!Array.isArray(f1)) return false
wU8(1)
wU32(f1.length)
for (let i2 = 0; i2 < f1.length; i2++) {
const v2 = f1[i2]
if (typeof v2 !== 'string') return false
wStr(v2)
}
break
}
case "path": {
wU8(7)
r1++
const f1 = v0[k1]
if (typeof f1 !== 'string') return false
wStr(f1)
break
}
case "ancestors": {
wU8(8)
r1++
const f1 = v0[k1]
if (!Array.isArray(f1)) return false
wU8(1)
wU32(f1.length)
for (let i2 = 0; i2 < f1.length; i2++) {
const v2 = f1[i2]
if (v2 === null || typeof v2 !== 'object' || Array.isArray(v2)) return false
{
const at3 = at
wU8(0)
let n3 = 0, r3 = 0
for (const k3 in v2) {
switch (k3) {
case "path": {
wU8(0)
r3++
const f3 = v2[k3]
if (typeof f3 !== 'string') return false
wStr(f3)
break
}
case "name": {
wU8(1)
r3++
const f3 = v2[k3]
if (typeof f3 !== 'string') return false
wStr(f3)
break
}
case "kind": {
wU8(2)
const f3 = v2[k3]
if (!wDyn(f3)) return false
break
}
case "order": {
wU8(3)
const f3 = v2[k3]
if (f3 === undefined) {
wU8(0)
} else if (f3 === null) {
return false
wU8(2)
} else {
wU8(1)
if (typeof f3 !== 'number') return false
wF64(f3)
}
break
}
case "scripts": {
wU8(4)
r3++
const f3 = v2[k3]
if (!Array.isArray(f3)) return false
wU8(1)
wU32(f3.length)
for (let i4 = 0; i4 < f3.length; i4++) {
const v4 = f3[i4]
if (!wDyn(v4)) return false
}
break
}
case "auth": {
wU8(5)
const f3 = v2[k3]
if (!wDyn(f3)) return false
break
}
case "variables": {
wU8(6)
const f3 = v2[k3]
if (!wDyn(f3)) return false
break
}
case "filePath": {
wU8(7)
const f3 = v2[k3]
if (f3 === undefined) {
wU8(0)
} else if (f3 === null) {
return false
wU8(2)
} else {
wU8(1)
if (typeof f3 !== 'string') return false
wStr(f3)
}
break
}
default: return false
}
if (++n3 > 255) return false
}
if (r3 !== 3) return false
iv.setUint8(at3, n3)
}
}
break
}
case "label": {
wU8(9)
const f1 = v0[k1]
if (f1 === undefined) {
wU8(0)
} else if (f1 === null) {
return false
wU8(2)
} else {
wU8(1)
if (typeof f1 !== 'string') return false
wStr(f1)
}
break
}
default: return false
}
if (++n1 > 255) return false
}
if (r1 !== 8) return false
iv.setUint8(at1, n1)
}
}
if (typeof a1 !== 'string') return false
wStr(a1)
return true
}
const decode = () => {
let t
{
const o0 = {}
const n0 = rU8()
for (let j0 = 0; j0 < n0; j0++) {
switch (rU8()) {
case 0: {
let v0
v0 = rDyn()
o0["target"] = v0
break
}
case 1: {
let v0
if (rU8() === 0) v0 = null
else {
const n1 = rU32()
const a1 = new Array(n1)
for (let i1 = 0; i1 < n1; i1++) {
let v1
v1 = rDyn()
a1[i1] = v1
}
v0 = a1
}
o0["candidates"] = v0
break
}
default: {
const k0 = rStr()
o0[k0] = rDyn()
}
}
}
t = o0
}
return t
}
module.exports.resolveSelector = function resolveSelector (a0, a1) {
  if (illFormed(a1)) throw new TypeError('argument 2 of resolveSelector has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `premanConfigPath`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.premanConfigPath
const call = native.premanConfigPathWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.premanConfigPath = function premanConfigPath (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `loadPremanConfig`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.loadPremanConfig
const call = native.loadPremanConfigWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
{
const g0 = rU8()
if (g0 === 0) t = undefined
else if (g0 === 2) t = null
else {
{
const o1 = {}
const n1 = rU8()
for (let j1 = 0; j1 < n1; j1++) {
switch (rU8()) {
case 0: {
let v1
{
const o2 = {}
const n2 = rU8()
for (let j2 = 0; j2 < n2; j2++) {
switch (rU8()) {
case 0: {
let v2
{
const g3 = rU8()
if (g3 === 0) v2 = undefined
else if (g3 === 2) v2 = null
else {
v2 = rStr()
}
}
o2["extraCaCerts"] = v2
break
}
case 1: {
let v2
{
const g3 = rU8()
if (g3 === 0) v2 = undefined
else if (g3 === 2) v2 = null
else {
v2 = rStr()
}
}
o2["clientCert"] = v2
break
}
case 2: {
let v2
{
const g3 = rU8()
if (g3 === 0) v2 = undefined
else if (g3 === 2) v2 = null
else {
v2 = rStr()
}
}
o2["clientKey"] = v2
break
}
case 3: {
let v2
{
const g3 = rU8()
if (g3 === 0) v2 = undefined
else if (g3 === 2) v2 = null
else {
v2 = rStr()
}
}
o2["clientPassphrase"] = v2
break
}
case 4: {
let v2
{
const g3 = rU8()
if (g3 === 0) v2 = undefined
else if (g3 === 2) v2 = null
else {
v2 = rU8() === 1
}
}
o2["insecure"] = v2
break
}
default: {
const k2 = rStr()
o2[k2] = rDyn()
}
}
}
v1 = o2
}
o1["tls"] = v1
break
}
case 1: {
let v1
v1 = rU8() === 1
o1["safeEval"] = v1
break
}
case 2: {
let v1
v1 = rStr()
o1["baseDir"] = v1
break
}
default: {
const k1 = rStr()
o1[k1] = rDyn()
}
}
}
t = o1
}
}
}
return t
}
module.exports.loadPremanConfig = function loadPremanConfig (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `readGroupDefinition`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.readGroupDefinition
const call = native.readGroupDefinitionWire
const encode = (a0, a1, a2) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
if (a1 === undefined) {
wU8(0)
} else if (a1 === null) {
return false
wU8(2)
} else {
wU8(1)
if (typeof a1 !== 'string') return false
wStr(a1)
}
if (typeof a2 !== 'string') return false
wStr(a2)
return true
}
const decode = () => {
let t
{
const o0 = {}
const n0 = rU8()
for (let j0 = 0; j0 < n0; j0++) {
switch (rU8()) {
case 0: {
let v0
v0 = rStr()
o0["path"] = v0
break
}
case 1: {
let v0
v0 = rStr()
o0["name"] = v0
break
}
case 2: {
let v0
v0 = rStr()
o0["kind"] = v0
break
}
case 3: {
let v0
{
const g1 = rU8()
if (g1 === 0) v0 = undefined
else if (g1 === 2) v0 = null
else {
v0 = rF64()
}
}
o0["order"] = v0
break
}
case 4: {
let v0
if (rU8() === 0) v0 = null
else {
const n1 = rU32()
const a1 = new Array(n1)
for (let i1 = 0; i1 < n1; i1++) {
let v1
v1 = rDyn()
a1[i1] = v1
}
v0 = a1
}
o0["scripts"] = v0
break
}
case 5: {
let v0
v0 = rDyn()
o0["auth"] = v0
break
}
case 6: {
let v0
if (rU8() === 0) v0 = null
else {
const n1 = rU32()
const o1 = {}
for (let i1 = 0; i1 < n1; i1++) {
const k1 = rStr()
let v1
v1 = rStr()
o1[k1] = v1
}
v0 = o1
}
o0["variables"] = v0
break
}
case 7: {
let v0
{
const g1 = rU8()
if (g1 === 0) v0 = undefined
else if (g1 === 2) v0 = null
else {
v0 = rStr()
}
}
o0["filePath"] = v0
break
}
default: {
const k0 = rStr()
o0[k0] = rDyn()
}
}
}
t = o0
}
return t
}
module.exports.readGroupDefinition = function readGroupDefinition (a0, a1, a2) {
  if (illFormed(a0)) throw new TypeError('argument 1 of readGroupDefinition has a lone surrogate, which a Rust String cannot hold')
  if (illFormed(a1)) throw new TypeError('argument 2 of readGroupDefinition has a lone surrogate, which a Rust String cannot hold')
  if (illFormed(a2)) throw new TypeError('argument 3 of readGroupDefinition has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 3 && encode(a0, a1, a2) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `collectionVariablesOf`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.collectionVariablesOf
const call = native.collectionVariablesOfWire
const encode = (a0) => {
at = 0
if (!Array.isArray(a0)) return false
wU8(1)
wU32(a0.length)
for (let i0 = 0; i0 < a0.length; i0++) {
const v0 = a0[i0]
if (v0 === null || typeof v0 !== 'object' || Array.isArray(v0)) return false
{
const at1 = at
wU8(0)
let n1 = 0, r1 = 0
for (const k1 in v0) {
switch (k1) {
case "path": {
wU8(0)
r1++
const f1 = v0[k1]
if (typeof f1 !== 'string') return false
wStr(f1)
break
}
case "name": {
wU8(1)
r1++
const f1 = v0[k1]
if (typeof f1 !== 'string') return false
wStr(f1)
break
}
case "kind": {
wU8(2)
r1++
const f1 = v0[k1]
if (typeof f1 !== 'string') return false
wStr(f1)
break
}
case "order": {
wU8(3)
const f1 = v0[k1]
if (f1 === undefined) {
wU8(0)
} else if (f1 === null) {
return false
wU8(2)
} else {
wU8(1)
if (typeof f1 !== 'number') return false
wF64(f1)
}
break
}
case "scripts": {
wU8(4)
r1++
const f1 = v0[k1]
if (!Array.isArray(f1)) return false
wU8(1)
wU32(f1.length)
for (let i2 = 0; i2 < f1.length; i2++) {
const v2 = f1[i2]
if (!wDyn(v2)) return false
}
break
}
case "auth": {
wU8(5)
const f1 = v0[k1]
if (!wDyn(f1)) return false
break
}
case "variables": {
wU8(6)
r1++
const f1 = v0[k1]
if (f1 === null || typeof f1 !== 'object' || Array.isArray(f1)) return false
{
const k2 = Object.keys(f1)
wU8(1)
wU32(k2.length)
for (const key2 of k2) {
wStr(key2)
const v2 = f1[key2]
if (typeof v2 !== 'string') return false
wStr(v2)
}
}
break
}
case "filePath": {
wU8(7)
const f1 = v0[k1]
if (f1 === undefined) {
wU8(0)
} else if (f1 === null) {
return false
wU8(2)
} else {
wU8(1)
if (typeof f1 !== 'string') return false
wStr(f1)
}
break
}
default: return false
}
if (++n1 > 255) return false
}
if (r1 !== 5) return false
iv.setUint8(at1, n1)
}
}
return true
}
const decode = () => {
let t
if (rU8() === 0) t = null
else {
const n0 = rU32()
const o0 = {}
for (let i0 = 0; i0 < n0; i0++) {
const k0 = rStr()
let v0
v0 = rStr()
o0[k0] = v0
}
t = o0
}
return t
}
module.exports.collectionVariablesOf = function collectionVariablesOf (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `findWorkspace`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.findWorkspace
const call = native.findWorkspaceWire
const encode = (a0) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
return true
}
const decode = () => {
let t
{
const g0 = rU8()
if (g0 === 0) t = undefined
else if (g0 === 2) t = null
else {
{
const o1 = {}
const n1 = rU8()
for (let j1 = 0; j1 < n1; j1++) {
switch (rU8()) {
case 0: {
let v1
v1 = rStr()
o1["root"] = v1
break
}
case 1: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
v1 = rStr()
}
}
o1["resourcesPath"] = v1
break
}
case 2: {
let v1
v1 = rStr()
o1["postmanDir"] = v1
break
}
default: {
const k1 = rStr()
o1[k1] = rDyn()
}
}
}
t = o1
}
}
}
return t
}
module.exports.findWorkspace = function findWorkspace (a0) {
  if (illFormed(a0)) throw new TypeError('argument 1 of findWorkspace has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `requireWorkspace`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.requireWorkspace
const call = native.requireWorkspaceWire
const encode = (a0) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
return true
}
const decode = () => {
let t
{
const o0 = {}
const n0 = rU8()
for (let j0 = 0; j0 < n0; j0++) {
switch (rU8()) {
case 0: {
let v0
v0 = rStr()
o0["root"] = v0
break
}
case 1: {
let v0
{
const g1 = rU8()
if (g1 === 0) v0 = undefined
else if (g1 === 2) v0 = null
else {
v0 = rStr()
}
}
o0["resourcesPath"] = v0
break
}
case 2: {
let v0
v0 = rStr()
o0["postmanDir"] = v0
break
}
default: {
const k0 = rStr()
o0[k0] = rDyn()
}
}
}
t = o0
}
return t
}
module.exports.requireWorkspace = function requireWorkspace (a0) {
  if (illFormed(a0)) throw new TypeError('argument 1 of requireWorkspace has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `listEnvironments`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.listEnvironments
const call = native.listEnvironmentsWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
if (rU8() === 0) t = null
else {
const n0 = rU32()
const a0 = new Array(n0)
for (let i0 = 0; i0 < n0; i0++) {
let v0
{
const o1 = {}
const n1 = rU8()
for (let j1 = 0; j1 < n1; j1++) {
switch (rU8()) {
case 0: {
let v1
v1 = rStr()
o1["filePath"] = v1
break
}
case 1: {
let v1
v1 = rStr()
o1["name"] = v1
break
}
case 2: {
let v1
if (rU8() === 0) v1 = null
else {
const n2 = rU32()
const o2 = {}
for (let i2 = 0; i2 < n2; i2++) {
const k2 = rStr()
let v2
v2 = rStr()
o2[k2] = v2
}
v1 = o2
}
o1["values"] = v1
break
}
case 3: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
v1 = rU8() === 1
}
}
o1["personal"] = v1
break
}
default: {
const k1 = rStr()
o1[k1] = rDyn()
}
}
}
v0 = o1
}
a0[i0] = v0
}
t = a0
}
return t
}
module.exports.listEnvironments = function listEnvironments (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `listEnvironmentsIn`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.listEnvironmentsIn
const call = native.listEnvironmentsInWire
const encode = (a0) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
return true
}
const decode = () => {
let t
if (rU8() === 0) t = null
else {
const n0 = rU32()
const a0 = new Array(n0)
for (let i0 = 0; i0 < n0; i0++) {
let v0
{
const o1 = {}
const n1 = rU8()
for (let j1 = 0; j1 < n1; j1++) {
switch (rU8()) {
case 0: {
let v1
v1 = rStr()
o1["filePath"] = v1
break
}
case 1: {
let v1
v1 = rStr()
o1["name"] = v1
break
}
case 2: {
let v1
if (rU8() === 0) v1 = null
else {
const n2 = rU32()
const o2 = {}
for (let i2 = 0; i2 < n2; i2++) {
const k2 = rStr()
let v2
v2 = rStr()
o2[k2] = v2
}
v1 = o2
}
o1["values"] = v1
break
}
case 3: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
v1 = rU8() === 1
}
}
o1["personal"] = v1
break
}
default: {
const k1 = rStr()
o1[k1] = rDyn()
}
}
}
v0 = o1
}
a0[i0] = v0
}
t = a0
}
return t
}
module.exports.listEnvironmentsIn = function listEnvironmentsIn (a0) {
  if (illFormed(a0)) throw new TypeError('argument 1 of listEnvironmentsIn has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `globalsFile`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.globalsFile
const call = native.globalsFileWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.globalsFile = function globalsFile (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `loadGlobals`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.loadGlobals
const call = native.loadGlobalsWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
if (rU8() === 0) t = null
else {
const n0 = rU32()
const o0 = {}
for (let i0 = 0; i0 < n0; i0++) {
const k0 = rStr()
let v0
v0 = rStr()
o0[k0] = v0
}
t = o0
}
return t
}
module.exports.loadGlobals = function loadGlobals (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `loadEnvironment`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.loadEnvironment
const call = native.loadEnvironmentWire
const encode = (a0) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
return true
}
const decode = () => {
let t
{
const o0 = {}
const n0 = rU8()
for (let j0 = 0; j0 < n0; j0++) {
switch (rU8()) {
case 0: {
let v0
v0 = rStr()
o0["filePath"] = v0
break
}
case 1: {
let v0
v0 = rStr()
o0["name"] = v0
break
}
case 2: {
let v0
if (rU8() === 0) v0 = null
else {
const n1 = rU32()
const o1 = {}
for (let i1 = 0; i1 < n1; i1++) {
const k1 = rStr()
let v1
v1 = rStr()
o1[k1] = v1
}
v0 = o1
}
o0["values"] = v0
break
}
case 3: {
let v0
{
const g1 = rU8()
if (g1 === 0) v0 = undefined
else if (g1 === 2) v0 = null
else {
v0 = rU8() === 1
}
}
o0["personal"] = v0
break
}
default: {
const k0 = rStr()
o0[k0] = rDyn()
}
}
}
t = o0
}
return t
}
module.exports.loadEnvironment = function loadEnvironment (a0) {
  if (illFormed(a0)) throw new TypeError('argument 1 of loadEnvironment has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `findEnvironment`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.findEnvironment
const call = native.findEnvironmentWire
const encode = (a0, a1) => {
at = 0
if (!wDyn(a0)) return false
if (typeof a1 !== 'string') return false
wStr(a1)
return true
}
const decode = () => {
let t
{
const g0 = rU8()
if (g0 === 0) t = undefined
else if (g0 === 2) t = null
else {
{
const o1 = {}
const n1 = rU8()
for (let j1 = 0; j1 < n1; j1++) {
switch (rU8()) {
case 0: {
let v1
v1 = rStr()
o1["filePath"] = v1
break
}
case 1: {
let v1
v1 = rStr()
o1["name"] = v1
break
}
case 2: {
let v1
if (rU8() === 0) v1 = null
else {
const n2 = rU32()
const o2 = {}
for (let i2 = 0; i2 < n2; i2++) {
const k2 = rStr()
let v2
v2 = rStr()
o2[k2] = v2
}
v1 = o2
}
o1["values"] = v1
break
}
case 3: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
v1 = rU8() === 1
}
}
o1["personal"] = v1
break
}
default: {
const k1 = rStr()
o1[k1] = rDyn()
}
}
}
t = o1
}
}
}
return t
}
module.exports.findEnvironment = function findEnvironment (a0, a1) {
  if (illFormed(a1)) throw new TypeError('argument 2 of findEnvironment has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `existingEnvironmentName`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.existingEnvironmentName
const call = native.existingEnvironmentNameWire
const encode = (a0, a1) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
if (typeof a1 !== 'string') return false
wStr(a1)
return true
}
const decode = () => {
let t
{
const g0 = rU8()
if (g0 === 0) t = undefined
else if (g0 === 2) t = null
else {
t = rStr()
}
}
return t
}
module.exports.existingEnvironmentName = function existingEnvironmentName (a0, a1) {
  if (illFormed(a0)) throw new TypeError('argument 1 of existingEnvironmentName has a lone surrogate, which a Rust String cannot hold')
  if (illFormed(a1)) throw new TypeError('argument 2 of existingEnvironmentName has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `saveEnvironmentValues`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.saveEnvironmentValues
const call = native.saveEnvironmentValuesWire
const encode = (a0, a1) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
if (!wDyn(a1)) return false
return true
}
const decode = () => {
let t
return t
}
module.exports.saveEnvironmentValues = function saveEnvironmentValues (a0, a1) {
  if (illFormed(a0)) throw new TypeError('argument 1 of saveEnvironmentValues has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `resolveAuth`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.resolveAuth
const call = native.resolveAuthWire
const encode = (a0, a1) => {
at = 0
if (!wDyn(a0)) return false
if (!wDyn(a1)) return false
return true
}
const decode = () => {
let t
{
const g0 = rU8()
if (g0 === 0) t = undefined
else if (g0 === 2) t = null
else {
{
const o1 = {}
const n1 = rU8()
for (let j1 = 0; j1 < n1; j1++) {
switch (rU8()) {
case 0: {
let v1
v1 = rDyn()
o1["auth"] = v1
break
}
case 1: {
let v1
{
const o2 = {}
const n2 = rU8()
for (let j2 = 0; j2 < n2; j2++) {
switch (rU8()) {
case 0: {
let v2
v2 = rStr()
o2["level"] = v2
break
}
case 1: {
let v2
v2 = rStr()
o2["label"] = v2
break
}
default: {
const k2 = rStr()
o2[k2] = rDyn()
}
}
}
v1 = o2
}
o1["origin"] = v1
break
}
default: {
const k1 = rStr()
o1[k1] = rDyn()
}
}
}
t = o1
}
}
}
return t
}
module.exports.resolveAuth = function resolveAuth (a0, a1) {
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `sharedProtoRoot`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.sharedProtoRoot
const call = native.sharedProtoRootWire
const encode = () => {
at = 0
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.sharedProtoRoot = function sharedProtoRoot () {
  try {
    if (arguments.length <= 0 && encode() && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `linkRootFor`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.linkRootFor
const call = native.linkRootForWire
const encode = (a0, a1) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
if (typeof a1 !== 'string') return false
wStr(a1)
return true
}
const decode = () => {
let t
{
const g0 = rU8()
if (g0 === 0) t = undefined
else if (g0 === 2) t = null
else {
t = rStr()
}
}
return t
}
module.exports.linkRootFor = function linkRootFor (a0, a1) {
  if (illFormed(a0)) throw new TypeError('argument 1 of linkRootFor has a lone surrogate, which a Rust String cannot hold')
  if (illFormed(a1)) throw new TypeError('argument 2 of linkRootFor has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `linkNameFor`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.linkNameFor
const call = native.linkNameForWire
const encode = (a0, a1) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
if (typeof a1 !== 'string') return false
wStr(a1)
return true
}
const decode = () => {
let t
{
const g0 = rU8()
if (g0 === 0) t = undefined
else if (g0 === 2) t = null
else {
t = rStr()
}
}
return t
}
module.exports.linkNameFor = function linkNameFor (a0, a1) {
  if (illFormed(a0)) throw new TypeError('argument 1 of linkNameFor has a lone surrogate, which a Rust String cannot hold')
  if (illFormed(a1)) throw new TypeError('argument 2 of linkNameFor has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `resolveSharedPath`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.resolveSharedPath
const call = native.resolveSharedPathWire
const encode = (a0, a1) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
if (typeof a1 !== 'string') return false
wStr(a1)
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.resolveSharedPath = function resolveSharedPath (a0, a1) {
  if (illFormed(a0)) throw new TypeError('argument 1 of resolveSharedPath has a lone surrogate, which a Rust String cannot hold')
  if (illFormed(a1)) throw new TypeError('argument 2 of resolveSharedPath has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `declaredSharedPath`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.declaredSharedPath
const call = native.declaredSharedPathWire
const encode = (a0, a1) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
if (typeof a1 !== 'string') return false
wStr(a1)
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.declaredSharedPath = function declaredSharedPath (a0, a1) {
  if (illFormed(a0)) throw new TypeError('argument 1 of declaredSharedPath has a lone surrogate, which a Rust String cannot hold')
  if (illFormed(a1)) throw new TypeError('argument 2 of declaredSharedPath has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `ownCheckoutPath`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.ownCheckoutPath
const call = native.ownCheckoutPathWire
const encode = (a0, a1, a2) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
if (typeof a1 !== 'string') return false
wStr(a1)
if (typeof a2 !== 'string') return false
wStr(a2)
return true
}
const decode = () => {
let t
{
const g0 = rU8()
if (g0 === 0) t = undefined
else if (g0 === 2) t = null
else {
t = rStr()
}
}
return t
}
module.exports.ownCheckoutPath = function ownCheckoutPath (a0, a1, a2) {
  if (illFormed(a0)) throw new TypeError('argument 1 of ownCheckoutPath has a lone surrogate, which a Rust String cannot hold')
  if (illFormed(a1)) throw new TypeError('argument 2 of ownCheckoutPath has a lone surrogate, which a Rust String cannot hold')
  if (illFormed(a2)) throw new TypeError('argument 3 of ownCheckoutPath has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 3 && encode(a0, a1, a2) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `canonicalSharedPath`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.canonicalSharedPath
const call = native.canonicalSharedPathWire
const encode = (a0, a1, a2) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
if (typeof a1 !== 'string') return false
wStr(a1)
if (a2 === undefined) {
wU8(0)
} else if (a2 === null) {
return false
wU8(2)
} else {
wU8(1)
if (typeof a2 !== 'string') return false
wStr(a2)
}
return true
}
const decode = () => {
let t
{
const g0 = rU8()
if (g0 === 0) t = undefined
else if (g0 === 2) t = null
else {
t = rStr()
}
}
return t
}
module.exports.canonicalSharedPath = function canonicalSharedPath (a0, a1, a2) {
  if (illFormed(a0)) throw new TypeError('argument 1 of canonicalSharedPath has a lone surrogate, which a Rust String cannot hold')
  if (illFormed(a1)) throw new TypeError('argument 2 of canonicalSharedPath has a lone surrogate, which a Rust String cannot hold')
  if (illFormed(a2)) throw new TypeError('argument 3 of canonicalSharedPath has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 3 && encode(a0, a1, a2) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `repoRootFor`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.repoRootFor
const call = native.repoRootForWire
const encode = (a0) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
return true
}
const decode = () => {
let t
{
const g0 = rU8()
if (g0 === 0) t = undefined
else if (g0 === 2) t = null
else {
t = rStr()
}
}
return t
}
module.exports.repoRootFor = function repoRootFor (a0) {
  if (illFormed(a0)) throw new TypeError('argument 1 of repoRootFor has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `readSharedLink`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.readSharedLink
const call = native.readSharedLinkWire
const encode = (a0, a1) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
if (typeof a1 !== 'string') return false
wStr(a1)
return true
}
const decode = () => {
let t
{
const g0 = rU8()
if (g0 === 0) t = undefined
else if (g0 === 2) t = null
else {
{
const o1 = {}
const n1 = rU8()
for (let j1 = 0; j1 < n1; j1++) {
switch (rU8()) {
case 0: {
let v1
v1 = rStr()
o1["name"] = v1
break
}
case 1: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
v1 = rStr()
}
}
o1["target"] = v1
break
}
case 2: {
let v1
v1 = rU8() === 1
o1["resolves"] = v1
break
}
default: {
const k1 = rStr()
o1[k1] = rDyn()
}
}
}
t = o1
}
}
}
return t
}
module.exports.readSharedLink = function readSharedLink (a0, a1) {
  if (illFormed(a0)) throw new TypeError('argument 1 of readSharedLink has a lone surrogate, which a Rust String cannot hold')
  if (illFormed(a1)) throw new TypeError('argument 2 of readSharedLink has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `listSharedLinks`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.listSharedLinks
const call = native.listSharedLinksWire
const encode = (a0) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
return true
}
const decode = () => {
let t
if (rU8() === 0) t = null
else {
const n0 = rU32()
const a0 = new Array(n0)
for (let i0 = 0; i0 < n0; i0++) {
let v0
{
const o1 = {}
const n1 = rU8()
for (let j1 = 0; j1 < n1; j1++) {
switch (rU8()) {
case 0: {
let v1
v1 = rStr()
o1["name"] = v1
break
}
case 1: {
let v1
{
const g2 = rU8()
if (g2 === 0) v1 = undefined
else if (g2 === 2) v1 = null
else {
v1 = rStr()
}
}
o1["target"] = v1
break
}
case 2: {
let v1
v1 = rU8() === 1
o1["resolves"] = v1
break
}
default: {
const k1 = rStr()
o1[k1] = rDyn()
}
}
}
v0 = o1
}
a0[i0] = v0
}
t = a0
}
return t
}
module.exports.listSharedLinks = function listSharedLinks (a0) {
  if (illFormed(a0)) throw new TypeError('argument 1 of listSharedLinks has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `writeSharedLink`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.writeSharedLink
const call = native.writeSharedLinkWire
const encode = (a0, a1, a2, a3) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
if (typeof a1 !== 'string') return false
wStr(a1)
if (typeof a2 !== 'string') return false
wStr(a2)
if (!wDyn(a3)) return false
return true
}
const decode = () => {
let t
{
const o0 = {}
const n0 = rU8()
for (let j0 = 0; j0 < n0; j0++) {
switch (rU8()) {
case 0: {
let v0
v0 = rStr()
o0["name"] = v0
break
}
case 1: {
let v0
{
const g1 = rU8()
if (g1 === 0) v0 = undefined
else if (g1 === 2) v0 = null
else {
v0 = rStr()
}
}
o0["target"] = v0
break
}
case 2: {
let v0
v0 = rU8() === 1
o0["resolves"] = v0
break
}
default: {
const k0 = rStr()
o0[k0] = rDyn()
}
}
}
t = o0
}
return t
}
module.exports.writeSharedLink = function writeSharedLink (a0, a1, a2, a3) {
  if (illFormed(a0)) throw new TypeError('argument 1 of writeSharedLink has a lone surrogate, which a Rust String cannot hold')
  if (illFormed(a1)) throw new TypeError('argument 2 of writeSharedLink has a lone surrogate, which a Rust String cannot hold')
  if (illFormed(a2)) throw new TypeError('argument 3 of writeSharedLink has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 4 && encode(a0, a1, a2, a3) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `linkNameForRepo`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.linkNameForRepo
const call = native.linkNameForRepoWire
const encode = (a0) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.linkNameForRepo = function linkNameForRepo (a0) {
  if (illFormed(a0)) throw new TypeError('argument 1 of linkNameForRepo has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `nodeIdFor`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.nodeIdFor
const call = native.nodeIdForWire
const encode = (a0, a1) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
if (typeof a1 !== 'string') return false
wStr(a1)
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.nodeIdFor = function nodeIdFor (a0, a1) {
  if (illFormed(a0)) throw new TypeError('argument 1 of nodeIdFor has a lone surrogate, which a Rust String cannot hold')
  if (illFormed(a1)) throw new TypeError('argument 2 of nodeIdFor has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `pathForPersonalId`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.pathForPersonalId
const call = native.pathForPersonalIdWire
const encode = (a0, a1) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
if (typeof a1 !== 'string') return false
wStr(a1)
return true
}
const decode = () => {
let t
{
const g0 = rU8()
if (g0 === 0) t = undefined
else if (g0 === 2) t = null
else {
t = rStr()
}
}
return t
}
module.exports.pathForPersonalId = function pathForPersonalId (a0, a1) {
  if (illFormed(a0)) throw new TypeError('argument 1 of pathForPersonalId has a lone surrogate, which a Rust String cannot hold')
  if (illFormed(a1)) throw new TypeError('argument 2 of pathForPersonalId has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `personalDirFor`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.personalDirFor
const call = native.personalDirForWire
const encode = (a0) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.personalDirFor = function personalDirFor (a0) {
  if (illFormed(a0)) throw new TypeError('argument 1 of personalDirFor has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `personalEnvironmentsDirFor`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.personalEnvironmentsDirFor
const call = native.personalEnvironmentsDirForWire
const encode = (a0) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.personalEnvironmentsDirFor = function personalEnvironmentsDirFor (a0) {
  if (illFormed(a0)) throw new TypeError('argument 1 of personalEnvironmentsDirFor has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `sanitiseSegment`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.sanitiseSegment
const call = native.sanitiseSegmentWire
const encode = (a0) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.sanitiseSegment = function sanitiseSegment (a0) {
  if (illFormed(a0)) throw new TypeError('argument 1 of sanitiseSegment has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `resolveCollision`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.resolveCollision
const call = native.resolveCollisionWire
const encode = (a0, a1, a2) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
if (typeof a1 !== 'string') return false
wStr(a1)
if (typeof a2 !== 'string') return false
wStr(a2)
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.resolveCollision = function resolveCollision (a0, a1, a2) {
  if (illFormed(a0)) throw new TypeError('argument 1 of resolveCollision has a lone surrogate, which a Rust String cannot hold')
  if (illFormed(a1)) throw new TypeError('argument 2 of resolveCollision has a lone surrogate, which a Rust String cannot hold')
  if (illFormed(a2)) throw new TypeError('argument 3 of resolveCollision has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 3 && encode(a0, a1, a2) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `requestPathFor`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.requestPathFor
const call = native.requestPathForWire
const encode = (a0, a1) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
if (typeof a1 !== 'string') return false
wStr(a1)
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.requestPathFor = function requestPathFor (a0, a1) {
  if (illFormed(a0)) throw new TypeError('argument 1 of requestPathFor has a lone surrogate, which a Rust String cannot hold')
  if (illFormed(a1)) throw new TypeError('argument 2 of requestPathFor has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `groupPathFor`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.groupPathFor
const call = native.groupPathForWire
const encode = (a0, a1) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
if (typeof a1 !== 'string') return false
wStr(a1)
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.groupPathFor = function groupPathFor (a0, a1) {
  if (illFormed(a0)) throw new TypeError('argument 1 of groupPathFor has a lone surrogate, which a Rust String cannot hold')
  if (illFormed(a1)) throw new TypeError('argument 2 of groupPathFor has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `environmentPathFor`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.environmentPathFor
const call = native.environmentPathForWire
const encode = (a0, a1) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
if (typeof a1 !== 'string') return false
wStr(a1)
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.environmentPathFor = function environmentPathFor (a0, a1) {
  if (illFormed(a0)) throw new TypeError('argument 1 of environmentPathFor has a lone surrogate, which a Rust String cannot hold')
  if (illFormed(a1)) throw new TypeError('argument 2 of environmentPathFor has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `definitionPathFor`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.definitionPathFor
const call = native.definitionPathForWire
const encode = (a0) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.definitionPathFor = function definitionPathFor (a0) {
  if (illFormed(a0)) throw new TypeError('argument 1 of definitionPathFor has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `collectionsDirFor`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.collectionsDirFor
const call = native.collectionsDirForWire
const encode = (a0) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.collectionsDirFor = function collectionsDirFor (a0) {
  if (illFormed(a0)) throw new TypeError('argument 1 of collectionsDirFor has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `collectionDirOf`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.collectionDirOf
const call = native.collectionDirOfWire
const encode = (a0, a1) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
if (typeof a1 !== 'string') return false
wStr(a1)
return true
}
const decode = () => {
let t
{
const g0 = rU8()
if (g0 === 0) t = undefined
else if (g0 === 2) t = null
else {
t = rStr()
}
}
return t
}
module.exports.collectionDirOf = function collectionDirOf (a0, a1) {
  if (illFormed(a0)) throw new TypeError('argument 1 of collectionDirOf has a lone surrogate, which a Rust String cannot hold')
  if (illFormed(a1)) throw new TypeError('argument 2 of collectionDirOf has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `environmentsDirFor`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.environmentsDirFor
const call = native.environmentsDirForWire
const encode = (a0) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
return true
}
const decode = () => {
let t
t = rStr()
return t
}
module.exports.environmentsDirFor = function environmentsDirFor (a0) {
  if (illFormed(a0)) throw new TypeError('argument 1 of environmentsDirFor has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `nextOrder`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.nextOrder
const call = native.nextOrderWire
const encode = (a0) => {
at = 0
if (!Array.isArray(a0)) return false
wU8(1)
wU32(a0.length)
for (let i0 = 0; i0 < a0.length; i0++) {
const v0 = a0[i0]
if (v0 === undefined) {
wU8(0)
} else if (v0 === null) {
return false
wU8(2)
} else {
wU8(1)
if (typeof v0 !== 'number') return false
wF64(v0)
}
}
return true
}
const decode = () => {
let t
t = rF64()
return t
}
module.exports.nextOrder = function nextOrder (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `parseRequestDocument`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.parseRequestDocument
const call = native.parseRequestDocumentWire
const encode = (a0, a1) => {
at = 0
if (!wDyn(a0)) return false
if (!wDyn(a1)) return false
return true
}
const decode = () => {
let t
t = rDyn()
return t
}
module.exports.parseRequestDocument = function parseRequestDocument (a0, a1) {
  try {
    if (arguments.length <= 2 && encode(a0, a1) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `parseRequestFile`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.parseRequestFile
const call = native.parseRequestFileWire
const encode = (a0) => {
at = 0
if (!wDyn(a0)) return false
return true
}
const decode = () => {
let t
t = rDyn()
return t
}
module.exports.parseRequestFile = function parseRequestFile (a0) {
  try {
    if (arguments.length <= 1 && encode(a0) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `resolveDeclaredSpec`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.resolveDeclaredSpec
const call = native.resolveDeclaredSpecWire
const encode = (a0, a1, a2) => {
at = 0
if (typeof a0 !== 'string') return false
wStr(a0)
if (typeof a1 !== 'string') return false
wStr(a1)
if (a2 === undefined) {
wU8(0)
} else if (a2 === null) {
return false
wU8(2)
} else {
wU8(1)
if (typeof a2 !== 'string') return false
wStr(a2)
}
return true
}
const decode = () => {
let t
{
const o0 = {}
const n0 = rU8()
for (let j0 = 0; j0 < n0; j0++) {
switch (rU8()) {
case 0: {
let v0
v0 = rStr()
o0["path"] = v0
break
}
case 1: {
let v0
v0 = rStr()
o0["via"] = v0
break
}
default: {
const k0 = rStr()
o0[k0] = rDyn()
}
}
}
t = o0
}
return t
}
module.exports.resolveDeclaredSpec = function resolveDeclaredSpec (a0, a1, a2) {
  if (illFormed(a0)) throw new TypeError('argument 1 of resolveDeclaredSpec has a lone surrogate, which a Rust String cannot hold')
  if (illFormed(a1)) throw new TypeError('argument 2 of resolveDeclaredSpec has a lone surrogate, which a Rust String cannot hold')
  if (illFormed(a2)) throw new TypeError('argument 3 of resolveDeclaredSpec has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 3 && encode(a0, a1, a2) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}

// `deriveIncludeDirs`: binary wire; the JSON version handles inputs of other shapes.
{
const json = module.exports.deriveIncludeDirs
const call = native.deriveIncludeDirsWire
const encode = (a0, a1, a2, a3) => {
at = 0
if (!Array.isArray(a0)) return false
wU8(1)
wU32(a0.length)
for (let i0 = 0; i0 < a0.length; i0++) {
const v0 = a0[i0]
if (typeof v0 !== 'string') return false
wStr(v0)
}
if (typeof a1 !== 'string') return false
wStr(a1)
if (a2 === undefined) {
wU8(0)
} else if (a2 === null) {
return false
wU8(2)
} else {
wU8(1)
if (typeof a2 !== 'string') return false
wStr(a2)
}
if (a3 === undefined) {
wU8(0)
} else if (a3 === null) {
return false
wU8(2)
} else {
wU8(1)
if (typeof a3 !== 'string') return false
wStr(a3)
}
return true
}
const decode = () => {
let t
if (rU8() === 0) t = null
else {
const n0 = rU32()
const a0 = new Array(n0)
for (let i0 = 0; i0 < n0; i0++) {
let v0
v0 = rStr()
a0[i0] = v0
}
t = a0
}
return t
}
module.exports.deriveIncludeDirs = function deriveIncludeDirs (a0, a1, a2, a3) {
  if (illFormed(a0)) throw new TypeError('argument 1 of deriveIncludeDirs has a lone surrogate, which a Rust String cannot hold')
  if (illFormed(a1)) throw new TypeError('argument 2 of deriveIncludeDirs has a lone surrogate, which a Rust String cannot hold')
  if (illFormed(a2)) throw new TypeError('argument 3 of deriveIncludeDirs has a lone surrogate, which a Rust String cannot hold')
  if (illFormed(a3)) throw new TypeError('argument 4 of deriveIncludeDirs has a lone surrogate, which a Rust String cannot hold')
  try {
    if (arguments.length <= 4 && encode(a0, a1, a2, a3) && wireCall(call)) return decode()
    return json(...arguments)
  } catch (e) {
    throw jsError(e)
  }
}
}
const guards = {
  setKeyedValues: [false, [1, 3]],
}
const JS_ERRORS = /^(TypeError|RangeError|SyntaxError|ReferenceError|URIError|EvalError): ([\s\S]*)$/
const jsError = e => {
  const message = typeof e?.message === 'string' ? e.message : ''
  const typed = JS_ERRORS.exec(message)
  if (typed) return new globalThis[typed[1]](typed[2])
  if (/Expected$/.test(e?.code)) return Object.assign(new TypeError(message), { code: e.code })
  if (message.startsWith('Rust panic:')) e.code = 'RUST_PANIC'
  return e
}
const illFormed = v => typeof v === 'string' ? !v.isWellFormed() : Array.isArray(v) && v.some(illFormed)
for (const [name, [isAsync, strings]] of Object.entries(guards)) {
  const f = module.exports[name]
  if (typeof f !== 'function') continue
  const check = a => {
    for (const i of strings) {
      if (illFormed(a[i])) throw new TypeError(`argument ${i + 1} of ${name} has a lone surrogate, which a Rust String cannot hold`)
    }
  }
  module.exports[name] = isAsync
    ? { [name]: async function (...a) { check(a); try { return await f(...a) } catch (e) { throw jsError(e) } } }[name]
    : { [name]: function (...a) { check(a); try { return f(...a) } catch (e) { throw jsError(e) } } }[name]
}
