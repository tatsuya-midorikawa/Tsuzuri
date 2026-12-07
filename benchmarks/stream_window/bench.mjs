// PR15: bench.c for wasm32, checked against the same reference written again in JavaScript.
// Usage: tsuzuri build benchmarks/stream_window --target wasm32 -O3 -o m.wasm
//        node --no-liftoff benchmarks/stream_window/bench.mjs m.wasm [passes] [regular]
import { readFileSync } from "node:fs";
import { performance } from "node:perf_hooks";

const [file, passesText = "4", regular] = process.argv.slice(2);
const passes = BigInt(passesText);
const count = 1 << 22;
const { exports } = new WebAssembly.Instance(new WebAssembly.Module(readFileSync(file)));
const pointer = exports.tsuzuri_alloc(BigInt(count));
const data = new Uint8Array(exports.memory.buffer, pointer, count);
let state = 88172645463325252n;
for (let i = 0; i < count; i++) {
  state = BigInt.asUintN(64, state ^ (state << 13n));
  state ^= state >> 7n;
  state = BigInt.asUintN(64, state ^ (state << 17n));
  data[i] = state >> 61n === 0n ? 0 : Number((state >> 24n) & 0xffn);
}
// Records of the kinds 0, 1, 2, 3 in turn, as bench.c makes them with `regular`.
for (let at = 0, record = 0; regular && at < count; record++) {
  const kind = record & 3;
  data[at] = (data[at] & ~3) | kind;
  if (kind === 3 && at + 1 < count) data[at + 1] |= 15;
  at += [3, 5, 9, 18][kind];
}
function reference() {
  let total = 0n, pos = 0;
  while (pos >= 0 && pos <= count - 18) {
    const kind = data[pos] & 3;
    if (kind === 0) {
      total += BigInt(data[pos + 1] | (data[pos + 2] << 8));
      pos += 3;
    } else if (kind === 1) {
      total += BigInt(data[pos + 1]) * 16777216n + BigInt((data[pos + 2] << 16) | (data[pos + 3] << 8) | data[pos + 4]);
      pos += 5;
    } else if (kind === 2) {
      let word = 0n;
      for (let k = 0; k < 8; k++) word |= BigInt(data[pos + 1 + k]) << BigInt(8 * k);
      total += word;
      pos += 9;
    } else {
      const length = (data[pos + 1] & 15) + 1;
      let zeros = 0;
      for (let k = 0; k < 16; k++) if (data[pos + 2 + k] === 0) zeros++;
      total += BigInt(zeros * length);
      pos += 2 + length;
    }
  }
  while (pos >= 0 && pos < count) total += BigInt(data[pos++]);
  return BigInt.asIntN(64, total);
}
const expected = BigInt.asIntN(64, reference() * passes);
for (let pass = 0; pass < 2; pass++) {
  let best = Infinity;
  for (let round = 0; round < 7; round++) {
    const start = performance.now();
    const result = exports.tz_run(pointer, BigInt(count), passes);
    const elapsed = performance.now() - start;
    if (result !== expected) throw new Error(`wrong checksum ${result}, expected ${expected}`);
    best = Math.min(best, elapsed);
  }
  console.log(`run ${(best / Number(passes)).toFixed(3)} ms per pass (checksum ${expected})`);
}
