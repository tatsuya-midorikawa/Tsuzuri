// Benchmarks of callback P-reclaim overhead and latency (W29).
// Builds both the direct C runtime harness (`benchmarks/callbacks/latency.c`) and the Tsuzuri
// generated-wrapper program (`benchmarks/callbacks/Main.tz` + `host.c`), alternating execution order
// across samples when comparing `--baseline` / `--baseline-runtime` against current.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { basename, dirname, join, resolve } from "node:path";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";
import { captureRun, makeRecord, summarize, writeRecords } from "./metrics.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const exeSuffix = process.platform === "win32" ? ".exe" : "";
const windows = process.platform === "win32";
const usage = [
  "Usage: node benchmarks/run-callbacks.mjs [compiler] [--quick] [--samples N]",
  "  [--baseline compiler] [--runtime dir] [--baseline-runtime dir]",
  "  [--variant name] [--metrics dir] [--json file]",
].join(" ");

let quick = false;
const options = {};
const positional = [];
const args = process.argv.slice(2);
for (let i = 0; i < args.length; i++) {
  const arg = args[i];
  if (arg === "--quick" && !quick) {
    quick = true;
  } else if (["--baseline", "--runtime", "--baseline-runtime", "--metrics", "--samples", "--variant", "--json"].includes(arg)
    && options[arg] === undefined) {
    const val = args[++i];
    if (val === undefined || val.startsWith("--")) throw new Error(usage);
    options[arg] = val;
  } else if (!arg.startsWith("-")) {
    positional.push(arg);
  } else {
    throw new Error(usage);
  }
}
if (positional.length > 1) throw new Error(usage);
const samplesOpt = options["--samples"] === undefined ? (quick ? 1 : 9) : Number(options["--samples"]);
if (!Number.isInteger(samplesOpt) || samplesOpt < 1 || samplesOpt > 200) throw new Error(usage);
if (!quick && options["--metrics"] && samplesOpt < 9) {
  throw new Error("--metrics in benchmark mode requires --samples >= 9");
}
const variantOpt = options["--variant"] ?? "after";
assert.match(variantOpt, /^[a-z0-9-]+$/, "invalid --variant");

const defaultRelease = join(root, `target/release/tsuzuri${exeSuffix}`);
const defaultDebug = join(root, `target/debug/tsuzuri${exeSuffix}`);
const compiler = resolve(
  positional[0] ?? (existsSync(defaultRelease) || options["--metrics"] ? defaultRelease : defaultDebug),
);
if (!existsSync(compiler)) {
  throw new Error(`compiler binary not found: ${compiler}`);
}
const baselineCompiler = options["--baseline"] ? resolve(options["--baseline"]) : null;
if (baselineCompiler && !existsSync(baselineCompiler)) {
  throw new Error(`baseline compiler binary not found: ${baselineCompiler}`);
}
const runtimeDir = resolve(options["--runtime"] ?? join(root, "src/runtime"));
if (!existsSync(join(runtimeDir, "tzroutine.c"))) {
  throw new Error(`runtime directory missing tzroutine.c: ${runtimeDir}`);
}
let baselineRuntimeDir = null;
if (options["--baseline-runtime"]) {
  baselineRuntimeDir = resolve(options["--baseline-runtime"]);
  if (!existsSync(join(baselineRuntimeDir, "tzroutine.c"))) {
    throw new Error(`baseline runtime directory missing tzroutine.c: ${baselineRuntimeDir}`);
  }
} else if (baselineCompiler) {
  const inferred = resolve(dirname(baselineCompiler), "runtime-before");
  if (existsSync(join(inferred, "tzroutine.c"))) {
    baselineRuntimeDir = inferred;
  }
}
if ((baselineCompiler || options["--baseline-runtime"]) && variantOpt === "before") {
  throw new Error("--variant cannot be 'before' when --baseline or --baseline-runtime is set");
}
const metricsDir = options["--metrics"] ? resolve(options["--metrics"]) : null;
const jsonOut = options["--json"]
  ? resolve(options["--json"])
  : metricsDir
    ? join(metricsDir, "latency-summary.json")
    : null;
const clang = process.env.TSUZURI_CLANG ?? "clang";

function execChecked(program, argv, env = {}) {
  const res = spawnSync(program, argv, {
    cwd: root,
    encoding: "utf8",
    timeout: 300_000,
    maxBuffer: 16 * 1024 * 1024,
    env: { ...process.env, ...env },
  });
  if (res.error) throw res.error;
  assert.equal(
    res.status,
    0,
    `${program} ${argv.join(" ")}\nstdout:\n${res.stdout}\nstderr:\n${res.stderr}`,
  );
  return res.stdout;
}

