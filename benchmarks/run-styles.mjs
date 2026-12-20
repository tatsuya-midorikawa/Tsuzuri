// PX08: paired imperative and functional formulations of the same computation.
// For each group in benchmarks/styles/cases.mjs, measures MODE 0 (setup only), the imperative reference, and every
// functional formulation, recording retired instructions minus MODE 0, peak RSS, and (at -O3 with free_probe.c)
// non-null free calls per repetition. Non-completing formulations (such as stack overflow traps) are recorded as
// results rather than runner failures; a failing reference or a mismatched checksum fails the run. No speed threshold.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { loadavg, platform, tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { budgetKernels, budgetSource, GROUPS, groupSizes } from "./styles/cases.mjs";
import {
  buildFreeProbe, captureRun, countFrees, counterProblem, makeRecord, measureRun, median, writeRecords,
} from "./metrics.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const exeSuffix = platform() === "win32" ? ".exe" : "";
const usage = "Usage: node benchmarks/run-styles.mjs [compiler] [--quick] [--samples N] [--only GROUP,...] [--opt O3|O0|both] [--no-frees] [--metrics DIR] [--json FILE]";
const GROUP_NAMES = GROUPS.map((entry) => entry.group);
const RUN_TIMEOUT_MS = 120_000;

export function parseArguments(args) {
  const options = {
    compiler: join(root, `target/release/tsuzuri${exeSuffix}`),
    quick: false,
    samples: 9,
    only: [],
    opt: ["O3", "O0"],
    noFrees: false,
    metrics: null,
    json: null,
  };
  let positional = false;
  let samplesGiven = false;
  const value = (index, flag) => {
    if (index + 1 >= args.length || args[index + 1].startsWith("--")) {
      throw new Error(`missing value for ${flag}\n${usage}`);
    }
    return args[index + 1];
  };
  for (let index = 0; index < args.length; ++index) {
    const flag = args[index];
    if (!flag.startsWith("--")) {
      if (positional) throw new Error(`unexpected positional argument: ${flag}\n${usage}`);
      options.compiler = resolve(flag);
      positional = true;
    } else if (flag === "--quick") {
      options.quick = true;
    } else if (flag === "--no-frees") {
      options.noFrees = true;
    } else if (flag === "--metrics") {
      options.metrics = resolve(value(index++, flag));
    } else if (flag === "--json") {
      options.json = resolve(value(index++, flag));
    } else if (flag === "--samples") {
      const text = value(index++, flag);
      if (!/^[1-9]\d{0,2}$/.test(text)) throw new Error(`invalid --samples: ${text}\n${usage}`);
      options.samples = Number(text);
      samplesGiven = true;
    } else if (flag === "--only") {
      options.only = value(index++, flag).split(",").filter(Boolean);
      if (options.only.length === 0) throw new Error(`empty --only\n${usage}`);
      for (const name of options.only) {
        if (!GROUP_NAMES.includes(name)) throw new Error(`unknown group: ${name}\n${usage}`);
      }
    } else if (flag === "--opt") {
      const chosen = value(index++, flag);
      if (chosen === "both") options.opt = ["O3", "O0"];
      else if (chosen === "O3" || chosen === "O0") options.opt = [chosen];
      else throw new Error(`invalid --opt: ${chosen}\n${usage}`);
    } else {
      throw new Error(`unknown flag: ${flag}\n${usage}`);
    }
  }
  if (options.quick && !samplesGiven) options.samples = 1;
  if (!options.quick && options.samples < 9 && options.metrics) {
    throw new Error(`--metrics records need at least 9 samples unless --quick\n${usage}`);
  }
  return options;
}

export function classifyRun({ status, signal, timedOut, stderr }) {
  if (timedOut) return { completed: false, reason: "timeout" };
  if (status === 0) return { completed: true };
  const firstLine = (stderr ?? "").split(/\r?\n/).map((line) => line.trim()).find(Boolean);
  return { completed: false, reason: firstLine ?? signal ?? `exit ${status}` };
}

function execute(command, args, { env = process.env } = {}) {
  const child = spawnSync(command, args, {
    cwd: root, env, encoding: "utf8", timeout: 600_000, maxBuffer: 64 * 1024 * 1024,
  });
  if (child.error) throw new Error(`${command} ${args.join(" ")}: ${child.error.message}`);
  if (child.status !== 0) {
    throw new Error(`${command} ${args.join(" ")} exited with ${child.status ?? child.signal}:\n${child.stdout}${child.stderr}`);
  }
  return child;
}

