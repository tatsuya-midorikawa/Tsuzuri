// Multi-language algorithm benchmark runner: `benchmarks/algorithm/{deflate,regex,dijkstra}`
// Compares Tsuzuri, C, C++, Rust, Zig, Go, C#, JavaScript, and Python across 5 dimensions:
//   1. Execution speed (in-process monotonic wall time & MiB/s across 3 sub-workloads per suite)
//   2. Memory (`peak_rss` via `/usr/bin/time` on dedicated single-workload processes)
//   3. SLOC (`core` algorithm SLOC and `total` SLOC including CLI harness)
//   4. Build speed (cold `-O3` release and `-O0` debug wall time & compiler peak RSS)
//   5. Binary / artifact size (standalone executable bytes, stripped bytes, code/rodata sections)
//
// Usage:
//   node benchmarks/algorithm/run.mjs [compiler] [--quick] [--scale S] [--samples N]
//     [--build-runs M] [--rss-runs R] [--cpu generic|native] [--suites deflate,regex,dijkstra]
//     [--languages a,b,...] [--out result.json] [--markdown report.md] [--metrics dir]

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { arch, cpus, platform, release, tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { inflateRawSync } from "node:zlib";
import { captureRun, makeRecord, measureProcess, summarize, writeRecords } from "../metrics.mjs";
import { artifactSections } from "../size.mjs";
import { checkStdCacheBuild, copyStdCache, primeStdCache } from "../tsuzuri-cache.mjs";
import { DEFAULT_CORPUS_BYTES, QUICK_CORPUS_BYTES, boundaryCases, crc32, generateCanonicalDeflate, generateCorpus } from "./corpus.mjs";
import {
  DEFAULT_DIJKSTRA_CORPUS_BYTES,
  QUICK_DIJKSTRA_CORPUS_BYTES,
  computeExpectedDijkstraMetrics,
  dijkstraBoundaryCases,
  generateDijkstraCorpus,
  serializeDijkstraBundle,
} from "./dijkstra_corpus.mjs";
import {
  DEFAULT_REGEX_CORPUS_BYTES,
  QUICK_REGEX_CORPUS_BYTES,
  computeExpectedBenchmarkMetrics,
  generateRegexCorpus,
  regexBoundaryCases,
  serializeBoundaryBundle,
} from "./regex_corpus.mjs";
import { countFilesSloc } from "./sloc.mjs";

const __filename = fileURLToPath(import.meta.url);
const root = resolve(dirname(__filename), "../..");
const algoRoot = join(root, "benchmarks/algorithm");
const exeSuffix = platform() === "win32" ? ".exe" : "";

export const ALL_SUITES = Object.freeze(["deflate", "regex", "dijkstra"]);

export const ALL_LANGUAGES = Object.freeze([
  "tsuzuri", "tsuzuri_fp", "c", "cpp", "rust", "zig", "go", "csharp", "javascript", "python",
]);

const LABELS = Object.freeze({
  tsuzuri: "Tsuzuri",
  tsuzuri_fp: "Tsuzuri (FP)",
  c: "C",
  cpp: "C++",
  rust: "Rust",
  zig: "Zig",
  go: "Go",
  csharp: "C#",
  javascript: "JavaScript",
  python: "Python",
});

const SUITE_SOURCES = Object.freeze({
  deflate: {
    dir: join(algoRoot, "deflate"),
    cFiles: ["deflate.c", "main.c"],
    cppFiles: ["deflate.cpp", "main.cpp"],
    goFiles: ["go.mod", "deflate.go", "main.go"],
    csproj: "DeflateBench.csproj",
    dllName: "DeflateBench.dll",
    jsCore: "deflate.mjs",
    pyCore: "deflate.py",
    layout: {
      tsuzuri: { syntax: "tsuzuri", core: ["tsuzuri/Deflate.tz"], harness: ["tsuzuri/Main.tz"] },
      tsuzuri_fp: { syntax: "tsuzuri", core: ["tsuzuri_fp/Deflate.tz"], harness: ["tsuzuri_fp/Main.tz"] },
      c: { syntax: "c", core: ["c/deflate.h", "c/deflate.c"], harness: ["c/main.c"] },
      cpp: { syntax: "cpp", core: ["cpp/deflate.hpp", "cpp/deflate.cpp"], harness: ["cpp/main.cpp"] },
      rust: { syntax: "rust", core: ["rust/deflate.rs"], harness: ["rust/main.rs"] },
      zig: { syntax: "zig", core: ["zig/deflate.zig"], harness: ["zig/main.zig"] },
      go: { syntax: "go", core: ["go/deflate.go"], harness: ["go/main.go"] },
      csharp: { syntax: "csharp", core: ["csharp/Deflate.cs"], harness: ["csharp/Program.cs"] },
      javascript: { syntax: "javascript", core: ["javascript/deflate.mjs"], harness: ["javascript/main.mjs"] },
      python: { syntax: "python", core: ["python/deflate.py"], harness: ["python/main.py"] },
    },
  },
  regex: {
    dir: join(algoRoot, "regex"),
    cFiles: ["regex_engine.c", "main.c"],
    cppFiles: ["regex_engine.cpp", "main.cpp"],
    goFiles: ["go.mod", "regex_engine.go", "main.go"],
    csproj: "RegexBench.csproj",
    dllName: "RegexBench.dll",
    jsCore: "regex_engine.mjs",
    pyCore: "regex_engine.py",
    layout: {
      tsuzuri: { syntax: "tsuzuri", core: ["tsuzuri/RegexEngine.tz"], harness: ["tsuzuri/Main.tz"] },
      tsuzuri_fp: { syntax: "tsuzuri", core: ["tsuzuri_fp/RegexEngine.tz"], harness: ["tsuzuri_fp/Main.tz"] },
      c: { syntax: "c", core: ["c/regex_engine.h", "c/regex_engine.c"], harness: ["c/main.c"] },
      cpp: { syntax: "cpp", core: ["cpp/regex_engine.hpp", "cpp/regex_engine.cpp"], harness: ["cpp/main.cpp"] },
      rust: { syntax: "rust", core: ["rust/regex_engine.rs"], harness: ["rust/main.rs"] },
      zig: { syntax: "zig", core: ["zig/regex_engine.zig"], harness: ["zig/main.zig"] },
      go: { syntax: "go", core: ["go/regex_engine.go"], harness: ["go/main.go"] },
      csharp: { syntax: "csharp", core: ["csharp/RegexEngine.cs"], harness: ["csharp/Program.cs"] },
      javascript: { syntax: "javascript", core: ["javascript/regex_engine.mjs"], harness: ["javascript/main.mjs"] },
      python: { syntax: "python", core: ["python/regex_engine.py"], harness: ["python/main.py"] },
    },
  },
  dijkstra: {
    dir: join(algoRoot, "dijkstra"),
    cFiles: ["dijkstra.c", "main.c"],
    cppFiles: ["dijkstra.cpp", "main.cpp"],
    goFiles: ["go.mod", "dijkstra.go", "main.go"],
    csproj: "DijkstraBench.csproj",
    dllName: "DijkstraBench.dll",
    jsCore: "dijkstra.mjs",
    pyCore: "dijkstra.py",
    layout: {
      tsuzuri: { syntax: "tsuzuri", core: ["tsuzuri/Dijkstra.tz"], harness: ["tsuzuri/Main.tz"] },
      tsuzuri_fp: { syntax: "tsuzuri", core: ["tsuzuri_fp/Dijkstra.tz"], harness: ["tsuzuri_fp/Main.tz"] },
      c: { syntax: "c", core: ["c/dijkstra.h", "c/dijkstra.c"], harness: ["c/main.c"] },
      cpp: { syntax: "cpp", core: ["cpp/dijkstra.hpp", "cpp/dijkstra.cpp"], harness: ["cpp/main.cpp"] },
      rust: { syntax: "rust", core: ["rust/dijkstra.rs"], harness: ["rust/main.rs"] },
      zig: { syntax: "zig", core: ["zig/dijkstra.zig"], harness: ["zig/main.zig"] },
      go: { syntax: "go", core: ["go/dijkstra.go"], harness: ["go/main.go"] },
      csharp: { syntax: "csharp", core: ["csharp/Dijkstra.cs"], harness: ["csharp/Program.cs"] },
      javascript: { syntax: "javascript", core: ["javascript/dijkstra.mjs"], harness: ["javascript/main.mjs"] },
      python: { syntax: "python", core: ["python/dijkstra.py"], harness: ["python/main.py"] },
    },
  },
});

const USAGE = "Usage: node benchmarks/run-algorithm.mjs [compiler] [--quick] [--scale S] [--samples N] [--build-runs M] [--rss-runs R] [--cpu generic|native] [--suites deflate,regex,dijkstra] [--languages list] [--out file.json] [--markdown file.md] [--metrics dir]";

export function parseArguments(argv) {
  const defaultCompiler = existsSync(join(root, "target/release", `tsuzuri${exeSuffix}`))
    ? join(root, "target/release", `tsuzuri${exeSuffix}`)
    : join(root, "target/debug", `tsuzuri${exeSuffix}`);
  const options = {
    compiler: defaultCompiler,
    quick: false,
    scale: 1,
    samples: null,
    buildRuns: null,
    rssRuns: null,
    cpu: "generic",
    suites: [...ALL_SUITES],
    languages: [...ALL_LANGUAGES],
    out: null,
    markdown: null,
    metrics: null,
  };

  let sawCompiler = false;
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (!arg.startsWith("-")) {
      if (sawCompiler) throw new Error(`unexpected positional argument '${arg}'\n${USAGE}`);
      options.compiler = resolve(arg);
      sawCompiler = true;
      continue;
    }
    if (arg === "--quick") {
      options.quick = true;
      continue;
    }
    const next = argv[++i];
    if (next === undefined || next.startsWith("-")) throw new Error(`missing value for ${arg}\n${USAGE}`);
    if (arg === "--scale") {
      options.scale = Number(next);
      assert.ok(Number.isFinite(options.scale) && options.scale > 0 && options.scale <= 16, `invalid --scale: ${next}`);
    } else if (arg === "--samples") {
      options.samples = Number(next);
      assert.ok(Number.isSafeInteger(options.samples) && options.samples >= 1, `invalid --samples: ${next}`);
    } else if (arg === "--build-runs") {
      options.buildRuns = Number(next);
      assert.ok(Number.isSafeInteger(options.buildRuns) && options.buildRuns >= 1, `invalid --build-runs: ${next}`);
    } else if (arg === "--rss-runs") {
      options.rssRuns = Number(next);
      assert.ok(Number.isSafeInteger(options.rssRuns) && options.rssRuns >= 1, `invalid --rss-runs: ${next}`);
    } else if (arg === "--cpu") {
      assert.ok(["generic", "native"].includes(next), `invalid --cpu: ${next}`);
      options.cpu = next;
    } else if (arg === "--suites" || arg === "--suite") {
      const picked = next === "all" ? [...ALL_SUITES] : next.split(",").map((s) => s.trim()).filter(Boolean);
      assert.ok(picked.length > 0 && picked.every((s) => ALL_SUITES.includes(s)), `invalid --suites: ${next}`);
      options.suites = [...new Set(picked)];
    } else if (arg === "--languages") {
      const picked = next.split(",").map((s) => s.trim()).filter(Boolean);
      assert.ok(picked.length > 0 && picked.every((l) => ALL_LANGUAGES.includes(l)), `invalid --languages: ${next}`);
      options.languages = [...new Set(picked)];
    } else if (arg === "--out") {
      options.out = resolve(next);
    } else if (arg === "--markdown") {
      options.markdown = resolve(next);
    } else if (arg === "--metrics") {
      options.metrics = resolve(next);
    } else {
      throw new Error(`unknown option '${arg}'\n${USAGE}`);
    }
  }

  const minBenchSamples = options.metrics && !options.quick ? 9 : 1;
  options.samples ??= options.quick ? 1 : 9;
  options.buildRuns ??= options.quick ? 1 : (options.metrics ? 9 : 3);
  options.rssRuns ??= options.quick ? 1 : (options.metrics ? 9 : 5);
  assert.ok(options.samples >= minBenchSamples && options.buildRuns >= minBenchSamples && options.rssRuns >= minBenchSamples,
    "--metrics in benchmark mode requires >= 9 samples");
  return options;
}

