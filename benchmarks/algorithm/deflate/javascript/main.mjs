import { readFileSync, writeFileSync } from "node:fs";
import { performance } from "node:perf_hooks";
import { Scratch, compressFast, compressDefault, decompress, maxCompressedSize, crc32 } from "./deflate.mjs";

const args = process.argv.slice(2);
if (args.length < 1) process.exit(2);
let sink = 0;

function bytesEqual(a, b, len) {
  for (let i = 0; i < len; i++) if (a[i] !== b[i]) return false;
  return true;
}

if (args[0] === "check") {
  if (args.length !== 6) process.exit(2);
  const raw = new Uint8Array(readFileSync(args[1]));
  const can = new Uint8Array(readFileSync(args[4]));
  const cap = maxCompressedSize(raw.length);
  const outFast = new Uint8Array(cap);
  const outDef = new Uint8Array(cap);
  const outDec = new Uint8Array(raw.length + 16);
  const sc = new Scratch();

  const fnLen = compressFast(raw, outFast, sc);
  const dnLen = compressDefault(raw, outDef, sc);
  const decLen = decompress(can, outDec, raw.length);
  if (fnLen <= 0 || dnLen <= 0 || decLen !== raw.length) process.exit(1);

  writeFileSync(args[2], outFast.subarray(0, fnLen));
  writeFileSync(args[3], outDef.subarray(0, dnLen));
  writeFileSync(args[5], outDec.subarray(0, decLen));
  process.exit(0);
}

if (args[0] === "rss") {
  if (args.length !== 4) process.exit(2);
  const mode = args[1];
  const inBuf = new Uint8Array(readFileSync(args[2]));
  const expected = Number(args[3]);
  if (mode === "decompress") {
    const out = new Uint8Array(expected + 16);
    const n = decompress(inBuf, out, expected);
    if (n !== expected) process.exit(1);
    if (n > 0) sink ^= out[n >>> 1];
  } else {
    const out = new Uint8Array(maxCompressedSize(inBuf.length));
    const sc = new Scratch();
    const n = mode === "fast" ? compressFast(inBuf, out, sc) : compressDefault(inBuf, out, sc);
    if (n <= 0) process.exit(1);
    sink ^= out[n >>> 1] ^ n;
  }
  if (sink === -0x7fffffff) console.error(sink);
  process.exit(0);
}

if (args[0] === "bench") {
  if (args.length !== 5) process.exit(2);
  const raw = new Uint8Array(readFileSync(args[1]));
  const can = new Uint8Array(readFileSync(args[2]));
  const warmups = Number(args[3]);
  const samples = Number(args[4]);

  const cap = maxCompressedSize(raw.length);
  const outFast = new Uint8Array(cap);
  const outDef = new Uint8Array(cap);
  const outDec = new Uint8Array(raw.length + 16);
  const sc = new Scratch();

  const fnLen = compressFast(raw, outFast, sc);
  if (decompress(outFast.subarray(0, fnLen), outDec, raw.length) !== raw.length || !bytesEqual(outDec, raw, raw.length)) process.exit(1);
  const dnLen = compressDefault(raw, outDef, sc);
  if (decompress(outDef.subarray(0, dnLen), outDec, raw.length) !== raw.length || !bytesEqual(outDec, raw, raw.length)) process.exit(1);
  if (decompress(can, outDec, raw.length) !== raw.length || !bytesEqual(outDec, raw, raw.length)) process.exit(1);

  const tFast = [];
  const tDef = [];
  const tDec = [];

  for (let i = -warmups; i < samples; i++) {
    const t0 = performance.now();
    const n = compressFast(raw, outFast, sc);
    const dt = performance.now() - t0;
    sink ^= outFast[n >>> 1] ^ n;
    if (i >= 0) tFast.push(Number(dt.toFixed(6)));
  }
  for (let i = -warmups; i < samples; i++) {
    const t0 = performance.now();
    const n = compressDefault(raw, outDef, sc);
    const dt = performance.now() - t0;
    sink ^= outDef[n >>> 1] ^ n;
    if (i >= 0) tDef.push(Number(dt.toFixed(6)));
  }
  for (let i = -warmups; i < samples; i++) {
    const t0 = performance.now();
    const n = decompress(can, outDec, raw.length);
    const dt = performance.now() - t0;
    if (n !== raw.length) process.exit(1);
    if (n > 0) sink ^= outDec[n >>> 1];
    if (i >= 0) tDec.push(Number(dt.toFixed(6)));
  }

  if (sink === -0x7fffffff) console.error(sink);
  console.log(JSON.stringify({
    raw_bytes: raw.length,
    raw_crc32: crc32(raw),
    fast_compressed_bytes: fnLen,
    default_compressed_bytes: dnLen,
    compress_fast_ms: tFast,
    compress_default_ms: tDef,
    decompress_ms: tDec,
  }));
  process.exit(0);
}

process.exit(2);