function kernelArgs(program, mode, size) {
  return program === "list-scaling"
    ? [String(mode), String(size.n)]
    : [String(mode), String(size.n), String(size.reps)];
}

function sha256(file) {
  return createHash("sha256").update(readFileSync(file)).digest("hex");
}

function spread(values) {
  let min = values[0];
  let max = values[0];
  for (const value of values) {
    min = Math.min(min, value);
    max = Math.max(max, value);
  }
  return max - min;
}

function runVariant(executable, program, mode, size, samples, { system, setupMedian, counted, expectedStdout, label }) {
  const args = kernelArgs(program, mode, size);
  const instSamples = [];
  const rssSamples = [];
  let checksum = null;
  for (let sample = 0; sample < samples; ++sample) {
    const measured = measureRun(executable, args, { timeoutMs: RUN_TIMEOUT_MS, system });
    const verdict = classifyRun(measured);
    if (!verdict.completed) {
      return {
        completed: false,
        reason: verdict.reason,
        exit: measured.status,
        signal: measured.signal,
      };
    }
    const output = measured.stdout.trim();
    if (expectedStdout !== null && output !== expectedStdout) {
      throw new Error(`${label} mismatch (program=${program}, mode=${mode}, args=${args.join(" ")}): got ${JSON.stringify(output)}, expected ${JSON.stringify(expectedStdout)}`);
    }
    if (checksum === null) checksum = output;
    else if (output !== checksum) {
      throw new Error(`${label} output changed between samples (program=${program}, mode=${mode}, args=${args.join(" ")}): got ${JSON.stringify(output)}, expected ${JSON.stringify(checksum)}`);
    }
    if (counted) {
      if (measured.instructions === null) {
        throw new Error(`${label} returned no instruction count (program=${program}, mode=${mode}, args=${args.join(" ")})`);
      }
      instSamples.push(Math.max(0, Math.round(measured.instructions - setupMedian)));
    }
    if (measured.peak_rss_bytes !== null) rssSamples.push(measured.peak_rss_bytes);
  }
  return { completed: true, checksum, instSamples, rssSamples };
}

function printSummaryTable(summary, system) {
  const byKey = new Map();
  const order = [];
  for (const group of summary.groups) {
    const groupLabel = group.program === "list-scaling" ? `${group.group} (N=${group.n})` : group.group;
    for (const entry of group.formulations) {
      const key = `${groupLabel}\0${entry.variant}`;
      if (!byKey.has(key)) {
        byKey.set(key, {
          groupLabel,
          variant: entry.variant,
          isRef: entry.variant === group.reference,
          measures: entry.measures,
          o3: null,
          o0: null,
        });
        order.push(key);
      }
      byKey.get(key)[group.opt === "O3" ? "o3" : "o0"] = entry;
    }
  }
  const formatRatio = (entry) => {
    if (!entry) return "-";
    if (entry.status !== "ok") return `完走しない（${entry.status}）`;
    if (entry.below_noise) return "ノイズ以下";
    if (entry.ratio === undefined) return "-";
    return entry.ratio.toFixed(2);
  };
  const headings = ["グループ", "変種", "測る対象", "-O3 命令/要素", "-O3 比", "最大 RSS (MiB)", "解放/反復", "-O0 比"];
  const align = ["---", "---", "---", "---:", "---:", "---:", "---:", "---:"];
  const rows = order.map((key) => {
    const row = byKey.get(key);
    const target = row.isRef ? "基準" : row.measures.length ? row.measures.join("・") : "対照";
    const o3 = row.o3;
    const perVisit = o3?.instructions_per_visit !== undefined ? o3.instructions_per_visit.toFixed(2) : "-";
    const rss = o3?.peak_rss_bytes !== undefined
      ? (o3.peak_rss_bytes / 1048576).toFixed(2)
      : row.o0?.peak_rss_bytes !== undefined
        ? (row.o0.peak_rss_bytes / 1048576).toFixed(2)
        : "-";
    const frees = o3?.frees_per_rep !== undefined ? String(Number(o3.frees_per_rep.toFixed(2))) : "-";
    return [row.groupLabel, `\`${row.variant}\``, target, perVisit, formatRatio(o3), rss, frees, formatRatio(row.o0)];
  });
  console.log([headings, align, ...rows].map((cells) => `| ${cells.join(" | ")} |`).join("\n"));
  if (system === "darwin") {
    console.log("注意（macOS、GA28）: Vec の再確保・解放は 1,000,000 要素あたり約 7.7 MiB を最大 RSS に残します。同じ反復数の値同士だけを比べてください。");
  }
}