function runChecked(command, args, { cwd = root, env = process.env, timeout = 300_000 } = {}) {
  const child = spawnSync(command, args, { cwd, env, encoding: "utf8", timeout, maxBuffer: 128 * 1024 * 1024 });
  if (child.error) throw new Error(`${command} ${args.join(" ")}: ${child.error.message}`);
  if (child.status !== 0) {
    throw new Error(`${command} ${args.join(" ")} exited with ${child.status ?? child.signal}:\n${child.stdout}${child.stderr}`);
  }
  return child;
}

function probeTool(candidates, versionArgs) {
  for (const candidate of candidates.filter(Boolean)) {
    const child = spawnSync(candidate, versionArgs, { cwd: root, encoding: "utf8", timeout: 15_000 });
    if (!child.error && child.status === 0) {
      return {
        program: candidate,
        version: (child.stdout.trim() || child.stderr.trim()).split(/\r?\n/)[0],
      };
    }
  }
  return null;
}

export function discoverTools(compiler) {
  assert.ok(existsSync(compiler), `Tsuzuri compiler not found at ${compiler}`);
  const zigCandidates = [
    process.env.TSUZURI_ZIG,
    "zig",
    join(root, "target/toolchain/zig", `zig${exeSuffix}`),
    join(root, "vsc/toolchain/zig", `zig${exeSuffix}`),
  ];
  const objdumpCandidates = [
    process.env.TSUZURI_OBJDUMP,
    "llvm-objdump",
    "/opt/homebrew/opt/llvm/bin/llvm-objdump",
    "/usr/local/opt/llvm/bin/llvm-objdump",
  ];
  return {
    tsuzuri: probeTool([compiler], ["--version"]),
    clang: probeTool([process.env.TSUZURI_CLANG ?? "clang"], ["--version"]),
    rustc: probeTool([process.env.TSUZURI_RUSTC ?? process.env.RUSTC ?? "rustc"], ["--version"]),
    zig: probeTool(zigCandidates, ["version"]),
    go: probeTool([process.env.TSUZURI_GO ?? "go"], ["version"]),
    dotnet: probeTool([process.env.TSUZURI_DOTNET ?? "dotnet"], ["--version"]),
    node: probeTool([process.env.TSUZURI_NODE ?? process.execPath], ["--version"]),
    python: probeTool([process.env.TSUZURI_PYTHON ?? "python3"], ["--version"]),
    objdump: probeTool(objdumpCandidates, ["--version"]),
    strip: probeTool(["strip"], ["-V"]) ?? (existsSync("/usr/bin/strip") ? { program: "/usr/bin/strip", version: "system strip" } : null),
  };
}

export function collectSloc(languages = ALL_LANGUAGES, suite = "deflate") {
  const suiteCfg = SUITE_SOURCES[suite];
  assert.ok(suiteCfg, `unknown algorithm suite: ${suite}`);
  const result = {};
  for (const lang of languages) {
    const spec = suiteCfg.layout[lang];
    const coreFiles = spec.core.map((p) => join(suiteCfg.dir, p));
    const allFiles = [...coreFiles, ...spec.harness.map((p) => join(suiteCfg.dir, p))];
    result[lang] = {
      core: countFilesSloc(coreFiles, spec.syntax),
      total: countFilesSloc(allFiles, spec.syntax),
    };
  }
  return result;
}

function trySections(file, objdumpTool) {
  if (!objdumpTool) return null;
  try {
    return artifactSections(file, objdumpTool.program);
  } catch {
    return null;
  }
}

function prepareSharedCaches(tools, suites, languages, cpu, workDir) {
  const caches = { tzStdBase: null, zigGlobal: null, goStd: null };
  const tzVariants = languages.filter((l) => l === "tsuzuri" || l === "tsuzuri_fp");
  if (tzVariants.length > 0 && tools.tsuzuri) {
    const stdBaseCache = join(workDir, "tz-std-base");
    const primeWork = join(workDir, "tz-prime-work");
    mkdirSync(primeWork, { recursive: true });
    try {
      for (const suiteName of suites) {
        for (const tzLang of tzVariants) {
          const projectDir = join(SUITE_SOURCES[suiteName].dir, tzLang);
          for (const opt of ["O3", "O0"]) {
            primeStdCache({
              compiler: tools.tsuzuri.program,
              base: stdBaseCache,
              project: projectDir,
              args: [`-${opt}`, "--cpu", cpu, "--no-kg"],
              env: process.env,
              work: primeWork,
              cwd: root,
            });
          }
        }
      }
    } finally {
      rmSync(primeWork, { recursive: true, force: true });
    }
    caches.tzStdBase = stdBaseCache;
  }
  if (languages.includes("zig") && tools.zig) {
    const globalCache = join(workDir, "zig-global-cache");
    const mcpu = `-mcpu=${cpu === "native" ? "native" : "baseline"}`;
    const sampleZig = join(SUITE_SOURCES.deflate.dir, "zig/main.zig");
    runChecked(tools.zig.program, ["build-exe", sampleZig, "-lc", "-O", "ReleaseSafe", mcpu, `-femit-bin=${join(workDir, `zig-prewarm${exeSuffix}`)}`], {
      env: { ...process.env, ZIG_GLOBAL_CACHE_DIR: globalCache, ZIG_LOCAL_CACHE_DIR: join(workDir, "zig-prewarm-local") },
    });
    caches.zigGlobal = globalCache;
  }
  if (languages.includes("go") && tools.go) {
    const goCache = join(workDir, "go-std-cache");
    const baseEnv = { ...process.env, GOENV: "off", GOTOOLCHAIN: "local", CGO_ENABLED: "0", GOCACHE: goCache };
    runChecked(tools.go.program, ["build", "os", "time", "fmt", "bytes", "sort", "strconv", "strings", "encoding/binary", "math/bits", "sync/atomic"], {
      cwd: join(SUITE_SOURCES.deflate.dir, "go"), env: baseEnv,
    });
    caches.goStd = goCache;
  }
  return caches;
}

