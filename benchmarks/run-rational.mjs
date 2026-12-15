// Compares Tsuzuri r64 (D16 lazy reduction + Binary GCD), naive every-op Euclidean GCD,
// d64 (D17 BID fast path), and f64 on matched rational workloads, recording schema-1 JSONL.
//
//   node benchmarks/run-rational.mjs [COMPILER] [--quick] [--samples N] [--out DIR]

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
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
const runId = `d16-${new Date().toISOString().replace(/[:.]/g, "-")}${quick ? "-quick" : ""}`;
const out = resolve(flag("--out", join(root, "target", "perf", "D16", runId)));
const positional = args.filter((a) => !a.startsWith("--"));
const compiler = resolve(
  positional[0] ??
    join(root, "target", "release", process.platform === "win32" ? "tsuzuri.exe" : "tsuzuri"),
);
const clang = process.env.TSUZURI_CLANG ?? "clang";
const temp = mkdtempSync(join(tmpdir(), "tsuzuri-rational-bench-"));

function exec(program, programArgs) {
  const r = spawnSync(program, programArgs, {
    cwd: root,
    encoding: "utf8",
    timeout: 600_000,
    maxBuffer: 64 * 1024 * 1024,
  });
  assert.ifError(r.error);
  assert.equal(r.status, 0, `${program} ${programArgs.join(" ")}\n${r.stdout}\n${r.stderr}`);
  return r.stdout;
}

