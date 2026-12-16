import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, writeFileSync, rmSync, mkdirSync, copyFileSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { captureRun, makeRecord, writeRecords } from "./metrics.mjs";
import { artifactSections } from "./size.mjs";

// Sums the same shapes through dyn values, a union match, and monomorphized generic code (A14),
// plus pseudorandom type order (`dyn_random`, `union_random`) and >4 implementations (`dyn_many`) (PR53).
const args = process.argv.slice(2);
const usage = "Usage: node benchmarks/run-dyn.mjs [compiler] [--quick] [--metrics directory]";
const metricsIndex = args.indexOf("--metrics");
let metrics = null;
if (metricsIndex >= 0) {
  metrics = args[metricsIndex + 1];
  assert.ok(metrics && !metrics.startsWith("-"), usage);
  args.splice(metricsIndex, 2);
}
const quick = args.includes("--quick");
const positional = args.filter((argument) => argument !== "--quick");
assert.ok(
  positional.length <= 1
    && positional.every((argument) => !argument.startsWith("-"))
    && args.filter((argument) => argument === "--quick").length <= 1,
  usage,
);
const compiler = resolve(positional[0] ?? "target/release/tsuzuri");
const context = metrics ? captureRun(metrics, { compiler, mode: quick ? "quick" : "benchmark" }) : null;
const objdump = process.env.TSUZURI_OBJDUMP ?? "/opt/homebrew/opt/llvm@21/bin/llvm-objdump";
const root = mkdtempSync(join(tmpdir(), "tsuzuri-dyn-benchmark-"));
const names = ["dyn", "union", "generic", "dyn_random", "union_random", "dyn_many"];
function execute(program, commandArgs) {
  const result = spawnSync(program, commandArgs, { encoding: "utf8", timeout: 300_000, maxBuffer: 1 << 28 });
  assert.ifError(result.error);
  assert.equal(result.status, 0, `${program} ${commandArgs.join(" ")}\n${result.stdout}\n${result.stderr}`);
  return result.stdout;
}
try {
  const object = join(root, "all.o");
  execute(compiler, ["build", "benchmarks/dyn", "--emit", "object", "-O3", "-o", object]);
  // Code size: one object per version, each exporting only its own function.
  const source = readFileSync("benchmarks/dyn/Main.tz", "utf8");
  const bytes = {};
  const codeBytes = {};
  const objectBytes = {};
  for (const name of names) {
    const project = join(root, name);
    mkdirSync(project);
    copyFileSync("benchmarks/dyn/Shapes.tt", join(project, "Shapes.tt"));
    const only = names.filter((other) => other !== name)
      .reduce((text, other) => text.replace(`export def ${other}_total`, `def ${other}_total`), source);
    writeFileSync(join(project, "Main.tz"), only);
    const single = join(root, `${name}.o`);
    execute(compiler, ["build", project, "--emit", "object", "-O3", "-o", single]);
    bytes[name] = execute(objdump, ["-d", single]).length;
    codeBytes[name] = artifactSections(single, objdump).code;
    objectBytes[name] = statSync(single).size;
  }
  const host = join(root, "host.c");
  writeFileSync(host, `#define _POSIX_C_SOURCE 200809L
#include <assert.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <time.h>
extern int64_t tz_dyn_total(int64_t, int64_t);
extern int64_t tz_union_total(int64_t, int64_t);
extern int64_t tz_generic_total(int64_t, int64_t);
extern int64_t tz_dyn_random_total(int64_t, int64_t);
extern int64_t tz_union_random_total(int64_t, int64_t);
extern int64_t tz_dyn_many_total(int64_t, int64_t);
static double now(void) { struct timespec time; assert(clock_gettime(CLOCK_MONOTONIC, &time) == 0); return (double)time.tv_sec + (double)time.tv_nsec * 1e-9; }
int main(void) {
  const int64_t count = ${quick ? 300 : 3000}; const int64_t rounds = ${quick ? 10 : 2000};
  int64_t (*functions[])(int64_t, int64_t) = {
    tz_dyn_total, tz_union_total, tz_generic_total,
    tz_dyn_random_total, tz_union_random_total, tz_dyn_many_total
  };
  const char *names[] = {"dyn", "union", "generic", "dyn_random", "union_random", "dyn_many"};
  int64_t expected_ordered = functions[0](count, rounds);
  assert(functions[1](count, rounds) == expected_ordered);
  assert(functions[2](count, rounds) == expected_ordered);
  int64_t expected_random = functions[3](count, rounds);
  assert(functions[4](count, rounds) == expected_random);
  int64_t expected_many = functions[5](count, rounds);
  int64_t expected[6] = {
    expected_ordered, expected_ordered, expected_ordered,
    expected_random, expected_random, expected_many
  };
  double samples[6][9];
  for (int sample = 0; sample < 9; ++sample) for (int offset = 0; offset < 6; ++offset) {
    int implementation = (sample + offset) % 6; double start = now();
    assert(functions[implementation](count, rounds) == expected[implementation]);
    samples[implementation][sample] = (now() - start) * 1000.0;
  }
  for (int implementation = 0; implementation < 6; ++implementation) {
    double raw[9]; memcpy(raw, samples[implementation], sizeof(raw));
    for (int outer = 1; outer < 9; ++outer) for (int inner = outer; inner > 0 && samples[implementation][inner] < samples[implementation][inner - 1]; --inner) { double value = samples[implementation][inner]; samples[implementation][inner] = samples[implementation][inner - 1]; samples[implementation][inner - 1] = value; }
    printf("{\\"implementation\\":\\"%s\\",\\"milliseconds\\":%.6f,\\"min\\":%.6f,\\"max\\":%.6f,\\"count\\":%lld,\\"rounds\\":%lld,\\"checksum\\":%lld,\\"raw_ms\\":[",
      names[implementation], samples[implementation][4], samples[implementation][0], samples[implementation][8],
      (long long)count, (long long)rounds, (long long)expected[implementation]);
    for (int sample = 0; sample < 9; ++sample) printf("%s%.9f", sample ? "," : "", raw[sample]);
    puts("]}");
  }
  return 0;
}
`);
  const executable = join(root, "benchmark");
  execute(process.env.TSUZURI_CLANG ?? "clang", ["-O3", "-std=c11", "-fno-lto", host, object, "-lm", "-o", executable]);
  const results = execute(executable, []).trim().split("\n").map(JSON.parse);
  if (metrics) {
    const records = [];
    for (const row of results) {
      const base = {
        suite: "dyn",
        workload: row.implementation,
        size: row.count * row.rounds,
        language: "tsuzuri",
        variant: "default",
        opt: "O3",
      };
      records.push(makeRecord(context, { ...base, metric: "wall_time", samples: row.raw_ms }));
      records.push(makeRecord(context, { ...base, metric: "text_bytes", samples: [codeBytes[row.implementation]] }));
      records.push(makeRecord(context, { ...base, metric: "object_bytes", samples: [objectBytes[row.implementation]] }));
    }
    writeRecords(metrics, "dyn", records);
  }
  for (const { raw_ms, ...row } of results) {
    console.log(JSON.stringify({
      ...row,
      codeBytes: codeBytes[row.implementation],
      objectBytes: objectBytes[row.implementation],
      disassemblyBytes: bytes[row.implementation],
      quick,
    }));
  }
} finally { rmSync(root, { recursive: true, force: true }); }