function buildLanguageSpec(suiteName, lang, tools, cpu, workDir, sharedCaches) {
  const suiteCfg = SUITE_SOURCES[suiteName];
  const nativeArchFlag = ["x64", "ia32"].includes(arch()) ? "-march=native" : "-mcpu=native";
  const dir = join(suiteCfg.dir, lang);
  const suiteWork = join(workDir, suiteName);
  mkdirSync(suiteWork, { recursive: true });

  if (lang === "tsuzuri" || lang === "tsuzuri_fp") {
    if (!tools.tsuzuri) return null;
    const outO3 = join(suiteWork, `${suiteName}-${lang}-O3${exeSuffix}`);
    const outStrip = join(suiteWork, `${suiteName}-${lang}-strip${exeSuffix}`);
    const outO0 = join(suiteWork, `${suiteName}-${lang}-O0${exeSuffix}`);
    const warmCache = join(suiteWork, `${lang}-warm-cache`);
    const makeStdWarmCache = (tag) => {
      const dst = join(suiteWork, `tz-cold-${lang}-${tag}`);
      const snapshot = copyStdCache(sharedCaches.tzStdBase, dst);
      return { dst, snapshot };
    };
    return {
      kind: "native",
      version: tools.tsuzuri.version,
      buildO3: (i) => {
        const { dst, snapshot } = makeStdWarmCache(`o3-${i}`);
        return {
          cmd: tools.tsuzuri.program,
          args: ["build", dir, "-O3", "--cpu", cpu, "--no-kg", "-o", outO3],
          env: { ...process.env, TSUZURI_CACHE_DIR: dst },
          out: outO3,
          afterBuild: (stderr) => checkStdCacheBuild({ stderr, dst, snapshot, label: `${suiteName} ${lang} -O3 (${i})` }),
        };
      },
      buildO0: (i) => {
        const { dst, snapshot } = makeStdWarmCache(`o0-${i}`);
        return {
          cmd: tools.tsuzuri.program,
          args: ["build", dir, "-O0", "--cpu", cpu, "--no-kg", "-o", outO0],
          env: { ...process.env, TSUZURI_CACHE_DIR: dst },
          out: outO0,
          afterBuild: (stderr) => checkStdCacheBuild({ stderr, dst, snapshot, label: `${suiteName} ${lang} -O0 (${i})` }),
        };
      },
      buildWarm: () => ({
        cmd: tools.tsuzuri.program,
        args: ["build", dir, "-O0", "--cpu", cpu, "--no-kg", "-o", join(suiteWork, `${suiteName}-${lang}-warm${exeSuffix}`)],
        env: { ...process.env, TSUZURI_CACHE_DIR: warmCache },
      }),
      buildStripped: () => {
        const { dst, snapshot } = makeStdWarmCache("strip");
        return {
          cmd: tools.tsuzuri.program,
          args: ["build", dir, "-O3", "--cpu", cpu, "--strip", "--no-kg", "-o", outStrip],
          env: { ...process.env, TSUZURI_CACHE_DIR: dst },
          out: outStrip,
          afterBuild: (stderr) => checkStdCacheBuild({ stderr, dst, snapshot, label: `${suiteName} ${lang} -O3 --strip` }),
        };
      },
      execCmd: outO3,
      execPrefix: [],
      execEnv: process.env,
    };
  }

  if (lang === "c") {
    if (!tools.clang) return null;
    const outO3 = join(suiteWork, `${suiteName}-c-O3${exeSuffix}`);
    const outStrip = join(suiteWork, `${suiteName}-c-strip${exeSuffix}`);
    const outO0 = join(suiteWork, `${suiteName}-c-O0${exeSuffix}`);
    const srcs = suiteCfg.cFiles.map((f) => join(dir, f));
    const cpuArgs = cpu === "native" ? [nativeArchFlag] : [];
    const stripArgs = platform() === "darwin" ? ["-Wl,-dead_strip", "-Wl,-x"] : platform() === "linux" ? ["-Wl,--gc-sections", "-s"] : [];
    return {
      kind: "native",
      version: tools.clang.version,
      buildO3: () => ({ cmd: tools.clang.program, args: ["-std=c11", "-O3", ...cpuArgs, "-Wall", "-Wextra", ...srcs, "-o", outO3], env: process.env, out: outO3 }),
      buildO0: () => ({ cmd: tools.clang.program, args: ["-std=c11", "-O0", ...srcs, "-o", outO0], env: process.env, out: outO0 }),
      buildStripped: () => ({ cmd: tools.clang.program, args: ["-std=c11", "-O3", ...cpuArgs, ...stripArgs, ...srcs, "-o", outStrip], env: process.env, out: outStrip }),
      execCmd: outO3,
      execPrefix: [],
      execEnv: process.env,
    };
  }

  if (lang === "cpp") {
    if (!tools.clang) return null;
    const outO3 = join(suiteWork, `${suiteName}-cpp-O3${exeSuffix}`);
    const outStrip = join(suiteWork, `${suiteName}-cpp-strip${exeSuffix}`);
    const outO0 = join(suiteWork, `${suiteName}-cpp-O0${exeSuffix}`);
    const srcs = suiteCfg.cppFiles.map((f) => join(dir, f));
    const cpuArgs = cpu === "native" ? [nativeArchFlag] : [];
    const stripArgs = platform() === "darwin" ? ["-Wl,-dead_strip", "-Wl,-x"] : platform() === "linux" ? ["-Wl,--gc-sections", "-s"] : [];
    return {
      kind: "native",
      version: tools.clang.version,
      buildO3: () => ({ cmd: tools.clang.program, args: ["--driver-mode=g++", "-std=c++20", "-O3", ...cpuArgs, "-Wall", "-Wextra", ...srcs, "-o", outO3], env: process.env, out: outO3 }),
      buildO0: () => ({ cmd: tools.clang.program, args: ["--driver-mode=g++", "-std=c++20", "-O0", ...srcs, "-o", outO0], env: process.env, out: outO0 }),
      buildStripped: () => ({ cmd: tools.clang.program, args: ["--driver-mode=g++", "-std=c++20", "-O3", ...cpuArgs, ...stripArgs, ...srcs, "-o", outStrip], env: process.env, out: outStrip }),
      execCmd: outO3,
      execPrefix: [],
      execEnv: process.env,
    };
  }

  if (lang === "rust") {
    if (!tools.rustc) return null;
    const outO3 = join(suiteWork, `${suiteName}-rust-O3${exeSuffix}`);
    const outStrip = join(suiteWork, `${suiteName}-rust-strip${exeSuffix}`);
    const outO0 = join(suiteWork, `${suiteName}-rust-O0${exeSuffix}`);
    const src = join(dir, "main.rs");
    const cpuArgs = cpu === "native" ? ["-C", "target-cpu=native"] : [];
    return {
      kind: "native",
      version: tools.rustc.version,
      buildO3: () => ({ cmd: tools.rustc.program, args: ["--edition=2021", "-C", "opt-level=3", "-C", "lto=thin", "-C", "codegen-units=1", "-C", "panic=abort", ...cpuArgs, src, "-o", outO3], env: process.env, out: outO3 }),
      buildO0: () => ({ cmd: tools.rustc.program, args: ["--edition=2021", "-C", "opt-level=0", src, "-o", outO0], env: process.env, out: outO0 }),
      buildStripped: () => ({ cmd: tools.rustc.program, args: ["--edition=2021", "-C", "opt-level=3", "-C", "lto=thin", "-C", "codegen-units=1", "-C", "panic=abort", "-C", "strip=symbols", ...cpuArgs, src, "-o", outStrip], env: process.env, out: outStrip }),
      execCmd: outO3,
      execPrefix: [],
      execEnv: process.env,
    };
  }

  if (lang === "zig") {
    if (!tools.zig) return null;
    const outO3 = join(suiteWork, `${suiteName}-zig-O3${exeSuffix}`);
    const outStrip = join(suiteWork, `${suiteName}-zig-strip${exeSuffix}`);
    const outO0 = join(suiteWork, `${suiteName}-zig-O0${exeSuffix}`);
    const src = join(dir, "main.zig");
    const mcpu = `-mcpu=${cpu === "native" ? "native" : "baseline"}`;
    return {
      kind: "native",
      version: `zig ${tools.zig.version}`,
      buildO3: (i) => ({
        cmd: tools.zig.program,
        args: ["build-exe", src, "-lc", "-O", "ReleaseSafe", mcpu, `-femit-bin=${outO3}`],
        env: { ...process.env, ZIG_GLOBAL_CACHE_DIR: sharedCaches.zigGlobal, ZIG_LOCAL_CACHE_DIR: join(suiteWork, `zig-local-o3-${i}`) },
        out: outO3,
      }),
      buildO0: (i) => ({
        cmd: tools.zig.program,
        args: ["build-exe", src, "-lc", "-O", "Debug", mcpu, `-femit-bin=${outO0}`],
        env: { ...process.env, ZIG_GLOBAL_CACHE_DIR: sharedCaches.zigGlobal, ZIG_LOCAL_CACHE_DIR: join(suiteWork, `zig-local-o0-${i}`) },
        out: outO0,
      }),
      buildStripped: () => ({
        cmd: tools.zig.program,
        args: ["build-exe", src, "-lc", "-O", "ReleaseSafe", "-fstrip", mcpu, `-femit-bin=${outStrip}`],
        env: { ...process.env, ZIG_GLOBAL_CACHE_DIR: sharedCaches.zigGlobal, ZIG_LOCAL_CACHE_DIR: join(suiteWork, "zig-local-strip") },
        out: outStrip,
      }),
      execCmd: outO3,
      execPrefix: [],
      execEnv: process.env,
    };
  }

  if (lang === "go") {
    if (!tools.go) return null;
    const outO3 = join(suiteWork, `${suiteName}-go-O3${exeSuffix}`);
    const outStrip = join(suiteWork, `${suiteName}-go-strip${exeSuffix}`);
    const outO0 = join(suiteWork, `${suiteName}-go-O0${exeSuffix}`);
    const baseEnv = { ...process.env, GOENV: "off", GOTOOLCHAIN: "local", CGO_ENABLED: "0", GOCACHE: sharedCaches.goStd };
    const copyGoPkg = (tag) => {
      const sub = join(suiteWork, `go-src-${tag}`);
      mkdirSync(sub, { recursive: true });
      for (const f of suiteCfg.goFiles) {
        const content = readFileSync(join(dir, f));
        if (f === "main.go") writeFileSync(join(sub, f), content.toString("utf8") + `\n// build-salt-${suiteName}-${tag}\n`);
        else writeFileSync(join(sub, f), content);
      }
      return sub;
    };
    return {
      kind: "native",
      version: tools.go.version,
      buildO3: (i) => {
        const sub = copyGoPkg(`o3-${i}`);
        return { cmd: tools.go.program, args: ["build", "-C", sub, "-o", outO3, "."], env: baseEnv, out: outO3 };
      },
      buildO0: (i) => {
        const sub = copyGoPkg(`o0-${i}`);
        return { cmd: tools.go.program, args: ["build", "-C", sub, "-gcflags=-N -l", "-o", outO0, "."], env: baseEnv, out: outO0 };
      },
      buildStripped: () => {
        const sub = copyGoPkg("strip");
        return { cmd: tools.go.program, args: ["build", "-C", sub, "-ldflags=-s -w", "-o", outStrip, "."], env: baseEnv, out: outStrip };
      },
      execCmd: outO3,
      execPrefix: [],
      execEnv: baseEnv,
    };
  }

  if (lang === "csharp") {
    if (!tools.dotnet) return null;
    const csEnv = { ...process.env, DOTNET_CLI_TELEMETRY_OPTOUT: "1", DOTNET_NOLOGO: "1" };
    const csproj = join(dir, suiteCfg.csproj);
    const outO3Dir = join(suiteWork, "cs-out-O3");
    const outO0Dir = join(suiteWork, "cs-out-O0");
    return {
      kind: "managed-il",
      version: `.NET SDK ${tools.dotnet.version}`,
      buildO3: (i) => {
        const art = join(suiteWork, `cs-art-o3-${i}`);
        runChecked(tools.dotnet.program, ["restore", csproj, "--nologo", `--packages=${join(workDir, "nuget-pkgs")}`, "--artifacts-path", art], { env: csEnv });
        return {
          cmd: tools.dotnet.program,
          args: ["build", csproj, "-c", "Release", "--no-restore", "--nologo", "--artifacts-path", art, "-o", outO3Dir],
          env: csEnv,
          out: join(outO3Dir, suiteCfg.dllName),
        };
      },
      buildO0: (i) => {
        const art = join(suiteWork, `cs-art-o0-${i}`);
        runChecked(tools.dotnet.program, ["restore", csproj, "--nologo", `--packages=${join(workDir, "nuget-pkgs")}`, "--artifacts-path", art], { env: csEnv });
        return {
          cmd: tools.dotnet.program,
          args: ["build", csproj, "-c", "Debug", "--no-restore", "--nologo", "--artifacts-path", art, "-o", outO0Dir],
          env: csEnv,
          out: join(outO0Dir, suiteCfg.dllName),
        };
      },
      buildStripped: null,
      execCmd: tools.dotnet.program,
      execPrefix: [join(outO3Dir, suiteCfg.dllName)],
      execEnv: csEnv,
    };
  }

  if (lang === "javascript") {
    if (!tools.node) return null;
    const mainFile = join(dir, "main.mjs");
    const coreFile = join(dir, suiteCfg.jsCore);
    return {
      kind: "jit-script",
      version: `Node.js ${tools.node.version}`,
      buildO3: () => ({ cmd: tools.node.program, args: ["--check", mainFile], env: process.env, out: null }),
      buildO0: null,
      buildStripped: null,
      scriptBytes: statSync(coreFile).size + statSync(mainFile).size,
      execCmd: tools.node.program,
      execPrefix: [mainFile],
      execEnv: process.env,
    };
  }

  if (lang === "python") {
    if (!tools.python) return null;
    const mainFile = join(dir, "main.py");
    const coreFile = join(dir, suiteCfg.pyCore);
    const pycCache = join(suiteWork, "pycache");
    return {
      kind: "interpreted-bytecode",
      version: tools.python.version,
      buildO3: (i) => ({
        cmd: tools.python.program,
        args: ["-m", "py_compile", coreFile, mainFile],
        env: { ...process.env, PYTHONPYCACHEPREFIX: `${pycCache}-${i}` },
        out: null,
      }),
      buildO0: null,
      buildStripped: null,
      scriptBytes: statSync(coreFile).size + statSync(mainFile).size,
      execCmd: tools.python.program,
      execPrefix: ["-B", mainFile],
      execEnv: { ...process.env, PYTHONDONTWRITEBYTECODE: "1" },
    };
  }

  return null;
}

