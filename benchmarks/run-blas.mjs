// NC12: the explicit backends against the portable implementation and against C.
//
// usage: node benchmarks/run-blas.mjs [compiler] [--runs N] [--metrics directory] [--framework NAME | --library NAME]
//
// 1. benchmarks/blas/Main.tz: `Blas.matmul` against `Linalg.matmul` and `Lapack.solve` against `Linalg.solve`, on
//    square f64 matrices, in one program.
// 2. benchmarks/blas/native.c: the same calls of the library written in C (a zeroed result and cblas_dgemm; the
//    column-major copies and dgesv_), built with clang -O3. It shows what the Tsuzuri wrappers add to a call.
//
// The library is `--framework NAME` (the default on macOS is Accelerate) or `--library NAME` (for example openblas);
// elsewhere one of them must be given. Both programs link the same one. The two programs take turns: one run of the
// Tsuzuri program, then one of the C program, N times (default 3; at least 3 with --metrics) after one turn of each
// that is not counted, so a change of the load of the machine reaches both. Every round of a run after its first is a
// sample. Every sample is kept: a line shows the fastest, the median and the slowest, and --metrics writes them as
// schema-1 records (`blas.jsonl` in the directory, read by `node benchmarks/metrics.mjs report`). The variant of a
// record that depends on the library carries its name (`blas-accelerate`, `c-openblas`), so that the records of two
// libraries are never compared as one. The library chooses its own number of threads; the script does not set it.
import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { spawnSync } from "node:child_process";
import { captureRun, makeRecord, median, writeRecords } from "./metrics.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const usage = "Usage: node benchmarks/run-blas.mjs [compiler] [--runs N] [--metrics directory] [--framework NAME | --library NAME]";
const args = process.argv.slice(2);
const valued = (flag) => {
  const index = args.indexOf(flag);
  if (index < 0) return null;
  const value = args[index + 1];
  assert.ok(value !== undefined && !value.startsWith("-") && args.indexOf(flag, index + 1) < 0, usage);
  args.splice(index, 2);
  return value;
};
const metrics = valued("--metrics");
const requested = valued("--runs");
const framework = valued("--framework") ?? (process.platform === "darwin" && !args.includes("--library") ? "Accelerate" : null);
const library = valued("--library");
assert.ok(args.length <= 1 && args.every((arg) => !arg.startsWith("-")), usage);
assert.ok((framework === null) !== (library === null), `name the BLAS and LAPACK library with --framework NAME or --library NAME\n${usage}`);
const compiler = resolve(args[0] ?? join(root, "target/release/tsuzuri"));
const runs = requested === null ? 3 : Number(requested);
assert.ok(Number.isSafeInteger(runs) && runs >= (metrics ? 3 : 1), metrics ? "--metrics needs at least 3 runs" : usage);
const context = metrics ? captureRun(metrics, { compiler, mode: "benchmark" }) : null;
const records = [];
const clang = process.env.TSUZURI_CLANG ?? "clang";

function execute(program, programArgs) {
  const result = spawnSync(program, programArgs, { cwd: root, encoding: "utf8", maxBuffer: 16 * 1024 * 1024 });
  if (result.error) throw result.error;
  assert.equal(result.status, 0, `${program} ${programArgs.join(" ")}\n${result.stdout}\n${result.stderr}`);
  return result.stdout;
}

// The samples of every line of one run of `program`:
// "<work> n=<size>: <variant> <time> ns, ..." gives one sample for each variant of the line.
function measure(program, samples, gaps) {
  for (const line of execute(program, []).split("\n")) {
    const head = /^(matmul|solve) n=(\d+): (.*)$/.exec(line);
    if (!head) continue;
    assert.ok(!head[3].includes("failed"), line);
    for (const part of head[3].split(", ")) {
      const timed = /^(\w+) (\d+) ns$/.exec(part);
      const gap = /^gap (\S+)$/.exec(part);
      const key = `${head[1]} n=${head[2]}`;
      if (timed) {
        const variant = `${key} ${timed[1]}`;
        if (!samples.has(variant)) samples.set(variant, []);
        samples.get(variant).push(Number(timed[2]));
      } else if (gap) {
        gaps.set(key, Math.max(gaps.get(key) ?? 0, Number(gap[1])));
      }
    }
  }
}

const temporary = mkdtempSync(join(tmpdir(), "tsuzuri-blas-bench-"));
try {
  const tsuzuriProgram = join(temporary, "blas");
  execute(compiler, ["build", join(root, "benchmarks/blas"), "-O3", ...(framework ? ["--framework", framework] : ["-l", library]), "-o", tsuzuriProgram]);
  const nativeProgram = join(temporary, "native");
  execute(clang, ["-O3", join(root, "benchmarks/blas/native.c"), ...(framework ? ["-framework", framework] : [`-l${library}`, "-lm"]), "-o", nativeProgram]);
  const samples = new Map(), gaps = new Map();
  // The two programs take turns, so a change of the load of the machine reaches both. The first turn of
  // each is not counted.
  for (let run = -1; run < runs; run++) {
    const kept = run < 0 ? [new Map(), new Map()] : [samples, gaps];
    measure(tsuzuriProgram, ...kept);
    measure(nativeProgram, ...kept);
  }
  // What the library decides is recorded under its name; the portable `linalg` is the same with any library.
  // A variant is lowercase letters, digits and hyphens (benchmarks/metrics.mjs).
  const libraryName = (framework ?? library).toLowerCase().replace(/[^a-z0-9]+/g, "-");
  const recorded = (variant) => (variant === "linalg" ? variant : `${variant}-${libraryName}`);
  const show = (nanoseconds) => (nanoseconds >= 1e6 ? `${(nanoseconds / 1e6).toFixed(2)} ms` : `${(nanoseconds / 1e3).toFixed(1)} us`);
  for (const [key, values] of samples) {
    const sorted = [...values].sort((left, right) => left - right);
    const [, work, size, variant] = /^(\w+) n=(\d+) (\w+)$/.exec(key);
    const n = Number(size);
    // 2 n^3 floating-point operations for a product; a solve is not reduced to one number.
    const rate = work === "matmul" ? `, ${((2 * n ** 3) / median(values)).toFixed(2)} GFLOP/s by the median` : "";
    console.log(`${work} n=${size} ${variant}: ${show(sorted[0])} (median ${show(median(values))}, max ${show(sorted.at(-1))}, ${values.length} samples${rate})`);
    if (context) {
      records.push(makeRecord(context, { suite: "blas", workload: `${work}-${size}`, size: n * n, language: variant === "c" ? "c" : "tsuzuri",
        variant: recorded(variant), opt: "O3", metric: "wall_time", samples: values.map((value) => value / 1e6) }));
    }
  }
  for (const [key, gap] of gaps) console.log(`${key}: the largest difference between the backend and Linalg is ${gap}`);
  console.log(`library: ${framework ? `framework ${framework}` : `lib${library}`}`);
  if (metrics) console.log(`metrics: ${writeRecords(metrics, "blas", records)}`);
} finally {
  rmSync(temporary, { recursive: true, force: true });
}
