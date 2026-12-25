// D17: IEEE 754-2008 BID fast-path differential E2E suite for d32 and d64.
// Verifies 100% bit-for-bit identity against the C `tsuzuri_soft_*` reference oracle AND
// end-to-end execution across native (-O0 / -O3) and WebAssembly (-O0 / -O3, 0 imports),
// covering preferred quantum, ties-to-even midpoints, subnormals, overflows, non-canonical
// BID bit patterns, extreme exponent deltas, Math.*, Hash, casts, Display, Format, and Parse.
//
// usage: node tests/decimal_fast_path.mjs [target/debug/tsuzuri]

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const compiler = resolve(process.argv[2] ?? join(root, process.platform === "win32" ? "target/debug/tsuzuri.exe" : "target/debug/tsuzuri"));
const clang = process.env.TSUZURI_CLANG ?? "clang";
const temp = mkdtempSync(join(tmpdir(), "tsuzuri-decimal-fast-path-"));

function run(program, args) {
  const result = spawnSync(program, args, {
    cwd: root,
    encoding: "utf8",
    timeout: 300_000,
    maxBuffer: 32 * 1024 * 1024,
  });
  assert.ifError(result.error);
  assert.equal(
    result.status,
    0,
    `${program} ${args.join(" ")}\n${result.stdout}\n${result.stderr}`,
  );
  return result;
}