function measureBuildRuns(builderFn, runs, quick) {
  const wallMs = [];
  const rssBytes = [];
  let lastOut = null;
  const startIdx = quick ? 0 : -1;
  for (let i = startIdx; i < runs; i++) {
    const step = builderFn(i < 0 ? "warmup" : i);
    let stderr = "";
    if (["darwin", "linux"].includes(platform())) {
      const m = measureProcess(step.cmd, step.args, { cwd: root, env: step.env, runs: 1, warmups: 0 });
      stderr = m.stderr[0] ?? "";
      if (i >= 0) {
        wallMs.push(m.wall_ms[0]);
        rssBytes.push(m.peak_rss_bytes[0]);
      }
    } else {
      const t0 = process.hrtime.bigint();
      const child = runChecked(step.cmd, step.args, { env: step.env });
      stderr = child.stderr ?? "";
      if (i >= 0) wallMs.push(Number(process.hrtime.bigint() - t0) / 1e6);
    }
    if (step.afterBuild) step.afterBuild(stderr);
    lastOut = step.out;
  }
  return {
    wall_ms: summarize(wallMs),
    peak_rss_bytes: rssBytes.length ? summarize(rssBytes) : null,
    output: lastOut,
  };
}

function measureCommonBuildAndSize(spec, slocEntry, options, tools) {
  const debugBuild = spec.buildO0 ? measureBuildRuns(spec.buildO0, options.buildRuns, options.quick) : null;
  const releaseBuild = measureBuildRuns(spec.buildO3, options.buildRuns, options.quick);
  let warmBuildMs = null;
  if (spec.buildWarm) {
    const wStep = spec.buildWarm();
    runChecked(wStep.cmd, wStep.args, { env: wStep.env });
    const warmMeasured = measureBuildRuns(() => spec.buildWarm(), options.buildRuns, true);
    warmBuildMs = warmMeasured.wall_ms;
  }

  let strippedBytes = null;
  if (spec.buildStripped) {
    const sStep = spec.buildStripped();
    const child = runChecked(sStep.cmd, sStep.args, { env: sStep.env });
    if (sStep.afterBuild) sStep.afterBuild(child.stderr ?? "");
    strippedBytes = statSync(sStep.out).size;
  }
  const executableBytes = spec.kind === "native" && releaseBuild.output ? statSync(releaseBuild.output).size : null;
  const assemblyDllBytes = spec.kind === "managed-il" && releaseBuild.output ? statSync(releaseBuild.output).size : null;
  const sections = spec.kind === "native" && releaseBuild.output ? trySections(releaseBuild.output, tools.objdump) : null;

  return {
    sloc: slocEntry,
    build: {
      release_o3: { wall_ms: releaseBuild.wall_ms, peak_rss_bytes: releaseBuild.peak_rss_bytes },
      debug_o0: debugBuild ? { wall_ms: debugBuild.wall_ms, peak_rss_bytes: debugBuild.peak_rss_bytes } : null,
      warm_o0_ms: warmBuildMs,
    },
    size: {
      executable_bytes: executableBytes,
      stripped_bytes: strippedBytes,
      assembly_dll_bytes: assemblyDllBytes,
      script_bytes: spec.scriptBytes ?? null,
      text_bytes: sections?.code ?? null,
      rodata_bytes: sections?.data ?? null,
    },
    rawBuildSize: { releaseBuild, debugBuild, executableBytes, strippedBytes, sections },
  };
}

function metricIdentity(lang) {
  if (lang === "tsuzuri_fp") {
    return {
      language: "tsuzuri",
      baseVariant: "functional",
      buildVariant: "functional-build-cold",
      stripVariant: "functional-strip",
    };
  }
  return {
    language: lang,
    baseVariant: "default",
    buildVariant: "build-cold",
    stripVariant: "strip",
  };
}