try {
  const count = quick ? 20000 : 1000000;
  const strCount = quick ? 2000 : 100000;
  const proj = join(temp, "app");
  mkdirSync(proj);
  writeFileSync(
    join(proj, "Main.tz"),
    `record EagerRat { n: i64, d: i64 }

private pure def euclid_gcd :: own i64 -> own i64 -> i64
fn euclid_gcd a0 b0 =
    let mut a = if a0 < 0 then -a0 else a0
    let mut b = if b0 < 0 then -b0 else b0
    while b != 0 do
        let r = a % b
        a = b
        b = r
    a

private pure def eager_norm :: own i64 -> own i64 -> EagerRat
fn eager_norm n d =
    let g = euclid_gcd n d
    if d < 0 then EagerRat { n: -(n / g), d: -(d / g) } else EagerRat { n: n / g, d: d / g }

private pure def eager_add :: EagerRat -> EagerRat -> EagerRat
fn eager_add a b = eager_norm (a.n * b.d + b.n * a.d) (a.d * b.d)

private pure def eager_sub :: EagerRat -> EagerRat -> EagerRat
fn eager_sub a b = eager_norm (a.n * b.d - b.n * a.d) (a.d * b.d)

private pure def eager_mul :: EagerRat -> EagerRat -> EagerRat
fn eager_mul a b = eager_norm (a.n * b.n) (a.d * b.d)

private pure def eager_div :: EagerRat -> EagerRat -> EagerRat
fn eager_div a b = eager_norm (a.n * b.d) (a.d * b.n)

// Workload 1: 6-op exact repeating-fraction chain ((k/3 + 1/7) * 21 - k/5) / 2
export def chain_r64 :: i64 -> i64 = \\n ->
    let mut acc = 0i64
    for i in 0 ..< n do
        let k = ((i % 100) + 1) as r64
        let v = ((k / 3r64 + 1r64 / 7r64) * 21r64 - k / 5r64) / 2r64
        acc += v as i64
    acc

export def chain_eager_gcd :: i64 -> i64 = \\n ->
    let mut acc = 0i64
    let three = EagerRat { n: 3, d: 1 }
    let seventh = EagerRat { n: 1, d: 7 }
    let twenty_one = EagerRat { n: 21, d: 1 }
    let five = EagerRat { n: 5, d: 1 }
    let two = EagerRat { n: 2, d: 1 }
    for i in 0 ..< n do
        let k = EagerRat { n: (i % 100) + 1, d: 1 }
        let s = eager_add (eager_div k three) seventh
        let p = eager_mul s twenty_one
        let diff = eager_sub p (eager_div k five)
        let v = eager_div diff two
        acc += v.n / v.d
    acc

export def chain_d64 :: i64 -> i64 = \\n ->
    let mut acc = 0i64
    for i in 0 ..< n do
        let k = ((i % 100) + 1) as d64
        let v = ((k / 3.0d64 + 1.0d64 / 7.0d64) * 21.0d64 - k / 5.0d64) / 2.0d64
        acc += v as i64
    acc

export def chain_f64 :: i64 -> i64 = \\n ->
    let mut acc = 0i64
    for i in 0 ..< n do
        let k = ((i % 100) + 1) as f64
        let v = ((k / 3.0 + 1.0 / 7.0) * 21.0 - k / 5.0) / 2.0
        acc += v as i64
    acc

// Workload 2: medium accumulation of mixed denominators (triggers Binary GCD slow path periodically and re-enters fast path)
export def harmonic_accum_r64 :: i64 -> i64 = \\n ->
    let mut acc = 0r64
    for i in 0 ..< n do
        let d = ((i % 12) + 1) as r64
        let sign = if (i &&& 1) == 0 then 1r64 else -1r64
        acc += sign / d
    Rational.num acc + Rational.den acc

export def harmonic_accum_eager :: i64 -> i64 = \\n ->
    let mut acc = EagerRat { n: 0, d: 1 }
    for i in 0 ..< n do
        let d = (i % 12) + 1
        let sign = if (i &&& 1) == 0 then 1 else -1
        acc = eager_add acc (EagerRat { n: sign, d: d })
    acc.n + acc.d

export def harmonic_accum_f64 :: i64 -> i64 = \\n ->
    let mut acc = 0.0
    for i in 0 ..< n do
        let d = ((i % 12) + 1) as f64
        let sign = if (i &&& 1) == 0 then 1.0 else -1.0
        acc += sign / d
    acc as i64

// PR50 D4: r128 mixed accumulation (matched to harmonic_accum_r64)
export def harmonic_accum_r128 :: i64 -> i64 = \\n ->
    let mut acc = 0r128
    for i in 0 ..< n do
        let d = ((i % 12) + 1) as r128
        let sign = if (i &&& 1) == 0 then 1r128 else -1r128
        acc += sign / d
    (Rational.num acc + Rational.den acc) as i64

// PR50 D4: slow-path-heavy loop using 41-bit distinct primes (every multiply has ~82-bit unreduced
// products and reduces back to ~41-bit p/r or p/q)
export def slow_path_r64 :: i64 -> i64 = \\n ->
    let p = 1099511627791i64
    let q = 1099511627803i64
    let r = 1099511627831i64
    let qr = Rational.make q r
    let rq = Rational.make r q
    let mut acc = Rational.make p q
    for i in 0 ..< n do
        if (i &&& 1) == 0 then acc *= qr else acc *= rq
    Rational.num acc + Rational.den acc

// Workload 3: Display + Parse round-trip
export def format_parse_r64 :: i64 -> i64 = \\n ->
    let mut acc = 0i64
    for i in 0 ..< n do
        let v = Rational.make ((i % 50000) + 1) 12
        let s = str v
        let p: Maybe<r64> = Parse.parse (ref s)
        acc += Rational.num (p |> Maybe.or 0r64)
    acc
`,
  );

  const obj = join(temp, "app.o");
  exec(compiler, ["build", proj, "--emit", "object", "-O3", "--no-cache", "-o", obj]);

  const driverC = join(temp, "driver.c");
  const exe = join(temp, process.platform === "win32" ? "bench.exe" : "bench");
  writeFileSync(
    driverC,
    `#undef NDEBUG
#include <assert.h>
#include <stdio.h>
#include <stdlib.h>
#include <stdint.h>
#include <time.h>

extern int64_t tz_chain_r64(int64_t n);
extern int64_t tz_chain_eager_gcd(int64_t n);
extern int64_t tz_chain_d64(int64_t n);
extern int64_t tz_chain_f64(int64_t n);
extern int64_t tz_harmonic_accum_r64(int64_t n);
extern int64_t tz_harmonic_accum_r128(int64_t n);
extern int64_t tz_harmonic_accum_eager(int64_t n);
extern int64_t tz_harmonic_accum_f64(int64_t n);
extern int64_t tz_slow_path_r64(int64_t n);
extern int64_t tz_format_parse_r64(int64_t n);

static double now_ms(void) {
    struct timespec ts;
    timespec_get(&ts, TIME_UTC);
    return ts.tv_sec * 1000.0 + ts.tv_nsec / 1e6;
}

int main(int argc, char **argv) {
    (void)argc;
    int64_t n = atoll(argv[1]);
    int64_t ns = atoll(argv[2]);
    int samples = atoi(argv[3]);

    int64_t cr = tz_chain_r64(1000), ce = tz_chain_eager_gcd(1000);
    assert(cr == ce);
    int64_t hr = tz_harmonic_accum_r64(1000), he = tz_harmonic_accum_eager(1000);
    assert(hr == he);
    assert(tz_harmonic_accum_r128(1000) == hr);
    assert(tz_slow_path_r64(100) == 1099511627791LL + 1099511627803LL);

    typedef int64_t (*fn_t)(int64_t);
    struct { const char *workload; const char *variant; fn_t fn; int64_t arg; } cases[] = {
        {"rational_chain_6op", "r64-lazy", tz_chain_r64, n},
        {"rational_chain_6op", "eager-euclid-gcd", tz_chain_eager_gcd, n},
        {"rational_chain_6op", "d64", tz_chain_d64, n},
        {"rational_chain_6op", "f64", tz_chain_f64, n},
        {"rational_mixed_accum", "r64-lazy", tz_harmonic_accum_r64, n},
        {"rational_mixed_accum", "r128-lazy", tz_harmonic_accum_r128, n},
        {"rational_mixed_accum", "eager-euclid-gcd", tz_harmonic_accum_eager, n},
        {"rational_mixed_accum", "f64", tz_harmonic_accum_f64, n},
        {"rational_slow_path", "r64-lazy", tz_slow_path_r64, ns},
        {"rational_format_parse", "r64-lazy", tz_format_parse_r64, ns},
    };
    int num_cases = (int)(sizeof(cases) / sizeof(cases[0]));
    for (int c = 0; c < num_cases; ++c) (void)cases[c].fn(1000);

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

  const linkFlags =
    process.platform === "win32"
      ? ["--target=x86_64-pc-windows-msvc", "-O3", "-std=c11", driverC, obj, "-o", exe]
      : ["-O3", "-std=c11", driverC, obj, "-lm", "-o", exe];
  exec(clang, linkFlags);

  const lines = exec(exe, [String(count), String(strCount), String(samplesCount)])
    .trim()
    .split(/\r?\n/)
    .map((l) => JSON.parse(l));

  const context = captureRun(out, { compiler, mode: quick ? "quick" : "benchmark", clang });
  const records = lines.map((entry) =>
    makeRecord(context, {
      suite: "rational",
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
  writeRecords(out, "rational", records);
  for (const r of records) {
    const note =
      r.workload === "rational_mixed_accum" && r.variant === "f64"
        ? " [reference: non-exact IEEE 754 f64, not exact rational]"
        : "";
    console.log(
      `${r.workload} [${r.variant}] (N=${r.size}): median=${r.median.toFixed(3)} ms (min=${r.min.toFixed(3)}, max=${r.max.toFixed(3)})${note}`,
    );
  }
} finally {
  rmSync(temp, { recursive: true, force: true });
}