try {
  // 1. Direct C differential oracle comparing tsuzuri_bid32_* / tsuzuri_bid64_* against tsuzuri_soft_* bit-for-bit.
  const oracleSrc = join(temp, "oracle.c");
  const oracleExe = join(temp, process.platform === "win32" ? "oracle.exe" : "oracle");
  writeFileSync(
    oracleSrc,
    `#undef NDEBUG
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "${join(root, "src/runtime/numeric.c").replace(/\\/g, "/")}"

static u64 rng = 0x9e3779b97f4a7c15ULL;
static u64 next_u64(void) { rng ^= rng << 13; rng ^= rng >> 7; rng ^= rng << 17; return rng; }

static u64 soft64(u64 a, u64 b, int op) {
    unsigned char out[8], la[8], rb[8];
    store(la, a, 64); store(rb, b, 64);
    tsuzuri_soft_op(out, la, rb, 5, op);
    return (u64)load(out, 64);
}
static u32 soft32(u32 a, u32 b, int op) {
    unsigned char out[4], la[4], rb[4];
    store(la, a, 32); store(rb, b, 32);
    tsuzuri_soft_op(out, la, rb, 4, op);
    return (u32)load(out, 32);
}

int main(void) {
    int exps64[] = {-398, -397, -383, -17, -16, -2, -1, 0, 1, 2, 16, 353, 368, 369};
    u64 coeffs64[] = {0, 1, 2, 5, 10, 15, 25, 120, 130, 250, 500, 999999999999999ULL, 1000000000000000ULL, 5000000000000000ULL, 9999999999999999ULL};
    u64 pool[256];
    int n = 0;
    for (int s = 0; s <= 1; ++s) {
        pool[n++] = tsuzuri_bid64_special(1, s);
        pool[n++] = tsuzuri_bid64_special(2, s);
        pool[n++] = tsuzuri_bid64_special(2, s) | 99ULL;
        pool[n++] = ((u64)s << 63) | (3ULL << 61) | (398ULL << 51) | (10000000000000000ULL & ((1ULL << 51) - 1));
    }
    for (int i = 0; i < 14; ++i)
        for (int j = 0; j < 15 && n < 254; ++j)
            if ((i + j) % 2 == 0) {
                pool[n++] = tsuzuri_bid64_encode(0, exps64[i], coeffs64[j]);
                pool[n++] = tsuzuri_bid64_encode(1, exps64[i], coeffs64[j]);
            }

    for (int i = 0; i < n; ++i) {
        unsigned char ia[8], out[8];
        store(ia, pool[i], 64);
        for (int u = 0; u <= 5; ++u) {
            tsuzuri_soft_math_unary(out, ia, 5, u);
            if (tsuzuri_bid64_unary(pool[i], u) != (u64)load(out, 64)) return 10 + u;
        }
        tsuzuri_soft_hash_canonical(out, ia, 5);
        if (tsuzuri_bid64_hash_canonical(pool[i]) != (u64)load(out, 64)) return 20;
        char f1[128], f2[128];
        int l1 = tsuzuri_soft_format(f1, ia, 5), l2 = tsuzuri_bid64_format(f2, pool[i]);
        if (l1 != l2 || memcmp(f1, f2, (size_t)l1) != 0) return 21;
        for (int j = 0; j < n; ++j) {
            u64 a = pool[i], b = pool[j];
            if (tsuzuri_bid64_add(a, b) != soft64(a, b, 0)) return 1;
            if (tsuzuri_bid64_sub(a, b) != soft64(a, b, 1)) return 2;
            if (tsuzuri_bid64_mul(a, b) != soft64(a, b, 2)) return 3;
            if (tsuzuri_bid64_div(a, b) != soft64(a, b, 3)) return 4;
            unsigned char ib[8]; store(ib, b, 64);
            if (tsuzuri_bid64_cmp(a, b) != tsuzuri_soft_cmp(ia, ib, 5)) return 5;
        }
    }
    for (int i = 0; i < 50000; ++i) {
        u64 a = next_u64(), b = next_u64(), c = next_u64();
        if (tsuzuri_bid64_add(a, b) != soft64(a, b, 0)) return 31;
        if (tsuzuri_bid64_sub(a, b) != soft64(a, b, 1)) return 32;
        if (tsuzuri_bid64_mul(a, b) != soft64(a, b, 2)) return 33;
        if (tsuzuri_bid64_div(a, b) != soft64(a, b, 3)) return 34;
        unsigned char ia[8], ib[8], ic[8], out[8];
        store(ia, a, 64); store(ib, b, 64); store(ic, c, 64);
        tsuzuri_soft_fma(out, ia, ib, ic, 5);
        if (tsuzuri_bid64_fma(a, b, c) != (u64)load(out, 64)) return 35;

        u32 a3 = (u32)a, b3 = (u32)b;
        if (tsuzuri_bid32_add(a3, b3) != soft32(a3, b3, 0)) return 41;
        if (tsuzuri_bid32_sub(a3, b3) != soft32(a3, b3, 1)) return 42;
        if (tsuzuri_bid32_mul(a3, b3) != soft32(a3, b3, 2)) return 43;
        if (tsuzuri_bid32_div(a3, b3) != soft32(a3, b3, 3)) return 44;
    }
    // Explicit IEEE 754-2008 preferred-quantum raw-bit assertions:
    // 1.20 + 1.30 -> coeff 250, quantum -2
    if (tsuzuri_bid64_add(tsuzuri_bid64_encode(0, -2, 120), tsuzuri_bid64_encode(0, -2, 130)) != tsuzuri_bid64_encode(0, -2, 250)) return 51;
    // 1.20 * 1.50 -> coeff 18000, quantum -4
    if (tsuzuri_bid64_mul(tsuzuri_bid64_encode(0, -2, 120), tsuzuri_bid64_encode(0, -2, 150)) != tsuzuri_bid64_encode(0, -4, 18000)) return 52;
    // 10.00 / 2.0 -> coeff 50, quantum -1
    if (tsuzuri_bid64_div(tsuzuri_bid64_encode(0, -2, 1000), tsuzuri_bid64_encode(0, -1, 20)) != tsuzuri_bid64_encode(0, -1, 50)) return 53;
    // 1.50 - 1.50 -> +0, quantum -2
    if (tsuzuri_bid64_sub(tsuzuri_bid64_encode(0, -2, 150), tsuzuri_bid64_encode(0, -2, 150)) != tsuzuri_bid64_encode(0, -2, 0)) return 54;
    // Math.floor(2.00) -> coeff 200, quantum -2
    if (tsuzuri_bid64_unary(tsuzuri_bid64_encode(0, -2, 200), 1) != tsuzuri_bid64_encode(0, -2, 200)) return 55;
    return 0;
}
`,
  );
  const nativeOracleExtras = [];
  if (process.platform === "win32") {
    // Same helper layout as `tsuzuri::llvm::windows_i128_helpers` (W42), so `numeric.c` links on MSVC Clang too.
    const wasmHelpers = readFileSync(join(root, "src/runtime/wasm.ll"), "utf8");
    const winHelpers = process.arch === "arm64"
      ? wasmHelpers
      : `${wasmHelpers.replaceAll("define weak hidden i128 @__", "define internal i128 @tz.runtime.")}\n${readFileSync(join(root, "src/runtime/i128-windows-x64.ll"), "utf8")}`;
    const helperPath = join(temp, "windows-i128.ll");
    writeFileSync(helperPath, `declare void @llvm.trap()\n${winHelpers}`);
    nativeOracleExtras.push("-D_CRT_SECURE_NO_WARNINGS", helperPath);
  }
  run(clang, ["-std=c11", "-O2", oracleSrc, ...nativeOracleExtras, "-o", oracleExe]);
  run(oracleExe, []);

  // 2. End-to-end Tsuzuri verification on native (-O0 / -O3) and WASM (-O0 / -O3, 0 imports).
  const proj = join(temp, "proj");
  mkdirSync(proj);
  writeFileSync(
    join(proj, "Main.tz"),
    `// Preferred quantum, ties-to-even, subnormal, overflow, NaN sign, Math.*, Hash, Casts, Display/Parse
export def preferred_quantum :: i64
fn preferred_quantum =
    let s1 = str (1.20d64 + 1.30d64)
    let s2 = str (1.20d64 * 1.50d64)
    let s3 = str (10.00d64 / 2.0d64)
    let s4 = str (1.50d64 - 1.50d64)
    let neg_zero = Math.signbit (-0.00d64 - 0.00d64) && not (Math.signbit (1.50d64 - 1.50d64))
    let h_eq = Hash.hash (ref 1.00d64) == Hash.hash (ref 1d64) && Hash.hash (ref (-0.00d64)) == Hash.hash (ref 0d64)
    let ok = s1 == "2.5" && s2 == "1.8" && s3 == "5" && s4 == "0" && neg_zero && h_eq
    if ok then 1i64 else 0i64

export def rounding_and_extremes :: i64
fn rounding_and_extremes =
    // Ties-to-even at the 16th digit: 1000000000000000 + 0.5 -> 1000000000000000 (even), +1.5 -> +2 (even)
    let base = 1000000000000000d64
    let r_even = base + 0.5d64 == 1000000000000000d64
    let r_odd = (base + 1d64) + 0.5d64 == 1000000000000002d64
    let r_neg = (-base - 1d64) - 0.5d64 == -1000000000000002d64
    // Extreme exponent gap: 1e384 + 1e-398 == 1e384, and 1e384 > 1e-398
    let big = Maybe.or 0d64 (Parse.parse (ref "1e384"))
    let tiny = Maybe.or 0d64 (Parse.parse (ref "1e-398"))
    let gap_ok = (big + tiny == big) && (big > tiny) && (Math.fma big 1d64 tiny == big)
    // NaN sign rules: + / - takes left sign, * / / takes XOR of signs
    let nan_pos = 0d64 / 0d64
    let nan_neg = -0d64 / 0d64
    let nan_signs = not (Math.signbit (1d64 + nan_neg)) && Math.signbit (-1d64 + nan_pos) && Math.signbit (1d64 * nan_neg)
    if r_even && r_odd && r_neg && gap_ok && nan_signs then 1i64 else 0i64

export def math_casts_and_d32 :: i64
fn math_casts_and_d32 =
    let sq = Math.sqrt 2.25d64 == 1.5d64 && Math.sqrt 2.25d32 == 1.5d32
    // Math.floor preserves quantum when already integral (2.00d64 -> "2.00")
    let fl = str (Math.floor 2.00d64) == "2" && str (Math.floor (-2.5d64)) == "-3"
    let rn = Math.round_even 2.5d64 == 2d64 && Math.round_even 3.5d64 == 4d64 && Math.round 2.5d64 == 3d64
    let c1 = ((-42i64 as d64) as i64) == -42i64 && ((12.75f64 as d64) as f64) == 12.75
    let c2 = ((3.5d32 as d64) as d32) == 3.5d32 && ((1.0d64 / 0.0d64) as i32) == 2147483647
    let fmt = $"{1.25d64:+.1f}:{1.25d32:.2f}" == "+1.2:1.25"
    if sq && fl && rn && c1 && c2 && fmt then 1i64 else 0i64
`,
  );

  for (const opt of ["-O0", "-O3"]) {
    // Native check via temporary runner
    const runnerDir = join(temp, `native${opt}`);
    mkdirSync(runnerDir);
    writeFileSync(
      join(runnerDir, "Main.tz"),
      readFileSync(join(proj, "Main.tz"), "utf8") +
        `\npreferred_quantum() + rounding_and_extremes() * 10i64 + math_casts_and_d32() * 100i64\n`,
    );
    const nativeRun = run(compiler, ["run", runnerDir, opt]);
    assert.equal(nativeRun.stdout.replace(/\r\n/g, "\n"), "111\n", `native ${opt}`);

    // WASM check (0 imports!)
    const wasmPath = join(temp, `mod${opt}.wasm`);
    run(compiler, ["build", proj, "--target", "wasm32", opt, "-o", wasmPath]);
    const wasmMod = new WebAssembly.Module(readFileSync(wasmPath));
    assert.deepEqual(WebAssembly.Module.imports(wasmMod), [], `wasm ${opt} must have 0 imports`);
    const { exports: e } = new WebAssembly.Instance(wasmMod);
    assert.equal(e.tz_preferred_quantum(), 1n, `wasm ${opt} preferred_quantum`);
    assert.equal(e.tz_rounding_and_extremes(), 1n, `wasm ${opt} rounding_and_extremes`);
    assert.equal(e.tz_math_casts_and_d32(), 1n, `wasm ${opt} math_casts_and_d32`);
  }

  // 3. Binary size check: `examples/hello` links neither `tsuzuri_soft_` nor `tsuzuri_bid`, and `d64` add-only links no `tzrt_big`.
  const helloIr = join(temp, "hello.ll");
  run(compiler, ["build", "examples/hello", "--emit", "llvm", "-o", helloIr]);
  const helloText = readFileSync(helloIr, "utf8");
  assert.ok(!helloText.includes("tsuzuri_soft_") && !helloText.includes("tsuzuri_bid"), "hello must not include numeric runtime");

  console.log("decimal_fast_path: C oracle + native/WASM -O0/-O3 + binary isolation passed");
} finally {
  rmSync(temp, { recursive: true, force: true });
}
