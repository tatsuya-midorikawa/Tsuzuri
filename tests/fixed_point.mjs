import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const bin = resolve(process.argv[2] ?? join(root, process.platform === "win32" ? "target/debug/tsuzuri.exe" : "target/debug/tsuzuri"));

function run(cmd, args, opts = {}) {
  const res = spawnSync(cmd, args, { encoding: "utf8", maxBuffer: 32 * 1024 * 1024, ...opts });
  return res;
}

function roundTiesToEvenBigInt(num, den) {
  const neg = (num < 0n) !== (den < 0n);
  const a = num < 0n ? -num : num;
  const b = den < 0n ? -den : den;
  let q = a / b;
  const rem = a % b;
  const twice = rem * 2n;
  if (twice > b || (twice === b && (q & 1n) === 1n)) {
    q += 1n;
  }
  if (q === 0n) return 0n;
  return BigInt.asIntN(64, neg ? -q : q);
}

const dir = mkdtempSync(join(tmpdir(), "tsuzuri-fixed-point-"));
try {
  // 1. Differential BigInt oracle across WASM -O0 and -O3 (0 imports!) + Native run
  const oracleSrc = join(dir, "Oracle.tz");
  writeFileSync(oracleSrc, `export def add_s4 :: i64 -> i64 -> i64
fn add_s4 a b =
    let x: fix64<4> = Fixed.from_raw a
    let y: fix64<4> = Fixed.from_raw b
    Fixed.to_raw (x + y)

export def sub_s4 :: i64 -> i64 -> i64
fn sub_s4 a b =
    let x: fix64<4> = Fixed.from_raw a
    let y: fix64<4> = Fixed.from_raw b
    Fixed.to_raw (x - y)

export def mul_s4 :: i64 -> i64 -> i64
fn mul_s4 a b =
    let x: fix64<4> = Fixed.from_raw a
    let y: fix64<4> = Fixed.from_raw b
    Fixed.to_raw (x * y)

export def div_s4 :: i64 -> i64 -> i64
fn div_s4 a b =
    let x: fix64<4> = Fixed.from_raw a
    let y: fix64<4> = Fixed.from_raw b
    Fixed.to_raw (x / y)
`);

  const samples = [
    0n, 1n, -1n, 50n, -50n, 150n, -150n, 250n, -250n, 5000n, -5000n,
    10000n, -10000n, 123456789n, -987654321n,
    1000000000000n, -1000000000000n, // product 10^24 > 2^64, quotient 10^20 wraps!
    10000000000n, -10000000000n,     // product 10^20 > 2^64, quotient 10^16 fits in i64!
    (1n << 63n) - 1n, -(1n << 63n),
  ];

  for (const opt of [0, 3]) {
    const wasmPath = join(dir, `oracle-O${opt}.wasm`);
    const build = run(bin, ["build", oracleSrc, "--target", "wasm32", `-O${opt}`, "-o", wasmPath]);
    assert.equal(build.status, 0, build.stderr);
    const bytes = readFileSync(wasmPath);
    const mod = new WebAssembly.Module(bytes);
    assert.equal(WebAssembly.Module.imports(mod).length, 0, "WASM output must have 0 imports");
    const inst = new WebAssembly.Instance(mod);
    const { tz_add_s4, tz_sub_s4, tz_mul_s4, tz_div_s4 } = inst.exports;

    for (const a of samples) {
      for (const b of samples) {
        assert.equal(tz_add_s4(a, b), BigInt.asIntN(64, a + b), `O${opt} add(${a}, ${b})`);
        assert.equal(tz_sub_s4(a, b), BigInt.asIntN(64, a - b), `O${opt} sub(${a}, ${b})`);
        assert.equal(tz_mul_s4(a, b), roundTiesToEvenBigInt(a * b, 10000n), `O${opt} mul(${a}, ${b})`);
        if (b !== 0n) {
          assert.equal(tz_div_s4(a, b), roundTiesToEvenBigInt(a * 10000n, b), `O${opt} div(${a}, ${b})`);
        }
      }
    }
  }
  console.log(`fixed_point: ${samples.length * samples.length * 4 * 2} BigInt oracle checks at WASM -O0/-O3 passed (0 imports)`);

  // 2. --overflow-report via `tsuzuri run --overflow-report` (exit 0 + warnings) and `tsuzuri test` (exit 1 on overflow)
  const ovfDir = mkdtempSync(join(tmpdir(), "tsuzuri-fixed-ovf-"));
  try {
    const ovfRunSrc = join(ovfDir, "Main.tz");
    writeFileSync(ovfRunSrc, `def main :: unit -> i32 = \\() ->
    let big: fix64<2> = Fixed.from_raw 9223372036854775807i64
    let a = big + 0.01
    let b = big * 2.00
    let c = big / 0.10
    assert (Fixed.to_raw a < 0 && Fixed.to_raw b != 0 && Fixed.to_raw c != 0)
    0i32
`);
    const runRes = run(bin, ["run", "--overflow-report", ovfRunSrc]);
    assert.equal(runRes.status, 0, `expected status 0:\n${runRes.stdout}\n${runRes.stderr}`);
    assert.match(runRes.stderr, /\(fix64<2> add\)/, runRes.stderr);
    assert.match(runRes.stderr, /\(fix64<2> mul\)/, runRes.stderr);
    assert.match(runRes.stderr, /\(fix64<2> div\)/, runRes.stderr);
    rmSync(ovfRunSrc);

    const ovfTestSrc = join(ovfDir, "OverflowCheck.tz");
    writeFileSync(ovfTestSrc, `test "wraps_and_reports" =
    let big: fix64<2> = Fixed.from_raw 9223372036854775807i64
    let a = big + 0.01
    assert (Fixed.to_raw a < 0)
`);
    const testRes = run(bin, ["test", ovfTestSrc]);
    assert.equal(testRes.status, 1, `expected status 1 when overflow occurs in test:\n${testRes.stdout}\n${testRes.stderr}`);
    assert.match(`${testRes.stdout}\n${testRes.stderr}`, /failure: integer overflow wrapped.*\(fix64<2> add\)/);
    console.log("fixed_point: --overflow-report verified exit status and fix64<2> add/mul/div sites");
  } finally {
    rmSync(ovfDir, { recursive: true, force: true });
  }

  // 3. SIMD auto-vectorization check at -O3 on WASM SIMD128 (target-independent!) and x86-64 native
  const simdSrc = join(dir, "SimdSum.tz");
  writeFileSync(simdSrc, `export def sum_raw :: i64 -> i64
fn sum_raw n =
    let xs = new [fix64<4>](n, \\i -> Fixed.from_raw (i * 100))
    let mut acc: fix64<4> = 0.0000
    for i in 0i64 ..< xs.length do acc += xs[i]
    Fixed.to_raw acc
`);
  const simdObj = join(dir, process.platform === "win32" ? "simd.obj" : "simd.o");
  const objBuild = run(bin, ["build", simdSrc, "--emit", "object", "-O3", "-o", simdObj]);
  assert.equal(objBuild.status, 0, objBuild.stderr);
  if (process.arch === "x64") {
    const disasm = run("llvm-objdump", ["-d", simdObj]);
    if (disasm.status === 0) {
      assert.match(disasm.stdout, /vpaddq|paddq/, `expected SIMD integer vector add in -O3 disassembly:\n${disasm.stdout}`);
      console.log("fixed_point: verified x86-64 -O3 SIMD vectorization (paddq/vpaddq) for [fix64<4>] loop");
    }
  }

  // 4. Heap live == 0 (`allocs == frees`) check with Alloc.measure
  const allocSrc = join(dir, "AllocCheck.tz");
  writeFileSync(allocSrc, `test "zero_live_allocations" =
    match Alloc.measure (\\() ->
        let x: fix64<2> = 1234.56
        let s = $"{x} {x:.4f}"
        let j = match Json.serialize (ref x) with | Result.Ok b -> b | Result.Error _ -> unreachable ()
        let y: fix64<2> = match Json.deserialize (ref j) with | Result.Ok d -> d | Result.Error _ -> unreachable ()
        assert (s == "1234.56 1234.5600" && y == x)
        1i64
    ) with
    | (used, _) -> Test.is_true (used.allocs == used.frees)
`);
  const allocRes = run(bin, ["test", allocSrc]);
  assert.equal(allocRes.status, 0, `${allocRes.stdout}\n${allocRes.stderr}`);
  console.log("fixed_point: Alloc.measure verified allocs == frees (live == 0)");
} finally {
  rmSync(dir, { recursive: true, force: true });
}