function appendCommonMetrics(metricRecords, context, suitePrefix, lang, cpu, slocEntry, rawBuildSize, kind) {
  const id = metricIdentity(lang);
  const base = { suite: "algorithm", language: id.language, cpu_mode: cpu };
  const { releaseBuild, debugBuild, executableBytes, strippedBytes, sections } = rawBuildSize;
  if (kind === "native" || kind === "managed-il") {
    metricRecords.push(makeRecord(context, { ...base, workload: `${suitePrefix}-build`, size: slocEntry.total.sloc, variant: id.buildVariant, opt: "O3", metric: "wall_time", samples: releaseBuild.wall_ms.samples }));
    if (debugBuild) {
      metricRecords.push(makeRecord(context, { ...base, workload: `${suitePrefix}-build`, size: slocEntry.total.sloc, variant: id.buildVariant, opt: "O0", metric: "wall_time", samples: debugBuild.wall_ms.samples }));
    }
  }
  if (executableBytes !== null) {
    metricRecords.push(makeRecord(context, { ...base, workload: suitePrefix, variant: id.baseVariant, opt: "O3", metric: "executable_bytes", samples: [executableBytes] }));
    if (strippedBytes !== null) {
      metricRecords.push(makeRecord(context, { ...base, workload: suitePrefix, variant: id.stripVariant, opt: "O3", metric: "executable_bytes", samples: [strippedBytes] }));
    }
    if (sections) {
      metricRecords.push(
        makeRecord(context, { ...base, workload: suitePrefix, variant: id.baseVariant, opt: "O3", metric: "text_bytes", samples: [sections.code] }),
        makeRecord(context, { ...base, workload: suitePrefix, variant: id.baseVariant, opt: "O3", metric: "rodata_bytes", samples: [sections.data] }),
      );
    }
  }
}

function verifyDeflateCompliance(lang, spec, cases, scratchDir) {
  const inPath = join(scratchDir, "chk-in.bin");
  const fastPath = join(scratchDir, "chk-fast.bin");
  const defPath = join(scratchDir, "chk-def.bin");
  const canPath = join(scratchDir, "chk-can.bin");
  const decPath = join(scratchDir, "chk-dec.bin");

  for (const c of cases) {
    writeFileSync(inPath, c.raw);
    writeFileSync(canPath, c.canonicalDeflate);
    runChecked(spec.execCmd, [...spec.execPrefix, "check", inPath, fastPath, defPath, canPath, decPath], {
      env: spec.execEnv,
    });
    const fastInflated = inflateRawSync(readFileSync(fastPath));
    const defInflated = inflateRawSync(readFileSync(defPath));
    const decoded = readFileSync(decPath);
    assert.ok(fastInflated.equals(c.raw), `${lang}: compress_fast RFC 1951 inflate mismatch on '${c.name}'`);
    assert.ok(defInflated.equals(c.raw), `${lang}: compress_default RFC 1951 inflate mismatch on '${c.name}'`);
    assert.ok(decoded.equals(c.raw), `${lang}: decompress output mismatch on '${c.name}'`);
  }
}

function verifyRegexCompliance(lang, spec, cases, bundlePath, scratchDir) {
  const outPath = join(scratchDir, `regex-chk-${lang}.txt`);
  runChecked(spec.execCmd, [...spec.execPrefix, "check", bundlePath, outPath], {
    env: spec.execEnv,
  });
  const lines = readFileSync(outPath, "utf8").trim().split(/\r?\n/);
  assert.equal(lines.length, cases.length, `${lang}: regex boundary line count mismatch`);
  for (let i = 0; i < cases.length; i++) {
    assert.equal(
      lines[i],
      cases[i].expectedLine,
      `${lang}: regex boundary mismatch on '${cases[i].name}'\n  got:      ${lines[i]}\n  expected: ${cases[i].expectedLine}`,
    );
  }
}

function verifyDijkstraCompliance(lang, spec, cases, bundlePath, scratchDir) {
  const outPath = join(scratchDir, `dijkstra-chk-${lang}.txt`);
  runChecked(spec.execCmd, [...spec.execPrefix, "check", bundlePath, outPath], {
    env: spec.execEnv,
  });
  const lines = readFileSync(outPath, "utf8").trim().split(/\r?\n/);
  assert.equal(lines.length, cases.length, `${lang}: dijkstra boundary line count mismatch`);
  for (let i = 0; i < cases.length; i++) {
    assert.equal(
      lines[i],
      cases[i].expectedLine,
      `${lang}: dijkstra boundary mismatch on '${cases[i].name}'\n  got:      ${lines[i]}\n  expected: ${cases[i].expectedLine}`,
    );
  }
}

function runDeflateSuite(options, tools, workDir, sharedCaches, context, metricRecords) {
  const slocMap = collectSloc(options.languages, "deflate");
  const corpusBytes = options.quick ? QUICK_CORPUS_BYTES : Math.max(1024, Math.round(DEFAULT_CORPUS_BYTES * options.scale));
  const rawCorpus = generateCorpus(corpusBytes);
  const canonicalDeflate = generateCanonicalDeflate(rawCorpus);
  const expectedCrc = crc32(rawCorpus);
  const cases = boundaryCases();

  const rawPath = join(workDir, "deflate-corpus.raw");
  const canPath = join(workDir, "deflate-corpus.deflate");
  writeFileSync(rawPath, rawCorpus);
  writeFileSync(canPath, canonicalDeflate);

  const results = {};
  for (const lang of options.languages) {
    const spec = buildLanguageSpec("deflate", lang, tools, options.cpu, workDir, sharedCaches);
    if (!spec) {
      console.error(`[algorithm/deflate] skip ${lang}: toolchain not available`);
      continue;
    }
    console.error(`[algorithm/deflate] measuring ${LABELS[lang]} (${spec.version})...`);

    const common = measureCommonBuildAndSize(spec, slocMap[lang], options, tools);
    verifyDeflateCompliance(lang, spec, cases, workDir);

    const warmups = options.quick ? 1 : (["csharp", "javascript"].includes(lang) ? 5 : lang === "python" ? 1 : 3);
    const benchOut = runChecked(spec.execCmd, [...spec.execPrefix, "bench", rawPath, canPath, String(warmups), String(options.samples)], {
      env: spec.execEnv,
      timeout: 600_000,
    });
    const parsed = JSON.parse(benchOut.stdout.trim());
    assert.equal(parsed.raw_bytes, rawCorpus.length, `${lang}: raw_bytes mismatch`);
    assert.equal(parsed.raw_crc32 >>> 0, expectedCrc, `${lang}: CRC-32 mismatch`);

    const fastSummary = summarize(parsed.compress_fast_ms);
    const defSummary = summarize(parsed.compress_default_ms);
    const decSummary = summarize(parsed.decompress_ms);

    let compRss = null;
    let decRss = null;
    if (["darwin", "linux"].includes(platform())) {
      const mComp = measureProcess(spec.execCmd, [...spec.execPrefix, "rss", "default", rawPath, String(rawCorpus.length)], {
        cwd: root, env: spec.execEnv, runs: options.rssRuns, warmups: options.quick ? 0 : 1,
      });
      const mDec = measureProcess(spec.execCmd, [...spec.execPrefix, "rss", "decompress", canPath, String(rawCorpus.length)], {
        cwd: root, env: spec.execEnv, runs: options.rssRuns, warmups: options.quick ? 0 : 1,
      });
      compRss = summarize(mComp.peak_rss_bytes);
      decRss = summarize(mDec.peak_rss_bytes);
    }

    results[lang] = {
      language: lang,
      label: LABELS[lang],
      kind: spec.kind,
      toolchain: spec.version,
      sloc: common.sloc,
      build: common.build,
      size: common.size,
      memory: {
        compress_default_rss: compRss,
        decompress_rss: decRss,
      },
      speed: {
        fast_compressed_bytes: parsed.fast_compressed_bytes,
        default_compressed_bytes: parsed.default_compressed_bytes,
        fast_ratio: Number((parsed.fast_compressed_bytes / rawCorpus.length).toFixed(6)),
        default_ratio: Number((parsed.default_compressed_bytes / rawCorpus.length).toFixed(6)),
        compress_fast: fastSummary,
        compress_default: defSummary,
        decompress: decSummary,
      },
    };

    if (context) {
      const id = metricIdentity(lang);
      const base = { suite: "algorithm", language: id.language, variant: id.baseVariant, cpu_mode: options.cpu };
      metricRecords.push(
        makeRecord(context, { ...base, workload: "deflate-compress-fast", size: rawCorpus.length, opt: "O3", metric: "wall_time", samples: parsed.compress_fast_ms }),
        makeRecord(context, { ...base, workload: "deflate-compress-default", size: rawCorpus.length, opt: "O3", metric: "wall_time", samples: parsed.compress_default_ms }),
        makeRecord(context, { ...base, workload: "deflate-decompress", size: rawCorpus.length, opt: "O3", metric: "wall_time", samples: parsed.decompress_ms }),
      );
      if (compRss) metricRecords.push(makeRecord(context, { ...base, workload: "deflate-compress-default", size: rawCorpus.length, opt: "O3", metric: "peak_rss", samples: compRss.samples }));
      if (decRss) metricRecords.push(makeRecord(context, { ...base, workload: "deflate-decompress", size: rawCorpus.length, opt: "O3", metric: "peak_rss", samples: decRss.samples }));
      appendCommonMetrics(metricRecords, context, "deflate", lang, options.cpu, slocMap[lang], common.rawBuildSize, spec.kind);
    }
  }

  return {
    suite: "algorithm/deflate",
    boundary_cases_verified: cases.length,
    corpus: {
      raw_bytes: rawCorpus.length,
      raw_crc32: expectedCrc,
      canonical_deflate_bytes: canonicalDeflate.length,
    },
    results,
  };
}