const clangVersion = execChecked(clang, ["--version"]);
const mingwLike = windows && (clangVersion.includes("windows-gnu") || basename(clang).toLowerCase().startsWith("tsuzuri-clang"));
const platformFlags = windows
  ? (mingwLike
      ? ["-D_CRT_SECURE_NO_WARNINGS"]
      : [`--target=${process.arch === "arm64" ? "aarch64" : "x86_64"}-pc-windows-msvc`, "-fuse-ld=lld", "-D_CRT_SECURE_NO_WARNINGS"])
  : ["-pthread"];
const cLibraries = windows ? ["-lws2_32", "-luser32"] : ["-lm"];
const tzLinkFlags = windows ? ["-l", "user32"] : [];

const workloads = [
  { name: "main", calls: quick ? 1000 : 100000, procs: "2" },
  { name: "locked-fast", calls: quick ? 1000 : 100000, procs: "2" },
  { name: "locked-idle", calls: quick ? 6 : 30, procs: "2" },
  { name: "locked-busy", calls: quick ? 6 : 30, procs: "2" },
  ...(windows ? [{ name: "modal", calls: quick ? 6 : 30, procs: "2" }] : []),
];

const temporary = mkdtempSync(join(tmpdir(), "tsuzuri-callbacks-bench-"));

function buildCHarness(incDir, tag) {
  const out = join(temporary, `cb-c-${tag}${exeSuffix}`);
  execChecked(clang, [
    "-std=c11",
    "-Wall",
    "-Wextra",
    "-Werror",
    "-O3",
    "-I",
    incDir,
    ...platformFlags,
    join(root, "benchmarks/callbacks/latency.c"),
    ...cLibraries,
    "-o",
    out,
  ]);
  return out;
}

function buildTzHarness(compBin, tag) {
  const hostObj = join(temporary, `cb-host-${tag}.${windows ? "obj" : "o"}`);
  execChecked(clang, [
    "-std=c11",
    "-Wall",
    "-Wextra",
    "-Werror",
    "-c",
    "-O3",
    ...platformFlags,
    join(root, "benchmarks/callbacks/host.c"),
    "-o",
    hostObj,
  ]);
  const out = join(temporary, `cb-tz-${tag}${exeSuffix}`);
  execChecked(compBin, [
    "build",
    join(root, "benchmarks/callbacks"),
    "-O3",
    "--no-cache",
    "--link",
    hostObj,
    ...tzLinkFlags,
    "-o",
    out,
  ]);
  return out;
}

function fileSha256(filePath) {
  return createHash("sha256").update(readFileSync(filePath)).digest("hex");
}

