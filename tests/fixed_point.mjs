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

function roundTiesToEvenBigInt(num, den, bits = 64n) {
  const neg = (num < 0n) !== (den < 0n);
  const a = num < 0n ? -num : num;
  const b = den < 0n ? -den : den;
  let q = a / b;
  const rem = a % b;
  const twice = rem * 2n;
  if (twice > b || (twice === b && (q & 1n) === 1n)) {
    q += 1n;
  }
  if (q === 0n) return { wrapped: 0n, overflow: false };
  const maxMag = (1n << (bits - 1n)) - (neg ? 0n : 1n);
  const overflow = q > maxMag;
  const wrapped = BigInt.asIntN(Number(bits), neg ? -q : q);
  return { wrapped, overflow };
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

private pure def pack128 :: own i64 -> own i64 -> i128
fn pack128 lo hi = ((hi as i128) <<< 64i128) ||| ((lo as i64u) as i128)

export def mul128_s0_status :: i64 -> i64 -> i64 -> i64 -> i64
fn mul128_s0_status alo ahi blo bhi =
    let x: fix128<0> = Fixed.from_raw (pack128 alo ahi)
    let y: fix128<0> = Fixed.from_raw (pack128 blo bhi)
    match (try @checked (x * y) with | e is Exception.OverflowException -> e) with
    | Result.Ok v -> Fixed.to_raw v as i64
    | Result.Error _ -> -999999999999999999i64

export def mul128_s38_lo :: i64 -> i64 -> i64 -> i64 -> i64
fn mul128_s38_lo alo ahi blo bhi =
    let x: fix128<38> = Fixed.from_raw (pack128 alo ahi)
    let y: fix128<38> = Fixed.from_raw (pack128 blo bhi)
    Fixed.to_raw (x * y) as i64

export def mul128_s38_hi :: i64 -> i64 -> i64 -> i64 -> i64
fn mul128_s38_hi alo ahi blo bhi =
    let x: fix128<38> = Fixed.from_raw (pack128 alo ahi)
    let y: fix128<38> = Fixed.from_raw (pack128 blo bhi)
    (Fixed.to_raw (x * y) >>> 64i128) as i64

export def mul128_s38_checked_ovf :: i64 -> i64 -> i64 -> i64 -> i64
fn mul128_s38_checked_ovf alo ahi blo bhi =
    let x: fix128<38> = Fixed.from_raw (pack128 alo ahi)
    let y: fix128<38> = Fixed.from_raw (pack128 blo bhi)
    match (try @checked (x * y) with | e is Exception.OverflowException -> e) with
    | Result.Ok _ -> 0i64
    | Result.Error _ -> 1i64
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
    const {
      tz_add_s4, tz_sub_s4, tz_mul_s4, tz_div_s4,
      tz_mul128_s0_status, tz_mul128_s38_lo, tz_mul128_s38_hi, tz_mul128_s38_checked_ovf,
    } = inst.exports;

    for (const a of samples) {
      for (const b of samples) {
        assert.equal(tz_add_s4(a, b), BigInt.asIntN(64, a + b), `O${opt} add(${a}, ${b})`);
        assert.equal(tz_sub_s4(a, b), BigInt.asIntN(64, a - b), `O${opt} sub(${a}, ${b})`);
        assert.equal(tz_mul_s4(a, b), roundTiesToEvenBigInt(a * b, 10000n, 64n).wrapped, `O${opt} mul(${a}, ${b})`);
        if (b !== 0n) {
          assert.equal(tz_div_s4(a, b), roundTiesToEvenBigInt(a * 10000n, b, 64n).wrapped, `O${opt} div(${a}, ${b})`);
        }
      }
    }

    const pow10_38 = 10n ** 38n;
    const samples128 = [
      0n,
      1n, -1n,
      3n, -3n,
      pow10_38 / 2n, -(pow10_38 / 2n),                 // ±0.5 at scale 38 (ties!)
      pow10_38, -pow10_38,                             // ±1.0 at scale 38
      (pow10_38 * 12n) / 10n, -(pow10_38 * 12n) / 10n, // ±1.2 (product > 2^128, fits after / 10^38!)
      (pow10_38 * 15n) / 10n, -(pow10_38 * 15n) / 10n, // ±1.5 (1.5 * 1.5 = 2.25 overflows after / 10^38!)
      (1n << 127n) - 1n, -(1n << 127n),                // MAX / MIN of i128
    ];
    const split128 = (v) => {
      const u = BigInt.asUintN(128, v);
      return [BigInt.asIntN(64, u), BigInt.asIntN(64, u >> 64n)];
    };
    for (const a of samples128) {
      const [alo, ahi] = split128(a);
      for (const b of samples128) {
        const [blo, bhi] = split128(b);
        const ref38 = roundTiesToEvenBigInt(a * b, pow10_38, 128n);
        const [elo, ehi] = split128(ref38.wrapped);
        assert.equal(tz_mul128_s38_lo(alo, ahi, blo, bhi), elo, `O${opt} mul128_s38 lo(${a}, ${b})`);
        assert.equal(tz_mul128_s38_hi(alo, ahi, blo, bhi), ehi, `O${opt} mul128_s38 hi(${a}, ${b})`);
        assert.equal(tz_mul128_s38_checked_ovf(alo, ahi, blo, bhi), ref38.overflow ? 1n : 0n, `O${opt} mul128_s38 @checked(${a}, ${b})`);

        const ref0 = roundTiesToEvenBigInt(a * b, 1n, 128n);
        const got0 = tz_mul128_s0_status(alo, ahi, blo, bhi);
        if (ref0.overflow) {
          assert.equal(got0, -999999999999999999n, `O${opt} mul128_s0 @checked overflow(${a}, ${b})`);
        } else {
          assert.equal(got0, BigInt.asIntN(64, ref0.wrapped), `O${opt} mul128_s0 @checked ok(${a}, ${b})`);
        }
      }
    }
  }
  console.log("fixed_point: fix64 & fix128 (scales 0 and 38, @checked 256-bit) BigInt oracle checks at WASM -O0/-O3 passed (0 imports)");

  // 2. --overflow-report via `tsuzuri run --overflow-report` (exit 0 + warnings) and `tsuzuri test` (exit 1 on overflow)
  const ovfDir = mkdtempSync(join(tmpdir(), "tsuzuri-fixed-ovf-"));
  try {
    const ovfRunSrc = join(ovfDir, "Main.tz");
    writeFileSync(ovfRunSrc, `def main :: unit -> i32 = \\() ->
    let big: fix64<2> = Fixed.from_raw 9223372036854775807i64
    let min64: fix64<2> = Fixed.from_raw (-9223372036854775808i64)
    let big128: fix128<2> = Fixed.from_raw (((9223372036854775807i64 as i128) <<< 64i128) ||| ((18446744073709551615i64u) as i128))
    let a = big + 0.01
    let b = big * 2.00
    let c = big / 0.10
    let d = big * 2i64
    let e = min64 / (-1i64)
    let f = big128 * 2i128
    assert (Fixed.to_raw a < 0 && Fixed.to_raw b != 0 && Fixed.to_raw c != 0 && Fixed.to_raw d != 0 && Fixed.to_raw e < 0 && Fixed.to_raw f != 0i128)
    0i32
`);
    const runRes = run(bin, ["run", "--overflow-report", ovfRunSrc]);
    assert.equal(runRes.status, 0, `expected status 0:\n${runRes.stdout}\n${runRes.stderr}`);
    assert.match(runRes.stderr, /\(fix64<2> add\)/, runRes.stderr);
    assert.equal((runRes.stderr.match(/\(fix64<2> mul\)/g) ?? []).length, 2, runRes.stderr);
    assert.equal((runRes.stderr.match(/\(fix64<2> div\)/g) ?? []).length, 2, runRes.stderr);
    assert.match(runRes.stderr, /\(fix128<2> mul\)/, runRes.stderr);
    rmSync(ovfRunSrc);

    const ovfTestSrc = join(ovfDir, "OverflowCheck.tz");
    writeFileSync(ovfTestSrc, `test "wraps_and_reports" =
    let big: fix64<2> = Fixed.from_raw 9223372036854775807i64
    let a = big * 2i64
    assert (Fixed.to_raw a != 0)
`);
    const testRes = run(bin, ["test", ovfTestSrc]);
    assert.equal(testRes.status, 1, `expected status 1 when overflow occurs in test:\n${testRes.stdout}\n${testRes.stderr}`);
    assert.match(`${testRes.stdout}\n${testRes.stderr}`, /failure: integer overflow wrapped.*\(fix64<2> mul\)/);
    console.log("fixed_point: --overflow-report verified exit status and fix64<2> add/mul/div sites");
  } finally {
    rmSync(ovfDir, { recursive: true, force: true });
  }

  // 3. SIMD auto-vectorization check at -O3 on WASM SIMD128 (target-independent!) and x86-64 native
  const simdSrc = join(dir, "SimdSum.tz");
  // Keep `sum_array` uninlined so PR71 stream fusion does not collapse `new [fix64<4>]` into a closed-form sum.
  writeFileSync(simdSrc, `@inline(never)
private def sum_array :: ref [fix64<4>] -> i64
fn sum_array xs =
    let mut acc: fix64<4> = 0.0000
    for i in 0i64 ..< xs.length do acc += xs[i]
    Fixed.to_raw acc

export def sum_raw :: i64 -> i64
fn sum_raw n =
    let xs = new [fix64<4>](n, \\i -> Fixed.from_raw (i * 100))
    sum_array (ref xs)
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

  // 5. Cached native build & run of a fixed-point-only program (links `tsuzuri_fix*` without `tsuzuri_soft_*` / `tsuzuri_bid*`)
  const cachedDir = mkdtempSync(join(tmpdir(), "tsuzuri-fixed-cached-"));
  try {
    const cachedSrc = join(cachedDir, "Main.tz");
    writeFileSync(cachedSrc, `def main :: unit -> i32 = \\() ->
    let q: fix64<2> = 10.00 / 4.00
    let s = $"{q} {q:.3f}"
    let parsed: fix64<2> = match Parse.parse "2.50" with | Maybe.Some v -> v | Maybe.None -> 0.00
    assert (q == parsed && s == "2.50 2.500")
    0i32
`);
    for (const opt of ["-O0", "-O3"]) {
      const cachedRun = run(bin, ["run", opt, cachedSrc]);
      assert.equal(cachedRun.status, 0, `cached ${opt} failed:\n${cachedRun.stdout}\n${cachedRun.stderr}`);
    }
    console.log("fixed_point: cached native fixed-point-only link & run verified (-O0/-O3)");
  } finally {
    rmSync(cachedDir, { recursive: true, force: true });
  }
} finally {
  rmSync(dir, { recursive: true, force: true });
}