function runRegexSuite(options, tools, workDir, sharedCaches, context, metricRecords) {
  const slocMap = collectSloc(options.languages, "regex");
  const corpusBytes = options.quick ? QUICK_REGEX_CORPUS_BYTES : Math.max(1024, Math.round(DEFAULT_REGEX_CORPUS_BYTES * options.scale));
  const rawCorpus = generateRegexCorpus(corpusBytes);
  const expected = computeExpectedBenchmarkMetrics(rawCorpus);
  const cases = regexBoundaryCases();

  const corpusPath = join(workDir, "regex-corpus.txt");
  const bundlePath = join(workDir, "regex-boundary.bin");
  writeFileSync(corpusPath, rawCorpus);
  writeFileSync(bundlePath, serializeBoundaryBundle(cases));

  const results = {};
  for (const lang of options.languages) {
    const spec = buildLanguageSpec("regex", lang, tools, options.cpu, workDir, sharedCaches);
    if (!spec) {
      console.error(`[algorithm/regex] skip ${lang}: toolchain not available`);
      continue;
    }
    console.error(`[algorithm/regex] measuring ${LABELS[lang]} (${spec.version})...`);

    const common = measureCommonBuildAndSize(spec, slocMap[lang], options, tools);
    verifyRegexCompliance(lang, spec, cases, bundlePath, workDir);

    const warmups = options.quick ? 1 : (["csharp", "javascript"].includes(lang) ? 5 : lang === "python" ? 1 : 3);
    const benchOut = runChecked(spec.execCmd, [...spec.execPrefix, "bench", corpusPath, String(warmups), String(options.samples)], {
      env: spec.execEnv,
      timeout: 600_000,
    });
    const parsed = JSON.parse(benchOut.stdout.trim());
    assert.equal(parsed.raw_bytes, expected.raw_bytes, `${lang}: regex raw_bytes mismatch`);
    assert.equal(parsed.prefilter_matches, expected.prefilter_matches, `${lang}: prefilter_matches mismatch`);
    assert.equal(parsed.prefilter_checksum >>> 0, expected.prefilter_checksum, `${lang}: prefilter_checksum mismatch`);
    assert.equal(parsed.dfa_matches, expected.dfa_matches, `${lang}: dfa_matches mismatch`);
    assert.equal(parsed.dfa_checksum >>> 0, expected.dfa_checksum, `${lang}: dfa_checksum mismatch`);
    assert.equal(parsed.captures_matches, expected.captures_matches, `${lang}: captures_matches mismatch`);
    assert.equal(parsed.captures_checksum >>> 0, expected.captures_checksum, `${lang}: captures_checksum mismatch`);

    const preSummary = summarize(parsed.prefilter_ms);
    const dfaSummary = summarize(parsed.dfa_ms);
    const capSummary = summarize(parsed.captures_ms);

    let dfaRss = null;
    let capRss = null;
    if (["darwin", "linux"].includes(platform())) {
      const mDfa = measureProcess(spec.execCmd, [...spec.execPrefix, "rss", "dfa", corpusPath, String(expected.dfa_matches)], {
        cwd: root, env: spec.execEnv, runs: options.rssRuns, warmups: options.quick ? 0 : 1,
      });
      const mCap = measureProcess(spec.execCmd, [...spec.execPrefix, "rss", "captures", corpusPath, String(expected.captures_matches)], {
        cwd: root, env: spec.execEnv, runs: options.rssRuns, warmups: options.quick ? 0 : 1,
      });
      dfaRss = summarize(mDfa.peak_rss_bytes);
      capRss = summarize(mCap.peak_rss_bytes);
    }

    results[lang] = {
      language: lang,
      label: LABELS[lang],
      kind: spec.kind,
      toolchain: spec.version,
      sloc: common.sloc,
      build: common.build,
      size: common.size,
      memory: {
        dfa_rss: dfaRss,
        captures_rss: capRss,
      },
      speed: {
        prefilter_matches: parsed.prefilter_matches,
        dfa_matches: parsed.dfa_matches,
        captures_matches: parsed.captures_matches,
        prefilter: preSummary,
        dfa: dfaSummary,
        captures: capSummary,
      },
    };

    if (context) {
      const id = metricIdentity(lang);
      const base = { suite: "algorithm", language: id.language, variant: id.baseVariant, cpu_mode: options.cpu };
      metricRecords.push(
        makeRecord(context, { ...base, workload: "regex-prefilter", size: rawCorpus.length, opt: "O3", metric: "wall_time", samples: parsed.prefilter_ms }),
        makeRecord(context, { ...base, workload: "regex-dfa", size: rawCorpus.length, opt: "O3", metric: "wall_time", samples: parsed.dfa_ms }),
        makeRecord(context, { ...base, workload: "regex-captures", size: rawCorpus.length, opt: "O3", metric: "wall_time", samples: parsed.captures_ms }),
      );
      if (dfaRss) metricRecords.push(makeRecord(context, { ...base, workload: "regex-dfa", size: rawCorpus.length, opt: "O3", metric: "peak_rss", samples: dfaRss.samples }));
      if (capRss) metricRecords.push(makeRecord(context, { ...base, workload: "regex-captures", size: rawCorpus.length, opt: "O3", metric: "peak_rss", samples: capRss.samples }));
      appendCommonMetrics(metricRecords, context, "regex", lang, options.cpu, slocMap[lang], common.rawBuildSize, spec.kind);
    }
  }

  return {
    suite: "algorithm/regex",
    boundary_cases_verified: cases.length,
    corpus: expected,
    results,
  };
}

function runDijkstraSuite(options, tools, workDir, sharedCaches, context, metricRecords) {
  const slocMap = collectSloc(options.languages, "dijkstra");
  const corpusBytes = options.quick ? QUICK_DIJKSTRA_CORPUS_BYTES : Math.max(1024, Math.round(DEFAULT_DIJKSTRA_CORPUS_BYTES * options.scale));
  const rawCorpus = generateDijkstraCorpus(corpusBytes);
  const expected = computeExpectedDijkstraMetrics(rawCorpus);
  const cases = dijkstraBoundaryCases();

  const corpusPath = join(workDir, "dijkstra-corpus.csv");
  const bundlePath = join(workDir, "dijkstra-boundary.bin");
  writeFileSync(corpusPath, rawCorpus);
  writeFileSync(bundlePath, serializeDijkstraBundle(cases));

  const results = {};
  for (const lang of options.languages) {
    const spec = buildLanguageSpec("dijkstra", lang, tools, options.cpu, workDir, sharedCaches);
    if (!spec) {
      console.error(`[algorithm/dijkstra] skip ${lang}: toolchain not available`);
      continue;
    }
    console.error(`[algorithm/dijkstra] measuring ${LABELS[lang]} (${spec.version})...`);

    const common = measureCommonBuildAndSize(spec, slocMap[lang], options, tools);
    verifyDijkstraCompliance(lang, spec, cases, bundlePath, workDir);

    const warmups = options.quick ? 1 : (["csharp", "javascript"].includes(lang) ? 5 : lang === "python" ? 1 : 3);
    const benchOut = runChecked(spec.execCmd, [...spec.execPrefix, "bench", corpusPath, String(warmups), String(options.samples)], {
      env: spec.execEnv,
      timeout: 600_000,
    });
    const parsed = JSON.parse(benchOut.stdout.trim());
    assert.equal(parsed.raw_bytes, expected.raw_bytes, `${lang}: dijkstra raw_bytes mismatch`);
    assert.equal(parsed.num_nodes, expected.num_nodes, `${lang}: num_nodes mismatch`);
    assert.equal(parsed.num_edges, expected.num_edges, `${lang}: num_edges mismatch`);
    assert.equal(parsed.build_checksum >>> 0, expected.build_checksum, `${lang}: build_checksum mismatch`);
    assert.equal(parsed.sssp_visited, expected.sssp_visited, `${lang}: sssp_visited mismatch`);
    assert.equal(parsed.sssp_checksum >>> 0, expected.sssp_checksum, `${lang}: sssp_checksum mismatch`);
    assert.equal(parsed.bidir_reachable, expected.bidir_reachable, `${lang}: bidir_reachable mismatch`);
    assert.equal(parsed.bidir_checksum >>> 0, expected.bidir_checksum, `${lang}: bidir_checksum mismatch`);

    const buildSummary = summarize(parsed.build_ms);
    const ssspSummary = summarize(parsed.sssp_ms);
    const bidirSummary = summarize(parsed.bidir_ms);

    let ssspRss = null;
    let bidirRss = null;
    if (["darwin", "linux"].includes(platform())) {
      const mSssp = measureProcess(spec.execCmd, [...spec.execPrefix, "rss", "sssp", corpusPath, String(expected.sssp_visited)], {
        cwd: root, env: spec.execEnv, runs: options.rssRuns, warmups: options.quick ? 0 : 1,
      });
      const mBidir = measureProcess(spec.execCmd, [...spec.execPrefix, "rss", "bidir", corpusPath, String(expected.bidir_reachable)], {
        cwd: root, env: spec.execEnv, runs: options.rssRuns, warmups: options.quick ? 0 : 1,
      });
      ssspRss = summarize(mSssp.peak_rss_bytes);
      bidirRss = summarize(mBidir.peak_rss_bytes);
    }

    results[lang] = {
      language: lang,
      label: LABELS[lang],
      kind: spec.kind,
      toolchain: spec.version,
      sloc: common.sloc,
      build: common.build,
      size: common.size,
      memory: {
        sssp_rss: ssspRss,
        bidir_rss: bidirRss,
      },
      speed: {
        num_nodes: parsed.num_nodes,
        num_edges: parsed.num_edges,
        sssp_visited: parsed.sssp_visited,
        bidir_reachable: parsed.bidir_reachable,
        graph_build: buildSummary,
        sssp: ssspSummary,
        bidir: bidirSummary,
      },
    };

    if (context) {
      const id = metricIdentity(lang);
      const base = { suite: "algorithm", language: id.language, variant: id.baseVariant, cpu_mode: options.cpu };
      metricRecords.push(
        makeRecord(context, { ...base, workload: "dijkstra-graph-build", size: rawCorpus.length, opt: "O3", metric: "wall_time", samples: parsed.build_ms }),
        makeRecord(context, { ...base, workload: "dijkstra-sssp", size: rawCorpus.length, opt: "O3", metric: "wall_time", samples: parsed.sssp_ms }),
        makeRecord(context, { ...base, workload: "dijkstra-bidir", size: rawCorpus.length, opt: "O3", metric: "wall_time", samples: parsed.bidir_ms }),
      );
      if (ssspRss) metricRecords.push(makeRecord(context, { ...base, workload: "dijkstra-sssp", size: rawCorpus.length, opt: "O3", metric: "peak_rss", samples: ssspRss.samples }));
      if (bidirRss) metricRecords.push(makeRecord(context, { ...base, workload: "dijkstra-bidir", size: rawCorpus.length, opt: "O3", metric: "peak_rss", samples: bidirRss.samples }));
      appendCommonMetrics(metricRecords, context, "dijkstra", lang, options.cpu, slocMap[lang], common.rawBuildSize, spec.kind);
    }
  }

  return {
    suite: "algorithm/dijkstra",
    boundary_cases_verified: cases.length,
    corpus: expected,
    results,
  };
}

