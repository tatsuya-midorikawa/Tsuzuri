import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const compiler = resolve(process.argv[2] ?? "target/release/tsuzuri");
const objdump = process.env.TSUZURI_OBJDUMP ?? "llvm-objdump";
const root = mkdtempSync(join(tmpdir(), "tsuzuri-wasm-simd-"));
const vectorInstruction = /\b(?:v128|i8x16|i16x8|i32x4|i64x2|f32x4|f64x2)\./;
function execute(program, args) {
  const result = spawnSync(program, args, { encoding: "utf8", timeout: 180_000, maxBuffer: 16 * 1024 * 1024 });
  assert.ifError(result.error);
  assert.equal(result.status, 0, `${program} ${args.join(" ")}\n${result.stdout}\n${result.stderr}`);
  return result.stdout;
}
try {
  execute(objdump, ["--version"]);
  for (const optimization of ["-O0", "-O3"]) {
    const artifacts = [];
    for (const simd of [false, true]) {
      const path = join(root, `${optimization}-${simd}.wasm`);
      const options = simd ? ["--wasm-feature", "simd128"] : [];
      execute(compiler, ["build", "tests/fixtures/wasm_simd", "--target", "wasm32", optimization, ...options, "-o", path]);
      const bytes = readFileSync(path);
      assert.ok(WebAssembly.validate(bytes));
      const module = new WebAssembly.Module(bytes);
      assert.deepEqual(WebAssembly.Module.imports(module), []);
      const disassembly = execute(objdump, ["-d", path]);
      if (!simd) assert.doesNotMatch(disassembly, vectorInstruction);
      const instance = new WebAssembly.Instance(module);
      for (const count of [0n, 1n, 3n, 4n, 17n, 1024n, 10000n]) for (const seed of [0, -1, 2147483647, -2147483648]) {
        let expected = 0n;
        for (let index = 0n; index < count; index++) expected += BigInt.asIntN(32, (index + BigInt(seed)) * 3n + 7n);
        assert.equal(instance.exports.tz_transform(count, seed), expected);
      }
      for (const bias of [0n, 5n, 15n]) {
        const table = Array.from({ length: 16 }, (_, k) => ((k * 13 + 19 + Number(bias & 15n)) % 251) + 1);
        const indices = [0, 1, 14, 15, 16, 17, 31, 64, 111, 112, 127, 128, 129, 200, 254, 255];
        const swz = indices.map((idx) => (idx < 16 ? table[idx] : 0));
        const satHi = swz.map((v) => Math.min(255, v + 200));
        const satLo = swz.map((v) => Math.max(0, v - 100));
        const lo = Math.min(...swz.map((_, i) => Math.min(satHi[i], satLo[i])));
        const hi = Math.max(...swz.map((_, i) => Math.max(satHi[i], satLo[i])));
        let expected = BigInt(lo) * 1000n + BigInt(hi);
        for (const v of swz) expected = BigInt.asIntN(64, expected * 33n + BigInt(v));
        assert.equal(instance.exports.tz_swizzle_and_sat(bias), expected);
      }
      if (simd && optimization === "-O3") {
        assert.match(disassembly, /\bi8x16\.swizzle\b/);
        assert.match(disassembly, /\bi8x16\.shuffle\b/);
        assert.match(disassembly, /\bi8x16\.(?:add_sat_u|sub_sat_u)\b/);
      }
      for (const seed of [0n, 7n, 15n]) {
        const s = Number(seed & 15n);
        const raw = Array.from({ length: 32 }, (_, i) => ((i * 9 + 17 + s) % 251) + 1);
        const out16 = raw.slice(15, 31);
        const idxArr = Array.from({ length: 32 }, (_, i) =>
          i < 16 ? (i % 3 === 0 ? 16 + i * 7 : i) : (i % 3 === 1 ? 120 + i : 31 - i)
        );
        const out32 = idxArr.map((idx, lane) => (idx < 16 ? raw[Math.floor(lane / 16) * 16 + idx] : 0));
        let expected = 0n;
        for (const v of out16) expected = BigInt.asIntN(64, expected * 31n + BigInt(v));
        for (const v of out32) expected = BigInt.asIntN(64, expected * 37n + BigInt(v));
        assert.equal(instance.exports.tz_alignr_and_swizzle32(seed), expected);
      }
      artifacts.push(bytes);
      console.log(`wasm SIMD: ${optimization} enabled=${simd}, vector instructions=${vectorInstruction.test(disassembly)}`);
    }
    if (optimization === "-O3") assert.notDeepEqual(artifacts[0], artifacts[1]);
  }
} finally { rmSync(root, { recursive: true, force: true }); }
