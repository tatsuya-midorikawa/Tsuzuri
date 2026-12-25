// Compares Tsuzuri d64 BID fast path (D17), the legacy tsuzuri_soft_op multi-precision reference path,
// and f64 on matched financial/numeric workloads, recording schema-1 JSONL via benchmarks/metrics.mjs.
//
//   node benchmarks/run-decimal.mjs [COMPILER] [--quick] [--samples N] [--out DIR]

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
const runId = `d17-${new Date().toISOString().replace(/[:.]/g, "-")}${quick ? "-quick" : ""}`;
const out = resolve(flag("--out", join(root, "target", "perf", "D17", runId)));
const positional = args.filter((a) => !a.startsWith("--"));
const compiler = resolve(positional[0] ?? join(root, "target", "release", process.platform === "win32" ? "tsuzuri.exe" : "tsuzuri"));
const clang = process.env.TSUZURI_CLANG ?? "clang";
const temp = mkdtempSync(join(tmpdir(), "tsuzuri-decimal-bench-"));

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
    `// Matched workloads in Tsuzuri d64 and f64
export def tz_d64_ledger_sum :: i64 -> i64 = \\n ->
    let mut acc = 0.00d64
    for i in 0 ..< n do
        let cents = ((i % 99999) + 1) as d64
        acc = acc + cents * 0.01d64
    (acc * 100.00d64) as i64

export def tz_d64_same_quantum_sum :: i64 -> i64 = \\n ->
    let items = Array.init n (\\i -> (((i % 99999) + 1) as d64) * 0.01d64)
    let mut acc = 0.00d64
    for i in 0 ..< n do
        acc = acc + items[i]
    (acc * 100.00d64) as i64

export def tz_d64_ema :: i64 -> i64 = \\n ->
    let items = Array.init n (\\i -> (((i % 1000) + 1) as d64) * 0.01d64)
    let mut ema = 0.00d64
    for i in 0 ..< n do
        ema = 0.125d64 * items[i] + 0.875d64 * ema
    (ema * 1000000.0d64) as i64

export def tz_d64_format_parse :: i64 -> i64 = \\n ->
    let mut ok_sum = 0i64
    for i in 0 ..< n do
        let v = (((i % 50000) + 1) as d64) * 0.01d64
        let s = str v
        let parsed: Maybe<d64> = Parse.parse (ref s)
        let back = Maybe.or 0.00d64 parsed
        ok_sum = ok_sum + ((back * 100.00d64) as i64)
    ok_sum

export def tz_f64_same_quantum_sum :: i64 -> i64 = \\n ->
    let items = Array.init n (\\i -> (((i % 99999) + 1) as f64) * 0.01)
    let mut acc = 0.0
    for i in 0 ..< n do
        acc = acc + items[i]
    (Math.round_even (acc * 100.0)) as i64
`,
  );

  const obj = join(temp, "app.o");
  exec(compiler, ["build", proj, "--emit", "object", "-O3", "--no-cache", "-o", obj]);

  const driverC = join(temp, "driver.c");
  const exe = join(temp, process.platform === "win32" ? "bench.exe" : "bench");
  writeFileSync(
    driverC,
    `#undef NDEBUG
#include <stdio.h>
#include <stdlib.h>
#include <stdint.h>
#include <time.h>
#define TZ_NUMERIC_STATIC_WRAP
#define __attribute__(x) static
#include "${join(root, "src/runtime/numeric.c").replace(/\\/g, "/")}"
#undef __attribute__

extern int64_t tz_tz_d64_same_quantum_sum(int64_t n);
extern int64_t tz_tz_d64_ledger_sum(int64_t n);
extern int64_t tz_tz_d64_ema(int64_t n);
extern int64_t tz_tz_d64_format_parse(int64_t n);
extern int64_t tz_tz_f64_same_quantum_sum(int64_t n);

static double now_ms(void) {
    struct timespec ts;
    timespec_get(&ts, TIME_UTC);
    return ts.tv_sec * 1000.0 + ts.tv_nsec / 1e6;
}

__attribute__((noinline))
static u64 legacy_soft_add(u64 a, u64 b) {
    unsigned char out[8], la[8], rb[8];
    store(la, a, 64); store(rb, b, 64);
    tsuzuri_soft_op(out, la, rb, 5, 0);
    return (u64)load(out, 64);
}
__attribute__((noinline))
static u64 legacy_soft_mul(u64 a, u64 b) {
    unsigned char out[8], la[8], rb[8];
    store(la, a, 64); store(rb, b, 64);
    tsuzuri_soft_op(out, la, rb, 5, 2);
    return (u64)load(out, 64);
}

static int64_t c_legacy_same_quantum_sum(int64_t n) {
    u64 *items = (u64 *)malloc(sizeof(u64) * (size_t)n);
    for (int64_t i = 0; i < n; ++i) items[i] = tsuzuri_bid64_encode(0, -2, (u64)((i % 99999) + 1));
    u64 acc = tsuzuri_bid64_encode(0, -2, 0);
    for (int64_t i = 0; i < n; ++i) acc = legacy_soft_add(acc, items[i]);
    free(items);
    return (int64_t)tsuzuri_bid64_to_i64(tsuzuri_bid64_mul(acc, tsuzuri_bid64_encode(0, 0, 100)), 64, 1);
}

static int64_t c_legacy_ema(int64_t n) {
    u64 *items = (u64 *)malloc(sizeof(u64) * (size_t)n);
    for (int64_t i = 0; i < n; ++i) items[i] = tsuzuri_bid64_encode(0, -2, (u64)((i % 1000) + 1));
    u64 a = tsuzuri_bid64_encode(0, -3, 125), b = tsuzuri_bid64_encode(0, -3, 875);
    u64 ema = tsuzuri_bid64_encode(0, -2, 0);
    for (int64_t i = 0; i < n; ++i) {
        ema = legacy_soft_add(legacy_soft_mul(a, items[i]), legacy_soft_mul(b, ema));
    }
    free(items);
    return (int64_t)tsuzuri_bid64_to_i64(tsuzuri_bid64_mul(ema, tsuzuri_bid64_encode(0, 0, 1000000)), 64, 1);
}

static int64_t c_legacy_format_parse(int64_t n) {
    int64_t sum = 0;
    char buf[128];
    unsigned char raw_in[8], raw_out[8];
    for (int64_t i = 0; i < n; ++i) {
        u64 v = tsuzuri_bid64_encode(0, -2, (u64)((i % 50000) + 1));
        store(raw_in, v, 64);
        int len = tsuzuri_soft_format(buf, raw_in, 5);
        tsuzuri_soft_parse(raw_out, buf, (u64)len, 5);
        u64 back = (u64)load(raw_out, 64);
        sum += (int64_t)tsuzuri_bid64_to_i64(tsuzuri_bid64_mul(back, tsuzuri_bid64_encode(0, 0, 100)), 64, 1);
    }
    return sum;
}

int main(int argc, char **argv) {
    int64_t n = atoll(argv[1]);
    int64_t ns = atoll(argv[2]);
    int samples = atoi(argv[3]);

    /* Verify exact checksum agreement between legacy tz_soft and Tsuzuri D17 BID fast path */
    int64_t s_bid = tz_tz_d64_same_quantum_sum(n), s_leg = c_legacy_same_quantum_sum(n);
    if (s_bid != s_leg) { fprintf(stderr, "sum mismatch: %lld vs %lld\\n", (long long)s_bid, (long long)s_leg); return 1; }
    int64_t e_bid = tz_tz_d64_ema(n), e_leg = c_legacy_ema(n);
    if (e_bid != e_leg) { fprintf(stderr, "ema mismatch: %lld vs %lld\\n", (long long)e_bid, (long long)e_leg); return 1; }
    int64_t f_bid = tz_tz_d64_format_parse(ns), f_leg = c_legacy_format_parse(ns);
    if (f_bid != f_leg) { fprintf(stderr, "fmt mismatch: %lld vs %lld\\n", (long long)f_bid, (long long)f_leg); return 1; }

    typedef int64_t (*fn_t)(int64_t);
    struct { const char *workload; const char *variant; fn_t fn; int64_t arg; } cases[] = {
        {"d64_same_quantum_sum", "bid-fast", tz_tz_d64_same_quantum_sum, n},
        {"d64_same_quantum_sum", "legacy-soft", c_legacy_same_quantum_sum, n},
        {"d64_same_quantum_sum", "f64-ref", tz_tz_f64_same_quantum_sum, n},
        {"d64_ledger_mul_sum", "bid-fast", tz_tz_d64_ledger_sum, n},
        {"d64_ema", "bid-fast", tz_tz_d64_ema, n},
        {"d64_ema", "legacy-soft", c_legacy_ema, n},
        {"d64_format_parse", "bid-fast", tz_tz_d64_format_parse, ns},
        {"d64_format_parse", "legacy-soft", c_legacy_format_parse, ns},
    };
    int num_cases = (int)(sizeof(cases) / sizeof(cases[0]));
    /* Warmup */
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
      suite: "decimal-bid",
      workload: entry.workload,
      size: entry.size,
      language: entry.variant === "legacy-soft" ? "c" : "tsuzuri",
      variant: entry.variant,
      target: "native",
      opt: "O3",
      cpu_mode: "generic",
      metric: "wall_time",
      samples: entry.samples,
    }),
  );
  writeRecords(out, "decimal-bid", records);
  for (const r of records) {
    console.log(`${r.workload} [${r.variant}] (N=${r.size}): median=${r.median.toFixed(3)} ms (min=${r.min.toFixed(3)}, max=${r.max.toFixed(3)})`);
  }
} finally {
  rmSync(temp, { recursive: true, force: true });
}