export function runStyles(options, { system = platform() } = {}) {
  const { compiler, quick, samples, only, opt: optLevels, noFrees, metrics } = options;
  const jsonPath = options.json ?? (metrics ? join(metrics, "styles-summary.json") : null);
  if (metrics && existsSync(join(metrics, "styles.jsonl"))) {
    throw new Error(`EEXIST: ${join(metrics, "styles.jsonl")}`);
  }
  const selected = only.length ? GROUPS.filter((entry) => only.includes(entry.group)) : GROUPS;
  const context = metrics ? captureRun(metrics, { compiler, mode: quick ? "quick" : "benchmark" }) : null;
  const records = [];
  const startLoad = loadavg();
  const problem = counterProblem(system);
  const counted = problem === null;
  const directory = mkdtempSync(join(tmpdir(), "tsuzuri-styles-"));
  let freesStatus = "unavailable";

  try {
    const neededPrograms = [...new Set(selected.filter((entry) => optLevels.some((opt) => groupSizes(entry.group, opt, quick).length > 0)).map((entry) => entry.program))];
    const programDir = (program) => {
      if (program !== "budget") return join(root, "benchmarks/styles", program);
      const dir = join(directory, "budget-src");
      if (!existsSync(dir)) {
        mkdirSync(dir);
        writeFileSync(join(dir, "Main.tz"), budgetSource(budgetKernels(quick)));
      }
      return dir;
    };
    const build = (program, opt, extra, tag) => {
      const output = join(directory, `${program}-${tag}${exeSuffix}`);
      console.error(`[styles] build ${program} (-${opt}${extra.length ? `, ${extra.join(" ")}` : ""})`);
      execute(compiler, ["build", programDir(program), `-${opt}`, "--cpu", "generic", "--no-kg", ...extra, "-o", output],
        { env: { ...process.env, TSUZURI_CACHE_DIR: join(directory, `cache-${tag}`) } });
      return output;
    };

    const probe = !noFrees && optLevels.includes("O3") ? buildFreeProbe(directory, { system }) : null;
    if (probe) freesStatus = "measured";

    const binaries = new Map();
    for (const opt of optLevels) {
      for (const program of neededPrograms) {
        binaries.set(`${program}:${opt}`, build(program, opt, [], opt));
      }
    }
    if (probe) {
      for (const program of neededPrograms) {
        binaries.set(`${program}:O3-system`, build(program, "O3", ["--allocator", "system"], "O3-system"));
      }
    }

    const summaryGroups = [];
    for (const opt of optLevels) {
      const prevScaling = new Map();
      for (const spec of selected) {
        const sizes = groupSizes(spec.group, opt, quick);
        const executable = binaries.get(`${spec.program}:${opt}`);
        const sysExecutable = probe && opt === "O3" ? binaries.get(`${spec.program}:O3-system`) : null;
        for (const size of sizes) {
          const setupRun = runVariant(executable, spec.program, 0, size, samples, {
            system,
            setupMedian: 0,
            counted,
            expectedStdout: null,
            label: `${spec.group}/${opt}/mode0`,
          });
          if (!setupRun.completed) {
            throw new Error(`MODE 0 failed for ${spec.group} (${opt}, n=${size.n}): ${setupRun.reason}`);
          }
          const setupMedian = counted ? median(setupRun.instSamples) : 0;
          const setupSpread = counted ? spread(setupRun.instSamples) : null;

          const refRun = runVariant(executable, spec.program, spec.reference.mode, size, samples, {
            system,
            setupMedian,
            counted,
            expectedStdout: null,
            label: `${spec.group}/${opt}/${spec.reference.variant}`,
          });
          if (!refRun.completed) {
            throw new Error(`reference ${spec.reference.variant} failed for ${spec.group} (${opt}, n=${size.n}): ${refRun.reason}`);
          }

          let baseFrees = null;
          const args0 = kernelArgs(spec.program, 0, size);
          if (sysExecutable) baseFrees = countFrees(probe, sysExecutable, args0, { timeoutMs: RUN_TIMEOUT_MS }).nonnull;

          const refMedian = counted ? median(refRun.instSamples) : null;
          const belowNoise = counted && refMedian <= setupSpread;
          const candidates = [
            { variant: spec.reference.variant, mode: spec.reference.mode, measures: [], run: refRun },
          ];
          for (const formulation of spec.formulations) {
            if (formulation.maxN !== undefined && size.n > formulation.maxN) continue;
            const run = runVariant(executable, spec.program, formulation.mode, size, samples, {
              system,
              setupMedian,
              counted,
              expectedStdout: refRun.checksum,
              label: `${spec.group}/${opt}/${formulation.variant}`,
            });
            candidates.push({ ...formulation, run });
          }

          const entries = [];
          const repsDivisor = size.reps ?? 1;
          for (const item of candidates) {
            if (!item.run.completed) {
              const failed = { variant: item.variant, measures: item.measures, status: item.run.reason };
              if (item.run.exit !== null && item.run.exit !== undefined) failed.exit = item.run.exit;
              if (item.run.signal !== null && item.run.signal !== undefined) failed.signal = item.run.signal;
              entries.push(failed);
              continue;
            }
            const entry = {
              variant: item.variant,
              measures: item.measures,
              status: "ok",
              checksum: item.run.checksum,
            };
            if (counted) {
              const med = median(item.run.instSamples);
              entry.instructions_per_visit = Number((med / size.visits).toFixed(4));
              if (belowNoise) {
                entry.below_noise = true;
              } else {
                entry.ratio = med / refMedian;
              }
              if (spec.program === "list-scaling") {
                const previous = prevScaling.get(item.variant);
                if (previous && previous.median > previous.noise && med > setupSpread) {
                  entry.growth = med / previous.median;
                }
                prevScaling.set(item.variant, { median: med, noise: setupSpread });
              }
            }
            if (item.run.rssSamples.length > 0) entry.peak_rss_bytes = Math.round(median(item.run.rssSamples));
            if (sysExecutable) {
              const frees = countFrees(probe, sysExecutable, kernelArgs(spec.program, item.mode, size), { timeoutMs: RUN_TIMEOUT_MS });
              assert.equal(frees.stdout.trim(), refRun.checksum, `${spec.group}/${item.variant}: free_probe checksum`);
              entry.frees_per_rep = (frees.nonnull - baseFrees) / repsDivisor;
            }
            entries.push(entry);

            if (context) {
              const fields = {
                suite: "styles",
                workload: spec.group,
                size: size.visits,
                language: "tsuzuri",
                variant: item.variant,
                target: "native",
                opt,
                cpu_mode: "generic",
              };
              if (counted) records.push(makeRecord(context, { ...fields, metric: "instructions", samples: item.run.instSamples }));
              if (item.run.rssSamples.length > 0) records.push(makeRecord(context, { ...fields, metric: "peak_rss", samples: item.run.rssSamples }));
            }
          }

          const groupRecord = {
            program: spec.program,
            group: spec.group,
            opt,
            n: size.n,
            reps: size.reps,
            visits: size.visits,
            reference: spec.reference.variant,
            formulations: entries,
          };
          if (counted) groupRecord.setup_spread = Math.round(setupSpread);
          summaryGroups.push(groupRecord);
        }
      }
    }

    const summary = {
      schema: 1,
      mode: quick ? "quick" : "benchmark",
      samples,
      compiler_sha256: sha256(compiler),
      instructions: counted ? "measured" : "unavailable",
      frees: freesStatus,
      groups: summaryGroups,
    };

    if (metrics && records.length > 0) writeRecords(metrics, "styles", records);
    if (jsonPath) {
      mkdirSync(dirname(jsonPath), { recursive: true });
      writeFileSync(jsonPath, `${JSON.stringify(summary, null, 2)}\n`);
    }

    printSummaryTable(summary, system);
    if (!counted) console.log(`実行命令数: 測れない（${problem}）`);
    const load = (values) => values.map((value) => value.toFixed(2)).join(" ");
    const firstLine = execute(compiler, ["--version"]).stdout.split("\n")[0];
    console.log(`コンパイラ: ${basename(dirname(compiler))}/${basename(compiler)}（${firstLine}、SHA-256 ${summary.compiler_sha256}）`);
    const toolchain = execute(compiler, ["toolchain", "info"]).stdout.split("\n").filter((line) => /^(distribution|TSUZURI_CLANG):/.test(line));
    console.log(`ツールチェーン: ${toolchain.join("、")}`);
    console.log(`標本数: ${samples}、負荷平均: ${load(startLoad)} → ${load(loadavg())}`);
    return summary;
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  runStyles(parseArguments(process.argv.slice(2)));
}