try {
  const mode = quick ? "quick" : "benchmark";
  const baseContext = metricsDir
    ? captureRun(metricsDir, { compiler, clang, mode })
    : null;
  const variantContext = (compBin) => {
    if (!baseContext) return null;
    if (!compBin || compBin === compiler) return baseContext;
    return {
      ...baseContext,
      host: {
        ...baseContext.host,
        tsuzuri_sha256: fileSha256(compBin),
      },
    };
  };
  const variants = [];
  if (baselineCompiler || baselineRuntimeDir) {
    variants.push({
      name: "before",
      compiler: baselineCompiler,
      runtimeDir: baselineRuntimeDir,
      context: variantContext(baselineCompiler),
      cBin: baselineRuntimeDir ? buildCHarness(baselineRuntimeDir, "before") : null,
      tzBin: baselineCompiler ? buildTzHarness(baselineCompiler, "before") : null,
    });
  }
  variants.push({
    name: variantOpt,
    compiler,
    runtimeDir,
    context: baseContext,
    cBin: buildCHarness(runtimeDir, variantOpt),
    tzBin: buildTzHarness(compiler, variantOpt),
  });

  // Warm up before timed samples.
  if (!quick) {
    for (const v of variants) {
      if (v.cBin) execChecked(v.cBin, ["locked-busy", "4"], { TSUZURI_MAXPROCS: "2" });
      if (v.tzBin) execChecked(v.tzBin, ["locked-busy", "4"], { TSUZURI_MAXPROCS: "2" });
    }
  }

  const buckets = new Map();
  for (const v of variants) {
    buckets.set(v.name, {
      c: new Map(workloads.map((w) => [w.name, []])),
      tsuzuri: new Map(workloads.map((w) => [w.name, []])),
    });
  }

  for (let s = 0; s < samplesOpt; s++) {
    const order = variants.length === 2 && s % 2 === 1 ? [variants[1], variants[0]] : variants;
    for (const v of order) {
      for (const w of workloads) {
        if (v.cBin) {
          const line = execChecked(v.cBin, [w.name, String(w.calls)], { TSUZURI_MAXPROCS: w.procs }).trim();
          const row = JSON.parse(line);
          assert.equal(row.invoked, w.calls, `C ${v.name} ${w.name}: invoked ${row.invoked} !== ${w.calls}`);
          buckets.get(v.name).c.get(w.name).push(row);
        }
        if (v.tzBin) {
          const line = execChecked(v.tzBin, [w.name, String(w.calls)], { TSUZURI_MAXPROCS: w.procs }).trim();
          const row = JSON.parse(line);
          assert.equal(row.invoked, w.calls, `Tsuzuri ${v.name} ${w.name}: invoked ${row.invoked} !== ${w.calls}`);
          buckets.get(v.name).tsuzuri.get(w.name).push(row);
        }
      }
    }
  }

  const records = [];
  const summaryOut = {
    mode: quick ? "quick" : "benchmark",
    samples: samplesOpt,
    clang: clangVersion.trim().split(/\r?\n/)[0],
    variants: {},
  };

  for (const v of variants) {
    const tzroutinePath = v.runtimeDir ? join(v.runtimeDir, "tzroutine.c") : null;
    summaryOut.variants[v.name] = {
      compiler: v.compiler ? { path: v.compiler, sha256: fileSha256(v.compiler) } : null,
      runtime: v.runtimeDir
        ? {
            dir: v.runtimeDir,
            tzroutine_sha256: tzroutinePath && existsSync(tzroutinePath) ? fileSha256(tzroutinePath) : null,
          }
        : null,
      c: {},
      tsuzuri: {},
    };
    for (const lang of ["c", "tsuzuri"]) {
      const langMap = buckets.get(v.name)[lang];
      for (const w of workloads) {
        const rows = langMap.get(w.name);
        if (rows.length === 0) continue;
        const walls = rows.map((r) => r.wall_ms);
        const p50s = rows.filter((r) => r.lat_p50_ms >= 0).map((r) => r.lat_p50_ms);
        const p99s = rows.filter((r) => r.lat_p99_ms >= 0).map((r) => r.lat_p99_ms);
        const maxes = rows.filter((r) => r.lat_max_ms >= 0).map((r) => r.lat_max_ms);
        const waitMs = rows.filter((r) => r.wait_ms >= 0).map((r) => r.wait_ms);
        const detail = {
          calls: w.calls,
          wall_ms: summarize(walls),
          lat_p50_ms: p50s.length > 0 ? summarize(p50s) : null,
          lat_p99_ms: p99s.length > 0 ? summarize(p99s) : null,
          lat_max_ms: maxes.length > 0 ? summarize(maxes) : null,
          stats: rows[0].fast >= 0
            ? {
                fast: rows[0].fast,
                idle: rows[0].idle,
                wait: rows[0].wait,
                wait_ms: waitMs.length > 0 ? summarize(waitMs) : null,
                hires: rows[0].hires,
              }
            : null,
        };
        summaryOut.variants[v.name][lang][w.name] = detail;
        const latStr = detail.lat_p50_ms
          ? ` p50=${detail.lat_p50_ms.median.toFixed(3)}ms p99=${detail.lat_p99_ms.median.toFixed(3)}ms max=${detail.lat_max_ms.median.toFixed(3)}ms`
          : "";
        const statsStr = detail.stats
          ? ` [fast=${detail.stats.fast} idle=${detail.stats.idle} wait=${detail.stats.wait} wait_med=${detail.stats.wait_ms?.median.toFixed(2) ?? "n/a"}ms]`
          : "";
        console.log(
          `[${v.name} ${lang} ${w.name}] wall_med=${detail.wall_ms.median.toFixed(3)}ms ` +
          `(min=${detail.wall_ms.min.toFixed(3)}, max=${detail.wall_ms.max.toFixed(3)})${latStr}${statsStr}`,
        );
        if (v.context) {
          records.push(
            makeRecord(v.context, {
              suite: "callbacks",
              workload: w.name,
              size: w.calls,
              language: lang,
              variant: v.name,
              target: "native",
              opt: "O3",
              metric: "wall_time",
              samples: walls,
            }),
          );
        }
      }
    }
  }

  if (metricsDir && records.length > 0) {
    mkdirSync(metricsDir, { recursive: true });
    writeRecords(metricsDir, "callbacks", records);
  }
  if (jsonOut) {
    mkdirSync(dirname(jsonOut), { recursive: true });
    writeFileSync(jsonOut, `${JSON.stringify(summaryOut, null, 2)}\n`);
  }
} finally {
  rmSync(temporary, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
}
