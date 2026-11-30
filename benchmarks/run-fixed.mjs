// Compares Tsuzuri fix64<4> (D15), d64 (D17 BID fast path), and f64 on matched numeric workloads,
// recording schema-1 JSONL via benchmarks/metrics.mjs.
//
//   node benchmarks/run-fixed.mjs [COMPILER] [--quick] [--samples N] [--out DIR]

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { captureRun, makeRecord, writeRecords } from "./metrics.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const args = process.argv.slice(2);
const flag = (name, fallback) => {
  const index = args.indexOf(name);
  return index < 0 ? fallback : args.splice(index, 2)[1];
};
const quick = args.includes("--quick");
const samplesCount = Number(flag("--samples", quick ? 3 : 9));
const runId = `d15-${new Date().toISOString().replace(/[:.]/g, "-")}${quick ? "-quick" : ""}`;
const out = resolve(flag("--out", join(root, "target", "perf", "D15", runId)));
const positional = args.filter((a) => !a.startsWith("--"));
const compiler = resolve(positional[0] ?? join(root, "target", "release", process.platform === "win32" ? "tsuzuri.exe" : "tsuzuri"));
const clang = process.env.TSUZURI_CLANG ?? "clang";
const temp = mkdtempSync(join(tmpdir(), "tsuzuri-fixed-bench-"));

function exec(program, programArgs) {
  const r = spawnSync(program, programArgs, { cwd: root, encoding: "utf8", timeout: 600_000, maxBuffer: 64 * 1024 * 1024 });
  assert.ifError(r.error);
  assert.equal(r.status, 0, `${program} ${programArgs.join(" ")}\n${r.stdout}\n${r.stderr}`);
  return r.stdout;
}