function formatCommonRow(r, rssA, rssB) {
  const toMibMem = (bytes) => (bytes / (1024 * 1024)).toFixed(2);
  const toKib = (bytes) => (bytes / 1024).toFixed(1);
  const rssStr = rssA && rssB ? `${toMibMem(rssA.median)} / ${toMibMem(rssB.median)}` : "-";
  const slocStr = `${r.sloc.core.sloc} / ${r.sloc.total.sloc}`;
  const bO3 = r.build.release_o3 ? (r.kind === "native" || r.kind === "managed-il"
    ? `${r.build.release_o3.wall_ms.median.toFixed(1)}`
    : `${r.build.release_o3.wall_ms.median.toFixed(1)} (check/pyc)`) : "-";
  const bO0 = r.build.debug_o0 ? `${r.build.debug_o0.wall_ms.median.toFixed(1)}` : "0 (AOT不要)";
  let sizeStr = "-";
  if (r.size.executable_bytes !== null) {
    sizeStr = `${toKib(r.size.executable_bytes)} KB` + (r.size.stripped_bytes !== null ? ` / ${toKib(r.size.stripped_bytes)} KB` : "");
  } else if (r.size.assembly_dll_bytes !== null) {
    sizeStr = `${toKib(r.size.assembly_dll_bytes)} KB (.dll)`;
  } else if (r.size.script_bytes !== null) {
    sizeStr = `${toKib(r.size.script_bytes)} KB (script)`;
  }
  const textKb = r.size.text_bytes !== null ? `${toKib(r.size.text_bytes)}` : "-";
  return `| **${LABELS[r.language]}** | ${rssStr} | ${slocStr} | ${bO3} | ${bO0} | ${sizeStr} | ${textKb} |`;
}

function renderDeflateSection(report, suiteReport) {
  const mib = suiteReport.corpus.raw_bytes / (1024 * 1024);
  const sizeLabel = suiteReport.corpus.raw_bytes % (1024 * 1024) === 0
    ? `${suiteReport.corpus.raw_bytes / (1024 * 1024)} MiB`
    : `${(suiteReport.corpus.raw_bytes / 1024).toFixed(0)} KiB`;
  const toMibS = (ms) => (mib / (ms / 1000)).toFixed(1);
  const langs = Object.keys(suiteReport.results);
  const bestOf = (getter) => Math.min(...langs.map((l) => getter(suiteReport.results[l])).filter((v) => Number.isFinite(v) && v > 0));
  const bestFast = bestOf((r) => r.speed.compress_fast.median);
  const bestDef = bestOf((r) => r.speed.compress_default.median);
  const bestDec = bestOf((r) => r.speed.decompress.median);

  const lines = [
    "# アルゴリズムベンチマーク: DEFLATE (`benchmarks/algorithm/deflate`)",
    "",
    `- **測定日時**: \`${report.measured_at}\``,
    `- **環境**: ${report.host.cpu} (${report.host.arch}, ${report.host.cores} cores, ${report.host.os} ${report.host.os_version}) / \`cpu_mode: ${report.cpu_mode}\``,
    `- **入力コーパス**: **${suiteReport.corpus.raw_bytes.toLocaleString("en-US")} bytes** (CRC-32: \`0x${suiteReport.corpus.raw_crc32.toString(16).padStart(8, "0")}\`, 正規圧縮ストリーム: **${suiteReport.corpus.canonical_deflate_bytes.toLocaleString("en-US")} B**) + RFC 1951 境界検証 **${suiteReport.boundary_cases_verified} ケース全通過**`,
    `- **反復数**: 処理速度 **${report.samples} サンプル中央値** / ビルド **${report.build_runs} 回中央値** / ピーク RSS **${report.rss_runs} 回中央値**`,
    "",
    `## 1. 処理速度（Execution Speed: ${sizeLabel} コーパス中央値）`,
    "",
    "| 言語 | `compress_fast` (ms) | Fast (MiB/s) | `compress_default` (ms) | Default (MiB/s) | `decompress` (ms) | Inflate (MiB/s) | 3種目幾何平均 (ms) | 圧縮後サイズ (Fast / Default) |",
    "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |",
  ];

  for (const lang of langs) {
    const r = suiteReport.results[lang];
    const fm = r.speed.compress_fast.median;
    const dm = r.speed.compress_default.median;
    const im = r.speed.decompress.median;
    const geomean = Math.cbrt(fm * dm * im);
    const fmtWin = (val, best) => Math.abs(val - best) <= 1e-6 ? `**${val.toFixed(3)}**` : val.toFixed(3);
    lines.push(
      `| **${LABELS[lang]}** | ${fmtWin(fm, bestFast)} | ${toMibS(fm)} | ${fmtWin(dm, bestDef)} | ${toMibS(dm)} | ${fmtWin(im, bestDec)} | ${toMibS(im)} | ${geomean.toFixed(3)} | ${r.speed.fast_compressed_bytes.toLocaleString("en-US")} / ${r.speed.default_compressed_bytes.toLocaleString("en-US")} B |`,
    );
  }

  lines.push(
    "",
    "## 2. メモリ・SLOC・ビルド速度・バイナリサイズ（5 観点総合比較）",
    "",
    "| 言語 | ピーク RSS: 圧縮 / 展開 (MiB) | コア SLOC / 全体 SLOC | リリース `-O3` ビルド (ms) | デバッグ `-O0` ビルド (ms) | 成果物サイズ (`-O3` / Strip) | コード `__text` (KB) |",
    "| --- | ---: | ---: | ---: | ---: | ---: | ---: |",
  );

  for (const lang of langs) {
    const r = suiteReport.results[lang];
    lines.push(formatCommonRow(r, r.memory.compress_default_rss, r.memory.decompress_rss));
  }
  lines.push("");
  return lines.join("\n");
}

