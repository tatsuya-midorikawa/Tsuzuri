// Multi-language algorithm benchmark suite: `benchmarks/algorithm/deflate`
// Compares Tsuzuri, C, C++, Rust, Zig, Go, C#, JavaScript, and Python across 5 dimensions:
//   1. Execution speed (`compress_fast`, `compress_default`, `decompress` wall time & MiB/s)
//   2. Memory (`peak_rss` via `/usr/bin/time` on dedicated single-workload processes)
//   3. SLOC (`core` algorithm SLOC and `total` SLOC including CLI harness)
//   4. Build speed (cold `-O3` release and `-O0` debug wall time & compiler peak RSS)
//   5. Binary / artifact size (standalone executable bytes, stripped bytes, code/rodata sections)
//
// Usage:
//   node benchmarks/algorithm/run.mjs [compiler] [--quick] [--scale S] [--samples N]
//     [--build-runs M] [--rss-runs R] [--cpu generic|native] [--languages a,b,...]
//     [--out result.json] [--markdown report.md] [--metrics dir]

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { arch, cpus, platform, release, tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { inflateRawSync } from "node:zlib";
import { captureRun, makeRecord, measureProcess, median, summarize, writeRecords } from "../metrics.mjs";
import { artifactSections } from "../size.mjs";
import { DEFAULT_CORPUS_BYTES, QUICK_CORPUS_BYTES, boundaryCases, crc32, generateCanonicalDeflate, generateCorpus } from "./corpus.mjs";
import { countFilesSloc } from "./sloc.mjs";

const __filename = fileURLToPath(import.meta.url);
const root = resolve(dirname(__filename), "../..");
const deflateRoot = join(root, "benchmarks/algorithm/deflate");
const exeSuffix = platform() === "win32" ? ".exe" : "";

export const ALL_LANGUAGES = Object.freeze([
  "tsuzuri", "c", "cpp", "rust", "zig", "go", "csharp", "javascript", "python",
]);

const LABELS = Object.freeze({
  tsuzuri: "Tsuzuri",
  c: "C",
  cpp: "C++",
  rust: "Rust",
  zig: "Zig",
  go: "Go",
  csharp: "C#",
  javascript: "JavaScript",
  python: "Python",
});

const SOURCE_LAYOUT = Object.freeze({
  tsuzuri: {
    syntax: "tsuzuri",
    core: ["tsuzuri/Deflate.tz"],
    harness: ["tsuzuri/Main.tz"],
  },
  c: {
    syntax: "c",
    core: ["c/deflate.h", "c/deflate.c"],
    harness: ["c/main.c"],
  },
  cpp: {
    syntax: "cpp",
    core: ["cpp/deflate.hpp", "cpp/deflate.cpp"],
    harness: ["cpp/main.cpp"],
  },
  rust: {
    syntax: "rust",
    core: ["rust/deflate.rs"],
    harness: ["rust/main.rs"],
  },
  zig: {
    syntax: "zig",
    core: ["zig/deflate.zig"],
    harness: ["zig/main.zig"],
  },
  go: {
    syntax: "go",
    core: ["go/deflate.go"],
    harness: ["go/main.go"],
  },
  csharp: {
    syntax: "csharp",
    core: ["csharp/Deflate.cs"],
    harness: ["csharp/Program.cs"],
  },
  javascript: {
    syntax: "javascript",
    core: ["javascript/deflate.mjs"],
    harness: ["javascript/main.mjs"],
  },
  python: {
    syntax: "python",
    core: ["python/deflate.py"],
    harness: ["python/main.py"],
  },
});

const USAGE = "Usage: node benchmarks/run-algorithm.mjs [compiler] [--quick] [--scale S] [--samples N] [--build-runs M] [--rss-runs R] [--cpu generic|native] [--languages list] [--out file.json] [--markdown file.md] [--metrics dir]";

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

export function collectSloc(languages = ALL_LANGUAGES) {
  const result = {};
  for (const lang of languages) {
    const spec = SOURCE_LAYOUT[lang];
    const coreFiles = spec.core.map((p) => join(deflateRoot, p));
    const allFiles = [...coreFiles, ...spec.harness.map((p) => join(deflateRoot, p))];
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

function buildLanguageSpec(lang, tools, cpu, workDir) {
  const nativeArchFlag = ["x64", "ia32"].includes(arch()) ? "-march=native" : "-mcpu=native";
  const dir = join(deflateRoot, lang);

  if (lang === "tsuzuri") {
    if (!tools.tsuzuri) return null;
    const outO3 = join(workDir, `deflate-tsuzuri-O3${exeSuffix}`);
    const outStrip = join(workDir, `deflate-tsuzuri-strip${exeSuffix}`);
    const outO0 = join(workDir, `deflate-tsuzuri-O0${exeSuffix}`);
    const warmCache = join(workDir, "tz-warm-cache");
    // Pre-populate only prebuilt C/IR runtime objects and frozen `std` summary on `examples/hello`
    // (same stdlib/runtime cache baseline as libc, libstd, Go GOCACHE `std`, and Zig `compiler_rt`),
    // while keeping `deflate` user sources 100% cold in each fresh per-run cache copy.
    const stdBaseCache = join(workDir, "tz-std-base");
    runChecked(tools.tsuzuri.program, ["build", join(root, "examples/io"), "-O3", "--cpu", cpu, "--no-kg", "-o", join(workDir, `tz-hello-o3${exeSuffix}`)], {
      env: { ...process.env, TSUZURI_CACHE_DIR: stdBaseCache },
    });
    runChecked(tools.tsuzuri.program, ["build", join(root, "examples/io"), "-O0", "--cpu", cpu, "--no-kg", "-o", join(workDir, `tz-hello-o0${exeSuffix}`)], {
      env: { ...process.env, TSUZURI_CACHE_DIR: stdBaseCache },
    });
    const makeColdProjectCache = (tag) => {
      const dst = join(workDir, `tz-cold-${tag}`);
      mkdirSync(dst, { recursive: true });
      for (const sub of ["runtime", "tools", "frontend"]) {
        if (existsSync(join(stdBaseCache, sub))) cpSync(join(stdBaseCache, sub), join(dst, sub), { recursive: true });
      }
      return dst;
    };
    return {
      kind: "native",
      version: tools.tsuzuri.version,
      buildO3: (i) => ({
        cmd: tools.tsuzuri.program,
        args: ["build", dir, "-O3", "--cpu", cpu, "--no-kg", "-o", outO3],
        env: { ...process.env, TSUZURI_CACHE_DIR: makeColdProjectCache(`o3-${i}`) },
        out: outO3,
      }),
      buildO0: (i) => ({
        cmd: tools.tsuzuri.program,
        args: ["build", dir, "-O0", "--cpu", cpu, "--no-kg", "-o", outO0],
        env: { ...process.env, TSUZURI_CACHE_DIR: makeColdProjectCache(`o0-${i}`) },
        out: outO0,
      }),
      buildWarm: () => ({
        cmd: tools.tsuzuri.program,
        args: ["build", dir, "-O0", "--cpu", cpu, "--no-kg", "-o", join(workDir, `deflate-tsuzuri-warm${exeSuffix}`)],
        env: { ...process.env, TSUZURI_CACHE_DIR: warmCache },
      }),
      buildStripped: () => ({
        cmd: tools.tsuzuri.program,
        args: ["build", dir, "-O3", "--cpu", cpu, "--strip", "--no-kg", "-o", outStrip],
        env: { ...process.env, TSUZURI_CACHE_DIR: makeColdProjectCache("strip") },
        out: outStrip,
      }),
      execCmd: outO3,
      execPrefix: [],
      execEnv: process.env,
    };
  }

  if (lang === "c") {
    if (!tools.clang) return null;
    const outO3 = join(workDir, `deflate-c-O3${exeSuffix}`);
    const outStrip = join(workDir, `deflate-c-strip${exeSuffix}`);
    const outO0 = join(workDir, `deflate-c-O0${exeSuffix}`);
    const srcs = [join(dir, "deflate.c"), join(dir, "main.c")];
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
    const outO3 = join(workDir, `deflate-cpp-O3${exeSuffix}`);
    const outStrip = join(workDir, `deflate-cpp-strip${exeSuffix}`);
    const outO0 = join(workDir, `deflate-cpp-O0${exeSuffix}`);
    const srcs = [join(dir, "deflate.cpp"), join(dir, "main.cpp")];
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
    const outO3 = join(workDir, `deflate-rust-O3${exeSuffix}`);
    const outStrip = join(workDir, `deflate-rust-strip${exeSuffix}`);
    const outO0 = join(workDir, `deflate-rust-O0${exeSuffix}`);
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
    const outO3 = join(workDir, `deflate-zig-O3${exeSuffix}`);
    const outStrip = join(workDir, `deflate-zig-strip${exeSuffix}`);
    const outO0 = join(workDir, `deflate-zig-O0${exeSuffix}`);
    const src = join(dir, "main.zig");
    const mcpu = `-mcpu=${cpu === "native" ? "native" : "baseline"}`;
    const globalCache = join(workDir, "zig-global-cache");
    // Pre-populate Zig's compiler_rt global cache once so per-run measurements measure user code compilation
    // (same standard-library cache policy as Go's GOCACHE in `run-build.mjs`).
    runChecked(tools.zig.program, ["build-exe", src, "-lc", "-O", "ReleaseSafe", mcpu, `-femit-bin=${join(workDir, `zig-prewarm${exeSuffix}`)}`], {
      env: { ...process.env, ZIG_GLOBAL_CACHE_DIR: globalCache, ZIG_LOCAL_CACHE_DIR: join(workDir, "zig-prewarm-local") },
    });
    return {
      kind: "native",
      version: `zig ${tools.zig.version}`,
      buildO3: (i) => ({
        cmd: tools.zig.program,
        args: ["build-exe", src, "-lc", "-O", "ReleaseSafe", mcpu, `-femit-bin=${outO3}`],
        env: { ...process.env, ZIG_GLOBAL_CACHE_DIR: globalCache, ZIG_LOCAL_CACHE_DIR: join(workDir, `zig-local-o3-${i}`) },
        out: outO3,
      }),
      buildO0: (i) => ({
        cmd: tools.zig.program,
        args: ["build-exe", src, "-lc", "-O", "Debug", mcpu, `-femit-bin=${outO0}`],
        env: { ...process.env, ZIG_GLOBAL_CACHE_DIR: globalCache, ZIG_LOCAL_CACHE_DIR: join(workDir, `zig-local-o0-${i}`) },
        out: outO0,
      }),
      buildStripped: () => ({
        cmd: tools.zig.program,
        args: ["build-exe", src, "-lc", "-O", "ReleaseSafe", "-fstrip", mcpu, `-femit-bin=${outStrip}`],
        env: { ...process.env, ZIG_GLOBAL_CACHE_DIR: globalCache, ZIG_LOCAL_CACHE_DIR: join(workDir, "zig-local-strip") },
        out: outStrip,
      }),
      execCmd: outO3,
      execPrefix: [],
      execEnv: process.env,
    };
  }

  if (lang === "go") {
    if (!tools.go) return null;
    const outO3 = join(workDir, `deflate-go-O3${exeSuffix}`);
    const outStrip = join(workDir, `deflate-go-strip${exeSuffix}`);
    const outO0 = join(workDir, `deflate-go-O0${exeSuffix}`);
    const goCache = join(workDir, "go-std-cache");
    const baseEnv = { ...process.env, GOENV: "off", GOTOOLCHAIN: "local", CGO_ENABLED: "0", GOCACHE: goCache };
    // Prewarm standard library in GOCACHE once; build commands pass `-a`? No, without `-a` Go caches the main package too!
    // Prewarming `std` (`go build std`) caches only the standard library so `main` compiles fresh when we touch/clean or pass unique buildid!
    runChecked(tools.go.program, ["build", "os", "time", "fmt", "bytes", "sort", "strconv", "strings", "encoding/binary", "math/bits", "sync/atomic"], {
      cwd: dir, env: baseEnv,
    });
    const copyGoPkg = (tag) => {
      const sub = join(workDir, `go-src-${tag}`);
      mkdirSync(sub, { recursive: true });
      writeFileSync(join(sub, "go.mod"), readFileSync(join(dir, "go.mod")));
      writeFileSync(join(sub, "deflate.go"), readFileSync(join(dir, "deflate.go")));
      writeFileSync(join(sub, "main.go"), readFileSync(join(dir, "main.go")) + `\n// build-salt-${tag}\n`);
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
    const csproj = join(dir, "DeflateBench.csproj");
    const outO3Dir = join(workDir, "cs-out-O3");
    const outO0Dir = join(workDir, "cs-out-O0");
    return {
      kind: "managed-il",
      version: `.NET SDK ${tools.dotnet.version}`,
      buildO3: (i) => {
        const art = join(workDir, `cs-art-o3-${i}`);
        runChecked(tools.dotnet.program, ["restore", csproj, "--nologo", `--packages=${join(workDir, "nuget-pkgs")}`, "--artifacts-path", art], { env: csEnv });
        return {
          cmd: tools.dotnet.program,
          args: ["build", csproj, "-c", "Release", "--no-restore", "--nologo", "--artifacts-path", art, "-o", outO3Dir],
          env: csEnv,
          out: join(outO3Dir, "DeflateBench.dll"),
        };
      },
      buildO0: (i) => {
        const art = join(workDir, `cs-art-o0-${i}`);
        runChecked(tools.dotnet.program, ["restore", csproj, "--nologo", `--packages=${join(workDir, "nuget-pkgs")}`, "--artifacts-path", art], { env: csEnv });
        return {
          cmd: tools.dotnet.program,
          args: ["build", csproj, "-c", "Debug", "--no-restore", "--nologo", "--artifacts-path", art, "-o", outO0Dir],
          env: csEnv,
          out: join(outO0Dir, "DeflateBench.dll"),
        };
      },
      buildStripped: null,
      execCmd: tools.dotnet.program,
      execPrefix: [join(outO3Dir, "DeflateBench.dll")],
      execEnv: csEnv,
    };
  }

  if (lang === "javascript") {
    if (!tools.node) return null;
    const mainFile = join(dir, "main.mjs");
    const coreFile = join(dir, "deflate.mjs");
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
    const coreFile = join(dir, "deflate.py");
    const pycCache = join(workDir, "pycache");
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
    if (["darwin", "linux"].includes(platform())) {
      const m = measureProcess(step.cmd, step.args, { cwd: root, env: step.env, runs: 1, warmups: 0 });
      if (i >= 0) {
        wallMs.push(m.wall_ms[0]);
        rssBytes.push(m.peak_rss_bytes[0]);
      }
    } else {
      const t0 = process.hrtime.bigint();
      runChecked(step.cmd, step.args, { env: step.env });
      if (i >= 0) wallMs.push(Number(process.hrtime.bigint() - t0) / 1e6);
    }
    lastOut = step.out;
  }
  return {
    wall_ms: summarize(wallMs),
    peak_rss_bytes: rssBytes.length ? summarize(rssBytes) : null,
    output: lastOut,
  };
}

function verifyLanguageCompliance(lang, spec, cases, scratchDir) {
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

export function renderMarkdownReport(report) {
  const mib = report.corpus.raw_bytes / (1024 * 1024);
  const sizeLabel = report.corpus.raw_bytes % (1024 * 1024) === 0
    ? `${report.corpus.raw_bytes / (1024 * 1024)} MiB`
    : `${(report.corpus.raw_bytes / 1024).toFixed(0)} KiB`;
  const toMibS = (ms) => (mib / (ms / 1000)).toFixed(1);
  const toMibMem = (bytes) => (bytes / (1024 * 1024)).toFixed(2);
  const toKib = (bytes) => (bytes / 1024).toFixed(1);
  const langs = Object.keys(report.results);

  const bestOf = (getter) => Math.min(...langs.map((l) => getter(report.results[l])).filter((v) => Number.isFinite(v) && v > 0));
  const bestFast = bestOf((r) => r.speed.compress_fast.median);
  const bestDef = bestOf((r) => r.speed.compress_default.median);
  const bestDec = bestOf((r) => r.speed.decompress.median);

  const lines = [
    "# アルゴリズムベンチマーク: DEFLATE (`benchmarks/algorithm/deflate`)",
    "",
    `- **測定日時**: \`${report.measured_at}\``,
    `- **環境**: ${report.host.cpu} (${report.host.arch}, ${report.host.cores} cores, ${report.host.os} ${report.host.os_version}) / \`cpu_mode: ${report.cpu_mode}\``,
    `- **入力コーパス**: **${report.corpus.raw_bytes.toLocaleString("en-US")} bytes** (CRC-32: \`0x${report.corpus.raw_crc32.toString(16).padStart(8, "0")}\`, 正規圧縮ストリーム: **${report.corpus.canonical_deflate_bytes.toLocaleString("en-US")} B**) + RFC 1951 境界検証 **${report.boundary_cases_verified} ケース全通過**`,
    `- **反復数**: 処理速度 **${report.samples} サンプル中央値** / ビルド **${report.build_runs} 回中央値** / ピーク RSS **${report.rss_runs} 回中央値**`,
    "",
    `## 1. 処理速度（Execution Speed: ${sizeLabel} コーパス中央値）`,
    "",
    "| 言語 | `compress_fast` (ms) | Fast (MiB/s) | `compress_default` (ms) | Default (MiB/s) | `decompress` (ms) | Inflate (MiB/s) | 3種目幾何平均 (ms) | 圧縮後サイズ (Fast / Default) |",
    "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |",
  ];

  for (const lang of langs) {
    const r = report.results[lang];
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
    const r = report.results[lang];
    const rssStr = r.memory.compress_default_rss && r.memory.decompress_rss
      ? `${toMibMem(r.memory.compress_default_rss.median)} / ${toMibMem(r.memory.decompress_rss.median)}`
      : "-";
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
    lines.push(`| **${LABELS[lang]}** | ${rssStr} | ${slocStr} | ${bO3} | ${bO0} | ${sizeStr} | ${textKb} |`);
  }

  lines.push("");
  return lines.join("\n");
}

export function runAlgorithmBenchmark(options) {
  const tools = discoverTools(options.compiler);
  const slocMap = collectSloc(options.languages);
  const corpusBytes = options.quick ? QUICK_CORPUS_BYTES : Math.max(1024, Math.round(DEFAULT_CORPUS_BYTES * options.scale));
  const rawCorpus = generateCorpus(corpusBytes);
  const canonicalDeflate = generateCanonicalDeflate(rawCorpus);
  const expectedCrc = crc32(rawCorpus);
  const cases = boundaryCases();

  const workDir = mkdtempSync(join(tmpdir(), "tsuzuri-algo-deflate-"));
  const context = options.metrics ? captureRun(options.metrics, {
    compiler: options.compiler,
    mode: options.quick ? "quick" : "benchmark",
  }) : null;
  const metricRecords = [];

  try {
    const rawPath = join(workDir, "corpus.raw");
    const canPath = join(workDir, "corpus.deflate");
    writeFileSync(rawPath, rawCorpus);
    writeFileSync(canPath, canonicalDeflate);

    const results = {};
    for (const lang of options.languages) {
      const spec = buildLanguageSpec(lang, tools, options.cpu, workDir);
      if (!spec) {
        console.error(`skip ${lang}: toolchain not available`);
        continue;
      }
      console.error(`[algorithm/deflate] measuring ${LABELS[lang]} (${spec.version})...`);

      // 1. Build speed (Debug -O0 & Release -O3 + Stripped / Warm)
      const debugBuild = spec.buildO0 ? measureBuildRuns(spec.buildO0, options.buildRuns, options.quick) : null;
      const releaseBuild = measureBuildRuns(spec.buildO3, options.buildRuns, options.quick);
      let warmBuildMs = null;
      if (spec.buildWarm) {
        const wStep = spec.buildWarm();
        runChecked(wStep.cmd, wStep.args, { env: wStep.env }); // populate cache
        const warmMeasured = measureBuildRuns(() => spec.buildWarm(), options.buildRuns, true);
        warmBuildMs = warmMeasured.wall_ms;
      }

      // 2. Binary / artifact size
      let strippedBytes = null;
      if (spec.buildStripped) {
        const sStep = spec.buildStripped();
        runChecked(sStep.cmd, sStep.args, { env: sStep.env });
        strippedBytes = statSync(sStep.out).size;
      }
      const executableBytes = spec.kind === "native" && releaseBuild.output ? statSync(releaseBuild.output).size : null;
      const assemblyDllBytes = spec.kind === "managed-il" && releaseBuild.output ? statSync(releaseBuild.output).size : null;
      const sections = spec.kind === "native" && releaseBuild.output ? trySections(releaseBuild.output, tools.objdump) : null;

      // 3. RFC 1951 correctness & interoperability (25 boundary cases + node:zlib)
      verifyLanguageCompliance(lang, spec, cases, workDir);

      // 4. Execution speed (in-process monotonic clock after warmup)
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

      // 5. Peak RSS (dedicated single-workload OS processes via /usr/bin/time)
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
        sloc: slocMap[lang],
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
        const base = { suite: "algorithm", language: lang, cpu_mode: options.cpu };
        metricRecords.push(
          makeRecord(context, { ...base, workload: "deflate-compress-fast", size: rawCorpus.length, opt: "O3", metric: "wall_time", samples: parsed.compress_fast_ms }),
          makeRecord(context, { ...base, workload: "deflate-compress-default", size: rawCorpus.length, opt: "O3", metric: "wall_time", samples: parsed.compress_default_ms }),
          makeRecord(context, { ...base, workload: "deflate-decompress", size: rawCorpus.length, opt: "O3", metric: "wall_time", samples: parsed.decompress_ms }),
        );
        if (compRss) {
          metricRecords.push(makeRecord(context, { ...base, workload: "deflate-compress-default", size: rawCorpus.length, opt: "O3", metric: "peak_rss", samples: compRss.samples }));
        }
        if (decRss) {
          metricRecords.push(makeRecord(context, { ...base, workload: "deflate-decompress", size: rawCorpus.length, opt: "O3", metric: "peak_rss", samples: decRss.samples }));
        }
        if (spec.kind === "native" || spec.kind === "managed-il") {
          metricRecords.push(makeRecord(context, { ...base, workload: "deflate-build", size: slocMap[lang].total.sloc, variant: "build-cold", opt: "O3", metric: "wall_time", samples: releaseBuild.wall_ms.samples }));
          if (debugBuild) {
            metricRecords.push(makeRecord(context, { ...base, workload: "deflate-build", size: slocMap[lang].total.sloc, variant: "build-cold", opt: "O0", metric: "wall_time", samples: debugBuild.wall_ms.samples }));
          }
        }
        if (executableBytes !== null) {
          metricRecords.push(makeRecord(context, { ...base, workload: "deflate", opt: "O3", metric: "executable_bytes", samples: [executableBytes] }));
          if (strippedBytes !== null) {
            metricRecords.push(makeRecord(context, { ...base, workload: "deflate", variant: "strip", opt: "O3", metric: "executable_bytes", samples: [strippedBytes] }));
          }
          if (sections) {
            metricRecords.push(
              makeRecord(context, { ...base, workload: "deflate", opt: "O3", metric: "text_bytes", samples: [sections.code] }),
              makeRecord(context, { ...base, workload: "deflate", opt: "O3", metric: "rodata_bytes", samples: [sections.data] }),
            );
          }
        }
      }
    }

    if (context && metricRecords.length > 0) {
      writeRecords(options.metrics, "algorithm", metricRecords);
    }

    const processors = cpus();
    const report = {
      suite: "algorithm/deflate",
      mode: options.quick ? "quick" : "benchmark",
      measured_at: new Date().toISOString(),
      cpu_mode: options.cpu,
      samples: options.samples,
      build_runs: options.buildRuns,
      rss_runs: options.rssRuns,
      boundary_cases_verified: cases.length,
      host: {
        os: platform(),
        os_version: platform() === "darwin" ? runChecked("sw_vers", ["-productVersion"]).stdout.trim() : release(),
        arch: arch(),
        cpu: processors[0]?.model ?? "unknown",
        cores: processors.length,
      },
      corpus: {
        raw_bytes: rawCorpus.length,
        raw_crc32: expectedCrc,
        canonical_deflate_bytes: canonicalDeflate.length,
      },
      results,
      notes: [
        "All 9 languages implement self-contained RFC 1951 raw DEFLATE (fast hash-table greedy, default hash-chain lazy, and table-driven inflate) without external compression libraries.",
        "Every implementation's compressed outputs are verified against node:zlib.inflateRawSync across 25 boundary cases, and decompress timings decode the identical canonical RFC 1951 stream.",
        "Execution speed measures in-process monotonic wall time after warmup (excluding process startup and file I/O). Peak RSS measures dedicated single-workload processes via /usr/bin/time.",
        "Zig uses ReleaseSafe so bounds/safety checks match Tsuzuri, Rust, Go, and C#. JavaScript and Python have no AOT native binary; script sizes and syntax/bytecode check times are reported separately.",
      ],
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
