// PX07: what it costs Tsuzuri to hand an owned value from function to function and to drop a value that was moved away.
//   handoff    benchmarks/handoff, one table walk over one record layout written twice: `fp` threads the owned state through arguments
//              and result tuples, `imp` updates it through `ref mut`. Gives the instructions of one call and of one byte.
//   algorithm  the two Tsuzuri implementations of each benchmarks/algorithm suite. Gives, for one sample of its `bench` mode, the
//              instructions, the calls of free(NULL) and the growth of the peak RSS, and counts the drops in the IR that `--emit llvm` writes.
// Each program is built twice: with the LTO mode that -O3 chooses by itself (ThinLTO for a large program) and with `--lto full`.
// A count is the difference between two runs that only repeat the work a different number of times, so what a process does once (startup,
// the corpus, compiling the patterns) cancels out. Retired instructions hardly depend on the load of the machine: the table gives the median
// of --samples measurements, and `--metrics` keeps them all (fewer than 9 make `quick` records). The frees are counted once, because they
// are the same in every run. There is no threshold: the runner records what it measured, and says so where the host cannot count instructions.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { loadavg, platform, tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { generateCanonicalDeflate, generateCorpus } from "./algorithm/corpus.mjs";
import { generateDijkstraCorpus } from "./algorithm/dijkstra_corpus.mjs";
import { generateRegexCorpus } from "./algorithm/regex_corpus.mjs";
import { captureRun, makeRecord, measureProcess, median, writeRecords } from "./metrics.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const exeSuffix = platform() === "win32" ? ".exe" : "";
const usage = "Usage: node benchmarks/run-handoff.mjs [compiler] [--samples N] [--metrics DIR] [--lto default|full|both] [--suite handoff|algorithm|all]";
const UNMEASURED = "測れない";
const LTO_FLAGS = { default: [], full: ["--lto", "full"] };
const LTO_LABELS = { default: "既定", full: "`--lto full`" };
const STYLES = ["fp", "imp"];
const IMPLEMENTATIONS = ["tsuzuri", "tsuzuri_fp"];

// benchmarks/handoff walks a text of 1 MiB `reps` times, `window` bytes per call. The short window makes 32,512 more calls per repetition.
const TEXT_BYTES = 1_048_576;
const REPETITIONS = [10, 30];
const CALLS = { short: TEXT_BYTES / 32, long: TEXT_BYTES / 4096 };
// The sample counts of `bench`: the first pair gives instructions and frees, the second the peak RSS.
const BENCH_SAMPLES = [10, 30];
const RSS_SAMPLES = [20, 40];
const REPEATED = REPETITIONS[1] - REPETITIONS[0];

export function parseArguments(args) {
  const options = { compiler: join(root, `target/release/tsuzuri${exeSuffix}`), samples: 9, metrics: null, lto: ["default", "full"], suites: ["handoff", "algorithm"] };
  const choice = (flag, value, all, every) => {
    if (value === every) return all;
    if (!all.includes(value)) throw new Error(`invalid ${flag}: ${value}\n${usage}`);
    return [value];
  };
  let positional = false;
  for (let index = 0; index < args.length; ++index) {
    const flag = args[index];
    if (!flag.startsWith("--")) {
      if (positional) throw new Error(`unexpected positional argument: ${flag}\n${usage}`);
      options.compiler = resolve(flag);
      positional = true;
      continue;
    }
    if (!["--samples", "--metrics", "--lto", "--suite"].includes(flag)) throw new Error(`unknown flag: ${flag}\n${usage}`);
    const value = args[++index];
    if (value === undefined || value.startsWith("--")) throw new Error(`missing value for ${flag}\n${usage}`);
    if (flag === "--metrics") options.metrics = resolve(value);
    else if (flag === "--lto") options.lto = choice(flag, value, options.lto, "both");
    else if (flag === "--suite") options.suites = choice(flag, value, options.suites, "all");
    else {
      if (!/^[1-9]\d{0,2}$/.test(value)) throw new Error(`invalid --samples: ${value}\n${usage}`);
      options.samples = Number(value);
    }
  }
  return options;
}