try {
  const count = quick ? 10000 : 1000000;
  const strCount = quick ? 2000 : 100000;
  const proj = join(temp, "app");
  mkdirSync(proj);
  writeFileSync(
    join(proj, "Main.tz"),
    `private pure def f4 :: own fix64<4> -> fix64<4>
fn f4 x = x

export def simd_sum_fix :: i64 -> i64 = \\n ->
    let len = 10000i64
    let passes = n / len
    let xs = Array.init len (\\i -> f4 (Fixed.from_raw (((i % 9999) + 1) * 100)))
    let mut total: fix64<4> = 0.0000
    for _p in 0 ..< passes do
        let mut acc: fix64<4> = 0.0000
        for i in 0 ..< xs.length do acc += xs[i]
        total += acc
    Fixed.to_raw total

export def simd_sum_f64 :: i64 -> i64 = \\n ->
    let len = 10000i64
    let passes = n / len
    let xs = Array.init len (\\i -> (((i % 9999) + 1) as f64) * 0.01)
    let mut total = 0.0
    for _p in 0 ..< passes do
        let mut acc = 0.0
        for i in 0 ..< xs.length do acc += xs[i]
        total += acc
    (Math.round_even (total * 10000.0)) as i64

export def sum_fix_alloc_loop :: i64 -> i64 = \\n ->
    let xs = Array.init n (\\i -> f4 (Fixed.from_raw (((i % 99999) + 1) * 100)))
    let mut acc: fix64<4> = 0.0000
    for i in 0 ..< xs.length do acc += xs[i]
    Fixed.to_raw acc

export def sum_f64_loop :: i64 -> i64 = \\n ->
    let xs = Array.init n (\\i -> (((i % 99999) + 1) as f64) * 0.01)
    let mut acc = 0.0
    for i in 0 ..< xs.length do acc += xs[i]
    (Math.round_even (acc * 10000.0)) as i64

export def sum_d64_alloc_loop :: i64 -> i64 = \\n ->
    let xs = Array.init n (\\i -> (((i % 99999) + 1) as d64) * 0.01d64)
    let mut acc = 0.0000d64
    for i in 0 ..< xs.length do acc += xs[i]
    (acc * 10000.0d64) as i64

export def ema_fix_alloc :: i64 -> i64 = \\n ->
    let xs = Array.init n (\\i -> f4 (Fixed.from_raw (((i % 1000) + 1) * 100)))
    let mut ema: fix64<4> = 0.0000
    for i in 0 ..< xs.length do ema = 0.1250 * xs[i] + 0.8750 * ema
    Fixed.to_raw ema

export def ema_f64_alloc :: i64 -> i64 = \\n ->
    let xs = Array.init n (\\i -> (((i % 1000) + 1) as f64) * 0.01)
    let mut ema = 0.0
    for i in 0 ..< xs.length do ema = 0.125 * xs[i] + 0.875 * ema
    (Math.round_even (ema * 10000.0)) as i64

export def ema_d64_alloc :: i64 -> i64 = \\n ->
    let xs = Array.init n (\\i -> (((i % 1000) + 1) as d64) * 0.01d64)
    let mut ema = 0.0000d64
    for i in 0 ..< xs.length do ema = 0.1250d64 * xs[i] + 0.8750d64 * ema
    (ema * 10000.0d64) as i64

export def format_parse_fix :: i64 -> i64 = \\n ->
    let mut acc = 0i64
    for i in 0 ..< n do
        let v: fix64<4> = Fixed.from_raw (((i % 50000) + 1) * 100)
        let s = to_string v
        let parsed: Maybe<fix64<4>> = Parse.parse (ref s)
        acc += Fixed.to_raw (parsed |> Maybe.default_value 0.0000)
    acc
`,
  );

  const obj = join(temp, "app.o");
  exec(compiler, ["build", proj, "--emit", "object", "-O3", "--no-cache", "-o", obj]);

  const driverC = join(temp, "driver.c");
  const exe = join(temp, process.platform === "win32" ? "bench.exe" : "bench");
  writeFileSync(
    driverC,
    `#include <stdio.h>
#include <stdlib.h>
#include <stdint.h>
#include <time.h>

extern int64_t tz_simd_sum_fix(int64_t n);
extern int64_t tz_simd_sum_f64(int64_t n);
extern int64_t tz_sum_fix_alloc_loop(int64_t n);
extern int64_t tz_sum_f64_loop(int64_t n);
extern int64_t tz_sum_d64_alloc_loop(int64_t n);
extern int64_t tz_ema_fix_alloc(int64_t n);
extern int64_t tz_ema_f64_alloc(int64_t n);
extern int64_t tz_ema_d64_alloc(int64_t n);
extern int64_t tz_format_parse_fix(int64_t n);

static int64_t *g_fix = NULL;
static double *g_f64 = NULL;

static int64_t pure_loop_fix(int64_t n) {
    int64_t acc = 0;
    for (int64_t i = 0; i < n; ++i) acc += g_fix[i];
    return acc;
}
static int64_t pure_loop_f64(int64_t n) {
    double acc = 0.0;
    for (int64_t i = 0; i < n; ++i) acc += g_f64[i];
    return (int64_t)(acc * 10000.0);
}

static double now_ms(void) {
    struct timespec ts;
    timespec_get(&ts, TIME_UTC);
    return ts.tv_sec * 1000.0 + ts.tv_nsec / 1e6;
}

int main(int argc, char **argv) {
    int64_t n = atoll(argv[1]);
    int64_t ns = atoll(argv[2]);
    int samples = atoi(argv[3]);

    g_fix = (int64_t *)malloc(sizeof(int64_t) * (size_t)n);
    g_f64 = (double *)malloc(sizeof(double) * (size_t)n);
    for (int64_t i = 0; i < n; ++i) {
        g_fix[i] = ((i % 99999) + 1) * 100;
        g_f64[i] = (double)((i % 99999) + 1) * 0.01;
    }
    int64_t s_fix = tz_sum_fix_alloc_loop(n), s_c = pure_loop_fix(n), s_d64 = tz_sum_d64_alloc_loop(n);
    if (s_fix != s_c || s_fix != s_d64) {
        fprintf(stderr, "sum mismatch: fix=%lld c=%lld d64=%lld\\n", (long long)s_fix, (long long)s_c, (long long)s_d64);
        return 1;
    }

    typedef int64_t (*fn_t)(int64_t);
    struct { const char *workload; const char *variant; fn_t fn; int64_t arg; } cases[] = {
        {"fixed_simd_sum_100x10k", "fix64-4", tz_simd_sum_fix, n},
        {"fixed_simd_sum_100x10k", "f64", tz_simd_sum_f64, n},
        {"fixed_array_sum", "fix64-4", tz_sum_fix_alloc_loop, n},
        {"fixed_array_sum", "f64", tz_sum_f64_loop, n},
        {"fixed_array_sum", "d64", tz_sum_d64_alloc_loop, n},
        {"fixed_ema", "fix64-4", tz_ema_fix_alloc, n},
        {"fixed_ema", "f64", tz_ema_f64_alloc, n},
        {"fixed_ema", "d64", tz_ema_d64_alloc, n},
        {"fixed_format_parse", "fix64-4", tz_format_parse_fix, ns},
    };
    int num_cases = (int)(sizeof(cases) / sizeof(cases[0]));
    for (int c = 0; c < num_cases; ++c) (void)cases[c].fn(cases[c].arg > 1000 ? 1000 : cases[c].arg);

    for (int c = 0; c < num_cases; ++c) {
        printf("{\\"workload\\":\\"%s\\",\\"variant\\":\\"%s\\",\\"size\\":%lld,\\"samples\\":[",
               cases[c].workload, cases[c].variant, (long long)cases[c].arg);
        for (int s = 0; s < samples; ++s) {
            double t0 = now_ms();
            volatile int64_t sink = cases[c].fn(cases[c].arg);
            (void)sink;
            double dt = now_ms() - t0;
            printf("%s%.4f", s ? "," : "", dt);
        }
        printf("]}\\n");
    }
    return 0;
}
`,
  );

  const linkFlags = process.platform === "win32"
    ? ["-O3", "-std=c11", driverC, obj, "-o", exe]
    : ["-O3", "-std=c11", driverC, obj, "-lm", "-o", exe];
  exec(clang, linkFlags);

  const lines = exec(exe, [String(count), String(strCount), String(samplesCount)])
    .trim()
    .split(/\r?\n/)
    .map((l) => JSON.parse(l));

  const context = captureRun(out, { compiler, mode: quick ? "quick" : "benchmark", clang });
  const records = lines.map((entry) =>
    makeRecord(context, {
      suite: "fixed-point",
      workload: entry.workload,
      size: entry.size,
      language: "tsuzuri",
      variant: entry.variant,
      target: "native",
      opt: "O3",
      cpu_mode: "generic",
      metric: "wall_time",
      unit: "ms",
      samples: entry.samples,
    }),
  );
  writeRecords(out, "fixed-point", records);
  for (const r of records) {
    console.log(`${r.workload} [${r.variant}] (N=${r.size}): median=${r.median.toFixed(3)} ms (min=${r.min.toFixed(3)}, max=${r.max.toFixed(3)})`);
  }
} finally {
  rmSync(temp, { recursive: true, force: true });
}
