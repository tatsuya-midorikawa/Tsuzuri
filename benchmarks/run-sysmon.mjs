// Benchmarks of Windows sysmon periodic wait / blocking P handoff (W34) and timer thread wait (W41).
// Builds benchmarks/sysmon/handoff.c (and timers.c when present) against --runtime (default src/runtime)
// and optional --baseline-runtime with the same Clang flags, alternating execution order across samples.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { basename, dirname, join, resolve } from "node:path";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";
import { captureRun, makeRecord, summarize, writeRecords } from "./metrics.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const exeSuffix = process.platform === "win32" ? ".exe" : "";
const usage = [
  "Usage: node benchmarks/run-sysmon.mjs [compiler] [--quick] [--samples N]",
  "  [--runtime dir] [--baseline-runtime dir] [--variant name]",
  "  [--workload all|handoff|timers] [--metrics dir]",
].join(" ");

let quick = false;
let samplesOpt;
let workloadOpt = "all";
let variantOpt;
const options = {};
const positional = [];
const args = process.argv.slice(2);
for (let i = 0; i < args.length; i++) {
  const arg = args[i];
  if (arg === "--quick" && !quick) {
    quick = true;
  } else if (["--runtime", "--baseline-runtime", "--metrics", "--samples", "--workload", "--variant"].includes(arg)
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
workloadOpt = options["--workload"] ?? "all";
if (!["all", "handoff", "timers"].includes(workloadOpt)) throw new Error(usage);
samplesOpt = options["--samples"] === undefined ? (quick ? 1 : 9) : Number(options["--samples"]);
if (!Number.isInteger(samplesOpt) || samplesOpt < 1 || samplesOpt > 200) throw new Error(usage);
if (!quick && options["--metrics"] && samplesOpt < 9) {
  throw new Error("--metrics in benchmark mode requires --samples >= 9");
}
variantOpt = options["--variant"] ?? "after";
assert.match(variantOpt, /^[a-z0-9-]+$/, "invalid --variant");

const defaultRelease = join(root, `target/release/tsuzuri${exeSuffix}`);
const defaultDebug = join(root, `target/debug/tsuzuri${exeSuffix}`);
const compiler = resolve(
  positional[0] ?? (existsSync(defaultRelease) || options["--metrics"] ? defaultRelease : defaultDebug),
);
const runtimeDir = resolve(options["--runtime"] ?? join(root, "src/runtime"));
const baselineDir = options["--baseline-runtime"] ? resolve(options["--baseline-runtime"]) : null;
if (baselineDir && variantOpt === "before") {
  throw new Error("--variant cannot be 'before' when --baseline-runtime is set");
}
const metricsDir = options["--metrics"] ? resolve(options["--metrics"]) : null;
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
const windows = process.platform === "win32";
const mingwLike = windows && (clangVersion.includes("windows-gnu") || basename(clang).toLowerCase().startsWith("tsuzuri-clang"));
const platformFlags = windows
  ? (mingwLike
      ? ["-D_CRT_SECURE_NO_WARNINGS"]
      : [`--target=${process.arch === "arm64" ? "aarch64" : "x86_64"}-pc-windows-msvc`, "-fuse-ld=lld", "-D_CRT_SECURE_NO_WARNINGS"])
  : ["-pthread"];
const libraries = windows ? ["-lws2_32"] : ["-lm"];

const temporary = mkdtempSync(join(tmpdir(), "tsuzuri-sysmon-bench-"));

function buildHarness(sourceRel, includeDir, tag) {
  const out = join(temporary, `${tag}${exeSuffix}`);
  execChecked(clang, [
    "-std=c11",
    "-Wall",
    "-Wextra",
    "-Werror",
    "-O3",
    "-I",
    includeDir,
    ...platformFlags,
    join(root, sourceRel),
    ...libraries,
    "-o",
    out,
  ]);
  return out;
}

function parseJsonLines(stdout) {
  return stdout
    .trim()
    .split(/\r?\n/)
    .filter((line) => line.trim().length > 0)
    .map((line) => JSON.parse(line));
}

try {
  const context = metricsDir
    ? captureRun(metricsDir, { compiler, clang, mode: quick ? "quick" : "benchmark" })
    : null;
  const records = [];
  const summaryOut = {
    mode: quick ? "quick" : "benchmark",
    samples: samplesOpt,
    clang: clangVersion.trim().split(/\r?\n/)[0],
    handoff: {},
    timers: {},
  };

  const runHandoff = workloadOpt === "all" || workloadOpt === "handoff";
  const timersSource = "benchmarks/sysmon/timers.c";
  const hasTimers = existsSync(join(root, timersSource));
  if (workloadOpt === "timers" && !hasTimers) {
    throw new Error(`${timersSource} does not exist`);
  }
  const runTimers = (workloadOpt === "all" && hasTimers) || workloadOpt === "timers";

  const variants = baselineDir
    ? [
        { name: "before", dir: baselineDir },
        { name: variantOpt, dir: runtimeDir },
      ]
    : [{ name: variantOpt, dir: runtimeDir }];

  if (runHandoff) {
    const binaries = variants.map((v) => ({
      ...v,
      bin: buildHarness("benchmarks/sysmon/handoff.c", v.dir, `handoff-${v.name}`),
    }));
    const durations = [1, 2, 5, 10, 20];
    const callsFor = (ms) => (quick ? (ms === 5 ? 40 : 10) : 40);
    const buckets = new Map();
    for (const v of binaries) {
      buckets.set(v.name, {
        byDuration: new Map(durations.map((d) => [d, []])),
        cpuIdle: [],
      });
    }

    // Warm up once per binary before timed samples.
    if (!quick) {
      for (const v of binaries) {
        execChecked(v.bin, ["5", "4"], { TSUZURI_MAXPROCS: "1" });
      }
    }

    for (let s = 0; s < samplesOpt; s++) {
      const order = binaries.length === 2 && s % 2 === 1 ? [binaries[1], binaries[0]] : binaries;
      for (const v of order) {
        for (const d of durations) {
          const [row] = parseJsonLines(
            execChecked(v.bin, [String(d), String(callsFor(d))], { TSUZURI_MAXPROCS: "1" }),
          );
          buckets.get(v.name).byDuration.get(d).push(row);
        }
        if (!quick) {
          const [cpuRow] = parseJsonLines(
            execChecked(v.bin, ["cpu", "4"], { TSUZURI_MAXPROCS: "1" }),
          );
          buckets.get(v.name).cpuIdle.push(cpuRow);
        }
      }
    }

    for (const v of binaries) {
      const data = buckets.get(v.name);
      summaryOut.handoff[v.name] = {};
      for (const d of durations) {
        const rows = data.byDuration.get(d);
        const walls = rows.map((r) => r.wall_ms);
        const cpus = rows.map((r) => r.cpu_ms);
        const progressed = rows.map((r) => r.progressed);
        const steps = rows.map((r) => r.steps);
        const p50s = rows.filter((r) => r.lat_p50_ms >= 0).map((r) => r.lat_p50_ms);
        const p99s = rows.filter((r) => r.lat_p99_ms >= 0).map((r) => r.lat_p99_ms);
        const maxes = rows.filter((r) => r.lat_max_ms >= 0).map((r) => r.lat_max_ms);
        const hires = rows[0].hires;
        const calls = rows[0].calls;
        const progSummary = summarize(progressed);
        const wallSummary = summarize(walls);
        const cpuSummary = summarize(cpus);
        const detail = {
          calls,
          hires,
          progressed: progSummary,
          steps: summarize(steps),
          wall_ms: wallSummary,
          cpu_ms: cpuSummary,
          lat_p50_ms: p50s.length > 0 ? summarize(p50s) : null,
          lat_p99_ms: p99s.length > 0 ? summarize(p99s) : null,
          lat_max_ms: maxes.length > 0 ? summarize(maxes) : null,
        };
        summaryOut.handoff[v.name][`${d}ms`] = detail;
        const latText = detail.lat_p50_ms
          ? `p50=${detail.lat_p50_ms.median.toFixed(2)}ms p99=${detail.lat_p99_ms.median.toFixed(2)}ms max=${detail.lat_max_ms.median.toFixed(2)}ms`
          : "lat=n/a";
        console.log(
          `[handoff ${v.name}] ${d}ms: progressed=${progSummary.median}/${calls} (min=${progSummary.min}, max=${progSummary.max}) ` +
          `steps_med=${detail.steps.median} ${latText} wall_med=${wallSummary.median.toFixed(2)}ms hires=${hires}`,
        );
        if (context) {
          records.push(
            makeRecord(context, {
              suite: "sysmon",
              workload: `handoff-${d}ms`,
              size: calls,
              language: "c",
              variant: v.name,
              target: "native",
              opt: "O3",
              metric: "wall_time",
              samples: walls,
            }),
            makeRecord(context, {
              suite: "sysmon",
              workload: `handoff-${d}ms`,
              size: calls,
              language: "c",
              variant: v.name,
              target: "native",
              opt: "O3",
              metric: "cpu_time",
              samples: cpus,
            }),
          );
        }
      }
      if (data.cpuIdle.length > 0) {
        const walls = data.cpuIdle.map((r) => r.wall_ms);
        const cpus = data.cpuIdle.map((r) => r.cpu_ms);
        const cpuSummary = summarize(cpus);
        const wallSummary = summarize(walls);
        summaryOut.handoff[v.name].sysmon_cpu = {
          cycles: data.cpuIdle[0].cycles,
          hires: data.cpuIdle[0].hires,
          wall_ms: wallSummary,
          cpu_ms: cpuSummary,
        };
        console.log(
          `[handoff ${v.name}] sysmon-cpu (4x250ms): cpu_med=${cpuSummary.median.toFixed(3)}ms ` +
          `(min=${cpuSummary.min.toFixed(3)}, max=${cpuSummary.max.toFixed(3)}) wall_med=${wallSummary.median.toFixed(1)}ms`,
        );
        if (context) {
          records.push(
            makeRecord(context, {
              suite: "sysmon",
              workload: "sysmon-cpu",
              size: 4,
              language: "c",
              variant: v.name,
              target: "native",
              opt: "O3",
              metric: "wall_time",
              samples: walls,
            }),
            makeRecord(context, {
              suite: "sysmon",
              workload: "sysmon-cpu",
              size: 4,
              language: "c",
              variant: v.name,
              target: "native",
              opt: "O3",
              metric: "cpu_time",
              samples: cpus,
            }),
          );
        }
      }
    }
  }

  if (runTimers) {
    const binaries = variants.map((v) => ({
      ...v,
      bin: buildHarness(timersSource, v.dir, `timers-${v.name}`),
    }));
    const buckets = new Map(binaries.map((v) => [v.name, { suite: [], tickerCpu: [] }]));
    const reps = quick ? "10" : "50";

    if (!quick) {
      for (const v of binaries) {
        execChecked(v.bin, ["suite", "5"], { TSUZURI_MAXPROCS: "2" });
      }
    }

    for (let s = 0; s < samplesOpt; s++) {
      const order = binaries.length === 2 && s % 2 === 1 ? [binaries[1], binaries[0]] : binaries;
      for (const v of order) {
        const rows = parseJsonLines(
          execChecked(v.bin, ["suite", reps], { TSUZURI_MAXPROCS: "2" }),
        );
        buckets.get(v.name).suite.push(rows);
        if (!quick) {
          const [cpuRow] = parseJsonLines(
            execChecked(v.bin, ["ticker-cpu", "2000"], { TSUZURI_MAXPROCS: "2" }),
          );
          buckets.get(v.name).tickerCpu.push(cpuRow);
        }
      }
    }

    for (const v of binaries) {
      const sampleSuites = buckets.get(v.name).suite;
      const byName = new Map();
      for (const rows of sampleSuites) {
        for (const row of rows) {
          if (!byName.has(row.workload)) byName.set(row.workload, []);
          byName.get(row.workload).push(row);
        }
      }
      summaryOut.timers[v.name] = {};
      for (const [workload, rows] of byName.entries()) {
        const means = rows.map((r) => r.mean_ms);
        const p50s = rows.map((r) => r.p50_ms);
        const mins = rows.map((r) => r.min_ms);
        const maxes = rows.map((r) => r.max_ms);
        const walls = rows.map((r) => r.wall_ms);
        const cpus = rows.map((r) => r.cpu_ms);
        const early = rows.reduce((acc, r) => acc + r.early, 0);
        const hires = rows[0].hires;
        const count = rows[0].count;
        const meanSummary = summarize(means);
        const p50Summary = summarize(p50s);
        summaryOut.timers[v.name][workload] = {
          count,
          hires,
          early_total: early,
          mean_ms: meanSummary,
          p50_ms: p50Summary,
          min_ms: summarize(mins),
          max_ms: summarize(maxes),
          wall_ms: summarize(walls),
          cpu_ms: summarize(cpus),
        };
        console.log(
          `[timers ${v.name}] ${workload} (n=${count}): mean_med=${meanSummary.median.toFixed(3)}ms ` +
          `p50_med=${p50Summary.median.toFixed(3)}ms min=${Math.min(...mins).toFixed(3)}ms ` +
          `max=${Math.max(...maxes).toFixed(3)}ms early=${early} hires=${hires}`,
        );
        if (context) {
          records.push(
            makeRecord(context, {
              suite: "sysmon",
              workload,
              size: count,
              language: "c",
              variant: v.name,
              target: "native",
              opt: "O3",
              metric: "wall_time",
              samples: walls,
            }),
            makeRecord(context, {
              suite: "sysmon",
              workload,
              size: count,
              language: "c",
              variant: v.name,
              target: "native",
              opt: "O3",
              metric: "cpu_time",
              samples: cpus,
            }),
          );
        }
      }
      const cpuRows = buckets.get(v.name).tickerCpu;
      if (cpuRows.length > 0) {
        const walls = cpuRows.map((r) => r.wall_ms);
        const cpus = cpuRows.map((r) => r.cpu_ms);
        const ticks = cpuRows.map((r) => r.ticks);
        const cpuSummary = summarize(cpus);
        const wallSummary = summarize(walls);
        const tickSummary = summarize(ticks);
        summaryOut.timers[v.name].ticker_cpu = {
          duration_ms: cpuRows[0].duration_ms,
          hires: cpuRows[0].hires,
          ticks: tickSummary,
          wall_ms: wallSummary,
          cpu_ms: cpuSummary,
        };
        console.log(
          `[timers ${v.name}] ticker-cpu (2000ms, 1ms ticker): ticks_med=${tickSummary.median} ` +
          `cpu_med=${cpuSummary.median.toFixed(3)}ms (min=${cpuSummary.min.toFixed(3)}, max=${cpuSummary.max.toFixed(3)}) ` +
          `wall_med=${wallSummary.median.toFixed(1)}ms`,
        );
        if (context) {
          records.push(
            makeRecord(context, {
              suite: "sysmon",
              workload: "ticker-cpu",
              size: 2000,
              language: "c",
              variant: v.name,
              target: "native",
              opt: "O3",
              metric: "wall_time",
              samples: walls,
            }),
            makeRecord(context, {
              suite: "sysmon",
              workload: "ticker-cpu",
              size: 2000,
              language: "c",
              variant: v.name,
              target: "native",
              opt: "O3",
              metric: "cpu_time",
              samples: cpus,
            }),
          );
        }
      }
    }
  }

  if (metricsDir) {
    mkdirSync(metricsDir, { recursive: true });
    writeRecords(metricsDir, "sysmon", records);
    writeFileSync(join(metricsDir, "summary.json"), JSON.stringify(summaryOut, null, 2) + "\n");
  }
} finally {
  rmSync(temporary, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
}