function renderRegexSection(report, suiteReport) {
  const mib = suiteReport.corpus.raw_bytes / (1024 * 1024);
  const sizeLabel = suiteReport.corpus.raw_bytes % (1024 * 1024) === 0
    ? `${suiteReport.corpus.raw_bytes / (1024 * 1024)} MiB`
    : `${(suiteReport.corpus.raw_bytes / 1024).toFixed(0)} KiB`;
  const toMibS = (ms) => (mib / (ms / 1000)).toFixed(1);
  const langs = Object.keys(suiteReport.results);
  const bestOf = (getter) => Math.min(...langs.map((l) => getter(suiteReport.results[l])).filter((v) => Number.isFinite(v) && v > 0));
  const bestPre = bestOf((r) => r.speed.prefilter.median);
  const bestDfa = bestOf((r) => r.speed.dfa.median);
  const bestCap = bestOf((r) => r.speed.captures.median);

  const lines = [
    "# アルゴリズムベンチマーク: Regex (`benchmarks/algorithm/regex`)",
    "",
    `- **測定日時**: \`${report.measured_at}\``,
    `- **環境**: ${report.host.cpu} (${report.host.arch}, ${report.host.cores} cores, ${report.host.os} ${report.host.os_version}) / \`cpu_mode: ${report.cpu_mode}\``,
    `- **入力コーパス**: **${suiteReport.corpus.raw_bytes.toLocaleString("en-US")} bytes** (一致数: \`prefilter=${suiteReport.corpus.prefilter_matches}\`, \`dfa=${suiteReport.corpus.dfa_matches}\`, \`captures=${suiteReport.corpus.captures_matches}\`) + 正規表現境界検証 **${suiteReport.boundary_cases_verified} ケース全通過**`,
    `- **反復数**: 処理速度 **${report.samples} サンプル中央値** / ビルド **${report.build_runs} 回中央値** / ピーク RSS **${report.rss_runs} 回中央値**`,
    "",
    `## 1. 処理速度（Execution Speed: ${sizeLabel} コーパス中央値）`,
    "",
    "| 言語 | `regex_prefilter` (ms) | Prefilter (MiB/s) | `regex_dfa` (ms) | DFA (MiB/s) | `regex_captures` (ms) | Captures (MiB/s) | 3種目幾何平均 (ms) |",
    "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |",
  ];

  for (const lang of langs) {
    const r = suiteReport.results[lang];
    const pm = r.speed.prefilter.median;
    const dm = r.speed.dfa.median;
    const cm = r.speed.captures.median;
    const geomean = Math.cbrt(pm * dm * cm);
    const fmtWin = (val, best) => Math.abs(val - best) <= 1e-6 ? `**${val.toFixed(3)}**` : val.toFixed(3);
    lines.push(
      `| **${LABELS[lang]}** | ${fmtWin(pm, bestPre)} | ${toMibS(pm)} | ${fmtWin(dm, bestDfa)} | ${toMibS(dm)} | ${fmtWin(cm, bestCap)} | ${toMibS(cm)} | ${geomean.toFixed(3)} |`,
    );
  }

  lines.push(
    "",
    "## 2. メモリ・SLOC・ビルド速度・バイナリサイズ（5 観点総合比較）",
    "",
    "| 言語 | ピーク RSS: DFA / Captures (MiB) | コア SLOC / 全体 SLOC | リリース `-O3` ビルド (ms) | デバッグ `-O0` ビルド (ms) | 成果物サイズ (`-O3` / Strip) | コード `__text` (KB) |",
    "| --- | ---: | ---: | ---: | ---: | ---: | ---: |",
  );

  for (const lang of langs) {
    const r = suiteReport.results[lang];
    lines.push(formatCommonRow(r, r.memory.dfa_rss, r.memory.captures_rss));
  }
  lines.push("");
  return lines.join("\n");
}

function renderDijkstraSection(report, suiteReport) {
  const mib = suiteReport.corpus.raw_bytes / (1024 * 1024);
  const sizeLabel = suiteReport.corpus.raw_bytes % (1024 * 1024) === 0
    ? `${suiteReport.corpus.raw_bytes / (1024 * 1024)} MiB`
    : `${(suiteReport.corpus.raw_bytes / 1024).toFixed(0)} KiB`;
  const toMibS = (ms) => (mib / (ms / 1000)).toFixed(1);
  const langs = Object.keys(suiteReport.results);
  const bestOf = (getter) => Math.min(...langs.map((l) => getter(suiteReport.results[l])).filter((v) => Number.isFinite(v) && v > 0));
  const bestBuild = bestOf((r) => r.speed.graph_build.median);
  const bestSssp = bestOf((r) => r.speed.sssp.median);
  const bestBidir = bestOf((r) => r.speed.bidir.median);

  const lines = [
    "# アルゴリズムベンチマーク: Dijkstra (`benchmarks/algorithm/dijkstra`)",
    "",
    `- **測定日時**: \`${report.measured_at}\``,
    `- **環境**: ${report.host.cpu} (${report.host.arch}, ${report.host.cores} cores, ${report.host.os} ${report.host.os_version}) / \`cpu_mode: ${report.cpu_mode}\``,
    `- **入力コーパス**: **${suiteReport.corpus.raw_bytes.toLocaleString("en-US")} bytes** (頂点数: \`V=${suiteReport.corpus.num_nodes}\`, 有向辺数: \`E=${suiteReport.corpus.num_edges}\`, \`sssp_visited=${suiteReport.corpus.sssp_visited}\`, \`bidir_reachable=${suiteReport.corpus.bidir_reachable}/64\`) + 最短経路境界検証 **${suiteReport.boundary_cases_verified} ケース全通過**`,
    `- **反復数**: 処理速度 **${report.samples} サンプル中央値** / ビルド **${report.build_runs} 回中央値** / ピーク RSS **${report.rss_runs} 回中央値**`,
    "",
    `## 1. 処理速度（Execution Speed: ${sizeLabel} 道路網コーパス中央値）`,
    "",
    "| 言語 | `dijkstra_build` (ms) | Build (MiB/s) | `dijkstra_sssp` 16Q (ms) | SSSP (queries/s) | `dijkstra_bidir` 64Q (ms) | Bidir (queries/s) | 3種目幾何平均 (ms) |",
    "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |",
  ];

  for (const lang of langs) {
    const r = suiteReport.results[lang];
    const bm = r.speed.graph_build.median;
    const sm = r.speed.sssp.median;
    const dm = r.speed.bidir.median;
    const geomean = Math.cbrt(bm * sm * dm);
    const fmtWin = (val, best) => Math.abs(val - best) <= 1e-6 ? `**${val.toFixed(3)}**` : val.toFixed(3);
    const ssspQps = (16000 / sm).toFixed(0);
    const bidirQps = (64000 / dm).toFixed(0);
    lines.push(
      `| **${LABELS[lang]}** | ${fmtWin(bm, bestBuild)} | ${toMibS(bm)} | ${fmtWin(sm, bestSssp)} | ${ssspQps} | ${fmtWin(dm, bestBidir)} | ${bidirQps} | ${geomean.toFixed(3)} |`,
    );
  }

  lines.push(
    "",
    "## 2. メモリ・SLOC・ビルド速度・バイナリサイズ（5 観点総合比較）",
    "",
    "| 言語 | ピーク RSS: SSSP / Bidir (MiB) | コア SLOC / 全体 SLOC | リリース `-O3` ビルド (ms) | デバッグ `-O0` ビルド (ms) | 成果物サイズ (`-O3` / Strip) | コード `__text` (KB) |",
    "| --- | ---: | ---: | ---: | ---: | ---: | ---: |",
  );

  for (const lang of langs) {
    const r = suiteReport.results[lang];
    lines.push(formatCommonRow(r, r.memory.sssp_rss, r.memory.bidir_rss));
  }
  lines.push("");
  return lines.join("\n");
}

export function renderMarkdownReport(report) {
  const sections = [];
  if (report.suites?.deflate) sections.push(renderDeflateSection(report, report.suites.deflate));
  if (report.suites?.regex) sections.push(renderRegexSection(report, report.suites.regex));
  if (report.suites?.dijkstra) sections.push(renderDijkstraSection(report, report.suites.dijkstra));
  return sections.join("\n---\n\n");
}

export function runAlgorithmBenchmark(options) {
  const tools = discoverTools(options.compiler);
  const workDir = mkdtempSync(join(tmpdir(), "tsuzuri-algo-bench-"));
  const context = options.metrics ? captureRun(options.metrics, {
    compiler: options.compiler,
    mode: options.quick ? "quick" : "benchmark",
  }) : null;
  const metricRecords = [];

  try {
    const sharedCaches = prepareSharedCaches(tools, options.suites, options.languages, options.cpu, workDir);
    const suites = {};
    if (options.suites.includes("deflate")) {
      suites.deflate = runDeflateSuite(options, tools, workDir, sharedCaches, context, metricRecords);
    }
    if (options.suites.includes("regex")) {
      suites.regex = runRegexSuite(options, tools, workDir, sharedCaches, context, metricRecords);
    }
    if (options.suites.includes("dijkstra")) {
      suites.dijkstra = runDijkstraSuite(options, tools, workDir, sharedCaches, context, metricRecords);
    }

    if (context && metricRecords.length > 0) {
      writeRecords(options.metrics, "algorithm", metricRecords);
    }

    const processors = cpus();
    const primary = suites.deflate ?? suites[options.suites[0]];
    const report = {
      suite: options.suites.length === 1 ? `algorithm/${options.suites[0]}` : "algorithm",
      mode: options.quick ? "quick" : "benchmark",
      measured_at: new Date().toISOString(),
      cpu_mode: options.cpu,
      samples: options.samples,
      build_runs: options.buildRuns,
      rss_runs: options.rssRuns,
      host: {
        os: platform(),
        os_version: platform() === "darwin" ? runChecked("sw_vers", ["-productVersion"]).stdout.trim() : release(),
        arch: arch(),
        cpu: processors[0]?.model ?? "unknown",
        cores: processors.length,
      },
      suites,
      boundary_cases_verified: primary.boundary_cases_verified,
      corpus: primary.corpus,
      results: primary.results,
    };

    if (options.out) {
      mkdirSync(dirname(options.out), { recursive: true });
      writeFileSync(options.out, JSON.stringify(report, null, 2) + "\n");
    }
    if (options.markdown) {
      mkdirSync(dirname(options.markdown), { recursive: true });
      writeFileSync(options.markdown, renderMarkdownReport(report));
    }
    return report;
  } finally {
    rmSync(workDir, { recursive: true, force: true });
  }
}

if (process.argv[1] && resolve(process.argv[1]) === __filename) {
  const options = parseArguments(process.argv.slice(2));
  const report = runAlgorithmBenchmark(options);
  console.log(renderMarkdownReport(report));
}