function execute(command, args, { env = process.env } = {}) {
  const child = spawnSync(command, args, { cwd: root, env, encoding: "utf8", timeout: 600_000, maxBuffer: 64 * 1024 * 1024 });
  if (child.error) throw new Error(`${command} ${args.join(" ")}: ${child.error.message}`);
  if (child.status !== 0) throw new Error(`${command} ${args.join(" ")} exited with ${child.status ?? child.signal}:\n${child.stdout}${child.stderr}`);
  return child;
}

// The instructions in a report of /usr/bin/time -l (macOS: user and kernel mode) or perf stat -x, (Linux: user mode), or null if the host did
// not count them. perf writes one line for each kind of core that ran the process.
export function parseInstructions(report, system = platform()) {
  const lines = report.matchAll(system === "darwin" ? /^\s*(\d+)\s+instructions retired\s*$/gm : /^(\d+),[^,]*,[^,]*instructions[^,]*,/gm);
  return [...lines].reduce((total, [, count]) => total + Number(count), 0) || null;
}

export function countInstructions(command, args, { system = platform() } = {}) {
  const directory = mkdtempSync(join(tmpdir(), "tsuzuri-instructions-"));
  try {
    const report = join(directory, "report.txt");
    const counter = { darwin: ["/usr/bin/time", "-l", "-o", report], linux: ["perf", "stat", "-x,", "-e", "instructions:u", "-o", report] }[system];
    if (!counter) throw new Error(`no instruction counter on ${system}`);
    const { stdout } = execute(counter[0], [...counter.slice(1), command, ...args], { env: { ...process.env, LC_ALL: "C" } });
    const instructions = parseInstructions(readFileSync(report, "utf8"), system);
    if (instructions === null) throw new Error(`${counter[0]} reported no instruction count`);
    return { stdout, instructions };
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
}

// Why this host cannot count instructions (Windows, Linux without perf or its permission, a virtual machine without the counters), or null.
function counterProblem(system) {
  try {
    countInstructions(process.execPath, ["--version"], { system });
    return null;
  } catch (error) {
    // perf prints a bare "Error:" line before the reason.
    return error.message.split("\n").filter((line) => line.trim() !== "" && line.trim() !== "Error:").slice(0, 2).join(" ").trim();
  }
}

// The shared library of benchmarks/handoff/free_probe.c, or null on a host that cannot load it into a program.
export function buildFreeProbe(directory, { clang = process.env.TSUZURI_CLANG ?? "clang", system = platform() } = {}) {
  const flags = { darwin: ["-dynamiclib"], linux: ["-shared", "-fPIC", "-ldl"] }[system];
  if (!flags) return null;
  const library = join(directory, "free_probe.so");
  execute(clang, ["-std=c11", "-O2", "-Wall", "-Wextra", "-Werror", join(root, "benchmarks/handoff/free_probe.c"), ...flags, "-o", library]);
  return library;
}

// One run with the probe loaded: how often it called the C library's free, with null and with another pointer.
export function countFrees(library, command, args) {
  const variable = platform() === "darwin" ? "DYLD_INSERT_LIBRARIES" : "LD_PRELOAD";
  const { stdout, stderr } = execute(command, args, { env: { ...process.env, [variable]: library } });
  const counts = stderr.match(/^free_probe: null=(\d+) nonnull=(\d+)$/m);
  assert.ok(counts, `${command}: no free_probe line in\n${stderr}`);
  return { stdout, null: Number(counts[1]), nonnull: Number(counts[2]) };
}

function measureHandoff(executable, style, samples) {
  const walk = (window, reps) => {
    const { stdout, instructions } = countInstructions(executable, [style, "1", String(window), String(reps)]);
    // Every transition of MODE 1 extends the match, so each repetition matches the whole text.
    assert.equal(stdout.trim(), String(reps * TEXT_BYTES), `${style} window ${window}: matched length`);
    return instructions;
  };
  const measured = { calls: REPEATED * (CALLS.short - CALLS.long), bytes: REPEATED * TEXT_BYTES, call: [], byte: [] };
  for (let sample = 0; sample < samples; ++sample) {
    const [short, long] = [32, 4096].map((window) => walk(window, REPETITIONS[1]) - walk(window, REPETITIONS[0]));
    // Both windows walk the same bytes, so the difference is the cost of the additional calls.
    const calls = short - long;
    measured.call.push(calls);
    measured.byte.push(Math.round(long - (calls / measured.calls) * REPEATED * CALLS.long));
  }
  return measured;
}

function measureAlgorithm(executable, corpora, samples, { counted, probe }) {
  const bench = (count) => ["bench", ...corpora, "0", String(count)];
  const measured = { samples: BENCH_SAMPLES[1] - BENCH_SAMPLES[0], instructions: [], rss: [[], []], nullFrees: null };
  // The hosts that can load the probe are the ones whose peak RSS measureProcess can read.
  for (let sample = 0; sample < samples; ++sample) {
    if (counted) {
      const [low, high] = BENCH_SAMPLES.map((count) => countInstructions(executable, bench(count)).instructions);
      measured.instructions.push(high - low);
    }
    if (probe) RSS_SAMPLES.forEach((count, index) =>
      measured.rss[index].push(measureProcess(executable, bench(count), { runs: 1, warmups: 0 }).peak_rss_bytes[0]));
  }
  if (probe) {
    const [low, high] = BENCH_SAMPLES.map((count) => countFrees(probe, executable, bench(count)).null);
    measured.nullFrees = high - low;
  }
  return measured;
}

// What `--emit llvm` writes before LLVM optimizes it: how much work the compiler leaves to LLVM. It does not depend on the LTO mode.
export function countIr(text) {
  const occurrences = (needle) => text.split(needle).length - 1;
  return { lines: occurrences("\n"), frees: occurrences("call void @tz.free("), zeros: occurrences("zeroinitializer, ptr") };
}

function writeCorpora(directory) {
  const write = (name, bytes) => {
    const file = join(directory, name);
    writeFileSync(file, bytes);
    return file;
  };
  const raw = generateCorpus();
  return {
    deflate: [write("deflate.raw", raw), write("deflate.deflate", generateCanonicalDeflate(raw))],
    regex: [write("regex.txt", generateRegexCorpus())],
    dijkstra: [write("dijkstra.csv", generateDijkstraCorpus())],
  };
}

// The first `labels` columns hold text, the others numbers.
const printTable = (labels, headings, rows) => console.log(`${[headings, headings.map((_, index) => (index < labels ? "---" : "---:")), ...rows].map((row) => `| ${row.join(" | ")} |`).join("\n")}\n`);
const millions = (value) => `${(value / 1e6).toFixed(2)} M`;
const mebibytes = (bytes) => `${(bytes / 1048576).toFixed(2).replace("-0.00", "0.00")} MiB`;

export function runHandoff(options, { system = platform() } = {}) {
  const { compiler, samples, metrics, lto, suites } = options;
  if (metrics && existsSync(join(metrics, "handoff.jsonl"))) throw new Error(`EEXIST: ${join(metrics, "handoff.jsonl")}`);
  const context = metrics ? captureRun(metrics, { compiler, mode: samples < 9 ? "quick" : "benchmark" }) : null;
  const records = [];
  const record = (workload, variant, mode, size, measured) => context && measured.length && records.push(makeRecord(context, {
    suite: "handoff", workload, size, language: "tsuzuri", variant: `${variant}-lto-${mode}`, opt: "O3", metric: "instructions", samples: measured }));
  const directory = mkdtempSync(join(tmpdir(), "tsuzuri-handoff-"));
  // Each mode has a cache of its own: a build must not get an artifact that another configuration made.
  const build = (project, mode, output, extra = []) => {
    console.error(`[handoff] build ${project} (--lto ${mode}${extra.length ? `, ${extra.join(" ")}` : ""})`);
    execute(compiler, ["build", join(root, project), "-O3", "--cpu", "generic", "--no-kg", ...LTO_FLAGS[mode], ...extra, "-o", output],
      { env: { ...process.env, TSUZURI_CACHE_DIR: join(directory, `cache-${mode}`) } });
    return output;
  };
  const startLoad = loadavg();
  const problem = counterProblem(system);
  const counted = problem === null;
  const result = { handoff: [], algorithm: [], ir: [] };
  try {
    if (suites.includes("handoff") && counted) {
      for (const mode of lto) {
        const executable = build("benchmarks/handoff", mode, join(directory, `handoff-${mode}${exeSuffix}`));
        for (const style of STYLES) {
          const measured = measureHandoff(executable, style, samples);
          record("handoff-call", style, mode, measured.calls, measured.call);
          record("handoff-byte", style, mode, measured.bytes, measured.byte);
          result.handoff.push({ lto: mode, style, per_call: median(measured.call) / measured.calls, per_byte: median(measured.byte) / measured.bytes });
        }
      }
    }
    if (suites.includes("algorithm")) {
      const corpora = writeCorpora(directory);
      const probe = buildFreeProbe(directory, { system });
      for (const suite of Object.keys(corpora)) for (const implementation of IMPLEMENTATIONS) {
        const project = `benchmarks/algorithm/${suite}/${implementation}`, name = `${suite}-${implementation}`;
        for (const mode of lto) {
          const executable = build(project, mode, join(directory, `${name}-${mode}${exeSuffix}`));
          const measured = measureAlgorithm(executable, corpora[suite], samples, { counted, probe });
          // `_` is not a character of a variant.
          record(`algorithm-${suite}-sample`, implementation.replace("_", "-"), mode, measured.samples, measured.instructions);
          const rss = measured.rss.map((values) => (values.length ? median(values) : null));
          result.algorithm.push({ suite, implementation, lto: mode,
            instructions: counted ? median(measured.instructions) / measured.samples : null,
            null_frees: probe ? measured.nullFrees / measured.samples : null,
            rss: probe ? rss : null, rss_growth: probe ? (rss[1] - rss[0]) / (RSS_SAMPLES[1] - RSS_SAMPLES[0]) : null });
        }
        const ir = build(project, lto[0], join(directory, `${name}.ll`), ["--emit", "llvm"]);
        result.ir.push({ suite, implementation, ...countIr(readFileSync(ir, "utf8")) });
      }
    }
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
  if (records.length) writeRecords(metrics, "handoff", records);

  const cell = (value, format) => (value === null ? UNMEASURED : format(value));
  if (suites.includes("handoff")) {
    const rows = counted ? result.handoff : lto.flatMap((mode) => STYLES.map((style) => ({ lto: mode, style, per_call: null, per_byte: null })));
    printTable(2, ["ビルド", "形式", "呼び出し 1 回あたりの命令数", "1 バイトあたりの命令数"],
      rows.map((row) => [LTO_LABELS[row.lto], `\`${row.style}\``, cell(row.per_call, (value) => value.toFixed(1)), cell(row.per_byte, (value) => value.toFixed(2))]));
  }
  if (suites.includes("algorithm")) {
    printTable(2, ["スイート・実装", "ビルド", "1 サンプルあたりの命令数", "1 サンプルあたりの `free(NULL)`", ...RSS_SAMPLES.map((count) => `最大 RSS（${count} サンプル）`), "1 サンプルあたりの RSS の増分"],
      result.algorithm.map((row) => [`\`${row.suite}\` \`${row.implementation}\``, LTO_LABELS[row.lto], cell(row.instructions, millions),
        cell(row.null_frees, (value) => Math.round(value).toLocaleString("en-US")), ...RSS_SAMPLES.map((_, index) => cell(row.rss && row.rss[index], mebibytes)), cell(row.rss_growth, mebibytes)]));
    printTable(1, ["スイート・実装", "`--emit llvm` の行数", "`call void @tz.free(`", "`zeroinitializer, ptr`"],
      result.ir.map((row) => [`\`${row.suite}\` \`${row.implementation}\``, ...[row.lines, row.frees, row.zeros].map((value) => value.toLocaleString("en-US"))]));
  }
  if (!counted) console.log(`実行命令数: ${UNMEASURED}（${problem}）`);
  const load = (values) => values.map((value) => value.toFixed(2)).join(" ");
  const firstLine = (command) => execute(command, ["--version"]).stdout.split("\n")[0];
  console.log(`コンパイラ: ${basename(dirname(compiler))}/${basename(compiler)}（${firstLine(compiler)}、SHA-256 ${createHash("sha256").update(readFileSync(compiler)).digest("hex")}）`);
  // The compiler resolves Clang itself (a distribution bundles it), so it names the one it used.
  const toolchain = execute(compiler, ["toolchain", "info"]).stdout.split("\n").filter((line) => /^(distribution|TSUZURI_CLANG):/.test(line));
  console.log(`ツールチェーン: ${toolchain.join("、")}`);
  console.log(`標本数: ${samples}、負荷平均: ${load(startLoad)} → ${load(loadavg())}`);
  return result;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) runHandoff(parseArguments(process.argv.slice(2)));
