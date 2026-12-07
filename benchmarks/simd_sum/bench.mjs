// PR22: bench.c for wasm32, checked against a reference in BigInt.
// Usage: tsuzuri build benchmarks/simd_sum --target wasm32 [--wasm-feature simd128] -O3 -o m.wasm
//        node --no-liftoff benchmarks/simd_sum/bench.mjs m.wasm [bytes] [passes] [samples]
// (--no-liftoff measures the optimizing compiler's code, which V8 otherwise tiers up to between calls.)
import { readFileSync } from "node:fs";
import { performance } from "node:perf_hooks";

const [file, countText = "262144", passesText = "100", samplesText = "5"] = process.argv.slice(2);
const count = Number(countText), passes = BigInt(passesText), samples = Number(samplesText);
const { exports } = new WebAssembly.Instance(new WebAssembly.Module(readFileSync(file)));
const pointer = exports.tsuzuri_alloc(BigInt(count));
const data = new Uint8Array(exports.memory.buffer, pointer, count);
let state = 88172645463325252n;
for (let i = 0; i < count; i++) {
  state = BigInt.asUintN(64, state ^ (state << 13n));
  state ^= state >> 7n;
  state = BigInt.asUintN(64, state ^ (state << 17n));
  data[i] = Number((state >> 24n) & 0xffn);
}
const names = ["i8ux16", "i8ux32", "i16x8", "i16x16", "i32x4", "i32x8", "i64x2", "i64x4"];
const widths = [1, 1, 2, 2, 4, 4, 8, 8];
const lanes = [16, 32, 8, 16, 4, 8, 2, 4];
// The lanes of each chunk added modulo 2^bits (signed for the signed shapes), and those sums added.
function reference(kernel) {
  const width = widths[kernel], bits = BigInt(8 * width), words = Math.floor(count / width);
  let total = 0n;
  for (let at = 0; at + lanes[kernel] <= words; at += lanes[kernel]) {
    let sum = 0n;
    for (let lane = 0; lane < lanes[kernel]; lane++) {
      for (let byte = 0; byte < width; byte++) sum += BigInt(data[(at + lane) * width + byte]) << BigInt(8 * byte);
    }
    total += width === 1 ? BigInt.asUintN(8, sum) : BigInt.asIntN(Number(bits), sum);
  }
  return BigInt.asIntN(64, total);
}
const references = names.map((_, kernel) => reference(kernel));
for (let round = 0; round < 3; round++) for (const kernel of names.keys()) exports.tz_run(pointer, BigInt(count), BigInt(kernel), 1n);
for (const [kernel, name] of names.entries()) {
  const expected = references[kernel];
  if (exports.tz_run(pointer, BigInt(count), BigInt(kernel), 1n) !== expected) throw new Error(`${name}: wrong result`);
  let setup = Infinity, whole = Infinity;
  for (let sample = 0; sample < samples; sample++) {
    const start = performance.now();
    exports.tz_run(pointer, BigInt(count), BigInt(kernel), 0n);
    const middle = performance.now();
    const result = exports.tz_run(pointer, BigInt(count), BigInt(kernel), passes);
    const end = performance.now();
    if (result !== BigInt.asIntN(64, passes * expected)) throw new Error(`${name}: wrong result`);
    setup = Math.min(setup, middle - start);
    whole = Math.min(whole, end - middle);
  }
  console.log(`${name} ${((whole - setup) * 1000 / Number(passes)).toFixed(3)}`);
}
