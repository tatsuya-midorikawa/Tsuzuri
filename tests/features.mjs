import assert from "node:assert/strict";
import { mkdtempSync, mkdirSync, readdirSync, readFileSync, writeFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { spawnSync } from "node:child_process";
import { casesPath as regexCasesPath, casesSource as regexCasesSource, expectedCases as regexCases } from "./regex-cases.mjs";
import { cases as regexV8 } from "./regex-v8.mjs";
import { checkUcdData as checkUnicodeData, expectedCases as unicodeCases } from "./unicode-cases.mjs";
import * as unicodeData from "./unicode-ucd.mjs";
import { cases as unicodeV8 } from "./unicode-v8.mjs";
import { cases as matrixCases, traps as matrixTraps, productEntry } from "./matrix-cases.mjs";
import { cases as matrixViewCases, traps as matrixViewTraps, bounded as matrixViewBounded } from "./matrix-view-cases.mjs";
import { cases as tensorCases, traps as tensorTraps, bounded as tensorBounded } from "./tensor-cases.mjs";
import { cases as tensorOperatorCases, traps as tensorOperatorTraps } from "./tensor-operator-cases.mjs";
import { cases as tensorCodecCases } from "./tensor-codec-cases.mjs";
import { cases as rangeReferenceCases, traps as rangeReferenceTraps } from "./range-reference-cases.mjs";
import { cases as randomCases, traps as randomTraps, tensorCases as randomTensorCases, tensorTraps as randomTensorTraps } from "./random-cases.mjs";
import { fftCases, fftTraps, polynomialCases, polynomialTraps } from "./fft-polynomial-cases.mjs";
import { createBoundary } from "../src/runtime/trap-boundary.mjs";
import { steadyChurn as steadyChurnReference } from "../benchmarks/heap/reference.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
let compiler = join(root, "target/debug/tsuzuri");
const clang = process.env.TSUZURI_CLANG ?? "clang";
const nativeLibraries = process.platform === "win32" ? [] : ["-lm"];
const executableSuffix = process.platform === "win32" ? ".exe" : "";
// G75: the calls of a trap in the IR text of `target`. For the Windows native target `llvm::windows_abi` rewrites
// `call void @llvm.trap()` to `call void @tz.trap.fail(i32 0)`, and clang -O3 then drops the constant argument and
// changes the calling convention (`tail call fastcc void @tz.trap.fail()`); every other target keeps the intrinsic.
const trapCall = (target = "native") => target === "native" && process.platform === "win32"
  ? /call [^\n]*@tz\.trap\.fail\(/g : /call void @llvm\.trap\(\)/g;
const removeDirectory = (directory) => rmSync(directory, { recursive: true, force: true, maxRetries: 10, retryDelay: 50 });
const sanitizerKind = process.env.TSUZURI_TSAN === "1" ? "thread" : process.env.TSUZURI_ASAN === "1" ? "address" : null;
const sanitizer = sanitizerKind ? [`-fsanitize=${sanitizerKind}`] : [];
const nativeOptions = process.env.TSUZURI_TEST_CPU === "native" ? [process.arch === "arm64" ? "-mcpu=native" : "-march=native"] : [];
const wasmOptions = process.env.TSUZURI_TEST_WASM_SIMD === "1" ? ["--wasm-feature", "simd128"] : [];
// wasm64 needs Node.js 24 or newer.
const wasmTarget = process.env.TSUZURI_TEST_WASM_TARGET ?? "wasm32";
// F13: `host` builds the native IR and header with --allocator host and tracks tsuzuri_host_*.
// PM05: `small` builds it with --allocator small; the C library's calls are still tracked, and after each call every block
// that the size classes cut from a region is back in a cache or a central stack and nothing else is live.
const hostAllocator = process.env.TSUZURI_TEST_ALLOCATOR === "host";
const smallAllocator = process.env.TSUZURI_TEST_ALLOCATOR === "small";
const allocatorOptions = hostAllocator ? ["--allocator", "host"] : smallAllocator ? ["--allocator", "small"] : [];
const min = -(1n << 63n);
const max = (1n << 63n) - 1n;

function execute(program, args, success = true, environment = {}) {
  const result = spawnSync(program, args, {
    cwd: root, encoding: "utf8", timeout: 180_000, maxBuffer: 16 * 1024 * 1024,
    env: { ...process.env, ...environment },
  });
  if (result.error) throw result.error;
  if (success) assert.equal(result.status, 0, `${program} ${args.join(" ")}\n${result.stdout}\n${result.stderr}`);
  return result;
}
const cli = (args) => execute(compiler, args);
// Runs a program that must finish quickly. The program itself is the child and is killed with SIGKILL after
// `seconds`, so a loop that never ends cannot outlive the test (a SIGTERM aimed at a wrapper such as
// `tsuzuri run` would leave the program running at full speed).
function executeBounded(program, args, seconds = 10) {
  const result = spawnSync(program, args, {
    cwd: root, encoding: "utf8", timeout: seconds * 1000, killSignal: "SIGKILL", maxBuffer: 1024 * 1024,
  });
  assert.ok(!result.error, `${program} ${args.join(" ")} did not finish within ${seconds} s (${result.error?.code})`);
  return result;
}
// Calls one export of a WebAssembly module with i64 arguments in a child Node process and prints the result,
// so that `executeBounded` can kill a call that never returns.
const boundedWasmCall = `const { readFileSync } = require("node:fs");
const [file, name, ...args] = process.argv.slice(1);
const exports = new WebAssembly.Instance(new WebAssembly.Module(readFileSync(file))).exports;
console.log(String(exports[name](...args.map(BigInt))));`;
const cValue = (n) => typeof n !== "bigint"
  ? (Object.is(n, -0) ? "-0.0" : Number.isNaN(n) ? "NAN" : n === Infinity ? "INFINITY" : n === -Infinity ? "(-INFINITY)" : String(n))
  : n === min ? "INT64_MIN" : n < 0n ? `(-INT64_C(${-n}))`
    : n > max ? `UINT64_C(${n})` : `INT64_C(${n})`;

function orderedReferences(count, seed, bits) {
  const rounded = bits === 32 ? Math.fround : (value) => value;
  const input = (index, salt) => rounded([1e16, 1, -1e16, 3, -3, 0.5, -0.25, 1e-38][(index * 37 + salt) % 8]);
  const values = Array.from({ length: count }, (_, index) => input(index, seed));
  let level = values;
  while (level.length > 1) level = Array.from({ length: Math.ceil(level.length / 2) }, (_, index) => index * 2 + 1 < level.length ? rounded(level[index * 2] + level[index * 2 + 1]) : level[index * 2]);
  let total = 0, correction = 0, dot = 0;
  for (const [index, value] of values.entries()) {
    const next = rounded(total + value);
    correction = rounded(correction + (Math.abs(total) >= Math.abs(value) ? rounded(rounded(total - next) + value) : rounded(rounded(value - next) + total)));
    total = next;
    dot = rounded(dot + rounded(value * input(index, seed + 3)));
  }
  return [total, level[0] ?? 0, rounded(total + correction), dot];
}

// Reference for HashMap/HashSet iteration order: new keys append, replacement keeps
// the position, and removal moves the last entry into the hole (swap-remove).
function insertionTable() {
  const keys = [], values = [], index = new Map();
  return {
    keys, values, get: (key) => index.get(key),
    set(key, value) {
      const at = index.get(key);
      if (at === undefined) { index.set(key, keys.length); keys.push(key); values.push(value); } else values[at] = value;
    },
    remove(key) {
      const at = index.get(key);
      if (at === undefined) return;
      const last = keys.length - 1;
      keys[at] = keys[last]; values[at] = values[last]; index.set(keys[at], at);
      keys.pop(); values.pop(); index.delete(key);
    },
  };
}

function hashOps(count, seed, set) {
  const table = insertionTable(), wrap = (value) => BigInt.asIntN(64, value);
  let state = seed, acc = 0n;
  for (let step = 0n; step < count; step++) {
    state = wrap(state * 6364136223846793005n + 1442695040888963407n);
    const r = BigInt.asUintN(64, state) >> 33n, key = (r >> 3n) % 4099n * 8n - 16000n, op = r % 8n;
    if (op < 4n) table.set(key, step);
    else if (op < 6n) table.remove(key);
    else { const at = table.get(key); acc = wrap(acc * 31n + (at === undefined ? 7n : set ? 1n : table.values[at])); }
  }
  return table.keys.reduce((total, key, position) => wrap(total * 31n + key * 7n + (set ? 0n : table.values[position])),
    wrap(acc * 1000003n + BigInt(table.keys.length)));
}

// SipHash-c-d reference over bytes (BigInt arithmetic, written from the published algorithm).
// Its self-check below uses the official SipHash-2-4 test vectors for the key 00 01 .. 0f.
function siphash(compression, finalization, key0, key1, bytes) {
  const mask = (1n << 64n) - 1n, rotate = (x, bits) => ((x << BigInt(bits)) | (x >> BigInt(64 - bits))) & mask;
  let v0 = key0 ^ 0x736f6d6570736575n, v1 = key1 ^ 0x646f72616e646f6dn, v2 = key0 ^ 0x6c7967656e657261n, v3 = key1 ^ 0x7465646279746573n;
  const round = () => {
    v0 = (v0 + v1) & mask; v1 = rotate(v1, 13); v1 ^= v0; v0 = rotate(v0, 32);
    v2 = (v2 + v3) & mask; v3 = rotate(v3, 16); v3 ^= v2;
    v0 = (v0 + v3) & mask; v3 = rotate(v3, 21); v3 ^= v0;
    v2 = (v2 + v1) & mask; v1 = rotate(v1, 17); v1 ^= v2; v2 = rotate(v2, 32);
  };
  const end = bytes.length - bytes.length % 8;
  const absorb = (word) => { v3 ^= word; for (let step = 0; step < compression; step++) round(); v0 ^= word; };
  for (let index = 0; index < end; index += 8) {
    let word = 0n;
    for (let byte = 7; byte >= 0; byte--) word = (word << 8n) | BigInt(bytes[index + byte]);
    absorb(word);
  }
  let last = BigInt(bytes.length & 0xff) << 56n;
  for (let byte = bytes.length % 8 - 1; byte >= 0; byte--) last |= BigInt(bytes[end + byte]) << BigInt(8 * byte);
  absorb(last);
  v2 ^= 0xffn;
  for (let step = 0; step < finalization; step++) round();
  return (v0 ^ v1 ^ v2 ^ v3) & mask;
}
// JSON references (D08): FNV-1a 64 over UTF-8 bytes, and status codes `kind * 2^40 + offset`.
function fnv64(bytes) {
  let hash = 14695981039346656037n;
  for (const byte of bytes) hash = ((hash ^ BigInt(byte)) * 1099511628211n) & ((1n << 64n) - 1n);
  return BigInt.asIntN(64, hash);
}
const utf8Bytes = (text) => [...new TextEncoder().encode(text)];
const jsonTextHash = (text) => fnv64(utf8Bytes(text));
const jsonStatus = (kind, offset) => BigInt(kind) * (1n << 40n) + BigInt(offset);
// The DuplicateKey message of the first entry whose key repeats an earlier key, scanning in
// document order: the reference for Map and Set decoding, which sorts the entries instead.
// `key` maps the JSON text of an entry's key to the key.
function duplicateMessage(texts, key = (text) => text) {
  const seen = new Set();
  for (const text of texts) {
    if (seen.has(key(text))) return `json: duplicate key ${JSON.stringify(text)}`;
    seen.add(key(text));
  }
  throw new Error("no repeated key");
}
// `scattered count` of the json and cbor fixtures: a permutation with two planted repeats.
const scattered = (count) => Array.from({ length: count }, (_, index) =>
  ((index === count - 1 ? 0 : index === Math.floor(count / 2) ? Math.floor(count / 3) : index) * 7919) % count);
// The nearest f32 to a positive integer, rounded once (ties to even), computed exactly with BigInt.
function integerToF32(value) {
  const bits = value.toString(2).length;
  if (bits <= 24) return Number(value);
  const shift = BigInt(bits - 24), kept = value >> shift, rest = value - (kept << shift), half = 1n << (shift - 1n);
  const rounded = rest > half || (rest === half && (kept & 1n) === 1n) ? kept + 1n : kept;
  return Number(rounded) * 2 ** Number(shift);
}
// CBOR references (D08 Phase 2): RFC 8949 Appendix A vectors as hex, and a small deterministic encoder.
const hexBytes = (hex) => Array.from({ length: hex.length / 2 }, (_, index) => parseInt(hex.slice(index * 2, index * 2 + 2), 16));
const cborHead = (major, value) => {
  const n = BigInt(value);
  if (n < 24n) return [major << 5 | Number(n)];
  const size = n < 256n ? 1 : n < 65536n ? 2 : n < 4294967296n ? 4 : 8;
  return [major << 5 | { 1: 24, 2: 25, 4: 26, 8: 27 }[size], ...Array.from({ length: size }, (_, index) => Number(n >> BigInt(8 * (size - 1 - index)) & 255n))];
};
const cborText = (text) => { const bytes = [...new TextEncoder().encode(text)]; return [...cborHead(3, bytes.length), ...bytes]; };
const cborMap = (entries) => {
  const encoded = entries.map(([key, value]) => [cborText(key), value]);
  encoded.sort(([left], [right]) => { for (let index = 0; index < Math.min(left.length, right.length); index++) if (left[index] !== right[index]) return left[index] - right[index]; return left.length - right.length; });
  return [...cborHead(5, entries.length), ...encoded.flatMap(([key, value]) => [...key, ...value])];
};
const cborArray = (items) => [...cborHead(4, items.length), ...items.flat()];
const sipKey0 = 0x0706050403020100n, sipKey1 = 0x0f0e0d0c0b0a0908n;
assert.equal(siphash(2, 4, sipKey0, sipKey1, []), 0x726fdb47dd0e0e31n);
assert.equal(siphash(2, 4, sipKey0, sipKey1, [0]), 0x74f839c593dc67fdn);
assert.equal(siphash(2, 4, sipKey0, sipKey1, Array.from({ length: 15 }, (_, byte) => byte)), 0xa129ca6149be45e5n);

// SipHash-1-3 of the eight little-endian bytes of a word: the keyed finalizer of HashMap.with_seed.
function sip13Word(key0, key1, message) {
  const word = BigInt.asUintN(64, message);
  const bytes = Array.from({ length: 8 }, (_, byte) => Number((word >> BigInt(8 * byte)) & 0xffn));
  return BigInt.asIntN(64, siphash(1, 3, BigInt.asUintN(64, key0), BigInt.asUintN(64, key1), bytes));
}

function sip13Inputs() {
  const inputs = [[0n, 0n, 0n], [1n, 2n, 3n], [-1n, -1n, -1n], [0n, 0n, -1n], [-1n, 0n, 0n], [0n, -1n, 0n],
    [BigInt.asIntN(64, sipKey0), BigInt.asIntN(64, sipKey1), BigInt.asIntN(64, sipKey0)]];
  let state = 88172645463325252n;
  const next = () => { state = BigInt.asUintN(64, state * 6364136223846793005n + 1442695040888963407n); return BigInt.asIntN(64, state ^ (state >> 29n)); };
  for (let index = 0; index < 32; index++) inputs.push([next(), next(), next()]);
  return inputs;
}

function hashBorrowedKeys(count) {
  const wrap = (value) => BigInt.asIntN(64, value);
  let sum = 0n, found = 0n;
  for (let index = 0n; index < 2n * count; index++) {
    const present = index < count;
    if (present) found++;
    sum = wrap(sum * 31n + (present ? index * 3n : -1n));
    if (present) sum = wrap(sum + index * 3n);
  }
  return wrap(sum * 1000003n + found * 1009n + count / 2n * 7n);
}

const hashSetBorrowedKeys = (count) => count * 1000003n + count / 2n * 1009n + count / 2n;

function hashStrings(count) {
  const table = insertionTable(), wrap = (value) => BigInt.asIntN(64, value);
  for (let index = 0; index < count; index++) table.set(String(index % 9), String(index));
  table.remove("3");
  return BigInt(table.keys.length) * 100000n + table.values.reduce((total, value) => wrap(total * 7n + BigInt(value.length)), 0n);
}

function hashCollisions(count) {
  let total = 0n, length = 0n;
  for (let index = 0n; index < count; index++) if (index % 3n !== 0n) { total += index; length++; }
  return total * 1000n + length;
}

// References for string interpolation. Numbers are formatted from exact BigInt
// rationals with a single round-half-even step, never with host float printing.
const interpolationDigest = (text) => {
  let hash = 0n;
  for (let index = 0; index < text.length; index++) hash = (hash * 131n + BigInt(text.charCodeAt(index))) % 1000000007n;
  return hash;
};
const interpolationPad = (text, width, align, fill = " ") => {
  const missing = Math.max(width - [...text].length, 0);
  const before = align === "right" ? missing : align === "center" ? Math.floor(missing / 2) : 0;
  return fill.repeat(before) + text + fill.repeat(missing - before);
};

// References for the Format module and for Format instances: the spec grammar
// [[fill]align][+][width][.precision][type] read over Unicode scalars. A fill is any scalar but { } " \ CR LF
// (the lexer's rule), so half of a surrogate pair is no fill, and a precision has no leading zero except ".0".
function parseFormatSpec(text) {
  const scalars = [...text], aligns = { "<": "left", "^": "center", ">": "right" };
  const isFill = (scalar) => !["{", "}", "\"", "\\", "\r", "\n"].includes(scalar) && !(scalar.length === 1 && scalar >= "\uD800" && scalar <= "\uDFFF");
  let index = 0, fill = " ", align = "auto";
  if (scalars.length >= 2 && Object.hasOwn(aligns, scalars[1])) {
    if (!isFill(scalars[0])) return null;
    fill = scalars[0]; align = aligns[scalars[1]]; index = 2;
  }
  else if (scalars.length >= 1 && Object.hasOwn(aligns, scalars[0])) { align = aligns[scalars[0]]; index = 1; }
  const plus = scalars[index] === "+";
  if (plus) index++;
  const digits = () => {
    let value = 0n, count = 0;
    while (index < scalars.length && scalars[index].length === 1 && scalars[index] >= "0" && scalars[index] <= "9") {
      value = value * 10n + BigInt(scalars[index]); index++; count++;
    }
    return [value, count];
  };
  const leadingZero = scalars[index] === "0";
  const [width] = digits();
  let precision = -1n, valid = width <= 4096n && !leadingZero;
  if (scalars[index] === ".") {
    index++;
    const start = index;
    const [value, count] = digits();
    valid = valid && count > 0 && value <= 4096n && !(scalars[start] === "0" && count > 1);
    precision = value;
  }
  let kind = "plain";
  if (index < scalars.length && ["x", "X", "o", "b", "e", "f"].includes(scalars[index])) kind = scalars[index++];
  return valid && index === scalars.length ? { fill, align, plus, width, precision, kind } : null;
}
const describeFormatSpec = (text) => {
  const spec = parseFormatSpec(text);
  return spec ? `fill=${spec.fill} align=${spec.align} plus=${spec.plus} width=${spec.width} precision=${spec.precision} kind=${spec.kind}` : "none";
};
const formatParseSpecs = ["", ">", "<5", "^7", "*>+8.2f", "\u{1F600}^4", "\u00e9<3", ">>5", "<<<", "+", "+5", "08", "0", "5", ".3e", ".", ".x",
  "x", "X", "o", "b", "e", "f", "4096", "4097", "99999999999", "+.2f", "-^6.1e", "q", "5x7", " >2", "5>", "\uD800<2", "\u{1F600}>+10.4X", "<+",
  ".5.5", "++", "x ", "^^^^", "\"<2", "\\<2", "{<2", "}<2", "\n<2", "\r<2", "\uD83D<2", "\uDE00>3", "\uD83D\uDE00<2", "'<2", "/>3", "0>5", "+<2",
  "|^6", ".05", ".00", ".0", ".0f"];
const formatPadSpecs = ["", "5", "<5", ">5", "^5", "*^7", "-^6", "\u{1F600}>4", "<3", "^2", "8", ">1", "^8", "*<9"];
const formatPadTexts = ["", "ab", "\u00e9\u{1F600}", "\uD800", "abcdef", "\u{1F600}\u{1F600}", "x"];
const formatPadReference = () => formatPadSpecs.flatMap((specText) => formatPadTexts.map((text) => {
  const spec = parseFormatSpec(specText);
  return spec ? `${interpolationPad(text, Number(spec.width), spec.align, spec.fill)}|` : "invalid|";
})).join("");
// The Point instance of the fixture: sign and precision are shown, the rest is padded by Format.pad.
const formatPoint = (specText, x = 3n, y = -4n) => {
  const spec = parseFormatSpec(specText);
  assert.ok(spec, specText);
  const body = `${spec.plus ? "+" : ""}${x},${y}${spec.precision >= 0n ? `.${spec.precision}` : ""}`;
  return interpolationPad(body, Number(spec.width), spec.align, spec.fill);
};
const formatInstancesReference = () => [formatPoint(">10"), formatPoint("<10"), formatPoint("^10"), formatPoint("+"), formatPoint(".2"),
  formatPoint("*>+12.1f"), "L[x]", "D[>3]", `box(${formatPoint("^9.1e")})`, formatPoint("+", 0n, 1n)].join("|");
const roundHalfEven = (numerator, denominator) => {
  const quotient = numerator / denominator, twice = 2n * (numerator % denominator);
  return twice > denominator || (twice === denominator && quotient % 2n === 1n) ? quotient + 1n : quotient;
};
const pow10 = (exponent) => 10n ** BigInt(exponent);
const floorLog = (numerator, denominator, base) => {
  const atLeast = (power) => power >= 0 ? numerator >= denominator * base ** BigInt(power) : numerator * base ** BigInt(-power) >= denominator;
  let power = numerator.toString(base === 2n ? 2 : 10).length - denominator.toString(base === 2n ? 2 : 10).length;
  while (!atLeast(power)) power--;
  while (atLeast(power + 1)) power++;
  return power;
};
function fixedDigits(numerator, denominator, precision) {
  const scaled = roundHalfEven(numerator * pow10(precision), denominator);
  if (precision === 0) return scaled.toString();
  const digits = scaled.toString().padStart(precision + 1, "0");
  return `${digits.slice(0, -precision)}.${digits.slice(-precision)}`;
}
function exponentDigits(numerator, denominator, precision) {
  if (numerator === 0n) return `0${precision ? `.${"0".repeat(precision)}` : ""}e0`;
  let exponent = floorLog(numerator, denominator, 10n);
  const scale = precision - exponent;
  let scaled = scale >= 0 ? roundHalfEven(numerator * pow10(scale), denominator) : roundHalfEven(numerator, denominator * pow10(-scale));
  if (scaled >= pow10(precision + 1)) { scaled /= 10n; exponent++; }
  const digits = scaled.toString();
  return `${digits[0]}${precision ? `.${digits.slice(1)}` : ""}e${exponent}`;
}
// Nearest binary value with `precision` significant bits and minimum exponent `emin`.
function nearestBinary(numerator, denominator, precision, emin) {
  const quantum = Math.max(floorLog(numerator, denominator, 2n) - (precision - 1), emin);
  const scaled = quantum >= 0 ? roundHalfEven(numerator, denominator << BigInt(quantum)) : roundHalfEven(numerator << BigInt(-quantum), denominator);
  return quantum >= 0 ? { negative: false, numerator: scaled << BigInt(quantum), denominator: 1n } : { negative: false, numerator: scaled, denominator: 1n << BigInt(-quantum) };
}
function doubleValue(value) {
  if (Number.isNaN(value)) return { special: "nan" };
  const negative = value < 0 || Object.is(value, -0);
  if (!Number.isFinite(value)) return { special: "inf", negative };
  const view = new DataView(new ArrayBuffer(8));
  view.setFloat64(0, Math.abs(value));
  const bits = view.getBigUint64(0), biased = Number((bits >> 52n) & 0x7ffn), fraction = bits & ((1n << 52n) - 1n);
  const coefficient = biased ? fraction | (1n << 52n) : fraction, exponent = (biased || 1) - 1075;
  return exponent >= 0 ? { negative, numerator: coefficient << BigInt(exponent), denominator: 1n } : { negative, numerator: coefficient, denominator: 1n << BigInt(-exponent) };
}
function floatSpec(value, { plus = false, precision, style = "fixed" }) {
  if (value.special === "nan") return "nan";
  const sign = value.negative ? "-" : plus ? "+" : "";
  if (value.special === "inf") return `${sign}inf`;
  return sign + (style === "fixed" ? fixedDigits(value.numerator, value.denominator, precision) : exponentDigits(value.numerator, value.denominator, precision));
}
function floatInterpolation(value) {
  return [
    floatSpec(value, { precision: 0 }), floatSpec(value, { precision: 2 }), floatSpec(value, { precision: 17 }),
    floatSpec(value, { plus: true, precision: 3 }), floatSpec(value, { precision: 0, style: "exponent" }),
    floatSpec(value, { precision: 3, style: "exponent" }), floatSpec(value, { precision: 16, style: "exponent" }),
    interpolationPad(floatSpec(value, { precision: 1 }), 12, "right"),
  ].join("|");
}
function integerInterpolation(value) {
  const sign = value < 0n ? "-" : "", magnitude = value < 0n ? -value : value;
  const hex = magnitude.toString(16);
  return [
    sign + hex, sign + hex.toUpperCase(), sign + magnitude.toString(8), sign + magnitude.toString(2), value < 0n ? value.toString() : `+${value}`,
    interpolationPad(value.toString(), 25, "right"), interpolationPad(value.toString(), 25, "center", "*"), interpolationPad(value.toString(), 25, "right", "0"),
  ].join("|");
}
function wideInterpolation(kind) {
  const exact = {
    0: nearestBinary(1n, 10n, 11, -24), 1: nearestBinary(1n, 10n, 113, -16494),
    2: { negative: false, numerator: 125n, denominator: 1000n }, 3: { negative: false, numerator: 25n, denominator: 10n },
    4: { negative: false, numerator: 1n, denominator: pow10(30) },
  }[kind];
  return [floatSpec(exact, { precision: 3 }), floatSpec(exact, { precision: 20 }), floatSpec(exact, { precision: 2, style: "exponent" })].join("|");
}
const interpolationOwnedLoop = (count) => {
  let total = 0n;
  for (let index = 0n; index < count; index++) total += BigInt(`${index}:ab`.length);
  return total;
};
const interpolationDoubles = [0, -0, 0.1, 0.125, 0.375, 2.5, 3.5, 1e21, 1e-7, 5e-324, 1.7976931348623157e308, Infinity, -Infinity, NaN];
const interpolationSingles = [0, -0, 0.1, 0.125, 0.375, 2.5, 3.5, 1e21, 1e-7, 1.401298464324817e-45, 3.4028234663852886e38, Infinity, -Infinity, NaN];
const interpolationIntegers = [min, -255n, -1n, 0n, 1n, 42n, max];

// Each suite is a fixture directory whose exports are called with the listed
// arguments. Native hosts track every allocation, so each call must leave no
// live heap bytes; WASM modules must stay import-free.
// F10: the fixture's `sequence` of atomic operations, written from the instructions' definitions. Every
// operation wraps to `bits`, signed or not; the compare-exchanges see the value before they write.
function atomicSequence(bits, signed, start, delta, mask) {
  const wrap = (value) => signed ? BigInt.asIntN(bits, value) : BigInt.asUintN(bits, value);
  let cell = wrap(start);
  const seen = [];
  const update = (operate) => { seen.push(cell); cell = wrap(operate(cell)); };
  update((value) => value + delta);
  update((value) => value + delta);
  update((value) => value - mask);
  update((value) => value ^ mask);
  update((value) => value | delta);
  update((value) => value & mask);
  update(() => start);
  update((value) => value === wrap(start) ? delta : value);
  update((value) => value === wrap(start) ? mask : value);
  seen.push(cell);
  return BigInt.asIntN(64, seen.reduce((total, value) => total + BigInt.asIntN(64, value), 0n));
}

// PM04: the chunks of a list that List.cons grows (src/llvm_list.rs): the first chunk has `first` slots and each
// next one half as many again, up to `largest`. The lengths of the suite are those at, next to and between them.
function chunkBoundaries(first, largest, limit) {
  const boundaries = [];
  let capacity = first;
  let total = first;
  while (total <= limit) {
    boundaries.push(total);
    capacity = Math.min(capacity + (capacity >> 1) + 1, largest);
    total += capacity;
  }
  return boundaries;
}
function chunkLengths(first, largest, limit) {
  const lengths = new Set([0, 1, 2, 3]);
  for (const boundary of chunkBoundaries(first, largest, limit)) {
    for (const delta of [-2, -1, 0, 1, 2]) if (boundary + delta >= 0) lengths.add(boundary + delta);
  }
  return [...lengths].sort((a, b) => a - b);
}
const weightedSum = (values) => values.reduce((total, value, position) => total + value * BigInt(position + 1), 0n);
const descending = (n) => Array.from({ length: n }, (_, i) => BigInt(n - 1 - i));
const ascending = (n) => Array.from({ length: n }, (_, i) => BigInt(i));
// `ir` without the length facts of PR09: `call void @llvm.assume(i1 %c)` with `%c = icmp sge i64 %w, 0` of
// the length word `%w = extractvalue %tz.<descriptor> <value>, 1` of an array, list, `Vec` or string.
function withoutLengthFacts(ir) {
  return ir.split("\ndefine ").map((body) => {
    const definitions = new Map();
    for (const line of body.split("\n")) {
      const at = line.indexOf(" = ");
      if (at > 0) definitions.set(line.slice(0, at).trim(), line.slice(at + 3).trim());
    }
    return body.split("\n").filter((line) => {
      const fact = /^call void @llvm\.assume\(i1 (%[\w.$-]+)\)(, .*)?$/.exec(line.trim());
      const word = fact && /^icmp sge i64 (%[\w.$-]+), 0$/.exec(definitions.get(fact[1]) ?? "");
      return !(word && /^extractvalue %tz\.(array|list|vec|string|utf8string) .*, 1$/.test(definitions.get(word[1]) ?? ""));
    }).join("\n");
  }).join("\ndefine ").replaceAll("declare void @llvm.assume(i1)", "");
}
// C14: `count` numbers from `first`, as `numbers` in tests/fixtures/vec_views makes them, and the capacity of .NET's
// `List<T>` after `start` single additions and one `AddRange` of `more` elements (twice, or the number needed).
const numbersFrom = (first, count) => Array.from({ length: Number(count) }, (_, i) => first + BigInt(i));
const pushedCapacity = (count) => { let capacity = 0n; while (capacity < count) capacity = capacity === 0n ? 4n : capacity * 2n; return capacity; };
const listAddRangeCapacity = (start, more) => {
  const capacity = pushedCapacity(start);
  if (start + more <= capacity) return capacity;
  const next = capacity === 0n ? 4n : capacity * 2n;
  return next < start + more ? start + more : next;
};

// PR10 (bounds_checks): the counts of the bytes `(7 i) mod 256` for `i < count`, read at 0, 7 and 255.
function byteCounts(count) {
  const counts = new Array(256).fill(0n);
  for (let i = 0n; i < count; i++) counts[Number((i * 7n) % 256n)] += 1n;
  return counts[0] * 1000000n + counts[7] * 1000n + counts[255];
}

// PR15 (bounds_checks): the loops of the fixture over arrays of `count` elements, with every read checked here; a read
// out of range returns "trap".
function windowLoop(count, element, body) {
  const data = Array.from({ length: Number(count) }, (_, i) => element(BigInt(i)));
  const at = (index) => {
    if (index < 0 || index >= data.length) throw new RangeError("trap");
    return data[index];
  };
  try {
    return BigInt.asIntN(64, body(data.length, at));
  } catch (error) {
    if (error instanceof RangeError) return "trap";
    throw error;
  }
}
// The unsigned word of `width` bytes at `position`, in little-endian or big-endian order.
const word = (at, position, width, bigEndian) => {
  let value = 0n;
  for (let k = 0; k < width; k++) value |= at(position + k) << BigInt(8 * (bigEndian ? width - 1 - k : k));
  return value;
};
const pr15 = {
  stream: (count) => windowLoop(count, (i) => (i * 37n + 11n) & 255n, (length, at) => {
    let pos = 0, total = 0n;
    while (pos >= 0 && pos <= length - 16) {
      let hits = 0n;
      for (let lane = 0; lane < 16; lane++) if (at(pos + lane) === 11n) hits |= 1n << BigInt(lane);
      const long = BigInt.asIntN(64, word(at, pos + 8, 8, true));
      total = BigInt.asIntN(64, total + at(pos) + at(pos + 15) * 3n + word(at, pos + 12, 4, false) + word(at, pos, 2, true) * 5n + long + hits * 7n);
      pos += 1 + Number(at(pos) & 15n);
    }
    return total;
  }),
  past_slack: (count) => windowLoop(count, (i) => i, (length, at) => {
    let pos = 0, total = 0n;
    while (pos >= 0 && pos <= length - 16) {
      total += at(pos) + at(pos + 15) + at(pos + 16);
      pos += 1 + Number(at(pos) & 7n);
    }
    return total;
  }),
  unsure: (start) => windowLoop(4n, (i) => i, (length, at) => {
    let pos = start, total = 0n;
    while (pos <= BigInt(length - 16)) {
      total += at(Number(pos));
      pos += 16n;
    }
    return total;
  }),
  after_step: (count) => windowLoop(count, (i) => i * 2n + 1n, (length, at) => {
    let pos = 0, total = 0n;
    while (pos >= 0 && pos <= length - 16) {
      total += at(pos);
      pos += 8;
      total += at(pos + 7) + at(pos + 12);
      pos += 8;
    }
    return total;
  }),
  nested_writes: (count) => windowLoop(count, (i) => i + 1n, (length, at) => {
    let pos = 0, total = 0n;
    while (pos >= 0 && pos <= length - 16) {
      for (let k = 0n; k < 4n; k++) {
        total += at(pos) + k;
        pos += 6;
      }
    }
    return total;
  }),
  slice_window: (count) => windowLoop(count, (i) => i * 3n + 1n, (length, at) => {
    const sum = (first, end) => {
      if (first < 0 || first > end || end > length) throw new RangeError("trap");
      let total = 0n;
      for (let i = first; i < end; i++) total += at(i);
      return total;
    };
    let pos = 0, total = 0n;
    while (pos >= 0 && pos <= length - 8) {
      total += sum(pos + 2, pos + 6) + sum(pos, pos + 8) * 2n;
      pos += 1 + Number(at(pos) & 3n);
    }
    return total;
  }),
  slice_past: (count) => windowLoop(count, (i) => i, (length, at) => {
    let pos = 0, total = 0n;
    while (pos >= 0 && pos <= length - 8) {
      if (pos + 9 > length) throw new RangeError("trap");
      for (let i = pos; i < pos + 9; i++) total += at(i);
      pos += 8;
    }
    return total;
  }),
  word_past: (count) => windowLoop(count, (i) => i & 255n, (length, at) => {
    let pos = 0, total = 0n;
    while (pos >= 0 && pos <= length - 16) {
      total = BigInt.asIntN(64, total + BigInt.asIntN(64, word(at, pos + 9, 8, false)));
      pos += 16;
    }
    return total;
  }),
  stored: (count) => {
    const bytes = new Array(Number(count)).fill(0n);
    for (let at = 0; at >= 0 && at <= bytes.length - 8; at += 8) {
      [1n, 2n, 3n, 4n].forEach((byte, k) => { bytes[at + k] = byte; });
      bytes[at + 6] = 6n;
      bytes[at + 7] = 5n;
    }
    return bytes.reduce((total, byte) => BigInt.asIntN(64, total * 7n + byte), 0n);
  },
};
// PR15 D12 (bounds_checks): the functions of the fixture whose condition moves `pos` by 16 after the terms that compare
// it, on `(7 i + 3) mod 256` for `i` below 32 (or below the count of a `_counter` function). Every read is checked here
// and returns "trap" out of range; a failed `assert` returns "assert". `kind` picks the read: 0 the byte, 1 the
// little-endian u32, 2 the length of the 4-byte slice, 3 the bitmask of the 16 lanes, each equal to itself.
function conditionAssigns(name, value, kind) {
  const count = name.endsWith("_counter") ? Number(value) : 32;
  const data = Array.from({ length: count }, (_, i) => (BigInt(i) * 7n + 3n) & 255n);
  const at = (index) => {
    if (index < 0 || index >= data.length) throw new RangeError("trap");
    return data[index];
  };
  const read = (pos) => {
    if (kind === 0n) return at(pos);
    if (kind === 1n) return word(at, pos, 4, false);
    const width = kind === 2n ? 4 : 16;
    for (let lane = 0; lane < width; lane++) at(pos + lane);
    return kind === 2n ? 4n : 65535n;
  };
  try {
    let pos = name.endsWith("_counter") ? 0 : Number(value), total = 0n;
    switch (name) {
      case "cond_if":
        return pos >= 0 && pos <= count - 16 ? read(pos + 16) : -1n;
      case "cond_assert":
        return pos >= 0 && pos <= count - 16 ? read(pos + 16) : "assert";
      case "cond_while":
      case "cond_while_counter":
        while ((name === "cond_while_counter" || pos >= 0) && pos <= count - 16) {
          pos += 16;
          total += read(pos);
        }
        return total;
      default:
        // cond_if_counter and cond_assert_counter: the condition of the `if` (or `assert`) repeats the loop's.
        while (pos <= count - 16) {
          pos += 16;
          total += read(pos);
        }
        return total;
    }
  } catch (error) {
    if (error instanceof RangeError) return "trap";
    throw error;
  }
}
// PR15 D12 (bounds_checks): the programs of the review, read with every access checked.
const reviewPrograms = {
  program_jump: (start) => (start >= 0n && start <= 3n ? "trap" : -1n),
  program_lexer: (start) => {
    const data = [0n, 0n, 0n, 0n];
    if (!(start >= 0n && start <= 2n)) return -1n;
    if (data[Number(start)] !== 0n) return -1n;
    const pos = Number(start) + 1;
    return pos + 1 < data.length ? data[pos + 1] : "trap";
  },
  // The step makes `i` reach `count`, where the read (or the write) traps, unless the loop never runs.
  program_counter: (count) => (count === 0n ? 0n : "trap"),
  program_counter_write: (count) => (count === 0n ? 0n : "trap"),
};
const conditionCases = [
  ["cond_if", [-1n, 0n, 13n, 16n, 17n]], ["cond_if_counter", [0n, 15n, 16n, 40n]],
  ["cond_while", [-1n, 0n, 1n, 16n, 17n]], ["cond_while_counter", [0n, 15n, 16n, 20n, 32n]],
  ["cond_assert", [-1n, 0n, 13n, 16n, 17n]], ["cond_assert_counter", [0n, 15n, 16n, 20n, 40n]],
].flatMap(([name, values]) => values.flatMap((value) => [0n, 1n, 2n, 3n].map((kind) => [name, [value, kind], conditionAssigns(name, value, kind)])))
  .concat([
    ["program_jump", [-1n, 0n, 3n, 4n]], ["program_lexer", [-1n, 1n, 2n, 3n]], ["program_counter", [0n, 1n, 5n]],
    ["program_counter_write", [0n, 1n, 3n]],
  ].flatMap(([name, values]) => values.map((value) => [name, [value], reviewPrograms[name](value)])));

// PR10 (bounds_checks): `fill` of the fixture, run on 65536 slots, and the wrapping sum of the slots.
function fieldTable(count) {
  const slots = new Array(65536).fill(0n);
  let used = 0n;
  for (let i = 0n; i < count; i++) {
    const mix = BigInt.asIntN(64, i * 40503n + (i >> 7n));
    const slot = Number((mix & 0x7FFFn) << 1n);
    slots[slot] = BigInt.asIntN(64, slots[slot] + i);
    slots[slot + 1] = used;
    used += 1n;
  }
  return slots.reduce((sum, value) => BigInt.asIntN(64, sum + value), 0n);
}

// PR16 (param_facts): the codec exports of the fixture, with the wrapping of their integer types.
function codecReference(kind, count) {
  const [seed, multiplier, offset] = { record: [3, 7, 0], replaced: [1, 5, 1], lent: [2, 11, 0], shared: [9, 13, 0] }[kind];
  const n = Number(count);
  const input = Array.from({ length: n }, (_, index) => (index * multiplier + offset) & 255);
  const out = new Array(n).fill(0);
  let tab = Array.from({ length: 256 }, (_, index) => (index + seed) & 0xFFFF);
  const freqs1 = new Array(256).fill(0);
  let freqs2 = new Array(256).fill(0);
  let result = 0n;
  for (let index = 0; index < n; index++) {
    const slot = input[index];
    if (kind === "record") {
      const previous = tab[slot];
      tab[slot] = (previous + 1) & 0xFFFF;
      freqs1[slot] = (freqs1[slot] + 1) >>> 0;
      freqs2[previous & 255] = (freqs2[previous & 255] + 1) >>> 0;
      out[index] = input[index] ^ (previous & 255);
      result += 1n;
    } else if (kind === "replaced") {
      tab[slot] = (tab[slot] + 1) & 0xFFFF;
      if (index === Math.floor(n / 2)) tab = Array.from({ length: 256 }, (_, position) => (position * 3) & 0xFFFF);
      freqs1[slot] = (freqs1[slot] + tab[slot]) >>> 0;
      out[index] = tab[slot] & 255;
      result += BigInt(tab[slot]);
    } else if (kind === "lent") {
      freqs2[slot] = (freqs2[slot] + 1) >>> 0;
      if (index === 3) freqs2 = Array.from({ length: 256 }, (_, position) => position);
      out[index] = freqs2[slot] & 255;
      result += BigInt(freqs2[slot]);
    } else {
      out[index] = tab[slot] & 255;
      result += BigInt(tab[slot]);
    }
  }
  let sum = result;
  for (const byte of out) sum = BigInt.asIntN(64, sum * 31n + BigInt(byte));
  for (let index = 0; index < 256; index++) {
    sum = BigInt.asIntN(64, sum * 7n + BigInt(tab[index]) + BigInt(freqs1[index]) * 3n + BigInt(freqs2[index]) * 5n);
  }
  return sum;
}

const suites = {
  range_forms: {
    cases: (() => {
      const MAX = (1n << 63n) - 1n;
      const MIN = -(1n << 63n);
      // The values that `for i in start .. step OP finish` visits in a type of `bits`, stopping
      // where the next value would leave the type (A22 appendix F).
      const values = (start, step, finish, exclusive, bits, signed) => {
        const low = signed ? -(1n << (bits - 1n)) : 0n;
        const high = signed ? (1n << (bits - 1n)) - 1n : (1n << bits) - 1n;
        const out = [];
        for (let v = start; step > 0n ? (exclusive ? v < finish : v <= finish) : (exclusive ? v > finish : v >= finish); v += step) {
          out.push(v);
          if (v + step < low || v + step > high) break;
        }
        return out;
      };
      const fold = (list) => list.reduce((t, v) => BigInt.asIntN(64, t * 31n + v), 0n);
      const narrow = (value, bits, signed) => (signed ? BigInt.asIntN(Number(bits), value) : BigInt.asUintN(Number(bits), value));
      const loop = (bits, signed, step = 1n) => (exclusive) => (a, b) =>
        fold(values(narrow(a, bits, signed), step, narrow(b, bits, signed), exclusive, bits, signed));
      const xs = [10n, 20n, 30n, 40n, 50n];
      const slice = (a, end) => {
        const start = BigInt.asUintN(64, a);
        const stop = BigInt.asUintN(64, end);
        if (!(start <= stop && stop <= 5n)) return null;
        const part = xs.slice(Number(start), Number(stop));
        return BigInt(part.length) * 1000n + part.reduce((sum, value) => sum + value, 0n);
      };
      const cases = [];
      const add = (name, args, expected) => { if (expected !== null) cases.push([name, args, expected]); };
      for (const [a, b] of [[0n, 3n], [3n, 3n], [5n, 2n], [-3n, 3n], [2147483646n, 2147483647n]]) {
        add("closed_i32", [a, b], loop(32n, true)(false)(a, b));
        add("open_i32", [a, b], loop(32n, true)(true)(a, b));
      }
      for (const [a, b] of [[3n, 0n], [0n, 0n], [0n, 3n], [-2147483647n, -2147483648n]]) {
        add("down_closed_i32", [a, b], loop(32n, true, -1n)(false)(a, b));
        add("down_open_i32", [a, b], loop(32n, true, -1n)(true)(a, b));
      }
      for (const [a, b] of [[0n, 3n], [0n, 0n], [5n, 2n], [MAX - 1n, MAX], [MIN, MIN + 1n], [MIN, MIN]]) {
        add("closed_i64", [a, b], loop(64n, true)(false)(a, b));
        add("open_i64", [a, b], loop(64n, true)(true)(a, b));
      }
      for (const [a, b] of [[3n, 0n], [MIN + 1n, MIN], [0n, 0n]]) {
        add("down_closed_i64", [a, b], loop(64n, true, -1n)(false)(a, b));
        add("down_open_i64", [a, b], loop(64n, true, -1n)(true)(a, b));
      }
      for (const [a, s, b] of [[0n, 2n, 7n], [0n, 2n, 6n], [10n, -3n, 0n], [10n, -3n, 1n], [5n, 1n, 5n], [0n, 3n, 100n]]) {
        add("stride_closed", [a, s, b], fold(values(a, s, b, false, 64n, true)));
        add("stride_open", [a, s, b], fold(values(a, s, b, true, 64n, true)));
      }
      for (const [a, b] of [[250n, 255n], [0n, 0n], [0n, 255n], [255n, 255n]]) {
        add("u8_closed", [a, b], loop(8n, false)(false)(a, b));
        add("u8_open", [a, b], loop(8n, false)(true)(a, b));
      }
      for (const [a, s, b] of [[125n, 2n, 127n], [-128n, 50n, 127n], [127n, -1n, 126n]]) {
        add("i8_stride_closed", [a, s, b], fold(values(a, s, b, false, 8n, true)));
        add("i8_stride_open", [a, s, b], fold(values(a, s, b, true, 8n, true)));
      }
      for (const [a, b] of [[1n, 3n], [0n, 4n], [2n, 1n], [0n, -1n], [1n, 1n]]) {
        add("slice_closed", [a, b], slice(a, b + 1n));
        add("slice_bare", [a, b], slice(a, b + 1n));
      }
      for (const [a, b] of [[1n, 3n], [0n, 5n], [2n, 2n], [0n, 0n]]) {
        add("slice_open", [a, b], slice(a, b));
      }
      for (const n of [0n, 1n, 10n, 1000n]) add("sum_below_length", [n], 3n * (n * (n - 1n) / 2n));
      for (const n of [0n, 1n, 4n]) add("folded", [n], 5050n + n * (n - 1n) / 2n);
      return cases;
    })(),
    traps: [
      ["stride_open", [0n, 0n, 5n], "range step is zero"], ["stride_open", [5n, 0n, 5n], "range step is zero"],
      ["stride_closed", [0n, 0n, 5n], "range step is zero"],
      ["slice_closed", [0n, 5n], "index out of bounds"], ["slice_closed", [2n, 0n], "index out of bounds"],
      ["slice_closed", [0n, -2n], "index out of bounds"], ["slice_closed", [0n, (1n << 63n) - 1n], "index out of bounds"],
      ["slice_open", [0n, 6n], "index out of bounds"],
    ],
    trapKind: "range step is zero",
    inspect(ir) {
      // The closed loops keep their inclusive test; `..=` slices end at `b + 1`.
      assert.match(ir, /icmp eq i64/);
      assert.match(ir, /add i64 %[\w.]+, 1/);
    },
  },
  // PB16: bindings without a stack slot, in every shape of control flow. The model below computes each
  // result with BigInt, independently of the compiler.
  direct_locals: {
    cases: (() => {
      const wrap = (value) => BigInt.asIntN(64, value);
      const MAX = (1n << 63n) - 1n;
      const model = {
        evaluation_order: (a, b) => {
          const first = a;
          const state = wrap(a * 10n + b);
          return wrap(state * 1000n + first - state);
        },
        swapped: (n, a, b) => {
          for (let i = 0n; i < n; i++) [a, b] = [b, a];
          return wrap(a * 1000n + b);
        },
        rotated: (n, a, b, c) => {
          for (let i = 0n; i < n; i++) [a, b, c] = [b, c, a + 1n];
          return wrap((a * 100n + b) * 100n + c);
        },
        alternating: (n) => {
          let total = 1n;
          for (let even = true; ; even = !even, n -= 1n) {
            total = wrap(even ? total * 3n + n : total * 5n - n);
            if (n === 0n) return total;
          }
        },
        counted: (a, b) => {
          let total = 0n;
          for (let i = a; i <= b; i++) {
            const square = i * i;
            if (square % 3n === 0n) continue;
            if (square > 5000n) break;
            total = wrap(total * 31n + square - i);
          }
          return total;
        },
        counted_narrow: (a, b) => {
          let total = 0n;
          for (let i = BigInt.asIntN(8, a); i <= BigInt.asIntN(8, b); i++) total = wrap(total * 31n + i);
          return total;
        },
        counted_step: (a, step, b) => {
          let total = 0n;
          for (let i = a; step > 0n ? i <= b : i >= b; i += step) total = wrap(total * 31n + i * 2n);
          return total;
        },
        counter_lent: (n) => {
          let total = 0n;
          for (let i = 0n; i < n; i++) total += (i + 1n) * i;
          return total;
        },
        classify: (x) => {
          const key = x % 7n;
          if (key === 0n) return 100n;
          if (key === 1n || key === 2n) return key + 200n;
          return key > 4n ? key * 2n + key : key + key * 10n;
        },
        classify_pair: (x, y) => {
          const [left, right] = [x % 3n, y % 3n];
          if (left === 0n) return right + 10n;
          if (right === 0n) return left + 10n;
          if (left === 1n && right === left) return 20n;
          return left * 10n + right + 30n;
        },
        branches: (x) => {
          const a = x + 1n;
          const b = a % 2n === 0n ? a * 3n + a : (a - 7n) * a;
          return wrap((b - a) * 2n + a);
        },
        collatz: (start) => {
          let steps = 0n;
          for (let value = start; value !== 1n; steps++) value = value % 2n === 1n ? value * 3n + 1n : value / 2n;
          return steps;
        },
        lent: (x) => x * 2n + 1n + x * 2n,
        captured: (x) => x + (x % 13n),
        guarded: (a, b) => {
          const base = a * 2n;
          const product = base * b;
          return product === wrap(product) ? product + base : base - 1n;
        },
        // `half * 4.0` is exactly `2 x` for these small arguments.
        scalars: (x) => {
          const big = x > 6n;
          return 2n * x + (big ? 98n : 115n) * 10n + (big && x % 2n === 0n ? 1n : 0n);
        },
        through_reference: (x) => (x + 5n) * 3n,
      };
      const inputs = {
        evaluation_order: [[1n, 2n], [7n, 9n], [0n, 0n], [-3n, 4n]],
        swapped: [[0n, 1n, 2n], [1n, 1n, 2n], [2n, 1n, 2n], [7n, -5n, 9n], [1000001n, 3n, 4n]],
        rotated: [[0n, 1n, 2n, 3n], [1n, 1n, 2n, 3n], [2n, 1n, 2n, 3n], [3n, 1n, 2n, 3n], [10n, 5n, 6n, 7n]],
        alternating: [[0n], [1n], [2n], [9n], [1000n]],
        counted: [[0n, 10n], [1n, 100n], [-4n, 4n], [5n, 4n], [70n, 80n]],
        counted_narrow: [[0n, 10n], [-128n, 127n], [127n, 127n], [5n, 4n], [300n, 310n]],
        counted_step: [[0n, 3n, 20n], [20n, -3n, 0n], [5n, 1n, 5n], [5n, 2n, 4n]],
        counter_lent: [[0n], [1n], [10n], [1000n]],
        classify: [[0n], [1n], [2n], [3n], [4n], [5n], [6n], [7n], [15n], [-1n], [-6n]],
        classify_pair: [0n, 1n, 2n].flatMap((x) => [0n, 1n, 2n].map((y) => [x, y])),
        branches: [[0n], [1n], [6n], [7n], [-9n], [MAX - 1n]],
        collatz: [[1n], [2n], [7n], [27n], [97n]],
        lent: [[0n], [5n], [-8n]],
        captured: [[0n], [12n], [13n], [40n], [-5n]],
        guarded: [[3n, 4n], [0n, 9n], [MAX / 2n, 2n], [-7n, 6n], [1n << 40n, 1n << 40n]],
        scalars: [[0n], [6n], [7n], [8n], [100n], [-3n]],
        through_reference: [[0n], [5n], [-5n]],
      };
      return Object.entries(inputs).flatMap(([name, list]) => list.map((args) => [name, args, model[name](...args)]));
    })(),
    traps: [["counted_step", [0n, 0n, 5n], "range step is zero"]],
    trapKind: "range step is zero",
    inspect(ir) {
      const body = (name) => ir.split(`@tz.fn.Main.${name}(`)[1].split("\n}")[0];
      // No slot: the parameters and the bindings of a function that neither lends nor assigns them.
      for (const name of ["swap", "rotate", "even_steps", "branches", "classify", "scalars"]) {
        assert.doesNotMatch(body(name), / = alloca /, `${name} has no slot`);
      }
      // A parameter of a self tail call takes another parameter's old value.
      assert.match(body("swap"), /%p1 = phi i64 \[ %arg1, %entry \], \[ %p2, %\w+ \]/);
      assert.match(body("swap"), /%p2 = phi i64 \[ %arg2, %entry \], \[ %p1, %\w+ \]/);
      // One slot each: the lent binding, the lent counter, the assigned locals.
      assert.equal(body("lent").match(/ = alloca /g).length, 1);
      assert.equal(body("counter_lent").match(/ = alloca /g).length, 2);
      assert.equal(body("collatz").match(/ = alloca /g).length, 2);
    },
  },
  contracts: {
    options: ["--contracts", "check"],
    cases: (() => {
      const wrap = (value) => BigInt.asIntN(64, value);
      const truncating = (a, b) => a / b;
      return [
        ["clamp", [0n, 10n, -5n], 0n], ["clamp", [0n, 10n, 5n], 5n], ["clamp", [0n, 10n, 50n], 10n],
        ["clamp", [min, max, 0n], 0n],
        ["safe_div", [7n, 2n], truncating(7n, 2n)], ["safe_div", [-7n, 2n], truncating(-7n, 2n)],
        ["sum_to", [10n], 55n], ["sum_to", [1000000n], 1000000n * 1000001n / 2n],
        ["at_least", [3n, 5n], 5n], ["at_least", [-2n, -9n], -2n], ["wrap_add", [max, 1n], wrap(max + 1n)],
        ["abs_diff", [9n, 4n], 5n], ["bump_first", [9n], 10n],
        // GD80: in-range calls through functions with early `return` and `@ensures`.
        ["gd80_route1", [1n], 0n], ["gd80_route2", [5n], 4n], ["gd80_route3", [1n], 0n],
        ["gd80_route4_items", [0n], 3n], ["gd80_route4_boxed", [0n], 3n],
        ["gd80_route4_slot", [0n], 0n], ["gd80_route4_visit", [1n], 5n],
        // GC63: early `return` inside call arguments of an `@ensures` body.
        ["return_before_borrow", [1n], 61n], ["return_before_borrow", [0n], 90n],
        ["return_while_waiting", [1n], 61n], ["return_while_waiting", [0n], 91n],
      ];
    })(),
    traps: [
      ["clamp", [5n, 3n, 0n], "contract requires failed"], ["sum_to", [-1n], "contract requires failed"],
      ["abs_diff", [max, -1n], "contract ensures failed"], ["bump_first", [1n], "contract ensures failed"],
      ["gd80_route1", [77n], "index out of bounds"], ["gd80_route2", [101n], "index out of bounds"],
      ["gd80_route3", [77n], "index out of bounds"],
      ["gd80_route4_items", [1n], "index out of bounds"], ["gd80_route4_boxed", [1n], "index out of bounds"],
      ["gd80_route4_slot", [101n], "index out of bounds"], ["gd80_route4_visit", [101n], "index out of bounds"],
    ],
    trapKind: "contract requires failed",
    inspect(ir) {
      assert.match(ir, /@tz\.builtin\.\$requires/);
      assert.match(ir, /@tz\.builtin\.\$ensures/);
    },
  },
  refinement_types: {
    cases: [
      ["port_roundtrip", [0], -1],
      ["port_roundtrip", [1], 1],
      ["port_roundtrip", [8080], 8080],
      ["port_roundtrip", [65535], 65535],
      ["port_roundtrip", [65536], -1],
      ["port_roundtrip", [-5], -1],
      ["port_const_and_ref", [8080], 8080],
      ["port_const_and_ref", [443], 443],
      ["port_const_and_ref", [0], 8080],
      ["maybe_port_niche", [0], 0],
      ["maybe_port_niche", [80], 160],
      ["maybe_port_niche", [65535], 131070],
      ["maybe_port_niche", [65536], 0],
      ["indexed_sum", [-5n], 310],
      ["indexed_sum", [0n], 310],
      ["indexed_sum", [2n], 330],
      ["indexed_sum", [99n], 340],
      ["div_and_checked", [100, 4], 129],
      ["div_and_checked", [-2147483648, 2], -1073741822],
      ["div_and_checked", [100, 0], 100],
      ["div_and_checked", [100, -1], 100],
      ["tail_sum_entry", [0n], 0n],
      ["tail_sum_entry", [10n], 10n],
      ["tail_sum_entry", [1000000n], 1000000n],
      ["non_empty_array_nt", [10], 22],
      ["alias_try_make_small", [-1], -1],
      ["alias_try_make_small", [0], 10],
      ["alias_try_make_small", [500], 510],
      ["alias_try_make_small", [1001], -1],
      ["fix_div_entry", [7n], 7n],
      ["fix_div_entry", [0n], 0n],
      ["box_port_niche", [80], 240],
      ["box_port_niche", [0], 0],
      ["box_port_niche", [65536], 65536],
    ],
    inspect(ir) {
      assert.doesNotMatch(ir, /@tz\.builtin\.\$requires/);
      assert.doesNotMatch(ir, /@tz\.builtin\.\$ensures/);
      assert.match(ir, /65536/);
    },
  },
  effect_attributes: {
    cases: (() => {
      const wrap = (value) => BigInt.asIntN(64, value);
      const table = [3n, 1n, 4n, 1n, 5n, 9n, 2n, 6n];
      const inputs = [-3n, -1n, 0n, 1n, 2n, 7n, 8n, 100n, 1000n];
      const expectations = {
        sum_squares: (n) => { let total = 0n; for (let i = 0n; i <= n; i++) total = wrap(total + i * i); return total; },
        table_lookup: (n) => (n < 0n || n >= 8n ? -1n : table[Number(n)]),
        clamped: (n) => (n < 0n ? 0n : n > 100n ? 100n : n) + 1n,
        applied: (n) => wrap(wrap(n * 3n + 1n) + 1n),
        divided: (n) => (n === 0n ? 0n : 142n + n / 3n - n % 5n),
        checksum: (n) => [1n, 2n, 3n, 4n, 5n].reduce((sum, byte) => wrap(sum * 31n + byte), n),
      };
      const extremes = [-(1n << 63n), (1n << 63n) - 1n];
      return Object.entries(expectations).flatMap(([name, expected]) =>
        [...inputs, ...(name === "sum_squares" ? [] : extremes)].map((n) => [name, [n], expected(n)]));
    })(),
  },
  pure_parallel: {
    cases: [
      ...[0n, 1n, 4095n, 4096n, 4097n, 8192n].map((n) => ["parallel_sum", [n], n * (n + 1n)]),
      ...[0n, 1n, 99n].flatMap((n) => [["run_job", [n], n + 1n], ["run_pair", [n], 3n * n + 1n]]),
    ],
    traps: [["parallel_trap", [4097n]]],
  },
  pure_functions: {
    cases: (() => {
      const range = (n) => Array.from({ length: Number(n) }, (_, i) => BigInt(i));
      const expectations = {
        square_sum: (n) => range(n).reduce((sum, i) => sum + i * i, 0n),
        greeting: (n) => 2n * n + 12n,
        doubled_sum: (n) => n * (n + 1n),
        local_update: (n) => {
          const xs = [1n, 2n, 3n, 4n];
          for (const i of range(n)) xs[Number(i % 4n)] = i * 3n;
          return xs[0] + 10n * xs[1] + 100n * xs[2] + 1000n * xs[3];
        },
        largest_x: (n) => range(n).reduce((max, i) => { const x = (i * 7n) % 11n; return x > max ? x : max; }, 0n),
        renamed: (n) => 2n * n + 2n,
        first_or: (n) => n % 2n === 0n ? n : 0n,
        pick: (n) => (n + 1n) + ((n % 3n) + 1n) * (n + 1n),
        with_first_own: (n) => 101n * n + 91n,
        build_list: (n) => range(n + 1n).slice(1).reduce((acc, i) => acc * 3n + i, 0n),
        shout: (n) => n + 1n,
        pick_own: (n) => n % 2n === 0n ? n : n + 1n,
      };
      return [
        ...Object.entries(expectations).flatMap(([name, expected]) => range(13n).map((n) => [`t_${name}`, [n], expected(n)])),
        ...["t_factory_owned", "t_factory_borrowed", "t_factory_returned", "t_factory_class", "t_default_factory", "t_prefix_factory", "t_member_distance", "t_annotated_distance", "t_member_factory", "t_annotated_factory", "t_pure_generic", "t_pure_callback", "t_pure_cpu", "t_pure_deferred", "t_pure_std_weaken", "t_qualified_factory", "t_pure_reuse", "t_pure_reuse_mutated", "t_pure_unsigned_reuse"].flatMap(name =>
          [-3n, 0n, 1n, 20n, 1024n, -(1n << 63n), (1n << 63n) - 1n].map(n => [name, [n], BigInt.asIntN(64, 2n * n + 1n)])),
        ...[-(1n << 31n), (1n << 31n) - 1n, -1n, 0n, 1024n, -(1n << 63n), (1n << 63n) - 1n].map(n =>
          ["t_pure_narrow_reuse", [n], BigInt.asIntN(32, 2n * n + 1n)]),
        ...[0n, 1n, 5n, 10n, 20n].map((n) => ["t_fact", [n], range(n + 1n).slice(1).reduce((acc, i) => acc * i, 1n)]),
        ["t_unused_trap", [0n], 0n],
      ];
    })(),
    traps: [["t_unused_trap", [-1n]], ["t_unused_trap", [2n]]],
  },
  conventions: {
    cases: [
      ["borrowed_text", [], 2n * BigInt("hello".length)],
      ["borrowed_array", [], 2n + 3n + 5n + 7n + 4n + 5n],
      ["borrowed_record", [], 2n * BigInt("hello".length) + 7n],
      ["owned_text", [], BigInt("hello!".length + "hello".length)],
      ["generic_read", [], 18n],
      ["generic_scalar", [], 42n],
      ["call_result_temporaries", [], 42n + 42n + 41n + BigInt("1234".length) + BigInt("hello".length)],
      ...[-3, 0, 1, 5].map((n) => {
        const wide = BigInt(n), flag = n > 0;
        const a = wide + wide + wide;
        const b = (wide + 1n) + wide * 2n - wide;
        const c = (flag ? wide : 7n) + (flag ? 100n : 200n);
        const d = (n === 1 ? 1000n : 2000n) + wide + 10000n;
        const e = wide * 100000n;
        const f = BigInt((flag ? "long text" : "s").length + (n === 1 ? "one" : "other").length);
        // `n + 2147483647` overflows i32 for a positive n, and the handler's `Error` reads as -1.
        const g = (wide + 1n) + (flag ? -1n : wide + 2147483647n);
        return ["value_temporaries", [n], a + b + c + d + e + f + g];
      }),
      ["read_map", [], 5n],
      ["read_map_alias", [], 5n],
      ["read_mapi", [], 4n],
      ["read_fold", [], 3n],
      ["read_list_map", [], 3n],
      ["read_list_fold", [], 3n],
      ["read_fold_back", [], 23n],
      ["read_list_fold_back", [], 23n],
      ["read_list_mapi", [], 15n],
      ["read_iters", [], 4n],
      ["callback_constructed_once", [], 109n],
      // A31, after review 9: "hello".length * 10000 + n.
      ["capturing_readers", [0n], 50000n],
      ["capturing_readers", [7n], 50007n],
      ["mutable_record", [], 10n],
      ["mutable_elements", [0n], 14n],
      ["mutable_elements", [1n], 13n],
      ["rhs_before_index", [], 1299n],
      ["mutable_vector", [0n], 0n],
      ["mutable_vector", [1n], 5n],
      ["mutable_vector", [50n], 290n],
      ["mutable_vector_alias", [], 30n],
      ["mutable_vector_subject_last", [], 3n],
      ["mutable_drop_field", [], 5n],
      ["mutable_local_projections", [0n], 10n + 10n + 8n + 12n],
      ["mutable_local_projections", [1n], 9n + 9n + 7n + 11n],
      ["borrowed_callable_temporaries", [], 3n * 42n],
      ["contextual_own_type_name", [], 42n],
      // A32: each lambda annotated `ref T` (`ref mut T`) gives its own value; the declared
      // function gives the plain lengths. "hello" has 5 characters, "hi" 2, ("abc", "de") 3 and 2.
      ...[-3, 0, 1].map((n) => {
        const text = 5n, w = BigInt(n);
        const byIf = n > 0 ? text : text * 10n;
        const byMatch = n === 0 ? text : text * 100n;
        const byHolder = n > 0 ? text : text * 1000n;
        const second = text * 10000n + w;
        const counter = 1n + (n > 0 ? 3n : 300n) + 2n * 10n;
        return ["annotated_reference_lambdas", [w], byIf + byMatch + byHolder + second + counter];
      }),
      ...[-3, 0, 1].map((n) => {
        const text = 5n, other = 2n, left = 3n, right = 2n, size = 5n;
        const on = n > 0;
        const guarded = on ? text : text * 10n;
        const two = on ? text + other : text * 10n + other * 100n;
        const mixed = on ? text + other : text * 1000n + other;
        const ignored = on ? text : 7n;
        const aliased = on ? text : text * 3n;
        const split = on ? left + right : left * 10n + right;
        const counted = on ? size : size * 100n;
        const first = on ? 7n : 9n;
        // `store_length other values` writes the length of "hi" into the second element.
        const stored = other;
        return ["annotated_reference_forms", [BigInt(n)],
          guarded + two + mixed + ignored + aliased + split + counted + first * 1000000n + 3n + stored * 10000000n];
      }),
      // A32, review 1: the read callbacks with `ref string` lambdas. map: 1, 2, 3 characters times
      // 10; mapi over ("dddd", "ee"): 0 * 100 + 4 and 1 * 100 + 2; fold from n: ((n * 10 + 1) * 10
      // + 2) * 10 + 3; fold_back from the right: ("ee" first) (0 * 10 + 2) * 10 + 4.
      ...[-3, 0, 1].map((n) => {
        const w = BigInt(n);
        const mapped = 10n + 20n + 30n;
        const indexed = 4n + 102n;
        const folded = ((w * 10n + 1n) * 10n + 2n) * 10n + 3n;
        const back = (0n * 10n + 2n) * 10n + 4n;
        return ["annotated_read_callbacks", [w], mapped + indexed * 1000n + folded * 1000000n + back * 10000000000n];
      }),
      // A32, review 3: `ref i64` callbacks over number-literal arrays. doubled: (1 + 2 + 3) * 2 +
      // 3n; total: fold from n over 4, -5, 6 with acc * 10 + x; listed: (7 + 8) * 3; indexed:
      // 0 * 100 + 10 and 1 * 100 + 20; captured: (1 + 2 + 3) * 10 + 3 elements.
      ...[-3, 0, 1].map((n) => {
        const w = BigInt(n);
        const doubled = 12n + 3n * w;
        const total = ((w * 10n + 4n) * 10n - 5n) * 10n + 6n;
        const listed = 45n;
        const indexed = 10n + 120n;
        const captured = 6n * 10n + 3n;
        return ["annotated_literal_callbacks", [w],
          doubled + listed * 100n + indexed * 100000n + captured * 100000000n + total * 10000000000n];
      }),
      // GA29: `let` lambdas without annotations over xs = [n, n + 1, n + 2]. map with 3v + 1:
      // 9n + 12; fold with acc + 2v from 0: 6n + 6; List.map over [|n, n + 1|]: 6n + 5; the
      // generic twice: 6n + 6; fold with Int.max from 0: the larger of 0 and n + 2; mapr with
      // 3v + 1: 9n + 12; [1, 2, 3] tripled: 18.
      ...[0n, 1n, 5n].map((n) => {
        const largest = n + 2n > 0n ? n + 2n : 0n;
        const terms = [9n * n + 12n, 6n * n + 6n, 6n * n + 5n, 6n * n + 6n, largest, 9n * n + 12n, 18n];
        return ["open_callbacks", [n], terms.reduce((sum, term, i) => sum + term * 100n ** BigInt(i), 0n)];
      }),
      // A32, review 1: audit x16c (`inspect` gives 3, the lambda reads "hello" through
      // `ref ref string`: 5 * 10) and x18 (3 + 50 * 1000 + (5 * 100 + n) * 1000000), and
      // `apply_ref` applies `x * 2 + n` twice to 5.
      ...[-3, 0, 1].map((n) => {
        const w = BigInt(n);
        const chosen = n > 0 ? 3n : 50n;
        const kept = 3n + 50n * 1000n + (500n + w) * 1000000n;
        const applied = (5n * 2n + w) * 2n + w;
        return ["annotated_reference_kept", [w], chosen + kept * 100n + applied * 1000000000000n];
      }),
      // A32 on A31: in-place writes through annotated reference parameters. `constant` holds
      // `\() -> 1` (r2_ag01); `local` is [n, n + 1, n + 2], so the declared writer gives
      // n * 1000 + 3 and the annotated lambda n * 100 + 3 * 7; `g 1000` is 1000 + k[0] + 4; the
      // number store gives n * 1000 + 4; `measure` reads "hello" (5, or 5 * 10) and `kept` gives n.
      ...[-3, 0, 1, 5].map((n) => {
        const w = BigInt(n);
        const constant = 1n;
        const chosen = n > 0 ? w * 1000n + 3n : w * 100n + 21n;
        const direct = w * 1000n + 3n;
        const applied = 1000n + w + 4n;
        const numbers = w * 1000n + 4n;
        const picked = (n > 0 ? 5n : 50n) + w;
        return ["annotated_reference_stores", [w],
          constant + chosen * 10n + direct * 100000n + applied * 1000000000n + numbers * 10000000000000n + picked * 7n];
      }),
      // A32 on A31, second merge: `kept` reads the length of the decimal text of n * 1000 and the
      // later write sets `count` to 5; `words` holds one text and two pushes; `viewed` reads the
      // length of the decimal text of n * 10; `later_path` gives 2 and the mutex slot holds `n`.
      ...[-3, 0, 1, 5].map((n) => {
        const w = BigInt(n);
        const kept = BigInt(String(n * 1000).length) + 5n;
        const words = 3n;
        const viewed = BigInt(String(n * 10).length);
        return ["annotated_reference_later_rules", [w], kept + words * 100n + viewed * 1000n + (2n + w) * 100000n];
      }),
      // A32 on A31, third merge: `shared` is the length of the decimal text of n plus the count 3;
      // `part`, `temps` and `cell` are the lengths of the decimal texts of n * 7, n * 11 and n * 13.
      ...[-3, 0, 1, 5].map((n) => {
        const len = (v) => BigInt(String(v).length);
        const shared = len(n) + 3n;
        return ["annotated_reference_drop_rules", [BigInt(n)],
          shared + len(n * 7) * 100n + len(n * 11) * 10000n + len(n * 13) * 1000000n];
      }),
      // GA31: partial applications written directly as callbacks over xs = [n, n + 1, n + 2]. 3 + v
      // (direct, piped, mapr and the `let` form): 3n + 12; List.map over [|n, n + 1|]: 2n + 7;
      // fold with acc + 2v from 0: 6n + 6; the sum of the larger of 1 and v; [1, 2, 3] plus 3: 15.
      ...[0n, 1n, 5n].map((n) => {
        const atLeastOne = (v) => (v > 1n ? v : 1n);
        const added = 3n * n + 12n;
        const largest = atLeastOne(n) + atLeastOne(n + 1n) + atLeastOne(n + 2n);
        const terms = [added, added, 2n * n + 7n, added, 6n * n + 6n, largest, 15n, added];
        return ["inline_partial_callbacks", [n], terms.reduce((sum, term, i) => sum + term * 100n ** BigInt(i), 0n)];
      }),
      ["trap", [1n], 10n + 20n + 20n],
    ],
    traps: [
      ["trap", [-1n]], ["trap", [2n]],
      ["mutable_elements", [-1n]], ["mutable_elements", [2n]],
      ["mutable_local_projections", [-1n]], ["mutable_local_projections", [2n]],
      ["read_array_iter_trap", []], ["read_array_iteri_trap", []],
      ["read_list_iter_trap", []], ["read_list_iteri_trap", []],
    ],
  },
  storage: {
    input: "storage/Storage.tz",
    cases: [
      ["literal_concat_stack", [], 115n],
      ["length_only_concat", [1n], 5n], ["length_only_concat", [0n], 6n],
      ["buffer_concat", [1n], 598n], ["buffer_concat", [0n], 698n],
      ["utf8_buffer_concat", [1n], 598n],
      ["buffer_escape", [1n], 5n],
      ["boundary_concat", [0n], 128n], ["boundary_concat", [1n], 129n],
      ["local_closure", [10n], 65n], ["capture_stack", [], 76n],
      ["field_take", [], 4n], ["field_take_nested", [], 4n],
      ["field_take_shared", [], 2n], ["field_update_reuse", [], 42n],
      ["string_append_owned", [], 8n], ["utf8_append_owned", [], 8n],
      ["concat_stack", [], 1206n],
      ["identity_concat_length", [0n], 3n], ["identity_concat_length", [1n], 5n],
      ["identity_concat_local", [0n], 100n], ["identity_concat_local", [1n], 102n],
      ["identity_concat_copy", [0n], 33n], ["identity_concat_copy", [1n], 55n],
    ],
  },
  param_facts: {
    traps: [["trap_step", []], ["trap_assert", []], ["trap_unreachable", []],
      ["trap_checked", []], ["trap_discarded", []], ["trap_loop", []]],
    cases: [
      ...[0n, 1n, 2n, 17n, 1000n].flatMap(count => [min, -1n, 0n, 1n, max].flatMap(seed => [
        ["scalar_loop", [count, seed], BigInt.asIntN(64, 7n + count * seed)],
        ["interior_alias", [count, seed], BigInt.asIntN(64, seed + count)],
        ["self_tail", [count, seed], BigInt.asIntN(64, seed + count * (count + 1n) / 2n)],
      ])),
      ...[min, -1n, 0n, 1n, max].flatMap(seed => [
        ["shared_alias", [seed], BigInt.asIntN(64, seed * 2n)],
        ["kept_reference", [seed], BigInt.asIntN(64, seed + 1n)],
        ["returned_reference", [seed], BigInt.asIntN(64, seed * 2n)],
        ["callback_reference", [seed], seed],
        ["stored_reference", [seed], seed],
        ["mutex_alias", [seed], BigInt.asIntN(64, seed + 1n)],
        ["union_overlap", [seed], BigInt.asIntN(64, seed + 3n)],
      ]),
      ...[0n, 1n, 2n, 17n, 1000n].map(count => ["buffer_loop", [count], count + 3n * count * (count - 1n) / 2n]),
      ["overlapping_slices", [], 23n], ["disjoint_siblings", [], 4534n], ["byte_buffer", [], 255n],
      ...[0n, 1n, 2n, 5n, 17n, 1000n].flatMap(count => [["record_fields", "record"], ["replaced_field", "replaced"],
        ["lent_record", "lent"], ["shared_record", "shared"]].map(([name, kind]) => [name, [count], codecReference(kind, count)])),
      ...[0n, 1n, 4n, 17n].map(count => {
        const weights = [3n, 5n, 7n, 11n];
        let wsum = 0n;
        for (let i = 0n; i < count; i++) wsum += weights[Number(i & 3n)];
        return ["frozen_inline_mutation", [count], (11n * count + wsum) + (101n * count + wsum) + 2n * count];
      }),
    ],
    inspect(ir) {
      assert.match(ir, /!alias\.scope !\d+/);
      assert.match(ir, /!noalias !\d+/);
      assert.match(ir, /!tbaa !\d+/);
      assert.match(ir, /!invariant\.load !\d+/);
      assert.match(ir, /@tz\.fn\.Main\.accumulate\(ptr noalias nocapture noundef nonnull/);
      const body = name => ir.slice(ir.indexOf(`@tz.fn.Main.${name}(`)).split("\n}\n")[0];
      // A reference parameter is a value (PB16); only one that a `let mut` keeps in a slot is reloaded.
      assert.match(body("kept"), /load ptr, ptr %\w+, !nonnull !\d+/);
      assert.doesNotMatch(body("together"), /load ptr/);
      assert.doesNotMatch(body("atomic_steps"), /!tbaa|!noalias|!alias\.scope/);
      assert.doesNotMatch(body("mutex_steps"), /!tbaa|!noalias|!alias\.scope/);
      assert.doesNotMatch(body("first_pair"), /!noalias|!alias\.scope/);
      assert.doesNotMatch(body("copy_byte"), /!tbaa/);
      assert.doesNotMatch(body("read_mixed"), /!tbaa/);
      // PR16: the slices, the record's storage and each array that stays have scopes; the replaced `tab` and the
      // arrays of a lent record have none.
      const scopes = name => (body(name).match(/noalias\.scope\.decl/g) ?? []).length;
      assert.equal(scopes("encode_chunk"), 6);
      assert.equal(scopes("replace_midway"), 4);
      assert.equal(scopes("lend_midway"), 3);
      assert.equal(scopes("score"), 4);
      // PR25: frozen shared record + field array scopes protect loads across `Vec.push_mut`, and static table
      // loads carry `!invariant.load`.
      assert.equal(scopes("scan_push"), 2);
      assert.match(body("scan_push"), /call .*Vec\.push_mut.*, !noalias !\d+/);
      assert.match(body("scan_push"), /load i64, ptr %\w+, !invariant\.load !\d+/);
    },
  },
  higher_kinds: {
    cases: [
      ...[min, -1n, 0n, 41n, max].flatMap(seed => [["option_map", [seed], BigInt.asIntN(64, seed + 1n)], ["result_map", [seed], BigInt.asIntN(64, seed * 3n)]]),
      ["result_error", [], 6n], ["all_constructors", [], 210n], ["binary_constructor", [], 42n], ["first_class", [], 42n],
      ...[0n, 1n, 10000n].map(count => ["owned_option", [count], count * 6n]),
    ],
    inspect(ir) { assert.doesNotMatch(ir, /%tz\.hkt|dictionary/); },
  },
  // PR03 F1': a union result leaves through one return slot only when every exit may, so the cases also cover the
  // functions that keep their plain `ret`s. Expected values are worked out by hand from the source.
  return_slot: {
    cases: [
      ...[[5n, 10n], [1n, 2n], [0n, -1n], [-7n, -1n], [(1n << 62n) - 1n, (1n << 63n) - 2n]].map(([n, expected]) => ["slot_make", [n], expected]),
      ...[[0n, 4n], [21n, 42n], [1n, 2n], [-3n, -6n]].map(([n, expected]) => ["slot_pick", [n], expected]),
      // "zero" is 4 bytes; "negative " is 9 bytes plus the digits of -n.
      ...[[7n, 7n], [1n, 1n], [0n, 4n], [-1n, 10n], [-12n, 11n], [-1000000n, 16n]].map(([n, expected]) => ["slot_explain", [n], expected]),
      // "item " is 5 bytes plus the digits of n.
      ...[[7n, 6n], [12345n, 10n], [0n, -1n], [-3n, -1n]].map(([n, expected]) => ["slot_label", [n], expected]),
      // "scratch " is 8 bytes plus the characters of n; the Ok exit returns that length, the Error exit the text.
      ...[[7n, 9n], [0n, 9n], [-12n, 11n], [12345n, 13n]].map(([n, expected]) => ["slot_scratch", [n], expected]),
      // The first n with n * n > limit, or none up to 1000.
      ["slot_find", [1n, 50n], 8n], ["slot_find", [1n, 2000000n], -1n], ["slot_find", [1000n, 0n], 1000n],
      ["slot_find", [1001n, 0n], -1n], ["slot_find", [0n, 0n], 1n], ["slot_find", [-5n, 3n], -5n],
      ...[[150n, 300n], [101n, 202n], [100n, -1n], [50n, -1n]].flatMap(([n, expected]) => [["slot_wrap", [n], expected], ["slot_piped", [n], expected], ["slot_read_call", [n], expected], ["slot_read_local", [n], expected]]),
      ...[[3n, 3n], [1n, 1n], [0n, -1n], [-8n, -1n]].map(([n, expected]) => ["slot_field", [n], expected]),
      ...[[1n, 101n], [50n, 150n], [0n, -1n], [-4n, -1n]].map(([n, expected]) => ["slot_local", [n], expected]),
      ...[[5n, 45n], [0n, 40n], [-30n, 10n]].map(([n, expected]) => ["slot_let_chain", [n], expected]),
      ...[[0n, 1n], [1n, 0n], [10n, 1n], [7n, 0n], [1000n, 1n], [999n, 0n]].map(([n, expected]) => ["slot_parity", [n], expected]),
      ...[0n, 1n, 5n, 1000n].map(n => ["slot_count_down", [n], 7n]),
      ...[0n, 1n, 1000n].map(n => ["slot_nested", [n], n]),
      ...[[3n, 6n], [0n, -1n], [-2n, -1n]].map(([n, expected]) => ["slot_apply", [n], expected]),
      // `make n` is Some (2 * n) for n > 0; the closure recursion ends in Some 7 at depth 0.
      ...[[3n, 6n], [0n, -1n], [-2n, -1n]].map(([n, expected]) => ["slot_hold", [n], expected]),
      ...[0n, 1n, 500n].map(n => ["slot_descend", [n], 7n]),
      ...[[0n, 10n], [1n, 20n], [2n, 30n], [9n, 30n], [-1n, 30n]].map(([n, expected]) => ["slot_color", [n], expected]),
    ],
    inspect(ir) {
      const body = (name) => {
        const start = ir.search(new RegExp(`^define [^\\n]*@tz\\.fn\\.Main\\.${name}\\(`, "m"));
        assert.ok(start >= 0, `${name} is defined`);
        return ir.slice(start).split("\n}\n")[0];
      };
      const returns = (name) => body(name).split("\n").filter((line) => line.startsWith("  ret ")).length;
      // Every exit builds a value or reads a field or a parameter: one entry-block slot and one `ret`.
      // `nest` joins this group once typed-AST simplification inlines its `Maybe` helper into direct constructors.
      for (const name of ["make", "pick", "explain", "scratch", "find", "choose", "keep", "nest"]) {
        assert.equal(body(name).split("%tz.return.slot = alloca").length - 1, 1, `${name}: one return slot`);
        assert.match(body(name), /\ntz\.return:\n/, `${name}: one return block`);
        assert.equal(returns(name), 1, `${name}: one ret`);
      }
      // An exit that may hold the result of a call (a call, a pipeline, a local bound to one, a field of
      // either), a recursion cycle, a continuation, an unknown callee, a callee that gets the closure of its
      // recursion, a bare tag, and a niche union (`label` returns a `Maybe<string>`, which is its payload and
      // has no tag to merge, PM01) keep every plain `ret`.
      // `descend` has 3 plain `ret`s once typed-AST simplification inlines `guard` into it.
      for (const [name, count] of [["wrap", 2], ["piped", 2], ["read_call", 2], ["read_local", 2], ["hold", 2], ["guard", 2], ["descend", 3], ["even_m", 2], ["odd_m", 2], ["count_down", 2], ["apply_to", 2], ["color", 3], ["label", 2]]) {
        assert.doesNotMatch(body(name), /tz\.return/, `${name}: no return slot`);
        assert.equal(returns(name), count, `${name}: plain rets`);
      }
    },
  },
  fma_reductions: {
    cases: [
      ...[32, 64].flatMap((bits) => [...Array.from({ length: 18 }, (_, index) => index), 31, 32, 33, 63, 64, 65, 127, 128, 129, 255, 256, 257, 511, 512, 513, 1023, 1024, 1025].flatMap((count) => [0, 1, 7].flatMap((seed) => orderedReferences(count, seed, bits).map((expected, operation) => [`ordered${bits}`, [BigInt(count), BigInt(seed), BigInt(operation)], expected])))),
      ...[0n, 1n, 2n, 3n, 17n, 1025n].map((count) => ["fused_order", [count], 1]),
      ["all_formats", [], 1], ["evaluation_order", [], 123n],
    ],
    traps: [["mismatch", [0n]], ["mismatch", [1n]]],
  },
  computation_extensions: {
    cases: [
      ["match_some", [], 42n], ["match_none", [], 1], ["result_error", [], 4n],
      ["bind_return", [], 1042n], ["bind_two", [], 2042n], ["merge_fallback", [], 42n],
      ["mutable_bind_two", [], 2042n],
      ["source_order", [], 6123n], ["strict_none", [], 2n], ["mutable_group", [], 42n],
      ...[0n, 1n, 10000n].map((count) => ["owned_match", [count], count * 10n]),
    ],
    traps: [["strict_trap", []]],
  },
  simd: {
    cases: [
      ...[128, 256].flatMap((width) => [8, 16, 32, 64].flatMap((bits) => [false, true].flatMap((unsigned) => [0n, 1n, -1n, 127n, -129n, 2147483647n, -(1n << 63n)].flatMap((seed) => [0n, 1n, BigInt(bits), BigInt(bits + 1)].map((shift) => {
        const cast = (value) => unsigned ? BigInt.asUintN(bits, value) : BigInt.asIntN(bits, value);
        let expected = 0n;
        for (let lane = 0; lane < width / bits; lane++) {
          const value = cast(seed + (lane === 0 ? 7n : 0n));
          expected = cast(expected + cast((value * value + value) << (shift & BigInt(bits - 1))));
        }
        return [`${width === 128 ? "vector" : "wide"}_i${bits}${unsigned ? "u" : ""}`, [seed, shift], BigInt.asIntN(64, expected)];
      }))))),
      // PR22: lane i is `high` where bit i of the pattern is set and `low` elsewhere, and the lanes add modulo 2^bits:
      // all lanes 255ubyte, MIN and MAX mixed, and the sums that cross the top of the lane type.
      ...[[8, 16], [8, 32], [16, 8], [16, 16], [32, 4], [32, 8], [64, 2], [64, 4]].flatMap(([bits, lanes]) => [false, true].flatMap((unsigned) => {
        const cast = (value) => unsigned ? BigInt.asUintN(bits, value) : BigInt.asIntN(bits, value);
        const top = (1n << BigInt(bits - 1)) - 1n, bottom = -(1n << BigInt(bits - 1));
        const pairs = unsigned ? [[-1n, -1n], [-1n, 0n], [-1n, top + 1n], [top, top + 1n]] : [[top, bottom], [bottom, top], [top, top], [bottom, -1n]];
        return [0n, -1n, 0x5555555555555555n, -0x5a5a5a5a5a5a5a5bn, 1n << BigInt(lanes - 1)].flatMap((pattern) => pairs.map(([high, low]) => {
          let total = 0n;
          for (let lane = 0; lane < lanes; lane++) total += cast((pattern >> BigInt(lane)) & 1n ? high : low);
          return [`lanes_i${bits}${unsigned ? "u" : ""}x${lanes}`, [pattern, BigInt.asIntN(64, high), BigInt.asIntN(64, low)], BigInt.asIntN(64, cast(total))];
        }));
      })),
      ["float_semantics", [], 1], ["float_order", [], 1], ["simd_owned", [], 42n], ["mask_storage", [], 1],
      ...[0n, 1n, 4n].map((index) => ["simd_load", [index], 10n + index * 4n]),
      ["operator_method", [41n], 42n],
      ["wide_float", [], 1], ["wide_storage", [], 120042n], ["half_simd", [], 1],
      ...[0n, 1n, 4n].map((index) => ["wide_load", [index], 10n + index * 4n]),
      ...[0n, 1n, 2n].map((index) => {
        const data = Array(12).fill(0n);
        for (let lane = 0n; lane < 8n; lane++) data[Number(2n + index + lane)] = lane + 1n;
        return ["simd_store", [index], data.reduce((total, value) => total * 3n + value, 0n)];
      }),
      ...[[0n, 53n], [1n, 530n], [2n, 5300n]].map(([index, expected]) => ["simd_store_narrow", [index], expected]),
      // F19: lane i of the mask is bit `i` of the pattern; the result is `bits * 4 + any * 2 + all`.
      ...[["8x16", 16], ["8x32", 32], ["16x8", 8], ["16x16", 16], ["32x4", 4], ["32x8", 8], ["64x2", 2], ["64x4", 4]].flatMap(([name, lanes]) => {
        const full = (1n << BigInt(lanes)) - 1n;
        const single = Array.from({ length: lanes }, (_, lane) => 1n << BigInt(lane));
        const patterns = [0n, full, -1n, 0x5555555555555555n, -0x5a5a5a5a5a5a5a5bn, 0x0123456789abcdefn, -0x7edcba9876543211n,
          ...single, ...single.map((bit) => full ^ bit)];
        return patterns.map((pattern) => {
          const bits = BigInt.asUintN(lanes, pattern);
          return [`bitmask_${name}`, [pattern], bits * 4n + (bits !== 0n ? 2n : 0n) + (bits === full ? 1n : 0n)];
        });
      }),
      // G73: standalone `mask8x32` `Simd.any` and `Simd.all` across empty, single low/high lane, half-only, and all-true patterns.
      ...[0n, 1n, -1n, 0x80000000n, 0x0000ffffn, 0xffff0000n, 0x8000n, 0x10000n, 0xfffffffen, 0x7fffffffn].map((pattern) => {
        const bits = BigInt.asUintN(32, pattern);
        return ["any_all_8x32", [pattern], (bits !== 0n ? 2n : 0n) + (bits === 0xffffffffn ? 1n : 0n)];
      }),
      ...[[-1n, -1n], [0n, -1n], [-1n, 31n], [5n, 9n], [9n, 5n], [7n, 7n], [31n, 0n], [32n, 40n], [-5n, 16n]].map(([cr, lf]) => {
        const hits = [cr, lf].filter((at) => at >= 0n && at < 32n);
        return ["line_end", [cr, lf], hits.length === 0 ? -1n : hits.reduce((low, at) => at < low ? at : low)];
      }),
      ...[-1n, 0n, 1n, 15n, 16n, 17n, 31n, 47n, 48n, 63n, 64n].map((position) => ["first_newline", [position], position >= 0n && position < 64n ? position : -1n]),
      ...[0n, 1n, 15n, 63n, 64n, 65n, 127n, 128n, 200n, 1000n].flatMap((count) => {
        let found = 0n, total = 0n;
        const stored = count - count % 4n;
        for (let index = 0n; index < count; index++) {
          if (index % 7n === 3n) found++;
          total += index + (index < stored ? 100n : 0n);
        }
        return [["window_scan", [count], found], ["window_store", [count], total]];
      }),
      ...[[0n, 10n], [4n, 26n], [5n, -1n], [-1n, -1n], [9223372036854775806n, -1n]].map(([start, expected]) => ["fixed_window", [start], expected]),
      ...[[0n, 10n], [4n, 26n], [5n, -1n], [-1n, -1n]].map(([start, expected]) => ["wrapped_window", [start], expected]),
      ["saturating_and_minmax_all", [], 1],
      ...[0n, 3n, 7n].map((base) => {
        const table = Array.from({ length: 16 }, (_, k) => BigInt(((173 + k * 15 + Number(base & 7n)) % 251) + 1));
        const chunkChecksum = (indices) => {
          let acc = 0n;
          for (const idx of indices) {
            const val = idx < 16 ? table[idx] : 0n;
            acc = BigInt.asIntN(64, acc * 131n + val);
          }
          return acc;
        };
        let total = 0n;
        for (let pos = 0; pos < 256; pos += 16) {
          total = BigInt.asIntN(64, total + chunkChecksum(Array.from({ length: 16 }, (_, k) => pos + k)));
        }
        const critical = [0, 1, 15, 16, 17, 31, 32, 63, 64, 111, 112, 127, 128, 129, 254, 255];
        total = BigInt.asIntN(64, total + chunkChecksum(critical));
        return ["swizzle_all_bytes", [base], total];
      }),
      ...[0n, 13n, 14n, 15n, 16n, 29n, 30n, 31n, 44n].map((seed) => ["alignr_all_boundaries", [seed], seed % 45n]),
      ...[0n, 2n, 5n].map((seed) => {
        const s = Number(seed & 7n);
        const table = Array.from({ length: 32 }, (_, i) =>
          BigInt(i < 16 ? ((41 + i * 11 + s) % 251) + 1 : ((197 + (i - 16) * 7 + s) % 251) + 1)
        );
        const chunkChecksum = (indices) => {
          let acc = 0n;
          for (let lane = 0; lane < 32; lane++) {
            const base = Math.floor(lane / 16) * 16;
            const idx = indices[lane];
            const val = idx < 16 ? table[base + idx] : 0n;
            acc = BigInt.asIntN(64, BigInt.asIntN(64, acc * 137n) + val);
          }
          return acc;
        };
        let total = 0n;
        for (let step = 0; step < 256; step += 16) {
          const indices = Array.from({ length: 32 }, (_, lane) =>
            lane < 16 ? step + lane : (step + 113 + (lane - 16) * 17) & 255
          );
          total = BigInt.asIntN(64, total + chunkChecksum(indices));
        }
        const critical32 = [
          0, 1, 14, 15, 16, 17, 31, 63, 64, 111, 112, 127, 128, 129, 254, 255,
          15, 0, 16, 127, 128, 255, 1, 2, 31, 32, 111, 112, 7, 8, 143, 144,
        ];
        total = BigInt.asIntN(64, total + chunkChecksum(critical32));
        return ["swizzle_lanes16_all", [seed], total];
      }),
      // GD84 (D-77): Path 1 and Path 2 narrow-lane logical right shifts and rotates against BigInt.
      ...(() => {
        const u = (b, v) => BigInt.asUintN(b, v);
        const s = (b, v) => BigInt.asIntN(b, v);
        const m = (b, c) => c & BigInt(b - 1);
        const lshr = (b, v, c) => u(b, v) >> m(b, c);
        const ashr = (b, v, c) => s(b, s(b, v) >> m(b, c));
        const shl = (b, v, c) => u(b, u(b, v) << m(b, c));
        const rotl = (b, v, c) => {
          const k = m(b, c), x = u(b, v);
          return k === 0n ? x : u(b, (x << k) | (x >> (BigInt(b) - k)));
        };
        const rotr = (b, v, c) => {
          const k = m(b, c), x = u(b, v);
          return k === 0n ? x : u(b, (x >> k) | (x << (BigInt(b) - k)));
        };
        const pair = (v1, v0) => v1 * 1000n + v0;
        const sum64 = (fn) => {
          let acc = 0n;
          for (let i = 0n; i < 64n; i++) acc += fn(i);
          return acc;
        };
        const cases = [];
        for (const value of [240n, -16n, 496n]) {
          for (const count of [0n, 4n, 7n, 8n, -5n]) {
            const x8 = u(8, value), sq8 = u(8, x8 * x8);
            cases.push(
              ["narrow_shift_i8ux16", [value, count], pair(lshr(8, x8, count), x8)],
              ["narrow_shift_i8ux32", [value, count], pair(lshr(8, x8, count), x8)],
              ["narrow_ushr_i8x16", [value, count], pair(lshr(8, x8, count), x8)],
              ["narrow_shift_assign_i8ux16", [value, count], pair(lshr(8, x8, count), x8)],
              ["narrow_mul_shift_i8ux16", [value, count], pair(lshr(8, sq8, count), sq8)],
              ["narrow_mul_shift_i8ux32", [value, count], pair(lshr(8, sq8, count), sq8)],
              ["narrow_scalar_and_splat", [value, count], pair(lshr(8, x8, count), lshr(8, x8, count))],
              ["narrow_shl_i8ux16", [value, count], pair(shl(8, x8, count), x8)],
              ["narrow_ashr_i8x16", [value, count], pair(ashr(8, value, count), s(8, value))],
              ["narrow_loop_i8u", [value, count], sum64((i) => lshr(8, value + i, count + i))],
              ["narrow_loop_ushr_i8", [value, count], sum64((i) => s(8, lshr(8, value + i, count + i)))],
              ["narrow_loop_via_i32u", [value, count], sum64((i) => lshr(8, value + i, (count + i) & 7n))],
              ["narrow_loop_nonneg_ashr", [value, count], sum64((i) => s(8, value + i) >= 0n ? ashr(8, value + i, count + i) : 0n)],
              ["narrow_loop_div_pow2", [value, count], sum64((i) => u(8, value + i) / (1n << m(8, count + i)))],
              ["narrow_loop_rotr_i8u", [value, count], sum64((i) => rotr(8, value + i, count + i))],
              ["narrow_loop_rotl_i8u", [value, count], sum64((i) => rotl(8, value + i, count + i))],
              ["narrow_loop_ashr_i8", [value, count], sum64((i) => ashr(8, value + i, count + i))],
              ["narrow_loop_shl_i8u", [value, count], sum64((i) => shl(8, value + i, count + i))],
              ["narrow_loop_uniform_i8u", [value, count], sum64((i) => lshr(8, value + i, count))],
            );
          }
          cases.push(["narrow_mask_shr", [value], 0xfffdn]);
        }
        cases.push(["narrow_mul_shift_i8ux16", [20n, 2n], 36144n], ["narrow_mul_shift_i8ux32", [20n, 2n], 36144n]);
        for (const value of [-4096n, 496n]) {
          for (const count of [0n, 4n, 8n, 12n, -5n]) {
            const x16 = u(16, value);
            cases.push(
              ["narrow_shift_i16ux8", [value, count], pair(lshr(16, x16, count), x16)],
              ["narrow_shift_i16ux16", [value, count], pair(lshr(16, x16, count), x16)],
              ["narrow_ushr_i16x8", [value, count], pair(lshr(16, x16, count), x16)],
              ["narrow_loop_i16u", [value, count], sum64((i) => lshr(16, value + i, count + i))],
              ["narrow_loop_rotr_i16u", [value, count], sum64((i) => rotr(16, value + i, count + i))],
              ["narrow_loop_rotl_i16u", [value, count], sum64((i) => rotl(16, value + i, count + i))],
            );
          }
        }
        cases.push(
          ["narrow_mul_shift_i16ux8", [300n, 2n], pair(lshr(16, u(16, 300n * 300n), 2n), u(16, 300n * 300n))],
          ["narrow_lshr_i32ux4", [-268435456n, 28n], 4026546840n],
          ["narrow_loop_i32u", [-268435456n, 28n], 16106127429n],
        );
        const allLanes = (b, lanes, stride, value, count) => {
          let acc = 0n;
          for (let k = 0n; k < BigInt(lanes); k++) {
            const x = u(b, value + k * stride);
            const lane = lshr(b, u(b, x * x), count + k);
            acc = BigInt.asIntN(64, BigInt.asIntN(64, acc * 131n) + lane);
          }
          return acc;
        };
        for (const [value, count] of [[240n, 0n], [-16n, 4n], [496n, -5n]]) {
          cases.push(
            ["narrow_all_lanes_i8ux16", [value, count], allLanes(8, 16, 19n, value, count)],
            ["narrow_all_lanes_i8ux32", [value, count], allLanes(8, 32, 19n, value, count)],
            ["narrow_all_lanes_ushr_i8x16", [value, count], allLanes(8, 16, 19n, value, count)],
          );
        }
        for (const [value, count] of [[-4096n, 0n], [300n, 4n], [496n, -5n]]) {
          cases.push(
            ["narrow_all_lanes_i16ux8", [value, count], allLanes(16, 8, 257n, value, count)],
            ["narrow_all_lanes_i16ux16", [value, count], allLanes(16, 16, 257n, value, count)],
            ["narrow_all_lanes_ushr_i16x8", [value, count], allLanes(16, 8, 257n, value, count)],
          );
        }
        return cases;
      })(),
    ],
    traps: [
      ["simd_extract_trap", [-1n]], ["simd_extract_trap", [4n]], ["simd_load", [-1n]], ["simd_load", [5n]], ["simd_load", [9223372036854775807n]],
      ["wide_load", [-1n]], ["wide_load", [5n]], ["simd_store", [-1n]], ["simd_store", [3n]], ["simd_store", [9223372036854775807n]],
      ["simd_store_narrow", [3n]], ["simd_store_narrow", [-1n]],
      // F19: `start + 4` wraps below the length, and the load that it guards still traps.
      ["wrapped_window", [9223372036854775806n]], ["wrapped_window", [9223372036854775807n]],
    ],
    inspect(ir) {
      for (const type of ["<16 x i8>", "<8 x i16>", "<4 x i32>", "<2 x i64>", "<4 x float>", "<2 x double>", "<4 x i1>", "<32 x i8>", "<16 x i16>", "<8 x i32>", "<4 x i64>", "<8 x float>", "<4 x double>", "<32 x i1>"]) assert.ok(ir.includes(type), type);
      assert.doesNotMatch(ir, /(?:fadd|fmul) fast|add nsw <|add nuw </);
      // 256-bit vectors live in storage aligned to 16 bytes, so no access may assume 32.
      for (const [line] of ir.matchAll(/^\s*(?:store <(?:32 x i8|16 x i16|8 x i32|4 x i64|8 x float|4 x double)> |%\S+ = load <(?:32 x i8|16 x i16|8 x i32|4 x i64|8 x float|4 x double)>, ).*$/gm)) {
        assert.match(line, /, align (?:1|2|4|8|16)(?:, !|$)/, line);
      }
      // F19: a mask reduces in one intrinsic, and its bits are one bitcast.
      for (const lanes of [2, 4, 8, 16, 32]) {
        for (const operation of ["and", "or"]) assert.match(ir, new RegExp(`call i1 @llvm\\.vector\\.reduce\\.${operation}\\.v${lanes}i1\\(<${lanes} x i1> %arg0\\)`));
        assert.match(ir, new RegExp(`bitcast <${lanes} x i1> %arg0 to i${lanes}`));
      }
      // F19: the proved loops call no checked load or store; the one whose `start + 4` may wrap does.
      const body = (name) => ir.match(new RegExp(`^define [^\\n]*@tz\\.fn\\.Main\\.${name}\\([^]*?^}`, "m"))[0];
      for (const name of ["window_scan", "window_store", "fixed_window"]) assert.doesNotMatch(body(name), /call [^\n]*\$builtin\.Simd\.(?:load|store)/, name);
      assert.match(body("wrapped_window"), /call [^\n]*\$builtin\.Simd\.load/);
    },
  },
  borrowed_records: {
    cases: [
      ...[0n, 1n, 42n, 10000n].map((count) => ["view_sum", [count], count * (count + 1n)]),
      ["text_view", [], 16n], ["partial_view", [], 13n],
      ["view_iteration", [10000n], 60000n], ["pair_view", [], 3n],
      ["named_view", [], 10n], ["named_reference", [], 42n],
      ["region_call", [], 7n], ["region_field", [], 7n], ["region_nested", [], 7n], ["region_update", [], 10n],
      ...[0n, 1n, 1000n].map((count) => ["region_loop", [count], count * 9n]),
      ["region_callback", [], 28n],
      ...[0n, 1n, 1000n].map((count) => ["region_callback_loop", [count], count * 9n]),
      ...[0n, 1n, 10n, 10000n].map((count) => ["exclusive_loop", [count], 3n + 3n * count]),
      ...[0n, 1n, 5n, 1000n].map((count) => ["exclusive_vec", [count], 1001n * count]),
      ...[7n, 12n, 15n, 7n, 9n, 17n, 1125n, 3n, 32n, 11n, 8n, 13n, 14n, 3n, 7n, 9n].map((value, index) => [`exclusive_${index + 1}`, [], value]),
      ["target_local", [], 6n], ["target_swap", [], 65n], ["target_editor", [], 62n], ["target_kept", [], 5n],
      // Even passes store "abcdef" (6), odd passes "ab" (2), and each pass adds the stored length.
      ...[0n, 1n, 10n, 10000n].map((count) => ["target_loop", [count], 6n * ((count + 1n) / 2n) + 2n * (count / 2n)]),
      // The last pass stores "beta!!" (6) or "alpha" (5) and the decimal text of its index times 1000.
      ...[0n, 1n, 10n, 1000n].map((count) => {
        if (count === 0n) return ["target_owned", [count], 5n * 100000n + 5n];
        const last = count - 1n;
        return ["target_owned", [count], (last % 2n === 0n ? 6n : 5n) * 100000n + BigInt(String(last * 1000n).length)];
      }),
      // A39:xs=[10,90,40] -> sum=140 -> n=145 -> "updated-145" (len 11) + 42 + 7 = 205; "inside-42" len 9 -> 909.
      ["a39_field_slice_and_disjoint", [], 205n],
      ["a39_arena_frame_escape", [], 309n],
      // A42: fast(42) + lazy(47) + mv(30) + ms(6) = 125; tree(336) + either(43) = 379.
      ["a42_compressor_and_if_let", [], 125n],
      ["a42_recursive_tree_and_or_pattern", [], 379n],
    ],
  },
  iteration_protocol: {
    cases: [
      ["seq_once", [], 42n], ["seq_empty", [], 0n], ["seq_cold", [], 42n],
      ...[0n, 1n, 10n, 1000n, 10000n].flatMap((count) => {
        let filtered = 0n;
        let textLength = 0n;
        for (let value = 0n; value < count; value++) {
          if (value % 3n === 0n) filtered += value * 2n;
          if (String(value).length % 2 === 0) textLength += BigInt(String(value).length);
        }
        return [["seq_range_sum", [count], count * (count - 1n) / 2n], ["seq_list", [count], count * (count - 1n) / 2n], ["seq_map_filter", [count], filtered], ["seq_owned", [count], textLength]];
      }),
      ["seq_borrowed", [], 25n], ["seq_early_exit", [], 100n], ["seq_task", [], 42n],
    ],
    inspect(ir) {
      const next = [...ir.matchAll(/^define internal [^\n]*@tz\.builtin\.Seq\.next[^\n]*\{([\s\S]*?)^\}/gm)];
      assert.ok(next.length > 0);
      for (const [, body] of next) {
        assert.doesNotMatch(body, /@tz\.closure\.clone/);
        assert.match(body, /i1 (?:false|0)\)/);
      }
    },
  },
  map_set: {
    cases: [
      ...[0n, 1n, 33n, 257n, 1024n].flatMap((count) => {
        const map = new Map();
        const text = new Map();
        const left = new Set();
        const right = new Set();
        for (let index = 0n; index < count; index++) {
          map.set(index * 37n % 101n, index * 3n);
          text.set(String(index % 9n), String(index));
          if (index % 2n === 0n) left.add(index);
          if (index % 3n === 0n) right.add(index);
        }
        const checksum = [...map].sort(([left], [right]) => Number(left - right)).reduce((total, [key, value]) => BigInt.asIntN(64, total * 31n + key * 7n + value), 0n);
        const sum = (values) => [...values].reduce((total, value) => total + value, 0n);
        const union = new Set([...left, ...right]);
        const common = [...left].filter((value) => right.has(value));
        const different = [...left].filter((value) => !right.has(value));
        const oddCount = count / 2n;
        return [
          ["map_insert_lookup", [count], checksum],
          ["map_replace_drop", [count], BigInt([...text].reduce((total, [key, value]) => total + key.length + value.length, 0))],
          ["map_remove", [count], 3n * oddCount * oddCount],
          ["set_algebra", [count], sum(union) * 1000000n + sum(common) * 1000n + sum(different)],
        ];
      }),
      ["set_owned_union", [], 2n], ["map_capture", [], 84n], ["map_borrowed_values", [], 8n],
      ["first_representative", [], 1], ["map_task_drop", [], 0n], ["owned_record_keys", [], 42n],
    ],
    traps: [["map_at_missing", []], ["nan_query", []], ["nan_stored", []]],
    inspect(ir) {
      const lookups = [...ir.matchAll(/^define internal [^\n]*@tz\.fn\.Map\.(?:locate|chunk_of|chunk_total|get|at|has|has_ref)[^\n]*\{([\s\S]*?)^\}/gm)];
      assert.ok(lookups.length > 0);
      for (const [, body] of lookups) assert.doesNotMatch(body, /@tz\.(?:alloc|realloc)\(/);
    },
  },
  map_set_chunks: {
    cases: [
      // PR54: single-layer `head` holds up to SINGLE_LIMIT (1,024); 1,025 splits into 512+512+1 (ascending) or 257+256+512 (descending).
      ["ascending", [0n], 0n], ["ascending", [512n], 1n], ["ascending", [1024n], 1n], ["ascending", [1025n], 3n], ["ascending", [1536n], 3n], ["ascending", [1537n], 4n],
      ["descending", [512n], 1n], ["descending", [1024n], 1n], ["descending", [1025n], 3n], ["descending", [1280n], 3n], ["descending", [1281n], 4n],
      ["middle_split", [], 1003n], ["merge_after_removals", [], 33002768n], ["head_deleted", [], 3201256n], ["tail_deleted", [], 3002n],
      ["regrow_after_merge", [], 3113n], ["single_split_positions", [], 1n],
      ["set_algebra_chunks", [], 1040101n],
      ["array_key_selection", [1], 105n],
      ["array_key_selection", [0], 210n],
      ["large_array_key_selection", [1], 2n],
      ["large_array_key_selection", [0], 1200003n],
      ["comparison_bounds", [1024n], 0n], ["comparison_bounds", [32768n], 0n], ["set_algebra_bounds", [16384n], 0n], ["borrowed_keys_and_values", [], 33n],
      ["model_single_limit_sizes", [], 1n],
      ...[0n, 1n, 2n, 3n].flatMap((profile) => [["model_map", [profile, 11n], 1n], ["model_set", [profile, 11n], 1n], ["model_algebra", [profile, 11n], 1n]]),
    ],
    traps: [],
    inspect(ir) {
      const lookups = [...ir.matchAll(/^define internal [^\n]*@tz\.fn\.Map\.(?:locate|chunk_of|chunk_total|beyond_last|get|has|has_ref)[^\n]*\{([\s\S]*?)^\}/gm)];
      assert.ok(lookups.length > 0);
      for (const [, body] of lookups) assert.doesNotMatch(body, /@tz\.(?:alloc|realloc)\(/);
    },
  },
  // The references loop over up to 4,194,305 elements in BigInt: computed only when the suite runs.
  monoid: {
    get cases() {
      return (this.computed ??= (() => {
        // Independent references: plain loops over BigInt, with the wrapping of each element type.
        const mix = (index) => (index * 2654435761n + 12345n) % 1000003n - 500000n;
        const loop = (count, initial, step) => {
          let state = initial;
          for (let index = 0n; index < count; index++) state = step(state, index);
          return state;
        };
        const references = {
          sum_total: (count) => loop(count, 0n, (total, index) => total + mix(index)),
          product_total: (count) => loop(count, 1n, (total, index) => BigInt.asIntN(32, total * (BigInt.asIntN(32, mix(index)) | 1n))),
          max_total: (count) => count === 0n ? -1000000n : loop(count, mix(0n), (best, index) => mix(index) > best ? mix(index) : best),
          min_total: (count) => count === 0n ? 1000n : loop(count, BigInt.asIntN(8, mix(0n)), (best, index) => BigInt.asIntN(8, mix(index)) < best ? BigInt.asIntN(8, mix(index)) : best),
          and_total: (count) => loop(count, 4294967295n, (total, index) => total & ((BigInt.asUintN(32, mix(index)) | 4042322160n))),
          or_total: (count) => loop(count, 0n, (total, index) => total | (mix(index) & 1048575n)),
          xor_total: (count) => loop(count, 0n, (total, index) => total ^ mix(index)),
          all_total: (count) => count <= 1000002n ? 1n : 0n,
          any_total: (count) => count > 4098n ? 1n : 0n,
          affine_total: (count) => {
            const [scale, shift] = loop(count, [1n, 0n], ([scale, shift], index) => {
              const next = [index % 5n + 1n, mix(index) % 17n];
              return [BigInt.asIntN(64, next[0] * scale), BigInt.asIntN(64, next[0] * shift + next[1])];
            });
            return BigInt.asIntN(64, scale * 1000003n + shift);
          },
          stats_total: (count) => count === 0n ? 0n : count * 1000003n + loop(count, 0n, (total, index) => total + mix(index)) + loop(count, mix(0n), (best, index) => mix(index) > best ? mix(index) : best),
        };
        const sizes = [0n, 1n, 4095n, 4096n, 4097n, 8193n, 12288n, 100000n];
        return [
          ...Object.entries(references).flatMap(([name, reference]) => sizes.map((count) => [name, [count], reference(count)])),
          ...[4194304n, 4194305n].map((count) => ["cap_xor", [count], loop(count, 0n, (total, index) => total ^ (index % 251n))]),
        ];
      })());
    },
    traps: [],
  },
  parallel_equivalence: {
    get cases() {
      return (this.computed ??= (() => {
        const sizes = [0n, 1n, 4095n, 4096n, 4097n, 8193n, 12288n, 100000n];
        // The sum of f64 by the chunk rule of docs/language.md and by one running total, in IEEE double arithmetic.
        const decimals = (count) => Array.from({ length: Number(count) }, (_, index) => ((index * 7919 + 13) % 1009) / 10 + 0.1);
        const sequential = (values) => values.reduce((total, value) => total + value, 0);
        const chunked = (values) => {
          const length = values.length;
          if (length === 0) return 0;
          const chunks = Math.min(1024, Math.ceil(length / 4096));
          const start = (chunk) => Math.floor(length / chunks) * chunk + Math.floor(((length % chunks) * chunk) / chunks);
          let total = 0;
          for (let chunk = 0; chunk < chunks; chunk++) total += values.slice(start(chunk), start(chunk + 1)).reduce((part, value) => part + value, 0);
          return total;
        };
        return [
          ...["map_equal", "map_ref_equal", "init_equal", "for_each_chunk_equal", "sum_equal"].flatMap((name) => sizes.map((count) => [name, [count], 1n])),
          ...sizes.map((count) => ["float_sum_equal", [count], sequential(decimals(count)) === chunked(decimals(count)) ? 1n : 0n]),
        ];
      })());
    },
    traps: [],
  },
  arena: {
    cases: [
      ["arena_cycle", [], 143n], ["arena_order", [], 42351n], ["arena_foreign", [], 110n],
      ["arena_capture", [], 84n], ["arena_task", [], 42n], ["arena_borrowed_values", [], 8n],
      ["arena_reserve_cycle", [], 706n], ["arena_split4", [], 6294n],
      // Swap-removing 20 and 10 leaves 40, 50, 30 in the first copy, which then takes 7, 8, 9; the
      // second copy's handle is not found there (flags 100 + 10 + 1).
      ["arena_snapshot", [], [40n, 50n, 30n, 7n, 8n, 9n].reduce((digits, value) => digits * 100n + value, 0n) * 10000n + 111n],
      ...[1n, 2n, 3n, 1000n].map((n) => ["arena_ring", [n], (n - 1n) * n * (n + 1n) / 3n]),
      ...[0n, 1n, 50000n].map((n) => ["arena_chain", [n], n * (n - 1n) / 2n]),
      ...[0n, 1n, 1000n].map((count) => ["arena_parallel", [count], 2n * count * (4n * count - 1n)]),
      ...[0n, 1n, 2n, 3n, 100n, 1000n].map((count) => {
        let kept = 0n, removed = 0n, stale = 0n;
        for (let i = 0n; i < count; i++) if (i % 3n === 0n) { removed += i * 3n; stale++; } else kept += i * 3n;
        let reinserted = 0n;
        for (let k = 0n; k < stale; k++) reinserted += 1000000n + k;
        return ["arena_churn", [count], (kept + reinserted) * 3n + removed * 5n + stale * 7n + count * 11n];
      }),
      ...[0n, 1n, 10n, 10000n].map((count) => {
        let live = 0n, removed = 0n;
        for (let i = 0n; i < count; i++) {
          const length = BigInt(String(i).length);
          if (i % 4n === 1n) removed += length; else live += length + (i % 4n === 2n ? 1n : 0n);
        }
        return ["arena_strings", [count], live * 1000n + removed];
      }),
      // cycle_sum=(30+10)=40, chain_hit=20, chain_end=7, label_len=3, stale_miss=13, short_circuit=5, eval_once=30, side=1 (*1000),
      // arr_part=22+4+6=32, words_part=2+8=10, vec_part=44+9=53, lst_part=66+3=69, mp_part=5+2=7, hm_part=6+1=7.
      ["arena_cyclic_and_optional_chain", [], 40n + 20n + 7n + 3n + 13n + 5n + 30n + 1000n + 32n + 10n + 53n + 69n + 7n + 7n],
      // A56: cycle_sum=40, chain_hit=20, chain_end=7, label_len=3, stale_miss=13, skipped=5, ordered=30, plain=20, built_in=33,
      // places=(10+121)+(20+100)+(120+1)=372, safe=22+4+6+2=34, maps=5+6+2=13, and the trace 12345678 (key before container,
      // right side before key; the skipped container never adds its 9).
      ["arena_postfix_at_lookup", [], 40n + 20n + 7n + 3n + 13n + 5n + 30n + 20n + 33n + 372n + 34n + 13n + 12345678n * 10000n],
      // GD88: v1..v10 = 11, 13, 14, 15, 6, 16, 23, 4, 31, 0.
      ["arena_gd88_accepted", [], 11131415616234310n],
      // A57: walked=30, ended=7, lookup=20, parsed=12, rejected=9, skipped=5, once=6, middle=7, last=-7, squared=49, nested=16,
      // inner_left=4, lent_length=5, lent_label=5, borrowed_argument=4, moved=40, and the trace 123 (a None value evaluates
      // nothing to its right; the left side of a stage is evaluated once, before the stage).
      ["arena_optional_pipe_and_topic", [], 30n + 7n + 20n + 12n + 9n + 5n + 6n + 7n - 7n + 49n + 16n + 4n + 5n + 5n + 4n + 40n + 123n * 10000n],
      // A57: as_argument=111, text_argument=4 (*1000), fields=3+9+4+2+7=25, element=6+5=11, walked=30, ended=7, passed=10, ref_label=3,
      // rc_count=6, lent_nested=4, owned_nested=4, indexed=3+4+5=12, optional_field=8, built=6.
      ["arena_optional_pipe_lending", [], 111n + 4000n + 25n + 11n + 30n + 7n + 10n + 3n + 6n + 4n + 4n + 12n + 8n + 6n],
      // A59: kept=3+13+6+3=25, field=5+9+5=19, shadowed=4+109=113, nested=4+16=20, captured=7+8+6+4=25, consumed=2, copied=1+9=10,
      // rebound=3+2=5, built=6, peeked=1, ended=1; the place stage drops nothing (alive=0, *100000), and the stage on a block
      // drops its value at its end (dropped=1, *1000).
      ["arena_pipe_topic_place", [], 25n + 19n + 113n + 20n + 25n + 2n + 10n + 5n + 6n + 1n + 1n + 0n * 100000n + 1n * 1000n],
      // A59: seen=1, the Rc is alive after the place stage (100) and gone after the stage on a block (gone=0), early=1 with
      // no drop before the return, one drop at the return (returned=1, *10000), guarded=3+1=4, and the text written after
      // the guard ended has 7 characters.
      ["arena_pipe_topic_lifetime", [], 1n + 100n + 1n + 0n + 1n + 1n * 10000n + 4n + 7n],
      // A58: ord_part=35+32+7+18+6+6+8+10=122, opt_part=32+5+11+8+9+9+30+53+6+8+5+6=182,
      // misc_part=10+9+6+12+109+8+42+7+10000=10203 (including Drop scope-exit vs `{ x } |> ...` / `{ m } |?> ...` stage-exit timing).
      ["arena_immutable_pipe_places", [], 122n + 182n + 10203n],
    ],
    traps: [
      ["arena_at_removed", []], ["arena_at_foreign", []], ["arena_update_stale", []], ["arena_negative_capacity", []],
      ["arena_at_reserved", []], ["arena_at_mut_reserved", []], ["arena_update_reserved", []],
      ["arena_put_twice", []], ["arena_put_foreign", []],
      ["arena_dup2_mut", []], ["arena_dup3_mut", []], ["arena_dup4_mut", []],
    ],
    inspect(ir) {
      const lookups = [...ir.matchAll(/^define internal [^\n]*@tz\.fn\.Arena\.(?:position|contains|get|at)[^\n]*\{([\s\S]*?)^\}/gm)];
      assert.ok(lookups.length > 0);
      for (const [, body] of lookups) assert.doesNotMatch(body, /@tz\.(?:alloc|realloc)\(/);
      assert.equal(ir.match(/^@tz\.arena\.next_id = internal global i64 0/gm)?.length, 1);
      assert.equal(ir.match(/^define internal i64 @tz\.builtin\.Arena\.__next_id\(\)/gm)?.length, 1);
      assert.match(ir, /atomicrmw add ptr @tz\.arena\.next_id, i64 1 monotonic/);
    },
  },
  rc: {
    cases: [
      ["rc_counts", [], (3n * 10n + 2n) * 10000n + (1n * 10n + 1n) * 100n + 2n],
      ["rc_try_unwrap", [], 2n * 100n + BigInt("unwrap".length)],
      ["arc_try_unwrap", [], 2n * 100n + BigInt("unwrap".length)],
      ["rc_upgrade_after_drop", [], 2n + 10n], ["arc_upgrade_after_drop", [], 2n + 10n],
      ["rc_shared_tails", [], (100n + 55n) + (200n + 55n) + 3n * 1000n],
      ["rc_dag", [], (1n + (2n + 4n) + (3n + 4n)) * 10n + 3n],
      ["rc_ptr_eq", [], 10n], ["rc_borrowed", [], BigInt("borrowed".length)], ["arc_capture", [], 2n * 10n + 2n],
      ["shared_named_types", [], (2n * 10n + BigInt("four".length)) * 1000000n + (1n * 100n + 3n * 5n) * 1000n + 7n * 11n],
      // Both children reach the root (7) until it drops; then upgrading gives None (-1 + 1).
      ["rc_weak_parent", [], (7n + 7n) * 1000n + 2n * 100n + (2n + 3n) * 10n + 0n],
      // A28: the share (41), two owners (the share and the moved original), the upgrade (1001).
      ["rc_share_function", [], 41n + 2n * 100n + 1001n * 10n],
      ["arc_share_function_return", [], (37n + 5n) + 1n * 100n],
      // during_init=3, from_self=7, from_child_alive=7, weak_before=2, after_drop=5, plus rounds*(rounds+1)/2.
      ...[0n, 1n, 100n].map((r) => ["rc_autoderef_and_cyclic", [r], r * (r + 1n) / 2n + 3n * 10000n + 7n * 1000n + 7n * 100n + 2n * 10n + 5n]),
      // during=4, each of 4 workers computes (100 + 1 + 4) + 20 + 30 = 155 -> 4*155 = 620, weak_count = 1.
      ["arc_autoderef_and_cyclic", [], 4n * 10000n + 4n * 155n + 1n],
      // alive_val=42, alive_len=3, dead_val=9, arc_hit=25, arc_oob=6, arc_dead=8 -> 93.
      ["rc_arc_optional_chain", [], 42n + 3n + 9n + 25n + 6n + 8n],
      ...[0n, 1n, 2n, 100000n].map((n) => ["rc_chain", [n], n * (n - 1n) / 2n]),
      ...[0n, 1n, 100000n].map((n) => ["rc_long_drop", [n], n]),
      ...[0n, 1n, 100000n].map((n) => ["arc_chain", [n], n * (n - 1n) / 2n]),
      ...[0n, 1n, 1000n, 4097n].map((n) => ["arc_parallel", [n], n * (n - 1n) / 2n * 10n + 1n]),
      ...[0n, 1n, 1000n].map((n) => ["arc_weak_parallel", [n], 4n * (n * (n - 1n) / 2n) * 10n]),
      // The last job to finish drops the shared value.
      ...[0n, 1n, 1000n, 100000n].map((n) => ["arc_parallel_last", [n], n * (n - 1n) / 2n]),
      ...[0n, 1n, 1000n, 50000n].map((n) => ["arc_chain_parallel", [n], 4n * (n * (n - 1n) / 2n)]),
    ],
    // A chain of a million shared nodes drops without native recursion; on wasm32 it needs more
    // than the default 16 MiB heap, so it traps there at the allocation instead.
    nativeCases: [["rc_chain", [1000000n], 1000000n * 999999n / 2n], ["rc_long_drop", [1000000n], 1000000n],
      ["arc_chain", [1000000n], 1000000n * 999999n / 2n]],
    wasmTraps: [["rc_chain", [1000000n]], ["arc_chain", [1000000n]]],
    traps: [["rc_upgrade_dead", []]],
    inspect(ir) {
      const bodies = (prefix) => [...ir.matchAll(new RegExp(`^define internal [^\\n]*@tz\\.builtin\\.${prefix}\\.[^\\n]*\\{([\\s\\S]*?)^\\}`, "gm"))].map((match) => match[1]);
      const rc = bodies("Rc"), arc = bodies("Arc");
      assert.ok(rc.length > 0 && arc.length > 0);
      for (const body of rc) assert.doesNotMatch(body, /atomicrmw|cmpxchg|fence|load atomic/);
      assert.ok(arc.some((body) => /atomicrmw add ptr [^\n]*, i64 1 monotonic/.test(body)));
      assert.ok(arc.some((body) => /cmpxchg ptr [^\n]* acquire monotonic/.test(body)));
      assert.match(ir, /atomicrmw sub ptr [^\n]*, i64 1 release/);
      assert.match(ir, /fence acquire/);
      assert.match(ir, /^define internal void @"tz\.shared\.drop\.rc\.Main\.Link"\(ptr %node, ptr %pending\)/m);
      assert.match(ir, /^define internal void @"tz\.shared\.drop\.arc\.Main\.AList"\(ptr %node, ptr %pending\)/m);
    },
  },
  hash_map: {
    cases: [
      ...[0n, 1n, 2n, 7n, 8n, 9n, 100n, 1000n, 100000n].flatMap((count) => [1n, 2n, -3n].flatMap((seed) => [
        ["hash_ops", [count, seed], hashOps(count, seed, false)],
        ["hash_set_ops", [count, seed], hashOps(count, seed, true)],
      ])),
      // A seed changes only the table layout: results and iteration order match the unseeded map.
      ...[0n, 1n, 9n, 100n, 1000n].flatMap((count) => [0n, 5n, -2n].flatMap((tableSeed) => [
        ["hash_seeded_ops", [count, 1n, tableSeed], hashOps(count, 1n, false)],
        ["hash_seeded_capacity_ops", [count, 2n, tableSeed], hashOps(count, 2n, false)],
        ["hash_set_seeded_ops", [count, 1n, tableSeed], hashOps(count, 1n, true)],
        ["hash_set_seeded_capacity_ops", [count, -3n, tableSeed], hashOps(count, -3n, true)],
      ])),
      ...sip13Inputs().map(([key0, key1, message]) => ["hash_sip13", [key0, key1, message], sip13Word(key0, key1, message)]),
      ...[0n, 1n, 7n, 100n, 1000n].flatMap((count) => [
        ["hash_borrowed_keys", [count], hashBorrowedKeys(count)],
        ["hash_set_borrowed_keys", [count], hashSetBorrowedKeys(count)],
      ]),
      ...[0n, 1n, -1n, 123456789n].map((tableSeed) => ["hash_flood", [tableSeed], 1n]),
      ["hash_empty_probe", [], 0n],
      ...[0n, 1n, 9n, 12n, 20n, 257n].map((count) => ["hash_strings", [count], hashStrings(count)]),
      ...[0n, 1n, 3n, 40n, 100n, 1000n].map((count) => ["hash_collisions", [count], hashCollisions(count)]),
      ...[0n, 1n, 7n, 8n, 9n, 1000n].map((count) => ["hash_capacity", [count], count]),
      ["hash_iter_order", [], 58732n], ["first_representative", [], 1], ["owned_record_keys", [], 42n],
      ["hash_capture", [], 84n], ["hash_borrowed_values", [], 8n], ["hash_task_drop", [], 0n],
      // A28: the odd keys k < count stay, each with the function value -> value + k applied to 1.
      ...[0n, 1n, 2n, 9n, 100n].map((count) => {
        let total = 0n;
        for (let key = 1n; key < count; key += 2n) total += 1n + key;
        return ["hash_remove_functions", [count], (count / 2n) * 1000000n + total];
      }),
      ["hash_remove_ref_then_move", [], 2n + 1n * 10n + BigInt("a".length) * 100n],
      ["hash_owned_function_drop", [], 0n],
    ],
    traps: [["hash_at_missing", []], ["hash_nan_insert", []], ["hash_nan_query_empty", []], ["hash_set_nan", []],
      ["hash_capacity_negative", []], ["hash_capacity_huge", []]],
    inspect(ir) {
      const lookups = [...ir.matchAll(/^define internal [^\n]*@tz\.fn\.HashMap\.(?:mix|sip13|sip_round|hash_of|probe|find|has|has_ref|get|at)[^\n]*\{([\s\S]*?)^\}/gm)];
      assert.ok(lookups.length > 0);
      for (const [, body] of lookups) assert.doesNotMatch(body, /@tz\.(?:alloc|realloc)\(/);
    },
  },
  string_interpolation: {
    cases: [
      ["basic_holes", [], 34n], ["borrowed_holes", [], 15n], ["evaluation_order", [], 123003n], ["utf8_holes", [], 11n],
      ["nested_literals", [], 1], ["display_instance", [], 7n],
      ...[-5n, 0n, 41n].map((n) => ["temporaries", [n], interpolationDigest(`${n + 1n}|abc|42`)]),
      ...[0n, 1n, 1000n].map((count) => ["owned_loop", [count], interpolationOwnedLoop(count)]),
      ...interpolationIntegers.map((v) => ["spec_integer", [v], interpolationDigest(integerInterpolation(v))]),
      ...interpolationIntegers.map((v) => ["spec_unsigned", [v], interpolationDigest(
        [BigInt.asUintN(64, v).toString(16), `+${BigInt.asUintN(64, v)}`, BigInt.asUintN(64, v).toString(2),
          interpolationPad(BigInt.asUintN(64, v).toString(), 22, "center")].join("|"))]),
      ...[min, -255n, -129n, -128n, -1n, 0n, 1n, 127n, 128n, 255n, 65535n, 65536n, 70000n, max].map((v) => {
        const narrow = BigInt.asIntN(8, v), wide = BigInt.asUintN(16, v), sign = narrow < 0n ? "-" : "", magnitude = narrow < 0n ? -narrow : narrow;
        return ["spec_narrow", [v], interpolationDigest(`${sign}${magnitude.toString(16)}|${sign}${magnitude.toString(2)}|${wide.toString(16).toUpperCase()}|${wide.toString(8)}`)];
      }),
      ["spec_i128_min", [], interpolationDigest(`-${(1n << 127n).toString(16)}|-${(1n << 127n)}|-${(1n << 127n).toString(2)}`)],
      ...interpolationDoubles.map((x) => ["spec_f64", [x], interpolationDigest(floatInterpolation(doubleValue(x)))]),
      ...interpolationSingles.map((x) => ["spec_f32", [x], interpolationDigest(floatInterpolation(doubleValue(Math.fround(x))))]),
      ...[0n, 1n, 2n, 3n, 4n].map((k) => ["spec_wide", [k], interpolationDigest(wideInterpolation(Number(k)))]),
      ["spec_padding", [], interpolationDigest([
        interpolationPad("é😀", 5, "right", "*"), interpolationPad("\uD800", 3, "left"), interpolationPad("ab", 6, "center"),
        interpolationPad("lab", 8, "right"), interpolationPad("true", 6, "left"), interpolationPad("x", 3, "center"),
      ].join("|"))],
      ["spec_utf8_padding", [], 31n],
      ["format_instances", [], interpolationDigest(formatInstancesReference())],
      ["format_instances_utf8", [], 17n], ["format_keeps_owners", [], 11n],
      ["display_case_holes", [], interpolationDigest("QuietLoud")],
      ["format_parse", [], interpolationDigest(formatParseSpecs.map((spec) => `${describeFormatSpec(spec)}|`).join(""))],
      ["format_pad", [], interpolationDigest(formatPadReference())],
    ],
    traps: [["trap_utf8_surrogate", []], ["trap_display", []]],
    inspect(ir) {
      const userIr = (() => {
        const out = [];
        let skip = false;
        for (const line of ir.replaceAll("\r\n", "\n").split("\n")) {
          if (line.startsWith("define weak hidden ") || (line.startsWith("define hidden ") && line.includes("@tz.weak."))) skip = true;
          if (!skip) out.push(line);
          if (skip && line === "}") skip = false;
        }
        return out.join("\n");
      })();
      assert.match(userIr, /call i32 @tsuzuri_soft_format_fixed_small\(/);
      assert.match(userIr, /call i32 @tsuzuri_soft_format_fixed\(/);
      assert.match(userIr, /call i32 @tsuzuri_soft_format_exponent\(/);
      assert.doesNotMatch(userIr, /call i32 @tsuzuri_soft_format_spec\(/);
      assert.match(userIr, /@tz\.format\./);
      assert.doesNotMatch(ir, /@printf|@snprintf|@strtod|@strtof/);
    },
  },
  interpolation_temporaries: {
    cases: (() => {
      const ns = [-5n, 0n, 41n], table = [10n, 20n, 30n];
      const digests = (name, text) => ns.map((n) => [name, [n], interpolationDigest(text(n))]);
      return [
        ...digests("length_holes", (n) => `3|3|3|3|2|${n}`),
        ...digests("other_lengths", () => "5|6"),
        ...digests("string_index", (n) => `97|99|${n}`),
        ...digests("field_of_call", (n) => `${n}|seven|5`),
        ...digests("index_of_call", (n) => `${n + 1n}|3|2`),
        ...digests("property_of_place", (n) => `5|${n}`),
        ...digests("property_specs", () => `${interpolationPad("4", 5, "right")}|11|+17|10001|${interpolationPad("4", 7, "center", "*")}`),
        ...[0n, 1n, 2n].map((i) => ["constant_parts", [i], interpolationDigest(`20|3|3|5|origin|${table[Number(i)]}`)]),
        ...digests("snapshot_holes", (n) => `${n}${n + 1n}${n + 1n}|379`),
        ...digests("drop_temporary", (n) => `${n}`),
        ["evaluation_order", [], 123003n], ["utf8_holes", [], 4n],
        ["nested_holes", [], interpolationDigest("<[3]>")],
        ...digests("captured_holes", (n) => `3:${n}`),
        ...[0n, 1n, 1000n].map((count) => ["owned_loop", [count], (() => {
          let total = 0n;
          for (let index = 0n; index < count; index++) total += BigInt(`${index}:2:seven`.length);
          return total;
        })()]),
        // GB10: jumping out of a later hole frees heap-allocated numeric formatting buffers.
        ["gb10_by_return", [3n], 0n], ["gb10_by_return", [4n], 7n],
        ["gb10_by_raise", [3n], 0n], ["gb10_by_raise", [4n], 7n],
        ["gb10_by_continue", [3n], 0n], ["gb10_by_continue", [4n], 70n],
        ["gb10_by_break", [3n], 0n], ["gb10_by_break", [4n], 70n],
        ["gb10_two_buffers", [3n], 0n], ["gb10_two_buffers", [4n], 13n],
        ["gb10_inner_literal", [3n], 0n], ["gb10_inner_literal", [4n], 14n],
        ["gb10_utf8_literal", [3n], 0n], ["gb10_utf8_literal", [4n], 7n],
        ["gb10_long_f64", [3n], 0n], ["gb10_long_f64", [4n], 192n],
        ["gb10_long_d64", [3n], 0n], ["gb10_long_d64", [4n], 116n],
        ["gb10_long_exponent", [3n], 0n], ["gb10_long_exponent", [4n], 495n],
        ["gb10_leave_loop", [3000n], 0n],
      ];
    })(),
    inspect(ir) {
      assert.doesNotMatch(ir, /@printf|@snprintf|@strtod|@strtof/);
    },
  },
  hierarchical: {
    cases: [
      ["distance_sum", [3n, 4n, 5n, 12n], 18n],
      ["distance_sum", [0n, 0n, 8n, 15n], 17n],
      ["distance_sum", [-3n, -4n, 20n, 21n], 34n],
    ],
  },
  constants: {
    cases: [
      ["integer_values", [], 42n], ["owned_values", [], 42n],
      ["borrowed_values", [], 8n], ["float_values", [], 1],
      ["repeat_values", [100000n], 600000n], ["captured_values", [], 42n],
      ["wide_values", [], 1], ["float_reference", [1.0009765625, 0.00048828125], 1],
      // The runtime rule for a NaN result of f16 and f128 arithmetic (tsuzuri_soft_op in numeric.c): `+` takes the
      // sign of the left operand, `*` and `/` the xor of both signs. A constant must agree with the program.
      ["nan_signs", [], (() => {
        const sum = 1, product = 1 ^ 0, quotient = 1 ^ 0, flipped = sum ^ 1;
        const signs = sum + 2 * product + 4 * quotient + 8 * flipped + 16 * sum + 32 * flipped;
        return BigInt(signs * 100 + signs);
      })()],
    ],
  },
  // D11 Phase 1: every expected value is computed here, not copied from the compiler.
  const_functions: {
    cases: (() => {
      const crcTable = Array.from({ length: 256 }, (_, index) => {
        let value = index;
        for (let bit = 0; bit < 8; bit++) value = value & 1 ? (value >>> 1) ^ 0xEDB88320 : value >>> 1;
        return value >>> 0;
      });
      let crc = 0xFFFFFFFF;
      for (const byte of Buffer.from("123456789")) crc = crcTable[(crc ^ byte) & 0xFF] ^ (crc >>> 8);
      crc = ~crc >>> 0;
      let previous = 0n, current = 1n;
      for (let step = 1; step <= 90; step++) [previous, current] = [current, previous + current];
      let collatz = 0, n = 27;
      while (n !== 1) { n = n % 2 === 0 ? n / 2 : 3 * n + 1; collatz++; }
      const classify = (value) => value === 0 ? 10 : value === 1 ? 20 : value * 2;
      const classified = Array.from({ length: 10 }, (_, value) => classify(value)).reduce((a, b) => a + b, 0);
      let hash = 14695981039346656037n;
      for (const byte of Buffer.from("tsuzuri")) hash = ((hash ^ BigInt(byte)) * 1099511628211n) & ((1n << 64n) - 1n);
      const units = Array.from("日本語ab", (character) => character.charCodeAt(0));
      const unitSum = units.reduce((a, b) => a + b, 0) + units.length * 1000 + units[1];
      let root = 1000000;
      for (;;) { const next = Math.floor((root + Math.floor(1000000 / root)) / 2); if (next >= root) break; root = next; }
      const triangular = (100 * 101) / 2;
      let fibonacci20 = [0, 1];
      for (let step = 2; step <= 20; step++) fibonacci20.push(fibonacci20[step - 1] + fibonacci20[step - 2]);
      const behind = collatz * 2 + fibonacci20[20] + triangular + root;
      return [
        ["crc_first", [], BigInt(crcTable[1])], ["crc_last", [], BigInt(crcTable[255])], ["crc_whole_table", [], 1],
        ["crc_check", [], BigInt(crc)], ["fib_rec", [], BigInt(fibonacci20[20])], ["fib_iter_90", [], previous],
        ["collatz_27", [], BigInt(collatz)], ["wrapping", [], BigInt.asIntN(8, 127n + 1n)],
        ["min_max", [], BigInt(Math.max(5, -3, 9, 0) * 100 + Math.min(5, -3, 9, 0))],
        ["classify_sum", [], BigInt(classified)], ["poly_value", [], 1.7 * 1.7 * 0.1 + 1.7 / 3],
        ["fnv_hash", [], BigInt.asIntN(64, hash)], ["unit_sum", [], BigInt(unitSum)],
        ["moved_point", [], 3n * 100n + (4n + 10n)], ["areas_total", [], 0n * 10000n + 49n * 100n + 15n],
        ["early_exits", [], 2n * 10000n + 9n * 100n + 25n], ["fixed_array", [], 30n],
        ["logic", [], 1n * 100n + 0n * 10n + 3n + 0n], ["behind_const", [], BigInt(behind)],
        ["primes_count", [], 25n],
      ];
    })(),
    inspect(ir) {
      // The constants are literals in the IR: the Fibonacci number is not computed at run time.
      assert.match(ir, /\b6765\b/);
      assert.match(ir, /\b1996959894\b/);
    },
  },
  // D11 Phase 2: every expected value is computed here, not copied from the compiler.
  const_statics: {
    cases: (() => {
      const crcTable = Array.from({ length: 256 }, (_, index) => {
        let value = index;
        for (let bit = 0; bit < 8; bit++) value = value & 1 ? (value >>> 1) ^ 0xEDB88320 : value >>> 1;
        return value >>> 0;
      });
      const crc = (count) => {
        let value = 0xFFFFFFFF;
        for (let i = 0; i < count; i++) value = crcTable[(value ^ ((i * 7 + 3) & 255)) & 0xFF] ^ (value >>> 8);
        return BigInt(~value >>> 0);
      };
      const primes = [2n, 3n, 5n, 7n, 11n, 13n];
      const sum = (values) => values.reduce((a, b) => a + b, 0n);
      const squaresSum = (count) => sum(Array.from({ length: count }, (_, i) => BigInt(i) * BigInt(i)));
      const bytes = [1n, 2n, 255n, 0n];
      const wide = [1n, (1n << 128n) - 1n];
      const wideAt = (index) => BigInt.asIntN(64, (wide[index] >> 100n) + BigInt.asIntN(64, wide[index]));
      const hot = (count) => {
        let total = 0n;
        for (let i = 0; i < count; i++) total += primes[i % 6] + BigInt((i & 4095) ** 2) + bytes[i & 3];
        return total;
      };
      const floatTotal = ((((0.1 + 1 / 3) + 1.5) + Math.fround(0.1)) + -2.5) + 1.5;
      return [
        ...[0n, 1n, 9n, 255n, 1000n].map((count) => ["crc_buffer", [count], crc(Number(count))]),
        ...[0n, 1n, 100n, 2047n, 4095n].map((index) => ["squares_at", [index], index * index]),
        ...[0n, 1n, 10n, 4096n].map((count) => ["squares_sum", [count], squaresSum(Number(count))]),
        ...[0n, 3n, 4096n].map((count) => ["squares_window", [count], squaresSum(Number(count))]),
        ["squares_length", [], 3n * 4096n], ["primes_total", [], 41n * 3n + 2n],
        ...[0n, 1n, 2n, 3n].map((index) => ["grid_at", [index], [10n, 20n, 30n, 40n][Number(index)] + 4n]),
        ...[0n, 1n, 2n, 3n].map((index) => ["bytes_at", [index], bytes[Number(index)]]),
        ...[0n, 1n].map((index) => ["wide_at", [index], wideAt(Number(index))]),
        ["float_total", [], floatTotal], ["float_signs", [], 1111n],
        ...[0n, 1n, 2n].map((index) => ["flags_letters", [index], [111n, 100n, 111n][Number(index)]]),
        ["empty_single", [], 142n], ...[0n, 1n].map((index) => ["points_at", [index], [3n, 1n][Number(index)]]),
        ["corner_total", [], 16n], ...[0n, 1n, 2n].map((index) => ["readings_at", [index], [0n, 7n, 90n][Number(index)]]),
        ["favorite_value", [], 50n], ["escaped_references", [], 13n + 5n + 7n + 4n + 5n],
        ["closures_and_tasks", [], 9n + 41n * 3n + 41n + 103n],
        ["owned_copies", [], squaresSum(4096) + 13n + 2n + 26n + 12n + 3n + 9n + 11n],
        ["values_stay_values", [], 84n], ["strings_stay_values", [], 17n], ["scalar_borrow", [], 45n],
        ...[0n, 1n, 10n, 5000n].map((count) => ["hot_loop", [count], hot(Number(count))]),
      ];
    })(),
    traps: [
      ["squares_at", [4096n]], ["squares_at", [-1n]], ["squares_sum", [4097n]], ["grid_at", [4n]], ["grid_at", [-1n]],
      ["bytes_at", [4n]], ["wide_at", [2n]], ["flags_letters", [3n]], ["points_at", [2n]], ["readings_at", [3n]],
    ],
    trapKind: "index out of bounds",
    inspect(ir) {
      const definitions = [...ir.matchAll(/^(@tz\.static\.\d+(?:\.data)?) = ([^\n]*)$/gm)];
      assert.ok(definitions.length >= 12, "the plain constants read in place are static data");
      assert.equal(new Set(definitions.map(([, name]) => name)).size, definitions.length, "each static is defined once");
      for (const [, name, rest] of definitions) assert.match(rest, /^private unnamed_addr constant /, `${name} is private and constant`);
      assert.match(ir, /^@tz\.static\.\d+\.data = private unnamed_addr constant \[4096 x i64\] \[i64 0, i64 1, i64 4, i64 9,/m);
      assert.match(ir, /^@tz\.static\.\d+\.data = private unnamed_addr constant \[256 x i32\] \[i32 0, i32 1996959894,/m);
      // A reference never stores into the data, and the data of an array is named only by the headers
      // that lend it or by direct `getelementptr inbounds` element addressing (PR14), so no allocator
      // call can receive it (the harness's tracked_free also rejects a pointer that it did not allocate,
      // and the ASan variant runs this suite too).
      assert.doesNotMatch(ir, /^\s*(?:store|atomicrmw|cmpxchg) [^\n]*, ptr @tz\.static\./m);
      const uses = ir.split("\n").filter((line) => !line.startsWith("@tz.static.")).join("\n");
      const headerUses = (uses.match(/\{ ptr @tz\.static\.\d+\.data, i64 \d+ \}/g) ?? []).length;
      const directGeps = (uses.match(/getelementptr inbounds [^\n]*, ptr @tz\.static\.\d+\.data, i(?:32|64) /g) ?? []).length;
      assert.equal((uses.match(/@tz\.static\.\d+\.data/g) ?? []).length,
        headerUses + directGeps, "a static array is named only by its header or direct element GEP");
      // A table read in a loop is not rebuilt: the loop of the export holds no allocation.
      const hot = ir.match(/^define internal fastcc (?:noundef )?i64 @tz\.fn\.Main\.hot_loop\([^\n]*\{([\s\S]*?)^\}/m);
      assert.ok(hot, "hot_loop is emitted");
      assert.doesNotMatch(hot[1], /@tz\.(?:alloc|realloc|free)\(|alloca \[/);
      // The strings and arrays of strings are not plain data: they keep their copies.
      assert.match(ir, /@tz\.literal\./);
    },
  },
  exceptions: {
    cases: (() => {
      const wrap = (value, bits = 64) => BigInt.asIntN(bits, value);
      const overflow = "Arithmetic operation resulted in an overflow.".length;
      const bits = (value, shift) => {
        const amount = shift & 63n;
        return wrap((((value & 0xffn) | (value ^ shift)) + ~value + wrap(value << amount) + (value >> amount) +
          wrap(BigInt.asUintN(64, value) >> amount)));
      };
      const pipeline = (count) => {
        const values = Array.from({ length: Number(count) }, (_, index) => BigInt(index));
        const total = values.reduce((sum, value) => sum + value * 2n, 0n);
        const folded = values.reduce((state, value) => state * 3n + value, 0n);
        const backward = values.reduceRight((state, value) => state * 3n + value, 0n);
        return total * 1000000n + total + folded % 1000n + backward % 7n;
      };
      const big = (high, low) => (high * 10n ** 20n + low) % 1000000007n;
      const divide = (left, right) => (left / right) * 1000n + left % right;
      return [
        ["checked_add", [1n, 2n], 3n], ["checked_add", [max, 1n], -1n], ["checked_add", [min, -1n], -1n],
        ["checked_add", [max, 0n], max], ["checked_add", [-5n, 3n], -2n],
        ["checked_mul_i32", [46340n, 46340n], 2147395600n], ["checked_mul_i32", [46341n, 46341n], -1n],
        ["checked_mul_i32", [-2147483648n, -1n], -1n], ["checked_mul_i32", [65536n, -32768n], -2147483648n],
        ["checked_neg", [5n], -5n], ["checked_neg", [min], -1n], ["checked_neg", [max], -max],
        ["checked_power", [3n, 39n], 3n ** 39n], ["checked_power", [3n, 40n], -1n], ["checked_power", [-2n, 63n], min],
        ["checked_power", [2n, 63n], -1n], ["checked_power", [2n, 0n], 1n], ["checked_power", [0n, 0n], 1n],
        ["checked_power", [-1n, 1000000n], 1n],
        ["checked_power_u8", [2n, 7n], 128n], ["checked_power_u8", [2n, 8n], -1n], ["checked_power_u8", [3n, 5n], 243n],
        ["checked_power_u8", [16n, 2n], -1n], ["checked_power_u8", [15n, 2n], 225n],
        ["power_wrap", [3n, 40n], wrap(3n ** 40n)], ["power_wrap", [2n, 64n], 0n], ["power_wrap", [-3n, 3n], -27n],
        ["power_wrap", [7n, 0n], 1n],
        ["power_i16", [2n, 15n], -32768n], ["power_i16", [3n, 11n], wrap(3n ** 11n, 16)], ["power_i16", [-2n, 3n], -8n],
        ["float_power", [2, 10], 1024], ["float_power", [2, 0.5], Math.SQRT2], ["float_power", [9, 0.5], 3],
        ["float_power", [0, 0], 1], ["float_power_f32", [2, 0.5], Math.fround(Math.SQRT2)], ["float_power_f32", [3, 2], 9],
        ["nested_finally", [3n], 911n], ["nested_finally", [4000000000n], -89n], ["nested_finally", [-4000000000n], -189n],
        ["finally_raises", [1n], 7n], ["finally_raises", [2n], -2n], ["finally_raises", [-2n], 7n],
        ["finally_raises", [-3n], -2n], ["finally_raises", [4000000000n], -2n], ["finally_raises", [-4000000000n], -2n],
        ["loop_strings", [5n], 17000n], ["loop_strings", [12n], 28004n],
        ["uncaught", [1n], 2n],
        ["checked_message", [5n], 6n], ["checked_message", [2147483647n], BigInt(overflow)],
        ["bigint_digits", [0n], 1n], ["bigint_digits", [100n], BigInt(String(2n ** 100n).length)],
        ["bigint_digits", [1000n], BigInt(String(2n ** 1000n).length)],
        ["bigint_mod", [123456789n, 987654321n], big(123456789n, 987654321n)], ["bigint_mod", [-5n, 3n], big(-5n, 3n)],
        ["bigint_division", [17n, 5n], divide(17n, 5n)], ["bigint_division", [-17n, 5n], divide(-17n, 5n)],
        ["bigint_division", [17n, -5n], divide(17n, -5n)], ["bigint_division", [-17n, -5n], divide(-17n, -5n)],
        ["bigint_compare", [1n, 2n], -1n], ["bigint_compare", [2n, 2n], 0n], ["bigint_compare", [3n, 2n], 1n],
        ["compose", [100n], 202201n], ["compose", [-3n], -4005n],
        ["logic", [1n, 1n], 0n], ["logic", [1n, 0n], 110n], ["logic", [0n, 1n], 101n], ["logic", [0n, 0n], 111n],
        ["bits", [-1000n, 3n], bits(-1000n, 3n)], ["bits", [123456789n, 70n], bits(123456789n, 70n)],
        ["suffixes", [], 6000000931n], ["bytes", [], 265104105n], ["default_literals", [], -2147483644n],
        ["pipeline", [10n], pipeline(10n)], ["pipeline", [1n], pipeline(1n)],
        ["gb31_moved_lambda", [1n], 0n], ["gb31_moved_block", [1n], 0n],
        ["gb31_fn_arg", [1n], 2n], ["gb31_some_arg", [1n], 2n], ["gb31_union_return", [1n], 2n],
        ["gb31_pipe_lambda", [1n], 2n], ["gb31_compose_lambda", [1n], 2n], ["gb31_field_fn", [1n], 2n],
        ["gb31_array_fold", [1n], 2n], ["gb31_maybe_map", [1n], 2n],
        ["gb31_inner_handler", [1n], 2n], ["gb31_inner_when", [1n], 2n], ["gb31_inner_finally", [1n], 2n],
        ["gb31_result_ce", [1n], 2n], ["gb31_maybe_and_bang", [1n], 2n], ["gb31_maybe_if", [1n], 2n],
        ["gb31_maybe_match_bang", [1n], 2n], ["gb31_maybe_bind_direct", [1n], 2n],
        ["gb31_maybe_let_rhs", [1n], 2n], ["gb31_maybe_rethrow", [1n], 2n], ["gb31_maybe_pow", [1n], 1n],
      ];
    })(),
    traps: [
      ["uncaught", [max]], ["power_wrap", [2n, -1n]], ["power_i16", [2n, -1n]], ["checked_power", [2n, -1n]],
      ["gb31_moved_lambda", [max]], ["gb31_moved_block", [max]],
      ["gb31_fn_arg", [max]], ["gb31_some_arg", [max]], ["gb31_union_return", [max]],
      ["gb31_pipe_lambda", [max]], ["gb31_compose_lambda", [max]], ["gb31_field_fn", [max]],
      ["gb31_array_fold", [max]], ["gb31_maybe_map", [max]],
      ["gb31_inner_handler", [max]], ["gb31_inner_when", [max]], ["gb31_inner_finally", [max]],
      ["gb31_result_ce", [max]], ["gb31_maybe_and_bang", [max]], ["gb31_maybe_if", [max]],
      ["gb31_maybe_match_bang", [max]], ["gb31_maybe_bind_direct", [max]],
      ["gb31_maybe_let_rhs", [max]], ["gb31_maybe_rethrow", [max]], ["gb31_maybe_pow", [max]],
    ],
  },
  deriving: {
    cases: [
      ["record_flags", [0n, 1n], 14n], ["record_flags", [1n, 0n], 50n], ["record_flags", [1n, 1n], 50n],
      ["defaults", [], 42n], ["case_order", [], 141414n],
      ["floating", [0n], 2n], ["floating", [1n], 41n], ["floating", [2n], 2n],
      ["owned_words", [], 42n], ["recursive_compare", [], 42n],
    ],
  },
  typeclasses: {
    cases: [
      ...["array_mask", "list_mask", "tuple_mask"].flatMap((name) => [-1n, 0n, 1n].flatMap((left) => [-1n, 0n, 1n].map((right) => [name, [left, right], left === right ? 41n : left < right ? 14n : 50n]))),
      ["prefixes", [], 501414n], ["defaults", [], 42n], ["noncopy_elements", [], 39n],
      ["nested_collections", [], 1414n], ["floating_masks", [0n], 2n], ["floating_masks", [1n], 41n], ["floating_masks", [2n], 2n],
      ["long_lists", [0n], 0n], ["long_lists", [100000n], 100000n], ["staged_comparison", [], 42n],
      ["optional_values", [], 42n],
      ["short_circuits", [], 42n],
    ],
    inspect(ir) {
      const helpers = [...ir.matchAll(/^define [^\n]*@tz\.fn\.\$intrinsic\.(?:Eq|Ord)\.[^\n]*\{([\s\S]*?)^\}/gm)];
      const lists = helpers.map((match) => match[1]).filter((body) => /phi ptr \[[^\n]+\], \[/.test(body));
      assert.ok(lists.length >= 6, "list comparison helpers are present");
      for (const body of lists) {
        assert.equal((body.match(/phi ptr \[[^\n]+\], \[/g) ?? []).length, 4, "each list cursor is a chunk, left for the next one by a branch, and both advance by runs in lockstep");
        assert.ok(!body.includes("@tz.alloc") && !body.includes("@tz.list.index"));
      }
    },
  },
  list_chunks: (() => {
    const call = (name, n, expected) => [name, [BigInt(n)], expected];
    const digits = (value) => BigInt(String(value).length);
    // i64 elements: the first chunk has 1 slot (32 bytes with the header) and the largest 4093 (32 KiB).
    const numbers = chunkLengths(1, 4093, 15000).flatMap((n) => {
      const down = descending(n);
      const half = Math.floor(n / 2);
      const refilled = down.slice(half);
      for (let i = 1; i <= half; ++i) refilled.unshift(1000000n + BigInt(i));
      const grown = [...Array.from({ length: 30 }, (_, i) => BigInt(30 - i)), ...Array.from({ length: n }, (_, i) => BigInt(i + 100))].slice(10);
      const rest = down.slice(3);
      const head = (index) => down[index] ?? 0n;
      const pattern = n >= 3 ? head(0) + head(1) * 10n + head(2) * 100n + weightedSum(rest) * 1000n
        : n === 2 ? head(0) + head(1) * 10n : n === 1 ? head(0) : 0n;
      return [
        call("cons_walk", n, weightedSum(down)), call("cons_length", n, BigInt(n)), call("index_walk", n, weightedSum(down)),
        call("tail_walk", n, weightedSum(down)), call("refill", n, weightedSum(refilled) * 1000n + BigInt(refilled.length)),
        call("compare_prefix", n, 14n), call("compare_suffix", n, 50n), call("compare_copy", n, 41n),
        call("compare_change", n, n === 0 ? 41n : 14n),
        call("copy_weighted", n, 4n * weightedSum(down)),
        call("map_weighted", n, weightedSum(down.map((value) => value * 2n + 1n))),
        call("reverse_weighted", n, weightedSum(ascending(n))), call("to_array_weighted", n, weightedSum(down)),
        call("from_array_weighted", n, weightedSum([5n, ...ascending(n).map((value) => value + 7n)]) * 10n + weightedSum(ascending(n).map((value) => value + 7n))),
        call("bulk_grow", n, weightedSum(grown) * 100n + BigInt(grown.length)),
        call("pattern_rest", n, pattern),
        call("pattern_exact", n, n === 2 ? 10n : n === 1 ? 5n : n === 0 ? 7n : 99n),
        call("display_length", n, n === 0 ? 4n : 4n + down.reduce((total, value) => total + digits(value), 0n) + 2n * BigInt(n - 1)),
        call("hash_layout", n, n === 0 ? 1n : 11n),
        call("stack_cons", n, BigInt(n - 1) + BigInt(n) * 2n + BigInt(n + 1) * 3n + BigInt(n + 2) * 4n),
        call("stack_tail", n, BigInt(n + 1) + BigInt(n + 2) * 2n),
        call("stack_escape", n, 1n + BigInt(n) * 2n + BigInt(n + 1) * 3n + BigInt(n + 2) * 4n + (BigInt(n + 1) + BigInt(n + 2) * 2n + BigInt(n + 3) * 3n) * 100n),
      ];
    });
    // Strings, lists and 16-byte integers have 16-byte slots (a chunk holds at most 2046 of them); () has no size.
    const owned = chunkLengths(1, 2046, 15000).flatMap((n) => {
      const half = Math.floor(n / 2);
      const lengths = Array.from({ length: n }, (_, position) => BigInt(((n - 1 - position) % 5) + 1));
      const view = n >= 2 ? lengths[0] + lengths[1] * 10n + weightedSum(lengths.slice(2)) * 100n
        : n === 1 ? lengths[0] : 0n;
      const down = descending(n);
      const nested = down.map((value) => (value + (value + 1n) * 2n));
      // The pair at position p (from 1) is (n - p, (n - p) % 100); the second element weighs 1000.
      const pairs = down.map((value) => value + (value % 100n) * 1000n);
      return [
        call("words_walk", n, weightedSum(lengths)), call("words_index", n, weightedSum(lengths)),
        call("words_tail", n, weightedSum(lengths.slice(half)) * 10n + BigInt(n - half)),
        call("words_map", n, 3n * weightedSum(lengths)), call("words_drop", n, BigInt(n)), call("words_view", n, view),
        call("wide_walk", n, weightedSum(down)), call("wide_index_tail", n, BigInt(n) * BigInt(n - 1) / 2n),
        call("nested_walk", n, weightedSum(nested)), call("nested_tail", n, BigInt(n - Math.floor(n / 3))),
        // Copies and conversions: bytes for the elements that own nothing, clones for lists of lists.
        call("wide_copy", n, weightedSum(down) + 1000000n), call("nested_copy", n, weightedSum(nested) * 2n + 100000000000n),
        call("pairs_copy", n, weightedSum(pairs) + 1000000000000n), call("words_escape", n, 2032n + BigInt(n)),
      ];
    });
    const units = chunkLengths(8, 32744, 15000).flatMap((n) => [
      call("units_walk", n, BigInt(n) * 1000003n + BigInt(n - Math.floor(n / 2))), call("units_copy", n, BigInt(n) * 1000011n),
    ]);
    const deep = (n) => call("deep_ops", n, 1000000n + weightedSum(descending(n)) % 1000n);
    // An exception that an element of a heap literal raises frees what the literal held so far (the host checks `live == 0`).
    const raises = [
      ...["raise_list_numbers", "raise_list_words", "raise_array_numbers", "raise_array_words"].flatMap((name) =>
        [-1n, 0n, 1n, 2n].map((at) => [name, [at], at < 0n ? (name.endsWith("words") ? 111n : 321n) : -1n - at])),
      // A literal that is complete when a later element of the enclosing expression raises, literals in literals, a try in a loop.
      ...[-1n, 0n, 1n, 2n].flatMap((at) => [
        ["after_literal_list", [at], at === 0n ? -1n : 21n], ["after_literal_array", [at], at === 0n ? -1n : 21n],
        ["nested_literals", [at], at === 0n ? -1n : at === 1n ? -2n : 2n],
      ]),
      ...[[-1n, 8n], [1n, 106n], [3n, 106n]].map(([at, expected]) => ["loop_in_try", [at], expected]),
    ];
    // Elements with a user Drop that folds its id into a digest: the drops happen in list order across the chunks (the elements are 16
    // bytes, so the chunks grow like those of `owned`), List.tail drops the head at once, and no owner of the shared cell is left.
    const mix = (ids) => ids.reduce((digest, id) => BigInt.asIntN(64, digest * 1000003n + BigInt(id)), 0n);
    const tracked = chunkLengths(1, 2046, 15000).flatMap((n) => {
      const ids = Array.from({ length: n }, (_, position) => n - position);
      return [
        call("tracked_drop", n, mix(ids)), call("tracked_tail_dropped", n, mix(ids.slice(0, Math.floor(n / 3)))),
        call("tracked_tail_all", n, mix(ids)), call("tracked_owners", n, 1n),
        call("tracked_pattern_move", n, mix(ids)),
        call("tracked_pattern_skip", n, mix(ids)),
        call("tracked_pattern_head_only", n, mix(ids)),
        call("tracked_pattern_guard", n, mix(ids)),
        call("tracked_pattern_exact", n, mix(ids)),
      ];
    });
    const patternNumbers = [0, 1, 2, 4, 7, 11, 4093, 4094].flatMap((n) => {
      const sum = BigInt(n) * BigInt(n - 1) / 2n;
      const evenSum = Array.from({ length: n }, (_, i) => BigInt(i))
        .filter((v) => v % 2n === 0n)
        .reduce((a, b) => a + b, 0n);
      const arrSum = Array.from({ length: n }, (_, i) => BigInt(i) + BigInt(i + 1) * 2n)
        .reduce((a, b) => a + b, 0n);
      return [
        call("pattern_sum", n, sum),
        call("pattern_two_sum", n, sum),
        call("pattern_let_else_sum", n, sum),
        call("pattern_if_let_sum", n, sum),
        call("pattern_guard_sum", n, evenSum),
        call("pattern_arrays_sum", n, arrSum),
        call("pattern_stack_literal", n, BigInt(n) + (BigInt(n + 1) + BigInt(n + 2)) * 10n),
      ];
    });
    // Indexing a cons-grown list: the 8-byte elements start a new chunk after 1, 3, 7, 14, 25, 42, 68, 108 and 169 elements, the 1-byte
    // elements (one chunk of 8 slots with free slots in front, then 13, 20, ...) after 8, 21, 41, 72 and 119. One past the end, and
    // before the start, trap wherever the free slots are; so do the same indexes after List.tail pops the head.
    const around = (limits) => [...new Set(limits.flatMap((limit) => [limit - 1, limit, limit + 1]).filter((n) => n >= 1))].sort((a, b) => a - b);
    const wide = around([1, 3, 7, 14, 25, 42, 68, 108, 169]);
    const bytes = around([8, 21, 41, 72, 119]);
    const popped = [[5, 1], [5, 2], [7, 3], [8, 1], [14, 6], [15, 7], [26, 10], [43, 20], [69, 33]];
    const reads = [
      ...wide.flatMap((n) => [["index_at", [BigInt(n), 0n], BigInt(n - 1)], ["index_at", [BigInt(n), BigInt(n - 1)], 0n]]),
      ...bytes.flatMap((n) => [["bytes_at", [BigInt(n), 0n], BigInt.asIntN(8, BigInt(n - 1))], ["bytes_at", [BigInt(n), BigInt(n - 1)], 0n]]),
      ...popped.flatMap(([n, pops]) => [["tail_index_at", [BigInt(n), BigInt(pops), 0n], BigInt(n - 1 - pops)], ["tail_index_at", [BigInt(n), BigInt(pops), BigInt(n - 1 - pops)], 0n]]),
    ];
    const outside = [
      ...wide.flatMap((n) => [n, n + 1, -1].map((index) => ["index_at", [BigInt(n), BigInt(index)]])),
      ...bytes.flatMap((n) => [n, n + 1, -1].map((index) => ["bytes_at", [BigInt(n), BigInt(index)]])),
      ...popped.flatMap(([n, pops]) => [n - pops, n - pops + 1, -1].map((index) => ["tail_index_at", [BigInt(n), BigInt(pops), BigInt(index)]])),
    ];
    const literalMoves = [
      call("worklist", 0, 14n),
      call("pair", 0, 12n),
      call("third", 5, 116n),
      call("direct", 0, 5n),
      call("let_else", 0, 5n),
      call("if_let", 0, 5n),
      call("branch", 5, 51n),
      call("guarded", 1, 500n),
      call("record_array", 5, 8n),
      call("leaves", 5, 124n),
    ];
    return {
      cases: [...numbers, ...owned, ...units, ...raises, ...tracked, ...patternNumbers, ...reads, ...literalMoves],
      traps: outside,
      trapKind: "index out of bounds",
      nativeCases: [deep(250000), deep(1000000)],
      inspect(ir) {
        assert.ok(ir.includes("{ ptr, i64, i64, [0 x i64] }"), "the lists are chunks");
        assert.ok(!ir.includes("getelementptr inbounds { ptr, i64 },"), "no list node is left");
      },
    };
  })(),
  recursive_types: {
    cases: [
      ["deep_drop", [0n], 0n], ["deep_drop", [100000n], 100000n],
      ["deep_clone", [0n], 3n], ["deep_clone", [50000n], 100003n],
      ["subtree_move", [], 41n], ["consuming_walk", [10000n], 50005000n],
      ["rose_clone", [0n], 3n], ["rose_clone", [25000n], 5n],
      ["list_drop", [25000n], 1n], ["record_clone", [10000n], 13n],
      ["generic_container", [], 42n], ["second_empty", [], 42n],
      ["constructor_value", [], 42n], ["task_payload", [], 42n],
      ["vec_clone", [25000n], 5n], ["mutual_clone", [20000n], 43n],
      ["guard_cleanup", [], 42n], ["task_tree", [10000n], 10000n],
      ["constructor_order", [0n], 42123n], ["constructor_order", [1n], 42123n],
      ["list_clone", [25000n], 5n], ["tail_walk", [100000n], 5000050000n],
      ["alternative_cleanup", [], 42n],
      ["gc60_sign", [5n], 5103n],
      ["gc60_describe", [5n], 559n],
      ["gc60_operand", [5n], 8461n],
      ["gc60_guarded", [5n], 5103n],
      ["gc60_pair", [5n], 51096n],
      ["gc60_element", [5n], 5103n],
      ["gc60_mixed", [1n], 15825n],
      ["gc60_single", [5n], 5103n],
      ["gc60_later", [5n], 51066n],
      ["gc60_handed", [5n], 56091n],
      ["gc60_small", [5n], 51096n],
      ["gc64_line", [13n], 1n],
      ["gc64_line", [10n], 1n],
      ["gc64_line_reversed", [13n], 1n],
      ["gc64_line_new", [13n], 2n],
      ["gc64_odd", [3n], 71n],
      ["gc64_odd", [1n], 71n],
      ["gc64_name", [2n], 17n],
      ["gc64_name", [1n], 16n],
      ["gc64_even", [1n], 71n],
      ["gc64_even", [2n], 71n],
      ["gc64_even", [3n], 7103n],
    ],
    nativeCases: [["deep_drop", [1000000n], 1000000n], ["deep_clone", [250000n], 500003n]],
    wasmTraps: [["deep_drop", [1000000n]]],
    traps: [],
  },
  // B09: the values follow from the closed forms: triangle numbers, factorials, Euclid's algorithm,
  // the length of a printed number, and the parity of a count. A call of the lifted function from its
  // own tail is a loop, so the depth of 1,000,000 needs no stack in the native or the WASM build.
  local_recursion: {
    cases: [
      ...[0n, 1n, 100n, 1000000n].map((n) => ["triangle", [n], n * (n + 1n) / 2n]),
      ...[0n, 1n, 5n, 20n].map((n) => ["factorial", [n], n < 2n ? 1n : Array.from({ length: Number(n) }, (_, i) => BigInt(i + 1)).reduce((a, b) => a * b)]),
      ...[[48n, 18n, 6n], [1071n, 462n, 21n], [17n, 0n, 17n], [0n, 5n, 5n]].map(([a, b, expected]) => ["gcd", [a, b], expected]),
      ...[[0n, 0n], [1n, 1n], [10n, 55n], [25n, 75025n]].map(([n, expected]) => ["fib", [n], expected]),
      ...[[-1n, 5n], [0n, 5n], [4n, 3n], [5n, 2n], [9n, 0n]].map(([limit, expected]) => ["count_above", [limit], expected]),
      ...[[1n, 0n], [3n, 1n], [5n, 2n], [7n, 3n], [9n, 4n], [11n, 5n], [0n, -1n], [4n, -1n], [12n, -1n]].map(([target, expected]) => ["binary_search", [target], expected]),
      ...[0n, 1n, 1000n, 500000n].map((n) => ["walk", [n], n * (n - 1n) / 2n]),
      ...[[0n, 1n], [7n, 1n], [12345n, 5n], [-12n, 3n], [min, 20n]].map(([n, expected]) => ["digits", [n], expected]),
      ...[0n, 1n, 10n, -4n].map((n) => ["escaped", [n], n > 0n ? 3n * n : 0n]),
      ...[0n, 10n, -6n].map((n) => ["partial", [n], n + 6n]),
      ...[-1n, 0n, 5n, 1000000n].map((n) => ["piped", [n], 7n]),
      ...[0n, 1n, 10n, 100n].map((n) => ["nested", [n], n * (n + 1n) * (n + 2n) / 6n]),
      ...[0n, 1n, 10n, 7n, 1000n, 1001n].map((n) => ["parity", [n], n % 2n === 0n ? 1n : 0n]),
      ...[[0n, 4n], [12345n, 8n], [-7n, 5n]].map(([n, expected]) => ["group_captures", [n], expected]),
      ...[[0n, 2n], [12345n, 10n], [-7n, 4n]].map(([n, expected]) => ["sibling", [n], expected]),
      ...[0n, 1n, 10n, 7n, 1000n].map((n) => ["pair_even", [n], n % 2n === 0n ? 1n : 0n]),
      ...[0n, 1n, 10n, 7n, 1000n].map((n) => ["pair_odd", [n], n % 2n === 1n ? 1n : 0n]),
      ...[[0n, 4n], [3n, 31n], [-1n, 1n]].map(([n, expected]) => ["mapped", [n], expected]),
      // Where a group is called directly, and where it is a function value that a call goes through.
      ...[0n, 5n, 12345n, -12n].map((n) => ["nested_string", [n], BigInt(n.toString().length)]),
      ...[0n, 5n, 12345n, -12n].map((n) => ["nested_record", [n], n + BigInt(n.toString().length)]),
      ...[0n, 5n, -3n].map((n) => ["nested_closure", [n], 1n + n]),
      ...[0n, 12345n, -7n].map((n) => ["group_in_closure", [n], 3n + 2n * n]),
      ...[0n, 1n, 45n, 1000n].map((n) => ["builder_continuation", [n], 2n * n + 1n]),
      ...[0n, 5n, 12345n].map((n) => ["group_in_loop", [n], 3n * BigInt(n.toString().length) + 6n]),
      ...[-5n, 0n, 5n, 12345n].map((n) => ["group_in_branch", [n], n > 0n ? 2n * (1n + BigInt(n.toString().length)) : 0n]),
      // A closure keeps the number that its capture had when it was made.
      ...[0n, 4n, -9n].map((n) => ["reassigned_direct", [n], n + 1n]),
      ...[0n, 4n, -9n].map((n) => ["reassigned_group", [n], n + 1n]),
      ...[5n, 4n].map((n) => ["reassigned_sorted", [n], n + 1n]),
      ...[0n, 4n, -9n].map((n) => ["reassigned_view", [n], n + 1n]),
      ...[0n, 4n, -9n].map((n) => ["reassigned_in_loop", [n], 3n * (n + 1n)]),
      ...[0n, 12345n, 54321n].map((n) => ["match_borrowed", [n], n === 12345n ? 1n : 2n]),
      ...[-1n, 0n, 1n, 12345n].map((n) => ["match_maybe", [n], n > 0n ? 1n : 2n]),
      ...[0n, 7n, -3n].map((n) => ["generic_earlier", [n], n]),
      // The members of a group in the body of a computation are bound together.
      ...[0n, 1n, 10n, 7n, 1000n].map((n) => ["task_group", [n], n % 2n === 0n ? 1n : 0n]),
      ...[0n, 1n, 10n, 7n, 1000n].map((n) => ["task_group_after_bind", [n], n % 2n === 0n ? 1n : 0n]),
      ...[[0n, 0n], [10n, 11n], [1000000n, 5888896n]].map(([n, expected]) => ["digit_sum", [n], expected]),
    ],
    inspect(ir) {
      const lifted = ir.split("\ndefine ").filter((body) => /^internal (?:fastcc )?\S+ @tz\.fn\.\$lambda\.\d+\(/.test(body));
      assert.ok(lifted.length >= 30, `the let rec functions are lifted: ${lifted.length}`);
      // A tail call jumps back: a parameter's phi has an incoming value from the back edge.
      const loops = lifted.filter((body) => /= phi [^\n]*\], \[/.test(body));
      assert.ok(loops.length >= 15, `tail calls of lifted functions are loops: ${loops.length}`);
      // A `let rec` function is called directly: no closure is built for the calls in its body. The
      // one loop that holds a closure is the group in `group_in_closure`, which calls an earlier
      // function through its function value.
      const closing = loops.filter((body) => body.includes("%tz.closure"));
      assert.ok(closing.length <= 1, `only a loop that calls a function value uses a closure: ${closing.length}`);
    },
  },
  parallel: {
    cases: [
      ...[0n, 1n, 4095n, 4096n, 4097n, 8192n].map((count) => ["parallel_init_sum", [count], count * (count + 1n) / 2n]),
      ...[4194303n, 4194304n, 4194305n].map((count) => ["parallel_large_length", [count], count]),
      ["parallel_slice", [], 19n], ["parallel_strings", [4097n], 20485n],
      ["parallel_copy_arrays", [4097n], 4097n * 4098n / 2n], ["parallel_copy_functions", [], 22n],
      ["parallel_callback_snapshots", [4097n], 8194n], ["parallel_float_special", [], 1n], ["parallel_order", [], 1203n],
      ["parallel_capture_order", [], 53n],
      ["parallel_wrapping", [], -16n],
      // explicit: the sum of index + 1, direct: of 2 * index, lengths: "hellohello" per word, total: the row [5].
      ...[0n, 1n, 4097n].map((n) => ["parallel_temporary_inputs", [n], n * (n + 1n) / 2n + n * (n - 1n) + 10n * n + 5n]),
    ],
    traps: [["parallel_large_length", [-1n]], ["parallel_trap", []]],
  },
  // TZ11: the cases of `parallel` in a program that uses the tzroutine runtime, where Parallel runs on its scheduler
  // (the same expected values), and Routine.scope, at one and at four Ps.
  parallel_scheduler: {
    nativeOnly: true,
    environments: [{ TSUZURI_MAXPROCS: "1" }, { TSUZURI_MAXPROCS: "4" }],
    cases: [
      ...[0n, 1n, 4095n, 4096n, 4097n, 8192n].map((count) => ["parallel_init_sum", [count], count * (count + 1n) / 2n]),
      ...[4194303n, 4194304n, 4194305n].map((count) => ["parallel_large_length", [count], count]),
      ["parallel_slice", [], 19n], ["parallel_strings", [4097n], 20485n],
      ["parallel_copy_arrays", [4097n], 4097n * 4098n / 2n], ["parallel_copy_functions", [], 22n],
      ["parallel_callback_snapshots", [4097n], 8194n], ["parallel_float_special", [], 1n], ["parallel_order", [], 1203n],
      ["parallel_capture_order", [], 53n],
      ["parallel_wrapping", [], -16n],
      // explicit: the sum of index + 1, direct: of 2 * index, lengths: "hellohello" per word, total: the row [5].
      ...[0n, 1n, 4097n].map((n) => ["parallel_temporary_inputs", [n], n * (n + 1n) / 2n + n * (n - 1n) + 10n * n + 5n]),
      ["scope_ring", [], 2143n],
      ["scope_shares_borrow", [], 1225130000n],
      ["scope_shares_an_atomic", [], 36n],
      ["scope_empty", [], 0n],
      // The for_each_chunk cases of mutable_slices, with its expected values.
      ...[[0n, 1n], [1n, 1n], [10n, 3n], [10000n, 4096n], [10000n, 1n], [5n, 100n]].map(([count, size]) => ["chunk_double", [count, size],
        Array.from({ length: Number(count) }, (_, index) => 2n * BigInt(index) + BigInt(index % 3)).reduce((sum, value) => sum + value, 0n)]),
      ...[[0n, 2n], [9n, 4n], [5000n, 333n]].map(([count, size]) => ["chunk_captured", [count, size], count * (count - 1n) / 2n + 10n * count * count]),
      ...[0n, 1n, 7n, 20n, 100n].map((count) => {
        const words = Array.from({ length: Number(count) }, (_, index) => String(count - BigInt(index)));
        const sorted = [];
        for (let start = 0; start < words.length; start += 7) sorted.push(...words.slice(start, start + 7).sort());
        return ["chunk_strings", [count], sorted.reduce((sum, word) => BigInt.asIntN(64, sum * 31n + BigInt(word.length)), 0n)];
      }),
      ...[[0n, 1n], [1n, 1n], [10n, 4n], [2049n, 1n], [4098n, 2n], [5000n, 1n], [5000n, 3n], [100n, 1000n]].map(([count, size]) =>
        ["chunk_dynamic", [count, size], count * (count - 1n) / 2n + count * (10n * count + size % 2n)]),
    ],
    traps: [["parallel_large_length", [-1n]], ["parallel_trap", []], ["chunk_size_zero", []]],
    inspect(ir) {
      for (const declaration of ["declare i32 @tsuzuri_tz_parallel(ptr, ptr, i64)", "declare i32 @tsuzuri_tz_scope_run(ptr, ptr, i64)"]) {
        assert.equal(ir.split("\n").filter((line) => line === declaration).length, 1, declaration);
      }
    },
  },
  debug_output: {
    cases: [["debug_answer", [], 42n], ["debug_owned", [0n], 0n], ["debug_owned", [1000n], 5000n]],
    traps: [["debug_display_trap", []]],
  },
  active_patterns: {
    cases: [
      ["active_option", [0], 43n], ["active_option", [1], -1n],
      ["active_owned", [0n], 0n], ["active_owned", [64n], 320n], ["active_owned", [10000n], 50000n],
      ["active_parity", [-1n], 1n], ["active_parity", [0n], 0n], ["active_parity", [1n], 1n], ["active_parity", [14n], 0n],
      ["active_repeated_case", [0], 0n], ["active_repeated_case", [1], 5n],
      ["active_multi_owned", [0n], 0n], ["active_multi_owned", [64n], 320n], ["active_multi_owned", [10000n], 50000n],
      ["active_order", [], 3231n], ["active_conservative", [], 2n], ["active_borrowed", [], 8n],
      ["active_row_replaced", [3n], 6n], ["active_row_element", [3n], 6n],
      ["active_first_replaced", [3n], 6n], ["active_row_moved", [3n], 6n],
    ],
    traps: [["active_trap", []]],
  },
  // D14: Text.f gives the values of the direct String.f and Utf8String.f calls. The cases of string_library, and the
  // cases below the loops that fill string_library, are the references.
  text_class: {
    cases: [
      ["literal_arguments", [], 22607n],
    ],
    traps: [["trap_repeat_negative", []], ["trap_repeat_negative_utf8", []]],
    inspect(ir) {
      // Instances are chosen at compile time: no dictionary, no vtable, and the Text instance methods are direct functions.
      assert.doesNotMatch(ir, /%tz\.hkt|dictionary|@tz\.dyn\./);
      for (const type of ["String", "Utf8String"]) {
        const methods = new Set([...ir.matchAll(new RegExp(`^define internal [^\\n]*@tz\\.fn\\.${type}\\.\\$instance\\.\\d+\\.(\\w+)\\(`, "gm"))].map((match) => match[1]));
        for (const method of ["length", "compare", "clone", "find", "rfind", "contains", "starts_with", "ends_with", "slice", "sub", "join", "concat", "split", "trim", "trim_start", "trim_end", "to_ascii_lower", "to_ascii_upper", "repeat", "replace"]) {
          // Typed-AST simplification may inline a small `$instance` wrapper directly to its target method.
          const direct = new RegExp(`call [^\\n]*@tz\\.fn\\.${type}\\.${method}\\(`).test(ir);
          assert.ok(methods.has(method) || direct, `${type} instance method ${method}`);
        }
      }
    },
  },
  // D14 Phase 2: Regex.*_text gives the values of the direct Regex.* and Regex.*_utf8 calls; the references are JavaScript RegExp.
  regex_text: {
    cases: [],
    traps: [],
  },
  string_library: {
    cases: [
      ["character_units", [], 55357n + 4n + 128512n + 13n + 5n + 4n],
      ["all_unit_transfer", [], 65536n * 65535n / 2n],
      ...[0n, 1n, -1n, -1n, -1n, 4n, -1n, 3n, -1n, 3n].map((expected, which) => ["validate_bytes", [which], expected]),
    ],
    traps: [["trap_decode_end", []], ["trap_decode_continuation", []], ["trap_repeat_negative", []], ["trap_repeat_overflow", []]],
  },
  // D09: the cases and their V8 or hand-written expectations come from tests/regex-cases.mjs, the V8 ones as committed in
  // tests/regex-v8.mjs (G38: recomputed and compared only by a Node with std's Unicode version).
  regex: {
    get cases() {
      assert.equal(readFileSync(regexCasesPath, "utf8"), regexCasesSource(), "run node tests/regex-cases.mjs --write");
      return (this.computed ??= regexCases(regexV8));
    },
    inspect(ir) {
      const matching = [...ir.matchAll(/^define internal [^\n]*@tz\.fn\.Regex\.(?:add_thread|search|copy_slots|in_class|holds|consumes)\([^\n]*\{([\s\S]*?)^\}/gm)];
      assert.equal(matching.length, 6);
      for (const [, body] of matching) assert.doesNotMatch(body, /@tz\.(?:alloc|realloc)\(/);
      assert.match(ir, /^@tz\.unicode\.table\.0 = internal unnamed_addr constant/m);
    },
  },
  // D09 Phase 2: the UCD conformance tests (tests/unicode-ucd.mjs) and V8 references from tests/unicode-cases.mjs, the
  // latter as committed in tests/unicode-v8.mjs (G38: recomputed and compared only by a Node with std's Unicode version).
  unicode: {
    get cases() {
      checkUnicodeData();
      return (this.computed ??= unicodeCases(unicodeData, unicodeV8));
    },
    inspect(ir) {
      assert.match(ir, /^@tz\.unicode\.table\.17 = internal unnamed_addr constant/m);
      assert.equal(ir.match(/^define internal i64 @tz\.unicode\.entry\(/gm).length, 1);
    },
  },
  chars: {
    cases: [
      ["all_code_units", [], 65536n], ["character_patterns", [], 42n], ["character_order", [], 1],
      ["parse_characters", [], 1], ["utf8_ascii", [], 1],
      ...[0, 0x7f, 0x80, 0x7ff, 0x800, 0xd7ff, 0xd800, 0xdfff, 0xe000, 0xffff, 0x10000, 0x10ffff, 0x110000, 0xffffffff].map((value) => ["scalar_roundtrip", [value], 1]),
    ],
    traps: [["trap_surrogate", []], ["trap_outside", []]],
    inspect(ir) { assert.match(ir, /switch i16/); assert.match(ir, /switch i32/); },
  },
  vec: {
    cases: [
      ["vec_push_sum", [0n], 0n], ["vec_push_sum", [1n], 0n], ["vec_push_sum", [4096n], 4096n * 4095n / 2n],
      ["vec_pop_order", [0n], 0n], ["vec_pop_order", [4n], 3210n],
      ["vec_growth", [], 408n], ["vec_set_swap", [], 4312n],
      ["vec_strings", [1024n], 5n], ["vec_clone", [], 16n],
      ["vec_get", [-1n], -1n], ["vec_get", [0n], 42n], ["vec_get", [1n], -1n],
      ["vec_capture", [], 44n], ["vec_empty_transfer", [], 0n], ["vec_nested", [], 42n],
    ],
    traps: [["vec_bounds", []], ["vec_negative_capacity", []], ["vec_negative_reserve", []], ["vec_overflow_reserve", []], ["vec_overflow_capacity", []], ["vec_negative_truncate", []]],
  },
  // C14: copies from a slice into a Vec without a temporary array (the empty Vec and slice, the growth of the capacity,
  // elements that need a clone), and the views of its elements.
  vec_views: {
    cases: [
      ...[[0n, 0n], [0n, 1n], [0n, 5n], [3n, 0n], [3n, 1n], [4n, 1n], [4n, 4n], [4n, 5n], [5n, 100n], [17n, 3n]].flatMap(([start, count]) => {
        const expected = weightedSum([...numbersFrom(0n, start), ...numbersFrom(1000n, count)]);
        return [
          ["extend_weighted", [start, count], expected],
          ["extend_capacity", [start, count], listAddRangeCapacity(start, count)],
          ["add_range_capacity", [start, count], listAddRangeCapacity(start, count) * 1000000000n + expected],
        ];
      }),
      ...[0n, 1n, 7n].map((count) => ["self_append", [count], weightedSum([...numbersFrom(1n, count), ...numbersFrom(1n, count)])]),
      ...[0n, 1n, 6n].map((count) => ["extend_nested", [count], (1n + count * (count + 1n)) * 1000n + count * (count + 1n) / 2n]),
      ["extend_arrays", [], 912n],
      ...[[0n, 0n, 0n], [0n, 0n, 2n], [3n, 0n, 2n], [3n, 1n, 2n], [3n, 3n, 2n], [3n, 3n, 0n], [4n, 2n, 9n]].map(([start, index, count]) =>
        ["insert_weighted", [start, index, count], weightedSum([...numbersFrom(0n, index), ...numbersFrom(1000n, count), ...numbersFrom(index, start - index)])]),
      ["insert_nested", [0n], 2314n], ["insert_nested", [1n], 1234n], ["insert_nested", [2n], 1423n],
      ["insert_outside", [0n], 5n], ["insert_outside", [3n], 5n],
      ...[0n, 1n, 10n].map((count) => ["slice_sum", [count], count * (count + 1n) / 2n + count * 1000000n]),
      ["slice_simd", [], 14n],
      ...[0n, 1n, 9n].map((count) => ["sort_view", [count], weightedSum([...numbersFrom(0n, count), 5000n])]),
      ["store_view", [], 7777n],
      ...[0n, 2n, 4n].map((index) => ["at_mut_update", [index], weightedSum(numbersFrom(1n, 5n).map((value, position) => BigInt(position) === index ? value * 100n : value))]),
      ["at_mut_frames", [0n], 0n], ["at_mut_frames", [3n], 300n], ["at_mut_frames", [5n], 307n], ["at_mut_frames", [6n], 31200n],
      ...[0n, 1n, 4n].map((count) => ["at_mut_nested", [count], 3000n + weightedSum([2n, ...numbersFrom(0n, count)])]),
      ["at_mut_outside", [0n], 1n], ["at_mut_outside", [2n], 3n],
    ],
    traps: [["insert_outside", [4n]], ["insert_outside", [-1n]], ["at_mut_outside", [3n]], ["at_mut_outside", [-1n]], ["at_mut_empty", []]],
  },
  // C16: Vec.extend_from_within against a JavaScript model of the elements and the capacity (Vec.push_mut doubles up to
  // the length it needs; a copy grows as Vec.extend_slice does: twice the capacity, 4 for none, or the new length when
  // that is more), and Bytes.push_* against the bytes of each word. A range outside the elements traps first.
  vec_extend_words: (() => {
    const pushRule = (capacity, required) => {
      if (required <= capacity) return capacity;
      let next = capacity === 0n ? 4n : capacity;
      while (next < required) next *= 2n;
      return next;
    };
    const growRule = (capacity, required) => {
      if (required <= capacity) return capacity;
      const next = capacity === 0n ? 4n : capacity * 2n;
      return next < required ? required : next;
    };
    const pushed = (capacity, length) => {
      let current = capacity;
      for (let size = 1n; size <= length; size++) current = pushRule(current, size);
      return current;
    };
    const numbers = (length) => numbersFrom(100n, length);
    const pattern = (length) => Array.from({ length: Number(length) }, (_, index) => (index * 37 + 11) % 256);
    const checksum = (bytes) => bytes.reduce((total, byte, index) => total + BigInt(index + 1) * BigInt(byte), 0n);
    const copied = (values, start, count) => [...values, ...values.slice(Number(start), Number(start + count))];
    const widths = [2n, 2n, 4n, 4n, 8n, 8n];
    // The bytes of the low bits of `value` as the word of the kind, little-endian for the even kinds.
    const word = (kind, value) => {
      const bytes = Array.from({ length: Number(widths[kind]) }, (_, index) => Number((BigInt.asUintN(64, value) >> BigInt(8 * index)) & 255n));
      return kind % 2 === 1 ? bytes.reverse() : bytes;
    };
    const pushedWords = (kind, start, count, value) =>
      [...pattern(start), ...Array.from({ length: Number(count) }, (_, index) => word(kind, value + BigInt(index) * 31n)).flat()];
    const wordCapacity = (kind, start, count, capacity) => {
      let current = pushed(capacity, start);
      for (let index = 1n; index <= count; index++) current = growRule(current, start + index * widths[kind]);
      return current;
    };
    const values = [0x0123456789abcdefn, -1n, 0n, BigInt.asIntN(64, 0x8000000000000001n), 0x7fn, -0x5a5a5a5a5a5a5a5bn];
    // Every range of `length` numbers in a Vec of no capacity, of exactly the length (every copy then grows it, which
    // ASan checks) and of room to spare.
    const ranges = [0n, 1n, 3n, 4n, 8n].flatMap((length) => [...new Set([0n, length, 16n])].flatMap((capacity) =>
      Array.from({ length: Number(length) + 1 }, (_, start) => Array.from({ length: Number(length) - start + 1 }, (_, count) =>
        [BigInt(start), BigInt(count), length, capacity])).flat()));
    const nested = (start, count, length) => {
      const rows = Array.from({ length: Number(length) }, (_, index) => Array.from({ length: index + 1 }, (_, inner) => BigInt(index * 10 + inner)));
      const all = [...rows, ...rows.slice(Number(start), Number(start + count)).map((row) => [...row])];
      if (count > 0n) all[Number(length)][0] = -1n;
      return all.reduce((total, row, index) => total + BigInt(index + 1) * row.reduce((sum, value) => sum + value, 0n), 0n);
    };
    const lz = (literals, distance, length) => {
      const out = pattern(literals);
      for (let index = 0n; index < length; index++) out.push(out[out.length - Number(distance)]);
      return checksum(out) * 1000n + BigInt(out.length);
    };
    const doubling = (length, rounds) => {
      let elements = Array.from({ length: Number(length) }, (_, index) => BigInt(index * 7 + 1));
      let capacity = length;
      for (let round = 0n; round < rounds; round++) {
        capacity = growRule(capacity, BigInt(elements.length * 2));
        elements = [...elements, ...elements];
      }
      return weightedSum(elements) * 1000n + capacity;
    };
    const wordShapes = [0, 1, 2, 3, 4, 5].flatMap((kind) => [0n, 1n, 2n, 3n, 5n, 7n].flatMap((start) => [1n, 3n].flatMap((count) => {
      const exact = start + count * widths[kind];
      return [exact, exact - 1n, 0n].map((capacity) => [kind, start, count, capacity]);
    })));
    return {
      trapKind: "index out of bounds",
      cases: [
        ...ranges.flatMap(([start, count, length, capacity]) => [
          ["within", [start, count, length, capacity], weightedSum(copied(numbers(length), start, count))],
          ["within_capacity", [start, count, length, capacity], growRule(pushed(capacity, length), length + count)],
        ]),
        ...[[0n, 3n], [1n, 0n], [1n, 1n], [1n, 5n], [3n, 4n], [5n, 6n]].map(([length, rounds]) => ["doubling", [length, rounds], doubling(length, rounds)]),
        ...[[0n, 0n, 0n], [0n, 1n, 1n], [0n, 0n, 4n], [0n, 1n, 4n], [1n, 2n, 4n], [0n, 4n, 4n], [3n, 1n, 4n], [4n, 0n, 4n]].map(([start, count, length]) =>
          ["within_nested", [start, count, length], nested(start, count, length)]),
        ...[[0n, 0n], [0n, 3n], [1n, 2n], [2n, 1n], [3n, 0n], [0n, 1n]].map(([start, count]) =>
          ["within_refs", [start, count], weightedSum(copied([3n, 5n, 7n], start, count))]),
        ...[1n, 2n, 3n, 7n, 8n, 16n].flatMap((distance) => [0n, 1n, 5n, 17n, 258n].map((length) => ["lz_expand", [16n, distance, length], lz(16n, distance, length)])),
        ["lz_expand", [1n, 1n, 300n], lz(1n, 1n, 300n)],
        ...wordShapes.flatMap(([kind, start, count, capacity], index) => {
          const value = values[index % values.length];
          return [
            ["push_words", [BigInt(kind), start, count, capacity, value], checksum(pushedWords(kind, start, count, value))],
            ["push_capacity", [BigInt(kind), start, count, capacity, value], wordCapacity(kind, start, count, capacity)],
          ];
        }),
        ...[0, 1, 2, 3, 4, 5].flatMap((kind) => [0n, 1n, 2n, 3n, 5n, 7n].map((start, index) => {
          const value = values[(kind + index) % values.length];
          return ["push_read", [BigInt(kind), start, value], BigInt.asIntN(64, BigInt.asUintN(Number(widths[kind]) * 8, value))];
        })),
        ...values.map((value) => ["push_mixed", [value],
          checksum([0xaa, ...[0, 1, 2, 3, 4, 5].flatMap((kind) => word(kind, value + BigInt(kind)))]) * 100n + 29n]),
      ],
      traps: [
        // Negative, past the length, a sum past the length, and the ends of i64 (the sum is never formed).
        ...[[-1n, 0n], [0n, -1n], [6n, 0n], [0n, 6n], [3n, 3n], [5n, 1n], [4n, 2n], [1n, max], [max, 1n], [min, 0n], [0n, min], [max, max]]
          .flatMap(([start, count]) => [["within", [start, count, 5n, 5n]], ["within", [start, count, 5n, 16n]]]),
        ...[[0n, 1n], [1n, 0n], [-1n, 1n], [-1n, 0n]].map(([start, count]) => ["within", [start, count, 0n, 0n]]),
        ["within_nested", [5n, 0n, 4n]], ["within_nested", [2n, 3n, 4n]],
        ["within_refs", [3n, 1n]], ["within_refs", [-1n, 1n]],
        // A match that reaches before the first byte.
        ["lz_expand", [16n, 17n, 1n]],
      ],
      inspect(ir) {
        // The copy checks its range before it grows the buffer, and takes both ends from the grown buffer; a push is one
        // comparison, then the word and the length, each stored once after the growth.
        const body = (header) => ir.split("\n}\n").find((text) => text.includes(header)) ?? "";
        const within = body("define internal i8 @tz.builtin.Vec.__extend_from_within.i64(");
        assert.ok(within.search(/icmp ule i64 %arg1, /) < within.indexOf("@tz.realloc("), "the range is checked first");
        assert.ok(within.indexOf("@tz.realloc(") < within.search(/getelementptr inbounds i64, ptr %v\d+, i64 %arg0/), "the source is in the grown buffer");
        assert.equal(within.match(/call void @llvm\.memcpy\./g)?.length, 1, "one memcpy");
        for (const name of ["u16_le", "u16_be", "u32_le", "u32_be", "u64_le", "u64_be"]) {
          const push = body(`define internal i8 @tz.builtin.Bytes.push_${name}(`);
          assert.equal(push.match(/store i(16|32|64) %(arg0|v\d+), ptr %v\d+, align 1/g)?.length, 1, name);
          assert.match(push, /getelementptr inbounds %tz\.vec, ptr %arg1, i32 0, i32 1\n\s+store i64 %v\d+, ptr %v\d+\n\s+ret i8 0/, name);
          assert.ok(push.indexOf("phi ptr") < push.search(/, align 1/), `${name}: the word goes into the grown buffer`);
        }
      },
    };
  })(),
  // PM05: a bounded live set in the WASM heap. A temporary that is freed above kept blocks must leave a hole that later rounds
  // reuse: the heap stays under 8 MiB (the 16 MiB heap was full after 100 rounds and failed after 3,000 when only the first
  // hole was looked at). 3600 rounds: 1800 * 299999 + 1800 * 37499 + 3600. The steady churn (a live set of 3 MB, blocks of up to
  // 64 KB replaced at random) runs after it in the same instance, whose largest request was 2.4 MB: it must not grow the heap to
  // its limit around the free blocks that merging leaves (16 MiB before the bound on the holes); its checksum is the independent
  // reference of benchmarks/heap, wrapped to i64.
  heap_churn: {
    wasmMemory: 8 * 1024 * 1024,
    cases: [
      ["churn", [3600n], 1800n * 299999n + 1800n * 37499n + 3600n],
      ["steady_churn", [100n, 10000n, 8000n, 42n], BigInt.asIntN(64, steadyChurnReference(100, 10000, 8000, 42n))],
      ["grouped", [3000n], 9000n],
    ],
  },
  array_bulk: {
    cases: [
      ["array_basics", [], 44n],
      ["borrowed_search", [], 16n],
      ["bulk_callbacks", [], 495n],
      ["bulk_empty", [], 1n],
      ["bulk_short_circuit", [], 1],
      ["bulk_list", [], 448n],
      ["sort_stable_owned", [], [0n, 2n, 4n, 1n, 3n, 5n].reduce((total, ordinal) => total * 10n + ordinal + 6n, 0n)],
      ["sort_float", [], 1],
      ["reductions", [], 1],
      ["first_duplicate", [], 1n],
      ["filtered", [], 135n],
      // List.foldr with a state aligned more strictly than the elements reads each element with
      // the list's node layout.
      ["foldr_union_state", [], (() => {
        const digits = [3n, 4n].reduce((total, value) => total * 10n + value, 0n);
        const lengths = [[1, 2], [3, 4, 5]].reduce((total, row) => total * 10n + BigInt(row.length), 0n);
        const joined = BigInt(["ab", "cde"].join("").length);
        const rendered = BigInt([3, 4].map(String).join(",").length) * 1000n + 2n;
        return digits * 1000000n + lengths * 10000n + joined * 100000000n + rendered;
      })()],
      ["list_to_seqr_aligned", [], [5n, 7n].reduce((total, value) => total * 10n + value, 0n) * 1000n
        + [5n, BigInt("x".length), 7n].reduce((total, value) => total * 10n + value, 0n)],
      ...[0, 1, 2, 3, 17, 128, 1024].map((count) => ["sort_numbers", [BigInt(count)],
        Array.from({ length: count }, (_, index) => BigInt((index * 13 + 7) % 19)).sort((left, right) => left < right ? -1 : left > right ? 1 : 0)
          .reduce((total, value, index) => total + BigInt(index + 1) * value, 0n)]),
    ],
    traps: [["trap_sub", []], ["trap_zip", []]],
  },
  // C13: Array.copy_within, fill and blit on elements that are copied as bytes (kinds 0 to 6) and on elements that
  // are cloned (7 to 9). The reference moves origin indices in JavaScript, copying the source range of copy_within
  // before writing (memmove), and keys each origin as tests/fixtures/array_copy/Main.tz does.
  array_copy: (() => {
    const key = (kind, origin) => {
      const o = BigInt(origin);
      const zero = o % 5n === 4n;
      switch (kind) {
        case 0: return zero ? 0n : o * 3n + 1n;
        case 1: return zero ? 0n : (o * 7n + 1n) % 256n;
        case 2: return zero ? 0n : BigInt.asUintN(32, o * 1000003n + 5n);
        // +0.0 keys 0, -0.0 keys 1 (its sign bit), x + 0.5 keys (2x + 1) * 2.
        case 3: return zero ? 0n : o % 5n === 3n ? 1n : (2n * o + 1n) * 2n;
        case 4: return o % 3n === 0n ? 1n : 0n;
        case 5: return (o % 5n) * 1000n + o * 11n;
        case 6: return zero ? 0n : o * 1000n + o + 1n;
        case 7: return o * 100n + o % 3n + 1n;
        case 8: return o * 10n + o % 2n + 1n;
        default: return o * 5n;
      }
    };
    const checksum = (kind, origins) => origins.reduce((total, origin, index) => total + BigInt(index + 1) * key(kind, origin), 0n);
    const range = (length, from = 0) => Array.from({ length }, (_, index) => from + index);
    const within = (kind, length, source, target, count) => {
      const values = range(length);
      const copied = values.slice(source, source + count);
      copied.forEach((origin, offset) => { values[target + offset] = origin; });
      return checksum(kind, values);
    };
    const filled = (kind, length, start, count, origin) => {
      const values = range(length);
      for (let offset = 0; offset < count; offset++) values[start + offset] = origin;
      return checksum(kind, values);
    };
    const blitted = (kind, sourceLength, targetLength, source, target, count) => {
      const from = range(sourceLength, 100);
      const values = range(targetLength);
      for (let offset = 0; offset < count; offset++) values[target + offset] = from[source + offset];
      return checksum(kind, values);
    };
    const inSlices = (kind) => {
      const values = range(12);
      const view = values.slice(3, 10);
      view.slice(0, 5).forEach((origin, offset) => { values[3 + 2 + offset] = origin; });
      values[7] = 500;
      values[8] = 500;
      [201, 202, 203].forEach((origin, offset) => { values[offset] = origin; });
      return checksum(kind, values);
    };
    const kinds = range(10);
    const big = (values) => values.map(BigInt);
    // Empty arrays and ranges, whole arrays, the same position, overlaps in both directions, disjoint ranges, and
    // ranges longer than a vector register.
    const withinShapes = [[0, 0, 0, 0], [8, 0, 0, 8], [8, 3, 3, 4], [8, 0, 1, 7], [8, 1, 0, 7], [8, 2, 4, 4], [8, 4, 2, 4],
      [8, 2, 5, 3], [8, 5, 1, 3], [8, 0, 8, 0], [8, 8, 0, 0], [64, 0, 1, 63], [64, 1, 0, 63], [64, 7, 3, 50], [64, 3, 7, 50]];
    // Origins 1000 (a value), 1004 (zero: the bytes are cleared) and 1003 (-0.0 for f64, stored as it is).
    const fillShapes = [[0, 0, 0], [8, 0, 8], [8, 2, 3], [8, 8, 0], [8, 0, 0], [33, 1, 31], [64, 0, 64]];
    const blitShapes = [[0, 0, 0, 0, 0], [5, 8, 0, 0, 5], [5, 8, 1, 3, 4], [5, 8, 0, 3, 5], [5, 8, 5, 8, 0], [8, 8, 0, 0, 8],
      [40, 50, 3, 7, 37]];
    const max = (1n << 63n) - 1n;
    return {
      trapKind: "index out of bounds",
      cases: [
        ...kinds.flatMap((kind) => withinShapes.map((shape) => ["within", big([kind, ...shape]), within(kind, ...shape)])),
        ...kinds.flatMap((kind) => fillShapes.flatMap((shape) => [1000, 1004, 1003].map((origin) =>
          ["filled", big([kind, ...shape, origin]), filled(kind, ...shape, origin)]))),
        ...kinds.flatMap((kind) => blitShapes.map((shape) => ["blitted", big([kind, ...shape]), blitted(kind, ...shape)])),
        ...kinds.map((kind) => ["in_slices", [BigInt(kind)], inSlices(kind)]),
        // [a, b, c, a]: copy_within 0 1 3 gives [a, a, b, c], copy_within 2 0 2 [b, c, b, c], fill b at 3 [b, c, b, b],
        // and blit c to 1 leaves [b, c, b, b].
        ["references", [10n], 11n * 1000n + 12n * 100n + 11n * 10n + 11n],
      ],
      // copy_within checks its ranges itself (an index out of bounds); fill and blit keep the assertions that they had
      // before C13. Each traps before an element changes, for elements copied as bytes (0) and cloned (7, 9).
      traps: [
        ...[0n, 7n, 9n].flatMap((kind) => [
          ["within", [kind, 8n, 0n, 0n, 9n]],
          ["within", [kind, 8n, -1n, 0n, 1n]],
          ["within", [kind, 8n, 0n, -1n, 1n]],
          ["within", [kind, 8n, 0n, 0n, -1n]],
          ["within", [kind, 8n, 8n, 0n, 1n]],
          ["within", [kind, 8n, 0n, 8n, 1n]],
          ["within", [kind, 8n, 6n, 0n, 3n]],
          ["within", [kind, 8n, max, 0n, 2n]],
          ["within", [kind, 8n, 0n, max, 2n]],
          ["within", [kind, 8n, 1n, 0n, max]],
          ["within", [kind, 0n, 0n, 0n, 1n]],
          ["filled", [kind, 8n, 7n, 2n, 1000n], "assertion failed"],
          ["filled", [kind, 8n, -1n, 1n, 1000n], "assertion failed"],
          ["filled", [kind, 8n, 0n, -1n, 1000n], "assertion failed"],
          ["filled", [kind, 8n, 9n, 0n, 1000n], "assertion failed"],
          ["filled", [kind, 8n, max, 2n, 1000n], "assertion failed"],
          ["blitted", [kind, 5n, 8n, 3n, 0n, 3n], "assertion failed"],
          ["blitted", [kind, 5n, 8n, 0n, 6n, 3n], "assertion failed"],
          ["blitted", [kind, 5n, 8n, -1n, 0n, 1n], "assertion failed"],
          ["blitted", [kind, 5n, 8n, 0n, -1n, 1n], "assertion failed"],
          ["blitted", [kind, 5n, 8n, 0n, 0n, -1n], "assertion failed"],
          ["blitted", [kind, 5n, 8n, max, 0n, 2n], "assertion failed"],
        ]),
      ],
      inspect(ir) {
        const body = (name) => ir.split("\n}\n").find((text) => text.includes(`define internal i1 @tz.builtin.Array.${name}(`)) ?? "";
        // Plain elements move as bytes; i8 fills with its own byte, the wider numbers clear zero with memset.
        assert.match(body("__copy_within.i64"), /call void @llvm\.memmove\.p0\.p0\.i64\(/);
        assert.match(body("__blit.f64"), /call void @llvm\.memcpy\.p0\.p0\.i64\(/);
        assert.match(body("__fill.i8u"), /call void @llvm\.memset\.p0\.i64\(ptr %v\d+, i8 %v\d+, i64 %arg1, i1 false\)/);
        assert.match(body("__fill.f64"), /bitcast double %v\d+ to i64[\s\S]*call void @llvm\.memset\.p0\.i64\(ptr %v\d+, i8 0,/);
        // A boolean, a record and an i128 are stored in a loop (only zero clears an i128).
        assert.doesNotMatch(body("__fill.bool"), /llvm\.memset/);
        // Elements that own memory or hold a loan decline: the std loop clones them.
        for (const name of ["__copy_within.array$Li64$R", "__fill.array$Li64$R", "__blit.array$Li64$R"]) {
          const text = body(name);
          assert.match(text, /ret i1 false/, name);
          assert.doesNotMatch(text, /llvm\.mem/, name);
        }
      },
    };
  })(),
  // PR12: copies of arrays (a slice's deref, Array.copy, Array.sub, Array.append, Array.concat, Vec.clone) on elements
  // that are copied as bytes (kinds 0 to 6) and cloned (7 to 9), keyed as in array_copy; and the structural comparisons
  // of slices that start at index 1, on element types that compare as bytes natively (==/!= of integers and
  // characters, the order of ubyte) and on those that keep the element loop (floats with NaN and -0.0, signed and wider
  // integers in order, bool, a tuple with padding). The reference compares in JavaScript, element by element.
  array_bytes: (() => {
    const key = (kind, origin) => {
      const o = BigInt(origin);
      const zero = o % 5n === 4n;
      switch (kind) {
        case 0: return zero ? 0n : o * 3n + 1n;
        case 1: return zero ? 0n : (o * 7n + 1n) % 256n;
        case 2: return zero ? 0n : BigInt.asUintN(32, o * 1000003n + 5n);
        case 3: return zero ? 0n : o % 5n === 3n ? 1n : (2n * o + 1n) * 2n;
        case 4: return o % 3n === 0n ? 1n : 0n;
        case 5: return (o % 5n) * 1000n + o * 11n;
        case 6: return zero ? 0n : o * 1000n + o + 1n;
        case 7: return o * 100n + o % 3n + 1n;
        case 8: return o * 10n + o % 2n + 1n;
        default: return o * 5n;
      }
    };
    const range = (length, from = 0) => Array.from({ length }, (_, index) => from + index);
    const checksum = (kind, origins) =>
      origins.reduce((total, origin, index) => total + BigInt(index + 1) * key(kind, origin), BigInt(origins.length) * 1000000n);
    const sliced = (kind, length, start, count) =>
      checksum(kind, range(count, start)) + checksum(kind, range(length)) * 7n;
    const appended = (kind, left, right) => checksum(kind, [...range(left), ...range(right, 100)]);
    const concatenated = (kind, a, b, c) => checksum(kind, [...range(a), ...range(b, 100), ...range(c, 200)]);
    // The element of a code, as tests/fixtures/array_bytes/Main.tz makes it: kinds 0 ubyte, 1 i8, 2 i32, 3 i64, 4 f64
    // (1000001 is NaN, 1000002 is -0.0), 5 char, 6 utf8char, 7 bool, 8 (i8 * i64), 9 i128, 10 i16u.
    const element = (kind, code) => {
      const c = BigInt(code);
      switch (kind) {
        case 0: return BigInt.asUintN(8, c);
        case 1: return BigInt.asIntN(8, c);
        case 2: return BigInt.asIntN(32, c);
        case 3: case 6: return c;
        case 4: return c === 1000001n ? NaN : c === 1000002n ? -0 : Number(c);
        case 5: case 10: return BigInt.asUintN(16, c);
        case 7: return c % 2n !== 0n;
        case 8: return [BigInt.asIntN(8, c), c / 256n];
        default: return c * (1n << 64n) + c;
      }
    };
    const less = (a, b) => a < b;
    const operators = { lt: less, le: (a, b) => a <= b, gt: (a, b) => a > b, ge: (a, b) => a >= b };
    const equal = (kind, a, b) => kind === 8 ? a[0] === b[0] && a[1] === b[1] : a === b;
    // A tuple compares its fields in order: the first that differs decides, and equal fields leave le and ge true.
    const order = (kind, name, a, b) => {
      if (kind !== 8) return operators[name](a, b);
      for (const field of [0, 1]) if (a[field] !== b[field]) return operators[name](a[field], b[field]);
      return name === "le" || name === "ge";
    };
    const arrays = (kind, name, left, right) => {
      if (name === "eq" || name === "ne") {
        const same = left.length === right.length && left.every((value, index) => equal(kind, value, right[index]));
        return name === "eq" ? same : !same;
      }
      for (let index = 0; index < Math.min(left.length, right.length); index++) {
        if (!equal(kind, left[index], right[index])) return order(kind, name, left[index], right[index]);
      }
      return operators[name](left.length, right.length);
    };
    const compared = (kind, leftLength, rightLength, position, leftCode, rightCode) => {
      const side = (length, code) => range(length).map((index) => element(kind, index === position ? code : index + 11));
      const left = side(leftLength, leftCode);
      const right = side(rightLength, rightCode);
      const bit = (name, value) => (arrays(kind, name, left, right) ? value : 0n);
      const equality = bit("eq", 1n) + bit("ne", 2n) + bit("eq", 64n);
      return kind === 7 ? equality : equality + bit("lt", 4n) + bit("le", 8n) + bit("gt", 16n) + bit("ge", 32n) + bit("lt", 128n);
    };
    const kinds = range(10);
    const big = (values) => values.map(BigInt);
    // Empty slices and arrays, a slice at an offset, the whole array, and lengths past a vector register.
    const sliceShapes = [[0, 0, 0], [8, 0, 0], [8, 8, 0], [8, 0, 8], [8, 3, 4], [8, 7, 1], [64, 1, 63], [300, 17, 250]];
    const appendShapes = [[0, 0], [0, 5], [5, 0], [1, 1], [3, 5], [64, 33], [300, 257]];
    const concatShapes = [[0, 0, 0], [0, 3, 0], [3, 0, 4], [1, 1, 1], [40, 0, 70], [5, 300, 9]];
    // Codes whose bytes order unlike their values: 127 and 128 (signed bytes), 1 and 256 (little-endian words), -1 and
    // 0, 255 and 0, NaN against NaN, and -0.0 against 0.0. Each pair is tried in both orders.
    const pairs = {
      0: [[127, 128], [0, 255], [1, 2]],
      1: [[127, 128], [255, 0], [1, 2]],
      2: [[1, 256], [-1, 0], [65536, 255]],
      3: [[1, 256], [-1, 0], [4294967296, 1]],
      4: [[1000001, 1000001], [1000002, 0], [1, 2], [1000001, 3]],
      5: [[1, 256], [55296, 65], [255, 0]],
      6: [[1, 256], [1114111, 65], [65536, 255]],
      7: [[1, 0], [3, 1]],
      8: [[5, 261], [127, 128], [1, 2]],
      9: [[1, 256], [-1, 0], [1, 2]],
      10: [[1, 256], [65535, 0], [255, 256]],
    };
    const compareCases = () => range(11).flatMap((kind) => [
      // Empty against empty and non-empty, equal prefixes of other lengths, and equal arrays short and long.
      ...[[0, 0], [0, 3], [3, 0], [3, 5], [5, 3], [4, 4], [100, 100], [4097, 4097], [4096, 4097]].map(([left, right]) =>
        ["compared", big([kind, left, right, -1, 0, 0]), compared(kind, left, right, -1, 0, 0)]),
      // The first difference at the start, the middle and the end, of short and long slices, and past the shorter one.
      ...pairs[kind].flatMap(([low, high]) => [[low, high], [high, low]]).flatMap(([leftCode, rightCode]) =>
        [[1, 1, 0], [9, 9, 0], [9, 9, 4], [9, 9, 8], [4096, 4096, 0], [4096, 4096, 2048], [4096, 4096, 4095], [9, 5, 7], [5, 9, 7], [9, 8, 7]]
          .map(([left, right, position]) =>
            ["compared", big([kind, left, right, position, leftCode, rightCode]), compared(kind, left, right, position, leftCode, rightCode)])),
    ]);
    const max = (1n << 63n) - 1n;
    return {
      // The comparisons build up to 2 x 4,097 elements per case: computed only when the suite runs.
      get cases() {
        return (this.computed ??= [
          ...kinds.flatMap((kind) => sliceShapes.map((shape) => ["sliced", big([kind, ...shape]), sliced(kind, ...shape)])),
          ...[0, 1, 7, 9].flatMap((kind) => [[8, 3, 4], [8, 0, 0], [8, 8, 0]].map((shape) =>
            ["subbed", big([kind, ...shape]), checksum(kind, range(shape[2], shape[1]))])),
          ...kinds.flatMap((kind) => appendShapes.map((shape) => ["appended", big([kind, ...shape]), appended(kind, ...shape)])),
          ...kinds.flatMap((kind) => concatShapes.map((shape) => ["concatenated", big([kind, ...shape]), concatenated(kind, ...shape)])),
          ...[0, 1, 3, 5, 7, 9].flatMap((kind) => [0, 1, 70].map((length) =>
            ["vec_cloned", big([kind, length]), checksum(kind, range(length))])),
          ...compareCases(),
        ]);
      },
      // Array.sub keeps its assertion, before any allocation, for elements copied as bytes (1) and cloned (7).
      traps: [1n, 7n].flatMap((kind) => [
        ["subbed", [kind, 8n, 7n, 2n]],
        ["subbed", [kind, 8n, -1n, 1n]],
        ["subbed", [kind, 8n, 0n, -1n]],
        ["subbed", [kind, 8n, max, 2n]],
      ]),
      trapKind: "assertion failed",
      inspect(ir) {
        // memcmp is declared once and called by the comparisons that read bytes; the copies use llvm.memcpy.
        assert.equal(ir.match(/^declare i32 @memcmp\(ptr, ptr, i64\)$/gm)?.length, 1);
        assert.match(ir, /call i32 @memcmp\(ptr %v\d+, ptr %v\d+, i64 %v\d+\)/);
        const append = ir.split("\n}\n").find((text) => text.includes("define internal %tz.array @tz.builtin.Array.__append.i8u(")) ?? "";
        assert.equal(append.match(/call void @llvm\.memcpy\.p0\.p0\.i64\(/g)?.length, 2, append);
        const rows = ir.split("\n}\n").find((text) => text.includes("define internal %tz.array @tz.builtin.Array.__append.array$Li64$R(")) ?? "";
        // Arrays of arrays clone each row (whose numbers move with memcpy); no memcpy copies the row headers.
        assert.match(rows, /load %tz\.array, ptr %v\d+/);
        assert.doesNotMatch(rows, /mul i64 %v\d+, ptrtoint \(ptr getelementptr \(%tz\.array, ptr null, i32 1\) to i64\)/);
      },
    };
  })(),
  consuming_update: {
    cases: [
      ["update_numbers", [4n, 2n, 42n], 46n],
      ["update_numbers", [1n, 0n, -1n], -1n],
      ["update_snapshot", [], 1131n],
      ["update_callback", [], 13n],
      ["update_owned", [0n], 11n],
      ["update_owned", [4096n], 10n],
      ["update_partial", [], 45n],
      ["update_captured", [], 45n],
      ["update_list", [], 13n],
      ["update_list_snapshot", [], 123n],
      ["swap_same", [], 13n],
    ],
    traps: [["trap_update_index", []], ["trap_swap_index", []], ["trap_empty_tail", []]],
  },
  explicit_copy: {
    cases: [
      ["explicit_copy", [], 14n],
      ...[0n, 1n, 10000n].flatMap((count) => [
        ["copy_sum", [count], count * (count - 1n)],
        ["list_copy", [count], 2n * count * (count - 1n) + count],
      ]),
      ...[0n, 1n, 100n].map((count) => ["nested_copy", [count], count * (count - 1n) / 2n + count]),
    ],
  },
  last_use: {
    // Independent JavaScript references for tests/fixtures/last_use/Main.tz (A17). A result does not
    // depend on whether a read copies or moves; A17 changes the allocation counts, which
    // primitives.mjs checks, and these cases keep the results fixed.
    cases: (() => {
      const checksum = (xs) => xs[0] + xs[1] * 10n + xs[2] * 100n + xs[3] * 1000n;
      const range = (n) => Array.from({ length: Number(n) }, (_, i) => BigInt(i));
      const selfUpdate = (n) => {
        const xs = [1n, 1n, 1n, 1n];
        for (const i of range(n)) xs[Number(i % 4n)] = i * 3n;
        return checksum(xs);
      };
      const recursive = (n) => {
        const xs = [2n, 2n, 2n, 2n];
        for (const i of range(n)) xs[Number(i % 4n)] = i * 5n;
        return checksum(xs);
      };
      const later = (n) => {
        const xs = [1n, 2n, 3n, 4n];
        for (const i of range(n)) xs[Number(i % 4n)] = xs[Number((i + 1n) % 4n)] + i;
        return checksum(xs);
      };
      const consed = (n) => range(n).reverse().reduce((acc, x) => acc * 3n + x, 0n);
      const loops = [1n, 3n, 4n, 7n, 10n, 25n];
      const values = [0n, 1n, 4n, 5n, 150n, -1n];
      return [
        ...loops.flatMap((n) => [
          ["self_update_loop", [n], selfUpdate(n)],
          ["recursive_accumulate", [n], recursive(n)],
          ["loop_invariant", [n], n * (n - 1n) / 2n + 2n * n],
          ["later_argument_reads_it", [n], later(n)],
          ["earlier_argument_reads_it", [n], later(n)],
          ["break_keeps_live", [n], 2n + range(n < 3n ? n : 3n).reduce((acc, i) => acc + i + 10n, 0n)],
          ["list_cons_loop", [n], consed(n)],
        ]),
        ...values.flatMap((n) => [
          ["branch_last_reads", [n], n % 2n === 0n ? 700n + (n + 1n) * 10n + n + 2n : n * 100n + 90n + n + 2n],
          ["build_from_locals", [n], n + (n + 1n) * 10n + n * 1000n + 40000n],
          ["read_after_read", [n], n * 1000n + 99n],
          ["borrow_alias", [n], n * 100n + 9n],
          ["closure_then_use", [n], n + 1000n],
          ["scrutinee_temp", [n], n >= 0n ? 321n * n : 8n],
          ["scrutinee_local_last", [n], n >= 0n ? 5n * n + 2n : 0n],
          ["scrutinee_local_used_after", [n], n >= 0n ? (2n * n + 1n) * 100n + 3n * n + 1n : 0n],
          ["guard_falls_through", [n], n < 0n ? 8n : n > 100n ? 1000n + n : 321n * n],
          ["as_pattern_overlap", [n], n >= 0n ? 31n * n : 8n],
          ["tuple_scrutinee", [n], n >= 0n ? 22n * n + 20n : 0n],
          ["stack_scrutinee", [n], n + 4n],
          ["recursive_scrutinee", [n], 2n * n + 2n],
          ["guard_reads_subject", [n], n >= 0n ? 4n * n + 2n : 0n],
          ["borrow_call_move", [n], 77n + (n + 1n) * 10n + 400n],
          ["slice_write_move", [n], 55n + (n + 2n) * 10n],
          ["borrow_then_consume", [n], n + 9n],
          ["window_borrow_move", [n], n + 420n + (n + 3n) * 100n],
          ["stash_owned_record", [n], n * 100n + 9n],
          ["lend_owned_record", [n], n * 100n + 49n],
          ["stash_slice", [n], n * 100n + 9n],
          ["compound_assign_move", [n], (n + 50n) + (n + 2n) * 10n],
        ]),
        ["moved", [3n], 6n],
        ["replaced", [3n], 6n],
        ["first_column", [4n], 60n],
        ["work_list", [5n], 15n],
        ["map_value", [5n], 15n],
        ["iterated", [5n], 15n],
        ["large", [5n], 25n],
      ];
    })(),
    inspect(ir) {
      for (const name of ["self_update_loop", "recursive_accumulate", "branch_last_reads", "borrow_call_move", "slice_write_move", "make_acc_updated"]) {
        const body = ir.split("\n\n").find(block => block.startsWith("define ") && block.split("\n")[0].includes(`@tz.fn.Main.${name}(`));
        assert.ok(body, name);
        assert.equal((body.match(/call (?:nonnull )?ptr @tz\.alloc/g) ?? []).length, 1, name);
      }
    },
  },
  slices: {
    cases: [
      ["slice_sum", [0n, 0n, 0n], 0n],
      ["slice_sum", [10n, 0n, 10n], 45n],
      ["slice_sum", [10n, 3n, 7n], 18n],
      ["slice_sum", [10n, 10n, 10n], 0n],
      ["slice_nested", [], 230n],
      ["slice_string_refs", [], 13n],
      ["slice_copy_owned", [], 23n],
      ["slice_closures", [], 35n],
      ["slice_aggregates", [], 6n],
      ["slice_reborrow", [], 4n],
      ["slice_borrowed_match", [], 8n],
      // A44: alloc_ok=1 (100000) + zero_borrowed=6 + r1=20 + r2=1 + r3=77 + r4=303 + e1=2409 + e2=2429 + mut_ok=50 = 105295.
      ["a44_patterns_and_zero_alloc", [], 105295n],
    ],
    traps: [["trap_slice_start", []], ["trap_slice_end", []], ["trap_slice_order", []], ["trap_slice_index", []]],
    inspect(ir) {
      assert.match(ir, /@tz\.fn\.Main\.sum\(%tz\.array/);
      assert.match(ir, /icmp ule i64/);
    },
  },
  mutable_slices: {
    cases: [
      // [1, 2, 3, 4]: the tail becomes [20, 40, 3] (sum 63) and values [1, 20, 40, 3].
      ["write_swap", [], 63n * 10000n + 1000n + 20n + 40n + 3n],
      ["negate", [], -[3n, -1n, 4n, 1n, 5n].reduce((sum, value) => sum + value, 0n)],
      ...[0n, 1n, 2n, 7n, 1000n].map((count) => ["negate_sized", [count], -(count * (count + 1n) / 2n)]),
      ["alternating", [], 10n + 2n * 20n + 3n * 30n + 4n * 40n],
      ["copy_snapshot", [], 1n * 10n + 9n],
      // ["xyz", "c", "b"]: lengths 3 + 1 + 1, and the owner sees the swap.
      ["strings_drop", [], 5n + 100n],
      ...[0n, 1n, 12n, 1000n].map((count) => ["heap_strings", [count],
        Array.from({ length: Number(count) }, (_, index) => BigInt(String(index * 10).length)).reduce((sum, length) => sum + length, 0n)]),
      // [[7, 8, 9], [3]] swapped to [[3], [7, 8, 9]].
      ["nested_frames", [], 1n * 100n + 3n * 10n + 9n],
      ["convert", [], 5n * 7n],
      ...[0n, 5n, 100n].map((count) => ["convert_owner", [count], 3n * count]),
      ["gb32_show_refs", [0n], 82n],
      ["gb32_show_refs", [1n], 84n],
      // [1, 2, 3, 4, 5, 6] becomes [1, 20, 30, 40, 5, 6]; outer[2..] starts at 40.
      ["views_of_views", [], 40n * 1000n + 20n * 10n + 40n],
      ["sort_sizes", [], 9n],
      // A stable sort keeps +0, -0, -0, +0 in input order: positive at bits 0, 3, and 4.
      ["sort_signed_zero", [], 1n + 8n + 16n],
      ["sort_strings", [], ["pear", "fig", "apple", "kiwi", "banana", "fig"].sort()
        .reduce((sum, word) => sum * 10n + BigInt(word.length), 0n)],
      // An exclusive borrow field holds texts[1..]; position 1 replaces "c" with "longer".
      ["record_cursor", [], 1n * 100n + 1n * 10n + 6n],
      // Each element i becomes 2i + i % 3, whatever chunk it lands in.
      ...[[0n, 1n], [1n, 1n], [10n, 3n], [10000n, 4096n], [10000n, 1n], [5n, 100n]].map(([count, size]) => ["parallel_double", [count, size],
        Array.from({ length: Number(count) }, (_, index) => 2n * BigInt(index) + BigInt(index % 3)).reduce((sum, value) => sum + value, 0n)]),
      ...[[0n, 2n], [9n, 4n], [5000n, 333n]].map(([count, size]) => ["parallel_captured", [count, size], count * (count - 1n) / 2n + 10n * count * count]),
      ...[0n, 1n, 7n, 20n, 100n].map((count) => {
        const words = Array.from({ length: Number(count) }, (_, index) => String(count - BigInt(index)));
        const sorted = [];
        for (let start = 0; start < words.length; start += 7) sorted.push(...words.slice(start, start + 7).sort());
        return ["parallel_strings", [count], sorted.reduce((sum, word) => BigInt.asIntN(64, sum * 31n + BigInt(word.length)), 0n)];
      }),
      // Element i becomes i + 10 * count (+ 1 for an odd size). More than 1,024 chunks share the
      // 1,024 jobs, unevenly for 2,049 and 5,000 chunks.
      ...[[0n, 1n], [1n, 1n], [10n, 4n], [2049n, 1n], [4098n, 2n], [5000n, 1n], [5000n, 3n], [100n, 1000n]].map(([count, size]) =>
        ["parallel_dynamic", [count, size], count * (count - 1n) / 2n + count * (10n * count + size % 2n)]),
      // refs [b, c, c] = [2, 3, 3], pick_second gives 7, texts ["ab", "cde", "cde"].
      ["reference_writes", [], 2n * 100000n + 3n * 10000n + 3n * 1000n + 7n * 100n + 2n * 10n + 3n],
      // put 9, then base + 5 = 105, then [2, 2] from the last element; others [4, 4]; refs [q]; numbers [5].
      ["generic_writes", [], 9n * 10000000n + 105n * 10000n + 2n * 1000n + 4n * 100n + 2n * 10n + 5n],
      // write 20; fill base twice = 2000; copy [7, 8, 9, 6] gives 7 * 10 + 6; map + 1 gives 8 * 10 + 7; cells[1] = b.
      ["matrix_writes", [], 20n * 1000000000n + 2000n * 100000n + 76n * 1000n + 87n * 10n + 2n],
      // A51: alloc_delta=0, conns[0].state=1, conns[0].rbuf[0]=11, conns[1].state=16, conns[2].rbuf[1]=44, fixed[0]=101, fixed[2]=203.
      ["a51_conn_slab_zero_alloc", [], 1n * 10000n + 11n * 100n + 16n * 10n + 44n + 101n + 203n],
      // A51: words=["replaced!" (9), "beta" (4), "end" (3)], fixed_words[1]="second" (6), nested[0][3]=12.
      ["a51_literal_frames_relocate", [], 9n * 1000n + 4n * 100n + 3n * 10n + 6n + 12n],
    ],
    traps: [
      ["trap_write_index", []], ["trap_split_past", []], ["trap_split_negative", []],
      ["trap_swap_index", []], ["trap_slice_order", []], ["trap_chunk_size", []],
      ["trap_at_mut_negative", []], ["trap_at_mut_past", []], ["trap_elem_borrow_oob", []],
    ],
    inspect(ir) {
      assert.match(ir, /@tz\.fn\.Main\.fill\(%tz\.array/);
      assert.match(ir, /icmp ult i64/);
      // parallel_dynamic takes the path that copies the callback for each job.
      assert.match(ir, /getelementptr inbounds %tz\.closure, ptr %[\w.]+, i64 %chunk/);
    },
  },
  // F17: the cache hints change no result and never trap, whatever the index. Each value is the program's
  // result without the hints, worked out by hand (and by the walk below for the hash table).
  prefetch: {
    cases: [
      // hinted 4 + 3 = 7, peek 4, values[1] 20, table[0] 1.
      ...[0n, 2n, 3n, 4n, 1000n, -1n, -(1n << 62n), (1n << 63n) - 1n, -(1n << 63n)].flatMap((index) => [
        ["probe", [index], 700n + 40n + 20n - 1n],
        ["empty", [index], 5n],
        // 3 + 9 + 2 + 2 + 2 + 6 + 1.
        ["elements", [index], 25n],
      ]),
      ...[[0n, 5n], [4n, 100n], [10n, 0n], [16n, 10000n]].map(([bits, steps]) => {
        const mask = (1n << bits) - 1n;
        const table = Array.from({ length: Number(mask + 1n) }, (_, position) => BigInt(position) * 7n % 1000n);
        let state = 12345n, sum = 0n;
        for (let step = 0n; step < steps; step++) {
          const slot = Number(state & mask);
          state = BigInt.asIntN(64, state * 6364136223846793005n + 1442695040888963407n);
          sum = BigInt.asIntN(64, sum + table[slot]);
          table[slot] += 1n;
        }
        return ["walk", [bits, steps], sum];
      }),
    ],
    inspect(ir) {
      // Natively, an in-bounds index reaches the intrinsic with locality 3 on the data cache.
      assert.match(ir, /icmp ult i64 %arg0, %v\d+/);
      assert.match(ir, /call void @llvm\.prefetch\.p0\(ptr %v\d+, i32 0, i32 3, i32 1\)/);
      assert.match(ir, /call void @llvm\.prefetch\.p0\(ptr %v\d+, i32 1, i32 3, i32 1\)/);
    },
  },
  // A31: the safe programs of the baseline stay accepted with these values (computed by hand from the programs).
  in_place_writes: {
    cases: [
      // [a] becomes [b].
      ["set_reference", [], 2n],
      // [a, b]: fill index 0 with c, then set index 1 to c, so 3 + 3.
      ["fill_and_pipe_references", [], 6n],
      ["pick_second", [], 7n],
      // a[0] becomes 9, then base = 5; refs[0] becomes q = 2.
      ["generic_put", [], 5n + 2n],
      ["region_put", [], 4n],
      ["reference_put", [], 2n],
      // "cde".
      ["region_store", [], 3n],
      ["function_put", [], 4n],
      // [1, 2] becomes [2, 2].
      ["rotate_once", [], 2n],
      ["rotate_twice_then_move", [], 2n + 2n],
      ["last_to_first", [], 2n],
      // [1, 2] becomes [2, 3].
      ["bump_in_place", [], 2n + 3n],
      // data[0] becomes base = 4, cells[0] becomes b = 2.
      ["region_matrix_put", [], 4n + 2n],
      ["plain_matrix_put", [], 4n],
      ["region_matrix_fill", [], 4n + 2n],
      // [1, 2]: write (0, 1) gives [1, 20], fill [1000, 1000], copy [7, 8], map [8, 9], write (0, 0) [1000, 9].
      ["matrix_writers", [], 1000n + 9n],
      // put 1, then Array.set 5.
      ["partial_writers", [], 5n],
      ["partial_set", [], 5n],
      ["partial_put", [], 1n],
      ["partial_matrix", [], 2n],
      // "abc".
      ["set_text_reference", [], 3n],
      // [a, b, a] becomes [c, b, a].
      ["pipe_set_reference", [], 3n * 100n + 2n * 10n + 1n + 2n],
      // [a, b, b] becomes [c, b, b].
      ["fill_reference", [], 3n * 100n + 2n * 10n + 2n],
      // dst [b] becomes [a], then src [a] becomes [b].
      ["blit_then_write_source", [], 1n * 10n + 2n],
      // "123456789" has 9 characters: n = 3 + 9, then 3 + n + 9.
      ["lock_read_then_move", [], 3n + (3n + 9n) + 9n],
      ["partial_read_then_move", [], 3n + (3n + 9n) + 9n],
      ["function_value_read_then_move", [], 3n + (3n + 9n) + 9n],
      // make returns the array's own first function.
      ["closed_cell_read", [], 7n],
      // "123" has 3 characters; arr[0] becomes \() -> 7.
      ["read_parameter_writes_owned", [], 3n + 3n + 7n],
      // k = 9 is copied into the written function; the moved text still has 9 characters.
      ["read_parameter_reads_capture", [], 9n + 9n],
      // Review round 1. "12345" has 5 characters: buf[0] = 5, moved 5, fs[0] () = 1.
      ["local_lambda_adds_lengths", [], 5n + 5n + 1n],
      // k = 5 + 1; twice_length gives 5 * 2 + 2; the first call of the swapper returns the old 0.
      ["handlers_then_move", [], 6n + 12n + 0n],
      // The first call returns the old 0, the second the length 9 of the first argument.
      ["owned_cell_keeps_a_long_lived_borrow", [], 0n + 9n],
      // The stored function reads c2.name, 9 characters; e is true.
      ["equality_keeps_an_operand", [], 9n],
      // The cell holds the state after the first element, 9 + 1; last is 9 + 2.
      ["fold_state_comes_back", [], (9n + 1n) * 100n + (9n + 2n)],
      // The same through Array.foldr.
      ["array_fold_state_comes_back", [], (9n + 1n) * 100n + (9n + 2n)],
      ["drop_stores_an_owned_function", [], 7n + 1n],
      // Review round 2. "12345" has 5 characters: k = 5 + 1, table[1] 3 = 6, moved 5, sizes[0] = 2.
      ["dispatch_table_then_move", [], 6n + 6n + 5n + 2n],
      // k = 5 + 1, moved 5, the first call of the swapper returns the old 0.
      ["other_type_handlers_then_move", [], 6n + 5n + 0n],
      // "123456789" has 9 characters, doubled; ys[0] = 2; arr[0] () is the length 1 of "5".
      ["callback_calls_a_callee_closure", [], 18n + 2n + 1n],
      // f () = 1 + 5 twice, moved 5, m[0] () = 1.
      ["closure_over_references_then_move", [], 12n + 5n + 1n],
      // k = 5, moved 5, h.run (ref moved) = 5.
      ["handler_record_then_move", [], 5n + 5n + 5n],
      // Review round 3. m[0] () is the length 9 of "123456789"; the sequence gives one 1.
      ["seq_step_writes_a_long_lived_borrow", [], 9n + 1n],
      // a = 9 + 1, moved 9, r = 1, hs[1] (\() -> 1) = 1 + 2.
      ["registry_and_mapped_handlers", [], 10n + 9n + 1n + 3n],
      // a = 9 + 1 + 0, moved 9, base 0 = 7, the notifier's registry call gives 1.
      ["functions_beside_a_named_function", [], 10n + 9n + 7n + 1n],
      // Review round 4. The drop writes \() -> 5 into a's block.
      ["drop_shares_its_rc_and_writes_the_out", [], 5n],
      // "12345" has 5 characters: h gives 5 + 1, moved 5, each registry call gives 1.
      ["handler_read_from_an_rc", [], 6n + 5n + 1n + 1n],
      // Review round 5. h gives 5 + 1, g 5 * 2, k 5 * 3, moved 5, the registry call 1.
      ["handlers_taken_out_by_patterns", [], 6n + 10n + 15n + 5n + 1n],
      // Review round 6. The share in arr reads "123456789" (9 characters), that in brr gives 5.
      ["shared_cell_written_after_the_share", [], 9n * 10n + 5n],
      // The drop of r hands \() -> 9 to the registry (whose old 0 it gets back); the next call returns it.
      ["dropped_share_hands_the_block", [], 9n],
      // lk returns 10, lt returns z = 20, the writer put \() -> 2 into m.
      ["pattern_parameters_call_what_they_get", [], 10n + 20n + 2n],
      // arr[0] reads "123456789" through the Maybe, arr[1] "12345" through the record.
      ["views_of_the_callers_data", [], 9n * 100n + 5n],
      // take_cell reads 3 from a's block; later's cell reads "12345".
      ["drop_runner_after_its_borrows", [], 3n + 5n],
      // Review round 7. arr[0] reads "123456789" (9 characters); the count becomes 3 + 5.
      ["disjoint_field_after_a_stored_borrow", [], 9n * 100n + 8n],
      // The callbacks get the length 9 (doubled by the second); 1 + 20 + 20 elements.
      ["handed_borrow_called_then_pushed", [], 9n * 1000n + 18n * 10n + 41n / 10n],
      // len 9, the replaced text "5" has 1 character, d reads "1234".
      ["drop_beside_a_borrow_it_cannot_read", [], 9n * 100n + 1n * 10n + 4n],
      // read_once reads 9; the loop reads "12345" twice and breaks; holder reads 3.
      ["drop_runners_moved_on_one_path_or_left_at_a_break", [], 9n * 1000n + 10n * 10n + 3n],
      // Review round 8. The inner handler catches the overflow: holder reads "9" afterwards, plus 1.
      ["catch_all_handler_inside_a_try", [123456789n], 9n + 1n],
      // "123456789" read through the later parameter.
      ["parameter_holder_after_what_it_borrows", [], 9n],
      // "123456789" (9) + count 3, then the registry's previous function reads "1234" (4) + count 5.
      ["shared_borrows_handed_to_function_values", [], (9n + 3n) * 100n + 4n + 5n],
      // Review round 9. Each recorder is dropped while the string that it reads (9) is there.
      ["pattern_variables_in_drop_order", [], 1n * 100n + 9n],
      ["temporaries_in_drop_order", [], 1n * 100n + 9n],
      // The direct store reads 9; the callee's reads 9 + 1.
      ["own_parts_in_drop_order", [], (1n * 100n + 9n) * 1000n + 1n * 100n + 10n],
      ["owned_parameter_cells", [], 1n * 100n + 9n],
      // After review 9: each of the three calls returns 1 and its recorder reads 9 + 2.
      ["exclusive_parts_in_drop_order", [], ((1n * 100n + 11n) * 1000n + 1n * 100n + 11n) * 1000n + 1n * 100n + 11n],
      // Review round 10. k = 1, nothing recorded before the assignment, the old recorder reads
      // 9 + 3 when the assignment drops it, and the new value's n is 7.
      ["whole_replacement_in_drop_order", [], (1n * 100n + 0n) * 1000n + (9n + 3n) * 10n + 7n],
      ["shared_block_parts_in_drop_order", [], 1n * 100n + 9n + 4n],
      ["relayed_temporaries_in_drop_order", [], 9n + 5n],
      // Review round 11. The old recorders read 9 + 3, 9 + 6 and 9 + 7 when the assignments drop
      // them; the moved value's n is 2, the callee returns 1 and leaves n = 3.
      ["replaced_values_stay_usable", [], ((((12n * 100n + 2n) * 100n + 15n) * 10n + 1n) * 10n + 3n) * 100n + 16n],
      ["reads_through_a_borrow_in_drop_order", [], 1n * 100n + 9n + 8n],
      ["reference_variables_leave_the_part", [], (1n * 10n + 1n) * 100n + 4n * 10n + 5n],
      ["shared_owner_parts_in_drop_order", [], 1n * 100n + 9n + 9n],
      ["parts_handed_to_function_values", [], 1n * 100n + 9n + 5n],
      // Review round 12. With true, a's recorder reads "12345" (5 + 1) and b's keeps 0; with false,
      // a's keeps 0 and b's reads "1234567" (7 + 1).
      ["one_of_two_targets_keeps_its_own_part", [], (1n + 1n) * 10000n + 6n * 1000n + 0n * 100n + 0n * 10n + 8n],
      // The old block's recorder reads "123" (3 + 5) when the assignment drops it; the new one keeps 2.
      ["replaced_rc_drops_its_block_parts", [], 1n * 100n + 8n * 10n + 2n],
      // The old value's recorder reads "1234" (4 + 1) when `deref p = v` drops it; the new one keeps 3.
      ["replaced_target_with_an_arc_drops_its_parts", [], 1n * 100n + 5n * 10n + 3n],
      // After review 12. p2's and p4's recorders read p1's "12345" (5 + 1), p3's its own "123"
      // (3 + 1), and p1's keeps 0; the function value returns 1.
      ["crossed_references_keep_the_part", [], 1n * 10000n + 0n * 1000n + 6n * 100n + 4n * 10n + 6n],
      // After the review of that fix. p3's recorder reads p1's "12345" and p2's "1234567"
      // (5 + 7), p2's reads the second element's "123456789" (9 + 1), p1's and the elements' keep
      // 0; each_recorded returns 1.
      ["bound_parts_keep_their_strings", [], (((1n * 100n + 0n) * 100n + 10n) * 100n + 12n) * 100n + 0n],
      // Copilot's review of PR #105. The first iteration's recorder reads "12345" after the call
      // (5 + 1); the continue and the break in the third argument drop the string and then the
      // recorder before the call, so those keep their first functions (72, 73); the loop adds 1.
      // With 3 the recorder reads "123" (3 + 9) and the call gives 9; with 2^62 the overflow drops
      // them before the call (75) and gives -1, encoded as -1 + 2.
      ["early_exits_drop_pending_temporaries", [], ((((((1n * 100n + 6n) * 100n + 72n) * 100n + 73n) * 100n + 9n) * 100n + 12n) * 100n + 75n) * 10n + 1n],
      // The sixth merge into A32. p2's and p3's recorders read p1's "12345" (5 + 1), p1's keeps 0;
      // chosen_pairs returns 1.
      ["local_function_values_keep_the_part", [], 1n * 1000n + 0n * 100n + 6n * 10n + 6n],
      // Review round 1 after Copilot's review. p2's, p3's and p4's recorders read p1's "12345"
      // (5 + 1), p1's keeps 0; matched_pairs returns 1.
      ["matched_function_values_keep_the_part", [], 1n * 10000n + 0n * 1000n + 6n * 100n + 6n * 10n + 6n],
      // Review round 2 after Copilot's review. coarse_pairs returns 0 + the length of the new x.z
      // "123" (3); p1's recorder reads x.a.e[0]'s "12345" (5 + 1).
      ["wrapped_coarse_parts_keep_the_outside", [], 3n * 10n + 6n],
      // Review round 3 after Copilot's review. passed_pairs returns 0 + 0 + the length of the new
      // x.z "1234" (4); p1's and p2's recorders read x.a.e[0]'s "12345" (5 + 1).
      ["passed_on_parts_keep_the_outside", [], 4n * 100n + 6n * 10n + 6n],
      // Review round 5 after Copilot's review. unrelated_pairs returns the length of "1234567" (7);
      // r2's, p1's and h's other recorders keep 0, o's reads p1's "12345" (5 + 1).
      ["unrelated_blocks_keep_no_borrow", [], (((7n * 10n + 0n) * 10n + 0n) * 10n + 0n) * 10n + 6n],
      // Copilot's review 2. lent_in_a_loop returns the new value's 7; the old q records 0, d and
      // the new q read the new "123456789" (9 + 4 and 9 + 2).
      ["loop_lends_borrows_of_the_new_value", [], ((7n * 100n + 0n) * 100n + 13n) * 100n + 11n],
    ],
    // These drops hold the inbox's lock while they take a's: WebAssembly without the tzroutine
    // runtime holds one mutex at a time and traps on the second, as it does for any such program.
    nativeCases: [
      // Review round 4. The drop moves the function that reads "123456789" (9 characters) into a's block.
      ["drop_moves_its_inbox_through_a_share", [], 9n],
      ["drop_moves_its_inbox_in_a_helper", [], 9n],
      // Review round 8 (nested locks). The copy of the first function (7), the shared "123" (3),
      // the wrapper's reader of "12345" (5) and SyncMap.with_value's reader of "1234" (4).
      ["lock_contents_copied_out_of_their_callbacks", [], 7n * 1000n + 3n * 100n + 5n * 10n + 4n],
      // The block that the share went to took the later function, which returns 8.
      ["share_handed_to_a_function_parameter", [], 8n],
    ],
  },
  fixed_arrays: {
    cases: [
      ...[0n, 5n, min, max].map((x) => ["fixed_sum", [x], BigInt.asIntN(64, 4n * x + 6n)]),
      ["fixed_index", [0n], 0n],
      ["fixed_index", [3n], 9n],
      // `b` keeps [1, 2, 3] when `a` is replaced by [7, 8, 9].
      ["fixed_copy", [], 1n * 100n + 7n],
      ["fixed_strings", [], 1n + 2n + 3n],
      // The copied row is ["123", "4567"].
      ["fixed_clone_nested", [], 3n * 10n + 4n + 4n * 100n],
      ["fixed_nested", [], 2n * 10n + 3n],
      // probe [1, 2, 3, 4, 5] = 1 * 100 + 5, and probe [2, 3, 4] = 2 * 100 + 3.
      ["fixed_slice", [], 105n + 203n],
      ["fixed_record", [], 3n * 10n + 7n],
      ["fixed_generic", [1n], 12n],
      ["fixed_generic", [0n], 34n],
      ...[3n, max].map((n) => ["fixed_init_closure", [n], BigInt.asIntN(64, 7n * n)]),
      ["fixed_simd", [], 4n],
      ["fixed_length", [], 1024n + 1023n],
      ...[0n, 7n, 1000n].map((n) => ["fixed_strings_init", [n], [0n, 1n, 2n, 3n].reduce((sum, i) => sum + BigInt(String(i * n).length), 0n)]),
      // total [1, 2, 3] = 6, total [4, 5] = 9, and the five zeros.
      ["fixed_generic_length", [], 6n * 100n + 9n + 5n * 1000n],
      // first [12, 3456] = 12; Poly [1, 2, 3, 4] has 4 points ending in 4; Row [5, 6, 7] ends in 7.
      ["fixed_records_generic", [], 12n * 10000n + (4n * 100n + 4n) * 10n + 7n],
      // v = [5, 9, 6, 8, 7] -> sort [1..<5]: [5, 6, 7, 8, 9] -> left[0]=15, right[1..3]=7: [15, 6, 7, 7, 7]
      // texts = ["ab", "15", "efgh"] -> write [1..<3][0]="105": ["ab", "105", "efgh"] -> swap(0,1): ["105", "ab", "efgh"]
      ["fixed_mut_slice", [5n], 15n * 1000n + 6n * 100n + 7n * 10n + 7n + 7n + 3n * 10000n + 2n * 100000n],
      // pos = 2: dst=[30, 40] -> [31, 42], read_val = 3142, exact5 = 50 -> 100000 + 31420 + 50 = 131470
      ["slice_fixed_views", [2n], 131470n],
      // pos = 4 (out of range for N=2 on len=5): wrote=0, read_val=-1, exact5=50 -> -10 + 50 = 40
      ["slice_fixed_views", [4n], 40n],
      ["slice_fixed_views", [-1n], 40n],
    ],
    traps: [["trap_index", [-1n]], ["trap_index", [4n]], ["trap_index", [max]], ["trap_constant", []], ["trap_slice", []], ["trap_mut_slice", [1n]], ["trap_mut_slice", [5n]], ["trap_mut_slice", [-1n]]],
    inspect(ir) {
      assert.match(ir, /getelementptr inbounds \[4 x i64\], ptr %[\w.]+, i64 0, i64/);
      assert.match(ir, /insertvalue \[3 x i64\]/);
      const copy = ir.slice(ir.indexOf("@tz.fn.Main.fixed_copy("));
      const body = copy.slice(0, copy.indexOf("\n}"));
      assert.doesNotMatch(body, /@tz\.alloc/);
      assert.doesNotMatch(body, /icmp ult i64 \d+, \d+/);
    },
  },
  dyn_dispatch: {
    cases: [
      ...[0n, 3n, -2n, 10n].map((x) => ["total_area", [x], 2n * x * x + 11n * x]),
      ...[0n, 3n, -2n].map((x) => ["describe_total", [x], 2000n * x * x + 11000n * x + 6n]),
      ...[0n, 3n, -2n].map((x) => ["generic_total", [x], 2n * x * x + 11n * x]),
      ...[0n, 3n].map((x) => ["names", [x], 1n + 2n + 3n]),
      ...[0n, 5n, -3n].map((x) => ["bag_area", [x], x * x + x]),
      ...[7n, 0n, -1n].map((x) => ["into_area", [x], x]),
      ...[3n, 0n, -5n].map((x) => ["grown_area", [x], 4n * x * x]),
      ["maybe_area", [4n], 16n],
      ["maybe_area", [0n], -1n],
      ["maybe_area", [-2n], -1n],
      ...[1n, 0n, -1n].map((x) => ["array_area", [x], 3n * x + 3n]),
      ...[9n, -4n].map((x) => ["wide_area", [x], x]),
      ["faulty_area", [4n], 25n],
      ["faulty_area", [5n], 20n],
      ...[0n, 42n, -7n].map((x) => ["display_agrees", [x], 1n]),
      ...[0n, 42n].map((x) => ["hash_agrees", [x], 1n]),
      // Phase 2: Send, Copy, a region, several classes, upcasts, and builtin instances.
      ...[3n, -4n].map((x) => ["send_area", [x], x * x]),
      ...[2n, -3n].map((x) => ["copy_area", [x], 6n * x * x]),
      ...[5n, 0n].map((x) => ["copy_array", [x], 2n * (x + 1n)]),
      ...[3n, -1n].map((x) => ["borrowed_area", [x], 4n * x * x]),
      ...[2n, 0n].map((x) => ["multi_area", [x], x * x + x + 100n]),
      ...[3n, 0n].map((x) => ["upcast_area", [x], 10n * x * x + 1n]),
      ["marker_upcast", [4n], 16n],
      ["wrapped_tag", [3n], 16n],
      // The digits of x, then the four letters of "text".
      ["builtin_display", [42n], 2n * 10n + 4n],
      ["builtin_display", [-7n], 2n * 10n + 4n],
      ["builtin_display", [0n], 1n * 10n + 4n],
      ...[0n, 42n].map((x) => ["builtin_hash", [x], 1n]),
      // A29: a channel of Send dyn values on one thread. The receive arm of the select is the ready one (the channel
      // is full); it takes Square x, and the loop takes Rect x by 2, then Square (x + 1).
      ...[3n, -2n, 0n].map((x) => ["channel_ops", [x], x * x * 1000000n + 2n * x * 1000n + (x + 1n) * (x + 1n)]),
      // GC56: curried dyn instances and default methods match the class declaration's parameter count.
      ["rule_repro_direct", [0n], 400n], ["rule_repro_dyn", [0n], 400n],
      ["rule_partial_fn", [20n], 60n], ["rule_generic", [20n], 60n],
      ["rule_partial_call", [20n], 60n], ["rule_sum", [20n], 23n],
      ["rule_make", [20n], 20n], ["rule_pass", [20n], 60n],
      ["rule_default", [20n], 120n], ["rule_label", [20n], 1n],
      ["rule_named", [20n], 60n], ["rule_lambda_body", [20n], 60n],
      // GC55: capturing callbacks passed to dyn methods keep heap envs, and partial applications clone drop captures.
      ["view_repro_tag", [3n], 1n], ["view_repro_scale", [3n], 19n],
      ["view_twice_lambda", [3n], 38n], ["view_partial_line", [3n], 19n],
      // GD06 (D-75): dyn methods defer the first stage until all declared arguments are supplied.
      ["gd06_stage_order", [0n], 101111221n],
      ["view_generic_scale", [3n], 19n], ["view_scale_mut", [3n], 19n],
      ["view_scale_own", [3n], 19n],
      ["view_tag_once", [3n], 26n], ["view_tag_array", [3n], 27n],
      ["view_tag_copy_dyn", [0n], 23n], ["view_tag_in_array", [3n], 1n],
      ["view_tag_in_record", [3n], 26n], ["view_tag_returned", [3n], 1n],
      ["view_tag_hof", [3n], 26n], ["rule_pass_capturing", [6n], 20n],
    ],
    // A29: a tzroutine sends the dyn value, which WebAssembly runs only with --wasm-feature jspi
    // (tests/tzroutine_wasm.mjs); the default WebAssembly module is the fixture above its "native only" line.
    nativeFrom: "// native only:",
    nativeCases: [...[3n, -4n].map((x) => ["channel_area", [x], x * x])],
    traps: [["faulty_area", [0n]]],
    inspect(ir) {
      assert.match(ir, /^%tz\.dyn = type \{ ptr, ptr \}$/m);
      // A29: the `+` of a dyn type's marker is `$P` in a builtin's unquoted symbol, and stays in quoted names.
      assert.match(ir, /@tz\.builtin\.Channel\.make\.dyn\$LShapes\.Shape\$Psend\$R\(/);
      assert.match(ir, /%"tz\.record\.Channel\.Channel\[dyn\[Shapes\.Shape\+send\]\]"/);
      // Named.id, then Shape's area, grow, into_area, and describe; `upcast_area` upcasts to Named.
      assert.match(ir, /@"tz\.vtable\.Shapes\.Shape\[Main\.Square\]" = internal unnamed_addr constant \{ ptr, ptr, i64, i64, \[5 x ptr\], \[1 x ptr\] \}/);
      // PM19: 8-byte Copy `Square` is inline (null drop/clone slots); heap Copy `[i64]` keeps drop/clone slots.
      assert.match(ir, /@"tz\.vtable\.Shapes\.Shape\+copy\[Main\.Square\]" = internal unnamed_addr constant \{ ptr, ptr, i64, i64, \[5 x ptr\] \} \{ ptr null, ptr null,/);
      assert.match(ir, /@"tz\.vtable\.Shapes\.Shape\+copy\[array\[i64\]\]" = internal unnamed_addr constant \{ ptr, ptr, i64, i64, \[5 x ptr\] \} \{ ptr @"tz\.dyn\.drop\[array\[i64\]\]", ptr @"tz\.dyn\.clone\[array\[i64\]\]"/);
      assert.match(ir, /@"tz\.vtable\.Shapes\.Shape,Shapes\.Tagged\[Main\.Square\]" = internal unnamed_addr constant \{ ptr, ptr, i64, i64, \[6 x ptr\], \[1 x ptr\] \}/);
      assert.match(ir, /getelementptr inbounds \{ ptr, ptr, i64, i64, \[5 x ptr\] \}, ptr %v\d+, i32 0, i32 4, i64 4/);
    },
  },
  // A24: anonymous unions. The references follow the definitions of tests/fixtures/anonymous_unions/Main.tz.
  anonymous_unions: (() => {
    const length = (text) => BigInt(text.length);
    // An i64 is itself, a string its length, true is 1.
    const pick = (x) => x > 0n ? x : x === 0n ? length("zero") : 1n;
    // i64 at even positions, `s{index}` at odd ones.
    const mixed = (n) => {
      let total = 0n;
      for (let index = 0n; index < n; index++) total += index % 2n === 0n ? index : length(`s${index}`);
      return total;
    };
    // `n={n}`, the sum of 1..n, and the last value of the loop: "start", the sum of 0..i-1 for an even i, `{i}` for an odd i.
    const owned = (n) => {
      const last = n - 1n;
      const slot = n === 0n ? length("start") : last % 2n === 0n ? last * (last - 1n) / 2n : length(`${last}`);
      return length(`n=${n}`) * 1000000n + n * (n + 1n) / 2n * 1000n + slot;
    };
    // Maybe: Some n, None (-1), Some "negative" (its length times 100); the record: "three" when 3 divides n, else 10 n;
    // the name `#{n}` counts its length times 1000.
    const nested = (n) => {
      const found = n > 0n ? n : n === 0n ? -1n : length("negative") * 100n;
      const inner = n % 3n === 0n ? length("three") : n * 10n;
      return found + inner + length(`#${n}`) * 1000n;
    };
    // A chain of depth n: one per node above the last, which holds 7.
    const recursive = (n) => n === 0n ? 0n : n - 1n + 7n;
    // first_or (n * 2) of Some n, None, or 7; first_or "fallback" of Some "even" or n.
    const generic = (n) => {
      const number = n > 0n ? n : n * 2n;
      const word = n % 2n === 0n ? length("even") : length("fallback");
      return number * 100n + word;
    };
    // An i64u 3 n for n >= 0 (plus 1), else the i64 n (times 2).
    const common = (n) => n >= 0n ? 3n * n + 1n : 2n * n;
    // The function member applied to 20, the string "wide" (times 1000), or the i64.
    const wide = (n) => n > 0n ? 20n * 2n + n : n === 0n ? length("wide") * 1000n : n;
    // A26: the built-in instances. `key x` is the i64 x for an even x and the text `s{x}` for an odd one; a BigInt
    // stands for the member i64 and a JavaScript string for the member string.
    const key = (x) => x % 2n === 0n ? x : `s${x}`;
    // Eq: the same member and equal payloads. Ord: the member first (i64 comes before string in the canonical order),
    // then the payload; texts compare by UTF-16 code units, as `<` on JavaScript strings does.
    const same = (a, b) => typeof a === typeof b && a === b;
    const less = (a, b) => typeof a !== typeof b ? typeof a === "bigint" : a < b;
    const lessEqual = (a, b) => less(a, b) || same(a, b);
    const digit = (holds, place) => holds ? place : 0n;
    const equal = (x) => {
      const a = key(x);
      // The f64 members: x / x is NaN for 0 (not equal to itself) and x * 0.0 is -0.0 for a negative x (equal to 0.0).
      const ratio = Number(x) / Number(x);
      const zero = Number(x) * 0;
      return digit(same(a, key(x)), 1n) + digit(same(a, key(x + 2n)), 10n) + digit(same(a, key(x + 1n)), 100n)
        + digit(!same(a, key(x + 1n)), 1000n) + digit(!same(a, key(x)), 10000n)
        + digit(same(a, x), 100000n) + digit(same(a, "s1"), 1000000n)
        + digit(ratio === ratio, 10000000n) + digit(zero === 0, 100000000n)
        + digit(same(a, key(x)), 1000000000n);
    };
    const order = (x) => {
      const a = key(x);
      const next = key(x + 1n);
      const after = key(x + 2n);
      return digit(less(a, next), 1n) + digit(lessEqual(a, next), 10n) + digit(less(next, a), 100n) + digit(lessEqual(next, a), 1000n)
        + digit(less(a, after), 10000n) + digit(lessEqual(after, a), 100000n)
        + digit(lessEqual(a, key(x)), 1000000n) + digit(less(key(x), a), 10000000n)
        + digit(less(a, "s10"), 100000000n) + digit(less(a, 10n), 1000000000n);
    };
    // Written by hand from the rules: 4 and "s5", 6; "s9" and 10, "s11" ("s9" is after "s11" and after "s10").
    assert.equal(equal(4n), 1110101001n);
    assert.equal(equal(1n), 1111001001n);
    assert.equal(equal(0n), 1100101001n);
    assert.equal(order(4n), 1101010011n);
    assert.equal(order(9n), 1101100n);
    const checksum = (text) => {
      let hash = 7n;
      for (let index = 0; index < text.length; index++) hash = (hash * 131n + BigInt(text.charCodeAt(index))) % 1000000007n;
      return hash;
    };
    // The distinct keys of key (7 i mod n): every i64 in numeric order, then every text in the order of its code units
    // (the default order of Array.prototype.sort), each shown without quotation marks and followed by ';'.
    const sorted = (n) => {
      const numbers = new Set();
      const texts = new Set();
      for (let index = 0n; index < n; index++) {
        const value = key(index * 7n % n);
        (typeof value === "bigint" ? numbers : texts).add(value);
      }
      const ordered = [...[...numbers].sort((a, b) => (a < b ? -1 : a > b ? 1 : 0)), ...[...texts].sort()];
      return checksum(ordered.map((value) => `${value};`).join("")) * 1000n + BigInt(ordered.length);
    };
    assert.equal(sorted(5n), checksum("0;2;4;s1;s3;") * 1000n + 5n);
    assert.equal(sorted(14n), checksum("0;s7;") * 1000n + 2n);
    // The keys key (i mod 10): how many are distinct (in the set and in the map), and how often key 0 and "s3" came.
    const hashed = (n) => {
      const counts = new Map();
      for (let index = 0n; index < n; index++) {
        const value = key(index % 10n);
        counts.set(value, (counts.get(value) ?? 0n) + 1n);
      }
      return BigInt(counts.size) * 101n + (counts.get(0n) ?? 0n) * 10000n + (counts.get("s3") ?? 0n) * 1000000n;
    };
    // Of 0..24, three indices end in 0 (0, 10, 20) and three in 3 (3, 13, 23); all ten keys are present.
    assert.equal(hashed(25n), 10n + 1000n + 3n * 10000n + 3n * 1000000n);
    // Hash (docs/language.md, Canonical Stream): FNV-1a 64 from the offset; a word is 8 little-endian bytes. An i64 is
    // the tag 0x13 and its 8 bytes; a string the tag 0x53, the number of code units, and 2 bytes for each unit; a union
    // the tag 0x55, the position of the member in the canonical order, and the hash of the payload.
    const bytesOf = (value, count) => Array.from({ length: count }, (_, index) => (BigInt.asUintN(64, value) >> BigInt(8 * index)) & 0xffn);
    const absorb = (state, bytes) => bytes.reduce((hash, byte) => BigInt.asUintN(64, (hash ^ byte) * 1099511628211n), state);
    const word = (state, value) => absorb(state, bytesOf(value, 8));
    const offset = 14695981039346656037n;
    const hashInteger = (value) => word(word(offset, 0x13n), value);
    const hashText = (text) => {
      let state = word(word(offset, 0x53n), BigInt(text.length));
      for (let index = 0; index < text.length; index++) state = absorb(state, bytesOf(BigInt(text.charCodeAt(index)), 2));
      return state;
    };
    const hashMember = (position, payload) => word(word(word(offset, 0x55n), position), payload);
    const digest = (x) => {
      const value = key(x);
      return BigInt.asIntN(64, typeof value === "bigint" ? hashMember(0n, hashInteger(value)) : hashMember(1n, hashText(value)));
    };
    // The texts of `shown`: alone and in an interpolation a text has no quotation marks; inside a tuple, an array, a
    // list, a derived record and a derived union it has.
    const quoted = (value) => typeof value === "bigint" ? `${value}` : `"${value}"`;
    const shownText = (x) => {
      const a = key(x);
      const b = key(x + 1n);
      return [
        `${a}`, `${a}/${b}`, `(${quoted(a)}, ${quoted(b)})`, `[${quoted(a)}, ${quoted(b)}]`, `[|${quoted(b)}, ${quoted(a)}|]`,
        `Entry { name: "e", value: ${quoted(b)} }`, `Box ${quoted(b)}`,
      ].join("|");
    };
    assert.equal(shownText(4n), '4|4/s5|(4, "s5")|[4, "s5"]|[|"s5", 4|]|Entry { name: "e", value: "s5" }|Box "s5"');
    assert.equal(shownText(-1n), 's-1|s-1/0|("s-1", 0)|["s-1", 0]|[|0, "s-1"|]|Entry { name: "e", value: 0 }|Box 0');
    const shown = (x) => checksum(shownText(x)) * 1000n + BigInt(shownText(x).length);
    // A26 Phase 2: Encode and Decode. `doc x` is one of five members by x mod 5: the i64 x, the bool x > 0, the text
    // `s{x}`, the array [x, x + 1], the record Point { x, y = -x }. A BigInt stands for i64, an object for the record.
    const doc = (x) => {
      const kind = (x % 5n + 5n) % 5n;
      return kind === 0n ? x : kind === 1n ? x > 0n : kind === 2n ? `s${x}` : kind === 3n ? [x, x + 1n] : { x, y: -x };
    };
    // Compact JSON as Json.to_utf8 writes it: no spaces, the fields of a derived record in declaration order,
    // and no tag for the member of an anonymous union. The texts here need no escapes.
    const jsonOf = (value) => typeof value === "bigint" || typeof value === "boolean" ? `${value}`
      : typeof value === "string" ? `"${value}"`
      : Array.isArray(value) ? `[${value.map(jsonOf).join(",")}]`
      : `{${Object.entries(value).map(([name, field]) => `"${name}":${jsonOf(field)}`).join(",")}}`;
    const encodedText = (x) => [
      jsonOf(doc(x)),
      jsonOf([0n, 1n, 2n, 3n, 4n].map((step) => doc(x + step))),
      jsonOf({ name: "h", value: doc(x + 2n) }),
    ].join("|");
    // Written by hand: 0, true, "s2", [3,4], Point 4; and "s-3", [-2,-1], Point -1, 0, true.
    assert.equal(encodedText(0n), '0|[0,true,"s2",[3,4],{"x":4,"y":-4}]|{"name":"h","value":"s2"}');
    assert.equal(encodedText(-3n), '"s-3"|["s-3",[-2,-1],{"x":-1,"y":1},0,true]|{"name":"h","value":{"x":-1,"y":1}}');
    // JSON.stringify writes the same compact text for numbers that are exact in a double.
    assert.equal(jsonOf([doc(8n), doc(9n), doc(6n)]), JSON.stringify([[8, 9], { x: 9, y: -9 }, true]));
    const encoded = (x) => checksum(encodedText(x)) * 1000n + BigInt(encodedText(x).length);
    // Decode selects the member by the kind of the JSON value. The texts follow std/Json.tz: a JSON value that no member
    // reads is `expected` with the kinds of the members in the canonical order (i64, bool, string, the record, the
    // array); a value that the selected member refuses gives the error of that member.
    const none = "e:json: expected number or boolean or string or object or array";
    const decodedText = (x) => [
      // `{x}`, `true`, ` false `, `"t{x}"`, `[{x}, 2, 3]`, `[]`.
      `i:${x}`, "b:1", "b:0", `s:t${x}`, `a:3:${x + 5n}`, "a:0:0",
      // `{"y": {x}, "x": 7, "z": null}` (an unknown key is ignored), `{"x": 1}`, `{}` (the first missing field).
      `p:7,${x}`, 'e:json: missing field "y"', 'e:json: missing field "x"',
      // `null`; `{x}.5` (the i64 member takes no fraction); `[1, "two"]` (the element); 99999999999999999999 (out of
      // the range of i64); `{"x": true, "y": 2}` (the field); `tru` (the parser, at the end of the 3 bytes).
      none, "e:json: expected integer", "e:json: expected integer", "e:json: number out of range",
      "e:json: expected integer", "e:json: unexpected end of input at byte 3",
      // (i64 | Map<string, i64>): `{x}`, `{"a": {x}, "b": 2}`, `[["k", {x}]]`, `{}`, `"text"`, `[1]` (no pair).
      `i:${x}`, `m:2:${x + 2n}`, `m:1:${x}`, "m:0:0", "e:json: expected number or object or array", "e:json: expected array of 2",
      // Five members and a derived record come back equal from their own JSON.
      "51",
    ].join("|");
    assert.equal(decodedText(7n).split("|").slice(0, 9).join("|"), 'i:7|b:1|b:0|s:t7|a:3:12|a:0:0|p:7,7|e:json: missing field "y"|e:json: missing field "x"');
    assert.equal(decodedText(-4n).split("|").slice(15, 19).join("|"), "i:-4|m:2:-2|m:1:-4|m:0:0");
    const decoded = (x) => checksum(decodedText(x)) * 1000n + BigInt(decodedText(x).length);
    // A25. widen: an even n is the i64 itself, an odd n the length of `odd {n}`.
    const widen = (n) => n % 2n === 0n ? n : length(`odd ${n}`);
    // `n={n}` (times 1000), the n numbers, and the last value of the loop: the n numbers when it does not run, the
    // i64 i for an even i, `{i}` for an odd i.
    const widenOwned = (n) => {
      const last = n - 1n;
      const slot = n === 0n ? 0n : last % 2n === 0n ? last : length(`${last}`);
      return length(`n=${n}`) * 1000n + n + slot * 1000000n;
    };
    // counted: n + 3 numbers for an even n, else the i64 n. labelled: `label {n}` when 3 divides n, else n + 1 numbers.
    const counted = (n) => n % 2n === 0n ? n + 3n : n;
    const labelled = (n) => n % 3n === 0n ? length(`label ${n}`) : n + 1n;
    const widenRead = (n) => counted(n) + labelled(n) * 100n + labelled(n + 1n) * 10000n;
    // widen_read_branch: counted when n > 2, else the f64 1.5 (weigh gives 1); labelled for an even n, else the i64 7.
    const widenReadBranch = (n) => (n > 2n ? counted(n) : 1n) + (n % 2n === 0n ? labelled(n) : 7n) * 100n;
    // scale: three times an i64, four times an f64. narrow: the i64 n when 3 divides n, the f64 n / 2 when the
    // remainder is 1 (4 (n / 2) = 2 n, exact), else `text {n}` (its length times 1000).
    const narrow = (n) => n % 3n === 0n ? n * 3n : n % 3n === 1n ? 2n * n : length(`text ${n}`) * 1000n;
    // heap i by i % 4: `n={i}`, i numbers, the i64 i, the f64 1.5 (scale gives 6). The Maybe holds heap (n + 2), or
    // nothing for n = 5: the length of the string, ten times the count of the numbers, or scale plus weigh of the number
    // (3 k + k for the i64 k, 6 + 1 for the f64).
    const narrowOwned = (n) => {
      let total = 0n;
      for (let i = 0n; i < n; i++) total += [length(`n=${i}`), i * 10n, i, 1n][i % 4n];
      const rest = [length(`n=${n}`), n * 10n, n * 3n, 6n][n % 4n];
      const unread = (n + 1n) % 4n < 2n ? 7n : 9n;
      const k = n + 2n;
      const inner = n === 5n ? 0n : [length(`n=${k}`), k * 10n, k * 4n, 7n][k % 4n];
      return total + rest * 1000000n + unread * 100000000n + inner * 10000000000n;
    };
    // part: ten times the length of an array, or the i64. The guard takes the pieces above 25.
    const narrowViews = (n) => {
      let total = 0n;
      let numbers = 0n;
      for (let i = 0n; i < n; i++) {
        const kind = i % 4n;
        const piece = kind === 1n ? i * 10n : i;
        total += kind === 1n || kind === 2n ? (piece > 25n ? 5n : piece) : 2n;
        numbers += kind === 2n ? i * 3n : kind === 3n ? 6n : 0n;
      }
      return total * 1000000n + numbers;
    };
    // narrow_copy: counted_or_half n is n + 2 numbers when 3 divides n (part gives ten times their count), the i64 n when
    // the remainder is 1, else an f64 (1); callable n is the i64 n for an even n (scale gives 3 n), else a function that
    // adds n (applied to 100).
    const narrowCopy = (n) => {
      const first = n % 3n === 0n ? (n + 2n) * 10n : n % 3n === 1n ? n : 1n;
      return first + first * 1000n + (n % 2n === 0n ? 3n * n : 100n + n) * 1000000n;
    };
    // narrow_generic: labelled_pair n is the i64 n when 3 divides n (scale gives 3 n), n / 2 as an f64 when the remainder is
    // 1 (scale gives 2 n), else a Some (generic_number gives 7, generic_again 0 * 1000 + 7); beside_label adds part of
    // counted_or_half n (as in narrowCopy) to 1000 times the length of the label, or is that length for an f64.
    const narrowGeneric = (n) => {
      const number = n % 3n === 0n ? 3n * n : n % 3n === 1n ? 2n * n : 7n;
      const again = n % 3n === 2n ? 7n : number * 1000n + number;
      const label = length(`n=${n}`);
      const beside = n % 3n === 0n ? label * 1000n + (n + 2n) * 10n : n % 3n === 1n ? label * 1000n + n : label;
      return number + again * 10n + beside * 100000000n;
    };
    // widen_captured: wide 1 + wide 2 reads counted five times; typed 0 + typed 1 and narrowed 0 + narrowed 1 are twice
    // the member plus 1 (heap as in narrowOwned); the continuation returns counted.
    const widenCaptured = (n) => {
      const heap = [length(`n=${n}`), n * 10n, n * 3n, 6n][n % 4n];
      return 5n * counted(n) + (2n * labelled(n) + 1n) * 1000n + (2n * heap + 1n) * 1000000n + counted(n) * 1000000000n;
    };
    // widen_generic: maybe_number n is n + 1 numbers for an even n (ten times their count), else a Some (2); maybe_text n
    // is n + 2 numbers when 3 divides n, a Some (2) when the remainder is 1, else None (3).
    const widenGeneric = (n) => (n % 2n === 0n ? (n + 1n) * 10n : 2n) + (n % 3n === 0n ? (n + 2n) * 10n : n % 3n === 1n ? 2n : 3n) * 1000n;
    const at = (name, reference, inputs) => inputs.map((x) => [name, [x], reference(x)]);
    return {
      cases: [
        ...at("encoded", encoded, [0n, 1n, 2n, 3n, 4n, -3n, -4n, 1000n, 123456789012n]),
        ...at("decoded", decoded, [7n, 0n, -4n, 1n, 9007199254740993n, -123456789n]),
        ...at("equal", equal, [4n, 1n, 0n, -1n, -2n, 7n, 1000n]),
        ...at("order", order, [4n, 9n, 0n, 1n, -1n, -2n, 8n, 10n, 99n]),
        ...at("sorted", sorted, [0n, 1n, 2n, 5n, 14n, 25n, 120n]),
        ...at("hashed", hashed, [0n, 1n, 3n, 4n, 10n, 25n, 999n]),
        ...at("digest", digest, [1n, 0n, 2n, -1n, -4n, 1001n, min, max]),
        ...at("shown", shown, [4n, -1n, 0n, 9n, -10n, 123456789n]),
        ...at("pick", pick, [5n, 0n, -3n, 1n, max]),
        ...at("mixed", mixed, [0n, 1n, 4n, 7n, 1000n]),
        ...at("owned", owned, [0n, 1n, 4n, 7n, 20n]),
        ...at("nested", nested, [4n, 0n, -3n, 12n, 7n, -4n]),
        ...at("recursive", recursive, [0n, 1n, 3n, 1000n]),
        ...at("generic", generic, [3n, 4n, 0n, -3n, -4n]),
        ...at("common", common, [5n, 0n, -4n, 1000000n]),
        ...at("wide", wide, [5n, 0n, -7n]),
        ...at("widen", widen, [4n, 7n, 0n, -3n, -8n]),
        ...at("widen_owned", widenOwned, [0n, 1n, 4n, 7n, 20n]),
        ...at("widen_read", widenRead, [0n, 1n, 2n, 3n, 5n, 8n, 12n]),
        ...at("widen_read_branch", widenReadBranch, [0n, 1n, 2n, 3n, 4n, 5n, 6n, 9n, 12n]),
        ...at("narrow", narrow, [6n, 7n, 8n, 0n, -3n, -4n, 1000000n]),
        ...at("narrow_owned", narrowOwned, [0n, 1n, 2n, 3n, 4n, 5n, 9n, 20n]),
        ...at("narrow_views", narrowViews, [0n, 1n, 2n, 3n, 6n, 9n, 31n]),
        ...at("narrow_copy", narrowCopy, [0n, 1n, 2n, 3n, 4n, 5n, 9n, 10n]),
        ...at("narrow_generic", narrowGeneric, [0n, 1n, 2n, 3n, 4n, 5n, 9n, 10n, 1000n]),
        ...at("widen_captured", widenCaptured, [0n, 1n, 2n, 3n, 4n, 5n, 9n, 12n]),
        ...at("widen_generic", widenGeneric, [0n, 1n, 2n, 3n, 4n, 5n, 6n, 7n, 1000n]),
      ],
      inspect(ir) {
        // One type for each instantiation, named by its members in the canonical order whatever order the source wrote.
        assert.equal((ir.match(/^%"tz\.union\.\$anonymous\.Union\$2\[i64,string\]" = type /gm) ?? []).length, 1);
        assert.match(ir, /^%"tz\.union\.\$anonymous\.Union\$3\[i64,bool,string\]" = type \{ i8, \[2 x i64\] \}$/m);
        // (i64 | i64u) shares one LLVM type: the Common layout, a tag and the i64.
        assert.match(ir, /^%"tz\.union\.\$anonymous\.Union\$2\[i64u,i64\]" = type \{ i8, i64 \}$/m);
        // The recursive member is a heap node.
        assert.match(ir, /^%"tz\.rec\.node\.\$anonymous\.Union\$2\[i64,Main\.Tree\]" = type /m);
        // 32 members, the function type last.
        assert.match(ir, /^%"tz\.union\.\$anonymous\.Union\$32\[i8u,i8,[^\n]*,fn\[[^\n]*\]\]" = type /m);
        // A26: the instances are functions of the specializer; the hash starts as a derived union's does (the offset,
        // then the tag 0x55), and the quoted text of a member inside a container has its own function.
        assert.match(ir, /call fastcc i64 @"?tz\.fn\.\$builtin\.\$builtin\.hash_mix"?\(i64 14695981039346656037, i64 85\)/);
        assert.match(ir, /^define internal fastcc %tz\.string @"?tz\.fn\.\$intrinsic\.Display\.display_quoted\.\d+"?\(/m);
        // Phase 2: Encode and Decode of an anonymous union are functions of the specializer too.
        assert.match(ir, /^define internal [^\n]* @"?tz\.fn\.\$intrinsic\.Encode\.encode\.\d+"?\(/m);
        assert.match(ir, /^define internal [^\n]* @"?tz\.fn\.\$intrinsic\.Decode\.decode\.\d+"?\(/m);
        // A25: a widening and a narrowing of a union that is not recursive switch on the tag and move or copy the
        // payload; they allocate nothing (the strings are made by number_or_text and classify, the arrays by counted and
        // labelled: an array moves into the widened value that a read parameter borrows, also from the branch of an
        // `if`).
        const body = (name) => ir.split("\n\n").find((block) => block.startsWith("define ") && block.split("\n")[0].includes(`@tz.fn.Main.${name}(`));
        for (const name of ["widen", "narrow", "widen_read", "widen_read_branch"]) {
          assert.doesNotMatch(body(name), /@tz\.alloc/, name);
          assert.match(body(name), /switch i32 /, name);
        }
        // The narrowing of a Copy union with an array copies the array once, into the narrowed value: its hidden binding
        // views the matched value, a local that is read again and a read parameter (Copilot review round 1).
        for (const name of ["narrow_copy", "kept_part"]) {
          assert.equal((body(name).match(/@tz\.alloc/g) ?? []).length, 1, name);
        }
        // PR95: per-arm handoff moves the narrowed array beside a moved sibling binding with zero allocations.
        assert.doesNotMatch(body("beside_label"), /@tz\.alloc/, "beside_label");
        // A widening beside a member with a type variable moves the array in the instances that make it an i64 and a
        // string (Copilot review round 2).
        const instances = ir.split("\n\n").filter((block) => block.startsWith("define ") && /@tz\.fn\.Main\.widen_open\.\$mono\.\d+\(/.test(block.split("\n")[0]));
        assert.equal(instances.length, 2, "widen_open");
        for (const instance of instances) assert.doesNotMatch(instance, /@tz\.alloc/, "widen_open");
      },
    };
  })(),
  borrowed_comparisons: {
    cases: [
      ["compare_loop", [0n], 0n],
      ["compare_loop", [1n], 5n],
      ["compare_loop", [20000n], 100000n],
      ["method_scalar", [42n, 42n], 1],
      ["method_scalar", [42n, 43n], 0],
      ["method_float", [0, -0], 1],
      ["method_float", [1, 2], 1],
      ["method_record", [], 4n],
      ["comparison_order", [], 112n],
      ["comparison_jump", [], 1n],
    ],
    inspect(ir) {
      assert.match(ir, /icmp eq i64/);
      assert.match(ir, /fcmp olt double/);
      assert.match(ir, /@tz\.string\.equal/);
      assert.doesNotMatch(ir, /fcmp fast/);
    },
  },
  visibility: {
    cases: [
      ["answer", [], 42n],
      ["reveal", [2n], 8n],
      ["reveal", [12n], 15n],
      ["reveal", [41n], 41n],
      ["reveal", [100n], 100n],
      ["owned_total", [1n], 3n],
      ["owned_total", [64n], 66n],
    ],
    inspect(ir, header) {
      assert.match(header, /tz_answer/);
      assert.doesNotMatch(header, /owned\b|sum|weight|Token|Pair/);
      assert.match(ir, /@tz\.fn\.Secret\.weight/);
    },
  },
  generic_records: {
    cases: [
      ["numbers", [], 4203n],
      ["strings", [], 5n],
      ["nested", [39n], 42n],
      ["nested", [-3n], 0n],
      ["closures", [20n], 41n],
      ["closures", [0n], 1n],
      ["matched", [2n], 402n],
      ["collections", [5n], 3022n],
      ["nested_syntax", [39n], 42n],
      ["nested_syntax", [-3n], 0n],
      // (1 + n) + 80 + 500 + 15000 + ((7 - n) + 6) * 10^5 + (n + 100n) * 10^7 (A29)
      ["function_instances", [5n], 5050815586n],
      ["function_instances", [-2n], -2018484421n],
      // n > 0: "hello".length 5, 5 * 100, the lambda writes 1 + 3 * 100; else 5 * 10, 500, bump writes 1 + 3 (A29)
      ["convention_mix", [2n], 5n + 500n + 301n * 10000n],
      ["convention_mix", [-2n], 50n + 500n + 4n * 10000n],
      // "abc".length 3: the chain sums 3 or 30 + 3, the Rc gives 3 or 300, "boxed!".length 6 twice, boxes[1] 3000 (A29)
      ["convention_instances", [1n], 3n + 3n * 10000n + 12n * 1000000n + 3000n * 100000000n],
      ["convention_instances", [-1n], 33n + 300n * 10000n + 12n * 1000000n + 3000n * 100000000n],
      // guard_drops reads "abc".length 3, "guard".length 5, the counter 1 + n, "abcdef".length 6, no holders, and one
      // Rc; the channel's Box reads "abcdefghi".length 9; the eight Guards add 1 + 10 + ... + 10^7 to the tally (A29)
      ...[2n, -3n].map((n) => [
        "convention_drops",
        [n],
        (3n + 5n * 10n + (1n + n) * 100n + 6n * 10000n + 1000000n + 9n * 10000000n) * 100000000n + 11111111n,
      ]),
    ],
    inspect(ir, header) {
      assert.doesNotMatch(header, /Pair|Box|Wrap/);
      for (const definition of [
        '%"tz.record.Main.Pair[i64,string]" = type { i64, %tz.string }',
        '%"tz.record.Main.Pair[i64,i64]" = type { i64, i64 }',
        '%"tz.record.Main.Box[fn[i64->i64]]" = type { %tz.closure }',
        // Purity is spelled when the function is pure; the parameter conventions are not, so the
        // variants are one type and one instance (A29).
        '%"tz.record.Main.Box[pure.fn[i64->i64]]" = type { %tz.closure }',
        '%"tz.record.Main.Box[fn[ref[string]->i64]]" = type { %tz.closure }',
        '%"tz.record.Main.Box[fn[i64,refmut[Main.Counter]->unit]]" = type { %tz.closure }',
        '%"tz.record.Main.Wrap[Main.Pair[i64,string]]" = type { %"tz.record.Main.Pair[i64,string]" }',
      ]) {
        assert.equal(ir.split(`${definition}\n`).length, 2, `${definition} is defined once`);
      }
      assert.doesNotMatch(ir, /tz\.record\.Main\.(Pair|Box|Wrap) = type/);
      assert.doesNotMatch(ir, /(\[|,|\.|\$L|\$C)fn\.[orm]+(\[|\$L)/);
      for (const symbol of [
        "@tz.builtin.Vec.empty.fn$Li64$Ai64$R",
        "@tz.builtin.Vec.empty.pure.fn$Li64$Ai64$R",
        "@tz.builtin.Vec.empty.fn$Li64$Crefmut$LMain.Counter$R$Aunit$R",
        "@tz.builtin.Vec.empty.Main.Box$Lfn$Lref$Lstring$R$Ai64$R$R",
      ]) {
        assert.equal(ir.split(`define internal %tz.vec ${symbol}() `).length, 2, `${symbol} is defined once`);
      }
      // One vtable serves both variants of the stored Box.
      assert.equal(
        ir.split('@"tz.vtable.Display[Main.Box[fn[ref[string]->i64]]]" = internal').length,
        2,
        "the vtable of Box<ref string -> i64> is defined once",
      );
    },
  },
  unions: {
    cases: [
      ["shape_area_scaled", [], 24566n],
      ["maybe_number", [], 42n],
      ["maybe_string_length", [], 5n],
      ["color_sum", [], 123n],
      ["constructors", [5n], 3655n],
      ["constructors", [-2n], 2878n],
      ["either", [4n], 8n],
      ["either", [-3n], 6n],
      ["either", [0n], 7n],
      ["guarded", [3n], 7n],
      ["guarded", [10n], 107n],
      ["nested", [5n], 5n],
      ["nested", [0n], 100n],
      ["nested", [-1n], 200n],
      ["containers", [5n], 461513n],
      ["containers", [0n], 460003n],
      ["owned_collections", [4n], 443206n],
      ["owned_collections", [0n], 93206n],
      ["copy_reuse", [1n], 6066n],
      ["copy_reuse", [10n], 33336n],
      ["captured", [3n], 21n],
      ["captured", [5n], 29n],
      ["qualified", [4n], 45n],
      ["qualified", [7n], 75n],
      ["churn", [0n], 0n],
      ["churn", [4n], 34n],
      ["churn", [40000n], 1600226662n],
      ["tag_fact_kernels", [12n], (() => {
        const n = 12n;
        const shapeScore = (i) => i % 3n === 0n ? i * 2n : i % 3n === 1n ? (i + 1n) * 3n : i + (i + 2n);
        const shapeGuarded = (i) => i % 3n === 0n ? (i > 7n ? i * 5n : i * 2n) : i % 3n === 1n ? (i + 1n) * 3n : i + (i + 2n);
        let s1 = 0n, s2 = 0n, s3 = 0n, s4 = 0n, s5 = 0n, s6 = 0n, s7 = 0n, s8 = 0n;
        for (let i = 0n; i < n; i++) {
          const isShape0 = i === 0n;
          s1 += isShape0 ? 0n : shapeScore(i);
          s2 += isShape0 ? 1n : (i % 3n) + 1n;
          const o = !isShape0 && i % 2n === 0n ? i : null;
          const b = !isShape0 && i % 3n === 0n ? i + 10n : null;
          s3 += o ?? 0n;
          s4 += isShape0 ? 0n : shapeGuarded(i);
          s5 += o !== null && b !== null ? o + b : o !== null ? o : b !== null ? b : 1n;
          if (o !== null) s6 += 1n;
          s7 += shapeScore(i);
          s8 += shapeGuarded(i);
        }
        return s1 + s2 * 10n + s3 * 100n + s4 * 1000n + s5 * 10000n + s6 * 100000n + s7 * 1000000n + s8 * 10000000n;
      })()],
    ],
    inspect(ir, header) {
      assert.doesNotMatch(header, /Shape|Maybe|Color|Pick|Tagged/);
      for (const definition of [
        '%"tz.union.Main.Shape" = type { i8, [2 x i64] }',
        '%"tz.union.Main.Color" = type i8',
        '%"tz.union.Main.Pick" = type { i8, i64 }',
        '%"tz.union.Main.Maybe[i64]" = type { i8, i64 }',
        '%"tz.union.Shapes.Shape" = type { i8, double }',
      ]) {
        assert.equal(ir.split(`${definition}\n`).length, 2, `${definition} is defined once`);
      }
      // A union of a nullary case and a string payload is its payload (PM01).
      assert.ok(!ir.includes("tz.union.Main.Maybe[string]"));
      assert.doesNotMatch(ir, /tz\.union\.Main\.Maybe = type/);
      assert.match(ir, /switch i32/);
      // First-class constructors become one hidden function per concrete instance.
      const constructors = ir.match(/^define internal fastcc \S+ @tz\.fn\.\$case\.Main\.Maybe\.Some\.\$mono\.\d+\(/gm) ?? [];
      assert.equal(constructors.length, 2, "Maybe.Some has an i64 and a string constructor function");
    },
  },
  // PM01: union tags take the fewest bytes, and the payload area, niches and field order never change a result.
  value_layout: {
    cases: [],
    inspect(ir, header) {
      assert.doesNotMatch(header, /\b(struct|union)\b/);
      for (const definition of [
        '%"tz.union.Main.Narrow" = type i8',
        '%"tz.union.Main.Mid" = type i8',
        '%"tz.union.Main.Wide" = type i16',
        '%"tz.union.Main.Big" = type { i16, [2 x i64] }',
        '%"tz.union.Main.Shape" = type { i8, [2 x i64] }',
        '%"tz.union.Main.Small" = type { i8, [1 x i8] }',
        '%"tz.union.Main.Wideness" = type { i8, [1 x i128] }',
        '%"tz.union.Main.Rich" = type { i8, [2 x i64] }',
        '%"tz.union.Main.Nested" = type { i8, [3 x i64] }',
        '%"tz.union.Main.Lanes" = type { i8, [2 x i128] }',
      ]) {
        assert.equal(ir.split(`${definition}\n`).length, 2, `${definition} is defined once`);
      }
      // PM01 Phase 2: an option-like union with a string or array payload is its payload and has no type of its own.
      for (const name of ["Main.Alias", "Main.Label", "Maybe.Maybe[string]"]) {
        assert.ok(!ir.includes(`tz.union.${name}"`), `${name} is its payload`);
      }
      assert.match(ir, /\{ ptr null, i64 -1 \}/);
      assert.match(ir, /icmp slt i64 %v\d+, 0/);
      // The native IR: an option of a reference is its pointer. (WebAssembly keeps the tag.)
      assert.ok(!ir.includes("tz.union.Maybe.Maybe[ref[i64]]"));
      assert.match(ir, /icmp eq ptr %v\d+, null/);
      // PM28: nested Maybe<Maybe<string>> reuses the NegativeLength niche (-1 for inner None, -2 for outer None).
      assert.ok(!ir.includes('tz.union.Maybe.Maybe[Maybe.Maybe[string]]"'));
      assert.match(ir, /\{ ptr null, i64 -2 \}/);
    },
  },
  // PM01 Phase 3a: a record that is smaller with its fields sorted by alignment stores them that way. The
  // cases come from the generation block below, which works the results out from the source of the fixture.
  record_layout: {
    cases: [],
    inspect(ir) {
      for (const definition of [
        "%tz.record.Main.Gauge = type { i64, double, i1, i8 }",
        "%tz.record.Main.Keyed = type { i64, i8, i8 }",
        "%tz.record.Main.Spread = type { i64, i32, i8, i8, i1 }",
        "%tz.record.Main.Crate = type { %tz.record.Main.Gauge, i16, i1 }",
        '%"tz.record.Main.Cargo[i64]" = type { i64, i1, i1 }',
        '%"tz.record.Main.Cargo[string]" = type { %tz.string, i1, i1 }',
        // Equal alignments keep their declared order.
        '%"tz.record.Main.Cargo[bool]" = type { i1, i1, i1 }',
        "%tz.record.Main.Ledger = type { %tz.string, %tz.array, i1, i8 }",
        "%tz.record.Main.Rows = type { %tz.array, i1, i8 }",
        "%tz.record.Main.Wide = type { <8 x float>, i8, i8 }",
      ]) {
        assert.equal(ir.split(`${definition}\n`).length, 2, `${definition} is defined once`);
      }
      // The static data of a constant stores each field where the record keeps it: count, ratio, flag, tag.
      assert.match(ir, /constant %tz\.record\.Main\.Gauge \{ i64 42, double 0x4004000000000000, i1 1, i8 7 \}/);
      assert.match(ir, /%tz\.record\.Main\.Spread \{ i64 2, i32 4, i8 1, i8 3, i1 1 \}/);
    },
  },
  stdlib: {
    cases: [
      ["answer", [], 42n],
      ["checked", [5n], 5n],
      ["checked", [0n], 0n],
    ],
    traps: [["checked", [-1n]]],
    inspect(ir, header) {
      assert.match(header, /tz_answer/);
      assert.doesNotMatch(header, /Math|zero|identity/);
      for (const [pattern, definition] of [
        [/^define internal fastcc (?:noundef )?double @tz\.fn\.Math\.zero\(/gm, "Math.zero"],
        [/^define internal fastcc (?:noundef )?double @tz\.fn\.Math\.identity_f64\(/gm, "Math.identity_f64"],
        [/^define internal i64 @tz\.builtin\.unreachable\.i64\(i8 %unit\) noreturn nounwind(?: uwtable)? \{/gm, "unreachable"],
      ]) {
        assert.equal([...ir.matchAll(pattern)].length, 1, `${definition} is defined once`);
      }
    },
  },
  simplify: {
    cases: [
      ["state_sum", [10n], 5510n],
      ["let_cb_pipeline", [10n], 95n],
      ["composed_pipeline", [5n], 50n],
      ["custom_union_chain", [10n], 26n],
      ["custom_union_chain", [-5n], -1n],
      ["custom_union_chain", [60n], -1n],
      ["record_field_fn", [5n], 48n],
      ["over_applied_fn", [17n, 25n], 42n],
      ["eval_order_args", [], 123123n],
      ["eval_order_pipe", [], 123n],
      ["eval_order_over_pipe", [], 12201n],
      ["owned_and_temp_borrows", [4n], 12080408n],
      ["gb84_total", [3n], 6n],
      ["gb84_step", [5n], 5n],
      ["gb84_by_call", [3n], 6n],
      ["gb84_selected", [3n], 6n],
      ["gb84_later", [3n], 6003n],
      ["gb84_lent", [3n], 177n],
      ["gb84_subject", [30n], 1n],
      ["gb84_added", [5n], 1005n],
      ["gb84_element", [5n], 5n],
      ["gb84_word", [5n], 10n],
      ["gb84_drop_order", [3n], 1121n],
      ["gb84_active_pattern", [5n], 5n],
      ["ga70_lent_strings", [0n], 4244n],
      ["ga70_lent_array", [0n], 12n],
      ["ga70_rule_g_payload", [4242n], 4242n],
      ["ga70_by_match", [64n, 100n], 263n],
      ["ga70_pipe_auto_ref", [5n], 53n],
      ["ga70_pipe_ref_temp", [5n], 53n],
      ["ga70_pipe_non_drop_over", [9n], 1n],
      ["ga70_two_lent", [0n], 1212n],
      ["ga70_closure", [5n], 56n],
      ["ga70_staged_order", [1n], 12341433n],
      ["ga70_parse_or", [0n], 1234567n],
      ["ga70_parse_match", [0n], 1234567n],
      ["pipe_block_ref_mut_local", [5n], 15n],
      ["pipe_block_ref_mut_field", [5n], 15n],
      ["pipe_block_ref_mut_element", [5n], 16n],
      ["pipe_block_ref_mut_string", [5n], 10n],
      ["pipe_block_ref_mut_param", [5n], 15n],
      ["pipe_block_implicit_ref_mut", [5n], 15n],
      ["pipe_block_shared_field", [5n], 60150n],
      ["pipe_block_implicit_shared_field", [5n], 60150n],
      ["pipe_block_owned_local", [5n], 60051n],
      ["pipe_block_shared_element", [5n], 80070n],
      ["pipe_block_index_order", [5n], 12008n],
      ["pipe_block_sound_shapes", [5n], 123394n],
      ["ga71_vec_mut", [5n], 5040n],
      ["ga71_composed", [5n], 1407n],
      ["ga71_optional", [5n], 7n],
      ["ga71_pointee", [5n], 11n],
      ["ga71_reborrow_cd", [1n], 4404n],
      ["ga71_reborrow_order", [1n], 46986850n],
      ["cents", [5n, 1n], 500n],
      ["cents", [-5n, 1n], 500n],
      ["item", [2n, 2n], 30n],
      ["item", [3n, 0n], 0n],
      ["gb85_block", [1n], 12n],
      ["gb85_lambda", [1n], 12n],
      ["gb85_known", [1n], 12n],
      ["gb85_branch", [1n], 12n],
      ["gb85_subject", [1n], 12n],
      ["gb85_loop", [1n], 12n],
      ["gb85_fused", [5n], 1020n],
      ["gb87_returned", [5n], 56n],
      ["gb87_piped", [5n], 56n],
      ["gb87_picked", [5n], 56n],
      ["gb87_in_union", [5n], 56n],
      ["gb87_single", [5n], 53n],
      ["gb87_again", [5n], 56n],
      ["gb87_in_record", [5n], 56n],
      ["ga93_total", [2n], 12n],
      ["ga93_two_levels", [5n, 7n], 75705n],
      ["ga93_lambda_two", [5n, 7n], 18025n],
      ["ga93_partial_two", [5n, 7n], 15022n],
      ["ga93_by_variable", [5n, 7n], 75705n],
      ["ga93_by_recursion", [2n], 12n],
      ["ga93_by_never_inlined", [2n], 7n],
      ["ga93_by_partial", [2n], 12n],
      ["ga93_by_three", [3n], 6n],
      ["ga94_a", [6n], 36.0],
      ["ga94_b", [5n], 184n],
      ["ga94_labels", [5n], 6n],
      ["ga94_nested", [9n], 3602n],
      ["ga94_inside", [6n], 14.5],
      ["ga94_after", [6n], 36.0],
      ["ga76_1a", [9n], 9n],
      ["ga76_1a", [2n], 2n],
      ["ga76_1b", [7n], 104n],
      ["ga76_1b", [0n], -1n],
      ["ga76_1c", [5n], 5n],
      ["ga76_1d", [5n], 6n],
      ["ga76_1e", [3n], 19n],
      ["ga76_1f", [3n], 11n],
      ["ga76_1g", [3n], 9n],
      ["ga76_1h", [3n], 19n],
      ["ga76_1i", [3n], 19n],
      ["ga76_between", [20n], 60n],
      ["ga76_fold", [0n], 110n],
      ["ga76_2a", [1000n], 30002n],
      ["ga76_2b", [500n], 1500n],
      ["ga76_2c", [500n], 1500n],
      ["ga76_2d", [1000n], 29002n],
      ["gb34_down", [3n], 3210n],
      ["gb34_b_step", [2n], 1230n],
      ["gb34_b_local", [2n], 1230n],
      ["gb34_b_pipe", [2n], 1230n],
      ["gb34_b_field", [2n], 1230n],
      ["gb34_b_comp", [2n], 1230n],
      ["gb34_b_mutual", [2n], 1230n],
      ["gb34_b_maybe", [2n], 1230n],
      ["gb33_return", [1n], 12n],
      ["gb33_break", [1n], 12n],
      ["gb33_continue", [1n], 12n],
      ["gb33_try_checked", [9223372036854775807n], 12n],
      ["gb33_fn_value_ref", [1n], 12n],
      ["gb33_fn_value_own", [1n], 12n],
      ["gb33_tuple", [1n], 21n],
      ["gb33_record", [1n], 21n],
      ["gb33_pipe_block", [1n], 12n],
      ["gb33_pipe_ret", [1n], 12n],
    ],
    traps: [
      ["trap_second_arg", []],
      ["trap_fn_before_arg", []],
      ["item", [3n, 1n]],
    ],
  },
  maybe_result: {
    cases: [
      ["maybe_some", [], 42n],
      ["maybe_none_short_circuit", [], 42n],
      ["result_ok", [], 42n],
      ["result_error_short_circuit", [], 42n],
      ["propagation_first_owned_error", [], 11n],
      ["propagation_explicit_conversion", [], 42n],
      ["propagation_selected_branch", [1], 42n],
      ["propagation_eager_let", [1n], 42n],
      ["maybe_loop", [0n], 0n],
      ["maybe_loop", [257n], 257n],
      ["result_loop", [0n], 0n],
      ["result_loop", [257n], 257n],
      ["maybe_loop", [40000n], 40000n],
      ["result_loop", [40000n], 40000n],
      ["stopped_loops", [], 42n],
      ["while_and_zero", [], 42n],
      ["while_failure", [], 42n],
      ["owned_loop_failures", [], 12n],
      ["remaining_functions", [], 42n],
      ["defaults", [], 42n],
      ["conversions", [], 42n],
      ["owned", [0n], 0n],
      ["owned", [1n], 20n],
      ["owned", [40000n], 800000n],
      ["copy_snapshot", [], 42n],
      ["borrowed_patterns", [], 24n],
    ],
    traps: [
      ["trap_maybe_get", []],
      ["trap_result_get", []],
      ["trap_result_get_error", []],
      ["trap_string", []],
      ["trap_eager_default", []],
      ["trap_propagation_eager_let", []],
      ["trap_propagation_statement", []],
    ],
    inspect(ir, header) {
      assert.doesNotMatch(header, /Maybe|Result/);
      if (process.env.TSUZURI_SIMPLIFY === "off") {
        assert.match(ir, /@tz\.specialized\./);
      } else {
        assert.doesNotMatch(ir, /@tz\.specialized\./);
      }
      assert.match(ir, /tz\.union\.Maybe\.Maybe\[i64\]/);
      assert.doesNotMatch(ir, /tz\.union\.Maybe\.Maybe\[string\]/);
      assert.match(ir, /tz\.union\.Result\.Result\[string,i64\]/);
    },
  },
  // B13: the standard instances of Maybe and Result against orders, hashes and texts computed here by the rules of
  // `deriving` (A07). A union value is [case index, payload], a record { fields }; NaN is ordered with nothing.
  maybe_result_instances: (() => {
    const compare = (left, right) => {
      if (Array.isArray(left)) return left[0] !== right[0] ? Math.sign(left[0] - right[0]) : left.length === 1 ? 0 : compare(left[1], right[1]);
      if (left.fields) {
        for (const [index, field] of left.fields.entries()) {
          const order = compare(field, right.fields[index]);
          if (order !== 0) return order;
        }
        return 0;
      }
      if (Number.isNaN(left) || Number.isNaN(right)) return undefined;
      return left < right ? -1 : left > right ? 1 : 0;
    };
    const flags = (left, right) => {
      const order = compare(left, right);
      return order === undefined ? 2n : BigInt((order === 0 ? 1 : 2) + (order < 0 ? 4 : 0) + (order <= 0 ? 8 : 0) + (order > 0 ? 16 : 0) + (order >= 0 ? 32 : 0));
    };
    const maybe = (code) => code < 0 ? [0] : [1, code];
    const result = (code) => code < 100 ? [0, code] : [1, code - 100];
    const real = (code) => [0, -0, NaN][code] ?? 1;
    const maybeReal = (code) => code < 0 ? [0] : [1, real(code)];
    const resultReal = (code) => code < 10 ? [0, real(code)] : [1, real(code - 10)];
    const slot = (code) => code === 0 ? [0] : [1, maybeReal(code - 2)];
    const entry = (key, text) => ({ fields: [maybe(key), text < 100 ? [0, `x${text}`] : [1, text - 100]] });
    const pairs = (name, codes, value) => codes.flatMap((left) => codes.map((right) => [name, [BigInt(left), BigInt(right)], flags(value(left), value(right))]));
    const entries = [[-1, 5], [0, 5], [0, 10], [0, 100], [1, 101]];
    const integerHash = (value) => scalarHash(0x13, value, 8);
    const realHash = (code) => scalarHash(0x23, [0n, 0n, 0x7ff8000000000000n][code] ?? 0x3ff0000000000000n, 8);
    const textHashX = hashBytes([...littleEndian(0x53), ...littleEndian(1), ...littleEndian(120, 2)]);
    const texts = ["None", "Some 42", `Some ${quotedLiteral("a\n\"b\"", 0)}`, `Some ${quotedLiteral("x", 2)}`, "Ok 7", `Error ${quotedLiteral("bad", 0)}`,
      'Some (1, "a")', "Some [1, 2]", "Some -1.5", "<Ok Some 3>", "Error 2", 'Entry { key: Some 1, value: Ok "x" }', "Filled Some 2.5"];
    const keys = (count) => {
      const present = [...new Set(Array.from({ length: count }, (_, i) => Math.floor((i % 4) / 2) * 2 + (i % 2)))].sort((a, b) => a - b);
      const none = count === 0 ? -1 : Math.floor((count - 1) / 5) * 5;
      return BigInt(Math.min(count, 5)) * 100000000n + BigInt(none + 1) * 100000n + BigInt(present.reduce((code, index) => code * 10 + index + 1, 0));
    };
    return {
      cases: [
        ...pairs("maybe_order", [-1, 0, 1, 2], maybe),
        ...pairs("result_order", [0, 1, 100, 101], result),
        ...pairs("maybe_real_order", [-1, 0, 1, 2, 3], maybeReal),
        ...pairs("result_real_order", [0, 1, 2, 3, 10, 11, 12, 13], resultReal),
        ...pairs("slot_order", [0, 1, 2, 3, 4, 5], slot),
        ...entries.flatMap((left) => entries.map((right) => ["entry_order", [...left, ...right].map(BigInt), flags(entry(...left), entry(...right))])),
        ...[-1n, 0n, 1n, 42n, max].map((code) => ["hash_maybe", [code], BigInt.asIntN(64, code < 0n ? unionHash(0) : unionHash(1, integerHash(code)))]),
        ...[0n, 7n, 100n, 107n].map((code) => ["hash_result", [code], BigInt.asIntN(64, code < 100n ? unionHash(0, integerHash(code)) : unionHash(1, integerHash(code - 100n)))]),
        ...[-1, 0, 1, 2, 3].map((code) => ["hash_maybe_real", [BigInt(code)], BigInt.asIntN(64, code < 0 ? unionHash(0) : unionHash(1, realHash(code)))]),
        ["hash_entry", [], BigInt.asIntN(64, compositeHash(0x52, [unionHash(1, integerHash(1n)), unionHash(0, textHashX)]))],
        ...texts.map((text, which) => ["display_value", [BigInt(which)], canonicalTextHash(text)]),
        ...[0, 1, 3, 4, 5, 6, 1000].map((count) => ["keys", [BigInt(count)], keys(count)]),
        ["borrowed_operands", [], 42n],
        ["defaults", [], 42n],
      ],
    };
  })(),
  json: {
    cases: [
      ["scene_hash", [], jsonTextHash(JSON.stringify({ name: "a", points: [{ x: 1, y: 0.5 }], shapes: [{ Circle: 2 }, { Rect: [1, 2.5] }, "Empty"], note: null }))],
      ["scene_round_trip", [], 1],
      ["nesting", [1n], -1n], ["nesting", [128n], -1n], ["nesting", [129n], jsonStatus(6, 128)],
      ["nesting", [1000000n], jsonStatus(6, 128)],
      ["object_nesting", [128n], -1n], ["object_nesting", [129n], jsonStatus(6, 128 * 5)],
      ...[0.1, -0, 5e-324, 1.7976931348623157e308, -0, Number("1.000000059604644775390625000000001"),
        Number("123456789012345678901234567890"), undefined, -0, Number("2.2250738585072011e-308")]
        .flatMap((value, index) => value === undefined ? [] : [
          ["number_value", [BigInt(index)], value],
          ["number_sign", [BigInt(index)], Object.is(value, -0) ? -1 : 1],
        ]),
      ["number_status", [0n], -1n], ["number_status", [7n], jsonStatus(9, -1)],
      ["float32_value", [0n], Math.fround(0.1)],
      // 1 + 2^-24 + 1e-33 is above the tie, so f32 rounds up; rounding through f64 would give 1.
      ["float32_value", [5n], 1 + 2 ** -23],
      ["float32_value", [6n], integerToF32(123456789012345678901234567890n)],
      ...[-1n, jsonStatus(9, -1), jsonStatus(10, -1), -2n, -1n, -1n, jsonStatus(9, -1), jsonStatus(10, -1),
        BigInt.asIntN(64, ((1n << 128n) - 1n) % 1000000007n), jsonStatus(10, -1), jsonStatus(9, -1), -128n, jsonStatus(1, 3)]
        .map((expected, index) => ["integer_status", [BigInt(index)], expected]),
      ...[
        [jsonStatus(11, -1), 'json: missing field "y"'], [-1n, null], [jsonStatus(10, -1), "json: expected integer"],
        [jsonStatus(10, -1), "json: expected number"], [jsonStatus(10, -1), "json: expected object"],
        [jsonStatus(12, -1), 'json: unknown case "Square"'], [jsonStatus(10, -1), "json: expected object"], [-1n, null],
        [jsonStatus(10, -1), "json: expected string"], [jsonStatus(10, -1), "json: expected object with one member"],
        [jsonStatus(10, -1), "json: expected string or object"], [jsonStatus(10, -1), "json: expected array of 2"], [-1n, null],
        [jsonStatus(1, 5), "json: syntax error at byte 5"], [jsonStatus(5, 7), 'json: duplicate key "a" at byte 7'],
        [jsonStatus(1, 1), "json: syntax error at byte 1"], [jsonStatus(5, 13), 'json: duplicate key "x" at byte 13'],
      ].flatMap(([expected, text], index) => [
        ["field_rules", [BigInt(index)], expected],
        ["field_messages", [BigInt(index)], text === null ? 0n : jsonTextHash(text)],
      ]),
      ["text_rules", [0n], jsonTextHash(JSON.stringify("\ud800"))],
      ["text_rules", [1n], jsonStatus(13, -1)], ["text_rules", [2n], jsonStatus(8, -1)], ["text_rules", [3n], jsonStatus(8, -1)],
      ["text_rules", [4n], fnv64([0xf0, 0x9f, 0x98, 0x80])],
      ["text_rules", [5n], jsonTextHash(JSON.stringify("\u2028\u007f/\"\\\ud83d\ude00\udc00"))],
      ["text_rules", [6n], jsonTextHash(JSON.stringify(String.fromCharCode(...Array.from({ length: 32 }, (_, index) => index))))],
      // Numbers keep the shortest round-trip text of `str`, unlike JSON.stringify ("0", "10000000").
      ["text_rules", [7n], jsonTextHash("-0")], ["text_rules", [8n], jsonTextHash("1e+7")], ["text_rules", [9n], jsonTextHash("0.1")],
      ["text_rules", [10n], jsonTextHash("[1,null]")], ["text_rules", [11n], jsonTextHash("[1,null,[2,3]]")],
      ["text_rules", [12n], jsonTextHash(`[${-(1n << 127n)},${(1n << 128n) - 1n},true,"é"]`)],
      // Phase 2: maps (objects for string keys, `[key, value]` pairs otherwise), sets, f16, f128, decimals.
      ...['{"a":1,"b":2}', '[[2,"y"],[10,"x"]]', "{}", '{"z":3,"a":2}', '{"Blue":1.5,"Red":65500}', "[1,2.5]", "[3,1]",
        "[0.5,0.1,1e+300,[1.1,-0]]", jsonStatus(5, -1), '{"a":1}', jsonStatus(10, -1), jsonStatus(10, -1), '[[1,"a"],[2,"b"]]',
        jsonStatus(9, -1), "1.234568", jsonStatus(8, -1), '{"Blue":1,"Red":2}', jsonStatus(10, -1)]
        .map((expected, index) => ["container_hash", [BigInt(index)], typeof expected === "string" ? jsonTextHash(expected) : expected]),
      // Map and Set decoding sorts the entries by key: inserting descending keys one by one would be
      // quadratic. WASM has 16 MiB, so the larger inputs run natively (`nativeCases`).
      ["descending", [0n, 50000n], 50000n], ["descending", [1n, 25000n], 25000n], ["descending", [2n, 5000n], 5000n],
      // A repeated key is reported where inserting in document order would find it, in its text there.
      ...[
        ["9", "1", "9", "5", "1"], ["2.0", "1", "2", "1.0"], ["3", "1", "2", "1", "3"], ["10", "2", "1e1", "2.0"], ["3", "1", "03", "001"],
      ].map((texts) => [jsonStatus(5, -1), duplicateMessage(texts, Number)])
        .concat([[jsonStatus(5, -1), duplicateMessage(['"Red"', '"Blue"', '"Green"', '"Blue"', '"Red"'])],
          [jsonStatus(5, -1), duplicateMessage(["4", "8", "8", "4"], Number)], [jsonStatus(10, -1), "json: expected integer"], [-1n, null], [-1n, null], [-1n, null]])
        .flatMap(([expected, text], index) => [
          ["duplicate_status", [BigInt(index)], expected],
          ["duplicate_message", [BigInt(index)], text === null ? 0n : jsonTextHash(text)],
        ]),
      ["scattered_message", [50000n], jsonTextHash(duplicateMessage(scattered(50000).map(String), Number))],
      // `@json` names of fields and cases.
      ["renamed", [0n], jsonTextHash('[{"created":{"user_id":7,"display name":"Ann","email":null}},{"deleted":7},"Reset"]')],
      ["renamed", [1n], jsonTextHash('[{"created":{"user_id":1,"display name":"B","email":null}},"Reset"]')],
      ["renamed", [2n], jsonStatus(12, -1)], ["renamed", [3n], jsonStatus(11, -1)],
      ["renamed_message", [], jsonTextHash('json: missing field "user_id"')],
      // Pretty printing is JSON.stringify(value, null, indent), with the indent clamped to 0..10.
      ...[-1, 0, 1, 2, 4, 10, 11, 100].map((indent) => ["pretty", [BigInt(indent)],
        jsonTextHash(JSON.stringify(JSON.parse('{"a":[1,{"b":[]},{}],"c":"d","e":{"f":null}}'), null, indent))]),
      // The incremental writer and its misuses.
      ["writer_check", [-1n], jsonTextHash(`{"a":[null,true,1.50,{"x":[]}],${JSON.stringify("b\n")}:${JSON.stringify('x"y\ud800')}}`)],
      ...[jsonStatus(1, 1), jsonStatus(1, 1), jsonStatus(2, 5), jsonStatus(1, 4), jsonStatus(1, 1), jsonStatus(2, 0), jsonStatus(1, 5), jsonStatus(1, 0)]
        .map((expected, index) => ["writer_check", [BigInt(index)], expected]),
      // The pull parser: events, then `|` and the status of the error (the same kind and offset as `parse`).
      ...[" { Ka=a [ N1@8 SxA! T Z { } ] Kb { Kc N-2.5e3@50 } } $", ` { Ka=a N1@5 Ka=a [ N1@12|${jsonStatus(5, 7)}`,
        ` [ N1@1 N2@4|${jsonStatus(2, 5)}`, ` { Kk N1@5 Kk N2@12|${jsonStatus(5, 8)}`, ` [ ]|${jsonStatus(1, 3)}`, " Sété! $",
        ` { Ka=a { Kb N1@10 Kb N2@16|${jsonStatus(5, 12)}`, `${" [".repeat(128)}|${jsonStatus(6, 128)}`]
        .map((expected, index) => ["stream_events", [BigInt(index)], jsonTextHash(expected)]),
    ],
    nativeCases: [
      ["too_large", [], jsonStatus(7, 0)],
      ["descending", [0n, 200000n], 200000n], ["descending", [1n, 200000n], 200000n], ["descending", [2n, 100000n], 100000n],
      ["scattered_message", [200000n], jsonTextHash(duplicateMessage(scattered(200000).map(String), Number))],
    ],
    inspect(ir) {
      assert.match(ir, /define internal [^\n]*@tz\.fn\.Json\.parse\(/);
      assert.doesNotMatch(ir, /@printf|@strtod|@strtof|@snprintf/);
    },
  },
  cbor: {
    cases: [
      ...["00", "17", "1818", "1b000000e8d4a51000", "1bffffffffffffffff", "c249010000000000000000", "3bffffffffffffffff",
        "c349010000000000000000", "3903e7", "f90000", "f98000", "fb3ff199999999999a", "f93e00", "f97bff", "fa47c35000", "fa7f7fffff",
        "fb7e37e43c8800759c", "f90001", "f90400", "fbc010666666666666", "83f4f5f6", "69c3bce6b0b4f0908591", "8301820203820405",
        "98190102030405060708090a0b0c0d0e0f101112131415161718181819", "a26161016162820203", "a56161614161626142616361436164614461656145",
        "a361610361620162616102", "f98000", "f95640", jsonStatus(9, -1), jsonStatus(13, -1), `c25101${"00".repeat(16)}`, "fb0000000000000001"]
        .map((expected, index) => ["encode_hash", [BigInt(index)], typeof expected === "string" ? fnv64(hexBytes(expected)) : expected]),
      ...["18446744073709551615", "-18446744073709551616", "18446744073709551616", "-18446744073709551617", "5.960464477539063e-8", "100000",
        "1.1", "-0", '{"a":1,"b":[2,3]}', '["a",{"b":"c"}]', JSON.stringify("\ud800\udd51"), "0", '{"b":1,"a":1}',
        jsonStatus(8, 0), jsonStatus(8, 0), jsonStatus(15, 0), jsonStatus(15, 0), jsonStatus(15, 0), jsonStatus(15, 0), jsonStatus(15, 0),
        jsonStatus(5, 4), jsonStatus(2, 2), jsonStatus(2, 1), jsonStatus(1, 0), jsonStatus(1, 0), jsonStatus(1, 0), jsonStatus(15, 0),
        jsonStatus(14, 0), jsonStatus(15, 1), jsonStatus(1, 1), jsonStatus(2, 9), jsonStatus(2, 5), "0", "5e-324", "1"]
        .map((expected, index) => ["decode_hash", [BigInt(index)], typeof expected === "string" ? jsonTextHash(expected) : expected]),
      ["nesting", [127n], -1n], ["nesting", [128n], jsonStatus(6, 128)], ["nesting", [1000000n], jsonStatus(6, 128)],
      ["scene_round_trip", [], 1],
      ["scene_hash", [], fnv64(cborMap([
        ["name", cborText("a")],
        ["points", cborArray([cborMap([["x", [0x01]], ["y", hexBytes("f93800")]]), cborMap([["x", [0x21]], ["y", hexBytes("f98000")]])])],
        ["shapes", cborArray([cborMap([["Circle", [0x02]]]), cborMap([["Rect", cborArray([[0x01], hexBytes("f94100")])]]), cborText("Empty")])],
        ["note", cborText("é")],
        ["big", [0xc2, 0x50, ...Array(16).fill(0xff)]],
      ]))],
      // Map and Set decoding from CBOR sorts the entries by key (see the json suite).
      ["descending", [0n, 50000n], 50000n], ["descending", [1n, 25000n], 25000n],
      ["duplicate_message", [0n], jsonTextHash(duplicateMessage(["9", "1", "9", "5", "1"], Number))],
      ["duplicate_message", [50000n], jsonTextHash(duplicateMessage(scattered(50000).map(String), Number))],
      // Every integer of at most 4096 digits round-trips; a bignum decodes only within that limit
      // (PR #17 review). The digit counts come from BigInt, not from the compiler.
      ...[[1n, 0n], [21n, 0n], [21n, 1n], [4096n, 0n], [4096n, 1n]].map(([digits, sign]) => ["bignum_round_trip", [digits, sign], 1n]),
      ["bignum_round_trip", [4097n, 0n], 2n],
      ...[1700n, 1701n, 1702n].map((length) => ["bignum_bytes", [length],
        length <= 1701n && ((1n << (8n * length)) - 1n).toString().length <= 4096 ? 1n : jsonStatus(9, 0)]),
    ],
    nativeCases: [
      ["descending", [0n, 200000n], 200000n], ["descending", [1n, 200000n], 200000n],
      ["duplicate_message", [200000n], jsonTextHash(duplicateMessage(scattered(200000).map(String), Number))],
    ],
  },
  // D18: Bytes.load_* and Bytes.store_* against a JavaScript model of the bytes: the word of W bytes at a position in
  // little-endian or big-endian order, after one check W <= length and 0 <= position <= length - W.
  bytes: (() => {
    const widths = [2, 2, 4, 4, 8, 8];
    const pattern = (seed, length) => Array.from({ length }, (_, index) => (index * 37 + seed) % 256);
    const checksum = (bytes) => bytes.reduce((total, byte, index) => total + BigInt(index + 1) * BigInt(byte), 0n);
    // The word as an unsigned number; the exports return its bits as an i64.
    const read = (kind, bytes, position) => {
      const word = bytes.slice(position, position + widths[kind]);
      return (kind % 2 === 1 ? word : word.reverse()).reduce((value, byte) => (value << 8n) | BigInt(byte), 0n);
    };
    const write = (kind, bytes, position, value) => {
      const word = Array.from({ length: widths[kind] }, (_, index) => Number((BigInt.asUintN(64, value) >> BigInt(8 * index)) & 255n));
      (kind % 2 === 1 ? word.reverse() : word).forEach((byte, index) => { bytes[position + index] = byte; });
      return bytes;
    };
    const values = [0x0123456789abcdefn, -1n, 0n, BigInt.asIntN(64, 0x8000000000000001n), 0x7fn, -0x5a5a5a5a5a5a5a5bn];
    const kinds = [0, 1, 2, 3, 4, 5];
    // Every position of arrays of exactly W, 9 and 17 bytes: the first, the odd (unaligned) and the last, length - W.
    const shapes = kinds.flatMap((kind) => [widths[kind], 9, 17].flatMap((length) =>
      Array.from({ length: length - widths[kind] + 1 }, (_, position) => [kind, position, length])));
    const subjectLast = (position) => {
      const bytes = pattern(11, 16);
      write(3, bytes, position, read(2, bytes, position + 4));
      write(0, bytes, position + 8, 0xbeefn);
      write(4, bytes, 8, read(5, bytes, 0));
      return checksum(bytes) + read(1, pattern(11, 8), 6);
    };
    // Out of range: negative, one past the last position, the length, the extremes of i64 (no wrap-around), and
    // arrays shorter than the word, also through a slice.
    const outside = (kind) => {
      const width = BigInt(widths[kind]);
      return [[-1n, 16n], [16n - width + 1n, 16n], [16n, 16n], [max, 16n], [min, 16n], [1n << 62n, 16n], [max - width + 2n, 16n],
        [0n, 0n], [0n, width - 1n], [-1n, width - 1n]];
    };
    return {
      trapKind: "index out of bounds",
      cases: [
        ...shapes.map(([kind, position, length]) => ["load", [kind, position, length].map(BigInt),
          BigInt.asIntN(64, read(kind, pattern(11, length), position))]),
        ...shapes.map(([kind, position, length], index) => {
          const value = values[index % values.length];
          return ["store", [BigInt(kind), BigInt(position), BigInt(length), value], checksum(write(kind, pattern(11, length), position, value))];
        }),
        ...shapes.filter((_, index) => index % 3 === 0).map(([kind, position, length], index) => {
          const value = values[index % values.length];
          return ["round_trip", [BigInt(kind), BigInt(position), BigInt(length), value], BigInt.asIntN(64, BigInt.asUintN(8 * widths[kind], value))];
        }),
        // The slice from 5 of 17 bytes: its positions count from byte 5.
        ...kinds.flatMap((kind) => Array.from({ length: 12 - widths[kind] + 1 }, (_, position) => [
          ["load_slice", [kind, 5, position, 17].map(BigInt), BigInt.asIntN(64, read(kind, pattern(11, 17), 5 + position))],
          ["store_slice", [BigInt(kind), 5n, BigInt(position), 17n, values[position % values.length]],
            checksum(write(kind, pattern(11, 17), 5 + position, values[position % values.length]))],
        ]).flat()),
        ...[[0n, 0x01020304n], [3n, 0xa1b2c3d4n], [5n, -1n]].map(([position, value]) => {
          const low = BigInt.asUintN(32, value);
          const swapped = ((low & 0xffn) << 24n) | ((low & 0xff00n) << 8n) | ((low >> 8n) & 0xff00n) | (low >> 24n);
          return ["swapped", [position, value], swapped];
        }),
        ...[0, 1, 2, 3, 4, 5, 6].map((position) => ["subject_last", [BigInt(position)], subjectLast(position)]),
        ...kinds.map((kind) => {
          const written = pattern(161, 16);
          return ["store_trap", [BigInt(kind), 0n, 161n], checksum(write(kind, written, 0, 0n))];
        }),
      ],
      traps: [
        ...kinds.flatMap((kind) => outside(kind).flatMap(([position, length]) => [
          ["load", [BigInt(kind), position, length]],
          ["store", [BigInt(kind), position, length, -1n]],
        ])),
        ...kinds.flatMap((kind) => [
          ["load_slice", [BigInt(kind), 5n, BigInt(12 - widths[kind] + 1), 17n]],
          ["store_slice", [BigInt(kind), 5n, BigInt(12 - widths[kind] + 1), 17n, -1n]],
          ["store_slice", [BigInt(kind), 5n, -1n, 17n, -1n]],
          ["store_trap", [BigInt(kind), BigInt(16 - widths[kind] + 1), 161n]],
        ]),
        // The value is computed before the check: its division traps first.
        ["order", [-1n, 0n], "integer division by zero"],
        ["order", [0n, 0n], "integer division by zero"],
      ],
      inspect(ir) {
        // One check of the whole word, then one unaligned access, swapped only for big-endian (every target is
        // little-endian); a store writes after its check. Each intrinsic is declared once.
        for (const [kind, name] of ["u16_le", "u16_be", "u32_le", "u32_be", "u64_le", "u64_be"].entries()) {
          const bits = widths[kind] * 8;
          const swap = kind % 2 === 1 ? 1 : 0;
          for (const store of [false, true]) {
            const header = `@tz.builtin.Bytes.${store ? "store" : "load"}_${name}(`;
            const body = ir.split("\n}\n").find((text) => text.includes(`define internal ${store ? "i8" : `i${bits}`} ${header}`)) ?? "";
            const slice = store ? "%arg2" : "%arg1";
            assert.match(body, new RegExp(`icmp uge i64 %v\\d+, ${bits / 8}\\n.*sub i64 %v\\d+, ${bits / 8}\\n.*icmp ule i64 %arg0, %v\\d+`), header);
            assert.equal(body.match(trapCall())?.length, 1, header);
            assert.match(body, new RegExp(`getelementptr inbounds i8, ptr %v\\d+, i64 %arg0`), header);
            assert.ok(body.includes(`extractvalue %tz.array ${slice}, 1`), header);
            const access = store ? new RegExp(`store i${bits} %(arg1|v\\d+), ptr %v\\d+, align 1`, "g") : new RegExp(`load i${bits}, ptr %v\\d+, align 1`, "g");
            assert.equal(body.match(access)?.length, 1, header);
            assert.equal(body.match(new RegExp(`call i${bits} @llvm\\.bswap\\.i${bits}\\(`, "g"))?.length ?? 0, swap, header);
            if (store) assert.ok(body.search(/br i1 %v\d+, label/) < body.search(access), `${header}: the check comes before the write`);
          }
        }
      },
    };
  })(),
  // D25: `Bytes.find`, `find_byte_from`, `find_byte2`, `find_byte3`, `rfind_byte`, `find_slice` and `rfind_slice`.
  // Every expected checksum comes from the plain JavaScript searches below over the data of
  // tests/fixtures/bytes_search/Main.tz; with TSUZURI_TEST_WASM_SIMD=1 the WebAssembly builds read vectors too.
  bytes_search: (() => {
    const letter = (base, letters, seed, index) => (base + (index * index * 7 + index * 3 + seed) % letters) % 256;
    const data = (base, letters, seed, length) => Array.from({ length }, (_, index) => letter(base, letters, seed, index));
    const step = (total, position) => (total * 31 + position + 2) % 1000000007;
    const first = (bytes, targets, start) => {
      for (let index = Math.max(start, 0); index < bytes.length; index++) if (targets.includes(bytes[index])) return index;
      return -1;
    };
    const last = (bytes, target) => {
      for (let index = bytes.length - 1; index >= 0; index--) if (bytes[index] === target) return index;
      return -1;
    };
    const at = (needle, bytes, offset) => needle.every((byte, index) => bytes[offset + index] === byte);
    const find = (needle, bytes) => {
      for (let offset = 0; offset <= bytes.length - needle.length; offset++) if (at(needle, bytes, offset)) return offset;
      return -1;
    };
    const rfind = (needle, bytes) => {
      for (let offset = bytes.length - needle.length; offset >= 0; offset--) if (at(needle, bytes, offset)) return offset;
      return -1;
    };
    const byteScan = (kind, offset, base, letters) => {
      const bytes = data(base, letters, 7, offset + 216);
      let total = 0;
      for (let length = 0; length <= 200; length++) {
        const view = bytes.slice(offset, offset + length);
        for (let target = 0; target <= letters; target++) {
          const [a, b, c] = [0, 1, 3].map((delta) => (base + target + delta) % 256);
          const start = (length * target) % (length + 3) - 1;
          total = step(total, [first(view, [a], 0), last(view, a), first(view, [a, b], 0), first(view, [a, b, c], 0),
            first(view, [a], start)][kind]);
        }
      }
      return BigInt(total);
    };
    const sliceScan = (kind, offset, base, letters) => {
      const bytes = data(base, letters, 11, offset + 216);
      let total = 0;
      for (let length = 0; length <= 200; length++) {
        const view = bytes.slice(offset, offset + length);
        for (const size of [0, 1, 2, 3, 4, 7, 16, 17, 33, 65]) for (const from of [0, 5, 64, 150]) for (let variant = 0; variant < 3; variant++) {
          const needle = Array.from({ length: size }, (_, index) => variant === 1 && index === size - 1 ? (base + letters) % 256
            : variant === 2 ? bytes[from + index % 3] : bytes[from + index]);
          total = step(total, kind === 0 ? find(needle, view) : rfind(needle, view));
        }
      }
      return BigInt(total);
    };
    // The bytes around 0x00, 0x7F/0x80 and 0xFF, dense (2 to 4 letters) and sparse (64 and 200 letters), from slices at
    // offsets that are not a multiple of 16 too.
    const byteShapes = [[0, 254, 4], [1, 126, 4], [3, 0, 64], [15, 97, 3], [16, 128, 200]];
    const sliceShapes = [[0, 97, 2], [1, 97, 4], [7, 254, 3], [16, 120, 16]];
    const m = 524288n, n = 4194304n;
    // tests/fixtures/bytes_search/Main.tz `periodic`: the position of the only occurrence, or -1, by construction.
    const periodic = [[-1n, -1n], [-1n, -1n], [n - m, n - m], [0n, 0n], [-1n, -1n], [4n * m, 4n * m]];
    return {
      wasmMemory: 32 * 1024 * 1024,
      cases: [
        ...[0, 1, 2, 3, 4].flatMap((kind) => byteShapes.map((shape) => ["byte_scan", [kind, ...shape].map(BigInt), byteScan(kind, ...shape)])),
        ...[0, 1].flatMap((kind) => sliceShapes.map((shape) => ["slice_scan", [kind, ...shape].map(BigInt), sliceScan(kind, ...shape)])),
        ...periodic.flatMap((positions, shape) => positions.map((position, reverse) => ["periodic", [BigInt(shape), BigInt(reverse)], position])),
      ],
      traps: [],
      inspect(ir) {
        // Each search reads 16-byte vectors natively and has no bounds check, trap or allocation of its own.
        for (const name of ["find", "find_from", "find_byte2", "find_byte3", "rfind", "find_sub", "rfind_sub"]) {
          const header = `@tz.builtin.Bytes.${name}(`;
          const body = ir.split("\n}\n").find((text) => text.includes(`define internal %"tz.union.Maybe.Maybe[i64]" ${header}`)) ?? "";
          assert.match(body, /load <16 x i8>, ptr %v\d+, align 1/, header);
          assert.match(body, /call i1 @llvm\.vector\.reduce\.or\.v16i1\(/, header);
          assert.doesNotMatch(body, /@llvm\.trap|@tz\.(trap\.fail|alloc|realloc|free)\(/, header);
        }
      },
    };
  })(),
  // D20: Bytes ASCII integer parsing, digit counting, and formatting directly on byte slices against independent JS BigInt references.
  bytes_ascii: (() => {
    const samples = [
      "", "0", "-0", "+0", "1", "-1", "+1", "-", "+",
      "9223372036854775807", "+9223372036854775807", "9223372036854775808",
      "-9223372036854775808", "-9223372036854775809",
      "18446744073709551615", "+18446744073709551615", "18446744073709551616",
      "184467440737095516150", "99999999999999999999",
      "000000000000000000000042", "-0000000000000000000009223372036854775808",
      "00000000000000000000018446744073709551615", "00000000000000000000018446744073709551616",
      " 42", "42 ", "1_000", "42abc", "-42abc",
      "9223372036854775808abc", "18446744073709551616abc",
      "--1", "+-1", "-+1", "0x10", "0X10",
      "deadBEEF", "ffffffffffffffff", "FFFFFFFFFFFFFFFF", "10000000000000000",
      "00000000000000000000ffffffffffffffff", "10000000000000000xyz",
      "fFf\r\n", "key=-12345;len=67890;hex=aBc9!", "\xff1",
    ];
    const u64Max = (1n << 64n) - 1n;
    const readRef = (kind, text, start) => {
      if (start < 0 || start >= text.length) return null;
      const slice = text.slice(start);
      const regex = kind === 0 ? /^[+-]?[0-9]+/ : kind === 1 ? /^\+?[0-9]+/ : /^[0-9a-fA-F]+/;
      const match = regex.exec(slice);
      if (!match) return null;
      const raw = match[0];
      const value = kind === 2 ? BigInt("0x" + raw) : BigInt(raw);
      if (kind === 0 && (value < min || value > max)) return null;
      if (kind !== 0 && (value < 0n || value > u64Max)) return null;
      return [BigInt.asIntN(64, value), BigInt(start + raw.length)];
    };
    const parseRef = (kind, text) => {
      const result = readRef(kind, text, 0);
      return result && result[1] === BigInt(text.length) ? result[0] : null;
    };
    const pattern = (seed, length) => Array.from({ length }, (_, index) => (index * 37 + seed) % 256);
    const checksum = (bytes) => bytes.reduce((total, byte, index) => total + BigInt(index + 1) * BigInt(byte), 0n);
    const textOf = (kind, bits) => {
      if (kind === 0) return BigInt.asIntN(64, bits).toString(10);
      const u = BigInt.asUintN(64, bits);
      if (kind === 1) return u.toString(10);
      if (kind === 2) return u.toString(16);
      return u.toString(16).toUpperCase();
    };
    const writeRef = (kind, pos, length, bits) => {
      const buf = pattern(19, length);
      const text = textOf(kind, bits);
      for (let i = 0; i < text.length; ++i) buf[pos + i] = text.charCodeAt(i);
      return BigInt(pos + text.length) * 1000000000n + checksum(buf);
    };
    const signedValues = [0n, 1n, -1n, 9n, -9n, 10n, -10n, 99n, -99n, 100n, -100n, 999n, 1000n,
      99999n, 100000n, 999999999n, 1000000000n, 9999999999n, 10000000000n,
      999999999999999n, 1000000000000000n, 999999999999999999n, 1000000000000000000n,
      max, max - 1n, min, min + 1n];
    const unsignedValues = [0n, 1n, 9n, 10n, 15n, 16n, 99n, 100n, 255n, 256n, 99999n, 100000n,
      0xdeadbeefn, 9999999999n, 10000000000n, 9999999999999999999n, 10000000000000000000n,
      0x0fffffffffffffffn, 0x1000000000000000n, u64Max - 1n, u64Max].map((v) => BigInt.asIntN(64, v));
    return {
      trapKind: "index out of bounds",
      cases: [
        ...samples.flatMap((text, which) => [0, 1, 2].flatMap((kind) => {
          const parsed = parseRef(kind, text);
          const read0 = readRef(kind, text, 0);
          return [
            ["parse_ok", [BigInt(kind), BigInt(which)], parsed === null ? 0n : 1n],
            ...(parsed === null ? [] : [["parse_val", [BigInt(kind), BigInt(which)], parsed]]),
            ["read_next", [BigInt(kind), BigInt(which), 0n], read0 === null ? -1n : read0[1]],
            ...(read0 === null ? [] : [["read_val", [BigInt(kind), BigInt(which), 0n], read0[0]]]),
          ];
        })),
        // Non-zero offsets and out-of-range offsets on read_* (must return None, never trap).
        ...[
          [0, 42, 4], [1, 42, 15], [2, 42, 25], [2, 43, 1],
          [0, 42, -1], [0, 42, 30], [0, 42, 999], [1, 0, 0], [2, 42, -100],
        ].flatMap(([kind, which, start]) => {
          const res = readRef(kind, samples[which], start);
          return [
            ["read_next", [BigInt(kind), BigInt(which), BigInt(start)], res === null ? -1n : res[1]],
            ...(res === null ? [] : [["read_val", [BigInt(kind), BigInt(which), BigInt(start)], res[0]]]),
          ];
        }),
        ...[[0, min], [1, max], [2, min]].map(([kind, start]) =>
          ["read_next", [BigInt(kind), 42n, start], -1n]),
        // Exact digit counts across all widths 1..=20 (decimal) and 1..=16 (hex).
        ...signedValues.map((v) => ["digits_i64", [v], BigInt(v.toString(10).length)]),
        ...unsignedValues.map((v) => ["digits_u64", [v], BigInt(BigInt.asUintN(64, v).toString(10).length)]),
        ...unsignedValues.map((v) => ["digits_hex", [v], BigInt(BigInt.asUintN(64, v).toString(16).length)]),
        // Exact-capacity writes match `str` / format spec byte-for-byte and round-trip through parse.
        ...signedValues.map((v) => ["write_matches_format", [0n, v], BigInt(textOf(0, v).length)]),
        ...unsignedValues.flatMap((v) => [1, 2, 3].map((kind) =>
          ["write_matches_format", [BigInt(kind), v], BigInt(textOf(kind, v).length)])),
        // Offset writes inside patterned buffers preserve untouched bytes before and after.
        ...[
          [0, 0, 20, min], [0, 4, 24, min], [0, 3, 22, max], [0, 5, 6, 0n],
          [1, 0, 20, -1n], [1, 4, 24, -1n], [1, 2, 3, 0n],
          [2, 0, 16, -1n], [2, 5, 21, -1n], [2, 3, 11, 0xdeadbeefn],
          [3, 0, 16, -1n], [3, 5, 21, -1n], [3, 3, 11, 0xdeadbeefn],
        ].map(([kind, pos, len, bits]) =>
          ["write_at", [BigInt(kind), BigInt(pos), BigInt(len), bits], writeRef(kind, pos, len, bits)]),
      ],
      traps: [
        // 1 byte short of exact capacity, empty buffer, negative position, and i64::MAX wrap-around.
        ["write_at", [0n, 0n, 19n, min]],
        ["write_at", [0n, 1n, 20n, min]],
        ["write_at", [0n, 0n, 0n, 0n]],
        ["write_at", [0n, -1n, 24n, 0n]],
        ["write_at", [0n, min, 24n, 0n]],
        ["write_at", [0n, max, 24n, 0n]],
        ["write_at", [1n, 0n, 19n, -1n]],
        ["write_at", [1n, 5n, 24n, -1n]],
        ["write_at", [1n, -1n, 24n, 0n]],
        ["write_at", [1n, max, 24n, 0n]],
        ["write_at", [2n, 0n, 15n, -1n]],
        ["write_at", [2n, 9n, 24n, -1n]],
        ["write_at", [2n, -1n, 24n, 0n]],
        ["write_at", [3n, 0n, 15n, -1n]],
        ["write_at", [3n, 9n, 24n, -1n]],
        ["write_at", [3n, max, 24n, 0n]],
      ],
    };
  })(),
  // D31: ByteWriter (Vec<ubyte>, SliceWriter, SIMD HTML/JSON/URL escaping, f64/f64_fixed) against JS references.
  byte_writer: (() => {
    const samples = [
      "",
      "plain ascii text without any escapes across 64 bytes 0123456789abcdef",
      "&<>\"'",
      "0123456789abcde&0123456789abcde<0123456789abcde>",
      "line1\nline2\r\n\t\"quoted\"\\slash\b\f",
      "https://example.com/search?q=a b+c&lang=ja~_.-",
      "hello+world%20%2f%2F%7e%3D%2B",
      "日本語と😀絵文字 & <\"'>",
    ];
    const htmlEsc = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;").replace(/'/g, "&#39;");
    const jsonEsc = (s) => JSON.stringify(s).slice(1, -1);
    const urlEnc = (s) => [...Buffer.from(s, "utf8")].map((b) =>
      ((b >= 0x41 && b <= 0x5a) || (b >= 0x61 && b <= 0x7a) || (b >= 0x30 && b <= 0x39)
        || b === 0x2d || b === 0x2e || b === 0x5f || b === 0x7e)
        ? String.fromCharCode(b) : `%${b.toString(16).toUpperCase().padStart(2, "0")}`).join("");
    const urlDec = (s, plusSpace) => {
      const src = plusSpace ? s.replace(/\+/g, " ") : s;
      const out = [];
      for (let i = 0; i < src.length; ) {
        if (src[i] === "%") {
          out.push(Number.parseInt(src.slice(i + 1, i + 3), 16));
          i += 3;
        } else {
          for (const b of Buffer.from(src[i], "utf8")) out.push(b);
          i += 1;
        }
      }
      return Buffer.from(out);
    };
    const hashStr = (s) => BigInt.asIntN(64, fnv64(Buffer.from(s, "utf8")));
    const hashBuf = (b) => BigInt.asIntN(64, fnv64(b));
    const controls = Array.from({ length: 32 }, (_, i) => String.fromCharCode(i)).join("");
    const controlsHash = hashStr(jsonEsc(controls));
    const floatCases = [
      [0, -1, "0"], [1, -1, "-0"], [2, -1, "3.141592653589793"], [3, -1, "-19.95"],
      [4, -1, "nan"], [5, -1, "inf"], [6, -1, "-inf"],
      [0, 2, "0.00"], [1, 2, "-0.00"], [2, 4, "3.1416"], [3, 2, "-19.95"],
      [4, 2, "nan"], [5, 2, "inf"], [6, 2, "-inf"],
      [7, 1, "1.2"], [8, 1, "1.4"], // exact round-to-nearest-even midpoints
      [0, 0, "0"], [3, 0, "-20"],
    ];
    return {
      cases: [
        ...samples.flatMap((text, which) => [
          ["escape_hash", [0n, BigInt(which)], hashStr(htmlEsc(text))],
          ["escape_hash", [1n, BigInt(which)], hashStr(jsonEsc(text))],
          ["escape_hash", [2n, BigInt(which)], hashStr(urlEnc(text))],
          ["slice_escape_hash", [0n, BigInt(which)], hashStr(htmlEsc(text))],
          ["slice_escape_hash", [1n, BigInt(which)], hashStr(jsonEsc(text))],
          ["slice_escape_hash", [2n, BigInt(which)], hashStr(urlEnc(text))],
        ]),
        ["escape_hash", [3n, 6n], hashBuf(urlDec(samples[6], false))],
        ["escape_hash", [4n, 6n], hashBuf(urlDec(samples[6], true))],
        ["escape_hash", [3n, 1n], hashBuf(urlDec(samples[1], false))],
        ["escape_hash", [4n, 0n], hashBuf(urlDec(samples[0], true))],
        ["json_controls_hash", [0n], controlsHash],
        ["json_controls_hash", [1n], controlsHash],
        ...[0n, 1n, 2n, 3n, 4n].map((which) => ["url_decode_invalid", [which], 1n]),
        ...floatCases.map(([which, prec, expected]) =>
          ["float_hash", [BigInt(which), BigInt(prec)], hashStr(expected)]),
      ],
      traps: [
        ["bad_precision", [-1n]],
        ["bad_precision", [4097n]],
      ],
    };
  })(),
  // F18: @inline, @inline(always), @inline(never), and @cold across generics, recursion, function
  // values, const def, and traps at -O0 and -O3 on native and WebAssembly.
  inline_attributes: {
    cases: [
      ...[-7n, -1n, 0n, 1n, 5n, 12n, 31n].map((x) => {
        if (x < 0n) return ["compute_all", [x], -((-x) * 100n + 7n)];
        const a = x * 7n + 6n;
        const b = (x * 13n + 5n) + (3n * 13n + 5n);
        const c = x * 11n - 9n;
        const d = (x + x) + (x + x);
        const m = x % 8n;
        const tri = (m * (m + 1n)) / 2n;
        const par = (x % 16n) % 2n === 0n ? 1n : 0n;
        const e = tri + par + (x * 4n + 1n) + 41n;
        return ["compute_all", [x], a + b + c + d + e];
      }),
      ["check_div", [0n, 42n, 6n], 7n],
      ["check_div", [1n, 42n, 6n], 7n],
    ],
    traps: [
      ["check_div", [0n, 42n, 0n]],
      ["check_div", [1n, 42n, 0n]],
      ["check_div", [0n, min, -1n]],
      ["check_div", [1n, min, -1n]],
    ],
    inspect(ir) {
      assert.match(ir, /define internal fastcc (?:noundef )?i64 @tz\.fn\.Main\.hinted_mix\([^\n]*\) nounwind[^{]* inlinehint/);
      assert.match(ir, /define internal fastcc (?:noundef )?i64 @tz\.fn\.Main\.hot_step\([^\n]*\) nounwind[^{]* alwaysinline/);
      assert.match(ir, /define internal fastcc (?:noundef )?i64 @tz\.fn\.Main\.outline_step\([^\n]*\) nounwind[^{]* noinline/);
      assert.match(ir, /define internal fastcc (?:noundef )?i64 @tz\.fn\.Main\.cold_branch\([^\n]*\) nounwind[^{]* noinline cold/);
      assert.match(ir, /define internal fastcc (?:noundef )?i64 @"?tz\.fn\.Main\.generic_twice\.\$mono\.\d+"?\([^\n]*\) nounwind[^{]* alwaysinline/);
      assert.match(ir, /define internal fastcc (?:noundef )?double @"?tz\.fn\.Main\.generic_twice\.\$mono\.\d+"?\([^\n]*\) nounwind[^{]* alwaysinline/);
      assert.match(ir, /define internal fastcc (?:noundef )?i64 @tz\.fn\.Main\.tri_sum\([^\n]*\) nounwind[^{]* inlinehint/);
      assert.doesNotMatch(ir, /define [^\n]*@tz_compute_all\([^\n]*\)[^{]*(alwaysinline|noinline|inlinehint| cold)/);
    },
  },
  display_parse: {
    cases: [
      ["displays", [], 1],
      ["text_copy", [], 20n],
      ["parse_numbers", [], 42n],
      ["parse_bool", [], 1],
      ["malformed", [], 1],
      ["round_f64", [0.1], 0.1],
      ["round_f32", [Math.fround(0.1)], Math.fround(0.1)],
      ["custom", [0n], 0n],
      ["custom", [1n], 10n],
      ["custom", [40000n], 400000n],
    ],
    inspect(ir) {
      assert.match(ir, /@tsuzuri_soft_format/);
      assert.match(ir, /@tsuzuri_soft_parse/);
      assert.match(ir, /@tz\.integer\.parse/);
      assert.doesNotMatch(ir, /@printf|@strtod|@strtof|@snprintf|@memcmp/);
    },
  },
  bounds_checks: {
    cases: [
      // `3 * i + 1` for i < n sums to 3n(n - 1)/2 + n.
      ...[0n, 1n, 5n, 1000n].flatMap((count) => ["forward", "backward", "builtin_length"]
        .map((name) => [name, [count], 3n * count * (count - 1n) / 2n + count])),
      ...[-1n, 0n, 2n, 3n, min, max].map((index) => ["pick", [index], 30n + (index >= 0n && index < 3n ? [10n, 20n, 30n][Number(index)] : 0n)]),
      ["replaced", [0n], 0n], ["replaced", [1n], 0n],
      ...[0n, 5n].map((count) => ["while_sum", [count], 3n * count * (count - 1n) / 2n + count]),
      ...[-1n, 0n, 1n, 2n, 3n, 4n].map((start) => ["tail_walk", [start], start >= 0n && start < 3n ? [10n, 20n, 30n].slice(Number(start)).reduce((sum, value) => sum + value, 0n) : 0n]),
      // PR10: masked reads after an `assert`, a byte histogram, an array field of a `ref mut` record and a guarded mask.
      ...[0n, 1n, 65535n, 65536n, 0x12345678n, -1n, min, max].map((h) => ["masked", [h], 3n * (h & 0xFFFFn) + 3n * ((h >> 16n) & 0xFFFFn)]),
      ...[0n, 1n, 300n, 2000n].map((count) => ["bytes", [count], byteCounts(count)]),
      ...[0n, 254n, -2n].map((value) => ["bytes_short", [value], 1n]),
      ...[0n, 1n, 1000n, 70000n].map((count) => ["field_table", [count], fieldTable(count)]),
      ["field_shrunk", [0n], 0n], ["field_shrunk", [65536n], 0n],
      ["reassigned", [0n], 5n], ["reassigned", [1n], 6n], ["reassigned", [65537n], 6n],
      ...[0n, 1n, 511n, 512n, -1n, min, max].map((bits) => ["masked_guard", [bits], 2n * (BigInt.asUintN(64, bits) & 511n) + 1n]),
      // PR15: reads in the windows of a position that moves by a data-dependent or literal step. Each argument list
      // here is one for which the reference above finds no read out of range.
      ...[
        ["stream", [0n, 15n, 16n, 17n, 100n, 1000n]], ["past_slack", [0n, 15n, 18n, 20n]], ["unsure", [-11n, 0n, max]],
        ["after_step", [0n, 15n, 21n, 101n]], ["nested_writes", [0n, 15n, 19n, 43n]],
        ["slice_window", [0n, 7n, 8n, 9n, 30n, 200n]], ["slice_past", [0n, 7n, 9n, 17n]], ["word_past", [0n, 15n, 17n]],
        ["stored", [0n, 7n, 8n, 17n, 24n]],
      ].flatMap(([name, values]) => values.map((value) => {
        const expected = pr15[name](value);
        assert.notEqual(expected, "trap", `${name} ${value}`);
        return [name, [value], expected];
      })),
      // PR15 D12: a condition that moves `pos` opens no window; the reads that stay in range give their values.
      ...conditionCases.filter(([, , expected]) => typeof expected === "bigint"),
      // GA68: valid reads use read-time facts; in-bounds inputs still succeed.
      ["ga68_index_band", [0n], 10n], ["ga68_index_band", [1n], 20n], ["ga68_index_band", [2n], 30n],
      ["ga68_index_shift", [1n], 20n], ["ga68_index_div", [2n], 30n],
      ["ga68_let_guard", [1n], 20n], ["ga68_assigned_state", [2n], 30n],
      ["ga68_condition_bound", [1n, 3n], 20n], ["ga68_nested_condition", [1n, 3n], 20n],
      ["ga68_range_finish", [3n], 60n], ["ga68_range_start", [1n], 50n],
      ["ga68_vec_at", [2n], 30n], ["ga68_write_band", [1n], 139n],
      ["ga68_branch", [1n], 20n], ["ga68_other_branch", [1n], 20n],
      ["ga68_condition", [1n], 20n], ["ga68_down", [1n], 30n],
      ["ga68_first", [1n], 1n],
      ["ga68_reads_after", [5n], 10n], ["ga68_reads_new", [1n], 30n], ["ga68_reads_new", [5n], 10n],
      ["ga68_reads_old", [1n], 20n], ["ga68_counted", [1n], 21n],
      ["ga68_chosen", [9n], 10n], ["ga68_chosen", [1n], 30n],
      ["ga68_text_band", [1n], 98n], ["ga68_entry_band", [2n], 30n],
    ],
    traps: [
      ["replaced", [2n]], ["other", [1n]], ["past_end", [0n]], ["past_end", [3n]], ["literal_past", [0n]],
      // PR10: the checks that the proofs keep, and the `assert`s that the removed checks rely on.
      ["bytes_short", [255n]], ["bytes_short", [-1n]], ["field_shrunk", [1n]], ["field_shrunk", [-1n]], ["reassigned", [2n]],
      ["masked_short", [0n], "assertion failed"], ["masked_guard_wide", [0n], "assertion failed"],
      // PR15: the checks that the windows do not cover (the reference above finds the same reads out of range).
      ...[
        ["past_slack", [16n, 17n, 19n]], ["unsure", [-15n, -12n, min]], ["after_step", [20n, 100n]],
        ["nested_writes", [16n, 40n]], ["slice_past", [8n, 16n]], ["word_past", [16n, 32n]],
      ].flatMap(([name, values]) => values.map((value) => {
        assert.equal(pr15[name](value), "trap", `${name} ${value}`);
        return [name, [value]];
      })),
      // PR15 D12: every read past the end traps, in each of the four kinds and each form (the review's programs too).
      ...conditionCases.filter(([, , expected]) => expected === "trap").map(([name, values]) => [name, values]),
      ...conditionCases.filter(([, , expected]) => expected === "assert").map(([name, values]) => [name, values, "assertion failed"]),
      // GA68: reads before an assignment inside the same expression must trap when out of bounds.
      ["ga68_index_band", [5n]], ["ga68_index_shift", [5n]], ["ga68_index_div", [5n]],
      ["ga68_let_guard", [5n]], ["ga68_assigned_state", [5n]],
      ["ga68_condition_bound", [5n, 9n]], ["ga68_nested_condition", [5n, 9n]],
      ["ga68_range_finish", [6n]], ["ga68_range_start", [-2n]],
      ["ga68_vec_at", [5n]], ["ga68_self_tail", [0n]], ["ga68_write_band", [3n]],
      ["ga68_branch", [9n]], ["ga68_branch", [100000n]],
      ["ga68_other_branch", [9n]], ["ga68_other_branch", [100000n]],
      ["ga68_condition", [9n]], ["ga68_condition", [100000n]],
      ["ga68_down", [9n]], ["ga68_down", [100000n]],
      ["ga68_first", [9n]], ["ga68_first", [100000n]],
      ["ga68_text_band", [9n]], ["ga68_entry_band", [9n]],
    ],
    trapKind: "index out of bounds",
    // Range proofs remove checks and add no facts beside PR09's length facts; overflow flags (PR02) are written only in
    // proven mode.
    inspect(ir) { assert.doesNotMatch(withoutLengthFacts(ir), process.env.TSUZURI_RANGE_FLAGS !== "off" ? /llvm\.assume|!range/ : /llvm\.assume|!range| nsw | nuw /); },
  },
  // C11: every expected value is computed by tests/matrix-cases.mjs from JavaScript numbers and BigInt.
  matrix: {
    cases: matrixCases,
    traps: matrixTraps,
    trapKind: "assertion failed",
    inspect(ir) {
      assert.match(ir, /@tz\.fn\.Matrix\./);
      assert.doesNotMatch(ir, /fmuladd|\bfast\b|\bcontract\b|\breassoc\b/);
      assert.doesNotMatch(ir, /%tz\.matrix/);
      // Only the explicit fused kernels may call Math.fma; the separately rounded product never does.
      for (const chunk of ir.split("\ndefine ")) {
        if (/^[^\n]*@tz\.fn\.Matrix\.multiply_rows\./.test(chunk)) assert.doesNotMatch(chunk.split("\n}\n")[0], /llvm\.fma|tsuzuri_soft_fma|Math\.fma/);
      }
      // Math.fma is llvm.fma only in native code of a compiler built for AArch64 (src/llvm_math.rs); elsewhere it is the soft routine.
      assert.match(ir, /@llvm\.fma\.f64|@tsuzuri_soft_fma/);
    },
  },
  // C11 Phase 2: windows are modelled in tests/matrix-view-cases.mjs as index mappings, not as strides.
  matrix_view: {
    cases: matrixViewCases,
    bounded: matrixViewBounded,
    traps: matrixViewTraps,
    trapKind: "assertion failed",
    inspect(ir) {
      assert.match(ir, /@tz\.fn\.MatrixView\./);
      assert.doesNotMatch(ir, /fmuladd|llvm\.fma|\bfast\b|\bcontract\b|\breassoc\b/);
    },
  },
  // C11 Phase 2: tensor windows are modelled in tests/tensor-cases.mjs as index mappings, not as strides.
  tensor: {
    cases: tensorCases,
    bounded: tensorBounded,
    traps: tensorTraps,
    trapKind: "assertion failed",
    inspect(ir) {
      assert.match(ir, /@tz\.fn\.Tensor\./);
      assert.doesNotMatch(ir, /fmuladd|llvm\.fma|\bfast\b|\bcontract\b|\breassoc\b/);
    },
  },
  // A38: Index / IndexMut evaluation order matches built-in indexing (base before key; RHS first on `=`).
  index_order: {
    cases: [
      ["class_read", [0n], 12n],
      ["array_read", [0n], 12n],
      ["class_assign", [0n], 312n],
      ["array_assign", [0n], 312n],
      ["early_exit_temp_base", [5n, 1n], -1n],
      ["early_exit_rhs_value", [5n, 1n], -1n],
      ["chained_view_order", [0n], 12312n],
    ],
  },
  // A40: reference operands on operators (`string`, `BigInt`, non-Copy records, and explicit scalar/bool refs).
  reference_operands: {
    cases: [
      ["text_concat", [], 51n],
      ["text_concat_loop", [0n], 5n],
      ["text_concat_loop", [1n], 10n],
      ["text_concat_loop", [10000n], 50005n],
      ["text_concat_frame", [], 44n],
      ["bigint_sum", [], 235n],
      ["record_sum", [], 51n],
      ["scalar_refs", [], 41n],
    ],
  },
  // NS06: `if let` and `elif let` conditional pattern bindings across owned values, anonymous unions,
  // computation expressions, and `const def`.
  if_let: {
    cases: [
      ["greet_len", [0n], 6n],
      ["greet_len", [1n], 6n],
      ["greet_len", [2n], 13n],
      ["mixed_elif", [0n], 100n],
      ["mixed_elif", [1n], 70n],
      ["mixed_elif", [2n], -54n],
      ["mixed_elif", [3n], 5n],
      ["mixed_elif", [4n], -9n],
      ["omitted_else_owned", [0n], 0n],
      ["omitted_else_owned", [2n], 0n],
      ["omitted_else_owned", [6n], (3n + 2n) + (3n + 4n)],
      ["anon_and_computations", [0n], 42n + 0n + 13n],
      ["anon_and_computations", [1n], 30n + 0n + 13n],
      ["anon_and_computations", [3n], 30n + 8n + 13n],
      // B17: `while let` drops inner + pattern + failed-guard temporaries in order, scans `Iter.next`, and runs in `const def`.
      // limit = 3: step 0 ("alpha", len 5 >= 3) breaks -> drops inner (1000) + step 0 (1) = 1001; lengths = 5; parsed = (1*100+2)+(1*100+1) = 203; CONST_WHILE_LET = (12 -> 12*10+9 = 129 -> 129*10+6 = 1296).
      ["while_let_drop_and_iter", [3n], 1001n + 5n + 203n + 1296n],
      // limit = 100: step 0 (tag 1 + inner 1000), step 1 ("x" -> continue, tag 10), step 2 ("" fails `when`, tag 100) -> dropped = 1111; lengths = 5.
      ["while_let_drop_and_iter", [100n], 1111n + 5n + 203n + 1296n],
      // B11: stop_at=2 -> iter 1 drops 2; iter 2 drops 3, 2, 1 (before_kept_drop=2321), kept.tag=9, (77+23)/100=1 -> 232191.
      ["early_return_drop_and_temps", [2n], 232191n],
      // stop_at=99 -> 3 iters drop 2,2,2, outer drops 1 (before_kept_drop=2221), kept.tag=8 -> 222181.
      ["early_return_drop_and_temps", [99n], 222181n],
      // B15: mode=0 -> else drops 3, unbound Error(4), then 2, 1 (trace_before=3421), tag_val=7, proto=(4*100+6*10+5)-5-5=455, CONST_LET_ELSE=115 -> 3421*1000 + 700 + 340 = 3422040.
      ["let_else_drop_and_flat", [0n], 3422040n],
      // B15: mode=1 -> Ok path drops _after(6), unbound tuple half(5), then 2, 1 (trace_before=6521), kept.tag=8 -> 6521*1000 + 800 + 340 = 6522140.
      ["let_else_drop_and_flat", [1n], 6522140n],
      // GD25: each iteration drops before the next starts (check 1, drop 2, check 3, drop 4, check 5, drop 6 -> 123456), and 1e6 owned string iterations stay O(1) stack.
      ["builder_while_let_drop_order", [3n], 123456n],
      ["builder_while_let_deep_strings", [1000000n], 3500000n],
    ],
  },
  // NC17 / NC18: edition 2028 inclusive range family, `^k`, and 1D Tensor slices against BigInt reference.
  range_reference: {
    cases: rangeReferenceCases,
    traps: rangeReferenceTraps,
    trapKind: "index out of bounds",
    inspect(ir) {
      const match = ir.match(/^define [^\n]*@tz\.fn\.Main\.array_closed_i64\([^\n]*\{([\s\S]*?)^\}/m);
      assert.ok(match, "array_closed_i64 is emitted");
      assert.match(match[1], /add i64 %[\w.]+, 1/);
    },
  },
  // NC18: multi-axis bracket indexing (`t[i, j]`, `ref t[i, a..b, ..]`, `Slice.Sel`, Phase 2 `^k`, A38 order).
  multi_index: {
    cases: (() => {
      const fold = (vals) => vals.reduce((acc, v) => acc * 31n + BigInt(v), 0n);
      return [
        ["tensor_2d_element", [], 6n],
        ["tensor_2d_row", [], fold([4, 5, 6, 7])],
        ["tensor_2d_col", [], fold([0, 4, 8])],
        ["tensor_2d_last_row", [], fold([8, 9, 10, 11])],
        ["tensor_2d_subblock", [], 2n * 100000n + 2n * 10000n + fold([1, 2, 5, 6])],
        ["tensor_2d_open_start_tail", [], 1n * 100000n + 2n * 10000n + fold([10, 11])],
        ["tensor_2d_rev_rows", [], fold([8, 9, 10, 11, 4, 5, 6, 7, 0, 1, 2, 3])],
        ["tensor_2d_even_cols", [], fold([0, 2, 4, 6, 8, 10])],
        ["tensor_2d_rest_col0", [], fold([0, 4, 8])],
        ["tensor_2d_add_axis", [], 134n],
        ["tensor_chained_windows", [], fold([5, 6]) * 100n + 10n],
        ["matrix_2d_element", [], 6n],
        ["matrix_2d_row_window", [], 1000000n + 400000n + fold([4, 5, 6, 7])],
        ["matrix_2d_trailing_fill", [], 204n],
        ["phase2_from_end_elements", [], 8n * 1000000n + 11n * 10000n + 99n * 100n + 77n + 88n + 21n],
        ["multi_axis_key_evaluates_base_then_components", [], 123n * 1000000000000n + 1234n * 100000000n + 12345n * 1000n + 1234n],
      ];
    })(),
    traps: [
      ["trap_tensor_row_oob", [3n]],
      ["trap_tensor_col_hi_oob", [4n]],
      ["trap_tensor_too_many_axes", [1n]],
      ["trap_tensor_wrong_elem_rank_1", [0n]],
      ["trap_tensor_wrong_elem_rank_3", [0n]],
      ["trap_matrix_neg_step", [-1n]],
      ["trap_matrix_add_axis", []],
      ["trap_matrix_duplicate_rest", []],
      ["trap_phase2_back_oob", [3n]],
    ],
    trapKind: "assertion failed",
  },
  // NC11: .npy, .npz with Deflate and Inflate, Safetensors and CSV as pure bytes, with no import on WebAssembly.
  tensor_codec: {
    cases: tensorCodecCases,
    inspect(ir) {
      // The storage of a numeric array is copied in one piece, and no call leaves the module for the system.
      assert.match(ir, /@tz\.builtin\.TensorCodec\.__to_bytes/);
      assert.match(ir, /@tz\.builtin\.TensorCodec\.__of_bytes/);
      assert.doesNotMatch(ir, /@tsuzuri_os_/);
    },
  },
  // NC09: transforms of every kind of length against their definitions; plans and parallel batches agree with `fft`.
  fft: {
    cases: fftCases,
    traps: fftTraps,
    trapKind: "assertion failed",
    inspect(ir) {
      assert.match(ir, /@tz\.fn\.Fft\./);
      assert.doesNotMatch(ir, /fmuladd|llvm\.fma|\bfast\b|\bcontract\b|\breassoc\b/);
    },
  },
  // NC09: polynomial arithmetic with exact integer results, fits and roots of known polynomials.
  polynomial: {
    cases: polynomialCases,
    traps: polynomialTraps,
    trapKind: "assertion failed",
    inspect(ir) {
      assert.match(ir, /@tz\.fn\.Polynomial\./);
      assert.doesNotMatch(ir, /fmuladd|llvm\.fma|\bfast\b|\bcontract\b|\breassoc\b/);
    },
  },
  // NC19: 43 Tensor operator extension instances (View/Tensor/Scalar +, -, *, /, %, **, unary -).
  tensor_operators: {
    cases: tensorOperatorCases,
    traps: tensorOperatorTraps,
    trapKind: "assertion failed",
    inspect(ir) {
      assert.match(ir, /@tz\.fn\.Tensor\.\$instance\./);
      assert.doesNotMatch(ir, /fmuladd|llvm\.fma|\bfast\b|\bcontract\b|\breassoc\b/);
    },
  },
  // NC10 Phase 1: `Random.Pcg64`, `Random.SeedSequence` and the scalar distributions against the BigInt model of
  // tests/random-cases.mjs (itself checked against NumPy). The always-loaded `Random` pulls in no opt-in module.
  random: {
    cases: randomCases,
    traps: randomTraps,
    trapKind: "assertion failed",
    inspect(ir) {
      assert.match(ir, /@tz\.fn\.Random\.pcg64_next_u64/);
      assert.doesNotMatch(ir, /@tz\.fn\.(Tensor|Linalg|RandomTensor|Complex)\./);
      assert.doesNotMatch(ir, /fmuladd|llvm\.fma|\bfast\b|\bcontract\b|\breassoc\b/);
    },
  },
  // NC10 Phase 2: the opt-in `RandomTensor`. A tensor is the scalar draws in row-major order, bit for bit; the orders,
  // the weighted choices, the Dirichlet and the multivariate normal vectors are the model's.
  random_tensor: {
    cases: randomTensorCases,
    traps: randomTensorTraps,
    trapKind: "assertion failed",
    inspect(ir) {
      assert.match(ir, /@tz\.fn\.RandomTensor\./);
      assert.doesNotMatch(ir, /fmuladd|llvm\.fma|\bfast\b|\bcontract\b|\breassoc\b/);
    },
  },
  // NC20: compound assignment (`+=`, `-=`, `*=`, `/=`, `%=`), `AddAssign`..`RemAssign`, and `IndexBorrowMut`.
  compound_assignment: {
    cases: (() => {
      const builtin = (n) => {
        const x = (((n + 10n) - 3n) * 4n / 2n) % 100n;
        const sLen = BigInt(`abcd(${x})`.length);
        return x * 1000n + 1500n + sLen * 10n + 3n + 72n + 20n + n;
      };
      const tensorFields = (scale) => {
        const vals = [11n, 22n, 33n, 14n, 25n, 36n].map((v) => v * scale - 2n);
        vals[1] += 5n;
        vals[3] += 3n;
        vals[4] += 3n;
        vals[5] += 3n;
        return vals.reduce((a, b) => a + b, 0n) + 540n;
      };
      const asI = (bits, v) => BigInt.asIntN(bits, v);
      const asU = (bits, v) => BigInt.asUintN(bits, v);
      const shlS = (bits, x, n) => asI(bits, x << (asU(64, n) & BigInt(bits - 1)));
      const shrS = (bits, x, n) => asI(bits, asI(bits, x) >> (asU(64, n) & BigInt(bits - 1)));
      const shlU = (bits, x, n) => asU(bits, asU(bits, x) << (asU(64, n) & BigInt(bits - 1)));
      const shrU = (bits, x, n) => asU(bits, asU(bits, x) >> (asU(64, n) & BigInt(bits - 1)));
      const bitwiseShiftAllWidths = (shift) => {
        const s8 = asI(8, shift), s8u = asU(8, shift), s32u = asU(32, shift), s128u = asU(128, shift);
        let a8 = asI(8, -35n);
        a8 = asI(8, a8 | 0x06n);
        a8 = asI(8, a8 & asI(8, 0xF7n));
        a8 = asI(8, a8 ^ 0x11n);
        a8 = shlS(8, a8, shift);
        a8 = shrS(8, a8, s128u);
        let a16 = asI(16, -1234n);
        a16 = asI(16, a16 | 0x00F0n);
        a16 = asI(16, a16 & 0x7FFFn);
        a16 = asI(16, a16 ^ 0x0101n);
        a16 = shlS(16, a16, shift);
        a16 = shrS(16, a16, s8);
        let a32 = asI(32, -100000n);
        a32 = asI(32, a32 | 0x55n);
        a32 = shlS(32, a32, s8);
        a32 = shrS(32, a32, shift);
        let a64 = asI(64, -987654321n);
        a64 = asI(64, a64 ^ 0x123456n);
        a64 = shlS(64, a64, s32u);
        a64 = shrS(64, a64, s8);
        let a128 = asI(128, -1000000000000n);
        a128 = asI(128, a128 | 0xABCDn);
        a128 = shlS(128, a128, shift);
        a128 = shrS(128, a128, s8);
        let u8v = asU(8, 0xB3n);
        u8v = asU(8, u8v ^ 0x5An);
        u8v = shlU(8, u8v, shift);
        u8v = shrU(8, u8v, s32u);
        let u16v = asU(16, 0xCAFEn);
        u16v = asU(16, u16v & 0xFFF0n);
        u16v = asU(16, u16v | shlU(16, 1n, shift));
        u16v = shrU(16, u16v, s8);
        let u32v = asU(32, 0xDEADBEEFn);
        u32v = asU(32, u32v ^ 0x0F0F0F0Fn);
        u32v = shlU(32, u32v, shift);
        u32v = shrU(32, u32v, s8u);
        let u64v = asU(64, 0x0123456789ABCDEFn);
        u64v = asU(64, u64v | shlU(64, 1n, shift));
        u64v = shrU(64, u64v, s32u);
        u64v = shlU(64, u64v, s8);
        let u128v = asU(128, 0x0011223344556677n);
        u128v = shlU(128, u128v, 64n);
        u128v = asU(128, u128v | 0x8899AABBCCDDEEFFn);
        u128v = shlU(128, u128v, shift);
        u128v = shrU(128, u128v, s8u);
        const v32 = [-10n, 7n, 100n, -500n].map((lane) => {
          let x = asI(32, lane);
          x = asI(32, x | 3n);
          x = asI(32, x & asI(32, -2n));
          x = asI(32, x ^ 5n);
          x = shlS(32, x, shift);
          x = shrS(32, x, s8);
          return x;
        });
        const v32Sum = v32.reduce((a, b) => asI(32, a + b), 0n);
        const v16uLane = shrU(16, shlU(16, 0x1234n, shift), 2n);
        const v16uSum = asU(16, v16uLane * 8n);
        let vmMask = 0n;
        for (let i = 0; i < 4; i++) {
          let b = v32[i] > 0n;
          b = b || (v32[i] === 0n);
          b = b && (v32[i] >= 0n);
          b = b !== (v32[i] < 0n);
          if (b) vmMask |= 1n << BigInt(i);
        }
        const items = [
          a8, a16, a32, a64, asI(64, a128), asI(64, shrS(128, a128, 64n)),
          u8v, u16v, u32v, asI(64, u64v), asI(64, u128v), asI(64, shrU(128, u128v, 64n)),
          v32Sum, v16uSum, vmMask,
        ];
        return items.reduce((acc, v) => asI(64, acc * 131n + v), 0n);
      };
      const bitwiseShiftPlaces = (shift) => {
        const xs = [
          asU(16, 0x10n | 0x05n),
          shlU(16, 0x20n, shift),
          shrU(16, 0x30n, shift),
          asU(16, 0x40n ^ 0x0Fn),
        ];
        const bitbuf = shrU(64, asU(64, 0x03n | shlU(64, 0xABn, shift)), 2n);
        const v0 = asU(32, (0x3FFn & 0x0FFn) | 0x100n);
        const t01 = shlS(64, 9n | 0x10n, 2n);
        const target = 0xF0n | 0x0An;
        let acc = 412n;
        for (const v of [xs[0], xs[1], xs[2], xs[3], asI(64, bitbuf), v0, t01, target]) {
          acc = asI(64, acc * 131n + v);
        }
        return acc;
      };
      return [
        ...[0n, 5n, -3n, 47n].map((n) => ["builtin_arithmetic", [n], builtin(n)]),
        ["evaluation_order", [], 1206n],
        // G86: each update lands in the container that the reference had before its key redirected it:
        // xs[0] 1 + 50, ys[0] 4, h1.items[1] 2 + 70, h2.items[1] 5, ps[0].a 1 + 50, qs[0].a 5, ms[0] 1 + 50, ns[0] 4.
        ["redirected_index_base", [], [51n, 4n, 72n, 5n, 51n, 5n, 51n, 4n].reduce((acc, v) => acc * 100n + v, 0n)],
        ...[1n, 2n, -1n, 4n].map((s) => ["tensor_in_place_and_fields", [s], tensorFields(s)]),
        ...[0n, 1n, 3n, 7n, 8n, 16n, 32n, 64n, 128n, 1000n, -1n, -3n, -128n].map((s) => [
          "bitwise_shift_all_widths", [s], bitwiseShiftAllWidths(s),
        ]),
        ...[0n, 3n, 17n, -1n].map((s) => [
          "bitwise_shift_places_single_eval", [s], bitwiseShiftPlaces(s),
        ]),
      ];
    })(),
    traps: [["trap_div_zero", []], ["trap_tensor_mismatch", []]],
  },
  compound_assignment_2028: {
    cases: (() => {
      const windowUpdates = (bonus) => {
        const g = Array.from({ length: 12 }, (_, i) => BigInt(i + 1));
        for (let c = 0; c < 4; c++) g[4 + c] *= 2n;
        for (let r = 0; r < 3; r++) {
          g[r * 4 + 0] += bonus;
          g[r * 4 + 1] += bonus;
        }
        g[2 * 4 + 3] -= 1n;
        g[2 * 4 + 0] += 10n;
        for (let r = 0; r <= 1; r++) for (let c = 0; c < 4; c++) g[r * 4 + c] += 3n;
        return g.reduce((a, b) => a + b, 0n);
      };
      const subwindowReborrow = () => {
        const raw = Array.from({ length: 12 }, (_, i) => BigInt(i));
        for (const r of [1, 2]) for (const c of [1, 2, 3]) raw[r * 4 + c] += 100n;
        for (const c of [1, 2, 3]) raw[1 * 4 + c] *= 2n;
        return raw.reduce((acc, x) => BigInt.asIntN(64, acc * 31n + x), 0n);
      };
      return [
        ...[0n, 5n, -2n].map((b) => ["window_updates", [b], windowUpdates(b)]),
        ["snapshot_shift_accumulate", [], 753100n],
        ["subwindow_reborrow", [], subwindowReborrow()],
      ];
    })(),
    traps: [["trap_window_oob", [3n]], ["trap_window_oob", [-1n]]],
    trapKind: "assertion failed",
  },
  // F10: Atomic and Mutex; since TZ12 Routine.scope and tzroutines share them (Task.scope and Task.parallel
  // before). Every case is a closed expression that does not depend on the schedule: sums of commutative
  // updates and results in index order. WebAssembly builds the part of the fixture above its "native only"
  // line (Routine.scope and tzroutine { } are native until TZ09), at one and at four Ps natively.
  concurrency: {
    environments: [{ TSUZURI_MAXPROCS: "1" }, { TSUZURI_MAXPROCS: "4" }],
    nativeFrom: "// native only:",
    cases: [
      ["atomic_i8", [], atomicSequence(8, true, 100n, 100n, 90n)],
      ["atomic_i16", [], atomicSequence(16, true, 30000n, 20000n, 12345n)],
      ["atomic_i32", [], atomicSequence(32, true, 2000000000n, 1500000000n, 123456789n)],
      ["atomic_i64", [], atomicSequence(64, true, 9000000000000000000n, 4000000000000000000n, 1234567890123456789n)],
      ["atomic_u8", [], atomicSequence(8, false, 100n, 100n, 90n)],
      ["atomic_u16", [], atomicSequence(16, false, 60000n, 20000n, 12345n)],
      ["atomic_u32", [], atomicSequence(32, false, 4000000000n, 1500000000n, 123456789n)],
      ["atomic_u64", [], atomicSequence(64, false, 18000000000000000000n, 4000000000000000000n, 1234567890123456789n)],
      ["atomic_compare_exchange", [], 5n * 10000n + 9n * 100n + 9n],
      ["atomic_wrapping_i32", [], -2147483648n],
      ["atomic_bool_flag", [], 1n],
      ["atomic_into_inner", [], 42n],
      ["mutex_text", [], 6n * 100n + 6n],
      // The builtins are asked for Send and Sync of `'f<i64>`, and a holder of plain values passes.
      ["hkt_parallel", [], 6n],
      ["hkt_mutex", [], 42n],
    ],
    nativeCases: [
      ...[0n, 1n, 4n, 64n, 257n].map((n) => ["atomic_counter", [n], n * (n + 1n) / 2n]),
      ...[0n, 1n, 10n, 100n, 1000n].map((n) => {
        const misses = (n + 2n) / 3n;
        return ["counters_record", [n], 2n * (n - misses) * 1000000n + misses];
      }),
      ...[0n, 1n, 2n, 1000n].map((n) => {
        let checksum = 0n;
        for (let position = 0n; position < n; position++) checksum = BigInt.asIntN(64, checksum * 31n + (3n * position + 1n) + position);
        return ["scope_results_order", [n], checksum];
      }),
      ...[0n, 1n, 4n, 4097n].map((n) => ["scope_shared_array", [n], n * (n + 1n)]),
      ...[0n, 1n, 9n, 300n].map((n) => ["scope_shared_function", [n], n * (n - 1n) / 2n + 7n * n]),
      ["scope_nested_parallel", [], 4n * 4096n * 4097n / 2n],
      ["scope_empty", [], 0n],
      // Four children each see the array 0, 2, ... 2(n-1) of sum n(n-1), then two see "<n>ab".
      ...[0n, 1n, 5n, 100n, 1000n].map((n) => ["scope_temporary", [n], (4n * n * (n - 1n) + 6n) * 1000n + 2n * BigInt(String(n).length + 2) + 1n]),
      // The total n(n+1)/2 of the locked additions, and the indices n(n-1)/2 that the children return.
      ...[0n, 1n, 4n, 64n, 257n].map((n) => ["mutex_total", [n], n * n]),
      ...[0n, 1n, 4n, 257n].map((n) => ["mutex_owned_array", [n], n * n]),
      ...[0n, 1n, 257n].map((n) => ["mutex_record", [n], n * 1000000n + n * (n - 1n) / 2n]),
      // The tzroutines drop their Arcs before the wait returns, so one owner is left.
      ...[0n, 1n, 4n, 64n].map((n) => ["arc_mutex_routines", [n], n * (n + 1n) / 2n * 1000n + 1n]),
      ...[0n, 1n, 4n, 64n].map((n) => ["arc_atomic_routines", [n], n * (n + 1n) / 2n * 1000n + 1n]),
      ...[0n, 1n, 4n, 64n, 257n].map((n) => ["scope_arc_mutex", [n], n * (n + 1n) / 2n]),
      // The tzroutine takes `head` with it, and dropping it releases the Arc that it holds of `tail`.
      ["linked_mutex", [], 2n * 10n + 1n],
      ["hkt_scope", [], 6n],
      // Natively the lock of another mutex nests and parallel work starts inside a lock (TZ06, TZ12): the
      // inner value 2, and the chunks' 0 + 1. WebAssembly traps on both (wasmTraps).
      ["mutex_nested", [], 2n],
      ["mutex_parallel_inside", [], 1n],
    ],
    traps: [["mutex_nested_same", []]],
    nativeTraps: [["scope_negative", []]],
    wasmTraps: [["mutex_nested", []], ["mutex_parallel_inside", []]],
    inspect(ir) {
      // One sequentially consistent instruction per operation, and no runtime call for it.
      assert.match(ir, /atomicrmw add ptr %[\w.]+, i64 %[\w.]+ seq_cst, align 8/);
      assert.match(ir, /atomicrmw xchg ptr/);
      assert.match(ir, /cmpxchg ptr %[\w.]+, i8 %[\w.]+, i8 %[\w.]+ seq_cst seq_cst, align 1/);
      assert.match(ir, /load atomic i8, ptr %[\w.]+ seq_cst, align 1/);
      assert.match(ir, /load atomic i64, ptr %[\w.]+ seq_cst, align 8/);
      assert.doesNotMatch(ir, /call [^\n]*@tsuzuri_atomic/);
      // Natively the lock, the parallel entry and the scope are the tzroutine scheduler's (TZ06, TZ11, TZ12).
      for (const declaration of ["declare i32 @tsuzuri_tz_mutex32_lock(ptr)", "declare void @tsuzuri_tz_mutex32_unlock(ptr)",
        "declare i32 @tsuzuri_tz_parallel(ptr, ptr, i64)", "declare i32 @tsuzuri_tz_scope_run(ptr, ptr, i64)"]) {
        assert.equal(ir.split("\n").filter((line) => line === declaration).length, 1, declaration);
      }
      // No wrapper refuses parallel work inside a lock, and the task runtime is gone.
      assert.match(ir, /call i32 @tsuzuri_tz_parallel\(ptr @tz\.parallel\.chunk\.\d+/);
      assert.doesNotMatch(ir, /tz\.mutex\.parallel|@tsuzuri_task_parallel|@tsuzuri_mutex_/);
    },
  },
  // F10 Phase 2: DataChannel (the Channel of F10, renamed in TZ03). The exports need no second thread: up to the capacity a channel is a ring,
  // and everything that can wait traps the same way on every target.
  // TZ02: tzroutine { } and Routine. Native only until TZ09; every export waits for its children.
  tzroutine: {
    nativeOnly: true,
    cases: [
      ...[0n, 1n, 100n, 10000n].map((n) => ["sum_atomic", [n], n * (n - 1n) / 2n]),
      ...[0n, 10n].map((depth) => ["nested", [depth], 2n ** (depth + 1n) - 1n]),
      ["moves_owned", [], BigInt("tzroutine".length + 4)],
      ["drops_unused_capture", [], 1n],
      ...[1n, 64n, 1000n].map((count) => ["yields", [count], 3n * count]),
      ["go_owned", [], 11n],
      ["counts", [], 1n],
      // A28: the children add 2 * i + 1 for i < n, which is n * n.
      ...[0n, 1n, 100n].map((n) => ["shares_a_function", [n], n * n]),
    ],
  },
  // TZ12: the value cases of the deleted tests/fixtures/tasks on Routine.scope (native only: the children are
  // tzroutines). nested_scopes(7) is 64 * 7 + (0 + ... + 63); record_children is "hello".length + (2 + 10);
  // function_children is (10 + 5 + 0) + (21 + 5 + 1).
  tzroutine_values: {
    nativeOnly: true,
    environments: [{ TSUZURI_MAXPROCS: "1" }, { TSUZURI_MAXPROCS: "4" }],
    cases: [
      ...[0n, 1n, 257n].map((count) => ["ordered_children", [count], 1]),
      ["nested_scopes", [7n], 64n * 7n + 63n * 64n / 2n],
      ["record_children", [], 17n],
      ["function_children", [], 42n],
      ["unit_children", [], 16n],
      ["integer_boundary", [], 1],
      ["wide_numbers", [], 1],
      ["negative_zero", [], 1],
      ["nan_result", [], 1],
    ],
  },
  // TZ03: Go's channel between tzroutines, the children of Routine.scope among them, at one and at four Ps
  // (native only: every export spawns or may wait for another thread).
  channel: {
    nativeOnly: true,
    environments: [{ TSUZURI_MAXPROCS: "1" }, { TSUZURI_MAXPROCS: "4" }],
    cases: [
      ...[0n, 1n, 10000n].map((n) => ["ping_pong", [n], n]),
      ["pipeline", [1000n], 1000n * 1001n],
      ["fan_in", [], 8n * 1000n * 1001n / 2n],
      ["fan_out", [], 1000n * 1000000n + 1000n * 1001n / 2n],
      ["owned_items", [], 53n],
      ["for_break", [], 1610n],
      ["unit_channel", [], 100n],
      ["both_kinds", [], 3n * 10n + 5n * 26n],
      ["scope_children", [], 5050n],
      ["routine_scope", [], 1275n],
      ...[0n, 1n, 1000n].map((n) => ["directions", [n], n * (n + 1n) / 2n]),
    ],
    traps: [["send_closed", []], ["close_twice", []], ["recv_deadlock", []]],
    inspect(ir) {
      for (const declaration of ["declare i32 @tsuzuri_tz_chan_send(ptr, ptr, i32)", "declare i32 @tsuzuri_tz_chan_recv(ptr, ptr, i32)",
        "declare void @tsuzuri_tz_chan_init(ptr, i64, i64)", "declare i32 @tsuzuri_tz_chan_release(ptr)",
        "declare i32 @tsuzuri_tz_chan_close(ptr)", "declare void @tsuzuri_tz_report(i32)"]) {
        assert.equal(ir.split("\n").filter((line) => line === declaration).length, 1, declaration);
      }
    },
  },
  // TZ04: select between tzroutines, at one and at four Ps (native only).
  select: {
    nativeOnly: true,
    environments: [{ TSUZURI_MAXPROCS: "1" }, { TSUZURI_MAXPROCS: "4" }],
    cases: [
      ["three_channels", [], 321n],
      ["fairness", [], 1n],
      ...[1n, 10000n].map((n) => ["send_and_recv", [n], n * (n + 1n) / 2n]),
      ["guards", [], 50n],
      ["closed_recv", [], 1n],
      ["drops_unchosen", [], 32n],
      ["same_channel_twice", [], 90n],
      ["in_loop", [], 49999n * 50000n],
      ["jump_drops", [], 3n],
      ["generic_items", [], 7n],
    ],
    traps: [["send_closed", []], ["no_arm", []]],
    inspect(ir) {
      assert.equal(ir.split("\n").filter((line) => line === "declare i64 @tsuzuri_tz_select(ptr, i64, i32, ptr)").length, 1);
    },
  },
  // TZ05: the timers, at one and at four Ps (native only until TZ09). A time is checked for its
  // order and for not being early; the end of each export frees the timers it left (live == 0).
  timers: {
    nativeOnly: true,
    environments: [{ TSUZURI_MAXPROCS: "1" }, { TSUZURI_MAXPROCS: "4" }],
    cases: [
      ["after_is_a_timeout", [30n], 1n],
      ["sleeps_are_not_early", [], 6n],
      ["sleep_does_not_block_others", [], 1n],
      ["timer_stop_reset", [], 10010n],
      ["ticker_five", [], 5n],
      ["tick_dropped", [], 2n],
      ["after_func_runs", [], 1n],
      ["after_func_stopped", [], 1n],
      ["pending_at_exit", [], 1n],
    ],
    inspect(ir) {
      for (const declaration of ["declare ptr @tsuzuri_tz_timer_new(ptr, ptr, i64, i64, i32, i32, ptr, ptr, ptr)",
        "declare i32 @tsuzuri_tz_sleep(i64)", "declare void @tsuzuri_tz_timer_free(ptr)"]) {
        assert.equal(ir.split("\n").filter((line) => line === declaration).length, 1, declaration);
      }
    },
  },
  // TZ06: the sync types between tzroutines, at one and at four Ps (native only).
  sync_types: {
    nativeOnly: true,
    environments: [{ TSUZURI_MAXPROCS: "1" }, { TSUZURI_MAXPROCS: "4" }],
    cases: [
      ...[0n, 1n, 100n, 10000n].map((n) => ["wait_group_sum", [n], n * (n - 1n) / 2n]),
      ["wait_group_go", [1000n], 1000n * 1001n / 2n],
      ["mutex_hold_across_wait", [], 55n],
      ["mutex_different_nested", [], 8n * 100n * 3n],
      ["once_once", [], 100n + 32n],
      ["once_value", [], 1000n + 16n * 7n],
      ["rw_readers", [], 2000n * 1000n],
      ["cond_queue", [], 500n * 10n],
      ["semaphore_limit", [], 11n],
      ["sync_map", [], 2n * (799n * 800n / 2n) * 1000n + 800n],
      ["sync_arrays", [], 6n * 1000n + 2n * 100n + 6n * 10n + 1n],
    ],
    traps: [["negative_counter", []], ["mutex_same_nested", []], ["mutex_order_deadlock", []], ["rw_nested", []],
      ["semaphore_over", []], ["semaphore_weight", []]],
    inspect(ir) {
      for (const declaration of ["declare i32 @tsuzuri_tz_mutex32_lock(ptr)", "declare void @tsuzuri_tz_mutex32_unlock(ptr)",
        "declare i32 @tsuzuri_tz_rw_read_lock(ptr)", "declare i32 @tsuzuri_tz_waitgroup_wait(ptr)"]) {
        assert.equal(ir.split("\n").filter((line) => line === declaration).length, 1, declaration);
      }
      assert.doesNotMatch(ir, /@tsuzuri_mutex_lock\(/);
    },
  },
  // TZ07: Context and ErrGroup between tzroutines, at one and at four Ps (native only).
  context: {
    nativeOnly: true,
    environments: [{ TSUZURI_MAXPROCS: "1" }, { TSUZURI_MAXPROCS: "4" }],
    cases: [
      ["stop_a_worker", [], 3n],
      ["cancel_tree", [], 10n],
      ["timeout", [], 1n],
      ["parent_deadline_wins", [], 1n],
      ["deadline_passed", [], 11n],
      ["cancel_idempotent", [], 111n],
      ["deep_cancel", [], 10000n],
      ["after_func_on_cancel", [], 1n],
      ["errgroup_ok", [], 5050n],
      ["errgroup_first_error", [], 309n],
      ["errgroup_limit", [], 1n],
      ["errgroup_try_go", [], 7601n],
      ["release_order", [], 1n],
      ["errgroup_limit_raised", [], 9n],
      ["deadline_max", [], 1n],
    ],
    traps: [["errgroup_limit_while_running", []]],
    inspect(ir) {
      for (const declaration of ["declare ptr @tsuzuri_tz_ctx_new(ptr, i64, ptr, ptr)",
        "declare void @tsuzuri_tz_ctx_cancel(ptr)", "declare void @tsuzuri_tz_ctx_release(ptr)"]) {
        assert.equal(ir.split("\n").filter((line) => line === declaration).length, 1, declaration);
      }
    },
  },
  // D15: exact decimal fixed-point primitives (`fix64<S>` / `fix128<S>`) on native and default WASM.
  fixed_point: {
    cases: [
      ["exact_tenths", [], 30n],
      ["mul_s2", [125n, 200n], 250n],
      ["mul_s2", [5n, 10n], 0n],
      ["mul_s2", [15n, 10n], 2n],
      ["mul_s2", [-5n, 10n], 0n],
      ["mul_s2", [-15n, 10n], -2n],
      ["div_s2", [100n, 300n], 33n],
      ["div_s2", [200n, 300n], 67n],
      ["div_s2", [-200n, 300n], -67n],
      ["wide_intermediate", [], 10000000000000000n],
      ["fix128_checked_and_scales", [], 128n],
      ["rounding_and_std_api", [], 2n + 1875n],
      ["checked_and_casts", [], 1n],
      ["text_json_monoid_tensor", [], 42n],
    ],
    traps: [["trap_div_zero", []], ["trap_clamp_order", []]],
    inspect(ir) {
      const userIr = ir.split("; Generated from numeric.c")[0];
      assert.doesNotMatch(userIr, /@tsuzuri_soft_/);
      assert.match(ir, /@tz\.fix64\.mul\.s2\(/);
    },
  },
  // D16: exact fixed-width rational primitives (`r64` / `r128`) on native and default WASM.
  rational: {
    cases: [
      ["repeating_exact", [], 1001n],
      ["lazy_determinism_suite", [], 42n],
      ["large_unreduced_suite", [6n, 6n], 62n],
      ["knuth_and_bounds_suite", [], 42n],
      ["r128_and_checked_suite", [], 128n],
      ["casts_and_std_suite", [], 42n],
      ["parse_limit_suite", [0n], 42n],
    ],
    traps: [["trap_rat_div_zero", []], ["trap_rat_overflow", []]],
    inspect(ir) {
      assert.match(ir, /@tz\.rat\.op0\.b64\(/);
      assert.match(ir, /@tsuzuri_rat64_canonical\(/);
    },
  },
  // TZ17: single-result concurrent job handle (`Job<'a>`), at one and at four Ps (native only).
  job: {
    nativeOnly: true,
    environments: [{ TSUZURI_MAXPROCS: "1" }, { TSUZURI_MAXPROCS: "4" }],
    cases: [
      ["heterogeneous_jobs", [], 15607n],
      ["try_wait_pending_then_ready", [], 4209n],
      ["dropped_without_wait", [], 11n],
      ["select_into_channel", [], 81n],
      ["function_value_result", [], 42n],
    ],
    traps: [["wait_deadlock", []]],
  },
  // TZ06: the sync types without a second tzroutine, native and default WebAssembly (TZR_SINGLE: no import).
  anchor: {
    cases: [
      ["basic", [], 3n],
      ["nested_reads", [], 42n],
      ["busy_matrix", [], 1234n],
      ["nested_drop_during_read", [], 771n],
      ["drop_reenters", [], 1n],
      ["update_after_owner_drop", [], 12n],
      ["forged", [], 15n],
      ["wrong_type", [], 11n],
      ["many", [], 42n],
      // M09 Phase 3: 42 read + 100 (Anchor.read: WrongType) + 1000 (another type) + 10000 (Stale
      // after the drop) + 100000 (one drop).
      ["shared_basic", [], 111142n],
      ["shared_kinds", [], 7n],
      // No drop while detached (0), 9 read, 9 read during the release, 1 drop after it, no second
      // release (0).
      ["shared_detached", [], 90910n],
      ["shared_owned_release", [], 15n],
    ],
  },
  sync_single: {
    cases: [
      ["once_single", [], 11n],
      ["once_value_single", [], 700n + 70n + 7n + 1000n],
      ["semaphore_try", [], 101n],
      ["rw_single", [], 30n],
      ["mutex_single", [], 5n],
      ["wait_group_single", [], 1n],
      ["cond_ready", [], 2n],
      ["sync_map_single", [], 201n + 100n],
    ],
    traps: [["mutex_nested_single", []], ["once_waits_for_itself", []], ["wait_group_waits", []], ["cond_waits", []],
      ["semaphore_waits", []]],
  },
  // TZ04: select without a second thread, native and default WebAssembly (TZR_SINGLE: no import).
  select_single: {
    cases: [
      ["default_when_idle", [], 42n],
      ["picks_the_ready_arm", [], 8n],
      ["buffered_send", [], 13n],
      ["closed_recv", [], 1n],
      ["guards", [], 2n],
      ["direction_handles", [], 16n],
      ["in_loop", [], 49999n * 50000n],
    ],
    traps: [["send_closed", []], ["blocked", []]],
  },
  // TZ03: the operations of Channel that need no second thread, native and default WebAssembly
  // (tzroutine.c built with TZR_SINGLE: no import).
  channel_single: {
    cases: [
      ["buffered_order", [], 1234n],
      ["closed_drain", [], 1277n],
      ["try_ops", [], 131121n],
      ["length_capacity", [], 252n],
      ["unit_signals", [], 100n],
      ["dropped_items", [], 2n],
      ["direction_ops", [], 10000n + 22n * 100n + 5n * 10n + 1n],
    ],
    traps: [["make_negative", []], ["send_closed", []], ["close_twice", []], ["recv_empty", []], ["send_full", []]],
  },
  data_channel: {
    cases: [
      ...[1n, 2n, 3n, 10n, 257n, 4096n].map((n) => ["roundtrip", [n], n * (n + 1n) / 2n]),
      ["fifo", [], 123456n],
      ["closed", [], 123000n],
      ["refused", [], 41n],
      ["cloned", [], 50n],
      ["text", [], 54n],
      ["returned", [], 8n],
      // n tokens are dropped once each: one when it is received, the others with the channel. The
      // counter then has no other owner.
      ...[1n, 2n, 7n, 100n].map((n) => ["tokens", [n], n * 1000n + 10n + 1n]),
      ["scope_end", [], 4n * 100n + 3n * 10n + 1n],
      ["signals", [], 110n],
      ["record_ends", [], 10n],
      // The item that is left in the outer channel is a Sender: dropping it closes the inner channel.
      ["nested", [], 0n],
      // A function is an item: it carries copies, and a received one goes on to another channel.
      ["functions", [], 4112n],
      ["forwarded", [], 42n * 10n + 1n],
      ["function_drop", [], 31n],
      // The channel is made through a constructor variable, and its items are plain values.
      ["hkt_channel", [], 42n],
    ],
    // Natively a wait inside a lock is allowed (TZ06, TZ12: the lock is the waiting tzroutine's): the send finds
    // room (1) and the receive the item 9. WebAssembly's lock still refuses a channel operation.
    nativeCases: [["send_inside_lock", [], 1n], ["recv_inside_lock", [], 9n]],
    // A deadlock is the scheduler's report and a trap (TZ12).
    traps: [["bounded_zero", []], ["bounded_negative", []], ["full_deadlock", []], ["empty_deadlock", []]],
    wasmTraps: [["send_inside_lock", []], ["recv_inside_lock", []]],
    inspect(ir) {
      // The channel runtime is in the tzroutine scheduler that the driver links (TZ12); the lowering only calls it,
      // and asks no lock whether it may wait.
      for (const declaration of ["declare i32 @tsuzuri_channel_send(ptr, ptr)", "declare i32 @tsuzuri_channel_recv(ptr, ptr)",
        "declare void @tsuzuri_channel_clone_sender(ptr)", "declare i32 @tsuzuri_channel_close(ptr, i32)"]) {
        assert.equal(ir.split("\n").filter((line) => line === declaration).length, 1, declaration);
      }
      assert.doesNotMatch(ir, /@tsuzuri_mutex_wait_ok|@tsuzuri_task_parallel/);
    },
  },
  fusion_traps: {
    cases: [
      ["first_empty", [3n], 2n],
      ["seek", [1000000n, 5n], 1n],
      ["widen_len", [0n], 0n],
    ],
    traps: [
      ["first_empty", [4n], "allocation size overflow"],
      ["div_before_row", [3n], "integer division by zero"],
    ],
    wasmTraps: [
      ["seek", [2500000n, 5n], "allocation failed"],
      ["seek_fixed", [5n], "allocation failed"],
      ["widen", [2500000n], "integer division by zero", "37:37"],
      ["live", [1500000n], "integer division by zero", "43:37"],
      ["chained", [2500000n], "integer division by zero", "48:37"],
      ["widen_ref", [2500000n], "integer division by zero", "63:50"],
    ],
  },
  fusion_order: {
    cases: [
      ["pipe_order", [10n], 39n],
      ["filter_order", [2n], 3n],
      ["weighted", [1n], 6n],
      ["owned", [4n], 4016n],
      ["owned", [1000n], 2000000n],
    ],
    traps: [
      ["trap_return", [0n], "index out of bounds"],
      ["trap_div", [0n], "index out of bounds"],
    ],
    trapKind: "index out of bounds",
  },
  last_use_in_expression: {
    cases: [
      ["gd42_main_a", [], ((4n * 1000n + 2n * 100n + 4n * 10n + 1n) * 10n + 3n)],
      ["gd42_branches_and_short_circuit", [], 11n],
      ["gd42_for_range_and_exprs", [], 1n + 8n + 3n + 33n + 4n + 4n + 22n + 3n],
      ["gd42_assign_and_try_and_overwrite", [], 7n + 4n + 1n + 3n + 14n],
      ["gd42_return_sum", [], 8n],
      ["gd42_empty_refs", [], 5n * 100000n + 2n * 10000n + 4n * 1000n + 5n * 100n + 9n],
    ],
  },
};

const stringSamples = ["", "hello hello", "l", "a\0b", "\u{1f600}", "\ue000", " \tAbC\r\n", "\ud800", "\ude00", "aa"];
for (const count of [0, 1, 4095, 4096, 4097, 8192]) {
  const chunks = Math.min(1024, Math.ceil(count / 4096));
  const fold = (identity, initial, value, combine) => {
    if (!chunks) return identity;
    const partials = [];
    for (let chunk = 0; chunk < chunks; chunk++) {
      const first = Math.floor(count / chunks) * chunk + Math.floor((count % chunks) * chunk / chunks);
      const last = Math.floor(count / chunks) * (chunk + 1) + Math.floor((count % chunks) * (chunk + 1) / chunks);
      let total = initial;
      for (let index = first; index < last; index++) total = combine(total, value(index));
      partials.push(total);
    }
    return partials.reduce(combine, identity);
  };
  // TZ11: the scheduler's suite checks the same reductions.
  for (const suite of [suites.parallel, suites.parallel_scheduler]) {
    suite.cases.push(["parallel_subtract", [BigInt(count)], fold(10n, 10n, (index) => BigInt(index % 7), (left, right) => BigInt.asIntN(64, left - right))]);
    suite.cases.push(["parallel_copy_reduce", [BigInt(count)], fold(1n, 1n, BigInt, (left, right) => left + right)]);
    suite.cases.push(["parallel_float", [BigInt(count)], BigInt(fold(0, 0, (index) => index % 3 === 0 ? 1e16 : index % 3 === 1 ? 1 : -1e16, (left, right) => left + right))]);
  }
}
const wrapHash = (value) => BigInt.asIntN(64, value);
function textHash(text, utf8) {
  const units = utf8 ? [...Buffer.from(text, "utf8")] : text.split("").map((character) => character.charCodeAt(0));
  return units.reduce((result, value) => wrapHash(result * 31n + BigInt(value)), BigInt(units.length));
}
for (const utf8 of [false, true]) {
  const indices = stringSamples.map((_, index) => index).filter((index) => !utf8 || ![7, 8].includes(index));
  for (const first of indices) for (const second of indices) {
    const text = stringSamples[first], needle = stringSamples[second];
    const textBytes = Buffer.from(text, "utf8"), needleBytes = Buffer.from(needle, "utf8");
    const parts = needle === "" && utf8 ? Array.from(text) : text.split(needle);
    const emptyReplaced = utf8 ? (text === "" ? "-" : `-${Array.from(text).join("-")}-`) : text.replaceAll("", "-");
    const values = [
      utf8 ? textBytes.indexOf(needleBytes) : text.indexOf(needle),
      utf8 ? textBytes.lastIndexOf(needleBytes) : text.lastIndexOf(needle),
      Number(text.includes(needle)), Number(text.startsWith(needle)), Number(text.endsWith(needle)),
      textHash(needle === "" ? emptyReplaced : text.replaceAll(needle, "-"), utf8),
      parts.reduce((total, part) => wrapHash(total * 31n + textHash(part, utf8)), BigInt(parts.length)),
      textHash(text + needle, utf8), textHash(`${text}-${needle}`, utf8),
      textHash(text.replace(/^[\t\n\v\f\r ]+|[\t\n\v\f\r ]+$/g, ""), utf8),
      textHash(text.replace(/[A-Z]/g, (letter) => letter.toLowerCase()), utf8),
      textHash(text.replace(/[a-z]/g, (letter) => letter.toUpperCase()), utf8),
      utf8 ? Math.sign(Buffer.compare(textBytes, needleBytes)) : text < needle ? -1 : text > needle ? 1 : 0,
      textHash(text.repeat(2), utf8),
    ];
    for (const [operation, expected] of values.entries()) suites.string_library.cases.push([utf8 ? "utf8_operation" : "text_operation", [operation, BigInt(first), BigInt(second)], BigInt(expected)]);
  }
  for (const which of indices) {
    const text = stringSamples[which], bytes = Buffer.from(text, "utf8"), length = utf8 ? bytes.length : text.length;
    for (let first = -1; first <= length + 1; first++) for (let last = -1; last <= length + 1; last++) {
      const boundary = (offset) => offset === 0 || offset === length || (bytes[offset] & 0xc0) !== 0x80;
      const valid = first >= 0 && first <= last && last <= length && (!utf8 || (boundary(first) && boundary(last)));
      const expected = valid ? textHash(utf8 ? bytes.subarray(first, last).toString("utf8") : text.slice(first, last), utf8) : -1n;
      suites.string_library.cases.push([utf8 ? "utf8_slice" : "text_slice", [BigInt(which), BigInt(first), BigInt(last)], expected]);
    }
  }
}

// D14: tests/fixtures/text_class/Main.tz runs the string_library operations through Text, so those references apply.
{
  suites.text_class.cases.push(...suites.string_library.cases.filter(([name]) => /^(text|utf8)_(operation|slice)$/.test(name)));
  const whitespace = "[\\t\\n\\v\\f\\r ]";
  for (const utf8 of [false, true]) {
    const indices = stringSamples.map((_, index) => index).filter((index) => !utf8 || ![7, 8].includes(index));
    const units = (text) => (utf8 ? Buffer.byteLength(text, "utf8") : text.length);
    const prefix = utf8 ? "utf8" : "text";
    for (const which of indices) {
      const text = stringSamples[which];
      const bytes = Buffer.from(text, "utf8");
      const trimmedStart = text.replace(new RegExp(`^${whitespace}+`), "");
      const trimmedEnd = text.replace(new RegExp(`${whitespace}+$`), "");
      const trimmed = text.replace(new RegExp(`^${whitespace}+|${whitespace}+$`, "g"), "");
      const extra = [units(text), Number(text === ""), textHash(trimmedStart, utf8), textHash(trimmedEnd, utf8), textHash(text, utf8), 0, units(trimmed)];
      for (const [operation, expected] of extra.entries()) suites.text_class.cases.push([`${prefix}_extra`, [operation, BigInt(which)], BigInt(expected)]);
      const length = units(text);
      for (let first = -1; first <= length + 1; first++) for (let count = -1; count <= length + 1; count++) {
        const boundary = (offset) => offset === 0 || offset === length || (bytes[offset] & 0xc0) !== 0x80;
        const last = first + count;
        const valid = first >= 0 && count >= 0 && last <= length && (!utf8 || (boundary(first) && boundary(last)));
        const expected = valid ? textHash(utf8 ? bytes.subarray(first, last).toString("utf8") : text.slice(first, last), utf8) : -1n;
        suites.text_class.cases.push([`${prefix}_sub`, [BigInt(which), BigInt(first), BigInt(count)], expected]);
      }
    }
    for (const first of indices) for (const second of indices) {
      const text = stringSamples[first], other = stringSamples[second];
      const less = utf8 ? Buffer.compare(Buffer.from(text, "utf8"), Buffer.from(other, "utf8")) < 0 : text < other;
      suites.text_class.cases.push([`${prefix}_order`, [BigInt(first), BigInt(second)], BigInt(Number(less) + 2 * Number(text === other))]);
      const parts = other === "" && utf8 ? Array.from(text) : text.split(other);
      suites.text_class.cases.push([`${prefix}_pieces`, [BigInt(first), BigInt(second)], BigInt(parts.length)]);
    }
  }
}
// D14 Phase 2: independent references for tests/fixtures/regex_text/Main.tz. A span is in UTF-16 units for string and
// in bytes for utf8string.
{
  const samples = ["", "abc", "a1b22c333", "\u{1f600}7\u{1f600}", "007 and 42", "x"];
  for (const utf8 of [false, true]) {
    const prefix = utf8 ? "utf8" : "text";
    const offset = (text, index) => (utf8 ? Buffer.byteLength(text.slice(0, index), "utf8") : index);
    for (const [which, text] of samples.entries()) {
      const spans = [...text.matchAll(/\d+/g)].map((found) => [offset(text, found.index), offset(text, found.index + found[0].length)]);
      const spanHash = spans.reduce((total, [first, last]) => wrapHash(total * 31n + BigInt(first * 7 + last)), BigInt(spans.length));
      const first = spans.length ? BigInt(spans[0][0] * 1000 + spans[0][1]) : -1n;
      suites.regex_text.cases.push([`${prefix}_spans`, [BigInt(which)], spanHash]);
      suites.regex_text.cases.push([`${prefix}_first`, [BigInt(which)], first]);
      suites.regex_text.cases.push([`${prefix}_replaced`, [BigInt(which)], textHash(text.replace(/\d+/g, "<$&>"), utf8)]);
      suites.regex_text.cases.push([`${prefix}_pieces`, [BigInt(which)], BigInt(text.split(/\d+/).length)]);
      suites.regex_text.cases.push([`${prefix}_groups`, [BigInt(which)], /(\d)(\d*)/.test(text) ? 3n : -1n]);
    }
  }
  for (const which of samples.keys()) suites.regex_text.cases.push(["same_as_direct", [BigInt(which)], 1n]);
}

function hashBytes(bytes) {
  return bytes.reduce((hash, byte) => BigInt.asUintN(64, (hash ^ BigInt(byte)) * 1099511628211n), 14695981039346656037n);
}
function littleEndian(value, bytes = 8) {
  return Array.from({ length: bytes }, (_, index) => Number((BigInt(value) >> BigInt(index * 8)) & 255n));
}
function scalarHash(tag, value, bytes) {
  return BigInt.asIntN(64, hashBytes([...littleEndian(tag), ...littleEndian(value, bytes)]));
}
for (let kind = 0; kind < 10; kind++) {
  const bytes = 1 << (kind % 5);
  for (const seed of [min, -1n, 0n, 1n, 127n, 256n, max]) {
    suites.deriving.cases.push(["hash_integer", [BigInt(kind), seed], scalarHash(0x10 + kind % 5, bytes === 16 ? seed << 72n : seed, bytes)]);
  }
}
for (const [kind, bits, fraction, bias] of [[0, 16, 10, 15], [1, 32, 23, 127], [2, 64, 52, 1023], [3, 128, 112, 16383]]) {
  const sign = 1n << BigInt(bits - 1);
  const infinity = BigInt(bias * 2 + 1) << BigInt(fraction);
  const values = [0n, 0n, BigInt(bias) << BigInt(fraction) | 1n << BigInt(fraction - 1), sign | BigInt(bias + 1) << BigInt(fraction) | 1n << BigInt(fraction - 2), infinity, sign | infinity, infinity | 1n << BigInt(fraction - 1)];
  values.forEach((value, which) => suites.deriving.cases.push(["hash_real", [BigInt(kind), BigInt(which)], scalarHash(0x21 + kind, value, bits / 8)]));
}
for (const [kind, bits, fraction, bias] of [[0, 32, 23, 101], [1, 64, 53, 398], [2, 128, 113, 6176]]) {
  const sign = 1n << BigInt(bits - 1);
  const values = [BigInt(bias - 1) << BigInt(fraction) | 12n, BigInt(bias - 1) << BigInt(fraction) | 12n, BigInt(bias) << BigInt(fraction), BigInt(bias) << BigInt(fraction), sign | BigInt(bias) << BigInt(fraction) | 12n, 31n << BigInt(bits - 6), 30n << BigInt(bits - 6), sign | 30n << BigInt(bits - 6)];
  values.forEach((value, which) => suites.deriving.cases.push(["hash_decimal", [BigInt(kind), BigInt(which)], scalarHash(0x32 + kind, value, bits / 8)]));
}
for (const [which, text] of ["hello", "A\n\"\\\0", "\uD800", "\u{1F600}"].entries()) {
  const units = Array.from({ length: text.length }, (_, index) => text.charCodeAt(index));
  suites.deriving.cases.push(["hash_text", [BigInt(which)], BigInt.asIntN(64, hashBytes([...littleEndian(0x53), ...littleEndian(units.length), ...units.flatMap((unit) => littleEndian(unit, 2))]))]);
}
for (const [which, text] of ["hello", "\u{1F600}"].entries()) {
  const bytes = [...Buffer.from(text)];
  suites.deriving.cases.push(["hash_utf8", [BigInt(which)], BigInt.asIntN(64, hashBytes([...littleEndian(0x73), ...littleEndian(bytes.length), ...bytes]))]);
}
for (const [which, value] of [0, 39, 0xD800, 0x3042, 0x1F600].entries()) {
  suites.deriving.cases.push(["hash_character", [BigInt(which)], scalarHash(which < 3 ? 0x43 : 0x63, value, which < 3 ? 2 : 4)]);
}
for (const value of [0, 1]) suites.deriving.cases.push(["hash_boolean", [value], scalarHash(1, value, 8)]);
suites.deriving.cases.push(["hash_unit", [], BigInt.asIntN(64, hashBytes(littleEndian(2)))]);
function compositeHash(tag, components) {
  return hashBytes([...littleEndian(tag), ...littleEndian(components.length), ...components.flatMap((hash, index) => [...littleEndian(index), ...littleEndian(hash)])]);
}
function unionHash(index, payload = -1n) {
  return hashBytes([...littleEndian(0x55), ...littleEndian(index), ...littleEndian(payload)]);
}
const integerHashes = [1n, 2n, 3n].map((value) => scalarHash(0x13, value, 8));
const textHashAbc = hashBytes([...littleEndian(0x53), ...littleEndian(3), ...[97, 98, 99].flatMap((unit) => littleEndian(unit, 2))]);
const structuralHashes = [
  compositeHash(0x52, integerHashes.slice(0, 2)), unionHash(0), unionHash(1, scalarHash(0x13, 42n, 8)),
  unionHash(2, compositeHash(0x54, [scalarHash(0x23, 0x3ff8000000000000n, 8), scalarHash(0x23, 0xc004000000000000n, 8)])),
  unionHash(1, compositeHash(0x54, [unionHash(0), scalarHash(0x13, 42n, 8), unionHash(0)])),
  compositeHash(0x41, integerHashes), compositeHash(0x4c, integerHashes),
  compositeHash(0x54, [scalarHash(0x13, 42n, 8), textHashAbc]), compositeHash(0x52, []),
];
structuralHashes.forEach((hash, which) => suites.deriving.cases.push(["hash_structure", [BigInt(which)], BigInt.asIntN(64, hash)]));
suites.deriving.cases.push(["hash_default_decimal", [], scalarHash(0x33, 398n << 53n, 8)]);
// PM01: independent references for tests/fixtures/value_layout/Main.tz. A case index, never the width
// of the stored tag, is what a program sees, orders by, and hashes.
{
  const layout = suites.value_layout.cases;
  const edge = (edges, fallback) => (k) => (edges.includes(k) ? k : fallback);
  const index = { narrow: edge([255, 254, 128, 127, 1], 0), mid: edge([159, 128, 127, 1], 0), wide: edge([256, 255, 128, 1], 0), big: edge([0, 1, 2, 255, 256], 3) };
  const bigValue = (k) => ({ 0: 41, 1: 5, 2: 5, 255: 255, 256: 256 })[k] ?? 3;
  const bigHash = (k) => {
    if (index.big(k) === 0) return unionHash(0, scalarHash(0x13, 41n, 8));
    if (index.big(k) === 1) return unionHash(1, scalarHash(0x23, 0x4004000000000000n, 8));
    if (index.big(k) === 2) return unionHash(2, canonicalTextHash("owned"));
    return unionHash(index.big(k));
  };
  const order = (x, y) => BigInt((x < y ? 1 : 0) + (x === y ? 2 : 0) + (x > y ? 4 : 0));
  const picks = [0, 1, 2, 3, 126, 127, 128, 129, 159, 254, 255, 256, 257];
  for (const k of picks) {
    layout.push(["narrow", [BigInt(k)], BigInt(index.narrow(k))], ["wide", [BigInt(k)], BigInt(index.wide(k))], ["big", [BigInt(k)], BigInt(bigValue(k))]);
    layout.push(["narrow_hash", [BigInt(k)], BigInt.asIntN(64, unionHash(index.narrow(k)))], ["wide_hash", [BigInt(k)], BigInt.asIntN(64, unionHash(index.wide(k)))], ["big_hash", [BigInt(k)], BigInt.asIntN(64, bigHash(k))]);
    for (const other of picks) {
      layout.push(["mid_order", [BigInt(k), BigInt(other)], order(index.mid(k), index.mid(other))]);
      layout.push(["narrow_equal", [BigInt(k), BigInt(other)], BigInt(+(index.narrow(k) === index.narrow(other)))]);
      layout.push(["wide_equal", [BigInt(k), BigInt(other)], BigInt(+(index.wide(k) === index.wide(other)))]);
      layout.push(["big_equal", [BigInt(k), BigInt(other)], BigInt(+(index.big(k) === index.big(other)))]);
    }
  }
  for (const count of [0, 1, 300, 5000]) {
    const sum = (modulus, value) => BigInt(Array.from({ length: count }, (_, i) => value(i % modulus)).reduce((total, item) => total + item, 0));
    layout.push(["narrow_array", [BigInt(count)], sum(256, index.narrow)], ["wide_array", [BigInt(count)], sum(257, index.wide)], ["big_array", [BigInt(count)], sum(257, bigValue)]);
  }
  // The payload area: each case reads back what it was built with, in arrays whose element size is not a power of two.
  const byte = (n) => Number(BigInt.asIntN(8, BigInt(n)));
  const shapeValue = (i) => (i % 3 === 0 ? (i + 1) ** 2 : i % 3 === 1 ? 2 * i : -1);
  const smallValue = (i) => (i % 3 === 0 ? +(i % 2 === 0) : i % 3 === 1 ? byte(i) : 7);
  const references = {
    shapes: shapeValue,
    smalls: smallValue,
    wideness: (i) => (i % 3 === 0 ? i + 1000 : i % 3 === 1 ? byte(i) : -5),
    riches: (i) => (i % 4 === 0 ? 1 + String(i).length : i % 4 === 1 ? i : i % 4 === 2 ? i + 1 : -3),
    nesteds: (i) => (i % 3 === 0 ? shapeValue(i) : i % 3 === 1 ? smallValue(i) : 11),
    lanes: (i) => (i % 4 === 0 ? 6 : i % 4 === 1 ? 4 : i % 4 === 2 ? byte(i) : -1),
  };
  for (const [name, value] of Object.entries(references)) {
    for (const count of [0, 1, 2, 3, 7, 100, 300]) {
      layout.push([name, [BigInt(count)], BigInt(Array.from({ length: count }, (_, i) => value(i)).reduce((total, item) => total + item, 0))]);
    }
  }
  // The niche: a negative length is the nullary case, so every option reads back as it was built, and
  // dropping, moving out, and assigning over it free each string and array exactly once (`live == 0`).
  const width = (n) => String(n).length;
  const present = (i) => 1 + width(i);
  const options = {
    names: (i) => (i % 3 === 0 ? present(i) : -1),
    labels: (i) => (i % 2 === 0 ? present(i) : -1),
    text_options: (i) => (i % 4 === 0 ? present(i) : -2),
    number_options: (i) => (i % 3 === 1 ? (i % 5) * 1000 + (i % 5 > 0 ? i : 0) : -3),
    word_options: (i) => (i % 2 === 0 ? i % 4 : -4),
    consume: (i) => (i % 4 === 0 ? present(i) : 4),
    reassign: (i) => (i % 2 === 0 ? present(4 * i) : -2),
    holders: (i) => i + (i % 4 === 0 ? present(i) : -2) + (i % 5 === 0 ? 2 : -4),
    nested_options: (i) => (i % 3 === 0 ? -1 : i % 3 === 1 ? -2 : present(i)),
  };
  for (const [name, value] of Object.entries(options)) {
    for (const count of [0, 1, 2, 3, 7, 100, 300]) {
      layout.push([name, [BigInt(count)], BigInt(Array.from({ length: count }, (_, i) => value(i)).reduce((total, item) => total + item, 0))]);
    }
  }
  const combinators = (i) => {
    const first = i % 4 === 0 ? `s${i}!` : null;
    const second = first !== null && first.length > 3 ? `${first}?` : null;
    const third = second !== null && second.length > 4 ? second : null;
    return (third ?? "fallback").length;
  };
  for (const i of [0, 1, 2, 4, 5, 8, 12, 99, 100, 1000]) {
    layout.push(["combinators", [BigInt(i)], BigInt(combinators(i))]);
    layout.push(["sequences", [BigInt(i)], BigInt(100 + 3 + width(i) + 1)]);
    layout.push(["captured", [BigInt(i)], BigInt(2 * (i % 4 === 0 ? present(i) : -2))]);
    layout.push(["tasked", [BigInt(i)], BigInt(i % 4 === 0 ? present(i) : -2)]);
  }
  // An option of a reference: the first value above 5 and the smallest one, or the numbers that stand for none.
  for (const count of [0, 1, 2, 3, 7, 12, 100, 300]) {
    const values = Array.from({ length: count }, (_, i) => (i * 7) % 11);
    const smallest = count === 0 ? -1 : Math.min(...values);
    const first = values.find((value) => value > 5);
    layout.push(["references", [BigInt(count)], BigInt(smallest + (first === undefined ? -2 : first * 100) - 3)]);
    layout.push(["word_references", [BigInt(count)], BigInt(count > 100 ? 4000 + count : -1)]);
  }
  // Derived Eq, Ord, Hash and Display of `Tagline = Hushed | Words of string`, a union without a tag: a case is its
  // index, then its text, and a text compares by UTF-16 code units.
  const tagline = (i) => (i % 3 === 0 ? { index: 0, text: "" } : { index: 1, text: `t${i}` });
  const lineOrder = (x, y) => (x.index !== y.index ? Math.sign(x.index - y.index) : x.text < y.text ? -1 : x.text > y.text ? 1 : 0);
  for (const left of [0, 1, 2, 3, 10]) {
    for (const right of [0, 1, 2, 3, 10, 20]) {
      const order = lineOrder(tagline(left), tagline(right));
      layout.push(["tagline_flags", [BigInt(left), BigInt(right)], BigInt((order === 0 ? 1 : 2) + (order < 0 ? 4 : 0) + (order <= 0 ? 8 : 0) + (order > 0 ? 16 : 0) + (order >= 0 ? 32 : 0))]);
    }
  }
  for (const i of [0, 1, 2, 3, 10, 99]) {
    const line = tagline(i);
    layout.push(["tagline_hash", [BigInt(i)], BigInt.asIntN(64, line.index === 0 ? unionHash(0) : unionHash(1, canonicalTextHash(line.text)))]);
    layout.push(["tagline_display", [BigInt(i)], canonicalTextHash(line.index === 0 ? "Hushed" : `Words ${quotedLiteral(line.text, 0)}`)]);
  }
}
// PM01 Phase 3a: independent references for tests/fixtures/record_layout/Main.tz. Each one repeats the arithmetic
// of the source on BigInt, so that a field that is read or written at the wrong place gives another number.
{
  const records = suites.record_layout.cases;
  const gauge = (n) => ({ flag: n % 2n === 0n, count: n * 1000003n, tag: n % 100n, ratio8: 2n * n });
  const gaugeSum = (g) => (g.flag ? 1n : 0n) + g.count * 3n + g.tag * 5n + g.ratio8 * 7n;
  const spread = (i) => ({ a: i % 7n, b: i * 1000n + 17n, c: i % 5n, d: i * 3n, e: i % 3n === 0n });
  const spreadSum = (s) => s.a + s.b * 2n + s.c * 3n + s.d * 5n + (s.e ? 7n : 0n);
  const digits = (n) => BigInt(n.toString().length);
  const ledgerSum = (n, { open = n % 2n === 0n, level = n % 50n } = {}) => (open ? 1n : 0n) + (6n + digits(n)) * 10n + level * 100n + (3n * n + 3n) * 1000n;
  const rowSum = (n) => (n % 2n === 0n ? 1n : 0n) + (n % 50n) * 100n + (3n * n + 3n) * 1000n;
  const slotSum = (i) => (i % 3n === 0n ? 1n : i % 3n === 1n ? 2n + gaugeSum(gauge(i)) : 3n + gaugeSum(gauge(i)) + spreadSum(spread(i)));
  const keyedCode = ([a, b, c]) => a * 1000000n + b * 1000n + c;
  const compare = (x, y) => {
    for (let i = 0; i < 3; i++) if (x[i] !== y[i]) return x[i] < y[i] ? -1 : 1;
    return 0;
  };
  const sumOver = (count, f) => {
    let total = 0n;
    for (let i = 0n; i < count; i++) total += f(i);
    return total;
  };
  for (const n of [0n, 1n, 2n, 3n, 7n, 12n, 50n, 99n, 100n, 101n, 1000n]) {
    const g = gauge(n);
    records.push(["gauges", [n], gaugeSum(g)]);
    records.push(["updates", [n], gaugeSum({ ...g, count: g.count + 1n, tag: 9n }) * 10007n + gaugeSum(g)]);
    records.push(["captured", [n], 2n * gaugeSum(g)]);
    records.push(["tasked", [n], gaugeSum(g)]);
    records.push(["borrowed", [n], g.tag * 1000n + (g.flag ? 1n : 0n)]);
    records.push(["crates", [n], (g.flag ? 1n : 0n) + gaugeSum(g) * 3n + n * 11n * 5n + n * 13n * 7n + g.tag]);
    // The flags of the three cargos: wide first and last, the text's first, the flag's last.
    const marks = (g.flag ? 1n : 0n) + (n % 3n === 0n ? 2n : 0n) + 4n + 32n;
    records.push(["cargos", [n], n * 3n * 1000n + (5n + digits(n)) * 100n + (n % 4n === 0n ? 64n : 0n) + marks]);
    records.push(["ledgers", [n], ledgerSum(n)]);
    records.push(["moved", [n], (6n + digits(n)) * 1000n + (n % 50n) + (3n * n + 3n) * 100000n]);
    records.push(["projected", [n], (6n + digits(n)) * 10n + (n % 50n)]);
    records.push(["replaced", [n], ledgerSum(n, { open: true, level: 9n })]);
    records.push(["options", [n], g.flag ? gaugeSum(g) : -1n]);
    records.push(["lanes", [n], 8n * n * 100n + 35n]);
    // Origin: 1 + 42 * 3 + 7 * 5 + 20 * 7 = 302; Pins[0] sums to 41 and Pins[1] to 78.
    records.push(["statics", [n], 302n + (n % 2n === 0n ? 41n : 78n) * 1000n + 42n * n]);
  }
  for (const count of [0n, 1n, 2n, 5n, 33n, 100n]) {
    const keys = Array.from({ length: Number(count) }, (_, i) => [BigInt((i * 41) % 5), BigInt((i * 7919) % 101), BigInt(i % 3)]);
    const sorted = [...keys].sort(compare);
    records.push(["ordered", [count], count === 0n ? 0n : keyedCode(sorted[0]) + keyedCode(sorted[sorted.length - 1]) * 100000000n]);
    const spreads = Array.from({ length: Number(count) }, (_, i) => spread(BigInt(i)));
    const spreadTotal = spreads.reduce((total, s) => total + spreadSum(s), 0n);
    records.push(["spreads", [count], count === 0n ? spreadTotal : spreadTotal * 100n + spreads[spreads.length - 1].d]);
    records.push(["ledger_array", [count], sumOver(count, ledgerSum) + count]);
    records.push(["row_copies", [count], sumOver(count, rowSum) * 4n]);
    records.push(["slots", [count], sumOver(count, slotSum)]);
    const map = new Map();
    for (let step = 0n; step < count; step++) map.set(`${step % 2n === 0n ? 1 : 0},${step % 13n},${step % 7n}`, step);
    records.push(["keyed_map", [count], BigInt(map.size) * 1000n + (map.has("1,4,4") ? map.get("1,4,4") : -1n)]);
  }
  // Records that differ in one field, and in every field, in each position of the declared order.
  const inputs = [[0n, 5n, 3n], [1n, 5n, 3n], [1n, 4n, 3n], [1n, 5n, 2n], [2n, 1n, 0n]];
  for (const x of inputs) {
    for (const y of inputs) {
      const order = compare(x, y);
      records.push(["keyed_flags", [...x, ...y], BigInt((order === 0 ? 1 : 2) + (order < 0 ? 4 : 0) + (order <= 0 ? 8 : 0) + (order > 0 ? 16 : 0) + (order >= 0 ? 32 : 0))]);
    }
    records.push(["keyed_hash", x, BigInt.asIntN(64, compositeHash(0x52, [scalarHash(0x10, x[0], 1), scalarHash(0x13, x[1], 8), scalarHash(0x10, x[2], 1)]))]);
    records.push(["keyed_display", x, canonicalTextHash(`Keyed { a: ${x[0]}, b: ${x[1]}, c: ${x[2]} }`)]);
  }
}
function canonicalTextHash(text) {
  return BigInt.asIntN(64, hashBytes([...littleEndian(0x53), ...littleEndian(text.length), ...Array.from({ length: text.length }, (_, index) => text.charCodeAt(index)).flatMap((unit) => littleEndian(unit, 2))]));
}
function quotedLiteral(text, kind) {
  const delimiter = kind >= 2 ? "'" : '"';
  const prefix = kind % 2 ? "u8" : "";
  const escapes = new Map([[0, "0"], [9, "t"], [10, "n"], [13, "r"]]);
  const content = [...text].map((character) => {
    const scalar = character.codePointAt(0);
    if (character === delimiter || character === "\\") return `\\${character}`;
    if (escapes.has(scalar)) return `\\${escapes.get(scalar)}`;
    if (scalar < 32 || scalar === 127 || (scalar >= 0xd800 && scalar <= 0xdfff)) {
      const hex = scalar.toString(16).toUpperCase().padStart(4, "0");
      return prefix ? `\\u{${hex}}` : `\\u${hex}`;
    }
    return character;
  }).join("");
  return `${prefix}${delimiter}${content}${delimiter}`;
}
for (const value of [0, 1, 9, 10, 13, 31, 34, 39, 92, 127, 128, 0x3042, 0xd7ff, 0xd800, 0xdbff, 0xdc00, 0xdfff, 0xe000, 0xffff]) {
  suites.deriving.cases.push(["display_character", [BigInt(value)], canonicalTextHash(`Quote { value: ${quotedLiteral(String.fromCharCode(value), 2)} }`)]);
}
for (const value of [0, 1, 9, 10, 13, 39, 92, 127, 128, 0x3042, 0xffff, 0x1f600, 0x10ffff]) {
  suites.deriving.cases.push(["display_utf8_character", [BigInt(value)], canonicalTextHash(`Quote { value: ${quotedLiteral(String.fromCodePoint(value), 3)} }`)]);
}
for (const [which, text] of ["", "A\n\r\t\"\\\0\u0001\u001F\u007F", "\uD800x\uDC00", "\uD800\uD801\uDC01\uDC02x", "\u{1F600}", "'plain'"].entries()) {
  suites.deriving.cases.push(["display_text", [BigInt(which)], canonicalTextHash(`Quote { value: ${quotedLiteral(text, 0)} }`)]);
}
for (const [which, text] of ["A\n\r\t\"\\\0\u0001\u001F\u007F", "\u{1F600}"].entries()) {
  suites.deriving.cases.push(["display_utf8_text", [BigInt(which)], canonicalTextHash(`Quote { value: ${quotedLiteral(text, 1)} }`)]);
}
suites.deriving.cases.push(["display_point", [], canonicalTextHash("Point { x: 1, y: 2 }")]);
for (const [which, text] of ["First", "Number 42", "Pair (1.5, -2.5)", "Node (Leaf, 42, Leaf)", "Empty { }", '[("a\\n", 1), ("b", 2)]', '[|"a", "b"|]', "[||]", "Quote { value: Point { x: 1, y: 2 } }"].entries()) {
  suites.deriving.cases.push(["display_structure", [BigInt(which)], canonicalTextHash(text)]);
}
for (const count of [0, 1, 10000]) {
  suites.deriving.cases.push(["display_large", [BigInt(count)], canonicalTextHash(`[${Array.from({ length: count }, (_, index) => index).join(", ")}]`)]);
}

// The fixture without the part of its Main.tz from the line `marker` on (the exports that are native only), for
// WebAssembly; the suite's `cases` are the exports above the line.
function wasmPart(fixture, marker, directory) {
  mkdirSync(directory, { recursive: true });
  for (const file of readdirSync(fixture).filter((file) => /\.t[zt]$/.test(file))) {
    const text = readFileSync(join(fixture, file), "utf8");
    const at = file === "Main.tz" ? text.indexOf(`\n${marker}`) : -1;
    assert.ok(file !== "Main.tz" || at >= 0, `${fixture}/Main.tz has no line ${marker}`);
    writeFileSync(join(directory, file), at >= 0 ? text.slice(0, at + 1) : text);
  }
  return directory;
}

function run(name, suite) {
  const fixture = join(root, "tests/fixtures", suite.input ?? name);
  const temporary = mkdtempSync(join(tmpdir(), `tsuzuri-${name}-`));
  try {
    cli(["check", fixture]);
    const ir = join(temporary, `${name}.ll`);
    const again = join(temporary, "again.ll");
    // A `tz-` prefix keeps fixture headers from shadowing system headers.
    const headerPath = join(temporary, `tz-${name}.h`);
    cli(["build", fixture, ...(suite.options ?? []), "--emit", "header", ...allocatorOptions, "-o", headerPath]);
    cli(["build", fixture, ...(suite.options ?? []), "--emit", "llvm", ...allocatorOptions, "-o", ir]);
    cli(["build", fixture, ...(suite.options ?? []), "--emit", "llvm", ...allocatorOptions, "-o", again]);
    const sourceIr = readFileSync(ir, "utf8");
    assert.equal(sourceIr, readFileSync(again, "utf8"), `${name}: IR is deterministic`);
    const declarations = sourceIr.match(/^declare .*$/gm) ?? [];
    const declaredNames = declarations.map((line) => line.match(/@([^\s(]+)\(/)[1]);
    assert.equal(new Set(declaredNames).size, declaredNames.length, `${name}: declarations are deduplicated`);
    suite.inspect?.(sourceIr, readFileSync(headerPath, "utf8"));
    // The host allocator's IR calls only tsuzuri_host_*, so nothing is renamed.
    if (hostAllocator) assert.ok(!/@(malloc|free|realloc)\(/.test(sourceIr), `${name}: the host allocator replaces the C library`);
    let trackedIr = hostAllocator ? sourceIr : sourceIr.replaceAll("@malloc", "@tracked_alloc").replaceAll("@calloc", "@tracked_calloc").replaceAll("@free", "@tracked_free").replaceAll("@realloc", "@tracked_realloc");
    if (sanitizerKind) trackedIr = trackedIr.replace(/ nounwind(?=[^{}\n]* \{)/g, ` nounwind sanitize_${sanitizerKind}`);
    writeFileSync(ir, trackedIr);
    const traps = suite.traps ?? [];
    // Natively the traps of `traps`, then those of `nativeTraps` (WebAssembly runs `traps` and `wasmTraps`).
    const nativeTraps = [...traps, ...suite.nativeTraps ?? []];
    // Entries that must finish at once (a loop over an empty window). They are not in `cases`: native, each one runs in
    // its own process and WASM in a child Node process, both under a SIGKILL timer, never in this process.
    const bounded = suite.bounded ?? [];
    const host = join(temporary, "host.c");
    writeFileSync(host, `
#undef NDEBUG
#include <assert.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdatomic.h>
#include <stdlib.h>
#include <string.h>
#ifdef _WIN32
#include <windows.h>
#else
#include <errno.h>
#include <signal.h>
#include <sys/resource.h>
#include <sys/wait.h>
#include <unistd.h>
static void trap_exit_handler(int sig) {
    _Exit(128 + (sig & 0x7f));
}
static void install_trap_exit_handlers(void) {
#ifdef __linux__
    /* Linux fs/coredump.c ignores RLIMIT_CORE=0 for piped core_pattern (apport), using 1 to skip it. */
    struct rlimit rl = {1, 1};
#else
    struct rlimit rl = {0, 0};
#endif
    (void)setrlimit(RLIMIT_CORE, &rl);
    (void)signal(SIGILL, trap_exit_handler);
    (void)signal(SIGTRAP, trap_exit_handler);
    (void)signal(SIGABRT, trap_exit_handler);
    (void)signal(SIGFPE, trap_exit_handler);
}
#endif
#include "tz-${name}.h"
static _Atomic uint64_t live;
${smallAllocator && sourceIr.includes("@tsuzuri_small_stats(") ? `void tsuzuri_small_stats(uint64_t *out);
/* The size classes' own malloc blocks (regions, leaves, caches) stay live; out[4] is their size. */
static int balanced(void) {
    uint64_t stats[5];
    tsuzuri_small_stats(stats);
    return stats[0] == stats[1] && live == stats[4];
}
#define NO_LEAK balanced()` : "#define NO_LEAK (live == 0)"}
void *tracked_alloc(uint64_t size) {
    uint64_t *p = malloc((size_t)size + 16);
    assert(p);
    p[0] = size;
    p[1] = UINT64_C(0x51a110ca7e);
    live += size;
    return p + 2;
}
void *tracked_calloc(uint64_t count, uint64_t size) { uint64_t total = count * size; void *p = tracked_alloc(total); if (p) memset(p, 0, (size_t)total); return p; }
void tracked_free(void *value) {
    if (!value) return;
    uint64_t *p = (uint64_t *)value - 2;
    assert(p[1] == UINT64_C(0x51a110ca7e));
    p[1] = 0;
    assert(live >= p[0]);
    live -= p[0];
    free(p);
}
  void *tracked_realloc(void *value, uint64_t size) {
    if (!value) return tracked_alloc(size);
    if (!size) { tracked_free(value); return NULL; }
    uint64_t *previous = (uint64_t *)value - 2;
    assert(previous[1] == UINT64_C(0x51a110ca7e));
    uint64_t old_size = previous[0];
    uint64_t *next = realloc(previous, (size_t)size + 16);
    assert(next);
    next[0] = size;
    next[1] = UINT64_C(0x51a110ca7e);
    if (size >= old_size) live += size - old_size; else live -= old_size - size;
    return next + 2;
  }
${hostAllocator ? `void *tsuzuri_host_alloc(uint64_t size, uint64_t align) {
    assert(align == 16 && size >= 16);
    return tracked_alloc(size);
}
void tsuzuri_host_free(void *value, uint64_t size, uint64_t align) {
    assert(value && align == 16 && ((uint64_t *)value)[-2] == size);
    tracked_free(value);
}
void *tsuzuri_host_realloc(void *value, uint64_t old_size, uint64_t new_size, uint64_t align) {
    assert(value && align == 16 && new_size >= 16 && ((uint64_t *)value)[-2] == old_size);
    return tracked_realloc(value, new_size);
}` : ""}
static void run_trap_case(int idx) {
    switch (idx) {
        ${nativeTraps.map(([trap, args], index) => `case ${index}: (void)tz_${trap}(${args.map(cValue).join(", ")}); break;`).join("\n")}
        default: break;
    }
}
int main(int argc, char **argv) {
#ifdef _WIN32
    SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
#else
    if (argc == 2 && strcmp(argv[1], "--all-traps") == 0) {
        fflush(NULL);
        for (int i = 0; i < ${nativeTraps.length}; i++) {
            pid_t pid = fork();
            assert(pid >= 0);
            if (pid == 0) {
                install_trap_exit_handlers();
                run_trap_case(i);
                _Exit(0);
            }
            int st = 0;
            while (waitpid(pid, &st, 0) < 0) { assert(errno == EINTR); }
            if (!(WIFSIGNALED(st) || (WIFEXITED(st) && WEXITSTATUS(st) != 0))) {
                fprintf(stderr, "trap %d did not trap\\n", i);
                return 1;
            }
        }
        return 0;
    }
#endif
    if (argc == 2) {
        int idx = atoi(argv[1]);
        if (idx < ${nativeTraps.length}) {
#ifndef _WIN32
            install_trap_exit_handlers();
#endif
            run_trap_case(idx);
            return 0;
        }
        switch (idx) {
            ${bounded.map(([exported, args, expected], index) => `case ${nativeTraps.length + index}: return tz_${exported}(${args.map(cValue).join(", ")}) == ${cValue(expected)} && NO_LEAK ? 0 : 1;`).join("\n")}
            default: break;
        }
        return 0;
    }
    ${[...suite.cases, ...suite.nativeCases ?? []].map(([exported, args, expected]) =>
    `assert(tz_${exported}(${args.map(cValue).join(", ")}) == ${cValue(expected)}); assert(NO_LEAK);`).join("\n    ")}
    return 0;
}
`);
    for (const optimization of ["0", "3"]) {
      const native = join(temporary, `${name}-O${optimization}${executableSuffix}`);
      execute(clang, [`-O${optimization}`, "-Wno-override-module", "-ffp-contract=off", ...sanitizer, ...nativeOptions,
        `-I${temporary}`, ir, host,
        // The tzroutine scheduler (TZ02), which natively runs Parallel, Mutex and Routine.scope too (TZ11) and
        // holds DataChannel's waits (TZ12): linked when the IR names it, as the driver links it.
        ...(/@tsuzuri_(tz|channel)_/.test(sourceIr) ? [join(root, "src/runtime/tzroutine.c"), ...(process.platform === "win32" ? [] : ["-pthread"])] : []),
        ...nativeLibraries, "-o", native]);
      for (const environment of suite.environments ?? [{}]) execute(native, [], true, environment);
      for (const [index, [exported]] of bounded.entries()) {
        const result = executeBounded(native, [String(nativeTraps.length + index)]);
        assert.equal(result.status, 0, `${name} native O${optimization}: ${exported} returned a wrong value or leaked`);
      }
      // Natively Parallel runs on the Ps of the tzroutine scheduler (TZ12): one, and four.
      if ((name === "parallel" || name === "matrix") && optimization === "3") {
        for (const processors of ["1", "4"]) execute(native, [], true, { TSUZURI_MAXPROCS: processors });
      }
      const canBatchTraps = process.platform !== "win32"
        && nativeTraps.length > 0
        && !/@tsuzuri_(tz|channel)_/.test(sourceIr);
      if (canBatchTraps) {
        execute(native, ["--all-traps"], true);
      } else {
        for (let index = 0; index < nativeTraps.length; index++) {
          const result = execute(native, [String(index)], false);
          assert.ok(result.status !== 0 || result.signal, `${name} native O${optimization}: ${nativeTraps[index][0]} must trap`);
        }
      }
      // A suite of tzroutines is native until WebAssembly has them (TZ09).
      if (suite.nativeOnly) continue;
      const wasm = join(temporary, `${name}-O${optimization}.wasm`);
      const wasmFixture = suite.nativeFrom ? wasmPart(fixture, suite.nativeFrom, join(temporary, "wasm-part")) : fixture;
      cli(["build", wasmFixture, ...(suite.options ?? []), "--target", wasmTarget, ...wasmOptions, `-O${optimization}`, "-o", wasm]);
      const module = new WebAssembly.Module(readFileSync(wasm));
      assert.deepEqual(WebAssembly.Module.imports(module), [], `${name}: WASM has no imports`);
      const exports = new WebAssembly.Instance(module).exports;
      for (const [exported, args, expected] of suite.cases) {
        assert.equal(exports[`tz_${exported}`](...args), expected, `${name} WASM O${optimization}: ${exported}(${args})`);
        const memoryLimit = suite.wasmMemory ?? 16 * 1024 * 1024;
        assert.ok(exports.memory.buffer.byteLength <= memoryLimit, `${name}: WASM stays within ${memoryLimit / 1048576} MiB`);
      }
      for (const [exported, args, expected] of bounded) {
        const result = executeBounded(process.execPath, ["-e", boundedWasmCall, wasm, `tz_${exported}`, ...args.map(String)]);
        assert.equal(result.status, 0, `${name} WASM O${optimization}: ${exported}\n${result.stderr}`);
        assert.equal(result.stdout.trim(), String(expected), `${name} WASM O${optimization}: ${exported}`);
      }
      for (const [trap, args] of [...traps, ...suite.wasmTraps ?? []]) {
        const fresh = new WebAssembly.Instance(module).exports;
        assert.throws(() => fresh[`tz_${trap}`](...args), WebAssembly.RuntimeError, trap);
      }
      const wasmTrapEntries = [...traps, ...(suite.wasmTraps ?? [])];
      if ((suite.trapKind || wasmTrapEntries.some((entry) => entry[2])) && wasmTarget === "wasm32") {
        // The kind (and optional producer "line:column") of each trap: a violated precondition
        // must trap with the expected kind and site, before any later allocation overtakes it.
        const traced = join(temporary, `${name}-trap-kinds-O${optimization}.wasm`);
        cli(["build", fixture, ...(suite.options ?? []), "--target", wasmTarget, ...wasmOptions, "--trap-info", `-O${optimization}`, "-o", traced]);
        const { sites } = JSON.parse(readFileSync(`${traced}.trap.json`, "utf8"));
        const boundary = createBoundary(new WebAssembly.Module(readFileSync(traced)), { sites });
        for (const [trap, args, kind = suite.trapKind, location] of wasmTrapEntries) {
          if (!kind) continue;
          const result = boundary.call(`tz_${trap}`, ...args);
          assert.equal(result.ok, false, `${name} O${optimization}: ${trap}(${args}) must trap`);
          assert.equal(result.trap.kind, kind, `${name} O${optimization}: ${trap}(${args}) trapped with the wrong kind`);
          if (location) {
            assert.equal(`${result.trap.line}:${result.trap.column}`, location, `${name} O${optimization}: ${trap}(${args}) trapped at the wrong location`);
          }
        }
      }
      if (name === "fusion_traps" && wasmTarget === "wasm32") {
        // Under a smaller --wasm-max-memory, WasmHeapFits<ubyte>(10000000) must stay trapping so
        // an early exit in the consumer cannot skip the later producer iteration's heap check.
        const small = join(temporary, `fusion_traps-small-O${optimization}.wasm`);
        cli(["build", fixture, ...(suite.options ?? []), "--target", wasmTarget, ...wasmOptions, "--wasm-max-memory", "8MiB", "--trap-info", `-O${optimization}`, "-o", small]);
        const { sites } = JSON.parse(readFileSync(`${small}.trap.json`, "utf8"));
        const boundary = createBoundary(new WebAssembly.Module(readFileSync(small)), { sites });
        const result = boundary.call("tz_seek_small", 0n);
        assert.equal(result.ok, false, `fusion_traps O${optimization}: seek_small must trap under 8MiB limit`);
        assert.equal(result.trap.kind, "allocation failed", `fusion_traps O${optimization}: seek_small trapped with wrong kind`);
      }
      if (name === "recursive_types") {
        const measured = join(temporary, `recursive-traps-${optimization}.wasm`);
        cli(["build", fixture, ...(suite.options ?? []), "--target", wasmTarget, ...wasmOptions, "--trap-info", `-O${optimization}`, "-o", measured]);
        const checked = new WebAssembly.Instance(new WebAssembly.Module(readFileSync(measured))).exports;
        assert.equal(checked.tz_deep_clone(50000n), 100003n);
        assert.equal(checked.tz_mutual_clone(20000n), 43n);
        assert.throws(() => checked.tz_deep_drop(1000000n), WebAssembly.RuntimeError);
        assert.ok(checked.tsuzuri_trap_site() > 0);
      }
    }
    return suite.cases.length + bounded.length;
  } finally {
    removeDirectory(temporary);
  }
}

function debugOutputChecks() {
  const directory = mkdtempSync(join(tmpdir(), "tsuzuri-debug-output-"));
  const fixture = join(root, "tests/fixtures/debug_output");
  try {
    for (const optimization of [0, 3]) {
      const native = join(directory, `debug-${optimization}${executableSuffix}`);
      cli(["build", fixture, `-O${optimization}`, "-o", native]);
      const result = execute(native, []);
      assert.equal(result.stdout, "42\n");
      assert.equal(result.stderr, "hello\0\u{1f600}\n42\n");
      const wasm = join(directory, `debug-${optimization}.wasm`);
      cli(["build", fixture, "--target", "wasm32", "--debug-output", `-O${optimization}`, "-o", wasm]);
      const module = new WebAssembly.Module(readFileSync(wasm));
      assert.deepEqual(WebAssembly.Module.imports(module), [{ module: "tsuzuri_debug", name: "write", kind: "function" }]);
      const lines = [];
      let instance;
      instance = new WebAssembly.Instance(module, { tsuzuri_debug: { write(pointer, length) {
        lines.push(Buffer.from(new Uint8Array(instance.exports.memory.buffer, pointer, Number(length))).toString("utf8"));
      } } });
      assert.equal(instance.exports.tz_debug_answer(), 42n);
      assert.deepEqual(lines, ["hello\0\u{1f600}", "42"]);
      assert.throws(() => instance.exports.tz_debug_display_trap(), WebAssembly.RuntimeError);
    }
    const unused = join(directory, "Unused.tz"), base = join(directory, "unused.wasm"), opted = join(directory, "unused-opted.wasm");
    writeFileSync(unused, "export def value :: i64\nfn value = 1");
    cli(["build", unused, "--target", "wasm32", "-o", base]);
    cli(["build", unused, "--target", "wasm32", "--debug-output", "-o", opted]);
    assert.deepEqual(readFileSync(base), readFileSync(opted));
    const parallel = mkdtempSync(join(directory, "parallel-"));
    const parallelSource = join(parallel, "Main.tz");
    // Sixteen tzroutines of one scope trace at once, on several Ps.
    writeFileSync(parallelSource, "let unit_value = 0i64\nlet results = Routine.scope (ref unit_value) 16 (\\_shared index -> Debug.trace index)\nArray.sum (ref results)");
    for (const optimization of [0, 3]) {
      const native = join(directory, `parallel-${optimization}${executableSuffix}`);
      cli(["build", parallelSource, `-O${optimization}`, "-o", native]);
      const result = execute(native, []);
      assert.equal(result.stdout, "120\n");
      assert.equal(result.stderr.split("\n").length - 1, 16);
      assert.equal(result.stderr.replaceAll("\n", "").split("").sort().join(""), Array.from({ length: 16 }, (_, index) => String(index)).join("").split("").sort().join(""));
    }
    const ir = join(directory, "short-write.ll"), host = join(directory, "short-write.c");
    const runtime = readFileSync(join(root, "src/runtime/debug.ll"), "utf8").replaceAll("@write(", "@mock_write(").replaceAll("@tz.free(", "@mock_free(");
    writeFileSync(ir, `%tz.utf8string = type { ptr, i64 }\ndeclare void @llvm.trap()\ndeclare void @mock_free(ptr)\n@input = private constant [6 x i8] c"ab\\00cde"\n${runtime}\ndefine void @probe() { call void @tz.debug.write(%tz.utf8string { ptr @input, i64 6 }) ret void }\n`);
    writeFileSync(host, `#include <assert.h>\n#include <stdint.h>\n#include <string.h>\nstatic char output[7]; static uint64_t length; static int mode, freed;\nextern void probe(void);\nint64_t mock_write(int fd, const char *text, uint64_t size) { assert(fd == 2); if(mode == 1) return 0; if(mode == 2) return -1; uint64_t count = size > 2 ? 2 : size; assert(length + count <= 7); memcpy(output + length, text, count); length += count; return count; }\nvoid mock_free(void *pointer) { assert(pointer); ++freed; }\nint main(int argc, char **argv) { mode = argc > 1 ? argv[1][0] - '0' : 0; probe(); assert(length == 7 && memcmp(output, "ab\\0cde\\n", 7) == 0 && freed == 1); return 0; }\n`);
    for (const optimization of [0, 3]) {
      const native = join(directory, `short-${optimization}${executableSuffix}`);
      execute(clang, [`-O${optimization}`, "-Wno-override-module", ir, host, "-o", native]);
      execute(native, []);
      for (const mode of ["1", "2"]) {
        const result = execute(native, [mode], false);
        assert.notEqual(result.status, 0);
        assert.notEqual(result.error?.code, "ETIMEDOUT");
      }
    }
  } finally { removeDirectory(directory); }
}

function characterConsoleChecks() {
  const directory = mkdtempSync(join(tmpdir(), "tsuzuri-character-console-"));
  const source = join(directory, "Main.tz");
  try {
    for (const optimization of [0, 3]) {
      for (const [literal, expected] of [["'\\0'", "\0"], ["'\\u3042'", "\u3042"], ["u8'\\u{3042}'", "\u3042"], ["u8'\\u{1F600}'", "\u{1f600}"], ["u8'\\u{10FFFF}'", "\u{10ffff}"]]) {
        writeFileSync(source, literal);
        assert.equal(cli(["run", source, `-O${optimization}`]).stdout, `${expected}\n`);
      }
      for (const literal of ["'\\uD800'", "'\\uDFFF'"]) {
        writeFileSync(source, literal);
        const result = execute(compiler, ["run", source, `-O${optimization}`], false);
        assert.notEqual(result.status, 0);
        assert.equal(result.stdout, "");
      }
    }
  } finally { removeDirectory(directory); }
}

// D18: a store out of range writes no byte, which a WebAssembly host sees after the trap: the 16 bytes of the pattern
// stay in the instance's memory. A store in range at the last position shows that the scan sees a write (in its last
// 8 bytes: the heap reuses the first 8 of a freed block for its list). At -O3 each builtin is one
// check and one unaligned access (and one byte swap for big-endian), natively and on WebAssembly, and every call of
// the fixture is inlined.
function bytesChecks() {
  const directory = mkdtempSync(join(tmpdir(), "tsuzuri-bytes-"));
  const fixture = join(root, "tests/fixtures/bytes");
  const widths = [2, 2, 4, 4, 8, 8];
  // No byte of the pattern of seed 161 is 0, the byte that store_trap writes.
  const original = Buffer.from(Array.from({ length: 16 }, (_, index) => (index * 37 + 161) % 256));
  try {
    for (const optimization of [0, 3]) {
      const wasm = join(directory, `bytes-${optimization}.wasm`);
      cli(["build", fixture, "--target", wasmTarget, ...wasmOptions, `-O${optimization}`, "-o", wasm]);
      const module = new WebAssembly.Module(readFileSync(wasm));
      const holds = (exports, bytes) => Buffer.from(exports.memory.buffer).includes(bytes);
      for (const [kind, width] of widths.entries()) {
        const tail = original.subarray(8);
        const control = new WebAssembly.Instance(module).exports;
        control.tz_store_trap(BigInt(kind), BigInt(16 - width), 161n);
        assert.ok(holds(control, Buffer.from(tail).fill(0, 8 - width)) && !holds(control, tail),
          `bytes WASM O${optimization}: the scan sees the store of kind ${kind}`);
        for (const position of [16 - width + 1, 15, 16, -1]) {
          const exports = new WebAssembly.Instance(module).exports;
          assert.throws(() => exports.tz_store_trap(BigInt(kind), BigInt(position), 161n), WebAssembly.RuntimeError);
          assert.ok(holds(exports, original), `bytes WASM O${optimization}: kind ${kind} at ${position} wrote before its trap`);
        }
      }
    }
    for (const target of ["native", wasmTarget]) {
      const ir = join(directory, `bytes-${target}.ll`);
      cli(["build", fixture, ...(target === "native" ? [] : ["--target", target]), "--emit", "llvm", "-o", ir]);
      // The builtins become external so that their optimized bodies stay in the module.
      const external = join(directory, `bytes-${target}-external.ll`);
      writeFileSync(external, readFileSync(ir, "utf8").replace(/define internal (\S+ @tz\.builtin\.Bytes\.)/g, "define $1"));
      // On Windows, Clang 21 writes the text to its standard output with CRLF (Clang 22 writes LF there).
      const optimized = execute(clang, ["-x", "ir", "-Wno-override-module", ...(target === "native" ? [] : [`--target=${target}`]),
        "-O3", "-S", "-emit-llvm", external, "-o", "-"]).stdout.replaceAll("\r\n", "\n");
      assert.doesNotMatch(optimized, /call [^\n]*@tz\.builtin\.Bytes\./, `bytes ${target}: every call is inlined at -O3`);
      for (const [kind, name] of ["u16_le", "u16_be", "u32_le", "u32_be", "u64_le", "u64_be"].entries()) {
        const bits = widths[kind] * 8;
        for (const operation of ["load", "store"]) {
          const body = optimized.match(new RegExp(`define [^\\n]*@tz\\.builtin\\.Bytes\\.${operation}_${name}\\([^\\n]*\\{\\n([\\s\\S]*?)\\n\\}`))?.[1] ?? "";
          const access = operation === "load" ? new RegExp(`load i${bits}, ptr %[\\w.]+, align 1`, "g") : new RegExp(`store i${bits} %[\\w.]+, ptr %[\\w.]+, align 1`, "g");
          const where = `bytes ${target} -O3: Bytes.${operation}_${name}`;
          assert.equal(body.match(access)?.length, 1, `${where}\n${body}`);
          assert.equal(body.match(/\b(load|store) /g)?.length, 1, `${where}: one memory access\n${body}`);
          assert.equal(body.match(new RegExp(`@llvm\\.bswap\\.i${bits}\\(`, "g"))?.length ?? 0, kind % 2, `${where}\n${body}`);
          assert.equal(body.match(trapCall(target))?.length, 1, `${where}\n${body}`);
        }
      }
    }
  } finally { removeDirectory(directory); }
  console.log("bytes: stores out of range write nothing on WASM; one access per call at -O3");
}

// D20: out-of-range `Bytes.write_*_ascii` traps with BoundsCheck without modifying any byte of the
// 24-byte target slice in WebAssembly linear memory at -O0 and -O3.
function bytesAsciiChecks() {
  const directory = mkdtempSync(join(tmpdir(), "tsuzuri-bytes-ascii-"));
  const fixture = join(root, "tests/fixtures/bytes_ascii");
  const original = Buffer.from(Array.from({ length: 24 }, (_, index) => (index * 37 + 173) % 256));
  const cases = [
    [0n, min, 20], // i64::MIN (20 bytes)
    [1n, -1n, 20], // u64::MAX (20 bytes)
    [2n, -1n, 16], // u64::MAX hex lower (16 bytes)
    [3n, -1n, 16], // u64::MAX hex upper (16 bytes)
  ];
  try {
    for (const optimization of [0, 3]) {
      const wasm = join(directory, `bytes-ascii-${optimization}.wasm`);
      cli(["build", fixture, "--target", wasmTarget, ...wasmOptions, `-O${optimization}`, "-o", wasm]);
      const module = new WebAssembly.Module(readFileSync(wasm));
      const holds = (exports, bytes) => Buffer.from(exports.memory.buffer).includes(bytes);
      for (const [kind, bits, width] of cases) {
        // Control: writing in-range at `24 - width` overwrites the tail of the 24-byte buffer.
        const control = new WebAssembly.Instance(module).exports;
        control.tz_write_trap(kind, BigInt(24 - width), bits, 173n);
        assert.ok(!holds(control, original), `bytes_ascii WASM O${optimization}: control write kind ${kind} mutated buffer`);
        for (const position of [24 - width + 1, 23, 24, -1]) {
          const exports = new WebAssembly.Instance(module).exports;
          assert.throws(() => exports.tz_write_trap(kind, BigInt(position), bits, 173n), WebAssembly.RuntimeError);
          assert.ok(holds(exports, original), `bytes_ascii WASM O${optimization}: kind ${kind} at ${position} wrote before its trap`);
        }
      }
    }
  } finally { removeDirectory(directory); }
  console.log("bytes_ascii: out-of-range ASCII integer writes leave all bytes untouched on WASM at O0/O3");
}

function wasmReallocationChecks() {
  const directory = mkdtempSync(join(tmpdir(), "tsuzuri-realloc-"));
  try {
    const input = join(directory, "realloc.ll");
    writeFileSync(input, `declare void @llvm.trap()\n${readFileSync(join(root, "src/runtime/heap-wasm.ll"), "utf8")}
define ptr @allocate(i64 %size) { %value = call ptr @tz.alloc(i64 %size) ret ptr %value }
define ptr @resize(ptr %old, i64 %previous, i64 %size) { %value = call ptr @tz.realloc(ptr %old, i64 %previous, i64 %size) ret ptr %value }
define void @release(ptr %value) { call void @tz.free(ptr %value) ret void }
`);
    for (const optimization of [0, 3]) {
      const object = join(directory, `realloc-${optimization}.o`), output = join(directory, `realloc-${optimization}.wasm`);
      execute(clang, ["--target=wasm32", "-mbulk-memory", `-O${optimization}`, "-Wno-override-module", "-c", input, "-o", object]);
      execute(process.env.TSUZURI_WASM_LD ?? "wasm-ld", [object, "--no-entry", "--export=allocate", "--export=resize", "--export=release", "--export-memory", "--max-memory=16777216", "-o", output]);
      const module = new WebAssembly.Module(readFileSync(output));
      assert.deepEqual(WebAssembly.Module.imports(module), []);
      const fresh = () => new WebAssembly.Instance(module).exports;
      for (const neighborSize of [80n, 176n]) {
        const api = fresh();
        const original = api.allocate(80n), neighbor = api.allocate(neighborSize), guard = api.allocate(80n);
        new Uint8Array(api.memory.buffer, original, 80).fill(0x5a);
        api.release(neighbor);
        const grown = api.resize(original, 80n, 160n);
        assert.equal(grown, original);
        assert.ok(new Uint8Array(api.memory.buffer, grown, 80).every((value) => value === 0x5a));
        if (neighborSize === 176n) {
          const remainder = api.allocate(96n);
          assert.equal(remainder, original + 176);
          api.release(remainder);
        }
        api.release(grown);
        api.release(guard);
        const combined = api.allocate(neighborSize === 80n ? 160n : 256n);
        assert.equal(combined, original);
        api.release(combined);
      }
      {
        const api = fresh();
        const original = api.allocate(32n), blocker = api.allocate(32n);
        new Uint8Array(api.memory.buffer, original, 32).fill(0x6b);
        const moved = api.resize(original, 32n, 96n);
        assert.notEqual(moved, original);
        assert.ok(new Uint8Array(api.memory.buffer, moved, 32).every((value) => value === 0x6b));
        api.release(blocker);
        api.release(moved);
      }
      {
        const api = fresh();
        assert.equal(api.resize(0, 0n, 0n), 0);
        const allocated = api.resize(0, 0n, 32n);
        assert.notEqual(allocated, 0);
        assert.equal(api.resize(allocated, 32n, 16n), allocated);
        const slabGrown = api.resize(allocated, 16n, 48n);
        assert.notEqual(slabGrown, 0);
        assert.equal(api.resize(slabGrown, 48n, 0n), 0);
        assert.equal(api.allocate(48n), allocated);
        assert.throws(() => api.resize(0, 0n, 16777185n), WebAssembly.RuntimeError);
      }
    }
  } finally { removeDirectory(directory); }
  console.log("WASM realloc: split, absorb, fallback, null, zero and coalescing passed at O0/O3");
}

// The heap alone, against the design's own arithmetic: tests/wasm_heap.mjs (wasm64 too when the suites run on it).
async function wasmHeapChecks() {
  const { memory64Supported, runHeapTests } = await import("./wasm_heap.mjs");
  runHeapTests({ targets: wasmTarget === "wasm64" && memory64Supported() ? ["wasm32", "wasm64"] : ["wasm32"] });
}

// Static data on WASM threads (D11 Phase 2): the workers read the one read-only table in the shared
// memory, and a table read in a worker loop returns the same values as in the single-threaded build.
async function constStaticsWasmThreadsChecks() {
  if (wasmTarget !== "wasm32") return;
  const { createThreadPool } = await import("../src/runtime/wasm-threads.mjs");
  const directory = mkdtempSync(join(tmpdir(), "tsuzuri-statics-threads-"));
  try {
    for (const optimization of [0, 3]) {
      const wasm = join(directory, `statics-threads-${optimization}.wasm`);
      cli(["build", join(root, "tests/fixtures/const_statics"), "--target", "wasm32", "--wasm-feature", "threads", `-O${optimization}`, "-o", wasm]);
      const pool = await createThreadPool(readFileSync(wasm), { workers: 3 });
      try {
        assert.equal(pool.call("tz_closures_and_tasks"), 9n + 41n * 3n + 41n + 103n);
        assert.equal(pool.call("tz_squares_sum", 4096n), 4095n * 4096n * 8191n / 6n);
        assert.equal(pool.call("tz_primes_total"), 41n * 3n + 2n);
        assert.equal(pool.call("tz_bytes_at", 2n), 255n);
        assert.equal(pool.workerCount, 3);
      } finally {
        await pool.close();
      }
    }
  } finally { removeDirectory(directory); }
  console.log("const_statics: static data on WASM threads at O0/O3 passed");
}

// Arc counts with atomic instructions on WASM threads: the jobs of Parallel.for_each_chunk share and drop the
// counts on worker threads, and the heap returns to the worker stacks alone.
async function rcWasmThreadsChecks() {
  if (wasmTarget !== "wasm32") return;
  const { createThreadPool } = await import("../src/runtime/wasm-threads.mjs");
  const directory = mkdtempSync(join(tmpdir(), "tsuzuri-rc-threads-"));
  try {
    for (const optimization of [0, 3]) {
      const wasm = join(directory, `rc-threads-${optimization}.wasm`);
      cli(["build", join(root, "tests/fixtures/rc"), "--target", "wasm32", "--wasm-feature", "threads", `-O${optimization}`, "-o", wasm]);
      const pool = await createThreadPool(readFileSync(wasm), { workers: 3 });
      try {
        assert.equal(pool.call("tz_arc_parallel", 4097n), 4097n * 4096n / 2n * 10n + 1n);
        assert.equal(pool.workerCount, 3);
        assert.equal(pool.call("tz_arc_parallel_last", 100000n), 100000n * 99999n / 2n);
        assert.equal(pool.call("tz_arc_chain_parallel", 20000n), 4n * (20000n * 19999n / 2n));
        assert.equal(pool.call("tz_arc_weak_parallel", 1000n), 4n * (1000n * 999n / 2n) * 10n);
        assert.equal(pool.call("tsuzuri_thread_heap_live_bytes"), 3n * (262144n + 16n));
      } finally {
        await pool.close();
      }
    }
  } finally { removeDirectory(directory); }
  console.log("rc: Arc on WASM threads at O0/O3 passed");
}

// Matrix.mul_parallel on WASM threads: the workers share the copied operands and write disjoint row
// chunks, and every result equals the sequential product bit for bit (the fixture counts mismatches).
async function matrixWasmThreadsChecks() {
  if (wasmTarget !== "wasm32") return;
  const { createThreadPool } = await import("../src/runtime/wasm-threads.mjs");
  const directory = mkdtempSync(join(tmpdir(), "tsuzuri-matrix-threads-"));
  try {
    for (const optimization of [0, 3]) {
      const wasm = join(directory, `matrix-threads-${optimization}.wasm`);
      cli(["build", join(root, "tests/fixtures/matrix"), "--target", "wasm32", "--wasm-feature", "threads", `-O${optimization}`, "-o", wasm]);
      const pool = await createThreadPool(readFileSync(wasm), { workers: 3 });
      try {
        for (const [rows, inner, cols] of [[129n, 128n, 64n], [3n, 500n, 1500n], [64n, 64n, 64n]]) {
          assert.equal(pool.call("tz_parallel_mismatches64", rows, inner, cols, 1n, 10n), 0n);
          assert.equal(pool.call("tz_parallel_mismatches32", rows, inner, cols, 1n, 13n), 0n);
          assert.equal(pool.call("tz_integer_parallel", rows, inner, cols, 5n), 0n);
        }
        assert.equal(pool.call("tz_kernel_entry64", 129n, 128n, 64n, 0n, 1n, 128n * 64n), productEntry(128, 0, 64, false, 128, 0));
        assert.equal(pool.call("tz_kernel_entry64", 129n, 128n, 64n, 0n, 3n, 128n * 64n), productEntry(128, 0, 64, true, 128, 0));
        assert.equal(pool.workerCount, 3);
      } finally {
        await pool.close();
      }
    }
  } finally { removeDirectory(directory); }
  console.log("matrix: mul_parallel on WASM threads at O0/O3 passed");
}

export const suiteNames = Object.freeze(Object.keys(suites));

export function parseShard(spec) {
  const match = /^([1-9]\d*)\/([1-9]\d*)$/.exec(String(spec));
  if (!match) throw new Error(`invalid --shard '${spec}': expected K/N with 1 <= K <= N`);
  const index = Number(match[1]);
  const count = Number(match[2]);
  if (!Number.isSafeInteger(index) || !Number.isSafeInteger(count) || index > count) {
    throw new Error(`invalid --shard '${spec}': expected K/N with 1 <= K <= N`);
  }
  return { index, count };
}

export function selectShard(names, index, count) {
  parseShard(`${index}/${count}`);
  return names.filter((_, position) => position % count === index - 1);
}

export function parseFeatureArgs(argv, allNames = suiteNames, defaultCompiler = join(root, "target/debug/tsuzuri")) {
  let list = false;
  let shard = null;
  const positionals = [];
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    if (arg === "--list") {
      list = true;
    } else if (arg === "--shard" || arg.startsWith("--shard=")) {
      if (shard) throw new Error("duplicate --shard option");
      const value = arg === "--shard" ? argv[++index] : arg.slice("--shard=".length);
      if (!value) throw new Error("missing value for --shard");
      shard = parseShard(value);
    } else if (arg.startsWith("--")) {
      throw new Error(`unknown option '${arg}'`);
    } else {
      positionals.push(arg);
    }
  }
  const known = new Set(allNames);
  if (list && positionals.length > 1) throw new Error("cannot pass suite names with --list");
  const resolvedCompiler = resolve(positionals[0] ?? defaultCompiler);
  const requested = list ? [] : positionals.slice(1);
  if (shard && requested.length > 0) throw new Error("cannot combine --shard with explicit suite names");
  for (const name of requested) {
    if (!known.has(name)) throw new Error(`unknown feature suite '${name}'`);
  }
  const wanted = new Set(requested);
  const selected = shard
    ? selectShard(allNames, shard.index, shard.count)
    : requested.length > 0
      ? allNames.filter((name) => wanted.has(name))
      : [...allNames];
  return { list, shard, compiler: resolvedCompiler, selected };
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  let parsed;
  try {
    parsed = parseFeatureArgs(process.argv.slice(2), suiteNames);
  } catch (error) {
    console.error(`features.mjs: ${error.message}\nusage: node tests/features.mjs [compiler] [--list] [--shard K/N | suite ...]`);
    process.exit(2);
  }
  if (parsed.list) {
    for (const name of parsed.selected) console.log(name);
    process.exit(0);
  }
  compiler = parsed.compiler;
  if (parsed.selected.length > 1) {
    const selfPath = fileURLToPath(import.meta.url);
    for (const name of parsed.selected) {
      const child = spawnSync(process.execPath, [selfPath, compiler, name], {
        stdio: "inherit",
        env: process.env,
      });
      assert.ifError(child.error);
      assert.equal(child.status, 0, `${name} failed with status ${child.status}`);
    }
    console.log(`features: ${parsed.selected.length} suites passed`);
    process.exit(0);
  }
  const selectedSet = new Set(parsed.selected);
  let total = 0;
  for (const [name, suite] of Object.entries(suites)) {
    if (!selectedSet.has(name)) continue;
    total += run(name, suite);
    if (name === "rc") await rcWasmThreadsChecks();
    if (name === "const_statics") await constStaticsWasmThreadsChecks();
    if (name === "matrix") await matrixWasmThreadsChecks();
    if (name === "vec") { wasmReallocationChecks(); await wasmHeapChecks(); }
    if (name === "chars") characterConsoleChecks();
    if (name === "bytes") bytesChecks();
    if (name === "bytes_ascii") bytesAsciiChecks();
    if (name === "debug_output") debugOutputChecks();
    console.log(`${name}: ${suites[name]?.nativeOnly ? "native" : "native/WASM"} at O0/O3 passed`);
  }
  // The expensive references are computed only for the suites that run (PR #75 review).
  for (const name of ["monoid", "parallel_equivalence"]) {
    if (!selectedSet.has(name)) assert.equal(suites[name].computed, undefined, `${name} computed its cases without running`);
  }
  assert.ok(total > 0, "no feature suite ran");
  console.log(`features: ${total} cases passed`);
}
