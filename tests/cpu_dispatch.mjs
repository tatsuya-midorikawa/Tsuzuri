import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, writeFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const compiler = resolve(process.argv[2] ?? "target/release/tsuzuri");
const clang = process.env.TSUZURI_CLANG ?? "clang";
const isWin = process.platform === "win32";
const exeSuffix = isWin ? ".exe" : "";
const root = mkdtempSync(join(tmpdir(), "tsuzuri-dispatch-"));
function execute(program, args, env = process.env, success = true) {
  const result = spawnSync(program, args, { encoding: "utf8", env, timeout: 180_000, maxBuffer: 16 * 1024 * 1024 });
  assert.ifError(result.error);
  if (success) assert.equal(result.status, 0, `${program} ${args.join(" ")}\n${result.stdout}\n${result.stderr}`);
  return result;
}
try {
  // F08 / F21: run the cpu.c unit tests (including tz_cpu_decode single-bit fallbacks and 8-thread kernels).
  let hostFeatures = 0;
  for (const optimization of ["-O0", "-O3"]) {
    const rtBin = join(root, `cpu_runtime${optimization}${exeSuffix}`);
    execute(clang, ["-std=c11", optimization, ...(isWin ? [] : ["-pthread"]), "tests/cpu_runtime.c", "-o", rtBin]);
    const match = execute(rtBin, []).stdout.trim().match(/^features=(\d+) variant=(\d+)$/);
    assert.ok(match, "unexpected cpu_runtime output");
    hostFeatures = Number(match[1]);
    if (isWin && process.arch === "x64") {
      assert.ok((hostFeatures & 1) !== 0, `Windows x64 should detect at least SSE4.2+POPCNT, got features=${hostFeatures}`);
    }
  }

  const host = join(root, "host.c");
  writeFileSync(host, `#undef NDEBUG
#include <assert.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#if defined(_WIN32)
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#else
#include <pthread.h>
#endif
extern int64_t tz_sum(const int64_t *, int64_t);
extern int64_t tz_task_sum(void);
#if !defined(_WIN32)
extern uint64_t tsuzuri_cpu_features(void);
extern int tsuzuri_cpu_variant(void);
#endif
static void *run(void *unused) {
  (void)unused;
  int64_t values[4099];
  for (int index = 0; index < 4099; ++index) { uint64_t bits = UINT64_MAX - (uint64_t)index * 37; memcpy(&values[index], &bits, 8); }
  for (int count = 0; count <= 4097; count += count < 20 ? 1 : 37) {
    uint64_t total = 0; for (int index = 0; index < count; ++index) total += (uint64_t)values[index + 1];
    int64_t expected; memcpy(&expected, &total, 8);
    assert(tz_sum(values + 1, count) == expected);
  }
  assert(tz_task_sum() == 42);
  return NULL;
}
#if defined(_WIN32)
static DWORD WINAPI run_win(LPVOID unused) { (void)run(unused); return 0; }
#endif
int main(void) {
#if defined(_WIN32)
  HANDLE threads[8];
  for (int index = 0; index < 8; ++index) { threads[index] = CreateThread(NULL, 0, run_win, NULL, 0, NULL); assert(threads[index] != NULL); }
  assert(WaitForMultipleObjects(8, threads, TRUE, 30000) == WAIT_OBJECT_0);
  for (int index = 0; index < 8; ++index) CloseHandle(threads[index]);
  printf("ok\\n");
#else
  pthread_t threads[8];
  for (int index = 0; index < 8; ++index) assert(pthread_create(&threads[index], NULL, run, NULL) == 0);
  for (int index = 0; index < 8; ++index) assert(pthread_join(threads[index], NULL) == 0);
  printf("%llu %d\\n", (unsigned long long)tsuzuri_cpu_features(), tsuzuri_cpu_variant());
#endif
  return 0;
}
`);
  for (const optimization of ["-O0", "-O3"]) for (const cpu of ["generic", "native"]) {
    const executable = join(root, `${cpu}${optimization}${exeSuffix}`);
    if (isWin) {
      const dll = join(root, `${cpu}${optimization}.dll`);
      const lib = join(root, `${cpu}${optimization}.lib`);
      execute(compiler, ["build", "tests/fixtures/cpu_dispatch", "--emit", "shared", optimization, "--cpu", cpu, "-o", dll]);
      execute(clang, [host, lib, optimization, "-o", executable]);
      assert.equal(execute(executable, []).stdout.trim(), "ok");
      assert.equal(execute(executable, [], { ...process.env, TSUZURI_CPU_FORCE: "baseline" }).stdout.trim(), "ok");
      for (const [variant, feature] of [["sse4.2", 1], ["avx2", 2], ["sve", 65536], ["unknown", 0]]) {
        const supported = feature !== 0 && (hostFeatures & feature) !== 0;
        const result = execute(executable, [], { ...process.env, TSUZURI_CPU_FORCE: variant }, supported);
        if (supported) assert.equal(result.stdout.trim(), "ok");
        else { assert.notEqual(result.status, 0); assert.match(result.stderr, /requested variant is unavailable or unknown/); }
      }
    } else {
      const object = join(root, `${cpu}${optimization}.o`);
      execute(compiler, ["build", "tests/fixtures/cpu_dispatch", "--emit", "object", optimization, "--cpu", cpu, "-o", object]);
      execute(clang, [host, object, optimization, "-pthread", "-lm", "-o", executable]);
      const [features, selected] = execute(executable, []).stdout.trim().split(" ").map(Number);
      assert.equal(selected, features & 2 ? 2 : features & 1 ? 1 : 0);
      assert.equal(execute(executable, [], { ...process.env, TSUZURI_CPU_FORCE: "baseline" }).stdout.trim().split(" ")[1], "0");
      for (const [variant, feature] of [["sse4.2", 1], ["avx2", 2], ["sve", 65536], ["unknown", 0]]) {
        const supported = feature !== 0 && (features & feature) !== 0;
        const result = execute(executable, [], { ...process.env, TSUZURI_CPU_FORCE: variant }, supported);
        if (supported) assert.equal(Number(result.stdout.trim().split(" ")[1]), feature);
        else { assert.notEqual(result.status, 0); assert.match(result.stderr, /requested variant is unavailable or unknown/); }
      }
    }
    const program = join(root, `console-${cpu}${optimization}${exeSuffix}`);
    execute(compiler, ["build", "tests/fixtures/cpu_dispatch", optimization, "--cpu", cpu, "-o", program]);
    assert.equal(execute(program, []).stdout.trim(), "42");
    console.log(`dispatch: ${cpu} ${optimization} features=${hostFeatures}`);
  }

  // F21: `@cpu ["sse4.2", "avx2", "avx512"]` bitops (bzhi/shrx/tzcnt/lzcnt/popcnt) + 256-bit SIMD
  // must run on native x86-64 (Linux & Windows) across every supported forced level and match WASM bit-for-bit.
  const f21Src = join(root, "Main.tz");
  writeFileSync(f21Src, `@cpu ["sse4.2", "avx2", "avx512"]
export def bit_mix :: i64u -> i64u -> i64u
fn bit_mix bitbuf n =
    let bits = n & 63i64u
    let masked = bitbuf & ((1i64u <<< bits) - 1i64u)
    let shifted = bitbuf >>> bits
    let left = bitbuf <<< bits
    let tz = (Int.trailing_zeros bitbuf) as i64u
    let lz = (Int.leading_zeros bitbuf) as i64u
    let pop = (Int.count_ones bitbuf) as i64u
    let a: i32x8 = Simd.splat ((masked & 0xFFFFi64u) as i32)
    let b: i32x8 = Simd.splat ((shifted & 0xFFFFi64u) as i32)
    let lane_sum = (Simd.sum_lanes (a + b)) as i64u
    masked ^ shifted ^ left ^ (tz * 131i64u) ^ (lz * 257i64u) ^ (pop * 521i64u) ^ lane_sum

export def check_all :: i64
fn check_all =
    let mut acc = 0i64u
    let mut state = 0x9E3779B97F4A7C15i64u
    for i in 0 .. 127 do
        let v = if i == 0 then 0i64u elif i == 1 then 1i64u elif i == 2 then 0xFFFFFFFFFFFFFFFFi64u else state
        acc = (acc * 1000003i64u) ^ (bit_mix v (i as i64u))
        state = state * 6364136223846793005i64u + 1442695040888963407i64u
    acc as i64

check_all()
`);
  const f21Wasm = join(root, "f21.wasm");
  execute(compiler, ["build", f21Src, "--target", "wasm32", "-O3", "-o", f21Wasm]);
  const f21Expected = String(new WebAssembly.Instance(new WebAssembly.Module(readFileSync(f21Wasm))).exports.tz_check_all());
  for (const optimization of ["-O0", "-O3"]) {
    const f21Exe = join(root, `f21${optimization}${exeSuffix}`);
    execute(compiler, ["build", f21Src, optimization, "-o", f21Exe]);
    assert.equal(execute(f21Exe, []).stdout.trim(), f21Expected, `F21 default ${optimization}`);
    if (process.arch === "x64") {
      for (const [variant, feature] of [["baseline", 0], ["sse4.2", 1], ["avx2", 2], ["avx512", 4]]) {
        const supported = feature === 0 || (hostFeatures & feature) !== 0;
        const result = execute(f21Exe, [], { ...process.env, TSUZURI_CPU_FORCE: variant }, supported);
        if (supported) assert.equal(result.stdout.trim(), f21Expected, `F21 ${variant} ${optimization}`);
        else { assert.notEqual(result.status, 0); assert.match(result.stderr, /requested variant is unavailable or unknown/); }
      }
    }
  }
  console.log(`dispatch: F21 @cpu bitops + AVX2 parity with WASM passed (${f21Expected})`);

  const plain = join(root, "plain.ll");
  execute(compiler, ["build", "tests/fixtures/cpu_dispatch", "--target", "wasm32", "--emit", "llvm", "-o", plain]);
  assert.doesNotMatch(readFileSync(plain, "utf8"), /tsuzuri_cpu/);
  for (const optimization of ["-O0", "-O3"]) {
    const wasm = join(root, `sum${optimization}.wasm`);
    execute(compiler, ["build", "tests/fixtures/cpu_dispatch", "--target", "wasm32", optimization, "-o", wasm]);
    const module = new WebAssembly.Module(readFileSync(wasm));
    assert.deepEqual(WebAssembly.Module.imports(module), []);
    assert.equal(new WebAssembly.Instance(module).exports.tz_task_sum(), 42n);
  }
  const cpuIr = join(root, "cpu.ll");
  execute(clang, ["-std=c11", "-O3", "-S", "-emit-llvm", "src/runtime/cpu.c", "-o", cpuIr]);
  const text = readFileSync(cpuIr, "utf8");
  assert.match(text, /cmpxchg/);
  assert.match(text, /load atomic/);
  if (process.arch === "x64") assert.match(text, /xgetbv/);
  assert.doesNotMatch(text, /ifunc|__cpu_model/);
} finally { rmSync(root, { recursive: true, force: true }); }
